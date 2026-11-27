pub mod cell;
pub mod palette;
pub mod selection;

use std::collections::VecDeque;

use unicode_width::UnicodeWidthChar;
use vte::{Params, Parser, Perform};

use self::cell::{Cell, CellFlags, Color, Rgb};
use self::palette::Palette;
use self::selection::{is_word_char, AbsPoint, Selection, SelectionMode};

const DEFAULT_MAX_SCROLLBACK: usize = 10_000;
const MAX_COMMAND_BLOCKS: usize = 500;
const MAX_STORED_LINKS: usize = 4_096;
const MAX_KITTY_STACK: usize = 16;
const MAX_PENDING_RESPONSES: usize = 64;
const MAX_PENDING_NOTIFICATIONS: usize = 8;
/// Maximum OSC 52 base64 input size (~1 MB decoded) to prevent memory/clipboard abuse.
const MAX_OSC52_BASE64_BYTES: usize = 1_400_000;

/// Single case-insensitive search match in absolute scrollback + grid coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SearchMatch {
    pub abs_row: usize,
    pub start_col: usize,
    pub len: usize,
}

/// Semantic command lifecycle block captured via OSC 133 (FinalTerm / Shell Integration).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandBlock {
    pub prompt_row: usize,
    pub command_row: usize,
    pub command_col: usize,
    pub output_start_row: Option<usize>,
    pub end_row: Option<usize>,
    pub exit_code: Option<i32>,
}

/// Extracted text snapshot of a semantic command block for IPC/MCP or clipboard export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSnapshot {
    pub command: String,
    pub output: String,
    pub exit_code: Option<i32>,
    pub cwd: Option<String>,
}

/// Desktop notification emitted by a terminal application via OSC 9 / OSC 777.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalNotification {
    pub title: String,
    pub body: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub col: usize,
    pub row: usize,
    pub visible: bool,
    pub pending_wrap: bool,
}

impl Default for Cursor {
    fn default() -> Self {
        Self {
            col: 0,
            row: 0,
            visible: true,
            pending_wrap: false,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct SavedState {
    cursor: Cursor,
    fg: Color,
    bg: Color,
    flags: CellFlags,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MouseMode {
    #[default]
    None,
    /// ?9h: Report button press only
    X10,
    /// ?1000h: Report press and release
    Normal,
    /// ?1002h: Report press, release, and drag while pressed
    ButtonEvent,
    /// ?1003h: Report all mouse motion
    AnyEvent,
}

#[derive(Debug, Clone, Copy)]
pub struct TerminalModes {
    pub auto_wrap: bool,
    pub application_cursor_keys: bool,
    pub bracketed_paste: bool,
    pub alternate_screen: bool,
    pub mouse_mode: MouseMode,
    pub sgr_mouse: bool,
    /// ?2026h/l: Synchronized output (defers redraws while app streams a batch frame)
    pub synchronized_output: bool,
    /// Active Kitty keyboard protocol enhancement flags (bit 1 = disambiguate)
    pub kitty_keyboard_flags: u8,
}

impl Default for TerminalModes {
    fn default() -> Self {
        Self {
            auto_wrap: true,
            application_cursor_keys: false,
            bracketed_paste: false,
            alternate_screen: false,
            mouse_mode: MouseMode::None,
            sgr_mouse: false,
            synchronized_output: false,
            kitty_keyboard_flags: 0,
        }
    }
}

/// Core terminal emulator state machine: grid, scrollback, alternate screen,
/// cursor, selection, mouse tracking, and VT/ANSI semantics.
pub struct Terminal {
    cols: usize,
    rows: usize,
    grid: Vec<Vec<Cell>>,
    scrollback: VecDeque<Vec<Cell>>,
    max_scrollback: usize,
    scroll_offset: usize,

    // Alternate screen storage
    alt_grid: Vec<Vec<Cell>>,
    primary_saved_cursor: Cursor,

    // Active state
    cursor: Cursor,
    saved_state: Option<SavedState>,
    scroll_top: usize,
    scroll_bottom: usize,
    fg: Color,
    bg: Color,
    flags: CellFlags,

    pub modes: TerminalModes,
    pub palette: Palette,
    pub selection: Option<Selection>,
    pub title: String,
    pub title_dirty: bool,
    pub cwd: Option<String>,
    pub dirty: bool,

    // Hyperlinks (OSC 8), semantic command blocks (OSC 133), Kitty keyboard stack, notifications
    links: Vec<String>,
    active_link_id: u32,
    command_blocks: VecDeque<CommandBlock>,
    kitty_stack_primary: Vec<u8>,
    kitty_stack_alt: Vec<u8>,
    notifications: Vec<TerminalNotification>,

    // Responses to send back to the PTY (e.g. DSR cursor position reports, Kitty queries)
    responses: Vec<Vec<u8>>,
    // Clipboard writes requested by terminal apps via OSC 52
    clipboard_writes: Vec<String>,
    parser: Parser,
}

impl Terminal {
    #[allow(dead_code)]
    pub fn new(cols: usize, rows: usize) -> Self {
        Self::with_options(cols, rows, DEFAULT_MAX_SCROLLBACK, Palette::default())
    }

    pub fn with_options(
        cols: usize,
        rows: usize,
        max_scrollback: usize,
        palette: Palette,
    ) -> Self {
        let cols = cols.max(1);
        let rows = rows.max(1);
        Self {
            cols,
            rows,
            grid: Self::make_grid(cols, rows),
            scrollback: VecDeque::new(),
            max_scrollback,
            scroll_offset: 0,
            alt_grid: Self::make_grid(cols, rows),
            primary_saved_cursor: Cursor::default(),
            cursor: Cursor::default(),
            saved_state: None,
            scroll_top: 0,
            scroll_bottom: rows - 1,
            fg: Color::DefaultFg,
            bg: Color::DefaultBg,
            flags: CellFlags::EMPTY,
            modes: TerminalModes::default(),
            palette,
            selection: None,
            title: "ttyphon".to_string(),
            title_dirty: false,
            cwd: None,
            dirty: true,
            links: Vec::new(),
            active_link_id: 0,
            command_blocks: VecDeque::new(),
            kitty_stack_primary: Vec::new(),
            kitty_stack_alt: Vec::new(),
            notifications: Vec::new(),
            responses: Vec::new(),
            clipboard_writes: Vec::new(),
            parser: Parser::new(),
        }
    }

    fn make_grid(cols: usize, rows: usize) -> Vec<Vec<Cell>> {
        vec![vec![Cell::default(); cols]; rows]
    }

    /// Feeds raw bytes from the PTY through the VTE parser and mutates terminal state.
    pub fn process_bytes(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let mut parser = std::mem::replace(&mut self.parser, Parser::new());
        parser.advance(self, bytes);
        self.parser = parser;
        self.dirty = true;
    }

    pub fn take_responses(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.responses)
    }

    pub fn take_clipboard_writes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.clipboard_writes)
    }

    pub fn take_notifications(&mut self) -> Vec<TerminalNotification> {
        std::mem::take(&mut self.notifications)
    }

    /// Returns the OSC 8 hyperlink URL at visible `(vrow, col)`, falling back to implicit URL detection.
    pub fn hyperlink_at(&self, vrow: usize, col: usize) -> Option<String> {
        let cell = self.visible_cell(vrow, col);
        if cell.link_id > 0 {
            if let Some(url) = self.links.get((cell.link_id - 1) as usize) {
                return Some(url.clone());
            }
        }
        // Implicit http:// or https:// URL scan on the hovered line
        let abs = self.viewport_to_abs(vrow, col);
        let row_cells = self.abs_row_slice(abs.row)?;
        let line: String = row_cells.iter().map(|c| c.ch).collect();
        find_url_at_col(&line, col)
    }

    /// Reads the current live viewport as plain text (trailing whitespace trimmed).
    pub fn read_screen_text(&self) -> String {
        let mut lines: Vec<String> = self
            .grid
            .iter()
            .map(|row| Self::row_to_string(row))
            .collect();
        while lines.last().map(|s| s.is_empty()).unwrap_or(false) {
            lines.pop();
        }
        lines.join("\n")
    }

    /// Reads the last `max_lines` of scrollback + live viewport as plain text.
    pub fn read_scrollback_text(&self, max_lines: usize) -> String {
        let total = self.scrollback_len() + self.rows;
        let start = total.saturating_sub(max_lines.max(1));
        let mut lines = Vec::with_capacity(total - start);
        for abs_row in start..total {
            if let Some(row) = self.abs_row_slice(abs_row) {
                lines.push(Self::row_to_string(row));
            }
        }
        while lines.last().map(|s| s.is_empty()).unwrap_or(false) {
            lines.pop();
        }
        lines.join("\n")
    }

    /// Extracts the most recent OSC 133 semantic command block (command, output, exit_code, cwd).
    pub fn last_command_snapshot(&self) -> Option<CommandSnapshot> {
        // Prefer the most recent block that actually executed (has output_start_row or exit_code)
        let block = self
            .command_blocks
            .iter()
            .rev()
            .find(|b| b.output_start_row.is_some() || b.exit_code.is_some())
            .or_else(|| self.command_blocks.back())?;

        let total_rows = self.scrollback_len() + self.rows;
        if total_rows == 0 {
            return None;
        }

        // Command text from command_row (starting at command_col) up to output_start_row
        let cmd_end_row = block
            .output_start_row
            .map(|r| r.saturating_sub(1).max(block.command_row))
            .unwrap_or(block.command_row)
            .min(total_rows - 1);

        let mut cmd_lines = Vec::new();
        for r in block.command_row..=cmd_end_row {
            if let Some(row_cells) = self.abs_row_slice(r) {
                let slice = if r == block.command_row {
                    &row_cells[block.command_col.min(row_cells.len())..]
                } else {
                    row_cells
                };
                cmd_lines.push(Self::row_to_string(slice));
            }
        }
        let command = cmd_lines.join("\n").trim().to_string();

        let mut out_lines = Vec::new();
        if let Some(out_start) = block.output_start_row {
            let out_end = block
                .end_row
                .map(|r| r.saturating_sub(1))
                .unwrap_or_else(|| total_rows - 1)
                .min(total_rows - 1);
            if out_start <= out_end {
                for r in out_start..=out_end {
                    if let Some(row_cells) = self.abs_row_slice(r) {
                        out_lines.push(Self::row_to_string(row_cells));
                    }
                }
            }
        }
        while out_lines.last().map(|s| s.is_empty()).unwrap_or(false) {
            out_lines.pop();
        }

        Some(CommandSnapshot {
            command,
            output: out_lines.join("\n"),
            exit_code: block.exit_code,
            cwd: self.cwd.clone(),
        })
    }

    fn row_to_string(row: &[Cell]) -> String {
        let mut s = String::with_capacity(row.len());
        for cell in row {
            if cell.flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                continue;
            }
            s.push(cell.ch);
        }
        s.trim_end().to_string()
    }

    fn current_abs_row(&self) -> usize {
        self.scrollback_len() + self.cursor.row
    }

    fn active_kitty_stack_mut(&mut self) -> &mut Vec<u8> {
        if self.modes.alternate_screen {
            &mut self.kitty_stack_alt
        } else {
            &mut self.kitty_stack_primary
        }
    }

    fn sync_kitty_flags(&mut self) {
        let top = if self.modes.alternate_screen {
            self.kitty_stack_alt.last().copied().unwrap_or(0)
        } else {
            self.kitty_stack_primary.last().copied().unwrap_or(0)
        };
        self.modes.kitty_keyboard_flags = top;
    }

    fn push_response(&mut self, bytes: Vec<u8>) {
        if self.responses.len() < MAX_PENDING_RESPONSES {
            self.responses.push(bytes);
        }
    }

    fn push_notification(&mut self, title: String, body: String) {
        if self.notifications.len() >= MAX_PENDING_NOTIFICATIONS {
            return;
        }
        let clean = |s: &str, max_len: usize| -> String {
            s.chars()
                .filter(|c| !c.is_control())
                .take(max_len)
                .collect()
        };
        let t = clean(&title, 120);
        let b = clean(&body, 512);
        if !b.is_empty() {
            self.notifications.push(TerminalNotification { title: t, body: b });
        }
    }

    fn register_hyperlink(&mut self, uri: &str) -> u32 {
        // Reject control chars/whitespace and disallow `file://` to prevent deceptive local file launch
        if uri.len() > 2048 || uri.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return 0;
        }
        let lower = uri.to_ascii_lowercase();
        if !(lower.starts_with("http://")
            || lower.starts_with("https://")
            || lower.starts_with("mailto:"))
        {
            return 0;
        }
        if let Some(pos) = self.links.iter().rposition(|u| u == uri) {
            return (pos + 1) as u32;
        }
        if self.links.len() >= MAX_STORED_LINKS {
            return 0;
        }
        self.links.push(uri.to_string());
        self.links.len() as u32
    }

    pub fn cols(&self) -> usize {
        self.cols
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn cursor(&self) -> Cursor {
        self.cursor
    }

    pub fn scroll_offset(&self) -> usize {
        self.scroll_offset
    }

    pub fn scrollback_len(&self) -> usize {
        if self.modes.alternate_screen {
            0
        } else {
            self.scrollback.len()
        }
    }

    /// Scrolls the viewport up/down in history (positive delta = scroll up into history).
    pub fn scroll_viewport(&mut self, delta: isize) {
        if self.modes.alternate_screen {
            self.scroll_offset = 0;
            return;
        }
        let max_offset = self.scrollback.len();
        let next = if delta >= 0 {
            self.scroll_offset.saturating_add(delta as usize).min(max_offset)
        } else {
            self.scroll_offset.saturating_sub((-delta) as usize)
        };
        if next != self.scroll_offset {
            self.scroll_offset = next;
            self.dirty = true;
        }
    }

    pub fn reset_viewport(&mut self) {
        if self.scroll_offset != 0 {
            self.scroll_offset = 0;
            self.dirty = true;
        }
    }

    pub fn set_max_scrollback(&mut self, max_lines: usize) {
        self.max_scrollback = max_lines;
        while self.scrollback.len() > self.max_scrollback {
            self.scrollback.pop_front();
        }
        self.scroll_offset = self.scroll_offset.min(self.scrollback.len());
    }

    /// Searches scrollback + live grid case-insensitively and returns all matches ordered top-to-bottom.
    pub fn search(&self, query: &str) -> Vec<SearchMatch> {
        let query_chars: Vec<char> = query.to_lowercase().chars().collect();
        if query_chars.is_empty() {
            return Vec::new();
        }

        let total_rows = self.scrollback_len() + self.rows;
        let mut matches = Vec::new();

        for abs_row in 0..total_rows {
            let Some(row_cells) = self.abs_row_slice(abs_row) else {
                continue;
            };
            let mut chars = Vec::with_capacity(row_cells.len());
            let mut col_map = Vec::with_capacity(row_cells.len());
            for (col, cell) in row_cells.iter().enumerate() {
                if cell.flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                    continue;
                }
                for lc in cell.ch.to_lowercase() {
                    chars.push(lc);
                    col_map.push(col);
                }
            }

            if chars.len() < query_chars.len() {
                continue;
            }
            let mut i = 0;
            while i + query_chars.len() <= chars.len() {
                if chars[i..i + query_chars.len()] == query_chars[..] {
                    let start_col = col_map[i];
                    let end_col = col_map[i + query_chars.len() - 1];
                    matches.push(SearchMatch {
                        abs_row,
                        start_col,
                        len: end_col.saturating_sub(start_col) + 1,
                    });
                    i += query_chars.len();
                } else {
                    i += 1;
                }
            }
        }
        matches
    }

    /// Scrolls the viewport so `abs_row` is centered/visible on screen.
    pub fn scroll_to_abs_row(&mut self, abs_row: usize) {
        if self.modes.alternate_screen {
            return;
        }
        let sb_len = self.scrollback.len();
        let half = self.rows / 2;
        let desired_top = abs_row.saturating_sub(half);
        let new_offset = sb_len.saturating_sub(desired_top).min(sb_len);
        if new_offset != self.scroll_offset {
            self.scroll_offset = new_offset;
            self.dirty = true;
        }
    }

    /// Converts a visible viewport coordinate `(vrow, col)` to absolute scrollback+grid space.
    pub fn viewport_to_abs(&self, vrow: usize, col: usize) -> AbsPoint {
        let sb_len = self.scrollback_len();
        let offset = self.scroll_offset.min(sb_len);
        let abs_row = sb_len.saturating_sub(offset) + vrow.min(self.rows - 1);
        AbsPoint::new(abs_row, col.min(self.cols - 1))
    }

    fn abs_row_slice(&self, abs_row: usize) -> Option<&[Cell]> {
        let sb_len = self.scrollback_len();
        if abs_row < sb_len {
            self.scrollback.get(abs_row).map(|v| v.as_slice())
        } else {
            self.grid.get(abs_row - sb_len).map(|v| v.as_slice())
        }
    }

    /// Starts a text selection at visible viewport coordinate `(vrow, col)`.
    pub fn start_selection(&mut self, vrow: usize, col: usize, mode: SelectionMode) {
        let pt = self.viewport_to_abs(vrow, col);
        let sel = match mode {
            SelectionMode::Char => Selection::start(pt, SelectionMode::Char),
            SelectionMode::Word => {
                let (c0, c1) = self.word_bounds_at(pt.row, pt.col);
                Selection {
                    anchor: AbsPoint::new(pt.row, c0),
                    head: AbsPoint::new(pt.row, c1),
                    mode: SelectionMode::Word,
                    active: true,
                }
            }
            SelectionMode::Line => Selection {
                anchor: AbsPoint::new(pt.row, 0),
                head: AbsPoint::new(pt.row, self.cols - 1),
                mode: SelectionMode::Line,
                active: true,
            },
        };
        self.selection = Some(sel);
        self.dirty = true;
    }

    /// Extends the active text selection as the user drags the pointer.
    pub fn update_selection(&mut self, vrow: usize, col: usize) {
        let pt = self.viewport_to_abs(vrow, col);
        let Some(mut sel) = self.selection else {
            return;
        };
        match sel.mode {
            SelectionMode::Char => {
                sel.update(pt);
            }
            SelectionMode::Word => {
                let (c0, c1) = self.word_bounds_at(pt.row, pt.col);
                if pt < sel.anchor {
                    sel.head = AbsPoint::new(pt.row, c0);
                } else {
                    sel.head = AbsPoint::new(pt.row, c1);
                }
                sel.active = true;
            }
            SelectionMode::Line => {
                if pt.row < sel.anchor.row {
                    sel.anchor.col = self.cols - 1;
                    sel.head = AbsPoint::new(pt.row, 0);
                } else {
                    sel.anchor.col = 0;
                    sel.head = AbsPoint::new(pt.row, self.cols - 1);
                }
                sel.active = true;
            }
        }
        self.selection = Some(sel);
        self.dirty = true;
    }

    pub fn clear_selection(&mut self) {
        if self.selection.take().is_some() {
            self.dirty = true;
        }
    }

    pub fn is_visible_cell_selected(&self, vrow: usize, col: usize) -> bool {
        let Some(sel) = self.selection else {
            return false;
        };
        if !sel.active {
            return false;
        }
        sel.contains(self.viewport_to_abs(vrow, col))
    }

    /// Extracts the currently selected text as a clean UTF-8 string.
    pub fn selected_text(&self) -> Option<String> {
        let sel = self.selection?;
        if !sel.active {
            return None;
        }
        let (start, end) = sel.bounds();
        let mut lines = Vec::new();

        for abs_row in start.row..=end.row {
            let Some(row_cells) = self.abs_row_slice(abs_row) else {
                continue;
            };
            if row_cells.is_empty() {
                lines.push(String::new());
                continue;
            }
            let c_start = if abs_row == start.row {
                start.col.min(row_cells.len() - 1)
            } else {
                0
            };
            let c_end = if abs_row == end.row {
                end.col.min(row_cells.len() - 1)
            } else {
                row_cells.len() - 1
            };

            let mut line = String::new();
            for cell in &row_cells[c_start..=c_end] {
                if cell.flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                    continue;
                }
                line.push(cell.ch);
            }
            lines.push(line.trim_end().to_string());
        }

        let result = lines.join("\n");
        if result.is_empty() {
            None
        } else {
            Some(result)
        }
    }

    fn word_bounds_at(&self, abs_row: usize, col: usize) -> (usize, usize) {
        let Some(row_cells) = self.abs_row_slice(abs_row) else {
            return (col, col);
        };
        if row_cells.is_empty() {
            return (0, 0);
        }
        let col = col.min(row_cells.len() - 1);
        let target_is_word = is_word_char(row_cells[col].ch);
        if !target_is_word {
            return (col, col);
        }
        let mut start = col;
        while start > 0 && is_word_char(row_cells[start - 1].ch) {
            start -= 1;
        }
        let mut end = col;
        while end + 1 < row_cells.len() && is_word_char(row_cells[end + 1].ch) {
            end += 1;
        }
        (start, end)
    }

    /// Returns the cell visible at `(row, col)` accounting for current scrollback offset.
    pub fn visible_cell(&self, row: usize, col: usize) -> Cell {
        if row >= self.rows || col >= self.cols {
            return Cell::default();
        }
        if self.modes.alternate_screen || self.scroll_offset == 0 {
            return self.grid[row][col];
        }

        let sb_len = self.scrollback.len();
        let offset = self.scroll_offset.min(sb_len);
        if row < offset {
            let sb_idx = sb_len - offset + row;
            self.scrollback
                .get(sb_idx)
                .and_then(|line| line.get(col))
                .copied()
                .unwrap_or_default()
        } else {
            let grid_row = row - offset;
            self.grid
                .get(grid_row)
                .and_then(|line| line.get(col))
                .copied()
                .unwrap_or_default()
        }
    }

    /// Resizes both primary and alternate grids, preserving existing rows and clamping cursor.
    pub fn resize(&mut self, new_cols: usize, new_rows: usize) {
        let new_cols = new_cols.max(1);
        let new_rows = new_rows.max(1);
        if new_cols == self.cols && new_rows == self.rows {
            return;
        }

        Self::resize_grid(&mut self.grid, new_cols, new_rows);
        Self::resize_grid(&mut self.alt_grid, new_cols, new_rows);

        self.cols = new_cols;
        self.rows = new_rows;
        self.scroll_top = 0;
        self.scroll_bottom = new_rows - 1;
        self.cursor.col = self.cursor.col.min(new_cols - 1);
        self.cursor.row = self.cursor.row.min(new_rows - 1);
        self.cursor.pending_wrap = false;
        self.scroll_offset = self.scroll_offset.min(self.scrollback.len());
        self.selection = None;
        self.dirty = true;
    }

    fn resize_grid(grid: &mut Vec<Vec<Cell>>, new_cols: usize, new_rows: usize) {
        for row in grid.iter_mut() {
            row.resize(new_cols, Cell::default());
        }
        if grid.len() < new_rows {
            grid.resize(new_rows, vec![Cell::default(); new_cols]);
        } else if grid.len() > new_rows {
            grid.truncate(new_rows);
        }
    }

    fn blank_cell(&self) -> Cell {
        Cell::blank_with_bg(self.bg)
    }

    fn scroll_up_region(&mut self, top: usize, bottom: usize, count: usize) {
        if top > bottom || bottom >= self.rows || count == 0 {
            return;
        }
        let region_height = bottom - top + 1;
        let count = count.min(region_height);
        let blank = self.blank_cell();

        let save_to_scrollback = !self.modes.alternate_screen && top == 0 && bottom == self.rows - 1;

        for _ in 0..count {
            let removed = self.grid.remove(top);
            if save_to_scrollback && self.max_scrollback > 0 {
                if self.scrollback.len() >= self.max_scrollback {
                    self.scrollback.pop_front();
                    // Shift selection up when oldest scrollback row is evicted
                    if let Some(ref mut sel) = self.selection {
                        if sel.anchor.row == 0 || sel.head.row == 0 {
                            self.selection = None;
                        } else {
                            sel.anchor.row -= 1;
                            sel.head.row -= 1;
                        }
                    }
                    // Shift semantic command blocks up when oldest scrollback row is evicted
                    for block in &mut self.command_blocks {
                        block.prompt_row = block.prompt_row.saturating_sub(1);
                        block.command_row = block.command_row.saturating_sub(1);
                        if let Some(ref mut r) = block.output_start_row {
                            *r = r.saturating_sub(1);
                        }
                        if let Some(ref mut r) = block.end_row {
                            *r = r.saturating_sub(1);
                        }
                    }
                }
                self.scrollback.push_back(removed);
                if self.scroll_offset > 0 && self.scroll_offset < self.scrollback.len() {
                    self.scroll_offset += 1;
                }
            }
            self.grid.insert(bottom, vec![blank; self.cols]);
        }
    }

    fn scroll_down_region(&mut self, top: usize, bottom: usize, count: usize) {
        if top > bottom || bottom >= self.rows || count == 0 {
            return;
        }
        let region_height = bottom - top + 1;
        let count = count.min(region_height);
        let blank = self.blank_cell();

        for _ in 0..count {
            self.grid.remove(bottom);
            self.grid.insert(top, vec![blank; self.cols]);
        }
    }

    fn line_feed(&mut self) {
        self.cursor.pending_wrap = false;
        if self.cursor.row == self.scroll_bottom {
            self.scroll_up_region(self.scroll_top, self.scroll_bottom, 1);
        } else if self.cursor.row + 1 < self.rows {
            self.cursor.row += 1;
        }
    }

    fn reverse_index(&mut self) {
        self.cursor.pending_wrap = false;
        if self.cursor.row == self.scroll_top {
            self.scroll_down_region(self.scroll_top, self.scroll_bottom, 1);
        } else if self.cursor.row > 0 {
            self.cursor.row -= 1;
        }
    }

    fn enter_alt_screen(&mut self, clear: bool) {
        self.selection = None;
        if !self.modes.alternate_screen {
            self.primary_saved_cursor = self.cursor;
            std::mem::swap(&mut self.grid, &mut self.alt_grid);
            self.modes.alternate_screen = true;
            self.scroll_offset = 0;
        }
        if clear {
            for row in &mut self.grid {
                row.fill(Cell::default());
            }
            self.cursor.col = 0;
            self.cursor.row = 0;
            self.cursor.pending_wrap = false;
        }
        self.scroll_top = 0;
        self.scroll_bottom = self.rows - 1;
        self.sync_kitty_flags();
    }

    fn exit_alt_screen(&mut self) {
        self.selection = None;
        if self.modes.alternate_screen {
            std::mem::swap(&mut self.grid, &mut self.alt_grid);
            self.modes.alternate_screen = false;
            self.cursor = self.primary_saved_cursor;
            self.cursor.col = self.cursor.col.min(self.cols - 1);
            self.cursor.row = self.cursor.row.min(self.rows - 1);
            self.scroll_top = 0;
            self.scroll_bottom = self.rows - 1;
            self.sync_kitty_flags();
        }
    }

    fn reset_full(&mut self) {
        if self.modes.alternate_screen {
            self.exit_alt_screen();
        }
        for row in &mut self.grid {
            row.fill(Cell::default());
        }
        self.cursor = Cursor::default();
        self.saved_state = None;
        self.fg = Color::DefaultFg;
        self.bg = Color::DefaultBg;
        self.flags = CellFlags::EMPTY;
        self.modes = TerminalModes::default();
        self.selection = None;
        self.scroll_top = 0;
        self.scroll_bottom = self.rows - 1;
        self.scroll_offset = 0;
    }

    fn apply_sgr(&mut self, params: &Params) {
        if params.is_empty() {
            self.reset_sgr();
            return;
        }

        let mut iter = params.iter();
        while let Some(param) = iter.next() {
            let code = param.first().copied().unwrap_or(0);
            match code {
                0 => self.reset_sgr(),
                1 => self.flags.insert(CellFlags::BOLD),
                2 => self.flags.insert(CellFlags::DIM),
                3 => self.flags.insert(CellFlags::ITALIC),
                4 => self.flags.insert(CellFlags::UNDERLINE),
                7 => self.flags.insert(CellFlags::INVERSE),
                8 => self.flags.insert(CellFlags::HIDDEN),
                9 => self.flags.insert(CellFlags::STRIKETHROUGH),
                22 => {
                    self.flags.remove(CellFlags::BOLD);
                    self.flags.remove(CellFlags::DIM);
                }
                23 => self.flags.remove(CellFlags::ITALIC),
                24 => self.flags.remove(CellFlags::UNDERLINE),
                27 => self.flags.remove(CellFlags::INVERSE),
                28 => self.flags.remove(CellFlags::HIDDEN),
                29 => self.flags.remove(CellFlags::STRIKETHROUGH),
                30..=37 => self.fg = Color::Indexed((code - 30) as u8),
                38 => {
                    if let Some(c) = Self::parse_extended_color(param, &mut iter) {
                        self.fg = c;
                    }
                }
                39 => self.fg = Color::DefaultFg,
                40..=47 => self.bg = Color::Indexed((code - 40) as u8),
                48 => {
                    if let Some(c) = Self::parse_extended_color(param, &mut iter) {
                        self.bg = c;
                    }
                }
                49 => self.bg = Color::DefaultBg,
                90..=97 => self.fg = Color::Indexed((code - 90 + 8) as u8),
                100..=107 => self.bg = Color::Indexed((code - 100 + 8) as u8),
                _ => {}
            }
        }
    }

    fn parse_extended_color<'a>(
        param: &[u16],
        iter: &mut impl Iterator<Item = &'a [u16]>,
    ) -> Option<Color> {
        if param.len() > 1 {
            match param[1] {
                5 if param.len() >= 3 => return Some(Color::Indexed(param[2] as u8)),
                2 if param.len() >= 6 => {
                    return Some(Color::Rgb(Rgb::new(
                        param[3] as u8,
                        param[4] as u8,
                        param[5] as u8,
                    )));
                }
                2 if param.len() >= 5 => {
                    return Some(Color::Rgb(Rgb::new(
                        param[2] as u8,
                        param[3] as u8,
                        param[4] as u8,
                    )));
                }
                _ => return None,
            }
        }

        let mode = iter.next()?.first().copied().unwrap_or(0);
        match mode {
            5 => {
                let idx = iter.next()?.first().copied().unwrap_or(0) as u8;
                Some(Color::Indexed(idx))
            }
            2 => {
                let r = iter.next()?.first().copied().unwrap_or(0) as u8;
                let g = iter.next()?.first().copied().unwrap_or(0) as u8;
                let b = iter.next()?.first().copied().unwrap_or(0) as u8;
                Some(Color::Rgb(Rgb::new(r, g, b)))
            }
            _ => None,
        }
    }

    fn reset_sgr(&mut self) {
        self.fg = Color::DefaultFg;
        self.bg = Color::DefaultBg;
        self.flags = CellFlags::EMPTY;
    }

    fn param_or(params: &Params, idx: usize, default: usize) -> usize {
        params
            .iter()
            .nth(idx)
            .and_then(|p| p.first().copied())
            .map(|v| if v == 0 { default } else { v as usize })
            .unwrap_or(default)
    }

    fn param_raw(params: &Params, idx: usize, default: usize) -> usize {
        params
            .iter()
            .nth(idx)
            .and_then(|p| p.first().copied())
            .map(|v| v as usize)
            .unwrap_or(default)
    }
}

impl Perform for Terminal {
    fn print(&mut self, c: char) {
        let width = UnicodeWidthChar::width(c).unwrap_or(1);
        if width == 0 {
            return;
        }

        if self.cursor.pending_wrap {
            if self.modes.auto_wrap {
                self.cursor.col = 0;
                self.line_feed();
            }
            self.cursor.pending_wrap = false;
        }

        if width == 2 && self.cursor.col + 1 >= self.cols {
            if self.modes.auto_wrap {
                self.grid[self.cursor.row][self.cursor.col] = self.blank_cell();
                self.cursor.col = 0;
                self.line_feed();
            } else {
                return;
            }
        }

        let mut flags = self.flags;
        if width == 2 {
            flags.insert(CellFlags::WIDE_CHAR);
        }

        self.grid[self.cursor.row][self.cursor.col] = Cell {
            ch: c,
            fg: self.fg,
            bg: self.bg,
            flags,
            link_id: self.active_link_id,
        };

        if width == 2 && self.cursor.col + 1 < self.cols {
            let mut spacer_flags = self.flags;
            spacer_flags.insert(CellFlags::WIDE_CHAR_SPACER);
            self.grid[self.cursor.row][self.cursor.col + 1] = Cell {
                ch: ' ',
                fg: self.fg,
                bg: self.bg,
                flags: spacer_flags,
                link_id: self.active_link_id,
            };
        }

        if self.cursor.col + width >= self.cols {
            self.cursor.col = self.cols - 1;
            self.cursor.pending_wrap = self.modes.auto_wrap;
        } else {
            self.cursor.col += width;
        }
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            0x07 => {}
            0x08 => {
                self.cursor.pending_wrap = false;
                self.cursor.col = self.cursor.col.saturating_sub(1);
            }
            0x09 => {
                self.cursor.pending_wrap = false;
                let next_tab = ((self.cursor.col / 8) + 1) * 8;
                self.cursor.col = next_tab.min(self.cols - 1);
            }
            0x0A..=0x0C => self.line_feed(),
            0x0D => {
                self.cursor.pending_wrap = false;
                self.cursor.col = 0;
            }
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _ignore: bool, byte: u8) {
        if !intermediates.is_empty() {
            return;
        }
        match byte {
            b'7' => {
                self.saved_state = Some(SavedState {
                    cursor: self.cursor,
                    fg: self.fg,
                    bg: self.bg,
                    flags: self.flags,
                });
            }
            b'8' => {
                if let Some(saved) = self.saved_state {
                    self.cursor = saved.cursor;
                    self.cursor.col = self.cursor.col.min(self.cols - 1);
                    self.cursor.row = self.cursor.row.min(self.rows - 1);
                    self.fg = saved.fg;
                    self.bg = saved.bg;
                    self.flags = saved.flags;
                }
            }
            b'D' => self.line_feed(),
            b'E' => {
                self.cursor.col = 0;
                self.line_feed();
            }
            b'M' => self.reverse_index(),
            b'c' => self.reset_full(),
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        if ignore {
            return;
        }

        let is_private = intermediates.contains(&b'?');

        // Kitty Keyboard Protocol sequences: CSI ? u, CSI > flags u, CSI < n u, CSI = flags ; mode u
        if action == 'u' {
            if is_private {
                let resp = format!("\x1b[?{}u", self.modes.kitty_keyboard_flags);
                self.push_response(resp.into_bytes());
                return;
            }
            if intermediates.contains(&b'>') {
                let flags = Self::param_raw(params, 0, 0) as u8;
                let stack = self.active_kitty_stack_mut();
                if stack.len() >= MAX_KITTY_STACK {
                    stack.remove(0);
                }
                stack.push(flags);
                self.sync_kitty_flags();
                return;
            }
            if intermediates.contains(&b'<') {
                let count = Self::param_or(params, 0, 1);
                let stack = self.active_kitty_stack_mut();
                for _ in 0..count {
                    stack.pop();
                }
                self.sync_kitty_flags();
                return;
            }
            if intermediates.contains(&b'=') {
                let flags = Self::param_raw(params, 0, 0) as u8;
                let mode = Self::param_or(params, 1, 1);
                let stack = self.active_kitty_stack_mut();
                let current = stack.last().copied().unwrap_or(0);
                let next = match mode {
                    2 => current | flags,
                    3 => current & !flags,
                    _ => flags,
                };
                if let Some(last) = stack.last_mut() {
                    *last = next;
                } else {
                    stack.push(next);
                }
                self.sync_kitty_flags();
                return;
            }
        }

        if is_private {
            if matches!(action, 'h' | 'l') {
                let enable = action == 'h';
                for param in params.iter() {
                    let mode = param.first().copied().unwrap_or(0);
                    match mode {
                        1 => self.modes.application_cursor_keys = enable,
                        7 => self.modes.auto_wrap = enable,
                        9 => {
                            self.modes.mouse_mode = if enable {
                                MouseMode::X10
                            } else {
                                MouseMode::None
                            };
                        }
                        25 => self.cursor.visible = enable,
                        47 | 1047 => {
                            if enable {
                                self.enter_alt_screen(false);
                            } else {
                                self.exit_alt_screen();
                            }
                        }
                        1000 => {
                            self.modes.mouse_mode = if enable {
                                MouseMode::Normal
                            } else {
                                MouseMode::None
                            };
                        }
                        1002 => {
                            self.modes.mouse_mode = if enable {
                                MouseMode::ButtonEvent
                            } else {
                                MouseMode::None
                            };
                        }
                        1003 => {
                            self.modes.mouse_mode = if enable {
                                MouseMode::AnyEvent
                            } else {
                                MouseMode::None
                            };
                        }
                        1006 => self.modes.sgr_mouse = enable,
                        1049 => {
                            if enable {
                                self.enter_alt_screen(true);
                            } else {
                                self.exit_alt_screen();
                            }
                        }
                        2004 => self.modes.bracketed_paste = enable,
                        2026 => self.modes.synchronized_output = enable,
                        _ => {}
                    }
                }
            }
            return;
        }

        match action {
            'A' => {
                let n = Self::param_or(params, 0, 1);
                self.cursor.pending_wrap = false;
                self.cursor.row = self.cursor.row.saturating_sub(n);
            }
            'B' | 'e' => {
                let n = Self::param_or(params, 0, 1);
                self.cursor.pending_wrap = false;
                self.cursor.row = (self.cursor.row + n).min(self.rows - 1);
            }
            'C' | 'a' => {
                let n = Self::param_or(params, 0, 1);
                self.cursor.pending_wrap = false;
                self.cursor.col = (self.cursor.col + n).min(self.cols - 1);
            }
            'D' => {
                let n = Self::param_or(params, 0, 1);
                self.cursor.pending_wrap = false;
                self.cursor.col = self.cursor.col.saturating_sub(n);
            }
            'E' => {
                let n = Self::param_or(params, 0, 1);
                self.cursor.pending_wrap = false;
                self.cursor.row = (self.cursor.row + n).min(self.rows - 1);
                self.cursor.col = 0;
            }
            'F' => {
                let n = Self::param_or(params, 0, 1);
                self.cursor.pending_wrap = false;
                self.cursor.row = self.cursor.row.saturating_sub(n);
                self.cursor.col = 0;
            }
            'G' | '`' => {
                let col = Self::param_or(params, 0, 1).saturating_sub(1);
                self.cursor.pending_wrap = false;
                self.cursor.col = col.min(self.cols - 1);
            }
            'd' => {
                let row = Self::param_or(params, 0, 1).saturating_sub(1);
                self.cursor.pending_wrap = false;
                self.cursor.row = row.min(self.rows - 1);
            }
            'H' | 'f' => {
                let row = Self::param_or(params, 0, 1).saturating_sub(1);
                let col = Self::param_or(params, 1, 1).saturating_sub(1);
                self.cursor.pending_wrap = false;
                self.cursor.row = row.min(self.rows - 1);
                self.cursor.col = col.min(self.cols - 1);
            }
            'J' => {
                let mode = Self::param_raw(params, 0, 0);
                let blank = self.blank_cell();
                match mode {
                    0 => {
                        for col in self.cursor.col..self.cols {
                            self.grid[self.cursor.row][col] = blank;
                        }
                        for row in (self.cursor.row + 1)..self.rows {
                            self.grid[row].fill(blank);
                        }
                    }
                    1 => {
                        for row in 0..self.cursor.row {
                            self.grid[row].fill(blank);
                        }
                        for col in 0..=self.cursor.col {
                            self.grid[self.cursor.row][col] = blank;
                        }
                    }
                    2 => {
                        for row in &mut self.grid {
                            row.fill(blank);
                        }
                    }
                    3 => {
                        for row in &mut self.grid {
                            row.fill(blank);
                        }
                        self.scrollback.clear();
                        self.scroll_offset = 0;
                        self.selection = None;
                    }
                    _ => {}
                }
            }
            'K' => {
                let mode = Self::param_raw(params, 0, 0);
                let blank = self.blank_cell();
                let row = self.cursor.row;
                match mode {
                    0 => {
                        for col in self.cursor.col..self.cols {
                            self.grid[row][col] = blank;
                        }
                    }
                    1 => {
                        for col in 0..=self.cursor.col {
                            self.grid[row][col] = blank;
                        }
                    }
                    2 => {
                        self.grid[row].fill(blank);
                    }
                    _ => {}
                }
            }
            'X' => {
                let n = Self::param_or(params, 0, 1);
                let blank = self.blank_cell();
                let end = (self.cursor.col + n).min(self.cols);
                for col in self.cursor.col..end {
                    self.grid[self.cursor.row][col] = blank;
                }
            }
            'L' => {
                let n = Self::param_or(params, 0, 1);
                if self.cursor.row >= self.scroll_top && self.cursor.row <= self.scroll_bottom {
                    self.scroll_down_region(self.cursor.row, self.scroll_bottom, n);
                }
            }
            'M' => {
                let n = Self::param_or(params, 0, 1);
                if self.cursor.row >= self.scroll_top && self.cursor.row <= self.scroll_bottom {
                    self.scroll_up_region(self.cursor.row, self.scroll_bottom, n);
                }
            }
            '@' => {
                let n = Self::param_or(params, 0, 1).min(self.cols - self.cursor.col);
                let blank = self.blank_cell();
                let row = &mut self.grid[self.cursor.row];
                for _ in 0..n {
                    row.pop();
                    row.insert(self.cursor.col, blank);
                }
            }
            'P' => {
                let n = Self::param_or(params, 0, 1).min(self.cols - self.cursor.col);
                let blank = self.blank_cell();
                let row = &mut self.grid[self.cursor.row];
                for _ in 0..n {
                    row.remove(self.cursor.col);
                    row.push(blank);
                }
            }
            'S' => {
                let n = Self::param_or(params, 0, 1);
                self.scroll_up_region(self.scroll_top, self.scroll_bottom, n);
            }
            'T' => {
                let n = Self::param_or(params, 0, 1);
                self.scroll_down_region(self.scroll_top, self.scroll_bottom, n);
            }
            'r' => {
                let top = Self::param_or(params, 0, 1).saturating_sub(1);
                let bottom = Self::param_or(params, 1, self.rows)
                    .saturating_sub(1)
                    .min(self.rows - 1);
                if top < bottom {
                    self.scroll_top = top;
                    self.scroll_bottom = bottom;
                    self.cursor.col = 0;
                    self.cursor.row = 0;
                    self.cursor.pending_wrap = false;
                }
            }
            's' => {
                self.saved_state = Some(SavedState {
                    cursor: self.cursor,
                    fg: self.fg,
                    bg: self.bg,
                    flags: self.flags,
                });
            }
            'u' => {
                if let Some(saved) = self.saved_state {
                    self.cursor = saved.cursor;
                    self.cursor.col = self.cursor.col.min(self.cols - 1);
                    self.cursor.row = self.cursor.row.min(self.rows - 1);
                }
            }
            'm' => self.apply_sgr(params),
            'n' => {
                let mode = Self::param_raw(params, 0, 0);
                if mode == 6 {
                    let resp = format!("\x1b[{};{}R", self.cursor.row + 1, self.cursor.col + 1);
                    self.push_response(resp.into_bytes());
                } else if mode == 5 {
                    self.push_response(b"\x1b[0n".to_vec());
                }
            }
            'c' if intermediates.is_empty() => {
                self.push_response(b"\x1b[?62;c".to_vec());
            }
            _ => {}
        }
    }

    fn osc_dispatch(&mut self, params: &[&[u8]], _bell_terminated: bool) {
        if params.len() < 2 {
            return;
        }
        match params[0] {
            b"0" | b"2" => {
                if let Ok(new_title) = std::str::from_utf8(params[1]) {
                    self.title = new_title.to_string();
                    self.title_dirty = true;
                }
            }
            b"7" => {
                // OSC 7 ; file://hostname/path — Current Working Directory tracking
                if let Ok(uri) = std::str::from_utf8(params[1]) {
                    if let Some(path) = parse_osc7_cwd(uri) {
                        self.cwd = Some(path);
                    }
                }
            }
            b"8" => {
                // OSC 8 ; params ; uri — Hyperlinks
                let uri = params
                    .get(2)
                    .and_then(|u| std::str::from_utf8(u).ok())
                    .unwrap_or("");
                if uri.is_empty() {
                    self.active_link_id = 0;
                } else {
                    self.active_link_id = self.register_hyperlink(uri);
                }
            }
            b"9" => {
                // OSC 9 ; message — Desktop notification (capped & sanitized)
                if let Ok(body) = std::str::from_utf8(params[1]) {
                    let title = self.title.clone();
                    self.push_notification(title, body.to_string());
                }
            }
            b"52" if params.len() >= 3 => {
                // OSC 52 ; <selection> ; <base64-data> (size-limited; '?' query ignored for security)
                if params[2] != b"?" && params[2].len() <= MAX_OSC52_BASE64_BYTES {
                    if let Some(decoded) = decode_base64(params[2]) {
                        if let Ok(text) = String::from_utf8(decoded) {
                            if self.clipboard_writes.len() < 4 {
                                self.clipboard_writes.push(text);
                            }
                        }
                    }
                }
            }
            b"133" => {
                // OSC 133 ; A|B|C|D [; exit_code] — Semantic Shell Integration
                let abs_row = self.current_abs_row();
                let col = self.cursor.col;
                match params[1] {
                    b"A" => {
                        if self.command_blocks.len() >= MAX_COMMAND_BLOCKS {
                            self.command_blocks.pop_front();
                        }
                        self.command_blocks.push_back(CommandBlock {
                            prompt_row: abs_row,
                            command_row: abs_row,
                            command_col: col,
                            output_start_row: None,
                            end_row: None,
                            exit_code: None,
                        });
                    }
                    b"B" => {
                        if let Some(block) = self.command_blocks.back_mut() {
                            block.command_row = abs_row;
                            block.command_col = col;
                        } else {
                            self.command_blocks.push_back(CommandBlock {
                                prompt_row: abs_row,
                                command_row: abs_row,
                                command_col: col,
                                output_start_row: None,
                                end_row: None,
                                exit_code: None,
                            });
                        }
                    }
                    b"C" => {
                        if let Some(block) = self.command_blocks.back_mut() {
                            block.output_start_row = Some(abs_row + 1);
                        }
                    }
                    b"D" => {
                        let exit_code = params
                            .get(2)
                            .and_then(|p| std::str::from_utf8(p).ok())
                            .and_then(|s| s.split(';').next())
                            .and_then(|s| s.parse::<i32>().ok());
                        if let Some(block) = self.command_blocks.back_mut() {
                            block.end_row = Some(abs_row);
                            block.exit_code = exit_code;
                        }
                    }
                    _ => {}
                }
            }
            b"777" if params.len() >= 4 && params[1] == b"notify" => {
                if let (Ok(title), Ok(body)) = (
                    std::str::from_utf8(params[2]),
                    std::str::from_utf8(params[3]),
                ) {
                    self.push_notification(title.to_string(), body.to_string());
                }
            }
            _ => {}
        }
    }
}

/// Minimal, dependency-free standard Base64 decoder for OSC 52 clipboard payloads.
fn decode_base64(input: &[u8]) -> Option<Vec<u8>> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }

    let mut out = Vec::with_capacity((input.len() * 3) / 4);
    let mut buf: u32 = 0;
    let mut bits: u8 = 0;

    for &b in input {
        if b == b'=' || b.is_ascii_whitespace() {
            continue;
        }
        let v = val(b)?;
        buf = (buf << 6) | (v as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

fn parse_osc7_cwd(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let slash = rest.find('/')?;
    let raw_path = &rest[slash..];
    Some(percent_decode(raw_path))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn find_url_at_col(line: &str, col: usize) -> Option<String> {
    for scheme in ["https://", "http://"] {
        let mut search_from = 0;
        while let Some(rel) = line[search_from..].find(scheme) {
            let start_byte = search_from + rel;
            let start_col = line[..start_byte].chars().count();
            let rest = &line[start_byte..];
            let mut end_byte = start_byte;
            let mut end_col = start_col;
            for ch in rest.chars() {
                if ch.is_whitespace()
                    || matches!(ch, '"' | '\'' | '<' | '>' | '[' | ']' | '{' | '}' | '(' | ')')
                {
                    break;
                }
                end_byte += ch.len_utf8();
                end_col += 1;
            }
            // Strip common trailing punctuation like '.' or ',' or ';'
            let mut candidate = &line[start_byte..end_byte];
            while candidate.ends_with(['.', ',', ';', ':']) && candidate.len() > scheme.len() {
                candidate = &candidate[..candidate.len() - 1];
                end_col = end_col.saturating_sub(1);
            }
            if col >= start_col && col < end_col && candidate.len() > scheme.len() {
                return Some(candidate.to_string());
            }
            search_from = end_byte.max(start_byte + scheme.len());
            if search_from >= line.len() {
                break;
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basic_text_and_newline() {
        let mut term = Terminal::new(10, 4);
        term.process_bytes(b"hello\r\nworld");
        assert_eq!(term.visible_cell(0, 0).ch, 'h');
        assert_eq!(term.visible_cell(0, 4).ch, 'o');
        assert_eq!(term.visible_cell(1, 0).ch, 'w');
        assert_eq!(term.visible_cell(1, 4).ch, 'd');
        assert_eq!(term.cursor().row, 1);
        assert_eq!(term.cursor().col, 5);
    }

    #[test]
    fn sgr_colors_and_truecolor() {
        let mut term = Terminal::new(20, 4);
        term.process_bytes(b"\x1b[1;31mR\x1b[38;5;208mO\x1b[38;2;10;20;30mT\x1b[0mN");
        let r = term.visible_cell(0, 0);
        assert_eq!(r.fg, Color::Indexed(1));
        assert!(r.flags.contains(CellFlags::BOLD));

        let o = term.visible_cell(0, 1);
        assert_eq!(o.fg, Color::Indexed(208));

        let t = term.visible_cell(0, 2);
        assert_eq!(t.fg, Color::Rgb(Rgb::new(10, 20, 30)));

        let n = term.visible_cell(0, 3);
        assert_eq!(n.fg, Color::DefaultFg);
        assert!(!n.flags.contains(CellFlags::BOLD));
    }

    #[test]
    fn scrollback_and_viewport() {
        let mut term = Terminal::new(10, 2);
        term.process_bytes(b"line1\r\nline2\r\nline3");
        assert_eq!(term.scrollback_len(), 1);
        assert_eq!(term.visible_cell(0, 4).ch, '2');
        assert_eq!(term.visible_cell(1, 4).ch, '3');

        term.scroll_viewport(1);
        assert_eq!(term.visible_cell(0, 4).ch, '1');
        assert_eq!(term.visible_cell(1, 4).ch, '2');
    }

    #[test]
    fn alternate_screen_preserves_primary() {
        let mut term = Terminal::new(10, 3);
        term.process_bytes(b"shell");
        term.process_bytes(b"\x1b[?1049hvim");
        assert!(term.modes.alternate_screen);
        assert_eq!(term.visible_cell(0, 0).ch, 'v');

        term.process_bytes(b"\x1b[?1049l");
        assert!(!term.modes.alternate_screen);
        assert_eq!(term.visible_cell(0, 0).ch, 's');
    }

    #[test]
    fn osc_updates_window_title_and_osc52_clipboard() {
        let mut term = Terminal::new(10, 3);
        term.process_bytes(b"\x1b]0;fernando@linux: ~\x07");
        assert_eq!(term.title, "fernando@linux: ~");
        assert!(term.title_dirty);

        // "hello" in base64 = "aGVsbG8="
        term.process_bytes(b"\x1b]52;c;aGVsbG8=\x07");
        assert_eq!(term.take_clipboard_writes(), vec!["hello".to_string()]);
    }

    #[test]
    fn selection_char_word_and_line() {
        let mut term = Terminal::new(20, 3);
        term.process_bytes(b"cargo run --release\r\nsecond line");

        // Char drag selection
        term.start_selection(0, 0, SelectionMode::Char);
        term.update_selection(0, 4);
        assert_eq!(term.selected_text().as_deref(), Some("cargo"));
        assert!(term.is_visible_cell_selected(0, 2));

        // Double-click word selection
        term.start_selection(0, 12, SelectionMode::Word);
        assert_eq!(term.selected_text().as_deref(), Some("--release"));

        // Triple-click line selection
        term.start_selection(1, 3, SelectionMode::Line);
        assert_eq!(term.selected_text().as_deref(), Some("second line"));
    }

    #[test]
    fn mouse_tracking_dec_modes() {
        let mut term = Terminal::new(10, 3);
        assert_eq!(term.modes.mouse_mode, MouseMode::None);
        assert!(!term.modes.sgr_mouse);

        term.process_bytes(b"\x1b[?1002;1006h");
        assert_eq!(term.modes.mouse_mode, MouseMode::ButtonEvent);
        assert!(term.modes.sgr_mouse);

        term.process_bytes(b"\x1b[?1002;1006l");
        assert_eq!(term.modes.mouse_mode, MouseMode::None);
        assert!(!term.modes.sgr_mouse);
    }

    #[test]
    fn scrollback_search_finds_case_insensitive_matches() {
        let mut term = Terminal::new(20, 2);
        term.process_bytes(b"Error: failed\r\nok line\r\nwarning: error!");
        let matches = term.search("ERROR");
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].abs_row, 0);
        assert_eq!(matches[0].start_col, 0);
        assert_eq!(matches[0].len, 5);
        assert_eq!(matches[1].abs_row, 2);
        assert_eq!(matches[1].start_col, 9);
        assert_eq!(matches[1].len, 5);
    }

    #[test]
    fn phase5_protocols_osc133_osc8_osc7_sync_and_kitty() {
        let mut term = Terminal::new(40, 6);

        // Synchronized output (?2026)
        term.process_bytes(b"\x1b[?2026h");
        assert!(term.modes.synchronized_output);
        term.process_bytes(b"\x1b[?2026l");
        assert!(!term.modes.synchronized_output);

        // Kitty keyboard stack push / query / pop
        term.process_bytes(b"\x1b[>1u\x1b[?u");
        assert_eq!(term.modes.kitty_keyboard_flags, 1);
        assert_eq!(term.take_responses(), vec![b"\x1b[?1u".to_vec()]);
        term.process_bytes(b"\x1b[<1u");
        assert_eq!(term.modes.kitty_keyboard_flags, 0);

        // OSC 7 CWD + OSC 133 semantic command block
        term.process_bytes(b"\x1b]7;file://linux/home/fernando/Projects\x07");
        term.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07cargo test\x1b]133;C\x07\r\nall passed\r\n\x1b]133;D;0\x07");
        let snap = term.last_command_snapshot().expect("semantic block");
        assert_eq!(snap.command, "cargo test");
        assert_eq!(snap.output, "all passed");
        assert_eq!(snap.exit_code, Some(0));
        assert_eq!(snap.cwd.as_deref(), Some("/home/fernando/Projects"));

        // OSC 8 hyperlink (https allowed; file:// rejected for security)
        term.process_bytes(b"\x1b]8;;https://rust-lang.org\x07Rust\x1b]8;;\x07");
        assert_eq!(
            term.hyperlink_at(2, 1).as_deref(),
            Some("https://rust-lang.org")
        );
        term.process_bytes(b"\x1b]8;;file:///etc/passwd\x07Bad\x1b]8;;\x07");
        assert_eq!(term.hyperlink_at(2, 5), None);
    }
}
