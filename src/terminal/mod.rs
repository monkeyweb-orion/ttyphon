pub mod cell;
pub mod graphics;
pub mod grid;
pub mod palette;
mod parser;
pub mod selection;

use std::collections::VecDeque;

use vte::Parser;

use self::cell::{CellFlags, Color, CursorShape};
use self::graphics::{ApcSplitter, GraphicsStore, ImagePlacement, SplitChunk};
use self::grid::Row;
use self::palette::Palette;
use self::selection::{is_word_char, AbsPoint, Selection, SelectionMode};

const DEFAULT_MAX_SCROLLBACK: usize = 10_000;
pub(super) const MAX_COMMAND_BLOCKS: usize = 500;
const MAX_STORED_LINKS: usize = 4_096;
const MAX_STORED_GRAPHEMES: usize = 16_384;
pub(super) const MAX_KITTY_STACK: usize = 16;
const MAX_PENDING_RESPONSES: usize = 64;
const MAX_PENDING_NOTIFICATIONS: usize = 8;
/// Maximum OSC 52 base64 input size (~1 MB decoded) to prevent memory/clipboard abuse.
pub(super) const MAX_OSC52_BASE64_BYTES: usize = 1_400_000;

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

/// Semantic status of an OSC 133 prompt block for gutter visual markers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptStatus {
    Running,
    Success,
    Failed,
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
    pub shape: CursorShape,
    pub blink: bool,
}

impl Cursor {
    pub const fn with_style(shape: CursorShape, blink: bool) -> Self {
        Self {
            col: 0,
            row: 0,
            visible: true,
            pending_wrap: false,
            shape,
            blink,
        }
    }
}

impl Default for Cursor {
    fn default() -> Self {
        Self::with_style(CursorShape::Block, true)
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct SavedState {
    pub cursor: Cursor,
    pub fg: Color,
    pub bg: Color,
    pub underline_color: Option<Color>,
    pub flags: CellFlags,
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
    pub(super) cols: usize,
    pub(super) rows: usize,
    pub(super) grid: Vec<Row>,
    pub(super) scrollback: VecDeque<Row>,
    pub(super) max_scrollback: usize,
    pub(super) scroll_offset: usize,

    // Alternate screen storage
    pub(super) alt_grid: Vec<Row>,
    pub(super) primary_saved_cursor: Cursor,

    // Active state
    pub(super) cursor: Cursor,
    pub(super) default_cursor_shape: CursorShape,
    pub(super) default_cursor_blink: bool,
    pub(super) saved_state: Option<SavedState>,
    pub(super) scroll_top: usize,
    pub(super) scroll_bottom: usize,
    pub(super) fg: Color,
    pub(super) bg: Color,
    pub(super) underline_color: Option<Color>,
    pub(super) flags: CellFlags,

    pub modes: TerminalModes,
    pub palette: Palette,
    pub selection: Option<Selection>,
    pub title: String,
    pub title_dirty: bool,
    pub cwd: Option<String>,
    pub dirty: bool,

    // Hyperlinks (OSC 8), semantic command blocks (OSC 133), Kitty keyboard stack, notifications
    pub(super) links: Vec<String>,
    pub(super) active_link_id: u32,
    pub(super) graphemes: Vec<String>,
    pub(super) zwj_pending: bool,
    pub(super) command_blocks: VecDeque<CommandBlock>,
    pub(super) completed_commands: usize,
    pub(super) kitty_stack_primary: Vec<u8>,
    pub(super) kitty_stack_alt: Vec<u8>,
    pub(super) notifications: Vec<TerminalNotification>,
    pub(super) graphics: GraphicsStore,
    apc_splitter: ApcSplitter,

    // Responses to send back to the PTY (e.g. DSR cursor position reports, Kitty queries)
    pub(super) responses: Vec<Vec<u8>>,
    // Clipboard writes requested by terminal apps via OSC 52
    pub(super) clipboard_writes: Vec<String>,
    parser: Parser,
}

impl Terminal {
    #[allow(dead_code)]
    pub fn new(cols: usize, rows: usize) -> Self {
        Self::with_options(cols, rows, DEFAULT_MAX_SCROLLBACK, Palette::default())
    }

    pub fn with_options(cols: usize, rows: usize, max_scrollback: usize, palette: Palette) -> Self {
        let cols = cols.max(1);
        let rows = rows.max(1);
        let default_cursor = Cursor::default();
        Self {
            cols,
            rows,
            grid: Self::make_grid(cols, rows),
            scrollback: VecDeque::new(),
            max_scrollback,
            scroll_offset: 0,
            alt_grid: Self::make_grid(cols, rows),
            primary_saved_cursor: default_cursor,
            cursor: default_cursor,
            default_cursor_shape: default_cursor.shape,
            default_cursor_blink: default_cursor.blink,
            saved_state: None,
            scroll_top: 0,
            scroll_bottom: rows - 1,
            fg: Color::DefaultFg,
            bg: Color::DefaultBg,
            underline_color: None,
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
            graphemes: Vec::new(),
            zwj_pending: false,
            command_blocks: VecDeque::new(),
            completed_commands: 0,
            kitty_stack_primary: Vec::new(),
            kitty_stack_alt: Vec::new(),
            notifications: Vec::new(),
            graphics: GraphicsStore::default(),
            apc_splitter: ApcSplitter::default(),
            responses: Vec::new(),
            clipboard_writes: Vec::new(),
            parser: Parser::new(),
        }
    }

    /// Updates the configured default cursor style/blink and applies it to the active cursor.
    pub fn set_default_cursor(&mut self, shape: CursorShape, blink: bool) {
        self.default_cursor_shape = shape;
        self.default_cursor_blink = blink;
        self.cursor.shape = shape;
        self.cursor.blink = blink;
        self.dirty = true;
    }

    /// Feeds raw bytes from the PTY through the APC graphics splitter and VTE parser.
    pub fn process_bytes(&mut self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let chunks = self.apc_splitter.push(bytes);
        for chunk in chunks {
            match chunk {
                SplitChunk::VteBytes(vte_bytes) => {
                    let mut parser = std::mem::replace(&mut self.parser, Parser::new());
                    parser.advance(self, &vte_bytes);
                    self.parser = parser;
                }
                SplitChunk::KittyApc(apc_body) => {
                    let abs_row = self.current_abs_row();
                    let col = self.cursor.col;
                    let cols = self.cols;
                    let outcome = self
                        .graphics
                        .handle_kitty_apc(&apc_body, abs_row, col, cols);
                    if let Some(resp) = outcome.response {
                        self.push_response(resp);
                    }
                    for _ in 0..outcome.advance_rows {
                        self.line_feed();
                    }
                    if let Some(new_col) = outcome.advance_col {
                        self.cursor.col = new_col.min(self.cols.saturating_sub(1));
                    }
                }
            }
        }
        self.dirty = true;
    }

    pub fn image_placements(&self) -> &[ImagePlacement] {
        &self.graphics.placements
    }

    pub fn completed_command_count(&self) -> usize {
        self.completed_commands
    }

    /// Returns the full multi-codepoint grapheme text for a cell with `extra_id > 0`.
    pub fn cell_grapheme(&self, extra_id: u32) -> Option<&str> {
        if extra_id == 0 {
            return None;
        }
        self.graphemes
            .get((extra_id - 1) as usize)
            .map(String::as_str)
    }

    pub(super) fn prev_grapheme_col(&self) -> Option<usize> {
        let row = &self.grid[self.cursor.row].cells;
        let idx = if self.cursor.pending_wrap {
            self.cursor.col
        } else if self.cursor.col > 0 {
            self.cursor.col - 1
        } else {
            return None;
        };
        if idx >= row.len() {
            return None;
        }
        if row[idx].flags.contains(CellFlags::WIDE_CHAR_SPACER) {
            idx.checked_sub(1)
        } else {
            Some(idx)
        }
    }

    pub(super) fn append_grapheme_to_cell(&mut self, row_idx: usize, col_idx: usize, extra: char) {
        let cell = self.grid[row_idx].cells[col_idx];
        let mut combined = if cell.extra_id > 0 {
            self.graphemes
                .get((cell.extra_id - 1) as usize)
                .cloned()
                .unwrap_or_else(|| cell.ch.to_string())
        } else {
            cell.ch.to_string()
        };
        if combined.len() >= 64 {
            return;
        }
        combined.push(extra);
        let id = if let Some(pos) = self.graphemes.iter().rposition(|g| g == &combined) {
            (pos + 1) as u32
        } else if self.graphemes.len() < MAX_STORED_GRAPHEMES {
            self.graphemes.push(combined);
            self.graphemes.len() as u32
        } else {
            let slot = (self.graphemes.len() - 1).min(MAX_STORED_GRAPHEMES - 1);
            self.graphemes[slot] = combined;
            (slot + 1) as u32
        };
        self.grid[row_idx].cells[col_idx].extra_id = id;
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
        parser::find_url_at_col(&line, col)
    }

    /// Reads the current live viewport as plain text (trailing whitespace trimmed).
    pub fn read_screen_text(&self) -> String {
        let mut lines: Vec<String> = self
            .grid
            .iter()
            .map(|row| Self::row_to_string(&row.cells))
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
        let block = self
            .command_blocks
            .iter()
            .rev()
            .find(|b| b.output_start_row.is_some() || b.exit_code.is_some())
            .or_else(|| self.command_blocks.back())?;
        self.snapshot_for_block(block)
    }

    /// Lists up to `limit` most recent OSC 133 semantic command blocks in chronological order.
    pub fn list_command_snapshots(&self, limit: usize) -> Vec<CommandSnapshot> {
        let cap = limit.clamp(1, 100);
        let start = self.command_blocks.len().saturating_sub(cap);
        self.command_blocks
            .iter()
            .skip(start)
            .filter_map(|b| self.snapshot_for_block(b))
            .collect()
    }

    fn snapshot_for_block(&self, block: &CommandBlock) -> Option<CommandSnapshot> {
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

        let mut command = String::new();
        for r in block.command_row..=cmd_end_row {
            if let Some(row_cells) = self.abs_row_slice(r) {
                let slice = if r == block.command_row {
                    &row_cells[block.command_col.min(row_cells.len())..]
                } else {
                    row_cells
                };
                if r > block.command_row && !self.abs_row_is_wrapped(r - 1) {
                    command.push('\n');
                }
                if self.abs_row_is_wrapped(r) && r < cmd_end_row {
                    self.append_cells_text(slice, &mut command);
                } else {
                    let mut tmp = String::new();
                    self.append_cells_text(slice, &mut tmp);
                    command.push_str(tmp.trim_end());
                }
            }
        }
        let command = command.trim().to_string();

        let mut out_lines = Vec::new();
        if let Some(out_start) = block.output_start_row {
            let out_end = block
                .end_row
                .map(|r| r.saturating_sub(1))
                .unwrap_or_else(|| total_rows - 1)
                .min(total_rows - 1);
            if out_start <= out_end {
                let mut current = String::new();
                for r in out_start..=out_end {
                    if let Some(row_cells) = self.abs_row_slice(r) {
                        if self.abs_row_is_wrapped(r) && r < out_end {
                            self.append_cells_text(row_cells, &mut current);
                        } else {
                            let mut tmp = String::new();
                            self.append_cells_text(row_cells, &mut tmp);
                            current.push_str(tmp.trim_end());
                            out_lines.push(std::mem::take(&mut current));
                        }
                    }
                }
                if !current.is_empty() {
                    out_lines.push(current);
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

    fn append_cells_text(&self, cells: &[cell::Cell], out: &mut String) {
        for cell in cells {
            if cell.flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                continue;
            }
            if let Some(cluster) = self.cell_grapheme(cell.extra_id) {
                out.push_str(cluster);
            } else {
                out.push(cell.ch);
            }
        }
    }

    /// Returns the OSC 133 prompt marker status if visible row `vrow` starts a semantic command block.
    pub fn prompt_marker_at_visible_row(&self, vrow: usize) -> Option<PromptStatus> {
        if self.modes.alternate_screen || self.command_blocks.is_empty() {
            return None;
        }
        let abs_row = self.viewport_to_abs(vrow, 0).row;
        let block = self
            .command_blocks
            .iter()
            .rev()
            .find(|b| b.prompt_row == abs_row)?;
        Some(match block.exit_code {
            None => PromptStatus::Running,
            Some(0) => PromptStatus::Success,
            Some(_) => PromptStatus::Failed,
        })
    }

    /// Scrolls up to the previous OSC 133 prompt block in scrollback history.
    pub fn jump_to_prev_prompt(&mut self) -> bool {
        if self.modes.alternate_screen || self.command_blocks.is_empty() {
            return false;
        }
        let sb_len = self.scrollback.len();
        for block in self.command_blocks.iter().rev() {
            let desired_top = block.prompt_row.saturating_sub(2);
            let new_offset = sb_len.saturating_sub(desired_top).min(sb_len);
            if new_offset > self.scroll_offset {
                self.scroll_offset = new_offset;
                self.dirty = true;
                return true;
            }
        }
        false
    }

    /// Scrolls down to the next OSC 133 prompt block (or back to live viewport when past the last).
    pub fn jump_to_next_prompt(&mut self) -> bool {
        if self.modes.alternate_screen || self.scroll_offset == 0 {
            return false;
        }
        let sb_len = self.scrollback.len();
        for block in &self.command_blocks {
            let desired_top = block.prompt_row.saturating_sub(2);
            let new_offset = sb_len.saturating_sub(desired_top).min(sb_len);
            if new_offset < self.scroll_offset {
                self.scroll_offset = new_offset;
                self.dirty = true;
                return true;
            }
        }
        self.scroll_offset = 0;
        self.dirty = true;
        true
    }

    pub(super) fn current_abs_row(&self) -> usize {
        self.scrollback_len() + self.cursor.row
    }

    pub(super) fn active_kitty_stack_mut(&mut self) -> &mut Vec<u8> {
        if self.modes.alternate_screen {
            &mut self.kitty_stack_alt
        } else {
            &mut self.kitty_stack_primary
        }
    }

    pub(super) fn sync_kitty_flags(&mut self) {
        let top = if self.modes.alternate_screen {
            self.kitty_stack_alt.last().copied().unwrap_or(0)
        } else {
            self.kitty_stack_primary.last().copied().unwrap_or(0)
        };
        self.modes.kitty_keyboard_flags = top;
    }

    pub(super) fn push_response(&mut self, bytes: Vec<u8>) {
        if self.responses.len() < MAX_PENDING_RESPONSES {
            self.responses.push(bytes);
        }
    }

    pub(super) fn push_notification(&mut self, title: String, body: String) {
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
            self.notifications
                .push(TerminalNotification { title: t, body: b });
        }
    }

    pub(super) fn register_hyperlink(&mut self, uri: &str) -> u32 {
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
            self.scroll_offset
                .saturating_add(delta as usize)
                .min(max_offset)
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

    /// Extracts the currently selected text as a clean UTF-8 string, joining soft-wrapped rows without artificial newlines.
    pub fn selected_text(&self) -> Option<String> {
        let sel = self.selection?;
        if !sel.active {
            return None;
        }
        let (start, end) = sel.bounds();
        let mut result = String::new();

        for abs_row in start.row..=end.row {
            let Some(row) = self.abs_row(abs_row) else {
                continue;
            };
            let row_cells = row.cells.as_slice();
            if abs_row > start.row && !self.abs_row_is_wrapped(abs_row - 1) {
                result.push('\n');
            }
            if row_cells.is_empty() {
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
            self.append_cells_text(&row_cells[c_start..=c_end], &mut line);
            if row.wrapped && abs_row < end.row && c_end + 1 == row_cells.len() {
                result.push_str(&line);
            } else {
                result.push_str(line.trim_end());
            }
        }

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
}

#[cfg(test)]
mod tests {
    use super::cell::{Rgb, UnderlineStyle};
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
        term.process_bytes(b"\x1b]7;file://linux/home/user/projects\x07");
        term.process_bytes(
            b"\x1b]133;A\x07$ \x1b]133;B\x07cargo test\x1b]133;C\x07\r\nall passed\r\n\x1b]133;D;0\x07",
        );
        let snap = term.last_command_snapshot().expect("semantic block");
        assert_eq!(snap.command, "cargo test");
        assert_eq!(snap.output, "all passed");
        assert_eq!(snap.exit_code, Some(0));
        assert_eq!(snap.cwd.as_deref(), Some("/home/user/projects"));

        // OSC 8 hyperlink (https allowed; file:// rejected for security)
        term.process_bytes(b"\x1b]8;;https://rust-lang.org\x07Rust\x1b]8;;\x07");
        assert_eq!(
            term.hyperlink_at(2, 1).as_deref(),
            Some("https://rust-lang.org")
        );
        term.process_bytes(b"\x1b]8;;file:///etc/passwd\x07Bad\x1b]8;;\x07");
        assert_eq!(term.hyperlink_at(2, 5), None);
    }

    #[test]
    fn reflow_wraps_and_unwraps_soft_wrapped_lines() {
        let mut term = Terminal::new(10, 4);
        term.process_bytes(b"abcdefghijklmno\r\nnext");
        assert_eq!(term.read_screen_text(), "abcdefghij\nklmno\nnext");
        assert_eq!(term.cursor().row, 2);
        assert_eq!(term.cursor().col, 4);

        // Widen to 20 cols -> soft-wrapped line merges back into 1 row, hard newline preserved
        term.resize(20, 4);
        assert_eq!(term.read_screen_text(), "abcdefghijklmno\nnext");
        assert_eq!(term.cursor().row, 1);
        assert_eq!(term.cursor().col, 4);

        // Narrow to 5 cols -> wraps into 3 rows + "next" on row 3
        term.resize(5, 4);
        assert_eq!(term.read_screen_text(), "abcde\nfghij\nklmno\nnext");
        assert_eq!(term.cursor().row, 3);
        assert_eq!(term.cursor().col, 4);

        // Shrink height to 2 rows -> top rows move into scrollback, cursor stays visible
        term.resize(5, 2);
        assert_eq!(term.scrollback_len(), 2);
        assert_eq!(term.read_screen_text(), "klmno\nnext");
        assert_eq!(term.cursor().row, 1);
        assert_eq!(term.cursor().col, 4);

        // Grow back to 20x5 -> pulls scrollback back into viewport and unwraps cleanly
        term.resize(20, 5);
        assert_eq!(term.scrollback_len(), 0);
        assert_eq!(term.read_screen_text(), "abcdefghijklmno\nnext");
        assert_eq!(term.cursor().row, 1);
        assert_eq!(term.cursor().col, 4);
    }

    #[test]
    fn reflow_preserves_wide_chars_and_osc133_blocks() {
        let mut term = Terminal::new(6, 4);
        term.process_bytes(b"a\xe4\xb8\xadbc"); // "a中bc" (width 1+2+1+1 = 5)
        term.resize(2, 4);
        // "a " (wrapped), "中" (wrapped), "bc"
        assert_eq!(term.visible_cell(0, 0).ch, 'a');
        assert_eq!(term.visible_cell(1, 0).ch, '中');
        assert!(term.visible_cell(1, 0).flags.contains(CellFlags::WIDE_CHAR));
        assert!(term
            .visible_cell(1, 1)
            .flags
            .contains(CellFlags::WIDE_CHAR_SPACER));
        assert_eq!(term.visible_cell(2, 0).ch, 'b');
        assert_eq!(term.visible_cell(2, 1).ch, 'c');

        term.resize(6, 4);
        assert_eq!(term.read_screen_text(), "a中bc");

        // Verify OSC 133 command block coordinates survive reflow
        let mut osc_term = Terminal::new(10, 4);
        osc_term.process_bytes(
            b"\x1b]133;A\x07$ \x1b]133;B\x07echo hello_world\x1b]133;C\x07\r\nhello_world\r\n\x1b]133;D;0\x07",
        );
        osc_term.resize(30, 5);
        let snap = osc_term
            .last_command_snapshot()
            .expect("block survives reflow");
        assert_eq!(snap.command, "echo hello_world");
        assert_eq!(snap.output, "hello_world");
        assert_eq!(snap.exit_code, Some(0));
    }

    #[test]
    fn reflow_does_not_alter_alternate_screen() {
        let mut term = Terminal::new(10, 4);
        term.process_bytes(b"abcdefghijklmno");
        term.process_bytes(b"\x1b[?1049h1234567890");
        assert!(term.modes.alternate_screen);

        // Resize while inside alternate screen: alt screen truncates/pads without reflow,
        // while primary screen underneath reflows cleanly.
        term.resize(20, 4);
        assert_eq!(term.read_screen_text(), "1234567890");

        term.process_bytes(b"\x1b[?1049l");
        assert!(!term.modes.alternate_screen);
        assert_eq!(term.read_screen_text(), "abcdefghijklmno");
    }

    #[test]
    fn selection_joins_soft_wrapped_lines() {
        let mut term = Terminal::new(10, 3);
        term.process_bytes(b"https://example.com/long");
        term.start_selection(0, 0, SelectionMode::Char);
        term.update_selection(2, 3);
        assert_eq!(
            term.selected_text().as_deref(),
            Some("https://example.com/long")
        );
    }

    #[test]
    fn decscusr_and_decset12_cursor_styles() {
        let mut term = Terminal::new(10, 3);
        term.set_default_cursor(CursorShape::Bar, false);
        assert_eq!(term.cursor().shape, CursorShape::Bar);
        assert!(!term.cursor().blink);

        term.process_bytes(b"\x1b[3 q");
        assert_eq!(term.cursor().shape, CursorShape::Underline);
        assert!(term.cursor().blink);

        term.process_bytes(b"\x1b[2 q");
        assert_eq!(term.cursor().shape, CursorShape::Block);
        assert!(!term.cursor().blink);

        term.process_bytes(b"\x1b[?12h");
        assert!(term.cursor().blink);
        term.process_bytes(b"\x1b[?12l");
        assert!(!term.cursor().blink);

        // DECSCUSR 0 restores configured default
        term.process_bytes(b"\x1b[0 q");
        assert_eq!(term.cursor().shape, CursorShape::Bar);
        assert!(!term.cursor().blink);
    }

    #[test]
    fn sgr_modern_underlines_and_colors() {
        let mut term = Terminal::new(20, 2);
        term.process_bytes(
            b"\x1b[4:1m1\x1b[4:2m2\x1b[4:3;58:2::255:80:40m3\x1b[4:4;58;5;39m4\x1b[4:5;59m5\x1b[24mN\x1b[21mD\x1b[0mR",
        );

        assert_eq!(
            term.visible_cell(0, 0).flags.underline_style(),
            UnderlineStyle::Single
        );
        assert_eq!(term.visible_cell(0, 0).underline_color, None);

        assert_eq!(
            term.visible_cell(0, 1).flags.underline_style(),
            UnderlineStyle::Double
        );

        let c3 = term.visible_cell(0, 2);
        assert_eq!(c3.flags.underline_style(), UnderlineStyle::Curly);
        assert_eq!(c3.underline_color, Some(Color::Rgb(Rgb::new(255, 80, 40))));

        let c4 = term.visible_cell(0, 3);
        assert_eq!(c4.flags.underline_style(), UnderlineStyle::Dotted);
        assert_eq!(c4.underline_color, Some(Color::Indexed(39)));

        let c5 = term.visible_cell(0, 4);
        assert_eq!(c5.flags.underline_style(), UnderlineStyle::Dashed);
        assert_eq!(c5.underline_color, None);

        let cn = term.visible_cell(0, 5);
        assert_eq!(cn.flags.underline_style(), UnderlineStyle::None);
        assert!(!cn.flags.contains(CellFlags::UNDERLINE));

        let cd = term.visible_cell(0, 6);
        assert_eq!(cd.flags.underline_style(), UnderlineStyle::Double);

        let cr = term.visible_cell(0, 7);
        assert_eq!(cr.flags.underline_style(), UnderlineStyle::None);
        assert_eq!(cr.underline_color, None);
    }

    #[test]
    fn osc133_prompt_navigation_and_markers() {
        let mut term = Terminal::new(30, 4);
        // Emit 3 command blocks that push into scrollback:
        // block 0 (success) at abs_row 0, block 1 (failed) at abs_row 3, block 2 (running) at abs_row 6
        term.process_bytes(
            b"\x1b]133;A\x07$ \x1b]133;B\x07ok\x1b]133;C\x07\r\nout1\r\nout2\r\n\x1b]133;D;0\x07",
        );
        term.process_bytes(
            b"\x1b]133;A\x07$ \x1b]133;B\x07fail\x1b]133;C\x07\r\nerr1\r\nerr2\r\n\x1b]133;D;1\x07",
        );
        term.process_bytes(b"\x1b]133;A\x07$ \x1b]133;B\x07running");

        // Live viewport shows abs rows 3..=6: row 0 = block 1 (Failed), row 3 = block 2 (Running)
        assert_eq!(
            term.prompt_marker_at_visible_row(0),
            Some(PromptStatus::Failed)
        );
        assert_eq!(term.prompt_marker_at_visible_row(1), None);
        assert_eq!(
            term.prompt_marker_at_visible_row(3),
            Some(PromptStatus::Running)
        );

        // Jump up to previous prompt (block 1 -> desired_top 1, then block 0 -> desired_top 0)
        assert!(term.jump_to_prev_prompt());
        let off1 = term.scroll_offset();
        assert!(off1 > 0);
        assert!(term.jump_to_prev_prompt());
        let off2 = term.scroll_offset();
        assert!(off2 > off1);
        assert_eq!(
            term.prompt_marker_at_visible_row(0),
            Some(PromptStatus::Success)
        );

        // Jump forward back down to live viewport
        assert!(term.jump_to_next_prompt());
        assert!(term.scroll_offset() < off2);
        while term.jump_to_next_prompt() {}
        assert_eq!(term.scroll_offset(), 0);

        // Markers hidden on alternate screen
        term.process_bytes(b"\x1b[?1049h");
        assert_eq!(term.prompt_marker_at_visible_row(0), None);
    }

    #[test]
    fn osc133_list_commands_and_completed_counter() {
        let mut term = Terminal::new(30, 8);
        assert_eq!(term.completed_command_count(), 0);
        term.process_bytes(
            b"\x1b]133;A\x07$ \x1b]133;B\x07cmd1\x1b]133;C\x07\r\nout1\r\n\x1b]133;D;0\x07",
        );
        term.process_bytes(
            b"\x1b]133;A\x07$ \x1b]133;B\x07cmd2\x1b]133;C\x07\r\nout2\r\n\x1b]133;D;2\x07",
        );
        assert_eq!(term.completed_command_count(), 2);
        let list = term.list_command_snapshots(10);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].command, "cmd1");
        assert_eq!(list[0].output, "out1");
        assert_eq!(list[0].exit_code, Some(0));
        assert_eq!(list[1].command, "cmd2");
        assert_eq!(list[1].output, "out2");
        assert_eq!(list[1].exit_code, Some(2));

        // Real bash/zsh/fish behavior: Enter echoes CRLF BEFORE preexec emits OSC 133;C at col 0
        let mut real_shell = Terminal::new(40, 8);
        real_shell.process_bytes(
            b"\x1b]133;A\x07$ \x1b]133;B\x07uname -sr\r\n\x1b]133;C\x07Linux 6.8\r\n\x1b]133;D;0\x07\x1b]133;A\x07$ ",
        );
        let snap = real_shell
            .last_command_snapshot()
            .expect("real shell block");
        assert_eq!(snap.command, "uname -sr");
        assert_eq!(snap.output, "Linux 6.8");
        assert_eq!(snap.exit_code, Some(0));
    }

    #[test]
    fn kitty_graphics_query_rgba_and_chunked_transfer() {
        let mut term = Terminal::new(20, 6);
        // Query support
        term.process_bytes(b"\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\");
        assert_eq!(term.take_responses(), vec![b"\x1b_Gi=31;OK\x1b\\".to_vec()]);

        // Transmit & display a 1x1 red RGBA pixel split across 2 chunks (base64("/wAA/w==") = [255,0,0,255])
        term.process_bytes(b"\x1b_Ga=T,f=32,s=1,v=1,i=7,c=2,r=2,m=1;/wAA\x1b\\");
        assert!(term.image_placements().is_empty());
        term.process_bytes(b"\x1b_Gm=0;/w==\x1b\\");

        assert_eq!(term.image_placements().len(), 1);
        let p = &term.image_placements()[0];
        assert_eq!(p.image_id, 7);
        assert_eq!(p.pixel_w, 1);
        assert_eq!(p.pixel_h, 1);
        assert_eq!(p.cols, 2);
        assert_eq!(p.rows, 2);
        assert_eq!(&p.rgba[..], &[255, 0, 0, 255]);
        assert_eq!(term.take_responses(), vec![b"\x1b_Gi=7;OK\x1b\\".to_vec()]);

        // Delete placement by ID
        term.process_bytes(b"\x1b_Ga=d,d=i,i=7;\x1b\\");
        assert!(term.image_placements().is_empty());
    }

    #[test]
    fn grapheme_clusters_combining_and_zwj_emoji() {
        let mut term = Terminal::new(20, 3);
        // Decomposed 'e' + combining acute accent U+0301 -> 1 cell with grapheme cluster
        term.process_bytes("cafe\u{0301} ".as_bytes());
        assert_eq!(term.cursor().col, 5);
        let accented = term.visible_cell(0, 3);
        assert_eq!(accented.ch, 'e');
        assert_eq!(term.cell_grapheme(accented.extra_id), Some("e\u{0301}"));

        // Selection preserves combining grapheme
        term.start_selection(0, 0, SelectionMode::Char);
        term.update_selection(0, 3);
        assert_eq!(term.selected_text().as_deref(), Some("cafe\u{0301}"));

        // ZWJ emoji sequence attaches into single grapheme cell
        term.process_bytes("\u{1F468}\u{200D}\u{1F4BB}".as_bytes());
        let emoji_cell = term.visible_cell(0, 5);
        assert_eq!(
            term.cell_grapheme(emoji_cell.extra_id),
            Some("\u{1F468}\u{200D}\u{1F4BB}")
        );
    }
}
