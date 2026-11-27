/// Point in absolute scrollback + live grid coordinates.
/// Row `0` is the oldest line in scrollback; live grid starts at `scrollback.len()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct AbsPoint {
    pub row: usize,
    pub col: usize,
}

impl AbsPoint {
    pub const fn new(row: usize, col: usize) -> Self {
        Self { row, col }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionMode {
    Char,
    Word,
    Line,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selection {
    pub anchor: AbsPoint,
    pub head: AbsPoint,
    pub mode: SelectionMode,
    /// Set once the user drags or uses multi-click so a plain click doesn't highlight 1 char.
    pub active: bool,
}

impl Selection {
    pub fn start(point: AbsPoint, mode: SelectionMode) -> Self {
        Self {
            anchor: point,
            head: point,
            mode,
            active: mode != SelectionMode::Char,
        }
    }

    pub fn update(&mut self, point: AbsPoint) {
        if point != self.anchor {
            self.active = true;
        }
        self.head = point;
    }

    /// Returns ordered `(start, end)` bounds (inclusive).
    pub fn bounds(&self) -> (AbsPoint, AbsPoint) {
        if self.anchor <= self.head {
            (self.anchor, self.head)
        } else {
            (self.head, self.anchor)
        }
    }

    pub fn contains(&self, point: AbsPoint) -> bool {
        if !self.active {
            return false;
        }
        let (start, end) = self.bounds();
        point >= start && point <= end
    }
}

pub fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | ':' | '~')
}
