pub mod atlas;
pub mod cpu;
pub mod font;
pub mod gpu;

use std::sync::Arc;

use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowAttributes};

use crate::menu::MenuRenderData;
use crate::palette_cmd::CommandPaletteRenderData;
use crate::preferences::PreferencesRenderData;
use crate::terminal::cell::Rgb;
use crate::terminal::palette::Palette;
use crate::terminal::{SearchMatch, Terminal};
use crate::workspace::Rect;

pub const DIVIDER_PX: u32 = 2;

/// Renderer backend preference for our hybrid GPU + CPU architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RendererPreference {
    Auto,
    Cpu,
    Gpu,
}

#[derive(Debug, Clone)]
pub struct RendererOptions {
    pub font_family: Option<String>,
    pub font_size: f32,
    pub padding_x: u32,
    pub padding_y: u32,
    pub preference: RendererPreference,
}

pub struct PaneRenderView<'a> {
    pub terminal: &'a Terminal,
    pub rect: Rect,
    pub focused: bool,
    pub zoomed: bool,
    pub window_focused: bool,
    pub cursor_visible_phase: bool,
    pub show_prompt_markers: bool,
    pub ligatures_enabled: bool,
    pub ime_preedit: Option<&'a str>,
    pub search_matches: &'a [SearchMatch],
    pub current_match: Option<usize>,
}

pub struct TabBarItem<'a> {
    pub title: &'a str,
    pub active: bool,
    pub has_activity: bool,
}

pub struct SearchOverlay<'a> {
    pub prompt: &'a str,
    pub query: &'a str,
    pub current_match: usize,
    pub total_matches: usize,
}

pub struct RenameTabRenderData<'a> {
    pub prompt: &'a str,
    pub value: &'a str,
}

#[derive(Debug, Clone)]
pub struct ConfirmDialogRenderData {
    pub rect: Rect,
    pub title: &'static str,
    pub body: String,
    pub allow_btn: Rect,
    pub allow_label: &'static str,
    pub allow_hovered: bool,
    pub deny_btn: Rect,
    pub deny_label: &'static str,
    pub deny_hovered: bool,
}

pub struct RenderFrame<'a> {
    pub panes: &'a [PaneRenderView<'a>],
    pub dividers: &'a [Rect],
    pub tabs: &'a [TabBarItem<'a>],
    pub tab_bar_y: u32,
    pub tab_bar_height: u32,
    pub opacity: f32,
    pub transparent_chrome: bool,
    pub menu: Option<&'a MenuRenderData>,
    pub preferences: Option<&'a PreferencesRenderData>,
    pub command_palette: Option<&'a CommandPaletteRenderData>,
    pub confirm_dialog: Option<&'a ConfirmDialogRenderData>,
    pub rename_tab: Option<RenameTabRenderData<'a>>,
    pub search: Option<SearchOverlay<'a>>,
    pub palette: &'a Palette,
}

/// Returns `true` for ASCII operator characters commonly combined into programming ligatures.
#[inline]
pub fn is_ligature_char(ch: char) -> bool {
    matches!(
        ch,
        '-' | '>'
            | '<'
            | '='
            | '!'
            | ':'
            | '.'
            | '&'
            | '|'
            | '/'
            | '*'
            | '+'
            | '~'
            | '^'
            | '?'
            | '#'
    )
}

/// Abstract renderer trait decoupling terminal emulation from graphics backends.
pub trait Renderer {
    fn backend_name(&self) -> &str;
    fn cell_size(&self) -> (u32, u32);
    fn padding(&self) -> (u32, u32);
    fn set_padding(&mut self, padding_x: u32, padding_y: u32);
    fn font_size(&self) -> f32;
    fn set_font_size(&mut self, size: f32);
    fn set_scale_factor(&mut self, scale_factor: f32);
    fn set_font_family(&mut self, family: Option<&str>);
    fn list_monospace_families(&self) -> Vec<String>;
    fn resize(&mut self, width: u32, height: u32) -> Result<(), String>;
    fn render(&mut self, frame: &RenderFrame<'_>) -> Result<(), String>;
}

/// Computes terminal grid dimensions `(cols, rows)` from pane pixel dimensions and cell metrics.
pub fn compute_grid_size(
    pixel_w: u32,
    pixel_h: u32,
    cell_w: u32,
    cell_h: u32,
    padding_x: u32,
    padding_y: u32,
) -> (usize, usize) {
    let usable_w = pixel_w.saturating_sub(padding_x * 2);
    let usable_h = pixel_h.saturating_sub(padding_y * 2);
    let cols = (usable_w / cell_w.max(1)).max(1) as usize;
    let rows = (usable_h / cell_h.max(1)).max(1) as usize;
    (cols, rows)
}

/// Maps window pixel coordinates `(x, y)` inside a pane `rect` to a grid cell `(col, row)`.
#[allow(clippy::too_many_arguments)]
pub fn pixel_to_cell_in_rect(
    x: f64,
    y: f64,
    rect: Rect,
    cell_w: u32,
    cell_h: u32,
    padding_x: u32,
    padding_y: u32,
    cols: usize,
    rows: usize,
) -> (usize, usize) {
    let adj_x = (x - rect.x as f64 - padding_x as f64).max(0.0);
    let adj_y = (y - rect.y as f64 - padding_y as f64).max(0.0);
    let col = ((adj_x / cell_w.max(1) as f64) as usize).min(cols.saturating_sub(1));
    let row = ((adj_y / cell_h.max(1) as f64) as usize).min(rows.saturating_sub(1));
    (col, row)
}

/// Shared helper to check if a visible `(row, col)` falls inside a search match.
/// Returns `Some(true)` for the active/focused match, `Some(false)` for other matches.
pub fn match_highlight_at(
    term: &Terminal,
    vrow: usize,
    col: usize,
    matches: &[SearchMatch],
    current_match: Option<usize>,
) -> Option<bool> {
    if matches.is_empty() {
        return None;
    }
    let abs = term.viewport_to_abs(vrow, col);
    for (idx, m) in matches.iter().enumerate() {
        if m.abs_row == abs.row && abs.col >= m.start_col && abs.col < m.start_col + m.len {
            return Some(current_match == Some(idx));
        }
    }
    None
}

pub fn mix_rgb(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let inv = 1.0 - t;
    Rgb::new(
        (a.r as f32 * inv + b.r as f32 * t).round() as u8,
        (a.g as f32 * inv + b.g as f32 * t).round() as u8,
        (a.b as f32 * inv + b.b as f32 * t).round() as u8,
    )
}

pub const SEARCH_MATCH_BG: Rgb = Rgb::new(0x7A, 0x5C, 0x29);
pub const SEARCH_CURRENT_BG: Rgb = Rgb::new(0xFF, 0x9E, 0x64);
pub const SEARCH_CURRENT_FG: Rgb = Rgb::new(0x15, 0x16, 0x1E);

/// Generates an anti-aliased alpha mask (`width * height` bytes) of one full sine-wave period
/// for `UnderlineStyle::Curly`, shared between the GPU atlas and CPU renderer.
pub fn rasterize_curly_mask(width: u32, height: u32) -> Vec<u8> {
    let w = width.max(2) as usize;
    let h = height.max(3) as usize;
    let mut mask = vec![0u8; w * h];
    let mid = (h as f32 - 1.0) * 0.5;
    let amp = ((h as f32 - 1.0) * 0.42).max(0.75);
    let thickness = (h as f32 * 0.24).clamp(0.65, 1.25);

    for x in 0..w {
        let phase = (x as f32 + 0.5) / (w as f32) * std::f32::consts::TAU;
        let center_y = mid + phase.sin() * amp;
        for y in 0..h {
            let dist = (y as f32 - center_y).abs();
            let cov = (thickness + 0.55 - dist).clamp(0.0, 1.0);
            mask[y * w + x] = (cov * 255.0).round() as u8;
        }
    }
    mask
}

/// Creates both the window and the best renderer backend for the current machine.
pub fn create_window_and_renderer(
    event_loop: &ActiveEventLoop,
    window_attrs: WindowAttributes,
    options: &RendererOptions,
) -> Result<(Arc<Window>, Box<dyn Renderer>), String> {
    match options.preference {
        RendererPreference::Cpu => {
            let window = Arc::new(
                event_loop
                    .create_window(window_attrs)
                    .map_err(|e| format!("Failed to create window: {e}"))?,
            );
            let cpu = cpu::SoftbufferRenderer::new(window.clone(), options)?;
            Ok((window, Box::new(cpu)))
        }
        RendererPreference::Auto | RendererPreference::Gpu => {
            let reject_software = options.preference == RendererPreference::Auto;
            match gpu::GpuRenderer::create_with_window(
                event_loop,
                window_attrs.clone(),
                options,
                reject_software,
            ) {
                Ok((window, gpu_renderer)) => Ok((window, Box::new(gpu_renderer))),
                Err(gpu_err) => {
                    eprintln!(
                        "GPU renderer unavailable ({gpu_err}); falling back to CPU (softbuffer)"
                    );
                    let window = Arc::new(
                        event_loop
                            .create_window(window_attrs)
                            .map_err(|e| format!("Failed to create fallback CPU window: {e}"))?,
                    );
                    let cpu = cpu::SoftbufferRenderer::new(window.clone(), options)?;
                    Ok((window, Box::new(cpu)))
                }
            }
        }
    }
}
