use std::time::{Duration, Instant};

use crate::config::{Config, THEME_PRESETS};
use crate::i18n::{Locale, Strings, LANGUAGE_CHOICES};
use crate::workspace::Rect;

const DOUBLE_CLICK_WINDOW: Duration = Duration::from_millis(400);

const PADDING_CHOICES: &[u32] = &[0, 4, 8, 12, 16, 24];
const WINDOW_SIZE_CHOICES: &[Option<(u16, u16)>] = &[
    None,
    Some((80, 24)),
    Some((100, 30)),
    Some((120, 36)),
    Some((140, 42)),
    Some((160, 48)),
];
const OPACITY_CHOICES: &[f32] = &[1.0, 0.95, 0.90, 0.85, 0.80, 0.70, 0.60, 0.50, 0.30, 0.0];
const SCROLLBACK_CHOICES: &[usize] = &[2_000, 5_000, 10_000, 25_000, 50_000];
const CURSOR_STYLE_CHOICES: &[&str] = &["block", "bar", "underline"];
const BACKEND_CHOICES: &[&str] = &["auto", "gpu", "cpu"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefField {
    Language,
    Theme,
    Opacity,
    TransparentChrome,
    FontFamily,
    FontSize,
    Padding,
    WindowSize,
    Scrollback,
    CursorStyle,
    CursorBlink,
    ShowMenuBar,
    RendererBackend,
    AllowOsc52,
    IpcEnabled,
    IpcAllowExecute,
}

const PREF_FIELDS: &[PrefField] = &[
    PrefField::Language,
    PrefField::Theme,
    PrefField::Opacity,
    PrefField::TransparentChrome,
    PrefField::FontFamily,
    PrefField::FontSize,
    PrefField::Padding,
    PrefField::WindowSize,
    PrefField::Scrollback,
    PrefField::CursorStyle,
    PrefField::CursorBlink,
    PrefField::ShowMenuBar,
    PrefField::RendererBackend,
    PrefField::AllowOsc52,
    PrefField::IpcEnabled,
    PrefField::IpcAllowExecute,
];

#[derive(Debug, Clone)]
pub struct PrefRowView {
    pub field: PrefField,
    pub label: &'static str,
    pub value: String,
    pub rect: Rect,
    pub left_btn: Rect,
    pub right_btn: Rect,
    pub selected: bool,
    pub hovered: bool,
    pub editing: bool,
}

#[derive(Debug, Clone)]
pub struct PreferencesRenderData {
    pub rect: Rect,
    pub title: &'static str,
    pub rows: Vec<PrefRowView>,
    pub mcp_btn: Rect,
    pub mcp_label: &'static str,
    pub mcp_hovered: bool,
    pub save_btn: Rect,
    pub save_label: &'static str,
    pub save_hovered: bool,
    pub close_btn: Rect,
    pub close_label: &'static str,
    pub close_hovered: bool,
    pub status_msg: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrefOutcome {
    None,
    Redraw,
    ConfigChanged,
    CopyMcpRequested,
    SaveRequested,
    CloseRequested,
}

/// Interactive self-drawn Preferences dialog state.
#[derive(Debug, Default)]
pub struct PreferencesState {
    pub open: bool,
    pub selected_idx: usize,
    pub hovered_idx: Option<usize>,
    pub mcp_hovered: bool,
    pub save_hovered: bool,
    pub close_hovered: bool,
    pub available_fonts: Vec<String>,
    pub status_msg: Option<String>,
    pub editing: Option<(usize, String)>,
    last_click: Option<(usize, Instant)>,
}

impl PreferencesState {
    pub fn open_with_fonts(&mut self, fonts: Vec<String>) {
        self.open = true;
        self.selected_idx = 0;
        self.hovered_idx = None;
        self.mcp_hovered = false;
        self.save_hovered = false;
        self.close_hovered = false;
        self.available_fonts = fonts;
        self.status_msg = None;
        self.editing = None;
        self.last_click = None;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.hovered_idx = None;
        self.mcp_hovered = false;
        self.save_hovered = false;
        self.close_hovered = false;
        self.editing = None;
        self.last_click = None;
    }

    pub fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    pub fn start_editing_selected(&mut self, config: &Config) -> bool {
        self.start_editing_row(self.selected_idx, config)
    }

    pub fn start_editing_row(&mut self, idx: usize, config: &Config) -> bool {
        let Some(&field) = PREF_FIELDS.get(idx) else {
            return false;
        };
        if !is_field_editable(field) {
            return false;
        }
        self.selected_idx = idx;
        self.status_msg = None;
        self.editing = Some((idx, initial_edit_text(field, config)));
        self.last_click = None;
        true
    }

    pub fn cancel_editing(&mut self) {
        self.editing = None;
        self.status_msg = None;
    }

    pub fn push_edit_text(&mut self, text: &str) {
        if let Some((_, ref mut buf)) = self.editing {
            for ch in text.chars() {
                if !ch.is_control() && buf.chars().count() < 64 {
                    buf.push(ch);
                }
            }
        }
    }

    pub fn pop_edit_char(&mut self) {
        if let Some((_, ref mut buf)) = self.editing {
            buf.pop();
        }
    }

    pub fn clear_edit_text(&mut self) {
        if let Some((_, ref mut buf)) = self.editing {
            buf.clear();
        }
    }

    pub fn commit_editing(&mut self, config: &mut Config, locale: Locale) -> PrefOutcome {
        let Some((idx, draft)) = self.editing.take() else {
            return PrefOutcome::None;
        };
        let Some(&field) = PREF_FIELDS.get(idx) else {
            return PrefOutcome::Redraw;
        };
        match apply_edit_text(field, &draft, &self.available_fonts, config) {
            Ok(()) => {
                self.status_msg = None;
                PrefOutcome::ConfigChanged
            }
            Err(msg) => {
                // Invalid value is discarded and the current config value remains unchanged
                let prefix = locale.strings().msg_error_prefix;
                self.status_msg = Some(format!("{prefix}: {msg}"));
                PrefOutcome::Redraw
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn compute_render_data(
        &self,
        config: &Config,
        locale: Locale,
        win_w: u32,
        win_h: u32,
        cell_w: u32,
        cell_h: u32,
    ) -> PreferencesRenderData {
        let s = locale.strings();
        let row_h = cell_h + 7;
        let header_h = cell_h + 18;
        let footer_h = cell_h + 28;
        let desired_w = (cell_w * 72 + 32).max(560);
        let desired_h = header_h + (PREF_FIELDS.len() as u32 * row_h) + footer_h + 14;

        let panel_w = desired_w.min(win_w.saturating_sub(24).max(260));
        let panel_h = desired_h.min(win_h.saturating_sub(24).max(200));
        let x0 = win_w.saturating_sub(panel_w) / 2;
        let y0 = win_h.saturating_sub(panel_h) / 2;

        let panel_rect = Rect::new(x0, y0, panel_w, panel_h);
        let btn_w = (cell_w * 3).max(24);
        let value_area_w = (panel_w * 46 / 100).max(165);
        let right_x = x0 + panel_w.saturating_sub(14 + btn_w);
        let left_x = right_x.saturating_sub(value_area_w);

        let mut rows = Vec::with_capacity(PREF_FIELDS.len());
        let mut cy = y0 + header_h + 6;
        let max_rows_bottom = y0 + panel_h.saturating_sub(footer_h);

        for (i, &field) in PREF_FIELDS.iter().enumerate() {
            if cy + row_h > max_rows_bottom {
                break;
            }
            let row_rect = Rect::new(x0 + 10, cy, panel_w.saturating_sub(20), row_h);
            let left_btn = Rect::new(left_x, cy + 2, btn_w, row_h.saturating_sub(4));
            let right_btn = Rect::new(right_x, cy + 2, btn_w, row_h.saturating_sub(4));

            let (value, is_editing) = match self.editing {
                Some((edit_idx, ref draft)) if edit_idx == i => (draft.clone(), true),
                _ => (format_field_value(field, config, locale, s), false),
            };

            rows.push(PrefRowView {
                field,
                label: field_label(field, s),
                value,
                rect: row_rect,
                left_btn,
                right_btn,
                selected: self.selected_idx == i,
                hovered: self.hovered_idx == Some(i),
                editing: is_editing,
            });
            cy += row_h;
        }

        let footer_btn_h = cell_h + 10;
        let footer_btn_y = y0 + panel_h.saturating_sub(footer_btn_h + 10);
        let close_w = (s.btn_close.chars().count() as u32 * cell_w + 24).max(96);
        let save_w = (s.btn_save_toml.chars().count() as u32 * cell_w + 24).max(130);
        let mcp_w = (s.btn_copy_mcp.chars().count() as u32 * cell_w + 22).max(116);
        let close_btn = Rect::new(
            x0 + panel_w.saturating_sub(close_w + 14),
            footer_btn_y,
            close_w,
            footer_btn_h,
        );
        let save_btn = Rect::new(
            close_btn.x.saturating_sub(save_w + 10),
            footer_btn_y,
            save_w,
            footer_btn_h,
        );
        let mcp_btn = Rect::new(
            save_btn.x.saturating_sub(mcp_w + 10),
            footer_btn_y,
            mcp_w,
            footer_btn_h,
        );

        PreferencesRenderData {
            rect: panel_rect,
            title: s.prefs_title,
            rows,
            mcp_btn,
            mcp_label: s.btn_copy_mcp,
            mcp_hovered: self.mcp_hovered,
            save_btn,
            save_label: s.btn_save_toml,
            save_hovered: self.save_hovered,
            close_btn,
            close_label: s.btn_close,
            close_hovered: self.close_hovered,
            status_msg: self.status_msg.clone(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn on_cursor_move(
        &mut self,
        px: f64,
        py: f64,
        config: &Config,
        locale: Locale,
        win_w: u32,
        win_h: u32,
        cell_w: u32,
        cell_h: u32,
    ) -> bool {
        let prev = (
            self.hovered_idx,
            self.mcp_hovered,
            self.save_hovered,
            self.close_hovered,
        );
        let data = self.compute_render_data(config, locale, win_w, win_h, cell_w, cell_h);

        self.hovered_idx = data
            .rows
            .iter()
            .enumerate()
            .find(|(_, r)| r.rect.contains(px, py))
            .map(|(i, _)| i);
        self.mcp_hovered = data.mcp_btn.contains(px, py);
        self.save_hovered = data.save_btn.contains(px, py);
        self.close_hovered = data.close_btn.contains(px, py);

        prev != (
            self.hovered_idx,
            self.mcp_hovered,
            self.save_hovered,
            self.close_hovered,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn on_left_click(
        &mut self,
        px: f64,
        py: f64,
        config: &mut Config,
        locale: Locale,
        win_w: u32,
        win_h: u32,
        cell_w: u32,
        cell_h: u32,
    ) -> PrefOutcome {
        let data = self.compute_render_data(config, locale, win_w, win_h, cell_w, cell_h);

        if data.mcp_btn.contains(px, py) {
            return PrefOutcome::CopyMcpRequested;
        }
        if data.save_btn.contains(px, py) {
            return PrefOutcome::SaveRequested;
        }
        if data.close_btn.contains(px, py) || !data.rect.contains(px, py) {
            return PrefOutcome::CloseRequested;
        }

        let mut committed_change = false;
        if let Some((edit_idx, _)) = self.editing {
            let clicked_same_value = data.rows.get(edit_idx).is_some_and(|r| {
                r.rect.contains(px, py)
                    && !r.left_btn.contains(px, py)
                    && !r.right_btn.contains(px, py)
            });
            if clicked_same_value {
                return PrefOutcome::Redraw;
            }
            if self.commit_editing(config, locale) == PrefOutcome::ConfigChanged {
                committed_change = true;
            }
        }

        for (i, row) in data.rows.iter().enumerate() {
            if row.rect.contains(px, py) {
                self.selected_idx = i;
                self.status_msg = None;

                if row.left_btn.contains(px, py) {
                    self.last_click = None;
                    self.step_field(row.field, -1, config);
                    return PrefOutcome::ConfigChanged;
                }
                if row.right_btn.contains(px, py) {
                    self.last_click = None;
                    self.step_field(row.field, 1, config);
                    return PrefOutcome::ConfigChanged;
                }

                if is_field_editable(row.field) {
                    let now = Instant::now();
                    let is_double = self.last_click.is_some_and(|(prev_i, t)| {
                        prev_i == i && now.duration_since(t) <= DOUBLE_CLICK_WINDOW
                    });
                    if is_double {
                        self.start_editing_row(i, config);
                    } else {
                        self.last_click = Some((i, now));
                    }
                    return if committed_change {
                        PrefOutcome::ConfigChanged
                    } else {
                        PrefOutcome::Redraw
                    };
                }

                self.last_click = None;
                self.step_field(row.field, 1, config);
                return PrefOutcome::ConfigChanged;
            }
        }

        if committed_change {
            PrefOutcome::ConfigChanged
        } else {
            PrefOutcome::Redraw
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        let n = PREF_FIELDS.len() as isize;
        self.selected_idx = ((self.selected_idx as isize + delta).rem_euclid(n)) as usize;
    }

    pub fn adjust_selected(&mut self, dir: isize, config: &mut Config) -> PrefOutcome {
        if let Some(&field) = PREF_FIELDS.get(self.selected_idx) {
            self.status_msg = None;
            self.step_field(field, dir, config);
            PrefOutcome::ConfigChanged
        } else {
            PrefOutcome::None
        }
    }

    fn step_field(&self, field: PrefField, dir: isize, config: &mut Config) {
        match field {
            PrefField::Language => {
                let cur = LANGUAGE_CHOICES
                    .iter()
                    .position(|&l| l.eq_ignore_ascii_case(&config.window.language))
                    .unwrap_or(0) as isize;
                let next = (cur + dir).rem_euclid(LANGUAGE_CHOICES.len() as isize) as usize;
                config.window.language = LANGUAGE_CHOICES[next].to_string();
            }
            PrefField::Theme => {
                let len = THEME_PRESETS.len() as isize;
                let cur = config.matching_theme_index().unwrap_or(0) as isize;
                let next = (cur + dir).rem_euclid(len) as usize;
                config.apply_theme_preset(&THEME_PRESETS[next]);
            }
            PrefField::Opacity => {
                let cur = OPACITY_CHOICES
                    .iter()
                    .position(|&o| (o - config.window.opacity).abs() < 0.02)
                    .unwrap_or(0) as isize;
                let next = (cur + dir).rem_euclid(OPACITY_CHOICES.len() as isize) as usize;
                config.window.opacity = OPACITY_CHOICES[next];
            }
            PrefField::TransparentChrome => {
                config.window.transparent_chrome = !config.window.transparent_chrome;
            }
            PrefField::FontFamily => {
                let mut options = Vec::with_capacity(self.available_fonts.len() + 1);
                options.push(String::new());
                options.extend(self.available_fonts.iter().cloned());
                let cur = options
                    .iter()
                    .position(|f| f == &config.font.family)
                    .unwrap_or(0) as isize;
                let next = (cur + dir).rem_euclid(options.len() as isize) as usize;
                config.font.family = options[next].clone();
            }
            PrefField::FontSize => {
                config.font.size = (config.font.size + dir as f32).clamp(8.0, 48.0);
            }
            PrefField::Padding => {
                let cur = PADDING_CHOICES
                    .iter()
                    .position(|&p| p == config.window.padding_x)
                    .unwrap_or(2) as isize;
                let next = (cur + dir).rem_euclid(PADDING_CHOICES.len() as isize) as usize;
                let val = PADDING_CHOICES[next];
                config.window.padding_x = val;
                config.window.padding_y = val;
            }
            PrefField::WindowSize => {
                let current = match (config.window.columns, config.window.rows) {
                    (Some(c), Some(r)) => Some((c, r)),
                    _ => None,
                };
                let cur = WINDOW_SIZE_CHOICES
                    .iter()
                    .position(|&choice| choice == current)
                    .unwrap_or(0) as isize;
                let next = (cur + dir).rem_euclid(WINDOW_SIZE_CHOICES.len() as isize) as usize;
                match WINDOW_SIZE_CHOICES[next] {
                    Some((c, r)) => {
                        config.window.columns = Some(c);
                        config.window.rows = Some(r);
                    }
                    None => {
                        config.window.columns = None;
                        config.window.rows = None;
                    }
                }
            }
            PrefField::Scrollback => {
                let cur = SCROLLBACK_CHOICES
                    .iter()
                    .position(|&s| s == config.terminal.scrollback)
                    .unwrap_or(2) as isize;
                let next = (cur + dir).rem_euclid(SCROLLBACK_CHOICES.len() as isize) as usize;
                config.terminal.scrollback = SCROLLBACK_CHOICES[next];
            }
            PrefField::CursorStyle => {
                let cur = CURSOR_STYLE_CHOICES
                    .iter()
                    .position(|&c| c.eq_ignore_ascii_case(&config.terminal.cursor_style))
                    .unwrap_or(0) as isize;
                let next = (cur + dir).rem_euclid(CURSOR_STYLE_CHOICES.len() as isize) as usize;
                config.terminal.cursor_style = CURSOR_STYLE_CHOICES[next].to_string();
            }
            PrefField::CursorBlink => {
                config.terminal.cursor_blink = !config.terminal.cursor_blink;
            }
            PrefField::ShowMenuBar => {
                config.window.show_menu_bar = !config.window.show_menu_bar;
            }
            PrefField::RendererBackend => {
                let cur = BACKEND_CHOICES
                    .iter()
                    .position(|&b| b.eq_ignore_ascii_case(&config.renderer.backend))
                    .unwrap_or(0) as isize;
                let next = (cur + dir).rem_euclid(BACKEND_CHOICES.len() as isize) as usize;
                config.renderer.backend = BACKEND_CHOICES[next].to_string();
            }
            PrefField::AllowOsc52 => {
                config.terminal.allow_osc52 = !config.terminal.allow_osc52;
            }
            PrefField::IpcEnabled => {
                config.ipc.enabled = !config.ipc.enabled;
            }
            PrefField::IpcAllowExecute => {
                // 3-mode cycle: 0 = Ask in UI, 1 = Read-Only, 2 = Auto-Allow
                let cur: isize = if config.ipc.allow_execute {
                    2
                } else if config.ipc.prompt_on_execute {
                    0
                } else {
                    1
                };
                match (cur + dir).rem_euclid(3) {
                    0 => {
                        config.ipc.allow_execute = false;
                        config.ipc.prompt_on_execute = true;
                    }
                    1 => {
                        config.ipc.allow_execute = false;
                        config.ipc.prompt_on_execute = false;
                    }
                    _ => {
                        config.ipc.allow_execute = true;
                        config.ipc.prompt_on_execute = true;
                    }
                }
            }
        }
    }
}

fn field_label(field: PrefField, s: &'static Strings) -> &'static str {
    match field {
        PrefField::Language => s.pref_language,
        PrefField::Theme => s.pref_theme,
        PrefField::Opacity => s.pref_opacity,
        PrefField::TransparentChrome => s.pref_transparent_chrome,
        PrefField::FontFamily => s.pref_font_family,
        PrefField::FontSize => s.pref_font_size,
        PrefField::Padding => s.pref_padding,
        PrefField::WindowSize => s.pref_window_size,
        PrefField::Scrollback => s.pref_scrollback,
        PrefField::CursorStyle => s.pref_cursor_style,
        PrefField::CursorBlink => s.pref_cursor_blink,
        PrefField::ShowMenuBar => s.pref_menu_bar,
        PrefField::RendererBackend => s.pref_renderer,
        PrefField::AllowOsc52 => s.pref_osc52,
        PrefField::IpcEnabled => s.pref_ipc_enabled,
        PrefField::IpcAllowExecute => s.pref_ipc_execute,
    }
}

fn format_field_value(
    field: PrefField,
    config: &Config,
    locale: Locale,
    s: &'static Strings,
) -> String {
    match field {
        PrefField::Language => {
            if config.window.language.trim().is_empty()
                || config.window.language.eq_ignore_ascii_case("auto")
            {
                format!("{} ({})", s.val_auto, locale.code())
            } else {
                Locale::from_code(&config.window.language)
                    .map(|l| l.native_name().to_string())
                    .unwrap_or_else(|| config.window.language.clone())
            }
        }
        PrefField::Theme => config
            .matching_theme_index()
            .map(|i| THEME_PRESETS[i].name.to_string())
            .unwrap_or_else(|| s.val_custom.to_string()),
        PrefField::Opacity => format!("{:.0}%", config.window.opacity * 100.0),
        PrefField::TransparentChrome => on_off(config.window.transparent_chrome, s),
        PrefField::FontFamily => {
            if config.font.family.trim().is_empty() {
                s.val_system_default.to_string()
            } else {
                config.font.family.clone()
            }
        }
        PrefField::FontSize => format!("{:.0} px", config.font.size),
        PrefField::Padding => format!("{} px", config.window.padding_x),
        PrefField::WindowSize => match (config.window.columns, config.window.rows) {
            (Some(c), Some(r)) => format!("{c}x{r} (cols)"),
            (Some(c), None) => format!("{c} cols x {}px", config.window.height),
            (None, Some(r)) => format!("{}px x {r} rows", config.window.width),
            (None, None) => format!(
                "{} ({}x{})",
                s.val_auto, config.window.width, config.window.height
            ),
        },
        PrefField::Scrollback => format!("{} {}", config.terminal.scrollback, s.val_lines_suffix),
        PrefField::CursorStyle => match config.cursor_shape() {
            crate::terminal::cell::CursorShape::Block => s.val_cursor_block.to_string(),
            crate::terminal::cell::CursorShape::Bar => s.val_cursor_bar.to_string(),
            crate::terminal::cell::CursorShape::Underline => s.val_cursor_underline.to_string(),
        },
        PrefField::CursorBlink => on_off(config.terminal.cursor_blink, s),
        PrefField::ShowMenuBar => on_off(config.window.show_menu_bar, s),
        PrefField::RendererBackend => config.renderer.backend.to_ascii_uppercase(),
        PrefField::AllowOsc52 => on_off(config.terminal.allow_osc52, s),
        PrefField::IpcEnabled => on_off(config.ipc.enabled, s),
        PrefField::IpcAllowExecute => {
            if config.ipc.allow_execute {
                s.val_mcp_auto.to_string()
            } else if config.ipc.prompt_on_execute {
                s.val_mcp_ask.to_string()
            } else {
                s.val_mcp_readonly.to_string()
            }
        }
    }
}

fn on_off(val: bool, s: &'static Strings) -> String {
    if val {
        s.val_on.to_string()
    } else {
        s.val_off.to_string()
    }
}

fn is_field_editable(field: PrefField) -> bool {
    matches!(
        field,
        PrefField::Language
            | PrefField::Opacity
            | PrefField::FontFamily
            | PrefField::FontSize
            | PrefField::Padding
            | PrefField::WindowSize
            | PrefField::Scrollback
    )
}

fn initial_edit_text(field: PrefField, config: &Config) -> String {
    match field {
        PrefField::Language => config.window.language.clone(),
        PrefField::Opacity => format!("{:.0}", config.window.opacity * 100.0),
        PrefField::FontFamily => config.font.family.clone(),
        PrefField::FontSize => {
            if (config.font.size.fract()).abs() < 0.05 {
                format!("{:.0}", config.font.size)
            } else {
                format!("{:.1}", config.font.size)
            }
        }
        PrefField::Padding => {
            if config.window.padding_x == config.window.padding_y {
                config.window.padding_x.to_string()
            } else {
                format!("{}x{}", config.window.padding_x, config.window.padding_y)
            }
        }
        PrefField::WindowSize => match (config.window.columns, config.window.rows) {
            (Some(c), Some(r)) => format!("{c}x{r}"),
            (Some(c), None) => format!("{c}x30"),
            (None, Some(r)) => format!("100x{r}"),
            (None, None) => format!("{}x{}px", config.window.width, config.window.height),
        },
        PrefField::Scrollback => config.terminal.scrollback.to_string(),
        _ => String::new(),
    }
}

fn apply_edit_text(
    field: PrefField,
    raw: &str,
    available_fonts: &[String],
    config: &mut Config,
) -> Result<(), String> {
    let trimmed = raw.trim();
    match field {
        PrefField::Language => {
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
                config.window.language = "auto".to_string();
                Ok(())
            } else if let Some(loc) = Locale::from_code(trimmed) {
                config.window.language = loc.code().to_string();
                Ok(())
            } else {
                Err("invalid language".to_string())
            }
        }
        PrefField::Opacity => {
            let had_pct = trimmed.ends_with('%');
            let num_str = trimmed.trim_end_matches('%').trim().replace(',', ".");
            let val: f32 = num_str
                .parse()
                .map_err(|_| "opacity: 0..100%".to_string())?;
            if !val.is_finite() || !(0.0..=100.0).contains(&val) {
                return Err("opacity: 0..100%".to_string());
            }
            let normalized = if had_pct || val > 1.0 {
                val / 100.0
            } else {
                val
            };
            config.window.opacity = normalized;
            Ok(())
        }
        PrefField::FontFamily => {
            if trimmed.is_empty() {
                config.font.family.clear();
                return Ok(());
            }
            if !available_fonts.is_empty() {
                let matched = available_fonts
                    .iter()
                    .find(|f| f.eq_ignore_ascii_case(trimmed))
                    .cloned()
                    .ok_or_else(|| "font not installed".to_string())?;
                config.font.family = matched;
            } else {
                config.font.family = trimmed.to_string();
            }
            Ok(())
        }
        PrefField::FontSize => {
            let lower = trimmed.to_ascii_lowercase();
            let num_str = lower.trim_end_matches("px").trim().replace(',', ".");
            let val: f32 = num_str
                .parse()
                .map_err(|_| "font size: 8..72".to_string())?;
            if !val.is_finite() || !(8.0..=72.0).contains(&val) {
                return Err("font size: 8..72".to_string());
            }
            config.font.size = val;
            Ok(())
        }
        PrefField::Padding => {
            let lower = trimmed.to_ascii_lowercase();
            let cleaned = lower.trim_end_matches("px").trim();
            if let Some((a, b)) = split_two_dims(cleaned) {
                let px: u32 = a.parse().map_err(|_| "padding: 0..128".to_string())?;
                let py: u32 = b.parse().map_err(|_| "padding: 0..128".to_string())?;
                if px > 128 || py > 128 {
                    return Err("padding: 0..128".to_string());
                }
                config.window.padding_x = px;
                config.window.padding_y = py;
                Ok(())
            } else {
                let p: u32 = cleaned.parse().map_err(|_| "padding: 0..128".to_string())?;
                if p > 128 {
                    return Err("padding: 0..128".to_string());
                }
                config.window.padding_x = p;
                config.window.padding_y = p;
                Ok(())
            }
        }
        PrefField::WindowSize => {
            if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
                config.window.columns = None;
                config.window.rows = None;
                return Ok(());
            }
            let lower = trimmed.to_ascii_lowercase();
            if let Some(px_part) = lower.strip_suffix("px") {
                let (a, b) = split_two_dims(px_part.trim())
                    .ok_or_else(|| "size: COLSxROWS or WxHpx".to_string())?;
                let w: u32 = a.parse().map_err(|_| "width: 200..8192px".to_string())?;
                let h: u32 = b.parse().map_err(|_| "height: 120..8192px".to_string())?;
                if !(200..=8192).contains(&w) || !(120..=8192).contains(&h) {
                    return Err("size: 200..8192 x 120..8192px".to_string());
                }
                config.window.width = w;
                config.window.height = h;
                config.window.columns = None;
                config.window.rows = None;
                Ok(())
            } else {
                let cleaned = lower
                    .trim_end_matches("(cols)")
                    .trim_end_matches("cols")
                    .trim();
                let (a, b) = split_two_dims(cleaned)
                    .ok_or_else(|| "size: COLSxROWS or WxHpx".to_string())?;
                let c: u16 = a.parse().map_err(|_| "cols: 20..500".to_string())?;
                let r: u16 = b.parse().map_err(|_| "rows: 5..200".to_string())?;
                if !(20..=500).contains(&c) || !(5..=200).contains(&r) {
                    return Err("size: 20..500 x 5..200".to_string());
                }
                config.window.columns = Some(c);
                config.window.rows = Some(r);
                Ok(())
            }
        }
        PrefField::Scrollback => {
            let lower = trimmed.to_ascii_lowercase();
            let cleaned = lower
                .trim_end_matches("lines")
                .trim_end_matches("linhas")
                .trim_end_matches("líneas")
                .trim_end_matches("lignes")
                .trim_end_matches("zeilen")
                .trim();
            if cleaned.is_empty()
                || !cleaned
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, ',' | '_' | ' '))
            {
                return Err("scrollback: 0..200000".to_string());
            }
            let digits: String = cleaned.chars().filter(|c| c.is_ascii_digit()).collect();
            let val: usize = digits
                .parse()
                .map_err(|_| "scrollback: 0..200000".to_string())?;
            if val > 200_000 {
                return Err("scrollback: 0..200000".to_string());
            }
            config.terminal.scrollback = val;
            Ok(())
        }
        _ => Ok(()),
    }
}

fn split_two_dims(s: &str) -> Option<(&str, &str)> {
    for sep in ['x', 'X', '×', ','] {
        if let Some((a, b)) = s.split_once(sep) {
            return Some((a.trim(), b.trim()));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycles_language_theme_and_font_settings() {
        let mut cfg = Config::default();
        let mut prefs = PreferencesState::default();
        prefs.open_with_fonts(vec!["DejaVu Sans Mono".to_string()]);

        // Row 0 = Language: "auto" -> "pt-BR"
        assert_eq!(
            prefs.adjust_selected(1, &mut cfg),
            PrefOutcome::ConfigChanged
        );
        assert_eq!(cfg.window.language, "pt-BR");

        // Row 1 = Theme: Tokyo Night -> Catppuccin Mocha
        prefs.move_selection(1);
        prefs.adjust_selected(1, &mut cfg);
        assert_eq!(cfg.matching_theme_index(), Some(1));

        // Row 2 = Opacity: 1.0 -> 0.95, and stepping backwards wraps to 0.0 (fully transparent)
        prefs.move_selection(1);
        prefs.adjust_selected(1, &mut cfg);
        assert!((cfg.window.opacity - 0.95).abs() < 0.01);
        prefs.adjust_selected(-1, &mut cfg);
        prefs.adjust_selected(-1, &mut cfg);
        assert!((cfg.window.opacity - 0.0).abs() < 0.01);

        // Row 3 = TransparentChrome: true -> false
        prefs.move_selection(1);
        assert!(cfg.window.transparent_chrome);
        prefs.adjust_selected(1, &mut cfg);
        assert!(!cfg.window.transparent_chrome);

        // Row 4 = FontFamily: "" -> DejaVu Sans Mono
        prefs.move_selection(1);
        prefs.adjust_selected(1, &mut cfg);
        assert_eq!(cfg.font.family, "DejaVu Sans Mono");

        // Row 5 = FontSize: 15.0 -> 16.0
        prefs.move_selection(1);
        prefs.adjust_selected(1, &mut cfg);
        assert_eq!(cfg.font.size, 16.0);
    }

    #[test]
    fn cycles_cursor_preferences() {
        let mut cfg = Config::default();
        let mut prefs = PreferencesState::default();
        prefs.open_with_fonts(Vec::new());

        // Jump to CursorStyle dynamically and cycle block -> bar -> underline -> block
        let cursor_idx = PREF_FIELDS
            .iter()
            .position(|&f| f == PrefField::CursorStyle)
            .expect("CursorStyle field present");
        prefs.selected_idx = cursor_idx;
        assert_eq!(
            prefs.adjust_selected(1, &mut cfg),
            PrefOutcome::ConfigChanged
        );
        assert_eq!(cfg.terminal.cursor_style, "bar");
        prefs.adjust_selected(1, &mut cfg);
        assert_eq!(cfg.terminal.cursor_style, "underline");
        prefs.adjust_selected(1, &mut cfg);
        assert_eq!(cfg.terminal.cursor_style, "block");

        // CursorBlink (index 7): true -> false -> true
        prefs.move_selection(1);
        assert!(cfg.terminal.cursor_blink);
        prefs.adjust_selected(1, &mut cfg);
        assert!(!cfg.terminal.cursor_blink);
        prefs.adjust_selected(1, &mut cfg);
        assert!(cfg.terminal.cursor_blink);
    }

    #[test]
    fn cycles_mcp_execution_policy_and_defaults_off() {
        let mut cfg = Config::default();
        assert!(!cfg.ipc.enabled);
        assert!(!cfg.ipc.allow_execute);
        assert!(cfg.ipc.prompt_on_execute);

        let mut prefs = PreferencesState::default();
        prefs.open_with_fonts(Vec::new());

        let ipc_exec_idx = PREF_FIELDS
            .iter()
            .position(|&f| f == PrefField::IpcAllowExecute)
            .expect("IpcAllowExecute field present");
        prefs.selected_idx = ipc_exec_idx;

        // Default Ask in UI -> Read-Only -> Auto-Allow -> Ask in UI
        prefs.adjust_selected(1, &mut cfg);
        assert!(!cfg.ipc.allow_execute && !cfg.ipc.prompt_on_execute);

        prefs.adjust_selected(1, &mut cfg);
        assert!(cfg.ipc.allow_execute);

        prefs.adjust_selected(1, &mut cfg);
        assert!(!cfg.ipc.allow_execute && cfg.ipc.prompt_on_execute);
    }

    #[test]
    fn cycles_initial_window_size_in_columns_and_rows() {
        let mut cfg = Config::default();
        assert_eq!(cfg.window.columns, None);
        assert_eq!(cfg.window.rows, None);

        let mut prefs = PreferencesState::default();
        prefs.open_with_fonts(Vec::new());
        let size_idx = PREF_FIELDS
            .iter()
            .position(|&f| f == PrefField::WindowSize)
            .expect("WindowSize field present");
        prefs.selected_idx = size_idx;

        // Auto -> 80x24 -> 100x30 -> 120x36
        prefs.adjust_selected(1, &mut cfg);
        assert_eq!((cfg.window.columns, cfg.window.rows), (Some(80), Some(24)));
        prefs.adjust_selected(1, &mut cfg);
        assert_eq!((cfg.window.columns, cfg.window.rows), (Some(100), Some(30)));
        prefs.adjust_selected(1, &mut cfg);
        assert_eq!((cfg.window.columns, cfg.window.rows), (Some(120), Some(36)));
    }

    #[test]
    fn inline_manual_edit_parses_custom_values() {
        let mut cfg = Config::default();
        let mut prefs = PreferencesState::default();
        prefs.open_with_fonts(Vec::new());

        // Edit Opacity to "73%"
        let op_idx = PREF_FIELDS
            .iter()
            .position(|&f| f == PrefField::Opacity)
            .unwrap();
        assert!(prefs.start_editing_row(op_idx, &cfg));
        prefs.clear_edit_text();
        prefs.push_edit_text("73%");
        assert_eq!(
            prefs.commit_editing(&mut cfg, Locale::EnUs),
            PrefOutcome::ConfigChanged
        );
        assert!((cfg.window.opacity - 0.73).abs() < 0.001);

        // Edit Initial Size to "115x34" (cols x rows) and then "1280x720px"
        let sz_idx = PREF_FIELDS
            .iter()
            .position(|&f| f == PrefField::WindowSize)
            .unwrap();
        assert!(prefs.start_editing_row(sz_idx, &cfg));
        prefs.clear_edit_text();
        prefs.push_edit_text("115x34");
        assert_eq!(
            prefs.commit_editing(&mut cfg, Locale::EnUs),
            PrefOutcome::ConfigChanged
        );
        assert_eq!((cfg.window.columns, cfg.window.rows), (Some(115), Some(34)));

        assert!(prefs.start_editing_row(sz_idx, &cfg));
        prefs.clear_edit_text();
        prefs.push_edit_text("1280x720px");
        assert_eq!(
            prefs.commit_editing(&mut cfg, Locale::EnUs),
            PrefOutcome::ConfigChanged
        );
        assert_eq!((cfg.window.columns, cfg.window.rows), (None, None));
        assert_eq!((cfg.window.width, cfg.window.height), (1280, 720));

        // Edit Font Size to "13.5"
        let fs_idx = PREF_FIELDS
            .iter()
            .position(|&f| f == PrefField::FontSize)
            .unwrap();
        assert!(prefs.start_editing_row(fs_idx, &cfg));
        prefs.clear_edit_text();
        prefs.push_edit_text("13.5");
        assert_eq!(
            prefs.commit_editing(&mut cfg, Locale::EnUs),
            PrefOutcome::ConfigChanged
        );
        assert!((cfg.font.size - 13.5).abs() < 0.01);
    }

    #[test]
    fn invalid_manual_edits_are_discarded_and_preserve_current_values() {
        let mut cfg = Config::default();
        cfg.window.opacity = 0.85;
        cfg.font.size = 15.0;
        cfg.font.family = "DejaVu Sans Mono".to_string();
        cfg.window.padding_x = 8;
        cfg.window.padding_y = 8;
        cfg.window.columns = Some(100);
        cfg.window.rows = Some(30);
        cfg.terminal.scrollback = 10_000;

        let mut prefs = PreferencesState::default();
        prefs.open_with_fonts(vec!["DejaVu Sans Mono".to_string()]);

        let cases: &[(PrefField, &str)] = &[
            (PrefField::Opacity, "150%"),
            (PrefField::Opacity, "-5"),
            (PrefField::Opacity, "abc"),
            (PrefField::FontSize, "999"),
            (PrefField::FontSize, "4"),
            (PrefField::FontFamily, "NonExistentFont123"),
            (PrefField::Padding, "500"),
            (PrefField::WindowSize, "5x5"),
            (PrefField::WindowSize, "999x999"),
            (PrefField::WindowSize, "100x50px"),
            (PrefField::Scrollback, "123abc"),
            (PrefField::Scrollback, "999999"),
            (PrefField::Language, "zz-ZZ"),
        ];

        for &(field, bad_input) in cases {
            let idx = PREF_FIELDS.iter().position(|&f| f == field).unwrap();
            assert!(prefs.start_editing_row(idx, &cfg));
            prefs.clear_edit_text();
            prefs.push_edit_text(bad_input);
            let outcome = prefs.commit_editing(&mut cfg, Locale::PtBr);
            assert_eq!(outcome, PrefOutcome::Redraw, "should reject '{bad_input}'");
            assert!(!prefs.is_editing(), "invalid draft must be discarded");
            assert!(prefs.status_msg.is_some());
        }

        // Every single current value must remain completely untouched
        assert!((cfg.window.opacity - 0.85).abs() < 0.001);
        assert_eq!(cfg.font.size, 15.0);
        assert_eq!(cfg.font.family, "DejaVu Sans Mono");
        assert_eq!((cfg.window.padding_x, cfg.window.padding_y), (8, 8));
        assert_eq!((cfg.window.columns, cfg.window.rows), (Some(100), Some(30)));
        assert_eq!(cfg.terminal.scrollback, 10_000);
        assert_eq!(cfg.window.language, "auto");
    }
}
