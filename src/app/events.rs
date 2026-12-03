use std::time::Instant;

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow};
use winit::keyboard::{Key, NamedKey};
use winit::window::{CursorIcon, Icon, ImePurpose, WindowAttributes, WindowId};

use super::{open_url, App, AppEvent, ImePreedit, MULTI_CLICK_WINDOW, SYNC_OUTPUT_MAX_WAIT};
use crate::config::THEME_PRESETS;
use crate::input::{encode_mouse_event, mouse_button_code, translate_key, InputAction};
use crate::menu::{MenuAction, MenuClickResult, MENU_CATEGORY_COUNT};
use crate::palette_cmd::{PaletteAction, PaletteOutcome};
use crate::preferences::PrefOutcome;
use crate::renderer::{
    compute_grid_size, create_window_and_renderer, PaneRenderView, RenameTabRenderData,
    RenderFrame, RendererOptions, SearchOverlay, TabBarItem, DIVIDER_PX,
};
use crate::terminal::selection::SelectionMode;
use crate::terminal::MouseMode;
use crate::workspace::SplitDirection;

impl App {
    fn handle_preferences_key(&mut self, event: &KeyEvent) {
        let ctrl = self.modifiers.control_key();
        let alt = self.modifiers.alt_key();
        if ctrl {
            if let Key::Character(ref s) = event.logical_key {
                if s.eq_ignore_ascii_case("s") {
                    if self.preferences.is_editing() {
                        if self
                            .preferences
                            .commit_editing(&mut self.config, self.locale)
                            == PrefOutcome::ConfigChanged
                        {
                            self.apply_live_preferences();
                        } else if self.preferences.is_editing() {
                            self.request_redraw();
                            return;
                        }
                    }
                    self.save_preferences();
                    return;
                }
                if s.eq_ignore_ascii_case("u") && self.preferences.is_editing() {
                    self.preferences.clear_edit_text();
                    self.request_redraw();
                    return;
                }
            }
        }

        if self.preferences.is_editing() {
            match &event.logical_key {
                Key::Named(NamedKey::Escape) => {
                    self.preferences.cancel_editing();
                    self.request_redraw();
                }
                Key::Named(NamedKey::Enter) => {
                    if self
                        .preferences
                        .commit_editing(&mut self.config, self.locale)
                        == PrefOutcome::ConfigChanged
                    {
                        self.apply_live_preferences();
                    } else {
                        self.request_redraw();
                    }
                }
                Key::Named(NamedKey::Backspace) => {
                    self.preferences.pop_edit_char();
                    self.request_redraw();
                }
                Key::Named(NamedKey::Delete) => {
                    self.preferences.clear_edit_text();
                    self.request_redraw();
                }
                Key::Dead(_) => {}
                _ => {
                    if !ctrl && !alt {
                        if let Some(ref txt) = event.text {
                            self.preferences.push_edit_text(txt);
                            self.request_redraw();
                        }
                    }
                }
            }
            return;
        }

        match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                self.preferences.close();
                self.update_cursor_icon();
                self.request_redraw();
            }
            Key::Named(NamedKey::F2) => {
                if self.preferences.start_editing_selected(&self.config) {
                    self.request_redraw();
                }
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
                let cwd = self.active_pane_cwd();
                if let Ok(pane) = self.spawn_pane(cols, rows, cwd.as_deref()) {
                    self.workspace.add_tab(pane);
                    self.search.clear();
                    self.sync_all_panes_to_layout();
                    self.update_window_title();
                    self.request_redraw();
                }
            }
            MenuAction::SplitHorizontal => {
                let cwd = self.active_pane_cwd();
                if let Ok(pane) = self.spawn_pane(80, 24, cwd.as_deref()) {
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
                let cwd = self.active_pane_cwd();
                if let Ok(pane) = self.spawn_pane(80, 24, cwd.as_deref()) {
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
                    self.request_close_pane(active_id, event_loop);
                }
            }
            MenuAction::Quit => {
                self.request_close_window(event_loop);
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
            MenuAction::TogglePaneZoom => {
                if let Some(tab) = self.workspace.active_tab_mut() {
                    if tab.toggle_zoom() {
                        self.sync_all_panes_to_layout();
                        self.request_redraw();
                    }
                }
            }
            MenuAction::EqualizeSplits => {
                if let Some(tab) = self.workspace.active_tab_mut() {
                    if tab.equalize_splits() {
                        self.sync_all_panes_to_layout();
                        self.request_redraw();
                    }
                }
            }
            MenuAction::OpenCommandPalette => {
                self.open_command_palette();
            }
            MenuAction::RenameTab => {
                self.open_rename_tab();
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
            Key::Dead(_) => {}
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

    fn open_command_palette(&mut self) {
        self.menu.close_popups();
        self.preferences.close();
        self.search.clear();
        self.rename_tab_value = None;
        self.palette_cmd.open();
        self.update_cursor_icon();
        self.request_redraw();
    }

    fn open_rename_tab(&mut self) {
        self.menu.close_popups();
        self.palette_cmd.close();
        self.search.clear();
        let current = self
            .workspace
            .active_tab()
            .and_then(|t| t.custom_title.clone())
            .unwrap_or_default();
        self.rename_tab_value = Some(current);
        self.request_redraw();
    }

    fn handle_confirm_key(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        match &event.logical_key {
            Key::Named(NamedKey::Enter) => self.resolve_confirm_dialog(true, event_loop),
            Key::Named(NamedKey::Escape) => self.resolve_confirm_dialog(false, event_loop),
            Key::Character(s) if s.eq_ignore_ascii_case("y") || s.eq_ignore_ascii_case("s") => {
                self.resolve_confirm_dialog(true, event_loop);
            }
            Key::Character(s) if s.eq_ignore_ascii_case("n") => {
                self.resolve_confirm_dialog(false, event_loop);
            }
            _ => {}
        }
    }

    fn handle_palette_key(&mut self, event: &KeyEvent, event_loop: &ActiveEventLoop) {
        let s = self.locale.strings();
        match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                self.palette_cmd.close();
                self.update_cursor_icon();
                self.request_redraw();
            }
            Key::Named(NamedKey::ArrowDown) => {
                self.palette_cmd.move_selection(s, 1);
                self.request_redraw();
            }
            Key::Named(NamedKey::ArrowUp) => {
                self.palette_cmd.move_selection(s, -1);
                self.request_redraw();
            }
            Key::Named(NamedKey::Enter) => {
                if let Some(action) = self.palette_cmd.activate_selected(s) {
                    self.execute_palette_action(action, event_loop);
                }
                self.update_cursor_icon();
                self.request_redraw();
            }
            Key::Named(NamedKey::Backspace) => {
                self.palette_cmd.pop_query();
                self.request_redraw();
            }
            Key::Dead(_) => {}
            _ => {
                if !self.modifiers.control_key() && !self.modifiers.alt_key() {
                    if let Some(ref text) = event.text {
                        self.palette_cmd.push_query(text);
                        self.request_redraw();
                    }
                }
            }
        }
    }

    fn handle_rename_tab_key(&mut self, event: &KeyEvent) {
        match &event.logical_key {
            Key::Named(NamedKey::Escape) => {
                self.rename_tab_value = None;
                self.request_redraw();
            }
            Key::Named(NamedKey::Enter) => {
                if let Some(val) = self.rename_tab_value.take() {
                    let trimmed = val.trim().to_string();
                    if let Some(tab) = self.workspace.active_tab_mut() {
                        tab.custom_title = if trimmed.is_empty() {
                            None
                        } else {
                            Some(trimmed)
                        };
                    }
                }
                self.request_redraw();
            }
            Key::Named(NamedKey::Backspace) => {
                if let Some(ref mut val) = self.rename_tab_value {
                    val.pop();
                }
                self.request_redraw();
            }
            Key::Dead(_) => {}
            _ => {
                if !self.modifiers.control_key() && !self.modifiers.alt_key() {
                    if let Some(ref text) = event.text {
                        let filtered: String = text.chars().filter(|c| !c.is_control()).collect();
                        if !filtered.is_empty() {
                            if let Some(ref mut val) = self.rename_tab_value {
                                if val.chars().count() < 48 {
                                    val.push_str(&filtered);
                                }
                            }
                            self.request_redraw();
                        }
                    }
                }
            }
        }
    }

    fn execute_palette_action(&mut self, action: PaletteAction, event_loop: &ActiveEventLoop) {
        match action {
            PaletteAction::NewTab => self.execute_menu_action(MenuAction::NewTab, event_loop),
            PaletteAction::SplitHorizontal => {
                self.execute_menu_action(MenuAction::SplitHorizontal, event_loop)
            }
            PaletteAction::SplitVertical => {
                self.execute_menu_action(MenuAction::SplitVertical, event_loop)
            }
            PaletteAction::ClosePane => self.execute_menu_action(MenuAction::ClosePane, event_loop),
            PaletteAction::TogglePaneZoom => {
                self.execute_menu_action(MenuAction::TogglePaneZoom, event_loop)
            }
            PaletteAction::EqualizeSplits => {
                self.execute_menu_action(MenuAction::EqualizeSplits, event_loop)
            }
            PaletteAction::RenameTab => self.open_rename_tab(),
            PaletteAction::Copy => self.execute_menu_action(MenuAction::Copy, event_loop),
            PaletteAction::Paste => self.execute_menu_action(MenuAction::Paste, event_loop),
            PaletteAction::CopyLastCommand => {
                self.execute_menu_action(MenuAction::CopyLastCommand, event_loop)
            }
            PaletteAction::ToggleSearch => {
                self.execute_menu_action(MenuAction::ToggleSearch, event_loop)
            }
            PaletteAction::JumpPrevPrompt => {
                if let Some(pane) = self.workspace.active_pane_mut() {
                    if pane.terminal.jump_to_prev_prompt() {
                        self.request_redraw();
                    }
                }
            }
            PaletteAction::JumpNextPrompt => {
                if let Some(pane) = self.workspace.active_pane_mut() {
                    if pane.terminal.jump_to_next_prompt() {
                        self.request_redraw();
                    }
                }
            }
            PaletteAction::ClearScreen => {
                self.execute_menu_action(MenuAction::ClearScreen, event_loop)
            }
            PaletteAction::ResetTerminal => {
                self.execute_menu_action(MenuAction::ResetTerminal, event_loop)
            }
            PaletteAction::ZoomIn => self.execute_menu_action(MenuAction::ZoomIn, event_loop),
            PaletteAction::ZoomOut => self.execute_menu_action(MenuAction::ZoomOut, event_loop),
            PaletteAction::ZoomReset => self.execute_menu_action(MenuAction::ZoomReset, event_loop),
            PaletteAction::ToggleMenuBar => {
                self.execute_menu_action(MenuAction::ToggleMenuBar, event_loop)
            }
            PaletteAction::ToggleIpc => self.execute_menu_action(MenuAction::ToggleIpc, event_loop),
            PaletteAction::CopyMcpConfig => self.copy_mcp_config_to_clipboard(),
            PaletteAction::CopyShellIntegration => self.copy_shell_integration_to_clipboard(),
            PaletteAction::OpenPreferences => self.open_preferences(),
            PaletteAction::ApplyTheme(idx) => {
                if let Some(preset) = THEME_PRESETS.get(idx) {
                    self.config.apply_theme_preset(preset);
                    self.apply_live_preferences();
                }
            }
            PaletteAction::Quit => self.request_close_window(event_loop),
        }
    }
}

impl ApplicationHandler<AppEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }

        self.start_ipc_if_enabled();

        let attrs = WindowAttributes::default()
            .with_title(self.config.window.title.clone())
            .with_window_icon(load_window_icon())
            .with_transparent(true)
            .with_inner_size(LogicalSize::new(
                self.config.window.width,
                self.config.window.height,
            ));
        #[cfg(target_os = "linux")]
        let attrs = {
            use winit::platform::wayland::WindowAttributesExtWayland;
            use winit::platform::x11::WindowAttributesExtX11;
            let attrs = WindowAttributesExtWayland::with_name(attrs, "ttyphon", "ttyphon");
            WindowAttributesExtX11::with_name(attrs, "ttyphon", "ttyphon")
        };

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
        window.set_ime_allowed(true);
        window.set_ime_purpose(ImePurpose::Terminal);

        let (cell_w, cell_h) = renderer.cell_size();
        let (pad_x, pad_y) = renderer.padding();
        self.renderer = Some(renderer);
        self.window = Some(window);

        let (cols, rows) =
            if self.config.window.columns.is_some() || self.config.window.rows.is_some() {
                if let Some((w, h)) = self.apply_configured_window_size() {
                    let top = self.menu_bar_height();
                    compute_grid_size(
                        w,
                        h.saturating_sub(top).max(1),
                        cell_w,
                        cell_h,
                        pad_x,
                        pad_y,
                    )
                } else {
                    let bounds = self.workspace_bounds();
                    compute_grid_size(bounds.w, bounds.h, cell_w, cell_h, pad_x, pad_y)
                }
            } else {
                let bounds = self.workspace_bounds();
                compute_grid_size(bounds.w, bounds.h, cell_w, cell_h, pad_x, pad_y)
            };

        eprintln!(
            "ttyphon started | renderer: {} | lang: {} | grid: {}x{} | cell: {}x{}px",
            self.renderer.as_ref().unwrap().backend_name(),
            self.locale.code(),
            cols,
            rows,
            cell_w,
            cell_h
        );

        let initial_cwd = self.cli.working_dir.clone();
        match self.spawn_pane(cols, rows, initial_cwd.as_deref()) {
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

                if self.workspace.active_pane_id() == Some(pane_id) {
                    self.reset_cursor_blink();
                } else {
                    self.workspace.mark_pane_activity(pane_id);
                }

                self.check_command_waiters(Some(pane_id));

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
                self.check_command_waiters(None);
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
                self.handle_ipc_incoming(incoming);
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
                self.request_close_window(event_loop);
            }
            WindowEvent::Focused(focused) => {
                self.window_focused = focused;
                self.cursor_blink_on = true;
                self.next_blink_at = None;
                if !focused {
                    self.ime_preedit = None;
                }
                self.request_redraw();
            }
            WindowEvent::Ime(ime) => match ime {
                Ime::Enabled => {}
                Ime::Preedit(text, cursor) => {
                    self.ime_preedit = if text.is_empty() {
                        None
                    } else {
                        Some(ImePreedit { text, cursor })
                    };
                    self.request_redraw();
                }
                Ime::Commit(text) => {
                    self.ime_preedit = None;
                    if !text.is_empty() {
                        if self.palette_cmd.open {
                            self.palette_cmd.push_query(&text);
                        } else if self.preferences.is_editing() {
                            self.preferences.push_edit_text(&text);
                        } else if let Some(ref mut val) = self.rename_tab_value {
                            let filtered: String =
                                text.chars().filter(|c| !c.is_control()).collect();
                            if !filtered.is_empty() && val.chars().count() < 48 {
                                val.push_str(&filtered);
                            }
                        } else if self.search.active {
                            let filtered: String =
                                text.chars().filter(|c| !c.is_control()).collect();
                            if !filtered.is_empty() {
                                self.search.query.push_str(&filtered);
                                self.refresh_search(true);
                            }
                        } else if !self.preferences.open
                            && self.confirm_dialog.is_none()
                            && !self.menu.is_popup_open()
                        {
                            if let Some(pane) = self.workspace.active_pane_mut() {
                                pane.terminal.reset_viewport();
                                pane.terminal.clear_selection();
                                let _ = pane.pty.write_all(text.as_bytes());
                            }
                            self.reset_cursor_blink();
                        }
                    }
                    self.request_redraw();
                }
                Ime::Disabled => {
                    if self.ime_preedit.take().is_some() {
                        self.request_redraw();
                    }
                }
            },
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

                if let Some(dlg_data) =
                    self.compute_confirm_dialog_render(win_w, win_h, cell_w, cell_h)
                {
                    if let Some(ref mut dlg) = self.confirm_dialog {
                        let ah = dlg_data.allow_btn.contains(position.x, position.y);
                        let dh = dlg_data.deny_btn.contains(position.x, position.y);
                        if ah != dlg.allow_hovered || dh != dlg.deny_hovered {
                            dlg.allow_hovered = ah;
                            dlg.deny_hovered = dh;
                            self.request_redraw();
                        }
                    }
                    return;
                }

                if self.palette_cmd.open {
                    if self.palette_cmd.on_cursor_move(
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
                    return;
                }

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

                if let Some(handle) = self.dragging_divider.clone() {
                    let ratio = match handle.direction {
                        SplitDirection::Horizontal => {
                            let usable =
                                handle.container.w.saturating_sub(DIVIDER_PX).max(1) as f64;
                            ((position.x - handle.container.x as f64) / usable) as f32
                        }
                        SplitDirection::Vertical => {
                            let usable =
                                handle.container.h.saturating_sub(DIVIDER_PX).max(1) as f64;
                            ((position.y - handle.container.y as f64) / usable) as f32
                        }
                    };
                    if let Some(tab) = self.workspace.active_tab_mut() {
                        if tab.set_divider_ratio(&handle.path, ratio) {
                            self.sync_all_panes_to_layout();
                            self.request_redraw();
                        }
                    }
                    return;
                }

                if let Some(sel_pane_id) = self.selecting_pane {
                    if let Some(tab) = self.workspace.active_tab() {
                        let bounds = self.workspace_bounds();
                        let (rects, _) = tab.layout(bounds, DIVIDER_PX);
                        if let Some((_, rect)) =
                            rects.into_iter().find(|(id, _)| *id == sel_pane_id)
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

                // Confirmation / MCP Approval modal intercepts clicks first
                if let Some(dlg_data) =
                    self.compute_confirm_dialog_render(win_w, win_h, cell_w, cell_h)
                {
                    if button == MouseButton::Left && state == ElementState::Pressed {
                        if dlg_data
                            .allow_btn
                            .contains(self.cursor_px.0, self.cursor_px.1)
                        {
                            self.resolve_confirm_dialog(true, event_loop);
                        } else if dlg_data
                            .deny_btn
                            .contains(self.cursor_px.0, self.cursor_px.1)
                            || !dlg_data.rect.contains(self.cursor_px.0, self.cursor_px.1)
                        {
                            self.resolve_confirm_dialog(false, event_loop);
                        }
                    }
                    return;
                }

                // Command Palette intercepts pointer clicks while open
                if self.palette_cmd.open {
                    if button == MouseButton::Left && state == ElementState::Pressed {
                        match self.palette_cmd.on_left_click(
                            self.locale.strings(),
                            self.cursor_px.0,
                            self.cursor_px.1,
                            win_w,
                            win_h,
                            cell_w,
                            cell_h,
                        ) {
                            PaletteOutcome::Trigger(action) => {
                                self.execute_palette_action(action, event_loop);
                                self.update_cursor_icon();
                                self.request_redraw();
                            }
                            PaletteOutcome::Close => {
                                self.update_cursor_icon();
                                self.request_redraw();
                            }
                            PaletteOutcome::Redraw => self.request_redraw(),
                        }
                    }
                    return;
                }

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
                            PrefOutcome::CopyMcpRequested => self.copy_mcp_config_to_clipboard(),
                            PrefOutcome::SaveRequested => {
                                if self.preferences.is_editing() {
                                    if self
                                        .preferences
                                        .commit_editing(&mut self.config, self.locale)
                                        == PrefOutcome::ConfigChanged
                                    {
                                        self.apply_live_preferences();
                                    } else if self.preferences.is_editing() {
                                        self.request_redraw();
                                        return;
                                    }
                                }
                                self.save_preferences();
                            }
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

                // Finish dragging a split divider on Left release
                if button == MouseButton::Left
                    && state == ElementState::Released
                    && self.dragging_divider.take().is_some()
                {
                    self.update_cursor_icon();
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

                // Dragging or double-clicking a split divider resizes / equalizes panes
                if button == MouseButton::Left && state == ElementState::Pressed {
                    if let Some(handle) = self.hit_test_divider(self.cursor_px.0, self.cursor_px.1)
                    {
                        let now = Instant::now();
                        let is_double = self
                            .last_divider_click
                            .as_ref()
                            .map(|(p, t)| {
                                *p == handle.path && now.duration_since(*t) <= MULTI_CLICK_WINDOW
                            })
                            .unwrap_or(false);
                        if is_double {
                            self.last_divider_click = None;
                            if let Some(tab) = self.workspace.active_tab_mut() {
                                if tab.set_divider_ratio(&handle.path, 0.5) {
                                    self.sync_all_panes_to_layout();
                                    self.request_redraw();
                                }
                            }
                        } else {
                            self.last_divider_click = Some((handle.path.clone(), now));
                            self.dragging_divider = Some(handle);
                            self.update_cursor_icon();
                        }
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

                if self.confirm_dialog.is_some() {
                    self.handle_confirm_key(&event, event_loop);
                    return;
                }

                if self.palette_cmd.open {
                    self.handle_palette_key(&event, event_loop);
                    return;
                }

                if self.rename_tab_value.is_some() {
                    self.handle_rename_tab_key(&event);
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

                match translate_key(&event, self.modifiers, modes, &self.keymap) {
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
                    InputAction::OpenCommandPalette => {
                        self.open_command_palette();
                    }
                    InputAction::RenameTab => {
                        self.open_rename_tab();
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
                        let cwd = self.active_pane_cwd();
                        if let Ok(pane) = self.spawn_pane(cols, rows, cwd.as_deref()) {
                            self.workspace.add_tab(pane);
                            self.search.clear();
                            self.sync_all_panes_to_layout();
                            self.update_window_title();
                            self.request_redraw();
                        }
                    }
                    InputAction::ClosePane => {
                        if let Some(active_id) = self.workspace.active_pane_id() {
                            self.request_close_pane(active_id, event_loop);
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
                        let cwd = self.active_pane_cwd();
                        if let Ok(pane) = self.spawn_pane(80, 24, cwd.as_deref()) {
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
                            self.sync_all_panes_to_layout();
                            self.update_window_title();
                            self.request_redraw();
                        }
                    }
                    InputAction::ResizePane(dir) => {
                        if let Some(tab) = self.workspace.active_tab_mut() {
                            if tab.resize_active_pane(dir, 0.05) {
                                self.sync_all_panes_to_layout();
                                self.request_redraw();
                            }
                        }
                    }
                    InputAction::EqualizeSplits => {
                        if let Some(tab) = self.workspace.active_tab_mut() {
                            if tab.equalize_splits() {
                                self.sync_all_panes_to_layout();
                                self.request_redraw();
                            }
                        }
                    }
                    InputAction::TogglePaneZoom => {
                        if let Some(tab) = self.workspace.active_tab_mut() {
                            if tab.toggle_zoom() {
                                self.sync_all_panes_to_layout();
                                self.request_redraw();
                            }
                        }
                    }
                    InputAction::JumpPrevPrompt => {
                        if let Some(pane) = self.workspace.active_pane_mut() {
                            if pane.terminal.jump_to_prev_prompt() {
                                self.request_redraw();
                            }
                        }
                    }
                    InputAction::JumpNextPrompt => {
                        if let Some(pane) = self.workspace.active_pane_mut() {
                            if pane.terminal.jump_to_next_prompt() {
                                self.request_redraw();
                            }
                        }
                    }
                    InputAction::SendBytes(bytes) => {
                        if let Some(pane) = self.workspace.active_pane_mut() {
                            pane.terminal.reset_viewport();
                            pane.terminal.clear_selection();
                            let _ = pane.pty.write_all(&bytes);
                        }
                        self.reset_cursor_blink();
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
                let tab_is_zoomed = tab.is_zoomed();

                let (cell_w, cell_h) = self
                    .renderer
                    .as_ref()
                    .map(|r| r.cell_size())
                    .unwrap_or((8, 16));
                self.update_ime_cursor_area(&pane_rects, active_pane_id, cell_w, cell_h);

                let ime_text = if self.search.active
                    || self.preferences.open
                    || self.palette_cmd.open
                    || self.confirm_dialog.is_some()
                    || self.rename_tab_value.is_some()
                    || self.menu.is_popup_open()
                {
                    None
                } else {
                    self.ime_preedit.as_ref().map(|p| p.text.as_str())
                };

                let show_prompt_markers = self.config.terminal.show_prompt_markers;
                let ligatures_enabled = self.config.terminal.ligatures;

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
                        let cursor_phase =
                            if focused && self.window_focused && pane.terminal.cursor().blink {
                                self.cursor_blink_on
                            } else {
                                true
                            };
                        pane_views.push(PaneRenderView {
                            terminal: &pane.terminal,
                            rect: *rect,
                            focused,
                            zoomed: focused && tab_is_zoomed,
                            window_focused: self.window_focused,
                            cursor_visible_phase: cursor_phase,
                            show_prompt_markers,
                            ligatures_enabled,
                            ime_preedit: if focused { ime_text } else { None },
                            search_matches: matches,
                            current_match: cur_match,
                        });
                    }
                }

                let tab_titles: Vec<(String, bool)> = self
                    .workspace
                    .tabs
                    .iter()
                    .map(|t| {
                        let count = t.pane_ids().len();
                        let base = t
                            .custom_title
                            .as_deref()
                            .or_else(|| {
                                self.workspace
                                    .panes
                                    .get(&t.active_pane)
                                    .map(|p| p.terminal.title.as_str())
                            })
                            .unwrap_or("ttyphon");
                        let label = if t.is_zoomed() {
                            format!("{base} ({count}) [Z]")
                        } else if count > 1 {
                            format!("{base} ({count})")
                        } else {
                            base.to_string()
                        };
                        (label, t.has_activity)
                    })
                    .collect();

                let tab_items: Vec<TabBarItem<'_>> = tab_titles
                    .iter()
                    .enumerate()
                    .map(|(i, (title, has_activity))| TabBarItem {
                        title: title.as_str(),
                        active: i == self.workspace.active_tab,
                        has_activity: *has_activity,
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

                let palette_data = if self.palette_cmd.open {
                    Some(
                        self.palette_cmd
                            .compute_render_data(s, win_w, win_h, cell_w, cell_h),
                    )
                } else {
                    None
                };

                let confirm_data = self.compute_confirm_dialog_render(win_w, win_h, cell_w, cell_h);

                let rename_data = self
                    .rename_tab_value
                    .as_deref()
                    .map(|val| RenameTabRenderData {
                        prompt: s.rename_tab_prompt,
                        value: val,
                    });

                let frame = RenderFrame {
                    panes: &pane_views,
                    dividers: &dividers,
                    tabs: &tab_items,
                    tab_bar_y: menu_data.bar_height,
                    tab_bar_height: bar_h,
                    opacity: self.config.window.opacity,
                    transparent_chrome: self.config.window.transparent_chrome,
                    menu: Some(&menu_data),
                    preferences: prefs_data.as_ref(),
                    command_palette: palette_data.as_ref(),
                    confirm_dialog: confirm_data.as_ref(),
                    rename_tab: rename_data,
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

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.check_command_waiters(None);

        let blink_deadline = if self.should_blink_cursor() {
            let interval = self.cursor_blink_interval();
            let now = Instant::now();
            let deadline = match self.next_blink_at {
                Some(t) if now >= t => {
                    self.cursor_blink_on = !self.cursor_blink_on;
                    let next = now + interval;
                    self.next_blink_at = Some(next);
                    self.request_redraw();
                    next
                }
                Some(t) => t,
                None => {
                    let next = now + interval;
                    self.next_blink_at = Some(next);
                    next
                }
            };
            Some(deadline)
        } else {
            self.next_blink_at = None;
            if !self.cursor_blink_on {
                self.cursor_blink_on = true;
                self.request_redraw();
            }
            None
        };

        let waiter_deadline = self.next_waiter_deadline();
        let next_wakeup = match (blink_deadline, waiter_deadline) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };

        if let Some(deadline) = next_wakeup {
            event_loop.set_control_flow(ControlFlow::WaitUntil(deadline));
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

fn load_window_icon() -> Option<Icon> {
    const ICON_PNG: &[u8] = include_bytes!("../../packaging/linux/ttyphon-64.png");
    let mut decoder = png::Decoder::new(std::io::Cursor::new(ICON_PNG));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let buf_size = reader.output_buffer_size()?;
    let mut buf = vec![0u8; buf_size];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    Icon::from_rgba(buf, info.width, info.height).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_embedded_window_icon() {
        assert!(load_window_icon().is_some());
    }
}
