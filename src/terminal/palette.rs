use super::cell::{Color, Rgb};

/// Color palette (Tokyo Night inspired high-contrast dark theme) + xterm 256-color table.
#[derive(Debug, Clone)]
pub struct Palette {
    pub default_fg: Rgb,
    pub default_bg: Rgb,
    pub cursor: Rgb,
    pub selection_bg: Rgb,
    pub selection_fg: Rgb,
    pub ansi: [Rgb; 16],
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            default_fg: Rgb::new(0xC0, 0xCA, 0xF5),
            default_bg: Rgb::new(0x16, 0x16, 0x1E),
            cursor: Rgb::new(0x7A, 0xA2, 0xF7),
            selection_bg: Rgb::new(0x33, 0x46, 0x7C),
            selection_fg: Rgb::new(0xC0, 0xCA, 0xF5),
            ansi: [
                // Normal 0..7
                Rgb::new(0x15, 0x16, 0x1E), // 0: Black
                Rgb::new(0xF7, 0x76, 0x8E), // 1: Red
                Rgb::new(0x9E, 0xCE, 0x6A), // 2: Green
                Rgb::new(0xE0, 0xAF, 0x68), // 3: Yellow
                Rgb::new(0x7A, 0xA2, 0xF7), // 4: Blue
                Rgb::new(0xBB, 0x9A, 0xF7), // 5: Magenta
                Rgb::new(0x7D, 0xCF, 0xFF), // 6: Cyan
                Rgb::new(0xA9, 0xB1, 0xD6), // 7: White
                // Bright 8..15
                Rgb::new(0x41, 0x48, 0x68), // 8: Bright Black
                Rgb::new(0xFF, 0x7A, 0x93), // 9: Bright Red
                Rgb::new(0xB9, 0xF2, 0x7C), // 10: Bright Green
                Rgb::new(0xFF, 0x9E, 0x64), // 11: Bright Yellow
                Rgb::new(0x7D, 0xA6, 0xFF), // 12: Bright Blue
                Rgb::new(0xC0, 0x99, 0xFF), // 13: Bright Magenta
                Rgb::new(0x89, 0xDD, 0xFF), // 14: Bright Cyan
                Rgb::new(0xC0, 0xCA, 0xF5), // 15: Bright White
            ],
        }
    }
}

impl Palette {
    pub fn resolve(&self, color: Color) -> Rgb {
        match color {
            Color::DefaultFg => self.default_fg,
            Color::DefaultBg => self.default_bg,
            Color::Rgb(rgb) => rgb,
            Color::Indexed(idx) => self.resolve_indexed(idx),
        }
    }

    pub fn resolve_indexed(&self, idx: u8) -> Rgb {
        if idx < 16 {
            self.ansi[idx as usize]
        } else if idx < 232 {
            // 6x6x6 xterm color cube
            let n = idx - 16;
            let r = n / 36;
            let g = (n % 36) / 6;
            let b = n % 6;
            const LEVELS: [u8; 6] = [0x00, 0x5F, 0x87, 0xAF, 0xD7, 0xFF];
            Rgb::new(LEVELS[r as usize], LEVELS[g as usize], LEVELS[b as usize])
        } else {
            // 24-step grayscale ramp (232..=255)
            let gray = 8 + (idx - 232) * 10;
            Rgb::new(gray, gray, gray)
        }
    }
}
