use std::collections::VecDeque;

use super::cell::{Cell, CellFlags, Color};
use super::{CommandBlock, Cursor, Terminal, TerminalModes};

/// A single physical row in the terminal grid or scrollback buffer.
#[derive(Debug, Clone)]
pub struct Row {
    pub cells: Vec<Cell>,
    /// True when this row soft-wrapped onto the next row via auto-wrap.
    pub wrapped: bool,
}

impl Row {
    pub fn blank(cols: usize, fill: Cell) -> Self {
        Self {
            cells: vec![fill; cols],
            wrapped: false,
        }
    }

    pub fn clear(&mut self, fill: Cell) {
        self.cells.fill(fill);
        self.wrapped = false;
    }

    pub fn is_blank(&self) -> bool {
        self.cells.iter().all(Cell::is_empty_default)
    }

    /// Number of cells up to and including the last non-default cell (keeping wide-char spacers intact).
    pub fn content_len(&self) -> usize {
        let mut len = self.cells.len();
        while len > 0 && self.cells[len - 1].is_empty_default() {
            len -= 1;
        }
        if len > 0
            && len < self.cells.len()
            && self.cells[len - 1].flags.contains(CellFlags::WIDE_CHAR)
            && self.cells[len].flags.contains(CellFlags::WIDE_CHAR_SPACER)
        {
            len += 1;
        }
        len
    }
}

impl Terminal {
    pub(super) fn make_grid(cols: usize, rows: usize) -> Vec<Row> {
        vec![Row::blank(cols, Cell::default()); rows]
    }

    pub(super) fn row_to_string(row: &[Cell]) -> String {
        let mut s = String::with_capacity(row.len());
        for cell in row {
            if cell.flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                continue;
            }
            s.push(cell.ch);
        }
        s.trim_end().to_string()
    }

    pub(super) fn abs_row(&self, abs_row: usize) -> Option<&Row> {
        let sb_len = self.scrollback_len();
        if abs_row < sb_len {
            self.scrollback.get(abs_row)
        } else {
            self.grid.get(abs_row - sb_len)
        }
    }

    pub(super) fn abs_row_slice(&self, abs_row: usize) -> Option<&[Cell]> {
        self.abs_row(abs_row).map(|r| r.cells.as_slice())
    }

    pub(super) fn abs_row_is_wrapped(&self, abs_row: usize) -> bool {
        self.abs_row(abs_row).map(|r| r.wrapped).unwrap_or(false)
    }

    /// Returns the cell visible at `(row, col)` accounting for current scrollback offset.
    pub fn visible_cell(&self, row: usize, col: usize) -> Cell {
        if row >= self.rows || col >= self.cols {
            return Cell::default();
        }
        if self.modes.alternate_screen || self.scroll_offset == 0 {
            return self.grid[row].cells[col];
        }

        let sb_len = self.scrollback.len();
        let offset = self.scroll_offset.min(sb_len);
        if row < offset {
            let sb_idx = sb_len - offset + row;
            self.scrollback
                .get(sb_idx)
                .and_then(|line| line.cells.get(col))
                .copied()
                .unwrap_or_default()
        } else {
            let grid_row = row - offset;
            self.grid
                .get(grid_row)
                .and_then(|line| line.cells.get(col))
                .copied()
                .unwrap_or_default()
        }
    }

    /// Resizes the terminal: reflows soft-wrapped lines on the primary screen (including scrollback)
    /// while resizing the alternate screen without reflow.
    pub fn resize(&mut self, new_cols: usize, new_rows: usize) {
        let new_cols = new_cols.max(1);
        let new_rows = new_rows.max(1);
        if new_cols == self.cols && new_rows == self.rows {
            return;
        }

        if self.modes.alternate_screen {
            Self::resize_alt_grid(&mut self.grid, new_cols, new_rows);
            self.cursor.col = self.cursor.col.min(new_cols - 1);
            self.cursor.row = self.cursor.row.min(new_rows - 1);
            self.cursor.pending_wrap = false;

            reflow_primary_buffers(
                &mut self.scrollback,
                &mut self.alt_grid,
                &mut self.primary_saved_cursor,
                &mut self.command_blocks,
                self.max_scrollback,
                new_cols,
                new_rows,
            );
        } else {
            reflow_primary_buffers(
                &mut self.scrollback,
                &mut self.grid,
                &mut self.cursor,
                &mut self.command_blocks,
                self.max_scrollback,
                new_cols,
                new_rows,
            );
            Self::resize_alt_grid(&mut self.alt_grid, new_cols, new_rows);
        }

        self.cols = new_cols;
        self.rows = new_rows;
        self.scroll_top = 0;
        self.scroll_bottom = new_rows - 1;
        self.scroll_offset = self.scroll_offset.min(self.scrollback.len());
        self.selection = None;
        self.dirty = true;
    }

    fn resize_alt_grid(grid: &mut Vec<Row>, new_cols: usize, new_rows: usize) {
        for row in grid.iter_mut() {
            row.cells.resize(new_cols, Cell::default());
            row.wrapped = false;
            if let Some(last) = row.cells.last_mut() {
                if last.flags.contains(CellFlags::WIDE_CHAR) {
                    *last = Cell::default();
                }
            }
        }
        if grid.len() < new_rows {
            grid.resize(new_rows, Row::blank(new_cols, Cell::default()));
        } else if grid.len() > new_rows {
            grid.truncate(new_rows);
        }
    }

    pub(super) fn blank_cell(&self) -> Cell {
        Cell::blank_with_bg(self.bg)
    }

    pub(super) fn scroll_up_region(&mut self, top: usize, bottom: usize, count: usize) {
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
                    self.graphics.shift_on_scrollback_evict();
                }
                self.scrollback.push_back(removed);
                if self.scroll_offset > 0 && self.scroll_offset < self.scrollback.len() {
                    self.scroll_offset += 1;
                }
            }
            self.grid.insert(bottom, Row::blank(self.cols, blank));
        }
    }

    pub(super) fn scroll_down_region(&mut self, top: usize, bottom: usize, count: usize) {
        if top > bottom || bottom >= self.rows || count == 0 {
            return;
        }
        let region_height = bottom - top + 1;
        let count = count.min(region_height);
        let blank = self.blank_cell();

        for _ in 0..count {
            self.grid.remove(bottom);
            self.grid.insert(top, Row::blank(self.cols, blank));
        }
    }

    pub(super) fn line_feed(&mut self) {
        self.cursor.pending_wrap = false;
        if self.cursor.row == self.scroll_bottom {
            self.scroll_up_region(self.scroll_top, self.scroll_bottom, 1);
        } else if self.cursor.row + 1 < self.rows {
            self.cursor.row += 1;
        }
    }

    pub(super) fn reverse_index(&mut self) {
        self.cursor.pending_wrap = false;
        if self.cursor.row == self.scroll_top {
            self.scroll_down_region(self.scroll_top, self.scroll_bottom, 1);
        } else if self.cursor.row > 0 {
            self.cursor.row -= 1;
        }
    }

    pub(super) fn enter_alt_screen(&mut self, clear: bool) {
        self.selection = None;
        if !self.modes.alternate_screen {
            self.primary_saved_cursor = self.cursor;
            std::mem::swap(&mut self.grid, &mut self.alt_grid);
            self.modes.alternate_screen = true;
            self.scroll_offset = 0;
        }
        if clear {
            for row in &mut self.grid {
                row.clear(Cell::default());
            }
            self.cursor.col = 0;
            self.cursor.row = 0;
            self.cursor.pending_wrap = false;
        }
        self.scroll_top = 0;
        self.scroll_bottom = self.rows - 1;
        self.sync_kitty_flags();
    }

    pub(super) fn exit_alt_screen(&mut self) {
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

    pub(super) fn reset_full(&mut self) {
        if self.modes.alternate_screen {
            self.exit_alt_screen();
        }
        for row in &mut self.grid {
            row.clear(Cell::default());
        }
        self.cursor = Cursor::with_style(self.default_cursor_shape, self.default_cursor_blink);
        self.saved_state = None;
        self.fg = Color::DefaultFg;
        self.bg = Color::DefaultBg;
        self.underline_color = None;
        self.flags = CellFlags::EMPTY;
        self.modes = TerminalModes::default();
        self.selection = None;
        self.scroll_top = 0;
        self.scroll_bottom = self.rows - 1;
        self.scroll_offset = 0;
        self.graphics.clear();
        self.graphemes.clear();
        self.zwj_pending = false;
    }
}

/// Reflows soft-wrapped lines across `scrollback` + `primary_grid` into `(new_cols, new_rows)`,
/// tracking exact cursor position and remapping OSC 133 semantic command block coordinates.
fn reflow_primary_buffers(
    scrollback: &mut VecDeque<Row>,
    primary_grid: &mut Vec<Row>,
    cursor: &mut Cursor,
    command_blocks: &mut VecDeque<CommandBlock>,
    max_scrollback: usize,
    new_cols: usize,
    new_rows: usize,
) {
    let old_sb_len = scrollback.len();
    let old_total = old_sb_len + primary_grid.len();
    if old_total == 0 {
        *primary_grid = vec![Row::blank(new_cols, Cell::default()); new_rows];
        cursor.row = 0;
        cursor.col = 0;
        cursor.pending_wrap = false;
        return;
    }

    let mut all_rows: Vec<Row> = Vec::with_capacity(old_total);
    all_rows.extend(scrollback.drain(..));
    all_rows.append(primary_grid);

    let cursor_abs_row = (old_sb_len + cursor.row).min(old_total - 1);
    let cursor_col = cursor.col;
    let cursor_was_pending_wrap = cursor.pending_wrap;

    // Trim completely blank rows strictly below both the last non-blank row and the cursor row
    let last_non_blank = all_rows
        .iter()
        .rposition(|r| !r.is_blank())
        .unwrap_or(0);
    let used_len = (last_non_blank.max(cursor_abs_row) + 1).min(old_total);

    let mut new_rows_all: Vec<Row> = Vec::with_capacity(used_len);
    let mut old_to_new_row: Vec<usize> = vec![0; old_total];

    let mut new_cursor_abs_row: usize = 0;
    let mut new_cursor_col: usize = 0;
    let mut new_pending_wrap = false;

    let mut start = 0;
    while start < used_len {
        let mut end = start;
        while end + 1 < used_len && all_rows[end].wrapped {
            end += 1;
        }

        // Flatten logical line `start..=end` into a contiguous Vec<Cell> while recording row offsets
        let mut logical_cells: Vec<Cell> = Vec::new();
        let mut row_start_offsets: Vec<usize> = Vec::with_capacity(end - start + 1);

        for r in start..=end {
            row_start_offsets.push(logical_cells.len());
            if r < end {
                // Wrapped row: drop 1 trailing blank cell if it was wide-char wrap padding
                let mut take_len = all_rows[r].cells.len();
                if take_len > 0
                    && all_rows[r].cells[take_len - 1].is_empty_default()
                    && all_rows[r + 1]
                        .cells
                        .first()
                        .map(|c| c.flags.contains(CellFlags::WIDE_CHAR))
                        .unwrap_or(false)
                {
                    take_len -= 1;
                }
                logical_cells.extend_from_slice(&all_rows[r].cells[..take_len]);
            } else {
                let len = all_rows[r].content_len();
                logical_cells.extend_from_slice(&all_rows[r].cells[..len]);
            }
        }

        let cursor_in_logical = cursor_abs_row >= start && cursor_abs_row <= end;
        let cursor_logical_offset = if cursor_in_logical {
            let base = row_start_offsets[cursor_abs_row - start];
            if cursor_was_pending_wrap {
                // Pending wrap means the cursor sits logically right after the last cell of this row
                base + all_rows[cursor_abs_row].cells.len()
            } else {
                base + cursor_col
            }
        } else {
            usize::MAX
        };

        // Re-wrap `logical_cells` into physical rows of width `new_cols`
        let first_new_row = new_rows_all.len();
        let mut cur_cells: Vec<Cell> = Vec::with_capacity(new_cols);
        let mut cursor_placed = false;

        // Track which old physical row starts at which logical offset
        let mut next_old_idx = 0usize;

        let mut i = 0;
        while i < logical_cells.len() {
            // Skip stray orphan spacers
            if logical_cells[i].flags.contains(CellFlags::WIDE_CHAR_SPACER) {
                i += 1;
                continue;
            }

            let is_wide = logical_cells[i].flags.contains(CellFlags::WIDE_CHAR);
            let cell_width = if is_wide && new_cols >= 2 { 2 } else { 1 };

            if cur_cells.len() + cell_width > new_cols {
                cur_cells.resize(new_cols, Cell::default());
                new_rows_all.push(Row {
                    cells: cur_cells,
                    wrapped: true,
                });
                cur_cells = Vec::with_capacity(new_cols);
            }

            let cur_new_row = new_rows_all.len();
            while next_old_idx < row_start_offsets.len() && row_start_offsets[next_old_idx] <= i {
                old_to_new_row[start + next_old_idx] = cur_new_row;
                next_old_idx += 1;
            }

            if cursor_in_logical && !cursor_placed && cursor_logical_offset <= i {
                new_cursor_abs_row = cur_new_row;
                new_cursor_col = cur_cells.len();
                new_pending_wrap = false;
                cursor_placed = true;
            }

            if is_wide && new_cols >= 2 {
                let mut main_cell = logical_cells[i];
                main_cell.flags.insert(CellFlags::WIDE_CHAR);
                cur_cells.push(main_cell);

                let spacer = if i + 1 < logical_cells.len()
                    && logical_cells[i + 1]
                        .flags
                        .contains(CellFlags::WIDE_CHAR_SPACER)
                {
                    let s = logical_cells[i + 1];
                    i += 2;
                    s
                } else {
                    i += 1;
                    let mut s = Cell::blank_with_bg(main_cell.bg);
                    s.flags.insert(CellFlags::WIDE_CHAR_SPACER);
                    s
                };
                cur_cells.push(spacer);
            } else {
                let mut cell = logical_cells[i];
                if is_wide {
                    // Terminal is 1 col wide; degrade wide flag cleanly
                    cell.flags.remove(CellFlags::WIDE_CHAR);
                }
                cur_cells.push(cell);
                if is_wide
                    && i + 1 < logical_cells.len()
                    && logical_cells[i + 1]
                        .flags
                        .contains(CellFlags::WIDE_CHAR_SPACER)
                {
                    i += 2;
                } else {
                    i += 1;
                }
            }
        }

        // Map any remaining old rows in this logical line that pointed past content_len
        let last_new_row = new_rows_all.len();
        while next_old_idx < row_start_offsets.len() {
            old_to_new_row[start + next_old_idx] = last_new_row;
            next_old_idx += 1;
        }

        // Place cursor if it sat at or past the end of logical_cells (most common case: end of prompt/text)
        if cursor_in_logical && !cursor_placed {
            let extra = cursor_logical_offset.saturating_sub(logical_cells.len());
            let target_col = cur_cells.len() + extra;
            if target_col < new_cols {
                new_cursor_abs_row = last_new_row;
                new_cursor_col = target_col;
                new_pending_wrap = false;
            } else if extra == 0 && cur_cells.len() == new_cols {
                // Exact line fill -> sit on last column with pending_wrap = true
                new_cursor_abs_row = last_new_row;
                new_cursor_col = new_cols - 1;
                new_pending_wrap = true;
            } else {
                new_cursor_abs_row = last_new_row;
                new_cursor_col = new_cols - 1;
                new_pending_wrap = false;
            }
        }

        cur_cells.resize(new_cols, Cell::default());
        new_rows_all.push(Row {
            cells: cur_cells,
            wrapped: false,
        });

        // Ensure at least first_new_row was mapped when logical_cells was empty
        if logical_cells.is_empty() {
            for item in &mut old_to_new_row[start..=end] {
                *item = first_new_row;
            }
        }

        start = end + 1;
    }

    // Map any trimmed trailing rows to the last generated row
    let last_generated = new_rows_all.len().saturating_sub(1);
    for item in &mut old_to_new_row[used_len..old_total] {
        *item = last_generated;
    }

    if new_rows_all.is_empty() {
        new_rows_all.push(Row::blank(new_cols, Cell::default()));
    }

    // Partition `new_rows_all` into `scrollback` and `primary_grid` (size `new_rows`)
    let total_new = new_rows_all.len();
    let mut grid_start = total_new.saturating_sub(new_rows);
    if new_cursor_abs_row < grid_start {
        grid_start = new_cursor_abs_row;
    }

    let evicted = grid_start.saturating_sub(max_scrollback);
    let mut drain_iter = new_rows_all.into_iter();
    for _ in 0..evicted {
        let _ = drain_iter.next();
    }
    for _ in evicted..grid_start {
        if let Some(row) = drain_iter.next() {
            scrollback.push_back(row);
        }
    }
    for _ in 0..new_rows {
        if let Some(row) = drain_iter.next() {
            primary_grid.push(row);
        } else {
            primary_grid.push(Row::blank(new_cols, Cell::default()));
        }
    }

    cursor.row = (new_cursor_abs_row - grid_start).min(new_rows - 1);
    cursor.col = new_cursor_col.min(new_cols - 1);
    cursor.pending_wrap = new_pending_wrap;

    // Remap OSC 133 semantic command block rows
    let map_row = |old_r: usize| -> usize {
        let clamped = old_r.min(old_to_new_row.len().saturating_sub(1));
        old_to_new_row[clamped].saturating_sub(evicted)
    };
    for block in command_blocks.iter_mut() {
        block.prompt_row = map_row(block.prompt_row);
        block.command_row = map_row(block.command_row);
        if let Some(ref mut r) = block.output_start_row {
            *r = map_row(*r);
        }
        if let Some(ref mut r) = block.end_row {
            *r = map_row(*r);
        }
    }
}
