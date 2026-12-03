use std::num::NonZeroU32;
use std::sync::Arc;

use softbuffer::{Context, Surface};
use winit::window::Window;

use crate::menu::{MenuEntry, MenuRenderData};
use crate::palette_cmd::CommandPaletteRenderData;
use crate::preferences::PreferencesRenderData;
use crate::renderer::font::FontAtlas;
use crate::renderer::{
    is_ligature_char, match_highlight_at, mix_rgb, rasterize_curly_mask, ConfirmDialogRenderData,
    PaneRenderView, RenameTabRenderData, RenderFrame, Renderer, RendererOptions, SearchOverlay,
    TabBarItem, SEARCH_CURRENT_BG, SEARCH_CURRENT_FG, SEARCH_MATCH_BG,
};
use crate::terminal::cell::{CellFlags, Color, CursorShape, Rgb, UnderlineStyle};
use crate::terminal::palette::Palette;
use crate::terminal::PromptStatus;

/// CPU framebuffer renderer backed by `softbuffer` (X11 MIT-SHM / Wayland wl_shm).
/// Works on any Linux machine even without a GPU or Vulkan/OpenGL drivers.
pub struct SoftbufferRenderer {
    _context: Context<Arc<Window>>,
    surface: Surface<Arc<Window>, Arc<Window>>,
    font: FontAtlas,
    curly_cache: Option<(u32, u32, Vec<u8>)>,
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

        let scale = window.scale_factor() as f32;
        let font = FontAtlas::new(options.font_size, options.font_family.as_deref(), scale)?;

        Ok(Self {
            _context: context,
            surface,
            font,
            curly_cache: None,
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
    #[allow(clippy::too_many_arguments)]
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
                let gx0 = cx as i32 + glyph.left;
                let gy0 = y_top as i32 + baseline - glyph.top;
                for gy in 0..glyph.height {
                    let py = gy0 + gy as i32;
                    if py < 0 || py >= fb_h as i32 {
                        continue;
                    }
                    let row_off = (py as u32 * fb_w) as usize;
                    let glyph_row_off = gy * glyph.width * 4;
                    for gx in 0..glyph.width {
                        let p = glyph_row_off + gx * 4;
                        let alpha = glyph.rgba[p + 3];
                        if alpha == 0 {
                            continue;
                        }
                        let px = gx0 + gx as i32;
                        if px < 0 || px >= fb_w as i32 || px >= max_x as i32 {
                            continue;
                        }
                        let idx = row_off + px as usize;
                        let color = if glyph.is_color {
                            Rgb::new(glyph.rgba[p], glyph.rgba[p + 1], glyph.rgba[p + 2])
                        } else {
                            fg_rgb
                        };
                        buf[idx] = Self::blend_pixel(buf[idx], color, alpha);
                    }
                }
            }
            cx += cell_w;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_pane(
        font: &mut FontAtlas,
        curly_cache: &mut Option<(u32, u32, Vec<u8>)>,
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
        let cursor_active = pane.focused && pane.window_focused;

        for row in 0..term.rows() {
            let cell_y = rect.y + padding_y + (row as u32) * cell_h;
            if cell_y >= clip_bottom {
                break;
            }

            if pane.show_prompt_markers {
                if let Some(status) = term.prompt_marker_at_visible_row(row) {
                    let marker_color = match status {
                        PromptStatus::Success => term.palette.ansi[2],
                        PromptStatus::Failed => term.palette.ansi[1],
                        PromptStatus::Running => term.palette.cursor,
                    };
                    let mh = cell_h
                        .saturating_sub(4)
                        .max(2)
                        .min(clip_bottom.saturating_sub(cell_y));
                    Self::fill_rect(
                        buffer,
                        fb_w,
                        fb_h,
                        rect.x + 1,
                        (cell_y + 2).min(clip_bottom.saturating_sub(mh)),
                        3,
                        mh,
                        marker_color.to_u32(),
                    );
                }
            }

            let mut skip_ligature_until = 0usize;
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
                let draw_h = cell_h.min(clip_bottom.saturating_sub(cell_y));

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
                let search_hit =
                    match_highlight_at(term, row, col, pane.search_matches, pane.current_match);
                let is_cursor = show_cursor && row == cursor.row && col == cursor.col;
                let block_cursor_active = is_cursor
                    && cursor_active
                    && pane.cursor_visible_phase
                    && cursor.shape == CursorShape::Block;

                if block_cursor_active {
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
                if bg_u32 != default_bg
                    || block_cursor_active
                    || is_selected
                    || search_hit.is_some()
                {
                    Self::fill_rect(buffer, fb_w, fb_h, cell_x, cell_y, draw_w, draw_h, bg_u32);
                }

                if col >= skip_ligature_until
                    && cell.ch != ' '
                    && !cell.flags.contains(CellFlags::HIDDEN)
                {
                    let bold = cell.flags.contains(CellFlags::BOLD);
                    let italic = cell.flags.contains(CellFlags::ITALIC);
                    let cluster_text: Option<String> = if cell.extra_id > 0 {
                        term.cell_grapheme(cell.extra_id).map(str::to_string)
                    } else if pane.ligatures_enabled
                        && is_ligature_char(cell.ch)
                        && !is_cursor
                        && !is_selected
                        && search_hit.is_none()
                    {
                        let mut run = String::with_capacity(4);
                        run.push(cell.ch);
                        let mut next_col = col + 1;
                        while next_col < term.cols() && run.len() < 4 {
                            let nc = term.visible_cell(row, next_col);
                            if nc.extra_id == 0
                                && is_ligature_char(nc.ch)
                                && nc.fg == cell.fg
                                && nc.bg == cell.bg
                                && nc.flags == cell.flags
                                && nc.link_id == cell.link_id
                                && !(show_cursor && row == cursor.row && next_col == cursor.col)
                                && !term.is_visible_cell_selected(row, next_col)
                                && match_highlight_at(
                                    term,
                                    row,
                                    next_col,
                                    pane.search_matches,
                                    pane.current_match,
                                )
                                .is_none()
                            {
                                run.push(nc.ch);
                                next_col += 1;
                            } else {
                                break;
                            }
                        }
                        if run.len() >= 2 {
                            skip_ligature_until = col + run.len();
                            Some(run)
                        } else {
                            None
                        }
                    } else {
                        None
                    };

                    let glyph = if let Some(ref txt) = cluster_text {
                        font.rasterize_str(txt, bold, italic)
                    } else {
                        font.rasterize(cell.ch, bold, italic)
                    };

                    let gx0 = cell_x as i32 + glyph.left;
                    let gy0 = cell_y as i32 + baseline - glyph.top;

                    for gy in 0..glyph.height {
                        let py = gy0 + gy as i32;
                        if py < rect.y as i32 || py >= clip_bottom as i32 {
                            continue;
                        }
                        let row_off = (py as u32 * fb_w) as usize;
                        let glyph_row_off = gy * glyph.width * 4;

                        for gx in 0..glyph.width {
                            let p = glyph_row_off + gx * 4;
                            let alpha = glyph.rgba[p + 3];
                            if alpha == 0 {
                                continue;
                            }
                            let px = gx0 + gx as i32;
                            if px < rect.x as i32 || px >= clip_right as i32 {
                                continue;
                            }
                            let idx = row_off + px as usize;
                            let color = if glyph.is_color {
                                Rgb::new(glyph.rgba[p], glyph.rgba[p + 1], glyph.rgba[p + 2])
                            } else {
                                fg_rgb
                            };
                            buffer[idx] = Self::blend_pixel(buffer[idx], color, alpha);
                        }
                    }
                }

                let mut ul_style = cell.flags.underline_style();
                if ul_style == UnderlineStyle::None && cell.link_id != 0 {
                    ul_style = UnderlineStyle::Single;
                }
                if ul_style != UnderlineStyle::None {
                    let ul_color = cell
                        .underline_color
                        .map(|c| term.palette.resolve(c))
                        .unwrap_or(fg_rgb);
                    let ul_u32 = ul_color.to_u32();
                    let ul_y = (cell_y as i32 + baseline + 2)
                        .clamp(rect.y as i32, clip_bottom as i32 - 1)
                        as u32;
                    match ul_style {
                        UnderlineStyle::None => {}
                        UnderlineStyle::Single => {
                            Self::fill_rect(buffer, fb_w, fb_h, cell_x, ul_y, draw_w, 1, ul_u32);
                        }
                        UnderlineStyle::Double => {
                            let y1 = ul_y.saturating_sub(1).max(cell_y);
                            let y2 = (ul_y + 1).min(clip_bottom.saturating_sub(1));
                            Self::fill_rect(buffer, fb_w, fb_h, cell_x, y1, draw_w, 1, ul_u32);
                            Self::fill_rect(buffer, fb_w, fb_h, cell_x, y2, draw_w, 1, ul_u32);
                        }
                        UnderlineStyle::Dotted => {
                            let mut x = cell_x;
                            let end_x = cell_x + draw_w;
                            while x < end_x {
                                if x.is_multiple_of(3) {
                                    Self::fill_rect(buffer, fb_w, fb_h, x, ul_y, 1, 1, ul_u32);
                                }
                                x += 1;
                            }
                        }
                        UnderlineStyle::Dashed => {
                            let dash_w = (cell_w / 2).max(3).min(draw_w);
                            Self::fill_rect(buffer, fb_w, fb_h, cell_x, ul_y, dash_w, 1, ul_u32);
                            if is_wide && draw_w > cell_w {
                                let x2 = cell_x + cell_w;
                                let w2 = dash_w.min((cell_x + draw_w).saturating_sub(x2));
                                Self::fill_rect(buffer, fb_w, fb_h, x2, ul_y, w2, 1, ul_u32);
                            }
                        }
                        UnderlineStyle::Curly => {
                            let wave_w = cell_w.max(2);
                            let wave_h = (cell_h / 5).clamp(3, 5);
                            let needs_regen = match curly_cache {
                                Some((cw, ch, _)) => *cw != wave_w || *ch != wave_h,
                                None => true,
                            };
                            if needs_regen {
                                *curly_cache =
                                    Some((wave_w, wave_h, rasterize_curly_mask(wave_w, wave_h)));
                            }
                            if let Some((_, _, ref mask)) = curly_cache {
                                let wave_y = ul_y
                                    .saturating_sub(wave_h / 2)
                                    .min(clip_bottom.saturating_sub(wave_h));
                                for wy in 0..wave_h {
                                    let py = wave_y + wy;
                                    if py >= clip_bottom || py >= fb_h {
                                        break;
                                    }
                                    let row_off = (py * fb_w) as usize;
                                    let mask_row = (wy * wave_w) as usize;
                                    for dx in 0..draw_w {
                                        let px = cell_x + dx;
                                        if px >= clip_right || px >= fb_w {
                                            break;
                                        }
                                        let alpha = mask[mask_row + (dx % wave_w) as usize];
                                        if alpha > 0 {
                                            let idx = row_off + px as usize;
                                            buffer[idx] =
                                                Self::blend_pixel(buffer[idx], ul_color, alpha);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                if cell.flags.contains(CellFlags::STRIKETHROUGH) {
                    let st_y = (cell_y + cell_h / 2).min(clip_bottom.saturating_sub(1));
                    Self::fill_rect(buffer, fb_w, fb_h, cell_x, st_y, draw_w, 1, fg_rgb.to_u32());
                }

                if is_cursor {
                    if cursor_active {
                        if pane.cursor_visible_phase {
                            let c_u32 = term.palette.cursor.to_u32();
                            match cursor.shape {
                                CursorShape::Block => {}
                                CursorShape::Bar => {
                                    let bar_w = (cell_w / 6).clamp(2, 3).min(draw_w);
                                    Self::fill_rect(
                                        buffer, fb_w, fb_h, cell_x, cell_y, bar_w, draw_h, c_u32,
                                    );
                                }
                                CursorShape::Underline => {
                                    let bar_h = (cell_h / 8).clamp(2, 3).min(draw_h);
                                    Self::fill_rect(
                                        buffer,
                                        fb_w,
                                        fb_h,
                                        cell_x,
                                        cell_y + draw_h.saturating_sub(bar_h),
                                        draw_w,
                                        bar_h,
                                        c_u32,
                                    );
                                }
                            }
                        }
                    } else {
                        let c = term.palette.cursor;
                        match cursor.shape {
                            CursorShape::Block => {
                                let c_u32 = c.to_u32();
                                Self::fill_rect(
                                    buffer, fb_w, fb_h, cell_x, cell_y, draw_w, 1, c_u32,
                                );
                                Self::fill_rect(
                                    buffer,
                                    fb_w,
                                    fb_h,
                                    cell_x,
                                    cell_y + draw_h.saturating_sub(1),
                                    draw_w,
                                    1,
                                    c_u32,
                                );
                                Self::fill_rect(
                                    buffer, fb_w, fb_h, cell_x, cell_y, 1, draw_h, c_u32,
                                );
                                Self::fill_rect(
                                    buffer,
                                    fb_w,
                                    fb_h,
                                    cell_x + draw_w.saturating_sub(1),
                                    cell_y,
                                    1,
                                    draw_h,
                                    c_u32,
                                );
                            }
                            CursorShape::Bar => {
                                let muted = mix_rgb(term.palette.default_bg, c, 0.55).to_u32();
                                Self::fill_rect(
                                    buffer, fb_w, fb_h, cell_x, cell_y, 1, draw_h, muted,
                                );
                            }
                            CursorShape::Underline => {
                                let muted = mix_rgb(term.palette.default_bg, c, 0.55).to_u32();
                                Self::fill_rect(
                                    buffer,
                                    fb_w,
                                    fb_h,
                                    cell_x,
                                    cell_y + draw_h.saturating_sub(1),
                                    draw_w,
                                    1,
                                    muted,
                                );
                            }
                        }
                    }
                }
            }
        }

        // Kitty Graphics Protocol inline images
        if !term.modes.alternate_screen {
            let vis_start = term.scrollback_len().saturating_sub(term.scroll_offset());
            let vis_end = vis_start + term.rows();
            for p in term.image_placements() {
                if p.abs_row + p.rows <= vis_start || p.abs_row >= vis_end {
                    continue;
                }
                let full_x = rect.x + padding_x + (p.col as u32) * cell_w;
                let full_w = ((p.cols as u32) * cell_w).max(1);
                let full_h = ((p.rows as u32) * cell_h).max(1);
                let row_delta = p.abs_row as i64 - vis_start as i64;
                let full_y = (rect.y + padding_y) as i64 + row_delta * cell_h as i64;

                let draw_x0 = full_x.max(rect.x);
                let draw_x1 = (full_x + full_w).min(clip_right);
                let draw_y0 = full_y.max(rect.y as i64) as u32;
                let draw_y1 = (full_y + full_h as i64).min(clip_bottom as i64).max(0) as u32;
                if draw_x1 <= draw_x0 || draw_y1 <= draw_y0 || p.pixel_w == 0 || p.pixel_h == 0 {
                    continue;
                }

                for py in draw_y0..draw_y1 {
                    let sy = (((py as i64 - full_y) as u64 * p.pixel_h as u64) / full_h as u64)
                        .min((p.pixel_h - 1) as u64) as usize;
                    let row_off = (py * fb_w) as usize;
                    let src_row = sy * p.pixel_w as usize * 4;
                    for px in draw_x0..draw_x1 {
                        let sx = (((px - full_x) as u64 * p.pixel_w as u64) / full_w as u64)
                            .min((p.pixel_w - 1) as u64) as usize;
                        let sp = src_row + sx * 4;
                        if sp + 3 < p.rgba.len() {
                            let alpha = p.rgba[sp + 3];
                            if alpha > 0 {
                                let col_rgb = Rgb::new(p.rgba[sp], p.rgba[sp + 1], p.rgba[sp + 2]);
                                let idx = row_off + px as usize;
                                buffer[idx] = Self::blend_pixel(buffer[idx], col_rgb, alpha);
                            }
                        }
                    }
                }
            }
        }

        // Inline IME preedit composition overlay anchored at the active cursor
        if pane.focused && pane.window_focused && term.scroll_offset() == 0 {
            if let Some(preedit) = pane.ime_preedit.filter(|s| !s.is_empty()) {
                let cx0 = rect.x + padding_x + (cursor.col as u32) * cell_w;
                let cy0 = rect.y + padding_y + (cursor.row as u32) * cell_h;
                if cx0 < clip_right && cy0 < clip_bottom {
                    let cols_needed: u32 = preedit
                        .chars()
                        .map(|ch| {
                            unicode_width::UnicodeWidthChar::width(ch)
                                .unwrap_or(1)
                                .max(1) as u32
                        })
                        .sum();
                    let box_w = (cols_needed * cell_w).min(clip_right.saturating_sub(cx0));
                    let box_h = cell_h.min(clip_bottom.saturating_sub(cy0));
                    let pre_bg = mix_rgb(term.palette.default_bg, term.palette.cursor, 0.24);
                    Self::fill_rect(buffer, fb_w, fb_h, cx0, cy0, box_w, box_h, pre_bg.to_u32());
                    Self::fill_rect(
                        buffer,
                        fb_w,
                        fb_h,
                        cx0,
                        cy0 + box_h.saturating_sub(2),
                        box_w,
                        2.min(box_h),
                        term.palette.cursor.to_u32(),
                    );
                    Self::draw_text_line(
                        font,
                        buffer,
                        fb_w,
                        fb_h,
                        cx0,
                        cy0,
                        clip_right,
                        preedit,
                        term.palette.default_fg,
                        false,
                    );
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

    #[allow(clippy::too_many_arguments)]
    fn render_tab_bar(
        font: &mut FontAtlas,
        buffer: &mut [u32],
        fb_w: u32,
        fb_h: u32,
        tabs: &[TabBarItem<'_>],
        y_offset: u32,
        bar_h: u32,
        palette: &Palette,
    ) {
        if tabs.len() <= 1 || bar_h == 0 {
            return;
        }
        let bar_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.06);
        let active_bg = mix_rgb(palette.default_bg, palette.cursor, 0.22);
        let divider_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.16);

        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            0,
            y_offset,
            fb_w,
            bar_h,
            bar_bg.to_u32(),
        );
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            0,
            y_offset + bar_h.saturating_sub(1),
            fb_w,
            1,
            divider_bg.to_u32(),
        );

        let tab_w = (fb_w / tabs.len() as u32).max(1);
        let (_, cell_h) = font.cell_size();
        let text_y = y_offset + bar_h.saturating_sub(cell_h) / 2;

        for (i, tab) in tabs.iter().enumerate() {
            let x0 = i as u32 * tab_w;
            let w = if i + 1 == tabs.len() {
                fb_w.saturating_sub(x0)
            } else {
                tab_w
            };
            if tab.active {
                Self::fill_rect(
                    buffer,
                    fb_w,
                    fb_h,
                    x0,
                    y_offset,
                    w,
                    bar_h.saturating_sub(1),
                    active_bg.to_u32(),
                );
                Self::fill_rect(
                    buffer,
                    fb_w,
                    fb_h,
                    x0,
                    y_offset + bar_h.saturating_sub(2),
                    w,
                    2,
                    palette.cursor.to_u32(),
                );
            }
            if i > 0 {
                Self::fill_rect(
                    buffer,
                    fb_w,
                    fb_h,
                    x0,
                    y_offset + 3,
                    1,
                    bar_h.saturating_sub(6),
                    divider_bg.to_u32(),
                );
            }

            let label = format!(" {}: {} ", i + 1, tab.title);
            let fg = if tab.active {
                palette.default_fg
            } else {
                Self::dim_rgb(palette.default_fg)
            };
            let mut text_x = x0 + 6;
            if !tab.active && tab.has_activity && w > 18 {
                let dot_y = y_offset + bar_h.saturating_sub(6) / 2;
                Self::fill_rect(
                    buffer,
                    fb_w,
                    fb_h,
                    x0 + 6,
                    dot_y,
                    5,
                    5,
                    palette.cursor.to_u32(),
                );
                text_x = x0 + 13;
            }
            Self::draw_text_line(
                font,
                buffer,
                fb_w,
                fb_h,
                text_x,
                text_y,
                x0 + w.saturating_sub(6),
                &label,
                fg,
                tab.active,
            );
        }
    }

    fn render_menu(
        font: &mut FontAtlas,
        buffer: &mut [u32],
        fb_w: u32,
        fb_h: u32,
        menu: &MenuRenderData,
        palette: &Palette,
    ) {
        let (cell_w, cell_h) = font.cell_size();
        let bar_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.04);
        let hover_bg = mix_rgb(palette.default_bg, palette.cursor, 0.28);
        let border_col = mix_rgb(palette.default_bg, palette.default_fg, 0.22);

        // Top menu bar
        if menu.bar_height > 0 {
            Self::fill_rect(
                buffer,
                fb_w,
                fb_h,
                0,
                0,
                fb_w,
                menu.bar_height,
                bar_bg.to_u32(),
            );
            Self::fill_rect(
                buffer,
                fb_w,
                fb_h,
                0,
                menu.bar_height.saturating_sub(1),
                fb_w,
                1,
                border_col.to_u32(),
            );

            let text_y = menu.bar_height.saturating_sub(cell_h) / 2;
            for btn in &menu.bar_buttons {
                if btn.open || btn.hovered {
                    Self::fill_rect(
                        buffer,
                        fb_w,
                        fb_h,
                        btn.rect.x,
                        btn.rect.y,
                        btn.rect.w,
                        btn.rect.h,
                        hover_bg.to_u32(),
                    );
                }
                Self::draw_text_line(
                    font,
                    buffer,
                    fb_w,
                    fb_h,
                    btn.rect.x + 9,
                    text_y,
                    btn.rect.x + btn.rect.w,
                    btn.title,
                    palette.default_fg,
                    btn.open,
                );
            }

            if menu.ipc_enabled {
                let badge = "IPC/MCP ON";
                let bw = badge.len() as u32 * cell_w + 12;
                let bx = fb_w.saturating_sub(bw + 6);
                Self::fill_rect(
                    buffer,
                    fb_w,
                    fb_h,
                    bx,
                    3,
                    bw,
                    menu.bar_height.saturating_sub(6),
                    mix_rgb(palette.default_bg, palette.cursor, 0.20).to_u32(),
                );
                Self::draw_text_line(
                    font,
                    buffer,
                    fb_w,
                    fb_h,
                    bx + 6,
                    text_y,
                    bx + bw,
                    badge,
                    palette.cursor,
                    true,
                );
            }
        }

        // Floating dropdown or right-click context popup
        if let Some(ref popup) = menu.popup {
            let r = popup.rect;
            let shadow = mix_rgb(palette.default_bg, Rgb::new(0, 0, 0), 0.65);
            let popup_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.08);
            let sep_col = mix_rgb(palette.default_bg, palette.default_fg, 0.20);
            let dim_fg = Self::dim_rgb(palette.default_fg);

            // Soft offset shadow
            Self::fill_rect(
                buffer,
                fb_w,
                fb_h,
                r.x + 3,
                r.y + 3,
                r.w,
                r.h,
                shadow.to_u32(),
            );
            // Popup background + 1px border
            Self::fill_rect(buffer, fb_w, fb_h, r.x, r.y, r.w, r.h, popup_bg.to_u32());
            Self::fill_rect(buffer, fb_w, fb_h, r.x, r.y, r.w, 1, border_col.to_u32());
            Self::fill_rect(
                buffer,
                fb_w,
                fb_h,
                r.x,
                r.y + r.h.saturating_sub(1),
                r.w,
                1,
                border_col.to_u32(),
            );
            Self::fill_rect(buffer, fb_w, fb_h, r.x, r.y, 1, r.h, border_col.to_u32());
            Self::fill_rect(
                buffer,
                fb_w,
                fb_h,
                r.x + r.w.saturating_sub(1),
                r.y,
                1,
                r.h,
                border_col.to_u32(),
            );

            for row in &popup.rows {
                match row.entry {
                    MenuEntry::Separator => {
                        let sy = row.rect.y + row.rect.h / 2;
                        Self::fill_rect(
                            buffer,
                            fb_w,
                            fb_h,
                            row.rect.x + 6,
                            sy,
                            row.rect.w.saturating_sub(12),
                            1,
                            sep_col.to_u32(),
                        );
                    }
                    MenuEntry::Item {
                        label, shortcut, ..
                    } => {
                        if row.hovered {
                            Self::fill_rect(
                                buffer,
                                fb_w,
                                fb_h,
                                row.rect.x,
                                row.rect.y,
                                row.rect.w,
                                row.rect.h,
                                hover_bg.to_u32(),
                            );
                        }
                        let ty = row.rect.y + row.rect.h.saturating_sub(cell_h) / 2;
                        Self::draw_text_line(
                            font,
                            buffer,
                            fb_w,
                            fb_h,
                            row.rect.x + 9,
                            ty,
                            row.rect.x + row.rect.w.saturating_sub(8),
                            label,
                            palette.default_fg,
                            row.hovered,
                        );
                        if !shortcut.is_empty() {
                            let sw = shortcut.chars().count() as u32 * cell_w;
                            let sx = (row.rect.x + row.rect.w).saturating_sub(sw + 9);
                            Self::draw_text_line(
                                font,
                                buffer,
                                fb_w,
                                fb_h,
                                sx,
                                ty,
                                row.rect.x + row.rect.w.saturating_sub(4),
                                shortcut,
                                if row.hovered {
                                    palette.default_fg
                                } else {
                                    dim_fg
                                },
                                false,
                            );
                        }
                    }
                }
            }
        }
    }

    fn render_preferences(
        font: &mut FontAtlas,
        buffer: &mut [u32],
        fb_w: u32,
        fb_h: u32,
        prefs: &PreferencesRenderData,
        palette: &Palette,
    ) {
        let (cell_w, cell_h) = font.cell_size();
        let r = prefs.rect;
        let shadow = mix_rgb(palette.default_bg, Rgb::new(0, 0, 0), 0.70);
        let panel_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.07);
        let header_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.12);
        let row_sel_bg = mix_rgb(palette.default_bg, palette.cursor, 0.24);
        let row_hov_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.11);
        let btn_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.14);
        let accent_bg = palette.cursor;
        let border = palette.cursor;
        let hairline = mix_rgb(palette.default_bg, palette.default_fg, 0.20);

        // Panel shadow, background & border
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            r.x + 5,
            r.y + 5,
            r.w,
            r.h,
            shadow.to_u32(),
        );
        Self::fill_rect(buffer, fb_w, fb_h, r.x, r.y, r.w, r.h, panel_bg.to_u32());

        let header_h = cell_h + 18;
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            r.x,
            r.y,
            r.w,
            header_h,
            header_bg.to_u32(),
        );
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            r.x,
            r.y + header_h,
            r.w,
            1,
            hairline.to_u32(),
        );
        Self::draw_text_line(
            font,
            buffer,
            fb_w,
            fb_h,
            r.x + 14,
            r.y + header_h.saturating_sub(cell_h) / 2,
            r.x + r.w.saturating_sub(14),
            prefs.title,
            palette.default_fg,
            true,
        );

        // Preference rows
        for row in &prefs.rows {
            if row.selected {
                Self::fill_rect(
                    buffer,
                    fb_w,
                    fb_h,
                    row.rect.x,
                    row.rect.y,
                    row.rect.w,
                    row.rect.h,
                    row_sel_bg.to_u32(),
                );
            } else if row.hovered {
                Self::fill_rect(
                    buffer,
                    fb_w,
                    fb_h,
                    row.rect.x,
                    row.rect.y,
                    row.rect.w,
                    row.rect.h,
                    row_hov_bg.to_u32(),
                );
            }

            let ty = row.rect.y + row.rect.h.saturating_sub(cell_h) / 2;
            Self::draw_text_line(
                font,
                buffer,
                fb_w,
                fb_h,
                row.rect.x + 8,
                ty,
                row.left_btn.x.saturating_sub(6),
                row.label,
                palette.default_fg,
                row.selected,
            );

            // "<" and ">" stepper buttons
            Self::fill_rect(
                buffer,
                fb_w,
                fb_h,
                row.left_btn.x,
                row.left_btn.y,
                row.left_btn.w,
                row.left_btn.h,
                btn_bg.to_u32(),
            );
            Self::fill_rect(
                buffer,
                fb_w,
                fb_h,
                row.right_btn.x,
                row.right_btn.y,
                row.right_btn.w,
                row.right_btn.h,
                btn_bg.to_u32(),
            );
            Self::draw_text_line(
                font,
                buffer,
                fb_w,
                fb_h,
                row.left_btn.x + row.left_btn.w.saturating_sub(cell_w) / 2,
                ty,
                row.left_btn.x + row.left_btn.w,
                "<",
                palette.default_fg,
                true,
            );
            Self::draw_text_line(
                font,
                buffer,
                fb_w,
                fb_h,
                row.right_btn.x + row.right_btn.w.saturating_sub(cell_w) / 2,
                ty,
                row.right_btn.x + row.right_btn.w,
                ">",
                palette.default_fg,
                true,
            );

            // Centered current value (or inline edit input box) between "<" and ">"
            let val_x0 = row.left_btn.x + row.left_btn.w + 6;
            let val_max = row.right_btn.x.saturating_sub(6);
            if row.editing {
                let box_x = row.left_btn.x + row.left_btn.w + 3;
                let box_w = row.right_btn.x.saturating_sub(box_x + 3);
                let box_y = row.rect.y + 2;
                let box_h = row.rect.h.saturating_sub(4);
                let edit_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.16);
                Self::fill_rect(
                    buffer,
                    fb_w,
                    fb_h,
                    box_x,
                    box_y,
                    box_w,
                    box_h,
                    edit_bg.to_u32(),
                );
                Self::fill_rect(buffer, fb_w, fb_h, box_x, box_y, box_w, 1, border.to_u32());
                Self::fill_rect(
                    buffer,
                    fb_w,
                    fb_h,
                    box_x,
                    box_y + box_h.saturating_sub(1),
                    box_w,
                    1,
                    border.to_u32(),
                );
                Self::fill_rect(buffer, fb_w, fb_h, box_x, box_y, 1, box_h, border.to_u32());
                Self::fill_rect(
                    buffer,
                    fb_w,
                    fb_h,
                    box_x + box_w.saturating_sub(1),
                    box_y,
                    1,
                    box_h,
                    border.to_u32(),
                );
                let display = format!("{}_", row.value);
                Self::draw_text_line(
                    font,
                    buffer,
                    fb_w,
                    fb_h,
                    val_x0 + 2,
                    ty,
                    val_max,
                    &display,
                    palette.default_fg,
                    true,
                );
            } else {
                let val_w =
                    (row.value.chars().count() as u32 * cell_w).min(val_max.saturating_sub(val_x0));
                let val_cx = val_x0 + val_max.saturating_sub(val_x0 + val_w) / 2;
                Self::draw_text_line(
                    font,
                    buffer,
                    fb_w,
                    fb_h,
                    val_cx,
                    ty,
                    val_max,
                    &row.value,
                    palette.cursor,
                    row.selected,
                );
            }
        }

        // Footer status + Copy MCP, Save & Close buttons
        if let Some(ref msg) = prefs.status_msg {
            let sy = prefs.save_btn.y + prefs.save_btn.h.saturating_sub(cell_h) / 2;
            Self::draw_text_line(
                font,
                buffer,
                fb_w,
                fb_h,
                r.x + 14,
                sy,
                prefs.mcp_btn.x.saturating_sub(10),
                msg,
                palette.ansi[2],
                false,
            );
        }

        let mcp_bg = if prefs.mcp_hovered {
            row_sel_bg
        } else {
            btn_bg
        };
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            prefs.mcp_btn.x,
            prefs.mcp_btn.y,
            prefs.mcp_btn.w,
            prefs.mcp_btn.h,
            mcp_bg.to_u32(),
        );
        let mcp_label = prefs.mcp_label;
        let mlw = mcp_label.chars().count() as u32 * cell_w;
        Self::draw_text_line(
            font,
            buffer,
            fb_w,
            fb_h,
            prefs.mcp_btn.x + prefs.mcp_btn.w.saturating_sub(mlw) / 2,
            prefs.mcp_btn.y + prefs.mcp_btn.h.saturating_sub(cell_h) / 2,
            prefs.mcp_btn.x + prefs.mcp_btn.w,
            mcp_label,
            palette.default_fg,
            false,
        );

        let save_bg = if prefs.save_hovered {
            accent_bg
        } else {
            mix_rgb(palette.default_bg, palette.cursor, 0.35)
        };
        let save_fg = if prefs.save_hovered {
            palette.default_bg
        } else {
            palette.default_fg
        };
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            prefs.save_btn.x,
            prefs.save_btn.y,
            prefs.save_btn.w,
            prefs.save_btn.h,
            save_bg.to_u32(),
        );
        let save_label = prefs.save_label;
        let slw = save_label.chars().count() as u32 * cell_w;
        Self::draw_text_line(
            font,
            buffer,
            fb_w,
            fb_h,
            prefs.save_btn.x + prefs.save_btn.w.saturating_sub(slw) / 2,
            prefs.save_btn.y + prefs.save_btn.h.saturating_sub(cell_h) / 2,
            prefs.save_btn.x + prefs.save_btn.w,
            save_label,
            save_fg,
            true,
        );

        let close_bg = if prefs.close_hovered {
            row_sel_bg
        } else {
            btn_bg
        };
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            prefs.close_btn.x,
            prefs.close_btn.y,
            prefs.close_btn.w,
            prefs.close_btn.h,
            close_bg.to_u32(),
        );
        let close_label = prefs.close_label;
        let clw = close_label.chars().count() as u32 * cell_w;
        Self::draw_text_line(
            font,
            buffer,
            fb_w,
            fb_h,
            prefs.close_btn.x + prefs.close_btn.w.saturating_sub(clw) / 2,
            prefs.close_btn.y + prefs.close_btn.h.saturating_sub(cell_h) / 2,
            prefs.close_btn.x + prefs.close_btn.w,
            close_label,
            palette.default_fg,
            false,
        );

        // Outer border
        Self::fill_rect(buffer, fb_w, fb_h, r.x, r.y, r.w, 1, border.to_u32());
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            r.x,
            r.y + r.h.saturating_sub(1),
            r.w,
            1,
            border.to_u32(),
        );
        Self::fill_rect(buffer, fb_w, fb_h, r.x, r.y, 1, r.h, border.to_u32());
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            r.x + r.w.saturating_sub(1),
            r.y,
            1,
            r.h,
            border.to_u32(),
        );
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
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            x0,
            y0 + bar_h - 1,
            bar_w,
            1,
            border.to_u32(),
        );
        Self::fill_rect(buffer, fb_w, fb_h, x0, y0, 1, bar_h, border.to_u32());
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            x0 + bar_w - 1,
            y0,
            1,
            bar_h,
            border.to_u32(),
        );

        let count_str = if search.total_matches == 0 {
            if search.query.is_empty() {
                String::new()
            } else {
                " [0/0]".to_string()
            }
        } else {
            format!(" [{}/{}]", search.current_match + 1, search.total_matches)
        };
        let text = format!("{}: {}_ {}", search.prompt, search.query, count_str);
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

    fn render_command_palette(
        font: &mut FontAtlas,
        buffer: &mut [u32],
        fb_w: u32,
        fb_h: u32,
        pal: &CommandPaletteRenderData,
        palette: &Palette,
    ) {
        let (cell_w, cell_h) = font.cell_size();
        let panel_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.09);
        let input_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.16);
        let sel_bg = mix_rgb(palette.default_bg, palette.cursor, 0.34);
        let hov_bg = mix_rgb(palette.default_bg, palette.cursor, 0.18);
        let border = palette.cursor;
        let r = pal.rect;

        Self::fill_rect(buffer, fb_w, fb_h, r.x, r.y, r.w, r.h, panel_bg.to_u32());
        Self::draw_text_line(
            font,
            buffer,
            fb_w,
            fb_h,
            r.x + 12,
            r.y + 5,
            r.x + r.w.saturating_sub(12),
            pal.title,
            palette.cursor,
            true,
        );

        let ir = pal.input_rect;
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            ir.x,
            ir.y,
            ir.w,
            ir.h,
            input_bg.to_u32(),
        );
        let prompt_line = format!("> {}_", pal.query);
        Self::draw_text_line(
            font,
            buffer,
            fb_w,
            fb_h,
            ir.x + 8,
            ir.y + ir.h.saturating_sub(cell_h) / 2,
            ir.x + ir.w.saturating_sub(8),
            &prompt_line,
            palette.default_fg,
            false,
        );

        for row in &pal.rows {
            if row.selected {
                Self::fill_rect(
                    buffer,
                    fb_w,
                    fb_h,
                    row.rect.x,
                    row.rect.y,
                    row.rect.w,
                    row.rect.h,
                    sel_bg.to_u32(),
                );
            } else if row.hovered {
                Self::fill_rect(
                    buffer,
                    fb_w,
                    fb_h,
                    row.rect.x,
                    row.rect.y,
                    row.rect.w,
                    row.rect.h,
                    hov_bg.to_u32(),
                );
            }
            let ty = row.rect.y + row.rect.h.saturating_sub(cell_h) / 2;
            let sc_w = row.shortcut.chars().count() as u32 * cell_w;
            let sc_x = row.rect.x + row.rect.w.saturating_sub(sc_w + 10);
            Self::draw_text_line(
                font,
                buffer,
                fb_w,
                fb_h,
                row.rect.x + 10,
                ty,
                sc_x.saturating_sub(8),
                &row.label,
                palette.default_fg,
                row.selected,
            );
            if !row.shortcut.is_empty() {
                Self::draw_text_line(
                    font,
                    buffer,
                    fb_w,
                    fb_h,
                    sc_x,
                    ty,
                    row.rect.x + row.rect.w.saturating_sub(6),
                    row.shortcut,
                    Self::dim_rgb(palette.default_fg),
                    false,
                );
            }
        }

        Self::fill_rect(buffer, fb_w, fb_h, r.x, r.y, r.w, 1, border.to_u32());
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            r.x,
            r.y + r.h.saturating_sub(1),
            r.w,
            1,
            border.to_u32(),
        );
        Self::fill_rect(buffer, fb_w, fb_h, r.x, r.y, 1, r.h, border.to_u32());
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            r.x + r.w.saturating_sub(1),
            r.y,
            1,
            r.h,
            border.to_u32(),
        );
    }

    fn render_confirm_dialog(
        font: &mut FontAtlas,
        buffer: &mut [u32],
        fb_w: u32,
        fb_h: u32,
        dlg: &ConfirmDialogRenderData,
        palette: &Palette,
    ) {
        let (cell_w, cell_h) = font.cell_size();
        let panel_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.10);
        let btn_bg = mix_rgb(palette.default_bg, palette.default_fg, 0.16);
        let border = palette.cursor;
        let r = dlg.rect;

        Self::fill_rect(buffer, fb_w, fb_h, r.x, r.y, r.w, r.h, panel_bg.to_u32());
        Self::draw_text_line(
            font,
            buffer,
            fb_w,
            fb_h,
            r.x + 14,
            r.y + 10,
            r.x + r.w.saturating_sub(14),
            dlg.title,
            palette.cursor,
            true,
        );

        let body_y = r.y + cell_h + 22;
        Self::draw_text_line(
            font,
            buffer,
            fb_w,
            fb_h,
            r.x + 14,
            body_y,
            r.x + r.w.saturating_sub(14),
            &dlg.body,
            palette.default_fg,
            false,
        );

        let allow_bg = if dlg.allow_hovered {
            palette.cursor
        } else {
            mix_rgb(palette.default_bg, palette.cursor, 0.35)
        };
        let allow_fg = if dlg.allow_hovered {
            palette.default_bg
        } else {
            palette.default_fg
        };
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            dlg.allow_btn.x,
            dlg.allow_btn.y,
            dlg.allow_btn.w,
            dlg.allow_btn.h,
            allow_bg.to_u32(),
        );
        let aw = dlg.allow_label.chars().count() as u32 * cell_w;
        Self::draw_text_line(
            font,
            buffer,
            fb_w,
            fb_h,
            dlg.allow_btn.x + dlg.allow_btn.w.saturating_sub(aw) / 2,
            dlg.allow_btn.y + dlg.allow_btn.h.saturating_sub(cell_h) / 2,
            dlg.allow_btn.x + dlg.allow_btn.w,
            dlg.allow_label,
            allow_fg,
            true,
        );

        let deny_bg = if dlg.deny_hovered {
            mix_rgb(palette.default_bg, palette.ansi[1], 0.45)
        } else {
            btn_bg
        };
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            dlg.deny_btn.x,
            dlg.deny_btn.y,
            dlg.deny_btn.w,
            dlg.deny_btn.h,
            deny_bg.to_u32(),
        );
        let dw = dlg.deny_label.chars().count() as u32 * cell_w;
        Self::draw_text_line(
            font,
            buffer,
            fb_w,
            fb_h,
            dlg.deny_btn.x + dlg.deny_btn.w.saturating_sub(dw) / 2,
            dlg.deny_btn.y + dlg.deny_btn.h.saturating_sub(cell_h) / 2,
            dlg.deny_btn.x + dlg.deny_btn.w,
            dlg.deny_label,
            palette.default_fg,
            false,
        );

        Self::fill_rect(buffer, fb_w, fb_h, r.x, r.y, r.w, 1, border.to_u32());
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            r.x,
            r.y + r.h.saturating_sub(1),
            r.w,
            1,
            border.to_u32(),
        );
        Self::fill_rect(buffer, fb_w, fb_h, r.x, r.y, 1, r.h, border.to_u32());
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            r.x + r.w.saturating_sub(1),
            r.y,
            1,
            r.h,
            border.to_u32(),
        );
    }

    fn render_rename_tab(
        font: &mut FontAtlas,
        buffer: &mut [u32],
        fb_w: u32,
        fb_h: u32,
        rename: &RenameTabRenderData<'_>,
        palette: &Palette,
    ) {
        let (_, cell_h) = font.cell_size();
        let bar_h = cell_h + 14;
        let bar_w = fb_w.min(440);
        let x0 = fb_w.saturating_sub(bar_w) / 2;
        let y0 = 42.min(fb_h.saturating_sub(bar_h));

        let bg = mix_rgb(palette.default_bg, palette.default_fg, 0.12);
        let border = palette.cursor;
        Self::fill_rect(buffer, fb_w, fb_h, x0, y0, bar_w, bar_h, bg.to_u32());
        Self::fill_rect(buffer, fb_w, fb_h, x0, y0, bar_w, 1, border.to_u32());
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            x0,
            y0 + bar_h - 1,
            bar_w,
            1,
            border.to_u32(),
        );
        Self::fill_rect(buffer, fb_w, fb_h, x0, y0, 1, bar_h, border.to_u32());
        Self::fill_rect(
            buffer,
            fb_w,
            fb_h,
            x0 + bar_w - 1,
            y0,
            1,
            bar_h,
            border.to_u32(),
        );

        let text = format!("{}: {}_", rename.prompt, rename.value);
        Self::draw_text_line(
            font,
            buffer,
            fb_w,
            fb_h,
            x0 + 10,
            y0 + bar_h.saturating_sub(cell_h) / 2,
            x0 + bar_w.saturating_sub(10),
            &text,
            palette.default_fg,
            false,
        );
    }
}

impl Renderer for SoftbufferRenderer {
    fn backend_name(&self) -> &str {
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

    fn set_scale_factor(&mut self, scale_factor: f32) {
        self.font.set_scale_factor(scale_factor);
    }

    fn set_font_family(&mut self, family: Option<&str>) {
        self.font.set_font_family(family);
    }

    fn list_monospace_families(&self) -> Vec<String> {
        self.font.list_monospace_families()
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
                &mut self.curly_cache,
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
        let divider_color =
            mix_rgb(frame.palette.default_bg, frame.palette.default_fg, 0.22).to_u32();
        for div in frame.dividers {
            Self::fill_rect(
                &mut buffer,
                fb_w,
                fb_h,
                div.x,
                div.y,
                div.w,
                div.h,
                divider_color,
            );
        }

        // Subtle top accent bar on focused pane when multiple panes are open or pane is zoomed
        if let Some(focused) = frame.panes.iter().find(|p| p.focused) {
            if frame.panes.len() > 1 || focused.zoomed {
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
            frame.tab_bar_y,
            frame.tab_bar_height,
            frame.palette,
        );

        if let Some(ref search) = frame.search {
            Self::render_search_overlay(
                &mut self.font,
                &mut buffer,
                fb_w,
                fb_h,
                search,
                frame.palette,
            );
        }

        if let Some(menu) = frame.menu {
            Self::render_menu(&mut self.font, &mut buffer, fb_w, fb_h, menu, frame.palette);
        }

        if let Some(prefs) = frame.preferences {
            Self::render_preferences(
                &mut self.font,
                &mut buffer,
                fb_w,
                fb_h,
                prefs,
                frame.palette,
            );
        }

        if let Some(pal) = frame.command_palette {
            Self::render_command_palette(
                &mut self.font,
                &mut buffer,
                fb_w,
                fb_h,
                pal,
                frame.palette,
            );
        }

        if let Some(ref rename) = frame.rename_tab {
            Self::render_rename_tab(
                &mut self.font,
                &mut buffer,
                fb_w,
                fb_h,
                rename,
                frame.palette,
            );
        }

        if let Some(dlg) = frame.confirm_dialog {
            Self::render_confirm_dialog(
                &mut self.font,
                &mut buffer,
                fb_w,
                fb_h,
                dlg,
                frame.palette,
            );
        }

        buffer
            .present()
            .map_err(|e| format!("Failed to present softbuffer: {e}"))
    }
}
