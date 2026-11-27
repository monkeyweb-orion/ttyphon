use std::num::NonZeroU32;
use std::sync::Arc;

use softbuffer::{Context, Surface};
use winit::window::Window;

use crate::renderer::font::FontAtlas;
use crate::renderer::{
    match_highlight_at, mix_rgb, PaneRenderView, RenderFrame, Renderer, RendererOptions,
    SearchOverlay, TabBarItem, SEARCH_CURRENT_BG, SEARCH_CURRENT_FG, SEARCH_MATCH_BG,
};
use crate::terminal::cell::{CellFlags, Color, Rgb};
use crate::terminal::palette::Palette;

/// CPU framebuffer renderer backed by `softbuffer` (X11 MIT-SHM / Wayland wl_shm).
/// Works on any Linux machine even without a GPU or Vulkan/OpenGL drivers.
pub struct SoftbufferRenderer {
    _context: Context<Arc<Window>>,
    surface: Surface<Arc<Window>, Arc<Window>>,
    font: FontAtlas,
    width: u32,
    height: u32,
    padding_x: u32,
    padding_y: u32,
}

impl SoftbufferRenderer {
    pub fn new(window: Arc<Window>, options: &RendererOptions) -> Result<Self, String> {
        let context = Context::new(window.clone())
            .map_err(|e| format!("Failed to create softbuffer context: {e}"))?;
        let mut surface = Surface::new(&context, window.clone())
            .map_err(|e| format!("Failed to create softbuffer surface: {e}"))?;

        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);
        surface
            .resize(
                NonZeroU32::new(width).unwrap(),
                NonZeroU32::new(height).unwrap(),
            )
            .map_err(|e| format!("Failed to resize softbuffer surface: {e}"))?;

        let font = FontAtlas::new(options.font_size, options.font_family.as_deref())?;

        Ok(Self {
            _context: context,
            surface,
            font,
            width,
            height,
            padding_x: options.padding_x,
            padding_y: options.padding_y,
        })
    }

    #[inline]
    fn blend_pixel(dst: u32, fg: Rgb, alpha: u8) -> u32 {
        if alpha == 0 {
            return dst;
        }
        if alpha == 255 {
            return fg.to_u32();
        }
        let a = alpha as u32;
        let inv_a = 255 - a;

        let dr = (dst >> 16) & 0xFF;
        let dg = (dst >> 8) & 0xFF;
        let db = dst & 0xFF;

        let r = (fg.r as u32 * a + dr * inv_a) / 255;
        let g = (fg.g as u32 * a + dg * inv_a) / 255;
        let b = (fg.b as u32 * a + db * inv_a) / 255;

        (r << 16) | (g << 8) | b
    }

    #[inline]
    fn dim_rgb(c: Rgb) -> Rgb {
        Rgb::new(
            ((c.r as u16 * 2) / 3) as u8,
            ((c.g as u16 * 2) / 3) as u8,
            ((c.b as u16 * 2) / 3) as u8,
        )
    }

    #[inline]
    fn fill_rect(
        buf: &mut [u32],
        fb_w: u32,
        fb_h: u32,
        x0: u32,
        y0: u32,
        w: u32,
        h: u32,
        color: u32,
    ) {
        let x_end = (x0 + w).min(fb_w);
        let y_end = (y0 + h).min(fb_h);
        if x0 >= x_end || y0 >= y_end {
            return;
        }
        for y in y0..y_end {
            let row_start = (y * fb_w + x0) as usize;
            let row_end = (y * fb_w + x_end) as usize;
            buf[row_start..row_end].fill(color);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text_line(
        font: &mut FontAtlas,
        buf: &mut [u32],
        fb_w: u32,
        fb_h: u32,
        x_start: u32,
        y_top: u32,
        max_x: u32,
        text: &str,
        fg_rgb: Rgb,
        bold: bool,
    ) {
        let (cell_w, _) = font.cell_size();
        let baseline = font.baseline();
        let mut cx = x_start;

        for ch in text.chars() {
            if cx + cell_w > max_x {
                break;
            }
            if ch != ' ' {
                let glyph = font.rasterize(ch, bold, false);
                let gx0 = cx as i32 + glyph.xmin;
                let gy0 = y_top as i32 + baseline - glyph.height as i32 - glyph.ymin;
                for gy in 0..glyph.height {
                    let py = gy0 + gy as i32;
                    if py < 0 || py >= fb_h as i32 {
                        continue;
                    }
                    let row_off = (py as u32 * fb_w) as usize;
                    let glyph_row_off = gy * glyph.width;
                    for gx in 0..glyph.width {
                        let alpha = glyph.bitmap[glyph_row_off + gx];
                        if alpha == 0 {
                            continue;
                        }
                        let px = gx0 + gx as i32;
                        if px < 0 || px >= fb_w as i32 || px >= max_x as i32 {
                            continue;
                        }
                        let idx = row_off + px as usize;
                        buf[idx] = Self::blend_pixel(buf[idx], fg_rgb, alpha);
                    }
                }
            }
            cx += cell_w;
        }
    }

    fn render_pane(
        font: &mut FontAtlas,
        buffer: &mut [u32],
        fb_w: u32,
        fb_h: u32,
        padding_x: u32,
        padding_y: u32,
        pane: &PaneRenderView<'_>,
        default_bg: u32,
    ) {
        let term = pane.terminal;
        let rect = pane.rect;
        let (cell_w, cell_h) = font.cell_size();
        let baseline = font.baseline();
        let clip_right = (rect.x + rect.w).min(fb_w);
        let clip_bottom = (rect.y + rect.h).min(fb_h);

        let cursor = term.cursor();
        let show_cursor = cursor.visible && term.scroll_offset() == 0;

        for row in 0..term.rows() {
            let cell_y = rect.y + padding_y + (row as u32) * cell_h;
            if cell_y >= clip_bottom {
                break;
            }

            for col in 0..term.cols() {
                let cell_x = rect.x + padding_x + (col as u32) * cell_w;
                if cell_x >= clip_right {
                    break;
                }

                let cell = term.visible_cell(row, col);
                if cell.flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                    continue;
                }

                let is_wide = cell.flags.contains(CellFlags::WIDE_CHAR);
                let draw_w = (if is_wide { cell_w * 2 } else { cell_w })
                    .min(clip_right.saturating_sub(cell_x));

                let mut fg_rgb = term.palette.resolve(cell.fg);
                let mut bg_rgb = term.palette.resolve(cell.bg);

                if cell.flags.contains(CellFlags::BOLD) {
                    if let Color::Indexed(idx) = cell.fg {
                        if idx < 8 {
                            fg_rgb = term.palette.ansi[(idx + 8) as usize];
                        }
                    }
                }
                if cell.flags.contains(CellFlags::DIM) {
                    fg_rgb = Self::dim_rgb(fg_rgb);
                }
                if cell.flags.contains(CellFlags::INVERSE) {
                    std::mem::swap(&mut fg_rgb, &mut bg_rgb);
                }

                let is_selected = term.is_visible_cell_selected(row, col);
                let search_hit = match_highlight_at(
                    term,
                    row,
                    col,
                    pane.search_matches,
                    pane.current_match,
                );
                let is_cursor = show_cursor && row == cursor.row && col == cursor.col;

                if is_cursor && pane.focused {
                    bg_rgb = term.palette.cursor;
                    fg_rgb = term.palette.default_bg;
                } else if let Some(is_current) = search_hit {
                    if is_current {
                        bg_rgb = SEARCH_CURRENT_BG;
                        fg_rgb = SEARCH_CURRENT_FG;
                    } else {
                        bg_rgb = SEARCH_MATCH_BG;
                    }
                } else if is_selected {
                    bg_rgb = term.palette.selection_bg;
                    fg_rgb = term.palette.selection_fg;
                }

                let bg_u32 = bg_rgb.to_u32();
                if bg_u32 != default_bg || (is_cursor && pane.focused) || is_selected || search_hit.is_some() {
                    Self::fill_rect(buffer, fb_w, fb_h, cell_x, cell_y, draw_w, cell_h.min(clip_bottom - cell_y), bg_u32);
                }

                // Hollow outline cursor on unfocused panes
                if is_cursor && !pane.focused {
                    let c_u32 = term.palette.cursor.to_u32();
                    let ch = cell_h.min(clip_bottom - cell_y);
                    Self::fill_rect(buffer, fb_w, fb_h, cell_x, cell_y, draw_w, 1, c_u32);
                    Self::fill_rect(buffer, fb_w, fb_h, cell_x, cell_y + ch.saturating_sub(1), draw_w, 1, c_u32);
                    Self::fill_rect(buffer, fb_w, fb_h, cell_x, cell_y, 1, ch, c_u32);
                    Self::fill_rect(buffer, fb_w, fb_h, cell_x + draw_w.saturating_sub(1), cell_y, 1, ch, c_u32);
                }

                if cell.ch != ' ' && !cell.flags.contains(CellFlags::HIDDEN) {
                    let bold = cell.flags.contains(CellFlags::BOLD);
                    let italic = cell.flags.contains(CellFlags::ITALIC);
                    let glyph = font.rasterize(cell.ch, bold, italic);

                    let gx0 = cell_x as i32 + glyph.xmin;
                    let gy0 = cell_y as i32 + baseline - glyph.height as i32 - glyph.ymin;

                    for gy in 0..glyph.height {
                        let py = gy0 + gy as i32;
                        if py < rect.y as i32 || py >= clip_bottom as i32 {
                            continue;
                        }
                        let row_off = (py as u32 * fb_w) as usize;
                        let glyph_row_off = gy * glyph.width;

                        for gx in 0..glyph.width {
                            let alpha = glyph.bitmap[glyph_row_off + gx];
                            if alpha == 0 {
                                continue;
                            }
                            let px = gx0 + gx as i32;
                            if px < rect.x as i32 || px >= clip_right as i32 {
                                continue;
                            }
                            let idx = row_off + px as usize;
                            buffer[idx] = Self::blend_pixel(buffer[idx], fg_rgb, alpha);
                        }
                    }
                }

                if cell.flags.contains(CellFlags::UNDERLINE) || cell.link_id != 0 {
                    let ul_y = (cell_y as i32 + baseline + 2)
                        .clamp(rect.y as i32, clip_bottom as i32 - 1) as u32;
                    Self::fill_rect(buffer, fb_w, fb_h, cell_x, ul_y, draw_w, 1, fg_rgb.to_u32());
                }

                if cell.flags.contains(CellFlags::STRIKETHROUGH) {
                    let st_y = (cell_y + cell_h / 2).min(clip_bottom.saturating_sub(1));
                    Self::fill_rect(buffer, fb_w, fb_h, cell_x, st_y, draw_w, 1, fg_rgb.to_u32());
                }
            }
        }

        // Scrollbar indicator per pane when viewing scrollback history
        let sb_len = term.scrollback_len();
        if sb_len > 0 && term.scroll_offset() > 0 && rect.w > 6 && rect.h > 20 {
            let total_lines = sb_len + term.rows();
            let bar_h = ((term.rows() as f32 / total_lines as f32) * rect.h as f32)
                .clamp(24.0, rect.h as f32) as u32;
            let scroll_ratio = 1.0 - (term.scroll_offset() as f32 / sb_len as f32);
            let bar_y = rect.y + ((rect.h - bar_h) as f32 * scroll_ratio) as u32;
            Self::fill_rect(
                buffer,
                fb_w,
                fb_h,
                clip_right.saturating_sub(5),
                bar_y,
                3,
                bar_h,
                term.palette.cursor.to_u32(),
            );
        }
    }

    fn render_tab_bar(
        font: &mut FontAtlas,
        buffer: &mut [u32],
        fb_w: u32,
        fb_h: u32,
        tabs: &[TabBarItem<'_>],
        bar_h: u32,
        palette: &Palette,
    ) {
        if tabs.len() <= 1 || bar_h == 0 {
            return;
        }
        let bar_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.06);
        let active_bg = mix_rgb(palette.default_bg, palette.cursor, 0.22);
        let divider_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.16);

        Self::fill_rect(buffer, fb_w, fb_h, 0, 0, fb_w, bar_h, bar_bg.to_u32());
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            0,
            bar_h.saturating_sub(1),
            fb_w,
            1,
            divider_bg.to_u32(),
        );

        let tab_w = (fb_w / tabs.len() as u32).max(1);
        let (_, cell_h) = font.cell_size();
        let text_y = bar_h.saturating_sub(cell_h) / 2;

        for (i, tab) in tabs.iter().enumerate() {
            let x0 = i as u32 * tab_w;
            let w = if i + 1 == tabs.len() {
                fb_w.saturating_sub(x0)
            } else {
                tab_w
            };
            if tab.active {
                Self::fill_rect(buffer, fb_w, fb_h, x0, 0, w, bar_h.saturating_sub(1), active_bg.to_u32());
                Self::fill_rect(
                    buffer,
                    fb_w,
                    fb_h,
                    x0,
                    bar_h.saturating_sub(2),
                    w,
                    2,
                    palette.cursor.to_u32(),
                );
            }
            if i > 0 {
                Self::fill_rect(buffer, fb_w, fb_h, x0, 3, 1, bar_h.saturating_sub(6), divider_bg.to_u32());
            }

            let label = format!(" {}: {} ", i + 1, tab.title);
            let fg = if tab.active {
                palette.default_fg
            } else {
                Self::dim_rgb(palette.default_fg)
            };
            Self::draw_text_line(
                font,
                buffer,
                fb_w,
                fb_h,
                x0 + 6,
                text_y,
                x0 + w.saturating_sub(6),
                &label,
                fg,
                tab.active,
            );
        }
    }

    fn render_search_overlay(
        font: &mut FontAtlas,
        buffer: &mut [u32],
        fb_w: u32,
        fb_h: u32,
        search: &SearchOverlay<'_>,
        palette: &Palette,
    ) {
        let (_, cell_h) = font.cell_size();
        let bar_h = cell_h + 10;
        let bar_w = fb_w.min(420);
        let x0 = fb_w.saturating_sub(bar_w + 10);
        let y0 = fb_h.saturating_sub(bar_h + 10);

        let bg = mix_rgb(palette.default_bg, palette.default_fg, 0.12);
        let border = palette.cursor;
        Self::fill_rect(buffer, fb_w, fb_h, x0, y0, bar_w, bar_h, bg.to_u32());
        Self::fill_rect(buffer, fb_w, fb_h, x0, y0, bar_w, 1, border.to_u32());
        Self::fill_rect(buffer, fb_w, fb_h, x0, y0 + bar_h - 1, bar_w, 1, border.to_u32());
        Self::fill_rect(buffer, fb_w, fb_h, x0, y0, 1, bar_h, border.to_u32());
        Self::fill_rect(buffer, fb_w, fb_h, x0 + bar_w - 1, y0, 1, bar_h, border.to_u32());

        let count_str = if search.total_matches == 0 {
            if search.query.is_empty() {
                String::new()
            } else {
                " [0/0]".to_string()
            }
        } else {
            format!(" [{}/{}]", search.current_match + 1, search.total_matches)
        };
        let text = format!("Find: {}_ {}", search.query, count_str);
        Self::draw_text_line(
            font,
            buffer,
            fb_w,
            fb_h,
            x0 + 8,
            y0 + 5,
            x0 + bar_w.saturating_sub(8),
            &text,
            palette.default_fg,
            false,
        );
    }
}

impl Renderer for SoftbufferRenderer {
    fn backend_name(&self) -> &'static str {
        "CPU (softbuffer)"
    }

    fn cell_size(&self) -> (u32, u32) {
        self.font.cell_size()
    }

    fn padding(&self) -> (u32, u32) {
        (self.padding_x, self.padding_y)
    }

    fn set_padding(&mut self, padding_x: u32, padding_y: u32) {
        self.padding_x = padding_x;
        self.padding_y = padding_y;
    }

    fn font_size(&self) -> f32 {
        self.font.font_size()
    }

    fn set_font_size(&mut self, size: f32) {
        self.font.set_font_size(size);
    }

    fn set_font_family(&mut self, family: Option<&str>) {
        if let Ok(new_font) = FontAtlas::new(self.font.font_size(), family) {
            self.font = new_font;
        }
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<(), String> {
        let w = width.max(1);
        let h = height.max(1);
        self.width = w;
        self.height = h;
        self.surface
            .resize(NonZeroU32::new(w).unwrap(), NonZeroU32::new(h).unwrap())
            .map_err(|e| format!("Failed to resize softbuffer surface: {e}"))
    }

    fn render(&mut self, frame: &RenderFrame<'_>) -> Result<(), String> {
        let fb_w = self.width;
        let fb_h = self.height;
        let default_bg = frame.palette.default_bg.to_u32();

        let mut buffer = self
            .surface
            .buffer_mut()
            .map_err(|e| format!("Failed to acquire softbuffer: {e}"))?;

        buffer.fill(default_bg);

        for pane in frame.panes {
            Self::render_pane(
                &mut self.font,
                &mut buffer,
                fb_w,
                fb_h,
                self.padding_x,
                self.padding_y,
                pane,
                default_bg,
            );
        }

        // Draw split dividers
        let divider_color = mix_rgb(frame.palette.default_bg, frame.palette.default_fg, 0.22).to_u32();
        for div in frame.dividers {
            Self::fill_rect(&mut buffer, fb_w, fb_h, div.x, div.y, div.w, div.h, divider_color);
        }

        // Subtle top accent bar on focused pane when multiple panes are open
        if frame.panes.len() > 1 {
            if let Some(focused) = frame.panes.iter().find(|p| p.focused) {
                Self::fill_rect(
                    &mut buffer,
                    fb_w,
                    fb_h,
                    focused.rect.x,
                    focused.rect.y,
                    focused.rect.w,
                    2,
                    frame.palette.cursor.to_u32(),
                );
            }
        }

        Self::render_tab_bar(
            &mut self.font,
            &mut buffer,
            fb_w,
            fb_h,
            frame.tabs,
            frame.tab_bar_height,
            frame.palette,
        );

        if let Some(ref search) = frame.search {
            Self::render_search_overlay(&mut self.font, &mut buffer, fb_w, fb_h, search, frame.palette);
        }

        buffer
            .present()
            .map_err(|e| format!("Failed to present softbuffer: {e}"))
    }
}
