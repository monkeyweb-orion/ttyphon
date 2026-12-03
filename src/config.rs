use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::renderer::RendererPreference;
use crate::terminal::cell::{CursorShape, Rgb};
use crate::terminal::palette::Palette;

pub const DEFAULT_CONFIG_TOML: &str = r##"# ttyphon configuration (~/.config/ttyphon/ttyphon.toml)

[window]
width = 960
height = 600
# Optional initial size in character cells (overrides width/height when set)
# columns = 120
# rows = 36
padding_x = 8
padding_y = 8
title = "ttyphon"
show_menu_bar = true
# Background opacity from 0.0 (fully transparent) to 1.0 (opaque); requires a Wayland/X11 compositor
opacity = 1.0
# Apply background opacity to the menu bar and tab bar as well
transparent_chrome = true
# "auto" (OS locale), "pt-BR", "en-US", "es-ES", "fr-FR", "de-DE"
language = "auto"

[font]
# Leave empty to auto-detect the system monospace font
family = ""
size = 15.0

[terminal]
# Leave empty to use $SHELL or /bin/sh
shell = ""
scrollback = 10000
# Allow terminal apps (e.g. tmux/neovim) to write to clipboard via OSC 52
allow_osc52 = true
# Default cursor shape: "block", "bar", or "underline"
cursor_style = "block"
cursor_blink = true
cursor_blink_interval_ms = 530
# Inherit active pane working directory when opening new tabs or splits
inherit_cwd = true
# Show subtle OSC 133 command status markers on the left edge of prompt lines
show_prompt_markers = true
# Ask before closing a pane that has an active foreground process
confirm_close_running = true
# Enable programming ligatures via cosmic-text run shaping
ligatures = true

[renderer]
# "auto", "cpu", or "gpu"
backend = "auto"

[colors]
foreground = "#C0CAF5"
background = "#16161E"
cursor = "#7AA2F7"
selection_bg = "#33467C"
selection_fg = "#C0CAF5"

[ipc]
# Opt-in local Unix socket (0600 permissions) for AI/MCP & external tooling integration
enabled = false
# When true, external IPC/MCP clients may send Enter (\r) without interactive UI approval
allow_execute = false
# When true (and allow_execute = false), prompt inside ttyphon UI to approve/deny MCP execute=true requests
prompt_on_execute = true

[keybindings]
# Override any shortcut: "Ctrl+Shift+P" = "command_palette", or set to "none" to unbind
"##;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub window: WindowConfig,
    pub font: FontConfig,
    pub terminal: TerminalConfig,
    pub renderer: RendererConfig,
    pub colors: ColorsConfig,
    pub ipc: IpcConfig,
    pub keybindings: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct IpcConfig {
    pub enabled: bool,
    pub allow_execute: bool,
    pub prompt_on_execute: bool,
}

impl Default for IpcConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            allow_execute: false,
            prompt_on_execute: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowConfig {
    pub width: u32,
    pub height: u32,
    pub columns: Option<u16>,
    pub rows: Option<u16>,
    pub padding_x: u32,
    pub padding_y: u32,
    pub title: String,
    pub show_menu_bar: bool,
    pub opacity: f32,
    pub transparent_chrome: bool,
    pub language: String,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            width: 960,
            height: 600,
            columns: None,
            rows: None,
            padding_x: 8,
            padding_y: 8,
            title: "ttyphon".to_string(),
            show_menu_bar: true,
            opacity: 1.0,
            transparent_chrome: true,
            language: "auto".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct FontConfig {
    pub family: String,
    pub size: f32,
}

impl Default for FontConfig {
    fn default() -> Self {
        Self {
            family: String::new(),
            size: 15.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TerminalConfig {
    pub shell: String,
    pub scrollback: usize,
    pub allow_osc52: bool,
    pub cursor_style: String,
    pub cursor_blink: bool,
    pub cursor_blink_interval_ms: u64,
    pub inherit_cwd: bool,
    pub show_prompt_markers: bool,
    pub confirm_close_running: bool,
    pub ligatures: bool,
}

impl Default for TerminalConfig {
    fn default() -> Self {
        Self {
            shell: String::new(),
            scrollback: 10_000,
            allow_osc52: true,
            cursor_style: "block".to_string(),
            cursor_blink: true,
            cursor_blink_interval_ms: 530,
            inherit_cwd: true,
            show_prompt_markers: true,
            confirm_close_running: true,
            ligatures: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RendererConfig {
    pub backend: String,
}

impl Default for RendererConfig {
    fn default() -> Self {
        Self {
            backend: "auto".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ColorsConfig {
    pub foreground: Option<String>,
    pub background: Option<String>,
    pub cursor: Option<String>,
    pub selection_bg: Option<String>,
    pub selection_fg: Option<String>,
    pub ansi: Option<Vec<String>>,
}

/// Built-in color theme preset selectable from Preferences.
#[derive(Debug, Clone, Copy)]
pub struct ThemePreset {
    pub name: &'static str,
    pub foreground: &'static str,
    pub background: &'static str,
    pub cursor: &'static str,
    pub selection_bg: &'static str,
    pub selection_fg: &'static str,
}

pub const THEME_PRESETS: &[ThemePreset] = &[
    ThemePreset {
        name: "Tokyo Night",
        foreground: "#C0CAF5",
        background: "#16161E",
        cursor: "#7AA2F7",
        selection_bg: "#33467C",
        selection_fg: "#C0CAF5",
    },
    ThemePreset {
        name: "Catppuccin Mocha",
        foreground: "#CDD6F4",
        background: "#1E1E2E",
        cursor: "#F5E0DC",
        selection_bg: "#45475A",
        selection_fg: "#CDD6F4",
    },
    ThemePreset {
        name: "Dracula",
        foreground: "#F8F8F2",
        background: "#282A36",
        cursor: "#BD93F9",
        selection_bg: "#44475A",
        selection_fg: "#F8F8F2",
    },
    ThemePreset {
        name: "Gruvbox Dark",
        foreground: "#EBDBB2",
        background: "#1D2021",
        cursor: "#FE8019",
        selection_bg: "#504945",
        selection_fg: "#EBDBB2",
    },
    ThemePreset {
        name: "Solarized Light",
        foreground: "#586E75",
        background: "#FDF6E3",
        cursor: "#268BD2",
        selection_bg: "#EEE8D5",
        selection_fg: "#073642",
    },
    ThemePreset {
        name: "Matrix",
        foreground: "#00FF41",
        background: "#000000",
        cursor: "#39FF14",
        selection_bg: "#003B00",
        selection_fg: "#B8FFBE",
    },
];

impl Config {
    pub fn default_config_path() -> Option<PathBuf> {
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            if !xdg.is_empty() {
                return Some(PathBuf::from(xdg).join("ttyphon").join("ttyphon.toml"));
            }
        }
        std::env::var("HOME")
            .ok()
            .filter(|h| !h.is_empty())
            .map(|home| {
                PathBuf::from(home)
                    .join(".config")
                    .join("ttyphon")
                    .join("ttyphon.toml")
            })
    }

    pub fn resolve_config_path(explicit_path: Option<&Path>) -> Option<PathBuf> {
        explicit_path
            .map(PathBuf::from)
            .or_else(Self::default_config_path)
    }

    pub fn load(explicit_path: Option<&Path>) -> Self {
        let path = Self::resolve_config_path(explicit_path);

        let Some(path) = path else {
            return Self::default();
        };

        if !path.exists() {
            return Self::default();
        }

        match fs::read_to_string(&path) {
            Ok(content) => match toml::from_str::<Config>(&content) {
                Ok(mut cfg) => {
                    cfg.sanitize();
                    cfg
                }
                Err(err) => {
                    eprintln!("Warning: failed to parse config {}: {err}", path.display());
                    Self::default()
                }
            },
            Err(err) => {
                eprintln!("Warning: failed to read config {}: {err}", path.display());
                Self::default()
            }
        }
    }

    pub fn save(&self, explicit_path: Option<&Path>) -> Result<PathBuf, String> {
        let path = Self::resolve_config_path(explicit_path)
            .ok_or_else(|| "Could not determine config file path ($HOME not set)".to_string())?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "Failed to create config directory {}: {e}",
                    parent.display()
                )
            })?;
        }
        let content = toml::to_string_pretty(self)
            .map_err(|e| format!("Failed to serialize config TOML: {e}"))?;
        fs::write(&path, content)
            .map_err(|e| format!("Failed to write config {}: {e}", path.display()))?;
        Ok(path)
    }

    pub fn apply_theme_preset(&mut self, preset: &ThemePreset) {
        self.colors.foreground = Some(preset.foreground.to_string());
        self.colors.background = Some(preset.background.to_string());
        self.colors.cursor = Some(preset.cursor.to_string());
        self.colors.selection_bg = Some(preset.selection_bg.to_string());
        self.colors.selection_fg = Some(preset.selection_fg.to_string());
    }

    pub fn matching_theme_index(&self) -> Option<usize> {
        let bg = self
            .colors
            .background
            .as_deref()
            .unwrap_or("#16161E")
            .trim()
            .to_ascii_uppercase();
        THEME_PRESETS
            .iter()
            .position(|p| p.background.eq_ignore_ascii_case(&bg))
    }

    fn sanitize(&mut self) {
        self.window.width = self.window.width.clamp(200, 8192);
        self.window.height = self.window.height.clamp(120, 8192);
        self.window.columns = self
            .window
            .columns
            .filter(|&c| c > 0)
            .map(|c| c.clamp(20, 500));
        self.window.rows = self.window.rows.filter(|&r| r > 0).map(|r| r.clamp(5, 200));
        self.window.padding_x = self.window.padding_x.min(128);
        self.window.padding_y = self.window.padding_y.min(128);
        self.window.opacity = if self.window.opacity.is_finite() {
            self.window.opacity.clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.font.size = self.font.size.clamp(8.0, 72.0);
        self.terminal.scrollback = self.terminal.scrollback.min(200_000);
        self.terminal.cursor_style = CursorShape::from_config_str(&self.terminal.cursor_style)
            .as_config_str()
            .to_string();
        self.terminal.cursor_blink_interval_ms =
            self.terminal.cursor_blink_interval_ms.clamp(150, 2000);
    }

    pub fn cursor_shape(&self) -> CursorShape {
        CursorShape::from_config_str(&self.terminal.cursor_style)
    }

    pub fn renderer_preference(&self) -> RendererPreference {
        match self.renderer.backend.trim().to_ascii_lowercase().as_str() {
            "cpu" => RendererPreference::Cpu,
            "gpu" => RendererPreference::Gpu,
            _ => RendererPreference::Auto,
        }
    }

    pub fn shell_override(&self) -> Option<&str> {
        let s = self.terminal.shell.trim();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }

    pub fn font_family_override(&self) -> Option<&str> {
        let s = self.font.family.trim();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }

    pub fn build_palette(&self) -> Palette {
        let mut pal = Palette::default();
        if let Some(c) = self.colors.foreground.as_deref().and_then(parse_hex_rgb) {
            pal.default_fg = c;
        }
        if let Some(c) = self.colors.background.as_deref().and_then(parse_hex_rgb) {
            pal.default_bg = c;
        }
        if let Some(c) = self.colors.cursor.as_deref().and_then(parse_hex_rgb) {
            pal.cursor = c;
        }
        if let Some(c) = self.colors.selection_bg.as_deref().and_then(parse_hex_rgb) {
            pal.selection_bg = c;
        }
        if let Some(c) = self.colors.selection_fg.as_deref().and_then(parse_hex_rgb) {
            pal.selection_fg = c;
        }
        if let Some(ref ansi) = self.colors.ansi {
            for (i, hex) in ansi.iter().take(16).enumerate() {
                if let Some(rgb) = parse_hex_rgb(hex) {
                    pal.ansi[i] = rgb;
                }
            }
        }
        pal
    }
}

pub fn parse_hex_rgb(s: &str) -> Option<Rgb> {
    let hex = s.trim().strip_prefix('#').unwrap_or(s.trim());
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(Rgb::new(r, g, b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_default_config_toml() {
        let cfg: Config = toml::from_str(DEFAULT_CONFIG_TOML).expect("valid default TOML");
        assert_eq!(cfg.window.width, 960);
        assert_eq!(cfg.font.size, 15.0);
        assert_eq!(cfg.terminal.scrollback, 10_000);
        let pal = cfg.build_palette();
        assert_eq!(pal.default_bg, Rgb::new(0x16, 0x16, 0x1E));
        assert_eq!(pal.selection_bg, Rgb::new(0x33, 0x46, 0x7C));
    }

    #[test]
    fn parses_hex_colors() {
        assert_eq!(parse_hex_rgb("#FF8800"), Some(Rgb::new(255, 136, 0)));
        assert_eq!(parse_hex_rgb("1a2b3c"), Some(Rgb::new(0x1a, 0x2b, 0x3c)));
        assert_eq!(parse_hex_rgb("#FFF"), None);
    }

    #[test]
    fn parses_cursor_options_and_defaults() {
        let mut cfg: Config = toml::from_str(
            r#"
            [terminal]
            cursor_style = "beam"
            cursor_blink = false
            cursor_blink_interval_ms = 50
            "#,
        )
        .expect("valid cursor config");
        cfg.sanitize();
        assert_eq!(cfg.cursor_shape(), CursorShape::Bar);
        assert_eq!(cfg.terminal.cursor_style, "bar");
        assert!(!cfg.terminal.cursor_blink);
        assert_eq!(cfg.terminal.cursor_blink_interval_ms, 150);

        let default_cfg = Config::default();
        assert_eq!(default_cfg.cursor_shape(), CursorShape::Block);
        assert!(default_cfg.terminal.cursor_blink);
        assert_eq!(default_cfg.terminal.cursor_blink_interval_ms, 530);
    }

    #[test]
    fn parses_workspace_and_prompt_options() {
        let default_cfg = Config::default();
        assert!(default_cfg.terminal.inherit_cwd);
        assert!(default_cfg.terminal.show_prompt_markers);

        let cfg: Config = toml::from_str(
            r#"
            [terminal]
            inherit_cwd = false
            show_prompt_markers = false
            "#,
        )
        .expect("valid workspace options");
        assert!(!cfg.terminal.inherit_cwd);
        assert!(!cfg.terminal.show_prompt_markers);
    }

    #[test]
    fn parses_transparency_options_and_clamps_full_range() {
        let mut cfg: Config = toml::from_str(
            r#"
            [window]
            opacity = 0.0
            transparent_chrome = false
            "#,
        )
        .expect("valid transparency options");
        cfg.sanitize();
        assert_eq!(cfg.window.opacity, 0.0);
        assert!(!cfg.window.transparent_chrome);

        cfg.window.opacity = -0.5;
        cfg.sanitize();
        assert_eq!(cfg.window.opacity, 0.0);

        cfg.window.opacity = 1.5;
        cfg.sanitize();
        assert_eq!(cfg.window.opacity, 1.0);
    }

    #[test]
    fn parses_initial_columns_rows_and_matrix_theme() {
        let mut cfg: Config = toml::from_str(
            r#"
            [window]
            columns = 120
            rows = 36
            "#,
        )
        .expect("valid cell window size");
        cfg.sanitize();
        assert_eq!(cfg.window.columns, Some(120));
        assert_eq!(cfg.window.rows, Some(36));

        let matrix = THEME_PRESETS
            .iter()
            .find(|t| t.name == "Matrix")
            .expect("Matrix theme preset");
        cfg.apply_theme_preset(matrix);
        let pal = cfg.build_palette();
        assert_eq!(pal.default_fg, Rgb::new(0x00, 0xFF, 0x41));
        assert_eq!(pal.default_bg, Rgb::new(0x00, 0x00, 0x00));
    }
}
