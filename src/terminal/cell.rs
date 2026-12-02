/// 24-bit RGB color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// Packs RGB into 0x00RRGGBB format used by softbuffer.
    #[inline]
    pub const fn to_u32(self) -> u32 {
        ((self.r as u32) << 16) | ((self.g as u32) << 8) | (self.b as u32)
    }
}

/// Terminal cell color representation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Color {
    DefaultFg,
    DefaultBg,
    Indexed(u8),
    Rgb(Rgb),
}

/// Visual cursor geometry controlled by config or `DECSCUSR` (`CSI Ps SP q`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorShape {
    #[default]
    Block,
    Underline,
    Bar,
}

impl CursorShape {
    pub fn from_config_str(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "bar" | "beam" | "ibeam" => Self::Bar,
            "underline" | "under" => Self::Underline,
            _ => Self::Block,
        }
    }

    pub const fn as_config_str(self) -> &'static str {
        match self {
            Self::Block => "block",
            Self::Bar => "bar",
            Self::Underline => "underline",
        }
    }
}

/// Modern underline variants controlled via `SGR 4:0..5` and `SGR 21`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum UnderlineStyle {
    #[default]
    None = 0,
    Single = 1,
    Double = 2,
    Curly = 3,
    Dotted = 4,
    Dashed = 5,
}

impl UnderlineStyle {
    #[inline]
    pub const fn from_bits(bits: u16) -> Self {
        match bits & 0b111 {
            1 => Self::Single,
            2 => Self::Double,
            3 => Self::Curly,
            4 => Self::Dotted,
            5 => Self::Dashed,
            _ => Self::None,
        }
    }
}

/// Bitmask of visual and layout attributes for a terminal cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CellFlags(u16);

impl CellFlags {
    pub const EMPTY: Self = Self(0);
    pub const BOLD: Self = Self(1 << 0);
    pub const DIM: Self = Self(1 << 1);
    pub const ITALIC: Self = Self(1 << 2);
    pub const UNDERLINE: Self = Self(1 << 3);
    pub const INVERSE: Self = Self(1 << 4);
    pub const HIDDEN: Self = Self(1 << 5);
    pub const STRIKETHROUGH: Self = Self(1 << 6);
    pub const WIDE_CHAR: Self = Self(1 << 7);
    pub const WIDE_CHAR_SPACER: Self = Self(1 << 8);

    const UNDERLINE_STYLE_SHIFT: u16 = 9;
    const UNDERLINE_STYLE_MASK: u16 = 0b111 << Self::UNDERLINE_STYLE_SHIFT;

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    #[inline]
    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    #[inline]
    pub const fn underline_style(self) -> UnderlineStyle {
        let bits = (self.0 & Self::UNDERLINE_STYLE_MASK) >> Self::UNDERLINE_STYLE_SHIFT;
        if bits != 0 {
            UnderlineStyle::from_bits(bits)
        } else if self.contains(Self::UNDERLINE) {
            UnderlineStyle::Single
        } else {
            UnderlineStyle::None
        }
    }

    #[inline]
    pub fn set_underline_style(&mut self, style: UnderlineStyle) {
        self.0 &= !Self::UNDERLINE_STYLE_MASK;
        self.0 |= (style as u16) << Self::UNDERLINE_STYLE_SHIFT;
        if style == UnderlineStyle::None {
            self.remove(Self::UNDERLINE);
        } else {
            self.insert(Self::UNDERLINE);
        }
    }
}

/// A single character cell inside the terminal grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub fg: Color,
    pub bg: Color,
    pub underline_color: Option<Color>,
    pub flags: CellFlags,
    /// 1-based hyperlink ID into `Terminal::links` (`0` = no hyperlink).
    pub link_id: u32,
    /// 1-based grapheme cluster ID into `Terminal::graphemes` (`0` = plain single `ch`).
    pub extra_id: u32,
}

impl Default for Cell {
    fn default() -> Self {
        Self {
            ch: ' ',
            fg: Color::DefaultFg,
            bg: Color::DefaultBg,
            underline_color: None,
            flags: CellFlags::EMPTY,
            link_id: 0,
            extra_id: 0,
        }
    }
}

impl Cell {
    pub fn blank_with_bg(bg: Color) -> Self {
        Self {
            ch: ' ',
            fg: Color::DefaultFg,
            bg,
            underline_color: None,
            flags: CellFlags::EMPTY,
            link_id: 0,
            extra_id: 0,
        }
    }

    /// True when this cell is an untouched default blank (space, default colors, no attributes).
    #[inline]
    pub fn is_empty_default(&self) -> bool {
        self.ch == ' '
            && self.fg == Color::DefaultFg
            && self.bg == Color::DefaultBg
            && self.underline_color.is_none()
            && self.flags == CellFlags::EMPTY
            && self.link_id == 0
            && self.extra_id == 0
    }
}
