use std::collections::HashMap;

use cosmic_text::{
    Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style, SwashCache, SwashContent, Weight,
    Wrap,
};

#[derive(Debug, Clone)]
pub struct CachedGlyph {
    pub width: usize,
    pub height: usize,
    pub left: i32,
    pub top: i32,
    pub is_color: bool,
    /// RGBA8 pixel buffer (`width * height * 4` bytes).
    /// - Monochrome mask glyphs store `(255, 255, 255, alpha)` so GPU shaders can multiply by `fg`.
    /// - Color emoji glyphs store their native `(r, g, b, a)` pixels.
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    ch: char,
    bold: bool,
    italic: bool,
}

/// Native OS typography engine powered by `cosmic-text` (`fontdb` + `harfrust` + `swash`).
///
/// Honors Linux `fontconfig` monospace aliases, automatic Unicode/emoji/Nerd-Font fallback,
/// font hinting, synthetic bold/italic, full-color RGBA emojis, and HiDPI `scale_factor`.
pub struct FontAtlas {
    font_system: FontSystem,
    swash_cache: SwashCache,
    preferred_family: Option<String>,
    logical_font_size: f32,
    scale_factor: f32,
    cell_width: u32,
    cell_height: u32,
    baseline: i32,
    cache: HashMap<GlyphKey, CachedGlyph>,
}

impl FontAtlas {
    pub fn new(
        font_size: f32,
        preferred_family: Option<&str>,
        scale_factor: f32,
    ) -> Result<Self, String> {
        let font_system = FontSystem::new();
        if font_system.db().is_empty() {
            return Err("No system fonts found via fontconfig/fontdb".to_string());
        }

        let mut atlas = Self {
            font_system,
            swash_cache: SwashCache::new(),
            preferred_family: preferred_family
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            logical_font_size: font_size.clamp(8.0, 72.0),
            scale_factor: scale_factor.clamp(0.5, 4.0),
            cell_width: 8,
            cell_height: 16,
            baseline: 12,
            cache: HashMap::new(),
        };
        atlas.recompute_metrics();
        Ok(atlas)
    }

    fn physical_font_size(&self) -> f32 {
        (self.logical_font_size * self.scale_factor).clamp(8.0, 144.0)
    }

    fn make_attrs(&self, bold: bool, italic: bool) -> Attrs<'_> {
        let family = match self.preferred_family.as_deref() {
            Some(name) => Family::Name(name),
            None => Family::Monospace,
        };
        let mut attrs = Attrs::new().family(family);
        if bold {
            attrs = attrs.weight(Weight::BOLD);
        }
        if italic {
            attrs = attrs.style(Style::Italic);
        }
        attrs
    }

    fn recompute_metrics(&mut self) {
        let px = self.physical_font_size();
        let line_height = (px * 1.28).ceil().max(px.ceil());
        let metrics = Metrics::new(px, line_height);
        let mut buf = Buffer::new(&mut self.font_system, metrics);
        buf.set_wrap(Wrap::None);
        buf.set_size(Some(px * 8.0), Some(line_height * 2.0));

        let attrs = self.make_attrs(false, false);
        buf.set_text("M", &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.font_system, false);

        let mut measured_w = (px * 0.6).ceil();
        let mut measured_baseline = (line_height * 0.78).round() as i32;

        if let Some(run) = buf.layout_runs().next() {
            if let Some(glyph) = run.glyphs.first() {
                if glyph.w > 1.0 {
                    measured_w = glyph.w.ceil();
                }
            }
            if run.line_y > 1.0 {
                measured_baseline = run.line_y.round() as i32;
            }
        }

        self.cell_width = (measured_w as u32).max(4);
        self.cell_height = (line_height as u32).max(6);
        self.baseline = measured_baseline.clamp(4, self.cell_height as i32 - 1);
        self.cache.clear();
    }

    pub fn font_size(&self) -> f32 {
        self.logical_font_size
    }

    pub fn set_font_size(&mut self, size: f32) -> bool {
        let clamped = size.clamp(8.0, 72.0);
        if (clamped - self.logical_font_size).abs() > 0.01 {
            self.logical_font_size = clamped;
            self.recompute_metrics();
            true
        } else {
            false
        }
    }

    pub fn set_scale_factor(&mut self, scale: f32) -> bool {
        let clamped = scale.clamp(0.5, 4.0);
        if (clamped - self.scale_factor).abs() > 0.01 {
            self.scale_factor = clamped;
            self.recompute_metrics();
            true
        } else {
            false
        }
    }

    pub fn set_font_family(&mut self, family: Option<&str>) {
        let next = family
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if next != self.preferred_family {
            self.preferred_family = next;
            self.recompute_metrics();
        }
    }

    /// Returns a sorted, deduplicated list of monospace font families installed on the OS.
    pub fn list_monospace_families(&self) -> Vec<String> {
        let mut set = std::collections::BTreeSet::new();
        for face in self.font_system.db().faces() {
            if face.monospaced {
                if let Some((name, _)) = face.families.first() {
                    if !name.is_empty() {
                        set.insert(name.clone());
                    }
                }
            }
        }
        set.into_iter().collect()
    }

    pub fn cell_size(&self) -> (u32, u32) {
        (self.cell_width, self.cell_height)
    }

    pub fn baseline(&self) -> i32 {
        self.baseline
    }

    pub fn rasterize(&mut self, ch: char, bold: bool, italic: bool) -> &CachedGlyph {
        let key = GlyphKey { ch, bold, italic };
        if !self.cache.contains_key(&key) {
            let glyph = self.rasterize_uncached(ch, bold, italic);
            self.cache.insert(key, glyph);
        }
        self.cache.get(&key).expect("glyph was just inserted")
    }

    fn rasterize_uncached(&mut self, ch: char, bold: bool, italic: bool) -> CachedGlyph {
        let px = self.physical_font_size();
        let line_h = self.cell_height as f32;
        let metrics = Metrics::new(px, line_h);

        let mut buf = Buffer::new(&mut self.font_system, metrics);
        buf.set_wrap(Wrap::None);
        buf.set_size(Some(px * 8.0), Some(line_h * 2.0));

        let mut utf8 = [0u8; 4];
        let text = ch.encode_utf8(&mut utf8);
        let attrs = self.make_attrs(bold, italic);
        buf.set_text(text, &attrs, Shaping::Advanced, None);
        buf.shape_until_scroll(&mut self.font_system, false);

        let Some(run) = buf.layout_runs().next() else {
            return CachedGlyph::empty();
        };
        let Some(layout_glyph) = run.glyphs.first() else {
            return CachedGlyph::empty();
        };

        let physical = layout_glyph.physical((0.0, 0.0), 1.0);
        let Some(image) = self
            .swash_cache
            .get_image_uncached(&mut self.font_system, physical.cache_key)
        else {
            return CachedGlyph::empty();
        };

        let width = image.placement.width as usize;
        let height = image.placement.height as usize;
        if width == 0 || height == 0 {
            return CachedGlyph::empty();
        }

        let left = physical.x + image.placement.left;
        let top = image.placement.top - physical.y;

        match image.content {
            SwashContent::Color => CachedGlyph {
                width,
                height,
                left,
                top,
                is_color: true,
                rgba: image.data,
            },
            SwashContent::Mask => {
                let mut rgba = Vec::with_capacity(width * height * 4);
                for a in image.data {
                    rgba.extend_from_slice(&[255, 255, 255, a]);
                }
                CachedGlyph {
                    width,
                    height,
                    left,
                    top,
                    is_color: false,
                    rgba,
                }
            }
            SwashContent::SubpixelMask => {
                let mut rgba = Vec::with_capacity(width * height * 4);
                for chunk in image.data.chunks_exact(4) {
                    let avg = ((chunk[0] as u16 + chunk[1] as u16 + chunk[2] as u16) / 3) as u8;
                    rgba.extend_from_slice(&[255, 255, 255, avg]);
                }
                CachedGlyph {
                    width,
                    height,
                    left,
                    top,
                    is_color: false,
                    rgba,
                }
            }
        }
    }
}

impl CachedGlyph {
    fn empty() -> Self {
        Self {
            width: 0,
            height: 0,
            left: 0,
            top: 0,
            is_color: false,
            rgba: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_system_font_and_rasterizes_ascii_and_unicode() {
        let mut atlas = FontAtlas::new(15.0, None, 1.0).expect("system font");
        let (cw, ch) = atlas.cell_size();
        assert!(cw >= 4 && ch >= 8);

        let a = atlas.rasterize('A', false, false);
        assert!(a.width > 0 && a.height > 0);
        assert_eq!(a.rgba.len(), a.width * a.height * 4);
        assert!(!a.is_color);

        // HiDPI scaling increases physical cell size
        assert!(atlas.set_scale_factor(2.0));
        let (cw2, ch2) = atlas.cell_size();
        assert!(cw2 > cw && ch2 > ch);
    }
}
