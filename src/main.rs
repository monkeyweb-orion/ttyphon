mod clipboard;
mod config;
mod i18n;
mod input;
mod ipc;
mod mcp;
mod menu;
mod preferences;
mod pty;
mod renderer;
mod terminal;
mod workspace;

use std::fs;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use serde_json::json;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{CursorIcon, Window, WindowAttributes, WindowId};

use crate::clipboard::{encode_paste, ClipboardManager};
use crate::config::{Config, DEFAULT_CONFIG_TOML};
use crate::i18n::Locale;
use crate::input::{encode_mouse_event, mouse_button_code, translate_key, InputAction};
use crate::ipc::{
    discover_active_socket, send_ipc_request, shell_integration_script, IncomingIpc, IpcRequest,
    IpcResponse, IpcServer,
};
use crate::menu::{MenuAction, MenuClickResult, MenuState, MENU_CATEGORY_COUNT};
use crate::preferences::{PrefOutcome, PreferencesState};
use crate::pty::Pty;
use crate::renderer::{
    compute_grid_size, create_window_and_renderer, pixel_to_cell_in_rect, PaneRenderView,
    RenderFrame, Renderer, RendererOptions, RendererPreference, SearchOverlay, TabBarItem,
    DIVIDER_PX,
};
use crate::terminal::palette::Palette;
use crate::terminal::selection::SelectionMode;
use crate::terminal::{MouseMode, SearchMatch, Terminal};
use crate::workspace::{Pane, PaneId, Rect, SplitDirection, Workspace};

const MULTI_CLICK_WINDOW: Duration = Duration::from_millis(400);
const CONFIG_POLL_INTERVAL: Duration = Duration::from_millis(500);
const SYNC_OUTPUT_MAX_WAIT: Duration = Duration::from_millis(100);
const NOTIFICATION_COOLDOWN: Duration = Duration::from_millis(1500);

#[derive(Debug)]
enum AppEvent {
    PtyOutput { pane_id: PaneId, bytes: Vec<u8> },
    PaneExited { pane_id: PaneId },
    ConfigReloaded(Config),
    Ipc(IncomingIpc),
}

struct CliOverrides {
    config_path: Option<PathBuf>,
    shell: Option<String>,
    font_size: Option<f32>,
    renderer_pref: Option<RendererPreference>,
    ipc_enabled: Option<bool>,
    language: Option<String>,
}

impl CliOverrides {
    fn from_args() -> Self {
        let mut args = std::env::args().skip(1);
        let mut config_path = None;
        let mut shell = None;
        let mut font_size = None;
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
                "--font-size" => {
                    if let Some(v) = args.next().and_then(|s| s.parse::<f32>().ok()) {
                        font_size = Some(v.clamp(8.0, 72.0));
                    }
                }
                "--cpu" => renderer_pref = Some(RendererPreference::Cpu),
                "--gpu" => renderer_pref = Some(RendererPreference::Gpu),
                "--lang" => {
                    language = args.next();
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
                               --font-size <PX>           Font size in pixels (default: 15)\n\
                               --lang <CODE>              UI language (auto|pt-BR|en-US|es-ES|fr-FR|de-DE)\n\
                               --gpu                      Force OpenGL GPU renderer\n\
                               --cpu                      Force CPU softbuffer renderer\n\
                               --ipc                      Enable local Unix socket IPC (0600)\n\
                               --mcp                      Run built-in MCP stdio server for AI clients\n\
                               --ipc-call <JSON>          Send a single IPC JSON request and print reply\n\
                               --socket <PATH>            Explicit IPC socket path for --mcp / --ipc-call\n\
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
            font_size,
            renderer_pref,
            ipc_enabled,
            language,
        }
    }

    fn load_config(&self) -> (Config, Option<PathBuf>) {
        let resolved_path = Config::resolve_config_path(self.config_path.as_deref());
        let mut cfg = Config::load(self.config_path.as_deref());
        self.apply_overrides(&mut cfg);
        (cfg, resolved_path)
    }

    fn apply_overrides(&self, cfg: &mut Config) {
        if let Some(ref shell) = self.shell {
            cfg.terminal.shell = shell.clone();
        }
        if let Some(size) = self.font_size {
            cfg.font.size = size;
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

#[derive(Default)]
struct SearchState {
    active: bool,
    query: String,
    matches: Vec<SearchMatch>,
    current_idx: usize,
}

impl SearchState {
    fn clear(&mut self) {
        self.active = false;
        self.query.clear();
        self.matches.clear();
        self.current_idx = 0;
    }
}

struct App {
    cli: CliOverrides,
    config: Config,
    config_path: Option<PathBuf>,
    locale: Locale,
    palette: Palette,
    proxy: EventLoopProxy<AppEvent>,
    clipboard: ClipboardManager,
    window: Option<Arc<Window>>,
    renderer: Option<Box<dyn Renderer>>,
    ipc_server: Option<IpcServer>,
    workspace: Workspace,
    menu: MenuState,
    preferences: PreferencesState,
    search: SearchState,
    modifiers: ModifiersState,

    // Synchronized output (?2026) redraw batching & notification rate limit
    sync_started_at: Option<Instant>,
    last_notification_at: Option<Instant>,

    // Pointer / selection / mouse tracking state
    cursor_px: (f64, f64),
    cursor_icon: CursorIcon,
    selecting_pane: Option<PaneId>,
    active_mouse_button: Option<u8>,
    last_reported_cell: Option<(usize, usize)>,
    last_click_time: Option<Instant>,
    last_click_cell: Option<(PaneId, usize, usize)>,
    click_count: u8,
}

impl App {
    fn new(
        cli: CliOverrides,
        config: Config,
        config_path: Option<PathBuf>,
        proxy: EventLoopProxy<AppEvent>,
    ) -> Self {
        let locale = Locale::resolve(&config.window.language);
        let palette = config.build_palette();
        let show_menu_bar = config.window.show_menu_bar;
        Self {
            cli,
            config,
            config_path,
            locale,
            palette,
            proxy,
            clipboard: ClipboardManager::new(),
            window: None,
            renderer: None,
            ipc_server: None,
            workspace: Workspace::new(),
            menu: MenuState::new(show_menu_bar),
            preferences: PreferencesState::default(),
            search: SearchState::default(),
            modifiers: ModifiersState::empty(),
            sync_started_at: None,
            last_notification_at: None,
            cursor_px: (0.0, 0.0),
            cursor_icon: CursorIcon::Text,
            selecting_pane: None,
            active_mouse_button: None,
            last_reported_cell: None,
            last_click_time: None,
            last_click_cell: None,
            click_count: 0,
        }
    }

    fn menu_bar_height(&self) -> u32 {
        let cell_h = self
            .renderer
            .as_ref()
            .map(|r| r.cell_size().1)
            .unwrap_or(16);
        self.menu.bar_height(cell_h)
    }

    fn tab_bar_height(&self) -> u32 {
        if self.workspace.tabs.len() <= 1 {
            return 0;
        }
        let cell_h = self
            .renderer
            .as_ref()
            .map(|r| r.cell_size().1)
            .unwrap_or(16);
        cell_h + 10
    }

    fn window_size_px(&self) -> (u32, u32) {
        self.window
            .as_ref()
            .map(|win| {
                let s = win.inner_size();
                (s.width.max(1), s.height.max(1))
            })
            .unwrap_or((self.config.window.width, self.config.window.height))
    }

    fn workspace_bounds(&self) -> Rect {
        let (w, h) = self.window_size_px();
        let top = self.menu_bar_height() + self.tab_bar_height();
        Rect::new(0, top, w, h.saturating_sub(top).max(1))
    }

    fn start_ipc_if_enabled(&mut self) {
        if !self.config.ipc.enabled || self.ipc_server.is_some() {
            return;
        }
        let proxy = self.proxy.clone();
        match IpcServer::start(move |incoming| proxy.send_event(AppEvent::Ipc(incoming)).is_ok()) {
            Ok(server) => {
                eprintln!("ttyphon IPC socket: {}", server.socket_path().display());
                self.ipc_server = Some(server);
            }
            Err(err) => {
                eprintln!("Warning: could not start IPC server: {err}");
            }
        }
    }

    fn spawn_pane(&mut self, cols: usize, rows: usize) -> Result<Pane, String> {
        let pane_id = self.workspace.alloc_pane_id();
        let sock_str = self
            .ipc_server
            .as_ref()
            .and_then(|s| s.socket_path().to_str())
            .map(str::to_string);

        let pty = Pty::spawn(
            cols as u16,
            rows as u16,
            self.config.shell_override(),
            sock_str.as_deref(),
        )
        .map_err(|e| format!("Failed to spawn PTY: {e}"))?;

        let mut reader = pty
            .try_clone_reader()
            .map_err(|e| format!("Failed to clone PTY reader fd: {e}"))?;
        let proxy = self.proxy.clone();

        thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => {
                        let _ = proxy.send_event(AppEvent::PaneExited { pane_id });
                        break;
                    }
                    Ok(n) => {
                        if proxy
                            .send_event(AppEvent::PtyOutput {
                                pane_id,
                                bytes: buf[..n].to_vec(),
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => {
                        let _ = proxy.send_event(AppEvent::PaneExited { pane_id });
                        break;
                    }
                }
            }
        });

        let mut terminal = Terminal::with_options(
            cols,
            rows,
            self.config.terminal.scrollback,
            self.palette.clone(),
        );
        terminal.title = self.config.window.title.clone();

        Ok(Pane {
            id: pane_id,
            pty,
            terminal,
        })
    }

    fn spawn_config_watcher(&self) {
        let Some(path) = self.config_path.clone() else {
            return;
        };
        let proxy = self.proxy.clone();

        thread::spawn(move || {
            let stat = |p: &PathBuf| -> Option<(SystemTime, u64)> {
                let m = fs::metadata(p).ok()?;
                Some((m.modified().ok()?, m.len()))
            };

            let mut last_sig = stat(&path);
            loop {
                thread::sleep(CONFIG_POLL_INTERVAL);
                let current_sig = stat(&path);
                if current_sig.is_some() && current_sig != last_sig {
                    last_sig = current_sig;
                    let reloaded = Config::load(Some(path.as_path()));
                    if proxy.send_event(AppEvent::ConfigReloaded(reloaded)).is_err() {
                        break;
                    }
                }
            }
        });
    }

    fn sync_all_panes_to_layout(&mut self) {
        let Some(ref renderer) = self.renderer else {
            return;
        };
        let (cell_w, cell_h) = renderer.cell_size();
        let (pad_x, pad_y) = renderer.padding();
        let bounds = self.workspace_bounds();

        let layouts: Vec<(PaneId, Rect)> = self
            .workspace
            .tabs
            .iter()
            .flat_map(|tab| tab.layout(bounds, DIVIDER_PX).0)
            .collect();

        for (pane_id, rect) in layouts {
            let (cols, rows) = compute_grid_size(rect.w, rect.h, cell_w, cell_h, pad_x, pad_y);
            if let Some(pane) = self.workspace.panes.get_mut(&pane_id) {
                if cols != pane.terminal.cols() || rows != pane.terminal.rows() {
                    pane.terminal.resize(cols, rows);
                    let _ = pane.pty.resize(
                        cols as u16,
                        rows as u16,
                        rect.w.min(u16::MAX as u32) as u16,
                        rect.h.min(u16::MAX as u32) as u16,
                    );
                }
            }
        }
    }

    fn update_window_title(&self) {
        if let (Some(window), Some(pane)) = (self.window.as_ref(), self.workspace.active_pane()) {
            window.set_title(&pane.terminal.title);
        }
    }

    fn emit_desktop_notification(&mut self, title: &str, body: &str) {
        let now = Instant::now();
        if let Some(last) = self.last_notification_at {
            if now.duration_since(last) < NOTIFICATION_COOLDOWN {
                return;
            }
        }
        self.last_notification_at = Some(now);
        send_desktop_notification(title, body);
    }

    fn hit_test_pane(&self, px: f64, py: f64) -> Option<(PaneId, Rect)> {
        let tab = self.workspace.active_tab()?;
        let bounds = self.workspace_bounds();
        let (rects, _) = tab.layout(bounds, DIVIDER_PX);
        rects.into_iter().find(|(_, r)| r.contains(px, py))
    }

    fn cell_at_cursor(&self, pane_id: PaneId, rect: Rect) -> Option<(usize, usize)> {
        let renderer = self.renderer.as_ref()?;
        let pane = self.workspace.panes.get(&pane_id)?;
        let (cell_w, cell_h) = renderer.cell_size();
        let (pad_x, pad_y) = renderer.padding();
        Some(pixel_to_cell_in_rect(
            self.cursor_px.0,
            self.cursor_px.1,
            rect,
            cell_w,
            cell_h,
            pad_x,
            pad_y,
            pane.terminal.cols(),
            pane.terminal.rows(),
        ))
    }

    fn hyperlink_under_cursor(&self) -> Option<String> {
        let (pane_id, rect) = self.hit_test_pane(self.cursor_px.0, self.cursor_px.1)?;
        let (col, row) = self.cell_at_cursor(pane_id, rect)?;
        self.workspace
            .panes
            .get(&pane_id)?
            .terminal
            .hyperlink_at(row, col)
    }

    fn update_cursor_icon(&mut self) {
        let top_chrome = (self.menu_bar_height() + self.tab_bar_height()) as f64;
        let desired =
            if self.preferences.open || self.menu.is_popup_open() || self.cursor_px.1 < top_chrome {
                CursorIcon::Default
            } else if self.modifiers.control_key() && self.hyperlink_under_cursor().is_some() {
                CursorIcon::Pointer
            } else {
                CursorIcon::Text
            };
        if desired != self.cursor_icon {
            self.cursor_icon = desired;
            if let Some(ref window) = self.window {
                window.set_cursor(desired);
            }
        }
    }

    fn open_preferences(&mut self) {
        self.menu.close_popups();
        self.search.clear();
        let fonts = self
            .renderer
            .as_ref()
            .map(|r| r.list_monospace_families())
            .unwrap_or_default();
        self.preferences.open_with_fonts(fonts);
        self.update_cursor_icon();
        self.request_redraw();
    }

    fn apply_live_preferences(&mut self) {
        self.locale = Locale::resolve(&self.config.window.language);
        let new_palette = self.config.build_palette();
        self.palette = new_palette.clone();
        for pane in self.workspace.panes.values_mut() {
            pane.terminal.palette = new_palette.clone();
            pane.terminal.set_max_scrollback(self.config.terminal.scrollback);
            pane.terminal.dirty = true;
        }

        self.menu.show_bar = self.config.window.show_menu_bar;

        if let Some(ref mut renderer) = self.renderer {
            renderer.set_padding(self.config.window.padding_x, self.config.window.padding_y);
            renderer.set_font_size(self.config.font.size);
            renderer.set_font_family(self.config.font_family_override());
        }

        if self.config.ipc.enabled {
            self.start_ipc_if_enabled();
        } else if self.ipc_server.is_some() {
            self.ipc_server = None;
            eprintln!("ttyphon IPC socket stopped");
        }

        self.sync_all_panes_to_layout();
        self.request_redraw();
    }

    fn save_preferences(&mut self) {
        let s = self.locale.strings();
        match self.config.save(self.config_path.as_deref()) {
            Ok(path) => {
                self.preferences.status_msg = Some(s.msg_saved_toml.to_string());
                eprintln!("ttyphon: preferences saved to {}", path.display());
            }
            Err(err) => {
                self.preferences.status_msg = Some(format!("{}: {err}", s.msg_error_prefix));
            }
        }
        self.request_redraw();
    }

    fn handle_preferences_key(&mut self, event: &KeyEvent) {
        let ctrl = self.modifiers.control_key();
        if ctrl {
            if let Key::Character(ref s) = event.logical_key {
                if s.eq_ignore_ascii_case("s") {
                    self.save_preferences();
                    return;
                }
            }
        }
        match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                self.preferences.close();
                self.update_cursor_icon();
                self.request_redraw();
            }
            Key::Named(NamedKey::ArrowDown) => {
                self.preferences.move_selection(1);
                self.request_redraw();
            }
            Key::Named(NamedKey::ArrowUp) => {
                self.preferences.move_selection(-1);
                self.request_redraw();
            }
            Key::Named(NamedKey::ArrowLeft)
                if self.preferences.adjust_selected(-1, &mut self.config)
                    == PrefOutcome::ConfigChanged =>
            {
                self.apply_live_preferences();
            }
            Key::Named(NamedKey::ArrowRight)
            | Key::Named(NamedKey::Enter)
            | Key::Named(NamedKey::Space)
                if self.preferences.adjust_selected(1, &mut self.config)
                    == PrefOutcome::ConfigChanged =>
            {
                self.apply_live_preferences();
            }
            _ => {}
        }
    }

    fn execute_menu_action(&mut self, action: MenuAction, event_loop: &ActiveEventLoop) {
        match action {
            MenuAction::NewTab => {
                let bounds = self.workspace_bounds();
                let (cell_w, cell_h) = self
                    .renderer
                    .as_ref()
                    .map(|r| r.cell_size())
                    .unwrap_or((8, 16));
                let (pad_x, pad_y) = self
                    .renderer
                    .as_ref()
                    .map(|r| r.padding())
                    .unwrap_or((8, 8));
                let (cols, rows) =
                    compute_grid_size(bounds.w, bounds.h, cell_w, cell_h, pad_x, pad_y);
                if let Ok(pane) = self.spawn_pane(cols, rows) {
                    self.workspace.add_tab(pane);
                    self.search.clear();
                    self.sync_all_panes_to_layout();
                    self.update_window_title();
                    self.request_redraw();
                }
            }
            MenuAction::SplitHorizontal => {
                if let Ok(pane) = self.spawn_pane(80, 24) {
                    if self
                        .workspace
                        .split_active_pane(pane, SplitDirection::Horizontal)
                    {
                        self.search.clear();
                        self.sync_all_panes_to_layout();
                        self.update_window_title();
                        self.request_redraw();
                    }
                }
            }
            MenuAction::SplitVertical => {
                if let Ok(pane) = self.spawn_pane(80, 24) {
                    if self
                        .workspace
                        .split_active_pane(pane, SplitDirection::Vertical)
                    {
                        self.search.clear();
                        self.sync_all_panes_to_layout();
                        self.update_window_title();
                        self.request_redraw();
                    }
                }
            }
            MenuAction::ClosePane => {
                if let Some(active_id) = self.workspace.active_pane_id() {
                    let empty = self.workspace.remove_pane(active_id);
                    if empty {
                        event_loop.exit();
                        return;
                    }
                    self.search.clear();
                    self.sync_all_panes_to_layout();
                    self.update_window_title();
                    self.request_redraw();
                }
            }
            MenuAction::Quit => {
                event_loop.exit();
            }
            MenuAction::Copy => {
                let selected = self
                    .workspace
                    .active_pane()
                    .and_then(|p| p.terminal.selected_text());
                if let Some(text) = selected {
                    self.clipboard.set_clipboard(&text);
                    self.clipboard.set_primary(&text);
                }
            }
            MenuAction::Paste => {
                if let Some(text) = self.clipboard.get_clipboard() {
                    self.paste_text(&text);
                }
            }
            MenuAction::CopyLastCommand => {
                let snapshot = self
                    .workspace
                    .active_pane()
                    .and_then(|p| p.terminal.last_command_snapshot());
                if let Some(snap) = snapshot {
                    let mut formatted = format!("$ {}\n{}", snap.command, snap.output);
                    if let Some(code) = snap.exit_code {
                        formatted.push_str(&format!("\n[exit code: {code}]"));
                    }
                    self.clipboard.set_clipboard(&formatted);
                    self.clipboard.set_primary(&formatted);
                }
            }
            MenuAction::ToggleSearch => {
                self.search.active = !self.search.active;
                if self.search.active {
                    self.search.query.clear();
                    self.search.matches.clear();
                    self.search.current_idx = 0;
                }
                self.request_redraw();
            }
            MenuAction::ClearScreen => {
                if let Some(pane) = self.workspace.active_pane_mut() {
                    pane.terminal.reset_viewport();
                    let _ = pane.pty.write_all(b"\x0c");
                }
                self.request_redraw();
            }
            MenuAction::ZoomIn => {
                if let Some(ref mut renderer) = self.renderer {
                    let next = renderer.font_size() + 1.5;
                    renderer.set_font_size(next);
                }
                self.sync_all_panes_to_layout();
                self.request_redraw();
            }
            MenuAction::ZoomOut => {
                if let Some(ref mut renderer) = self.renderer {
                    let next = renderer.font_size() - 1.5;
                    renderer.set_font_size(next);
                }
                self.sync_all_panes_to_layout();
                self.request_redraw();
            }
            MenuAction::ZoomReset => {
                if let Some(ref mut renderer) = self.renderer {
                    renderer.set_font_size(self.config.font.size);
                }
                self.sync_all_panes_to_layout();
                self.request_redraw();
            }
            MenuAction::ToggleMenuBar => {
                self.menu.show_bar = !self.menu.show_bar;
                self.menu.close_popups();
                self.sync_all_panes_to_layout();
                self.request_redraw();
            }
            MenuAction::ResetTerminal => {
                if let Some(pane) = self.workspace.active_pane_mut() {
                    pane.terminal.process_bytes(b"\x1bc");
                }
                self.request_redraw();
            }
            MenuAction::ToggleIpc => {
                if self.ipc_server.is_some() {
                    self.ipc_server = None;
                    self.config.ipc.enabled = false;
                    eprintln!("ttyphon IPC socket stopped");
                } else {
                    self.config.ipc.enabled = true;
                    self.start_ipc_if_enabled();
                }
                self.request_redraw();
            }
            MenuAction::OpenPreferences => {
                self.open_preferences();
            }
        }
    }

    fn handle_menu_key(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        let s = self.locale.strings();
        match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                self.menu.close_popups();
                self.request_redraw();
            }
            Key::Named(NamedKey::ArrowDown) => {
                self.menu.move_selection(s, 1);
                self.request_redraw();
            }
            Key::Named(NamedKey::ArrowUp) => {
                self.menu.move_selection(s, -1);
                self.request_redraw();
            }
            Key::Named(NamedKey::ArrowRight) => {
                if let Some(idx) = self.menu.open_bar_idx {
                    self.menu.open_bar_idx = Some((idx + 1) % MENU_CATEGORY_COUNT);
                    self.menu.hovered_popup_idx = None;
                    self.request_redraw();
                }
            }
            Key::Named(NamedKey::ArrowLeft) => {
                if let Some(idx) = self.menu.open_bar_idx {
                    self.menu.open_bar_idx =
                        Some((idx + MENU_CATEGORY_COUNT - 1) % MENU_CATEGORY_COUNT);
                    self.menu.hovered_popup_idx = None;
                    self.request_redraw();
                }
            }
            Key::Named(NamedKey::Enter) => {
                if let Some(action) = self.menu.activate_selected(s) {
                    self.execute_menu_action(action, event_loop);
                } else {
                    self.menu.close_popups();
                    self.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn should_forward_mouse(&self, pane_id: PaneId) -> bool {
        let Some(pane) = self.workspace.panes.get(&pane_id) else {
            return false;
        };
        pane.terminal.modes.mouse_mode != MouseMode::None && !self.modifiers.shift_key()
    }

    fn paste_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(pane) = self.workspace.active_pane_mut() {
            let bracketed = pane.terminal.modes.bracketed_paste;
            pane.terminal.reset_viewport();
            let payload = encode_paste(text, bracketed);
            let _ = pane.pty.write_all(&payload);
        }
        self.request_redraw();
    }

    fn refresh_search(&mut self, jump_to_last: bool) {
        if !self.search.active {
            return;
        }
        if let Some(pane) = self.workspace.active_pane_mut() {
            self.search.matches = pane.terminal.search(&self.search.query);
            if self.search.matches.is_empty() {
                self.search.current_idx = 0;
            } else {
                if jump_to_last {
                    self.search.current_idx = self.search.matches.len() - 1;
                } else {
                    self.search.current_idx = self
                        .search
                        .current_idx
                        .min(self.search.matches.len() - 1);
                }
                let target_row = self.search.matches[self.search.current_idx].abs_row;
                pane.terminal.scroll_to_abs_row(target_row);
            }
        }
    }

    fn step_search(&mut self, forward: bool) {
        if self.search.matches.is_empty() {
            return;
        }
        let len = self.search.matches.len();
        if forward {
            self.search.current_idx = (self.search.current_idx + 1) % len;
        } else {
            self.search.current_idx = (self.search.current_idx + len - 1) % len;
        }
        let target_row = self.search.matches[self.search.current_idx].abs_row;
        if let Some(pane) = self.workspace.active_pane_mut() {
            pane.terminal.scroll_to_abs_row(target_row);
        }
    }

    fn handle_search_key(&mut self, event: &KeyEvent) {
        let ctrl = self.modifiers.control_key();
        let shift = self.modifiers.shift_key();

        if ctrl && shift {
            if let Key::Character(ref s) = event.logical_key {
                if s.eq_ignore_ascii_case("f") {
                    self.search.clear();
                    self.request_redraw();
                    return;
                }
            }
        }

        match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                self.search.clear();
                self.request_redraw();
            }
            Key::Named(NamedKey::Enter) | Key::Named(NamedKey::F3) => {
                self.step_search(!shift);
                self.request_redraw();
            }
            Key::Named(NamedKey::Backspace) => {
                self.search.query.pop();
                self.refresh_search(true);
                self.request_redraw();
            }
            _ => {
                if !ctrl && !self.modifiers.alt_key() {
                    if let Some(ref text) = event.text {
                        let filtered: String = text.chars().filter(|c| !c.is_control()).collect();
                        if !filtered.is_empty() {
                            self.search.query.push_str(&filtered);
                            self.refresh_search(true);
                            self.request_redraw();
                        }
                    }
                }
            }
        }
    }

    fn handle_ipc_request(&mut self, req: IpcRequest) -> IpcResponse {
        let resolve_pane_id = |requested: Option<u64>, ws: &Workspace| -> Option<PaneId> {
            requested.or_else(|| ws.active_pane_id())
        };

        match req.method.as_str() {
            "ping" => IpcResponse::ok(json!({
                "name": "ttyphon",
                "version": env!("CARGO_PKG_VERSION"),
                "pid": std::process::id(),
            })),
            "list_panes" => {
                let active_id = self.workspace.active_pane_id();
                let mut list = Vec::new();
                for (tab_idx, tab) in self.workspace.tabs.iter().enumerate() {
                    for pid in tab.pane_ids() {
                        if let Some(pane) = self.workspace.panes.get(&pid) {
                            list.push(json!({
                                "pane_id": pid,
                                "tab_index": tab_idx,
                                "active": Some(pid) == active_id && tab_idx == self.workspace.active_tab,
                                "title": pane.terminal.title,
                                "cwd": pane.terminal.cwd,
                                "cols": pane.terminal.cols(),
                                "rows": pane.terminal.rows(),
                            }));
                        }
                    }
                }
                IpcResponse::ok(json!({ "panes": list }))
            }
            "read_screen" => {
                let Some(pid) = resolve_pane_id(req.pane_id, &self.workspace) else {
                    return IpcResponse::err("No active pane");
                };
                let Some(pane) = self.workspace.panes.get(&pid) else {
                    return IpcResponse::err(format!("Pane {pid} not found"));
                };
                IpcResponse::ok(json!({
                    "pane_id": pid,
                    "cwd": pane.terminal.cwd,
                    "text": pane.terminal.read_screen_text(),
                }))
            }
            "read_scrollback" => {
                let Some(pid) = resolve_pane_id(req.pane_id, &self.workspace) else {
                    return IpcResponse::err("No active pane");
                };
                let Some(pane) = self.workspace.panes.get(&pid) else {
                    return IpcResponse::err(format!("Pane {pid} not found"));
                };
                let lines = req.lines.unwrap_or(200).min(10_000);
                IpcResponse::ok(json!({
                    "pane_id": pid,
                    "cwd": pane.terminal.cwd,
                    "lines": lines,
                    "text": pane.terminal.read_scrollback_text(lines),
                }))
            }
            "last_command" => {
                let Some(pid) = resolve_pane_id(req.pane_id, &self.workspace) else {
                    return IpcResponse::err("No active pane");
                };
                let Some(pane) = self.workspace.panes.get(&pid) else {
                    return IpcResponse::err(format!("Pane {pid} not found"));
                };
                match pane.terminal.last_command_snapshot() {
                    Some(snap) => IpcResponse::ok(json!({
                        "pane_id": pid,
                        "command": snap.command,
                        "output": snap.output,
                        "exit_code": snap.exit_code,
                        "cwd": snap.cwd,
                    })),
                    None => IpcResponse::ok(json!({
                        "pane_id": pid,
                        "command": null,
                        "output": pane.terminal.read_screen_text(),
                        "exit_code": null,
                        "cwd": pane.terminal.cwd,
                        "note": "No OSC 133 command block yet. Enable shell integration with: eval \"$(ttyphon --shell-integration bash)\""
                    })),
                }
            }
            "send_text" => {
                let Some(text) = req.text else {
                    return IpcResponse::err("Missing 'text' field");
                };
                let Some(pid) = resolve_pane_id(req.pane_id, &self.workspace) else {
                    return IpcResponse::err("No active pane");
                };
                let execute = req.execute.unwrap_or(false);
                if execute && !self.config.ipc.allow_execute {
                    return IpcResponse::err(
                        "Remote execution disabled. Set [ipc] allow_execute = true in ttyphon.toml to allow execute=true.",
                    );
                }
                let Some(pane) = self.workspace.panes.get_mut(&pid) else {
                    return IpcResponse::err(format!("Pane {pid} not found"));
                };
                // Sanitize control characters unless execute is explicitly allowed
                let payload = if execute {
                    let mut s = text;
                    if !s.ends_with('\r') && !s.ends_with('\n') {
                        s.push('\r');
                    }
                    s.replace('\n', "\r")
                } else {
                    text.chars()
                        .map(|c| match c {
                            '\r' | '\n' => ' ',
                            _ => c,
                        })
                        .filter(|&c| !c.is_control() || c == '\t')
                        .collect()
                };
                if let Err(err) = pane.pty.write_all(payload.as_bytes()) {
                    return IpcResponse::err(format!("Failed writing to PTY: {err}"));
                }
                self.request_redraw();
                IpcResponse::ok(json!({ "pane_id": pid, "executed": execute }))
            }
            "new_tab" => {
                let bounds = self.workspace_bounds();
                let (cell_w, cell_h) = self
                    .renderer
                    .as_ref()
                    .map(|r| r.cell_size())
                    .unwrap_or((8, 16));
                let (pad_x, pad_y) = self
                    .renderer
                    .as_ref()
                    .map(|r| r.padding())
                    .unwrap_or((8, 8));
                let (cols, rows) =
                    compute_grid_size(bounds.w, bounds.h, cell_w, cell_h, pad_x, pad_y);
                match self.spawn_pane(cols, rows) {
                    Ok(pane) => {
                        let pid = pane.id;
                        self.workspace.add_tab(pane);
                        self.sync_all_panes_to_layout();
                        self.update_window_title();
                        self.request_redraw();
                        IpcResponse::ok(json!({ "pane_id": pid }))
                    }
                    Err(err) => IpcResponse::err(err),
                }
            }
            "split_pane" => {
                let dir = match req.direction.as_deref().unwrap_or("horizontal") {
                    "vertical" | "v" => SplitDirection::Vertical,
                    _ => SplitDirection::Horizontal,
                };
                match self.spawn_pane(80, 24) {
                    Ok(pane) => {
                        let pid = pane.id;
                        if self.workspace.split_active_pane(pane, dir) {
                            self.sync_all_panes_to_layout();
                            self.update_window_title();
                            self.request_redraw();
                            IpcResponse::ok(json!({ "pane_id": pid }))
                        } else {
                            IpcResponse::err("Failed to split active pane")
                        }
                    }
                    Err(err) => IpcResponse::err(err),
                }
            }
            "notify" => {
                let title = req.title.unwrap_or_else(|| "ttyphon".to_string());
                let body = req.body.unwrap_or_default();
                self.emit_desktop_notification(&title, &body);
                IpcResponse::ok(json!({ "notified": true }))
            }
            other => IpcResponse::err(format!("Unknown IPC method: {other}")),
        }
    }

    fn apply_hot_reloaded_config(&mut self, mut new_cfg: Config) {
        self.cli.apply_overrides(&mut new_cfg);

        let family_changed = new_cfg.font.family != self.config.font.family;
        let size_changed = (new_cfg.font.size - self.config.font.size).abs() > 0.01;
        let padding_changed = new_cfg.window.padding_x != self.config.window.padding_x
            || new_cfg.window.padding_y != self.config.window.padding_y;
        let menu_bar_changed = new_cfg.window.show_menu_bar != self.config.window.show_menu_bar;

        let new_palette = new_cfg.build_palette();
        self.palette = new_palette.clone();
        for pane in self.workspace.panes.values_mut() {
            pane.terminal.palette = new_palette.clone();
            pane.terminal.set_max_scrollback(new_cfg.terminal.scrollback);
            pane.terminal.dirty = true;
        }

        if let Some(ref mut renderer) = self.renderer {
            if padding_changed {
                renderer.set_padding(new_cfg.window.padding_x, new_cfg.window.padding_y);
            }
            if size_changed {
                renderer.set_font_size(new_cfg.font.size);
            }
            if family_changed {
                renderer.set_font_family(new_cfg.font_family_override());
            }
        }

        if menu_bar_changed {
            self.menu.show_bar = new_cfg.window.show_menu_bar;
            self.menu.close_popups();
        }
        self.locale = Locale::resolve(&new_cfg.window.language);
        self.config = new_cfg;
        if self.config.ipc.enabled {
            self.start_ipc_if_enabled();
        }
        if size_changed || padding_changed || family_changed || menu_bar_changed {
            self.sync_all_panes_to_layout();
        }
        eprintln!("ttyphon: config hot-reloaded");
        self.request_redraw();
    }

    fn request_redraw(&self) {
        if let Some(ref window) = self.window {
            window.request_redraw();
        }
    }
}

fn open_url(url: &str) {
    let lower = url.to_ascii_lowercase();
    if url.len() > 2048
        || url.chars().any(|c| c.is_control() || c.is_whitespace())
        || !(lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("mailto:"))
    {
        return;
    }
    let url_owned = url.to_string();
    thread::spawn(move || {
        if let Ok(mut child) = Command::new("xdg-open")
            .arg("--")
            .arg(&url_owned)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            let _ = child.wait();
        }
    });
}

fn send_desktop_notification(title: &str, body: &str) {
    let clean_title: String = title
        .chars()
        .filter(|c| !c.is_control())
        .take(120)
        .collect();
    let clean_body: String = body
        .chars()
        .filter(|c| !c.is_control())
        .take(512)
        .collect();
    if clean_body.is_empty() {
        return;
    }
    thread::spawn(move || {
        if let Ok(mut child) = Command::new("notify-send")
            .arg("--app-name=ttyphon")
            .arg("--")
            .arg(&clean_title)
            .arg(&clean_body)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            let _ = child.wait();
        }
    });
}

impl ApplicationHandler<AppEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        self.start_ipc_if_enabled();

        let attrs = WindowAttributes::default()
            .with_title(self.config.window.title.clone())
            .with_inner_size(LogicalSize::new(
                self.config.window.width,
                self.config.window.height,
            ));

        let renderer_opts = RendererOptions {
            font_family: self.config.font_family_override().map(str::to_string),
            font_size: self.config.font.size,
            padding_x: self.config.window.padding_x,
            padding_y: self.config.window.padding_y,
            preference: self.config.renderer_preference(),
        };

        let (window, renderer) = match create_window_and_renderer(event_loop, attrs, &renderer_opts)
        {
            Ok(pair) => pair,
            Err(err) => {
                eprintln!("Failed to initialize window/renderer: {err}");
                event_loop.exit();
                return;
            }
        };
        window.set_cursor(CursorIcon::Text);

        let (cell_w, cell_h) = renderer.cell_size();
        let (pad_x, pad_y) = renderer.padding();
        self.renderer = Some(renderer);
        self.window = Some(window);

        let bounds = self.workspace_bounds();
        let (cols, rows) = compute_grid_size(bounds.w, bounds.h, cell_w, cell_h, pad_x, pad_y);

        eprintln!(
            "ttyphon started | renderer: {} | lang: {} | grid: {}x{} | cell: {}x{}px",
            self.renderer.as_ref().unwrap().backend_name(),
            self.locale.code(),
            cols,
            rows,
            cell_w,
            cell_h
        );

        match self.spawn_pane(cols, rows) {
            Ok(pane) => {
                self.workspace.add_tab(pane);
            }
            Err(err) => {
                eprintln!("{err}");
                event_loop.exit();
                return;
            }
        }

        self.spawn_config_watcher();
        self.request_redraw();
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: AppEvent) {
        match event {
            AppEvent::PtyOutput { pane_id, bytes } => {
                let mut osc_writes = Vec::new();
                let mut notifications = Vec::new();
                let mut title_changed = false;
                let mut sync_active = false;

                if let Some(pane) = self.workspace.panes.get_mut(&pane_id) {
                    pane.terminal.process_bytes(&bytes);
                    for resp in pane.terminal.take_responses() {
                        let _ = pane.pty.write_all(&resp);
                    }
                    osc_writes = pane.terminal.take_clipboard_writes();
                    notifications = pane.terminal.take_notifications();
                    sync_active = pane.terminal.modes.synchronized_output;
                    if pane.terminal.title_dirty {
                        pane.terminal.title_dirty = false;
                        title_changed = true;
                    }
                }

                if self.config.terminal.allow_osc52 {
                    for text in osc_writes {
                        self.clipboard.set_clipboard(&text);
                    }
                }
                if let Some(n) = notifications.into_iter().next() {
                    self.emit_desktop_notification(&n.title, &n.body);
                }

                if title_changed && self.workspace.active_pane_id() == Some(pane_id) {
                    self.update_window_title();
                }

                if self.search.active && self.workspace.active_pane_id() == Some(pane_id) {
                    self.refresh_search(false);
                }

                // Synchronized Output (?2026): defer redraw while batching, up to 100ms safety limit
                if sync_active {
                    let started = *self.sync_started_at.get_or_insert_with(Instant::now);
                    if started.elapsed() >= SYNC_OUTPUT_MAX_WAIT {
                        self.sync_started_at = Some(Instant::now());
                        self.request_redraw();
                    }
                } else {
                    self.sync_started_at = None;
                    self.request_redraw();
                }
            }
            AppEvent::PaneExited { pane_id } => {
                let empty = self.workspace.remove_pane(pane_id);
                if empty {
                    event_loop.exit();
                    return;
                }
                self.search.clear();
                self.sync_all_panes_to_layout();
                self.update_window_title();
                self.request_redraw();
            }
            AppEvent::ConfigReloaded(new_cfg) => {
                self.apply_hot_reloaded_config(new_cfg);
            }
            AppEvent::Ipc(incoming) => {
                let resp = self.handle_ipc_request(incoming.request);
                let _ = incoming.reply_tx.send(resp);
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
            }
            WindowEvent::ModifiersChanged(new_mods) => {
                self.modifiers = new_mods.state();
                self.update_cursor_icon();
            }
            WindowEvent::Resized(size) => {
                if size.width == 0 || size.height == 0 {
                    return;
                }
                if let Some(ref mut renderer) = self.renderer {
                    let _ = renderer.resize(size.width, size.height);
                }
                self.sync_all_panes_to_layout();
                self.request_redraw();
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(ref mut renderer) = self.renderer {
                    renderer.set_scale_factor(scale_factor as f32);
                }
                self.sync_all_panes_to_layout();
                self.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_px = (position.x, position.y);
                self.update_cursor_icon();

                let (win_w, win_h) = self.window_size_px();
                let (cell_w, cell_h) = self
                    .renderer
                    .as_ref()
                    .map(|r| r.cell_size())
                    .unwrap_or((8, 16));

                if self.preferences.open {
                    if self.preferences.on_cursor_move(
                        position.x,
                        position.y,
                        &self.config,
                        self.locale,
                        win_w,
                        win_h,
                        cell_w,
                        cell_h,
                    ) {
                        self.request_redraw();
                    }
                    return;
                }

                if self.menu.on_cursor_move(
                    self.locale.strings(),
                    position.x,
                    position.y,
                    win_w,
                    win_h,
                    cell_w,
                    cell_h,
                ) {
                    self.request_redraw();
                }
                if self.menu.is_popup_open() {
                    return;
                }

                if let Some(sel_pane_id) = self.selecting_pane {
                    if let Some(tab) = self.workspace.active_tab() {
                        let bounds = self.workspace_bounds();
                        let (rects, _) = tab.layout(bounds, DIVIDER_PX);
                        if let Some((_, rect)) = rects.into_iter().find(|(id, _)| *id == sel_pane_id)
                        {
                            if let Some((col, row)) = self.cell_at_cursor(sel_pane_id, rect) {
                                if let Some(pane) = self.workspace.panes.get_mut(&sel_pane_id) {
                                    pane.terminal.update_selection(row, col);
                                }
                                self.request_redraw();
                            }
                        }
                    }
                    return;
                }

                let Some((pane_id, rect)) = self.hit_test_pane(position.x, position.y) else {
                    return;
                };
                if !self.should_forward_mouse(pane_id) {
                    return;
                }
                let Some((col, row)) = self.cell_at_cursor(pane_id, rect) else {
                    return;
                };

                let Some(pane) = self.workspace.panes.get(&pane_id) else {
                    return;
                };
                let should_report = match pane.terminal.modes.mouse_mode {
                    MouseMode::ButtonEvent => self.active_mouse_button.is_some(),
                    MouseMode::AnyEvent => true,
                    _ => false,
                };

                if should_report && self.last_reported_cell != Some((col, row)) {
                    self.last_reported_cell = Some((col, row));
                    let btn = self.active_mouse_button.unwrap_or(3);
                    if let Some(bytes) = encode_mouse_event(
                        btn,
                        col,
                        row,
                        true,
                        true,
                        self.modifiers,
                        pane.terminal.modes.sgr_mouse,
                    ) {
                        let _ = pane.pty.write_all(&bytes);
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let (win_w, win_h) = self.window_size_px();
                let (cell_w, cell_h) = self
                    .renderer
                    .as_ref()
                    .map(|r| r.cell_size())
                    .unwrap_or((8, 16));

                // Preferences modal intercepts pointer clicks while open
                if self.preferences.open {
                    if button == MouseButton::Left && state == ElementState::Pressed {
                        match self.preferences.on_left_click(
                            self.cursor_px.0,
                            self.cursor_px.1,
                            &mut self.config,
                            self.locale,
                            win_w,
                            win_h,
                            cell_w,
                            cell_h,
                        ) {
                            PrefOutcome::ConfigChanged => self.apply_live_preferences(),
                            PrefOutcome::SaveRequested => self.save_preferences(),
                            PrefOutcome::CloseRequested => {
                                self.preferences.close();
                                self.update_cursor_icon();
                                self.request_redraw();
                            }
                            PrefOutcome::Redraw => self.request_redraw(),
                            PrefOutcome::None => {}
                        }
                    }
                    return;
                }

                // Left click hits menu bar / open dropdown / context popup first
                if button == MouseButton::Left && state == ElementState::Pressed {
                    match self.menu.on_left_click(
                        self.locale.strings(),
                        self.cursor_px.0,
                        self.cursor_px.1,
                        win_w,
                        win_h,
                        cell_w,
                        cell_h,
                    ) {
                        MenuClickResult::Trigger(action) => {
                            self.execute_menu_action(action, event_loop);
                            self.update_cursor_icon();
                            return;
                        }
                        MenuClickResult::Consumed => {
                            self.update_cursor_icon();
                            self.request_redraw();
                            return;
                        }
                        MenuClickResult::Ignored => {}
                    }
                }

                // Right click opens ttyphon's context menu (Shift+Right bypasses app mouse tracking)
                if button == MouseButton::Right && state == ElementState::Pressed {
                    let forward_to_app = self
                        .hit_test_pane(self.cursor_px.0, self.cursor_px.1)
                        .map(|(pid, _)| self.should_forward_mouse(pid))
                        .unwrap_or(false);
                    if !forward_to_app {
                        if let Some((pid, _)) =
                            self.hit_test_pane(self.cursor_px.0, self.cursor_px.1)
                        {
                            if let Some(tab) = self.workspace.active_tab_mut() {
                                tab.active_pane = pid;
                            }
                        }
                        self.menu
                            .open_context_menu(self.cursor_px.0, self.cursor_px.1);
                        self.update_cursor_icon();
                        self.request_redraw();
                        return;
                    }
                }

                let menu_h = self.menu_bar_height();
                let bar_h = self.tab_bar_height();
                if bar_h > 0
                    && self.cursor_px.1 >= menu_h as f64
                    && self.cursor_px.1 < (menu_h + bar_h) as f64
                {
                    if button == MouseButton::Left && state == ElementState::Pressed {
                        let tab_count = self.workspace.tabs.len();
                        let idx = ((self.cursor_px.0 / win_w as f64) * tab_count as f64) as usize;
                        self.workspace.select_tab(idx.min(tab_count - 1));
                        self.search.clear();
                        self.update_window_title();
                        self.request_redraw();
                    }
                    return;
                }

                // Ctrl + Left Click opens OSC 8 hyperlink or detected URL via xdg-open
                if button == MouseButton::Left
                    && state == ElementState::Pressed
                    && self.modifiers.control_key()
                {
                    if let Some(url) = self.hyperlink_under_cursor() {
                        open_url(&url);
                        return;
                    }
                }

                let Some((pane_id, rect)) = self.hit_test_pane(self.cursor_px.0, self.cursor_px.1)
                else {
                    if button == MouseButton::Left && state == ElementState::Released {
                        self.selecting_pane = None;
                    }
                    return;
                };

                if state == ElementState::Pressed {
                    if let Some(tab) = self.workspace.active_tab_mut() {
                        if tab.active_pane != pane_id {
                            tab.active_pane = pane_id;
                            self.search.clear();
                            self.update_window_title();
                            self.request_redraw();
                        }
                    }
                }

                let Some((col, row)) = self.cell_at_cursor(pane_id, rect) else {
                    return;
                };

                if self.should_forward_mouse(pane_id) {
                    if let Some(btn_code) = mouse_button_code(button) {
                        if let Some(pane) = self.workspace.panes.get(&pane_id) {
                            let mouse_mode = pane.terminal.modes.mouse_mode;
                            let sgr = pane.terminal.modes.sgr_mouse;
                            let pressed = state == ElementState::Pressed;
                            if pressed {
                                self.active_mouse_button = Some(btn_code);
                                self.last_reported_cell = Some((col, row));
                            } else {
                                self.active_mouse_button = None;
                                self.last_reported_cell = None;
                                if mouse_mode == MouseMode::X10 {
                                    return;
                                }
                            }
                            if let Some(bytes) = encode_mouse_event(
                                btn_code,
                                col,
                                row,
                                pressed,
                                false,
                                self.modifiers,
                                sgr,
                            ) {
                                let _ = pane.pty.write_all(&bytes);
                            }
                        }
                    }
                    return;
                }

                match (button, state) {
                    (MouseButton::Left, ElementState::Pressed) => {
                        let now = Instant::now();
                        let same_cell = self.last_click_cell == Some((pane_id, col, row));
                        let within_window = self
                            .last_click_time
                            .map(|t| now.duration_since(t) <= MULTI_CLICK_WINDOW)
                            .unwrap_or(false);

                        if same_cell && within_window {
                            self.click_count = (self.click_count % 3) + 1;
                        } else {
                            self.click_count = 1;
                        }
                        self.last_click_time = Some(now);
                        self.last_click_cell = Some((pane_id, col, row));

                        let mode = match self.click_count {
                            2 => SelectionMode::Word,
                            3 => SelectionMode::Line,
                            _ => SelectionMode::Char,
                        };

                        if let Some(pane) = self.workspace.panes.get_mut(&pane_id) {
                            pane.terminal.start_selection(row, col, mode);
                        }
                        self.selecting_pane = Some(pane_id);
                        self.request_redraw();
                    }
                    (MouseButton::Left, ElementState::Released) => {
                        if let Some(sel_id) = self.selecting_pane.take() {
                            let selected = self
                                .workspace
                                .panes
                                .get(&sel_id)
                                .and_then(|p| p.terminal.selected_text());
                            if let Some(text) = selected {
                                self.clipboard.set_primary(&text);
                            } else if let Some(pane) = self.workspace.panes.get_mut(&sel_id) {
                                pane.terminal.clear_selection();
                            }
                            self.request_redraw();
                        }
                    }
                    (MouseButton::Middle, ElementState::Pressed) => {
                        if let Some(text) = self.clipboard.get_primary() {
                            self.paste_text(&text);
                        }
                    }
                    _ => {}
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => (y * 3.0).round() as isize,
                    MouseScrollDelta::PixelDelta(pos) => (pos.y / 16.0).round() as isize,
                };
                if lines == 0 {
                    return;
                }

                let Some((pane_id, rect)) = self.hit_test_pane(self.cursor_px.0, self.cursor_px.1)
                else {
                    return;
                };

                if self.should_forward_mouse(pane_id) {
                    if let Some((col, row)) = self.cell_at_cursor(pane_id, rect) {
                        if let Some(pane) = self.workspace.panes.get(&pane_id) {
                            let btn = if lines > 0 { 64 } else { 65 };
                            let steps = lines.unsigned_abs().clamp(1, 5);
                            for _ in 0..steps {
                                if let Some(bytes) = encode_mouse_event(
                                    btn,
                                    col,
                                    row,
                                    true,
                                    false,
                                    self.modifiers,
                                    pane.terminal.modes.sgr_mouse,
                                ) {
                                    let _ = pane.pty.write_all(&bytes);
                                }
                            }
                        }
                    }
                    return;
                }

                if let Some(pane) = self.workspace.panes.get_mut(&pane_id) {
                    pane.terminal.scroll_viewport(lines);
                    self.request_redraw();
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed {
                    return;
                }

                if self.preferences.open {
                    self.handle_preferences_key(&event);
                    return;
                }

                if self.menu.is_popup_open() {
                    self.handle_menu_key(&event, event_loop);
                    return;
                }

                if self.search.active {
                    self.handle_search_key(&event);
                    return;
                }

                let modes = self
                    .workspace
                    .active_pane()
                    .map(|p| p.terminal.modes)
                    .unwrap_or_default();

                match translate_key(&event, self.modifiers, modes) {
                    InputAction::None => {}
                    InputAction::Copy => {
                        let selected = self
                            .workspace
                            .active_pane()
                            .and_then(|p| p.terminal.selected_text());
                        if let Some(text) = selected {
                            self.clipboard.set_clipboard(&text);
                            self.clipboard.set_primary(&text);
                        }
                    }
                    InputAction::CopyLastCommand => {
                        let snapshot = self
                            .workspace
                            .active_pane()
                            .and_then(|p| p.terminal.last_command_snapshot());
                        if let Some(snap) = snapshot {
                            let mut formatted = format!("$ {}\n{}", snap.command, snap.output);
                            if let Some(code) = snap.exit_code {
                                formatted.push_str(&format!("\n[exit code: {code}]"));
                            }
                            self.clipboard.set_clipboard(&formatted);
                            self.clipboard.set_primary(&formatted);
                        }
                    }
                    InputAction::Paste => {
                        if let Some(text) = self.clipboard.get_clipboard() {
                            self.paste_text(&text);
                        }
                    }
                    InputAction::ToggleSearch => {
                        self.search.active = !self.search.active;
                        if self.search.active {
                            self.search.query.clear();
                            self.search.matches.clear();
                            self.search.current_idx = 0;
                        }
                        self.request_redraw();
                    }
                    InputAction::OpenPreferences => {
                        self.open_preferences();
                    }
                    InputAction::NewTab => {
                        let bounds = self.workspace_bounds();
                        let (cell_w, cell_h) = self
                            .renderer
                            .as_ref()
                            .map(|r| r.cell_size())
                            .unwrap_or((8, 16));
                        let (pad_x, pad_y) = self
                            .renderer
                            .as_ref()
                            .map(|r| r.padding())
                            .unwrap_or((8, 8));
                        let (cols, rows) =
                            compute_grid_size(bounds.w, bounds.h, cell_w, cell_h, pad_x, pad_y);
                        if let Ok(pane) = self.spawn_pane(cols, rows) {
                            self.workspace.add_tab(pane);
                            self.search.clear();
                            self.sync_all_panes_to_layout();
                            self.update_window_title();
                            self.request_redraw();
                        }
                    }
                    InputAction::ClosePane => {
                        if let Some(active_id) = self.workspace.active_pane_id() {
                            let empty = self.workspace.remove_pane(active_id);
                            if empty {
                                event_loop.exit();
                                return;
                            }
                            self.search.clear();
                            self.sync_all_panes_to_layout();
                            self.update_window_title();
                            self.request_redraw();
                        }
                    }
                    InputAction::NextTab => {
                        self.workspace.next_tab();
                        self.search.clear();
                        self.update_window_title();
                        self.request_redraw();
                    }
                    InputAction::PrevTab => {
                        self.workspace.prev_tab();
                        self.search.clear();
                        self.update_window_title();
                        self.request_redraw();
                    }
                    InputAction::SelectTab(idx) => {
                        if self.workspace.tabs.len() > 1 {
                            self.workspace.select_tab(idx);
                            self.search.clear();
                            self.update_window_title();
                            self.request_redraw();
                        } else if let Some(pane) = self.workspace.active_pane() {
                            let digit = b'1' + (idx as u8);
                            let _ = pane.pty.write_all(&[0x1B, digit]);
                        }
                    }
                    InputAction::SplitPane(dir) => {
                        if let Ok(pane) = self.spawn_pane(80, 24) {
                            if self.workspace.split_active_pane(pane, dir) {
                                self.search.clear();
                                self.sync_all_panes_to_layout();
                                self.update_window_title();
                                self.request_redraw();
                            }
                        }
                    }
                    InputAction::FocusPane(dir) => {
                        let bounds = self.workspace_bounds();
                        if self.workspace.focus_neighbor(dir, bounds, DIVIDER_PX) {
                            self.search.clear();
                            self.update_window_title();
                            self.request_redraw();
                        }
                    }
                    InputAction::SendBytes(bytes) => {
                        if let Some(pane) = self.workspace.active_pane_mut() {
                            pane.terminal.reset_viewport();
                            pane.terminal.clear_selection();
                            let _ = pane.pty.write_all(&bytes);
                        }
                        self.request_redraw();
                    }
                    InputAction::ScrollUp(n) => {
                        if let Some(pane) = self.workspace.active_pane_mut() {
                            pane.terminal.scroll_viewport(n);
                            self.request_redraw();
                        }
                    }
                    InputAction::ScrollDown(n) => {
                        if let Some(pane) = self.workspace.active_pane_mut() {
                            pane.terminal.scroll_viewport(-n);
                            self.request_redraw();
                        }
                    }
                    InputAction::ZoomIn => {
                        if let Some(ref mut renderer) = self.renderer {
                            let next = renderer.font_size() + 1.5;
                            renderer.set_font_size(next);
                        }
                        self.sync_all_panes_to_layout();
                        self.request_redraw();
                    }
                    InputAction::ZoomOut => {
                        if let Some(ref mut renderer) = self.renderer {
                            let next = renderer.font_size() - 1.5;
                            renderer.set_font_size(next);
                        }
                        self.sync_all_panes_to_layout();
                        self.request_redraw();
                    }
                    InputAction::ZoomReset => {
                        if let Some(ref mut renderer) = self.renderer {
                            renderer.set_font_size(self.config.font.size);
                        }
                        self.sync_all_panes_to_layout();
                        self.request_redraw();
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                let Some(tab) = self.workspace.active_tab() else {
                    return;
                };
                let bar_h = self.tab_bar_height();
                let bounds = self.workspace_bounds();
                let (pane_rects, dividers) = tab.layout(bounds, DIVIDER_PX);
                let active_pane_id = tab.active_pane;

                let mut pane_views = Vec::with_capacity(pane_rects.len());
                for (id, rect) in &pane_rects {
                    if let Some(pane) = self.workspace.panes.get(id) {
                        let focused = *id == active_pane_id;
                        let (matches, cur_match) = if focused && self.search.active {
                            (
                                self.search.matches.as_slice(),
                                if self.search.matches.is_empty() {
                                    None
                                } else {
                                    Some(self.search.current_idx)
                                },
                            )
                        } else {
                            (&[][..], None)
                        };
                        pane_views.push(PaneRenderView {
                            terminal: &pane.terminal,
                            rect: *rect,
                            focused,
                            search_matches: matches,
                            current_match: cur_match,
                        });
                    }
                }

                let tab_titles: Vec<String> = self
                    .workspace
                    .tabs
                    .iter()
                    .map(|t| {
                        let count = t.pane_ids().len();
                        let base = self
                            .workspace
                            .panes
                            .get(&t.active_pane)
                            .map(|p| p.terminal.title.as_str())
                            .unwrap_or("ttyphon");
                        if count > 1 {
                            format!("{base} ({count})")
                        } else {
                            base.to_string()
                        }
                    })
                    .collect();

                let tab_items: Vec<TabBarItem<'_>> = tab_titles
                    .iter()
                    .enumerate()
                    .map(|(i, title)| TabBarItem {
                        title: title.as_str(),
                        active: i == self.workspace.active_tab,
                    })
                    .collect();

                let s = self.locale.strings();
                let search_overlay = if self.search.active {
                    Some(SearchOverlay {
                        prompt: s.search_prompt,
                        query: &self.search.query,
                        current_match: self.search.current_idx,
                        total_matches: self.search.matches.len(),
                    })
                } else {
                    None
                };

                let (win_w, win_h) = self.window_size_px();
                let (cell_w, cell_h) = self
                    .renderer
                    .as_ref()
                    .map(|r| r.cell_size())
                    .unwrap_or((8, 16));
                let menu_data = self.menu.compute_render_data(
                    s,
                    win_w,
                    win_h,
                    cell_w,
                    cell_h,
                    self.ipc_server.is_some(),
                );

                let prefs_data = if self.preferences.open {
                    Some(self.preferences.compute_render_data(
                        &self.config,
                        self.locale,
                        win_w,
                        win_h,
                        cell_w,
                        cell_h,
                    ))
                } else {
                    None
                };

                let frame = RenderFrame {
                    panes: &pane_views,
                    dividers: &dividers,
                    tabs: &tab_items,
                    tab_bar_y: menu_data.bar_height,
                    tab_bar_height: bar_h,
                    menu: Some(&menu_data),
                    preferences: prefs_data.as_ref(),
                    search: search_overlay,
                    palette: &self.palette,
                };

                if let Some(ref mut renderer) = self.renderer {
                    if let Err(err) = renderer.render(&frame) {
                        eprintln!("Render error: {err}");
                    }
                }
            }
            _ => {}
        }
    }
}

fn main() {
    let cli = CliOverrides::from_args();
    let (config, config_path) = cli.load_config();

    let event_loop = EventLoop::<AppEvent>::with_user_event()
        .build()
        .expect("Failed to create winit event loop");
    event_loop.set_control_flow(ControlFlow::Wait);

    let proxy = event_loop.create_proxy();
    let mut app = App::new(cli, config, config_path, proxy);
    if let Err(err) = event_loop.run_app(&mut app) {
        eprintln!("Event loop error: {err}");
    }
}
