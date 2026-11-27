use std::collections::HashMap;

use fontdb::{Database, Family, Query, Stretch, Style, Weight};
use fontdue::{Font, FontSettings};

#[derive(Debug, Clone)]
pub struct CachedGlyph {
    pub width: usize,
    pub height: usize,
    pub xmin: i32,
    pub ymin: i32,
    pub bitmap: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct GlyphKey {
    ch: char,
    bold: bool,
    italic: bool,
}

/// Discovers system monospace fonts via fontdb, rasterizes glyphs via fontdue,
/// and caches bitmaps for reuse across CPU and future GPU (glyph atlas) backends.
pub struct FontAtlas {
    regular: Font,
    bold: Option<Font>,
    italic: Option<Font>,
    fallbacks: Vec<Font>,
    font_size: f32,
    cell_width: u32,
    cell_height: u32,
    baseline: i32,
    cache: HashMap<GlyphKey, CachedGlyph>,
}

impl FontAtlas {
    pub fn new(font_size: f32, preferred_family: Option<&str>) -> Result<Self, String> {
        let mut db = Database::new();
        db.load_system_fonts();

        let regular = Self::load_query(&db, preferred_family, Weight::NORMAL, Style::Normal)
            .ok_or_else(|| "No monospace font found on system via fontconfig/fontdb".to_string())?;
        let bold = Self::load_query(&db, preferred_family, Weight::BOLD, Style::Normal);
        let italic = Self::load_query(&db, preferred_family, Weight::NORMAL, Style::Italic);

        // Load a couple of broad Unicode fallback fonts for box drawing / symbols
        let mut fallbacks = Vec::new();
        for family_name in [
            "DejaVu Sans Mono",
            "Liberation Mono",
            "Noto Sans Mono",
            "DejaVu Sans",
            "Noto Sans Symbols",
            "Noto Sans Symbols 2",
        ] {
            let query = Query {
                families: &[Family::Name(family_name)],
                weight: Weight::NORMAL,
                stretch: Stretch::Normal,
                style: Style::Normal,
            };
            if let Some(id) = db.query(&query) {
                if let Some(font) = Self::load_face(&db, id) {
                    fallbacks.push(font);
                }
            }
        }

        let mut atlas = Self {
            regular,
            bold,
            italic,
            fallbacks,
            font_size: font_size.clamp(8.0, 72.0),
            cell_width: 8,
            cell_height: 16,
            baseline: 12,
            cache: HashMap::new(),
        };
        atlas.recompute_metrics();
        Ok(atlas)
    }

    fn load_query(
        db: &Database,
        preferred_family: Option<&str>,
        weight: Weight,
        style: Style,
    ) -> Option<Font> {
        let mut families = Vec::with_capacity(7);
        if let Some(name) = preferred_family {
            families.push(Family::Name(name));
        }
        families.extend_from_slice(&[
            Family::Name("JetBrains Mono"),
            Family::Name("Fira Code"),
            Family::Name("Ubuntu Mono"),
            Family::Name("DejaVu Sans Mono"),
            Family::Name("Liberation Mono"),
            Family::Monospace,
        ]);
        let query = Query {
            families: &families,
            weight,
            stretch: Stretch::Normal,
            style,
        };
        let id = db.query(&query)?;
        Self::load_face(db, id)
    }

    fn load_face(db: &Database, id: fontdb::ID) -> Option<Font> {
        db.with_face_data(id, |data, face_index| {
            Font::from_bytes(
                data,
                FontSettings {
                    collection_index: face_index,
                    scale: 40.0,
                    ..FontSettings::default()
                },
            )
            .ok()
        })
        .flatten()
    }

    fn recompute_metrics(&mut self) {
        let m = self.regular.metrics('M', self.font_size);
        let cell_width = m.advance_width.ceil().max(4.0) as u32;

        let (cell_height, baseline) = if let Some(lm) = self.regular.horizontal_line_metrics(self.font_size) {
            let height = (lm.ascent - lm.descent + lm.line_gap).ceil().max(self.font_size.ceil()) as u32;
            let baseline = lm.ascent.ceil() as i32;
            (height.max(6), baseline)
        } else {
            let h = (self.font_size * 1.25).ceil() as u32;
            (h.max(6), self.font_size.ceil() as i32)
        };

        self.cell_width = cell_width;
        self.cell_height = cell_height;
        self.baseline = baseline;
        self.cache.clear();
    }

    pub fn font_size(&self) -> f32 {
        self.font_size
    }

    pub fn set_font_size(&mut self, size: f32) {
        let clamped = size.clamp(8.0, 72.0);
        if (clamped - self.font_size).abs() > 0.01 {
            self.font_size = clamped;
            self.recompute_metrics();
        }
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
            let font = self.pick_font(ch, bold, italic);
            let (metrics, bitmap) = font.rasterize(ch, self.font_size);
            self.cache.insert(
                key,
                CachedGlyph {
                    width: metrics.width,
                    height: metrics.height,
                    xmin: metrics.xmin,
                    ymin: metrics.ymin,
                    bitmap,
                },
            );
        }
        self.cache.get(&key).unwrap()
    }

    fn pick_font(&self, ch: char, bold: bool, italic: bool) -> &Font {
        if bold {
            if let Some(ref f) = self.bold {
                if f.lookup_glyph_index(ch) != 0 {
                    return f;
                }
            }
        }
        if italic {
            if let Some(ref f) = self.italic {
                if f.lookup_glyph_index(ch) != 0 {
                    return f;
                }
            }
        }
        if self.regular.lookup_glyph_index(ch) != 0 {
            return &self.regular;
        }
        for fb in &self.fallbacks {
            if fb.lookup_glyph_index(ch) != 0 {
                return fb;
            }
        }
        &self.regular
    }
}
