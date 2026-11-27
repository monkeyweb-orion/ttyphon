use std::collections::HashMap;

use crate::renderer::font::FontAtlas;

pub const ATLAS_SIZE: u32 = 2048;
const GLYPH_PAD: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct AtlasKey {
    ch: char,
    bold: bool,
    italic: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct AtlasEntry {
    pub u0: f32,
    pub v0: f32,
    pub du: f32,
    pub dv: f32,
    pub width: u32,
    pub height: u32,
    pub left: i32,
    pub top: i32,
    pub is_color: bool,
}

#[derive(Debug)]
pub struct PendingUpload {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    /// RGBA8 pixel buffer (`width * height * 4` bytes).
    pub rgba_pixels: Vec<u8>,
}

/// Shelf-based 2D texture packer for an RGBA8 GPU Glyph Atlas.
/// Reserves pixel `(0, 0)` as a solid `(255, 255, 255, 255)` white texel so solid quads,
/// tinted monochrome text glyphs, and full-color RGBA emojis all render in 1 single draw call.
pub struct GlyphAtlasPacker {
    size: u32,
    cursor_x: u32,
    cursor_y: u32,
    shelf_height: u32,
    entries: HashMap<AtlasKey, AtlasEntry>,
    pub needs_full_clear: bool,
}

impl GlyphAtlasPacker {
    pub fn new(size: u32) -> Self {
        let mut packer = Self {
            size,
            cursor_x: 0,
            cursor_y: 0,
            shelf_height: 0,
            entries: HashMap::new(),
            needs_full_clear: true,
        };
        packer.reset();
        packer
    }

    pub fn size(&self) -> u32 {
        self.size
    }

    /// UV coordinate of the solid white texel at `(0, 0)` for drawing untextured rectangles.
    pub fn solid_uv(&self) -> (f32, f32) {
        let half_texel = 0.5 / self.size as f32;
        (half_texel, half_texel)
    }

    /// Resets the atlas layout (called on init, font/DPI resize, or when full).
    pub fn reset(&mut self) {
        self.entries.clear();
        self.cursor_x = 3;
        self.cursor_y = 0;
        self.shelf_height = 3;
        self.needs_full_clear = true;
    }

    /// Looks up or packs a rasterized RGBA8 glyph, returning its UV entry and an optional
    /// sub-texture upload if it was newly inserted.
    pub fn get_or_pack(
        &mut self,
        font: &mut FontAtlas,
        ch: char,
        bold: bool,
        italic: bool,
    ) -> (AtlasEntry, Option<PendingUpload>) {
        let key = AtlasKey { ch, bold, italic };
        if let Some(&entry) = self.entries.get(&key) {
            return (entry, None);
        }

        let glyph = font.rasterize(ch, bold, italic);
        let gw = glyph.width as u32;
        let gh = glyph.height as u32;
        let left = glyph.left;
        let top = glyph.top;
        let is_color = glyph.is_color;

        if gw == 0 || gh == 0 {
            let entry = AtlasEntry {
                u0: 0.0,
                v0: 0.0,
                du: 0.0,
                dv: 0.0,
                width: 0,
                height: 0,
                left,
                top,
                is_color,
            };
            self.entries.insert(key, entry);
            return (entry, None);
        }

        let rgba_pixels = glyph.rgba.clone();

        if self.cursor_x + gw + GLYPH_PAD > self.size {
            self.cursor_x = 0;
            self.cursor_y += self.shelf_height + GLYPH_PAD;
            self.shelf_height = 0;
        }

        if self.cursor_y + gh + GLYPH_PAD > self.size {
            self.reset();
        }

        let x = self.cursor_x;
        let y = self.cursor_y;
        self.cursor_x += gw + GLYPH_PAD;
        self.shelf_height = self.shelf_height.max(gh);

        let inv = 1.0 / self.size as f32;
        let entry = AtlasEntry {
            u0: x as f32 * inv,
            v0: y as f32 * inv,
            du: gw as f32 * inv,
            dv: gh as f32 * inv,
            width: gw,
            height: gh,
            left,
            top,
            is_color,
        };
        self.entries.insert(key, entry);

        let upload = PendingUpload {
            x,
            y,
            width: gw,
            height: gh,
            rgba_pixels,
        };
        (entry, Some(upload))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packer_reserves_solid_white_texel() {
        let packer = GlyphAtlasPacker::new(ATLAS_SIZE);
        let (u, v) = packer.solid_uv();
        assert!(u > 0.0 && u < 0.01);
        assert_eq!(u, v);
        assert!(packer.needs_full_clear);
    }
}
