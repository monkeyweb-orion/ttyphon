use std::cmp::Reverse;
use std::fs::{self, DirBuilder};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, SyncSender};
use std::thread;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Hard upper bound per IPC JSON request line to prevent OOM DoS from malformed clients.
pub const MAX_IPC_REQUEST_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcRequest {
    pub method: String,
    #[serde(default)]
    pub pane_id: Option<u64>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub lines: Option<usize>,
    #[serde(default)]
    pub execute: Option<bool>,
    #[serde(default)]
    pub direction: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcResponse {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl IpcResponse {
    pub fn ok(result: Value) -> Self {
        Self {
            ok: true,
            result: Some(result),
            error: None,
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            result: None,
            error: Some(msg.into()),
        }
    }
}

#[derive(Debug)]
pub struct IncomingIpc {
    pub request: IpcRequest,
    pub reply_tx: SyncSender<IpcResponse>,
}

/// Active Unix domain socket server handle; cleans up the socket file on Drop.
pub struct IpcServer {
    socket_path: PathBuf,
}

impl IpcServer {
    pub fn start<F>(on_request: F) -> Result<Self, String>
    where
        F: Fn(IncomingIpc) -> bool + Send + 'static,
    {
        let socket_path = secure_socket_path()?;
        if socket_path.exists() {
            let _ = fs::remove_file(&socket_path);
        }

        let listener = UnixListener::bind(&socket_path)
            .map_err(|e| format!("Failed to bind IPC socket {}: {e}", socket_path.display()))?;

        // Restrict socket permissions strictly to the current user (0600)
        fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("Failed to chmod IPC socket: {e}"))?;

        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else {
                    continue;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

                let mut line = String::new();
                let read_res = {
                    let mut limited =
                        BufReader::new(&stream).take((MAX_IPC_REQUEST_BYTES + 1) as u64);
                    limited.read_line(&mut line)
                };

                let response = match read_res {
                    Ok(0) => continue,
                    Ok(_) if line.len() > MAX_IPC_REQUEST_BYTES => {
                        IpcResponse::err("IPC request exceeds 64 KB size limit")
                    }
                    Ok(_) => match serde_json::from_str::<IpcRequest>(line.trim()) {
                        Ok(request) => {
                            let wait_timeout = request_reply_timeout(&request);
                            let (reply_tx, reply_rx) = mpsc::sync_channel(1);
                            if !on_request(IncomingIpc { request, reply_tx }) {
                                break;
                            }
                            reply_rx
                                .recv_timeout(wait_timeout)
                                .unwrap_or_else(|_| IpcResponse::err("IPC request timed out"))
                        }
                        Err(err) => IpcResponse::err(format!("Invalid JSON request: {err}")),
                    },
                    Err(err) => IpcResponse::err(format!("Failed to read request: {err}")),
                };

                if let Ok(json) = serde_json::to_string(&response) {
                    let _ = writeln!(stream, "{json}");
                    let _ = stream.flush();
                }
            }
        });

        Ok(Self { socket_path })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }
}

impl Drop for IpcServer {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.socket_path);
    }
}

fn request_reply_timeout(req: &IpcRequest) -> Duration {
    match req.method.as_str() {
        "wait_command" => {
            let ms = req.timeout_ms.unwrap_or(30_000).clamp(500, 120_000);
            Duration::from_millis(ms + 2_000)
        }
        "send_text" if req.execute == Some(true) => Duration::from_secs(60),
        _ => Duration::from_secs(5),
    }
}

fn current_uid() -> u32 {
    unsafe { libc::getuid() }
}

fn is_owned_by_current_user(path: &Path) -> bool {
    fs::metadata(path)
        .map(|m| m.uid() == current_uid())
        .unwrap_or(false)
}

/// Ensures the socket lives inside a private `0700` user-owned directory (eliminating TOCTOU races in `/tmp`).
fn secure_socket_path() -> Result<PathBuf, String> {
    let pid = std::process::id();
    let uid = current_uid();

    if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") {
        if !runtime_dir.is_empty() {
            let dir = PathBuf::from(runtime_dir);
            if let Ok(meta) = fs::metadata(&dir) {
                if meta.is_dir() && meta.uid() == uid && (meta.mode() & 0o077) == 0 {
                    return Ok(dir.join(format!("ttyphon-{pid}.sock")));
                }
            }
        }
    }

    // Fallback: create a strictly owner-only 0700 directory under /tmp
    let dir = PathBuf::from(format!("/tmp/ttyphon-{uid}"));
    if !dir.exists() {
        DirBuilder::new().mode(0o700).create(&dir).map_err(|e| {
            format!(
                "Failed to create private IPC directory {}: {e}",
                dir.display()
            )
        })?;
    }
    let meta = fs::symlink_metadata(&dir)
        .map_err(|e| format!("Failed to stat IPC directory {}: {e}", dir.display()))?;
    if !meta.is_dir() || meta.uid() != uid {
        return Err(format!(
            "Refusing to use insecure IPC directory {}",
            dir.display()
        ));
    }
    let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
    Ok(dir.join(format!("ttyphon-{pid}.sock")))
}

/// Discovers a running `ttyphon` IPC socket owned by the current UID.
pub fn discover_active_socket() -> Option<PathBuf> {
    if let Ok(env_sock) = std::env::var("TTYPHON_SOCKET") {
        let p = PathBuf::from(env_sock);
        if p.exists() && is_owned_by_current_user(&p) && UnixStream::connect(&p).is_ok() {
            return Some(p);
        }
    }

    let uid = current_uid();
    let mut dirs = Vec::new();
    if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") {
        if !runtime_dir.is_empty() {
            dirs.push(PathBuf::from(runtime_dir));
        }
    }
    dirs.push(PathBuf::from(format!("/tmp/ttyphon-{uid}")));

    let mut candidates: Vec<(SystemTime, PathBuf)> = Vec::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with("ttyphon-") && name.ends_with(".sock") {
                if let Ok(meta) = entry.metadata() {
                    if meta.uid() == uid {
                        let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                        candidates.push((mtime, path));
                    }
                }
            }
        }
    }

    candidates.sort_by_key(|b| Reverse(b.0));
    candidates
        .into_iter()
        .map(|(_, path)| path)
        .find(|path| UnixStream::connect(path).is_ok())
}

/// Sends a single JSON IPC request to a running `ttyphon` instance and returns its response.
pub fn send_ipc_request(socket_path: &Path, request: &IpcRequest) -> Result<IpcResponse, String> {
    if !is_owned_by_current_user(socket_path) {
        return Err(format!(
            "Refusing to connect to socket not owned by current user: {}",
            socket_path.display()
        ));
    }

    let mut stream = UnixStream::connect(socket_path).map_err(|e| {
        format!(
            "Cannot connect to ttyphon socket {}: {e}",
            socket_path.display()
        )
    })?;
    let timeout = request_reply_timeout(request) + Duration::from_secs(5);
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let payload = serde_json::to_string(request).map_err(|e| e.to_string())?;
    writeln!(stream, "{payload}").map_err(|e| format!("Failed writing IPC request: {e}"))?;
    stream.flush().map_err(|e| e.to_string())?;

    let mut line = String::new();
    let mut reader = BufReader::new(stream).take((1024 * 1024) as u64);
    reader
        .read_line(&mut line)
        .map_err(|e| format!("Failed reading IPC response: {e}"))?;

    serde_json::from_str(line.trim()).map_err(|e| format!("Invalid IPC response JSON: {e}"))
}

/// Returns ready-to-source shell integration snippet emitting OSC 133 (semantic prompts) + OSC 7 (CWD).
pub fn shell_integration_script(shell: &str) -> Option<&'static str> {
    match shell.trim().to_ascii_lowercase().as_str() {
        "bash" => Some(BASH_INTEGRATION),
        "zsh" => Some(ZSH_INTEGRATION),
        "fish" => Some(FISH_INTEGRATION),
        _ => None,
    }
}

const BASH_INTEGRATION: &str = r#"# ttyphon shell integration for bash (OSC 133 + OSC 7)
# Add to ~/.bashrc: eval "$(ttyphon --shell-integration bash)"
__ttyphon_cmd_executed=0
__ttyphon_preexec() {
    if [ "$__ttyphon_cmd_executed" -eq 0 ]; then
        __ttyphon_cmd_executed=1
        printf '\033]133;C\007'
    fi
}
__ttyphon_precmd() {
    local ec=$?
    if [ "$__ttyphon_cmd_executed" -eq 1 ]; then
        printf '\033]133;D;%d\007' "$ec"
        __ttyphon_cmd_executed=0
    fi
    printf '\033]7;file://%s%s\007' "${HOSTNAME:-localhost}" "$PWD"
    printf '\033]133;A\007'
}
trap '__ttyphon_preexec' DEBUG
PROMPT_COMMAND="__ttyphon_precmd${PROMPT_COMMAND:+;$PROMPT_COMMAND}"
PS1="${PS1}\[\033]133;B\007\]"
"#;

const ZSH_INTEGRATION: &str = r#"# ttyphon shell integration for zsh (OSC 133 + OSC 7)
# Add to ~/.zshrc: eval "$(ttyphon --shell-integration zsh)"
__ttyphon_precmd() {
    local ec=$?
    if [[ -n "$__ttyphon_ran" ]]; then
        printf '\033]133;D;%d\007' "$ec"
    fi
    __ttyphon_ran=1
    printf '\033]7;file://%s%s\007' "${HOST:-localhost}" "$PWD"
    printf '\033]133;A\007'
}
__ttyphon_preexec() {
    printf '\033]133;C\007'
}
autoload -Uz add-zsh-hook
add-zsh-hook precmd __ttyphon_precmd
add-zsh-hook preexec __ttyphon_preexec
PROMPT="${PROMPT}%{$(printf '\033]133;B\007')%}"
"#;

const FISH_INTEGRATION: &str = r#"# ttyphon shell integration for fish (OSC 133 + OSC 7)
# Add to ~/.config/fish/config.fish: ttyphon --shell-integration fish | source
function __ttyphon_prompt --on-event fish_prompt
    set -l ec $status
    printf '\033]133;D;%d\007' $ec
    printf '\033]7;file://%s%s\007' (hostname) "$PWD"
    printf '\033]133;A\007'
end
function __ttyphon_preexec --on-event fish_preexec
    printf '\033]133;B\007\033]133;C\007'
end
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_integration_supports_bash_zsh_fish() {
        assert!(shell_integration_script("bash").unwrap().contains("133;C"));
        assert!(shell_integration_script("zsh").unwrap().contains("133;D"));
        assert!(shell_integration_script("fish").unwrap().contains("133;A"));
        assert!(shell_integration_script("unknown").is_none());
    }

    #[test]
    fn ipc_server_sets_0600_and_rejects_oversized_payload() {
        let server = IpcServer::start(|incoming| {
            let _ = incoming
                .reply_tx
                .send(IpcResponse::ok(serde_json::json!({"pong": true})));
            true
        })
        .expect("start IPC server");

        let meta = fs::metadata(server.socket_path()).expect("stat socket");
        assert_eq!(meta.mode() & 0o777, 0o600);
        assert_eq!(meta.uid(), current_uid());

        // Oversized payload > 64 KB must be rejected safely
        let mut stream = UnixStream::connect(server.socket_path()).expect("connect");
        let giant = "a".repeat(MAX_IPC_REQUEST_BYTES + 256);
        let _ = writeln!(stream, "{giant}");
        let _ = stream.flush();

        let mut reply = String::new();
        BufReader::new(stream)
            .read_line(&mut reply)
            .expect("read reply");
        let resp: IpcResponse = serde_json::from_str(reply.trim()).expect("valid json");
        assert!(!resp.ok);
        assert!(resp.error.unwrap_or_default().contains("64 KB"));
    }
}
