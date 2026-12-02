use std::collections::BTreeMap;
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{FromRawFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Linux/POSIX Pseudo-Terminal (PTY) managing a child shell process.
pub struct Pty {
    master_fd: RawFd,
    child_pid: libc::pid_t,
}

impl Pty {
    /// Opens a new POSIX PTY pair, forks, configures the controlling terminal,
    /// and executes the target shell (or `$SHELL` / `/bin/sh`).
    ///
    /// All heap allocations and environment preparation happen strictly *before* `fork()`
    /// so the child only executes async-signal-safe POSIX syscalls (`execvpe`).
    pub fn spawn(
        cols: u16,
        rows: u16,
        shell_override: Option<&str>,
        ipc_socket_path: Option<&str>,
        working_dir: Option<&Path>,
    ) -> io::Result<Self> {
        let shell_path = shell_override
            .map(|s| s.to_string())
            .or_else(|| std::env::var("SHELL").ok())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "/bin/sh".to_string());

        let shell_cstr = CString::new(shell_path)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid shell path"))?;
        let cwd_cstr = working_dir
            .filter(|p| p.is_dir())
            .and_then(|p| CString::new(p.as_os_str().as_bytes()).ok());

        // Build child environment completely before fork() (async-signal-safe in multi-threaded apps)
        let mut env_map: BTreeMap<String, String> = std::env::vars().collect();
        env_map.insert("TERM".to_string(), "xterm-256color".to_string());
        env_map.insert("COLORTERM".to_string(), "truecolor".to_string());
        env_map.insert("TERM_PROGRAM".to_string(), "ttyphon".to_string());
        if let Some(sock) = ipc_socket_path {
            env_map.insert("TTYPHON_SOCKET".to_string(), sock.to_string());
        } else {
            env_map.remove("TTYPHON_SOCKET");
        }

        let env_cstrings: Vec<CString> = env_map
            .into_iter()
            .filter_map(|(k, v)| CString::new(format!("{k}={v}")).ok())
            .collect();
        let mut env_ptrs: Vec<*const libc::c_char> =
            env_cstrings.iter().map(|s| s.as_ptr()).collect();
        env_ptrs.push(std::ptr::null());

        // 1. Open master PTY device
        let master_fd =
            unsafe { libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC) };
        if master_fd < 0 {
            return Err(io::Error::last_os_error());
        }

        // 2. Grant access and unlock the slave PTY
        if unsafe { libc::grantpt(master_fd) } != 0 || unsafe { libc::unlockpt(master_fd) } != 0 {
            let err = io::Error::last_os_error();
            unsafe { libc::close(master_fd) };
            return Err(err);
        }

        // 3. Resolve slave device path (e.g. /dev/pts/4) using thread-safe ptsname_r
        let mut name_buf = [0 as libc::c_char; 256];
        let rc = unsafe { libc::ptsname_r(master_fd, name_buf.as_mut_ptr(), name_buf.len()) };
        if rc != 0 {
            unsafe { libc::close(master_fd) };
            return Err(io::Error::from_raw_os_error(rc));
        }
        let slave_cstr = unsafe { CStr::from_ptr(name_buf.as_ptr()) }.to_owned();

        // 4. Set initial terminal dimensions before launching the shell
        let ws = libc::winsize {
            ws_row: rows.max(1),
            ws_col: cols.max(1),
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        unsafe {
            libc::ioctl(master_fd, libc::TIOCSWINSZ, &ws);
        }

        // 5. Fork child process (only async-signal-safe calls allowed in child!)
        let pid = unsafe { libc::fork() };
        if pid < 0 {
            let err = io::Error::last_os_error();
            unsafe { libc::close(master_fd) };
            return Err(err);
        }

        if pid == 0 {
            // === Child process ===
            unsafe {
                libc::close(master_fd);

                if libc::setsid() < 0 {
                    libc::_exit(1);
                }

                let slave_fd = libc::open(slave_cstr.as_ptr(), libc::O_RDWR);
                if slave_fd < 0 {
                    libc::_exit(1);
                }

                libc::ioctl(slave_fd, libc::TIOCSCTTY, 0);

                libc::dup2(slave_fd, libc::STDIN_FILENO);
                libc::dup2(slave_fd, libc::STDOUT_FILENO);
                libc::dup2(slave_fd, libc::STDERR_FILENO);
                if slave_fd > libc::STDERR_FILENO {
                    libc::close(slave_fd);
                }

                if let Some(ref cwd) = cwd_cstr {
                    libc::chdir(cwd.as_ptr());
                }

                let argv = [shell_cstr.as_ptr(), std::ptr::null()];
                libc::execvpe(shell_cstr.as_ptr(), argv.as_ptr(), env_ptrs.as_ptr());

                libc::_exit(127);
            }
        }

        // === Parent process ===
        // Keep env_cstrings and cwd_cstr alive strictly until after fork() returns
        drop(env_cstrings);
        drop(cwd_cstr);

        Ok(Self {
            master_fd,
            child_pid: pid,
        })
    }

    /// Creates a duplicated file handle suitable for blocking reads in a background thread.
    pub fn try_clone_reader(&self) -> io::Result<File> {
        let dup_fd = unsafe { libc::fcntl(self.master_fd, libc::F_DUPFD_CLOEXEC, 0) };
        if dup_fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(unsafe { File::from_raw_fd(dup_fd) })
    }

    /// Writes bytes (typically user keyboard input or terminal responses) to the PTY.
    pub fn write_all(&self, mut data: &[u8]) -> io::Result<()> {
        while !data.is_empty() {
            let written = unsafe {
                libc::write(
                    self.master_fd,
                    data.as_ptr() as *const libc::c_void,
                    data.len(),
                )
            };
            if written < 0 {
                let err = io::Error::last_os_error();
                if err.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }
            data = &data[written as usize..];
        }
        Ok(())
    }

    /// Notifies the kernel and child process group of a terminal resize (triggers SIGWINCH).
    pub fn resize(
        &self,
        cols: u16,
        rows: u16,
        pixel_width: u16,
        pixel_height: u16,
    ) -> io::Result<()> {
        let ws = libc::winsize {
            ws_row: rows.max(1),
            ws_col: cols.max(1),
            ws_xpixel: pixel_width,
            ws_ypixel: pixel_height,
        };
        let rc = unsafe { libc::ioctl(self.master_fd, libc::TIOCSWINSZ, &ws) };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    /// Resolves the current working directory of the foreground process (or shell) via Linux `/proc`.
    pub fn current_cwd(&self) -> Option<PathBuf> {
        let fg_pid = unsafe { libc::tcgetpgrp(self.master_fd) };
        if fg_pid > 0 {
            if let Ok(path) = std::fs::read_link(format!("/proc/{fg_pid}/cwd")) {
                if path.is_dir() {
                    return Some(path);
                }
            }
        }
        if let Ok(path) = std::fs::read_link(format!("/proc/{}/cwd", self.child_pid)) {
            if path.is_dir() {
                return Some(path);
            }
        }
        None
    }

    /// Returns `true` if a foreground child process other than the login shell is currently running on the PTY.
    pub fn has_foreground_process(&self) -> bool {
        let fg_pid = unsafe { libc::tcgetpgrp(self.master_fd) };
        fg_pid > 0 && fg_pid != self.child_pid
    }

    #[allow(dead_code)]
    pub fn child_pid(&self) -> libc::pid_t {
        self.child_pid
    }
}

impl Write for &Pty {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = unsafe {
            libc::write(
                self.master_fd,
                buf.as_ptr() as *const libc::c_void,
                buf.len(),
            )
        };
        if written < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(written as usize)
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Pty {
    fn drop(&mut self) {
        let pid = self.child_pid;
        unsafe {
            libc::close(self.master_fd);
            libc::kill(pid, libc::SIGHUP);
        }
        // Reap the child shell asynchronously so closing tabs/splits never leaks zombie processes
        std::thread::spawn(move || {
            for _ in 0..20 {
                let mut status: libc::c_int = 0;
                let res = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
                if res != 0 {
                    return;
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            let mut status: libc::c_int = 0;
            unsafe {
                libc::kill(pid, libc::SIGKILL);
                libc::waitpid(pid, &mut status, 0);
            }
        });
    }
}
