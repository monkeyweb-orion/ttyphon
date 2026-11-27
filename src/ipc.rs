use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, SyncSender};
use std::thread;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use serde_json::Value;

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
        let socket_path = default_socket_path();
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
                    let mut reader = BufReader::new(&stream);
                    reader.read_line(&mut line)
                };

                let response = match read_res {
                    Ok(0) => continue,
                    Ok(_) => match serde_json::from_str::<IpcRequest>(line.trim()) {
                        Ok(request) => {
                            let (reply_tx, reply_rx) = mpsc::sync_channel(1);
                            if !on_request(IncomingIpc { request, reply_tx }) {
                                break;
                            }
                            reply_rx
                                .recv_timeout(Duration::from_secs(5))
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

pub fn default_socket_path() -> PathBuf {
    let pid = std::process::id();
    if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") {
        if !runtime_dir.is_empty() {
            return PathBuf::from(runtime_dir).join(format!("ttyphon-{pid}.sock"));
        }
    }
    let uid = unsafe { libc::getuid() };
    PathBuf::from(format!("/tmp/ttyphon-{uid}-{pid}.sock"))
}

/// Discovers a running `ttyphon` IPC socket via `$TTYPHON_SOCKET` or runtime directory scan.
pub fn discover_active_socket() -> Option<PathBuf> {
    if let Ok(env_sock) = std::env::var("TTYPHON_SOCKET") {
        let p = PathBuf::from(env_sock);
        if p.exists() && UnixStream::connect(&p).is_ok() {
            return Some(p);
        }
    }

    let mut dirs = Vec::new();
    if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR") {
        if !runtime_dir.is_empty() {
            dirs.push(PathBuf::from(runtime_dir));
        }
    }
    dirs.push(PathBuf::from("/tmp"));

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
                    let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                    candidates.push((mtime, path));
                }
            }
        }
    }

    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, path) in candidates {
        if UnixStream::connect(&path).is_ok() {
            return Some(path);
        }
    }
    None
}

/// Sends a single JSON IPC request to a running `ttyphon` instance and returns its response.
pub fn send_ipc_request(socket_path: &Path, request: &IpcRequest) -> Result<IpcResponse, String> {
    let mut stream = UnixStream::connect(socket_path)
        .map_err(|e| format!("Cannot connect to ttyphon socket {}: {e}", socket_path.display()))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let payload = serde_json::to_string(request).map_err(|e| e.to_string())?;
    writeln!(stream, "{payload}").map_err(|e| format!("Failed writing IPC request: {e}"))?;
    stream.flush().map_err(|e| e.to_string())?;

    let mut line = String::new();
    let mut reader = BufReader::new(stream);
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
}
