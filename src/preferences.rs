use crate::config::{Config, THEME_PRESETS};
use crate::i18n::{Locale, Strings, LANGUAGE_CHOICES};
use crate::workspace::Rect;

const PADDING_CHOICES: &[u32] = &[0, 4, 8, 12, 16, 24];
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
}

#[derive(Debug, Clone)]
pub struct PreferencesRenderData {
    pub rect: Rect,
    pub title: &'static str,
    pub rows: Vec<PrefRowView>,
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
    SaveRequested,
    CloseRequested,
}

/// Interactive self-drawn Preferences dialog state.
#[derive(Debug, Default)]
pub struct PreferencesState {
    pub open: bool,
    pub selected_idx: usize,
    pub hovered_idx: Option<usize>,
    pub save_hovered: bool,
    pub close_hovered: bool,
    pub available_fonts: Vec<String>,
    pub status_msg: Option<String>,
}

impl PreferencesState {
    pub fn open_with_fonts(&mut self, fonts: Vec<String>) {
        self.open = true;
        self.selected_idx = 0;
        self.hovered_idx = None;
        self.save_hovered = false;
        self.close_hovered = false;
        self.available_fonts = fonts;
        self.status_msg = None;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.hovered_idx = None;
        self.save_hovered = false;
        self.close_hovered = false;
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
        let row_h = cell_h + 9;
        let header_h = cell_h + 18;
        let footer_h = cell_h + 28;
        let desired_w = (cell_w * 66 + 32).max(480);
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

            rows.push(PrefRowView {
                field,
                label: field_label(field, s),
                value: format_field_value(field, config, locale, s),
                rect: row_rect,
                left_btn,
                right_btn,
                selected: self.selected_idx == i,
                hovered: self.hovered_idx == Some(i),
            });
            cy += row_h;
        }

        let footer_btn_h = cell_h + 10;
        let footer_btn_y = y0 + panel_h.saturating_sub(footer_btn_h + 10);
        let close_w = (s.btn_close.chars().count() as u32 * cell_w + 24).max(96);
        let save_w = (s.btn_save_toml.chars().count() as u32 * cell_w + 24).max(130);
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

        PreferencesRenderData {
            rect: panel_rect,
            title: s.prefs_title,
            rows,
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
        let prev = (self.hovered_idx, self.save_hovered, self.close_hovered);
        let data = self.compute_render_data(config, locale, win_w, win_h, cell_w, cell_h);

        self.hovered_idx = data
            .rows
            .iter()
            .enumerate()
            .find(|(_, r)| r.rect.contains(px, py))
            .map(|(i, _)| i);
        self.save_hovered = data.save_btn.contains(px, py);
        self.close_hovered = data.close_btn.contains(px, py);

        prev != (self.hovered_idx, self.save_hovered, self.close_hovered)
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

        if data.save_btn.contains(px, py) {
            return PrefOutcome::SaveRequested;
        }
        if data.close_btn.contains(px, py) || !data.rect.contains(px, py) {
            return PrefOutcome::CloseRequested;
        }

        for (i, row) in data.rows.iter().enumerate() {
            if row.rect.contains(px, py) {
                self.selected_idx = i;
                self.status_msg = None;
                let dir = if row.left_btn.contains(px, py) { -1 } else { 1 };
                self.step_field(row.field, dir, config);
                return PrefOutcome::ConfigChanged;
            }
        }

        PrefOutcome::Redraw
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
                config.ipc.allow_execute = !config.ipc.allow_execute;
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
        PrefField::IpcAllowExecute => on_off(config.ipc.allow_execute, s),
    }
}

fn on_off(val: bool, s: &'static Strings) -> String {
    if val {
        s.val_on.to_string()
    } else {
        s.val_off.to_string()
    }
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

        // Jump to CursorStyle (index 8) and cycle block -> bar -> underline -> block
        prefs.selected_idx = 8;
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
}
