mod events;
mod ipc_handler;

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use winit::dpi::{PhysicalPosition, PhysicalSize};
use winit::event_loop::EventLoopProxy;
use winit::keyboard::ModifiersState;
use winit::window::{CursorIcon, Window};

use crate::cli::CliOverrides;
use crate::clipboard::{encode_paste, ClipboardManager};
use crate::config::Config;
use crate::i18n::Locale;
use crate::ipc::{IncomingIpc, IpcServer};
use crate::menu::MenuState;
use crate::preferences::PreferencesState;
use crate::pty::Pty;
use crate::renderer::{compute_grid_size, pixel_to_cell_in_rect, Renderer, DIVIDER_PX};
use crate::terminal::palette::Palette;
use crate::terminal::{MouseMode, SearchMatch, Terminal};
use crate::workspace::{DividerHandle, Pane, PaneId, Rect, SplitDirection, Workspace};

pub(super) const MULTI_CLICK_WINDOW: Duration = Duration::from_millis(400);
pub(super) const DIVIDER_HIT_MARGIN_PX: u32 = 4;
const CONFIG_POLL_INTERVAL: Duration = Duration::from_millis(500);
pub(super) const SYNC_OUTPUT_MAX_WAIT: Duration = Duration::from_millis(100);
const NOTIFICATION_COOLDOWN: Duration = Duration::from_millis(1500);

#[derive(Debug)]
pub enum AppEvent {
    PtyOutput { pane_id: PaneId, bytes: Vec<u8> },
    PaneExited { pane_id: PaneId },
    ConfigReloaded(Config),
    Ipc(IncomingIpc),
}

#[derive(Default)]
pub(super) struct SearchState {
    pub active: bool,
    pub query: String,
    pub matches: Vec<SearchMatch>,
    pub current_idx: usize,
}

impl SearchState {
    pub fn clear(&mut self) {
        self.active = false;
        self.query.clear();
        self.matches.clear();
        self.current_idx = 0;
    }
}

#[derive(Debug, Default, Clone)]
pub(super) struct ImePreedit {
    pub text: String,
    #[allow(dead_code)]
    pub cursor: Option<(usize, usize)>,
}

pub struct App {
    pub(super) cli: CliOverrides,
    pub(super) config: Config,
    pub(super) config_path: Option<PathBuf>,
    pub(super) locale: Locale,
    pub(super) palette: Palette,
    pub(super) proxy: EventLoopProxy<AppEvent>,
    pub(super) clipboard: ClipboardManager,
    pub(super) window: Option<Arc<Window>>,
    pub(super) renderer: Option<Box<dyn Renderer>>,
    pub(super) ipc_server: Option<IpcServer>,
    pub(super) workspace: Workspace,
    pub(super) menu: MenuState,
    pub(super) preferences: PreferencesState,
    pub(super) search: SearchState,
    pub(super) modifiers: ModifiersState,

    // Window focus, cursor blink scheduler & IME composition state
    pub(super) window_focused: bool,
    pub(super) cursor_blink_on: bool,
    pub(super) next_blink_at: Option<Instant>,
    pub(super) ime_preedit: Option<ImePreedit>,
    pub(super) last_ime_cursor_area: Option<(i32, i32, u32, u32)>,

    // Synchronized output (?2026) redraw batching & notification rate limit
    pub(super) sync_started_at: Option<Instant>,
    pub(super) last_notification_at: Option<Instant>,

    // Pointer / selection / mouse tracking / split divider drag state
    pub(super) cursor_px: (f64, f64),
    pub(super) cursor_icon: CursorIcon,
    pub(super) selecting_pane: Option<PaneId>,
    pub(super) dragging_divider: Option<DividerHandle>,
    pub(super) last_divider_click: Option<(Vec<bool>, Instant)>,
    pub(super) active_mouse_button: Option<u8>,
    pub(super) last_reported_cell: Option<(usize, usize)>,
    pub(super) last_click_time: Option<Instant>,
    pub(super) last_click_cell: Option<(PaneId, usize, usize)>,
    pub(super) click_count: u8,
}

impl App {
    pub fn new(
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
            window_focused: true,
            cursor_blink_on: true,
            next_blink_at: None,
            ime_preedit: None,
            last_ime_cursor_area: None,
            sync_started_at: None,
            last_notification_at: None,
            cursor_px: (0.0, 0.0),
            cursor_icon: CursorIcon::Text,
            selecting_pane: None,
            dragging_divider: None,
            last_divider_click: None,
            active_mouse_button: None,
            last_reported_cell: None,
            last_click_time: None,
            last_click_cell: None,
            click_count: 0,
        }
    }

    pub(super) fn menu_bar_height(&self) -> u32 {
        let cell_h = self
            .renderer
            .as_ref()
            .map(|r| r.cell_size().1)
            .unwrap_or(16);
        self.menu.bar_height(cell_h)
    }

    pub(super) fn tab_bar_height(&self) -> u32 {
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

    pub(super) fn window_size_px(&self) -> (u32, u32) {
        self.window
            .as_ref()
            .map(|win| {
                let s = win.inner_size();
                (s.width.max(1), s.height.max(1))
            })
            .unwrap_or((self.config.window.width, self.config.window.height))
    }

    pub(super) fn workspace_bounds(&self) -> Rect {
        let (w, h) = self.window_size_px();
        let top = self.menu_bar_height() + self.tab_bar_height();
        Rect::new(0, top, w, h.saturating_sub(top).max(1))
    }

    pub(super) fn start_ipc_if_enabled(&mut self) {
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

    /// Resolves the active pane's current working directory for inheriting in new tabs/splits.
    /// Prefers OSC 7 (`terminal.cwd`) and falls back to Linux `/proc/<pid>/cwd`.
    pub(super) fn active_pane_cwd(&self) -> Option<PathBuf> {
        if !self.config.terminal.inherit_cwd {
            return None;
        }
        let pane = self.workspace.active_pane()?;
        if let Some(ref osc_cwd) = pane.terminal.cwd {
            let p = PathBuf::from(osc_cwd);
            if p.is_dir() {
                return Some(p);
            }
        }
        pane.pty.current_cwd()
    }

    pub(super) fn spawn_pane(
        &mut self,
        cols: usize,
        rows: usize,
        working_dir: Option<&Path>,
    ) -> Result<Pane, String> {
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
            working_dir,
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
        terminal.set_default_cursor(self.config.cursor_shape(), self.config.terminal.cursor_blink);
        terminal.title = self.config.window.title.clone();

        Ok(Pane {
            id: pane_id,
            pty,
            terminal,
        })
    }

    pub(super) fn spawn_config_watcher(&self) {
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

    pub(super) fn sync_all_panes_to_layout(&mut self) {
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

    pub(super) fn update_window_title(&self) {
        if let (Some(window), Some(pane)) = (self.window.as_ref(), self.workspace.active_pane()) {
            window.set_title(&pane.terminal.title);
        }
    }

    pub(super) fn emit_desktop_notification(&mut self, title: &str, body: &str) {
        let now = Instant::now();
        if let Some(last) = self.last_notification_at {
            if now.duration_since(last) < NOTIFICATION_COOLDOWN {
                return;
            }
        }
        self.last_notification_at = Some(now);
        send_desktop_notification(title, body);
    }

    pub(super) fn hit_test_pane(&self, px: f64, py: f64) -> Option<(PaneId, Rect)> {
        let tab = self.workspace.active_tab()?;
        let bounds = self.workspace_bounds();
        let (rects, _) = tab.layout(bounds, DIVIDER_PX);
        rects.into_iter().find(|(_, r)| r.contains(px, py))
    }

    pub(super) fn cell_at_cursor(&self, pane_id: PaneId, rect: Rect) -> Option<(usize, usize)> {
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

    pub(super) fn hyperlink_under_cursor(&self) -> Option<String> {
        let (pane_id, rect) = self.hit_test_pane(self.cursor_px.0, self.cursor_px.1)?;
        let (col, row) = self.cell_at_cursor(pane_id, rect)?;
        self.workspace
            .panes
            .get(&pane_id)?
            .terminal
            .hyperlink_at(row, col)
    }

    pub(super) fn hit_test_divider(&self, px: f64, py: f64) -> Option<DividerHandle> {
        let tab = self.workspace.active_tab()?;
        let bounds = self.workspace_bounds();
        tab.hit_test_divider(px, py, bounds, DIVIDER_PX, DIVIDER_HIT_MARGIN_PX)
    }

    pub(super) fn update_cursor_icon(&mut self) {
        let top_chrome = (self.menu_bar_height() + self.tab_bar_height()) as f64;
        let desired =
            if let Some(ref handle) = self.dragging_divider {
                match handle.direction {
                    SplitDirection::Horizontal => CursorIcon::EwResize,
                    SplitDirection::Vertical => CursorIcon::NsResize,
                }
            } else if self.preferences.open
                || self.menu.is_popup_open()
                || self.cursor_px.1 < top_chrome
            {
                CursorIcon::Default
            } else if let Some(handle) = self.hit_test_divider(self.cursor_px.0, self.cursor_px.1) {
                match handle.direction {
                    SplitDirection::Horizontal => CursorIcon::EwResize,
                    SplitDirection::Vertical => CursorIcon::NsResize,
                }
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

    pub(super) fn open_preferences(&mut self) {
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

    pub(super) fn apply_live_preferences(&mut self) {
        self.locale = Locale::resolve(&self.config.window.language);
        let new_palette = self.config.build_palette();
        self.palette = new_palette.clone();
        let cursor_shape = self.config.cursor_shape();
        let cursor_blink = self.config.terminal.cursor_blink;
        for pane in self.workspace.panes.values_mut() {
            pane.terminal.palette = new_palette.clone();
            pane.terminal
                .set_max_scrollback(self.config.terminal.scrollback);
            pane.terminal.set_default_cursor(cursor_shape, cursor_blink);
            pane.terminal.dirty = true;
        }
        self.reset_cursor_blink();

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

    pub(super) fn save_preferences(&mut self) {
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

    pub(super) fn should_forward_mouse(&self, pane_id: PaneId) -> bool {
        let Some(pane) = self.workspace.panes.get(&pane_id) else {
            return false;
        };
        pane.terminal.modes.mouse_mode != MouseMode::None && !self.modifiers.shift_key()
    }

    pub(super) fn paste_text(&mut self, text: &str) {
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

    pub(super) fn refresh_search(&mut self, jump_to_last: bool) {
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

    pub(super) fn step_search(&mut self, forward: bool) {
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

    pub(super) fn apply_hot_reloaded_config(&mut self, mut new_cfg: Config) {
        self.cli.apply_overrides(&mut new_cfg);

        let family_changed = new_cfg.font.family != self.config.font.family;
        let size_changed = (new_cfg.font.size - self.config.font.size).abs() > 0.01;
        let padding_changed = new_cfg.window.padding_x != self.config.window.padding_x
            || new_cfg.window.padding_y != self.config.window.padding_y;
        let menu_bar_changed = new_cfg.window.show_menu_bar != self.config.window.show_menu_bar;

        let new_palette = new_cfg.build_palette();
        let new_cursor_shape = new_cfg.cursor_shape();
        let new_cursor_blink = new_cfg.terminal.cursor_blink;
        self.palette = new_palette.clone();
        for pane in self.workspace.panes.values_mut() {
            pane.terminal.palette = new_palette.clone();
            pane.terminal
                .set_max_scrollback(new_cfg.terminal.scrollback);
            pane.terminal
                .set_default_cursor(new_cursor_shape, new_cursor_blink);
            pane.terminal.dirty = true;
        }
        self.reset_cursor_blink();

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

    pub(super) fn cursor_blink_interval(&self) -> Duration {
        Duration::from_millis(self.config.terminal.cursor_blink_interval_ms.clamp(150, 2000))
    }

    pub(super) fn reset_cursor_blink(&mut self) {
        self.cursor_blink_on = true;
        self.next_blink_at = Some(Instant::now() + self.cursor_blink_interval());
    }

    pub(super) fn should_blink_cursor(&self) -> bool {
        if !self.window_focused
            || self.preferences.open
            || self.menu.is_popup_open()
            || self.search.active
            || self.ime_preedit.is_some()
        {
            return false;
        }
        self.workspace
            .active_pane()
            .map(|p| {
                let c = p.terminal.cursor();
                c.visible && c.blink && p.terminal.scroll_offset() == 0
            })
            .unwrap_or(false)
    }

    pub(super) fn update_ime_cursor_area(
        &mut self,
        pane_rects: &[(PaneId, Rect)],
        active_pane_id: PaneId,
        cell_w: u32,
        cell_h: u32,
    ) {
        let Some(ref window) = self.window else {
            return;
        };
        let (pad_x, pad_y) = self
            .renderer
            .as_ref()
            .map(|r| r.padding())
            .unwrap_or((8, 8));
        let Some((_, rect)) = pane_rects.iter().find(|(id, _)| *id == active_pane_id) else {
            return;
        };
        let Some(pane) = self.workspace.panes.get(&active_pane_id) else {
            return;
        };
        let cursor = pane.terminal.cursor();
        let x = (rect.x + pad_x + cursor.col as u32 * cell_w) as i32;
        let y = (rect.y + pad_y + cursor.row as u32 * cell_h) as i32;
        let area = (x, y, cell_w.max(1), cell_h.max(1));
        if self.last_ime_cursor_area != Some(area) {
            self.last_ime_cursor_area = Some(area);
            window.set_ime_cursor_area(
                PhysicalPosition::new(area.0, area.1),
                PhysicalSize::new(area.2, area.3),
            );
        }
    }

    pub(super) fn request_redraw(&self) {
        if let Some(ref window) = self.window {
            window.request_redraw();
        }
    }
}

pub(super) fn open_url(url: &str) {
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
