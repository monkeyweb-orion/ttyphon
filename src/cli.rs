use std::path::PathBuf;

use crate::config::{Config, DEFAULT_CONFIG_TOML};
use crate::ipc::{discover_active_socket, send_ipc_request, shell_integration_script, IpcRequest};
use crate::mcp;
use crate::renderer::RendererPreference;

pub struct CliOverrides {
    pub config_path: Option<PathBuf>,
    pub shell: Option<String>,
    pub working_dir: Option<PathBuf>,
    pub font_size: Option<f32>,
    pub opacity: Option<f32>,
    pub renderer_pref: Option<RendererPreference>,
    pub ipc_enabled: Option<bool>,
    pub language: Option<String>,
}

impl CliOverrides {
    pub fn from_args() -> Self {
        let mut args = std::env::args().skip(1);
        let mut config_path = None;
        let mut shell = None;
        let mut working_dir = None;
        let mut font_size = None;
        let mut opacity = None;
        let mut renderer_pref = None;
        let mut ipc_enabled = None;
        let mut language = None;
        let mut mcp_mode = false;
        let mut explicit_socket: Option<PathBuf> = None;
        let mut ipc_call_json: Option<String> = None;

        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--config" | "-c" => {
                    config_path = args.next().map(PathBuf::from);
                }
                "--print-default-config" => {
                    print!("{DEFAULT_CONFIG_TOML}");
                    std::process::exit(0);
                }
                "--shell-integration" => {
                    let sh = args.next().unwrap_or_default();
                    if let Some(script) = shell_integration_script(&sh) {
                        print!("{script}");
                        std::process::exit(0);
                    } else {
                        eprintln!("Unsupported shell '{sh}'. Supported: bash, zsh, fish");
                        std::process::exit(2);
                    }
                }
                "--mcp" => {
                    mcp_mode = true;
                }
                "--socket" => {
                    explicit_socket = args.next().map(PathBuf::from);
                }
                "--ipc" => {
                    ipc_enabled = Some(true);
                }
                "--ipc-call" => {
                    ipc_call_json = args.next();
                }
                "--shell" | "-e" => {
                    shell = args.next();
                }
                "--working-directory" | "-d" => {
                    working_dir = args.next().map(PathBuf::from);
                }
                "--font-size" => {
                    if let Some(v) = args.next().and_then(|s| s.parse::<f32>().ok()) {
                        font_size = Some(v.clamp(8.0, 72.0));
                    }
                }
                "--opacity" => {
                    if let Some(v) = args.next().and_then(|s| s.parse::<f32>().ok()) {
                        if v.is_finite() {
                            opacity = Some(v.clamp(0.0, 1.0));
                        }
                    }
                }
                "--cpu" => renderer_pref = Some(RendererPreference::Cpu),
                "--gpu" => renderer_pref = Some(RendererPreference::Gpu),
                "--lang" => {
                    language = args.next();
                }
                "--version" | "-V" => {
                    println!("ttyphon {}", env!("CARGO_PKG_VERSION"));
                    std::process::exit(0);
                }
                "--help" | "-h" => {
                    println!(
                        "ttyphon - Linux terminal emulator in Rust\n\
                         Usage: ttyphon [OPTIONS]\n\n\
                         Options:\n\
                           -c, --config <PATH>            Path to ttyphon.toml config file\n\
                               --print-default-config     Print default TOML config and exit\n\
                               --shell-integration <SH>   Print OSC 133/7 snippet (bash|zsh|fish)\n\
                           -e, --shell <PATH>             Shell executable to run (default: $SHELL)\n\
                           -d, --working-directory <DIR>  Initial working directory for the shell\n\
                               --font-size <PX>           Font size in pixels (default: 15)\n\
                               --opacity <0.0-1.0>        Background opacity (0.0 transparent .. 1.0 opaque)\n\
                               --lang <CODE>              UI language (auto|pt-BR|en-US|es-ES|fr-FR|de-DE)\n\
                               --gpu                      Force OpenGL GPU renderer\n\
                               --cpu                      Force CPU softbuffer renderer\n\
                               --ipc                      Enable local Unix socket IPC (0600)\n\
                               --mcp                      Run built-in MCP stdio server for AI clients\n\
                               --ipc-call <JSON>          Send a single IPC JSON request and print reply\n\
                               --socket <PATH>            Explicit IPC socket path for --mcp / --ipc-call\n\
                           -V, --version                  Print version information and exit\n\
                           -h, --help                     Show this help message"
                    );
                    std::process::exit(0);
                }
                _ => {}
            }
        }

        if mcp_mode {
            let code = mcp::run_mcp_stdio(explicit_socket);
            std::process::exit(code);
        }

        if let Some(raw_json) = ipc_call_json {
            let sock = explicit_socket.or_else(discover_active_socket);
            let Some(sock) = sock else {
                eprintln!("No running ttyphon IPC socket found (start ttyphon with --ipc).");
                std::process::exit(1);
            };
            let req: IpcRequest = match serde_json::from_str(&raw_json) {
                Ok(r) => r,
                Err(err) => {
                    eprintln!("Invalid JSON for --ipc-call: {err}");
                    std::process::exit(2);
                }
            };
            match send_ipc_request(&sock, &req) {
                Ok(resp) => {
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&resp).unwrap_or_default()
                    );
                    std::process::exit(if resp.ok { 0 } else { 1 });
                }
                Err(err) => {
                    eprintln!("{err}");
                    std::process::exit(1);
                }
            }
        }

        Self {
            config_path,
            shell,
            working_dir,
            font_size,
            opacity,
            renderer_pref,
            ipc_enabled,
            language,
        }
    }

    pub fn load_config(&self) -> (Config, Option<PathBuf>) {
        let resolved_path = Config::resolve_config_path(self.config_path.as_deref());
        let mut cfg = Config::load(self.config_path.as_deref());
        self.apply_overrides(&mut cfg);
        (cfg, resolved_path)
    }

    pub fn apply_overrides(&self, cfg: &mut Config) {
        if let Some(ref shell) = self.shell {
            cfg.terminal.shell = shell.clone();
        }
        if let Some(size) = self.font_size {
            cfg.font.size = size;
        }
        if let Some(opacity) = self.opacity {
            cfg.window.opacity = opacity;
        }
        if let Some(pref) = self.renderer_pref {
            cfg.renderer.backend = match pref {
                RendererPreference::Auto => "auto",
                RendererPreference::Cpu => "cpu",
                RendererPreference::Gpu => "gpu",
            }
            .to_string();
        }
        if let Some(ipc) = self.ipc_enabled {
            cfg.ipc.enabled = ipc;
        }
        if let Some(ref lang) = self.language {
            cfg.window.language = lang.clone();
        }
    }
}
