use unicode_width::UnicodeWidthChar;
use vte::{Params, Perform};

use super::cell::{Cell, CellFlags, Color, CursorShape, Rgb, UnderlineStyle};
use super::{
    CommandBlock, MouseMode, SavedState, Terminal, MAX_COMMAND_BLOCKS, MAX_KITTY_STACK,
    MAX_OSC52_BASE64_BYTES,
};

impl Terminal {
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
                4 => {
                    let sub = param.get(1).copied().unwrap_or(1);
                    let style = match sub {
                        0 => UnderlineStyle::None,
                        1 => UnderlineStyle::Single,
                        2 => UnderlineStyle::Double,
                        3 => UnderlineStyle::Curly,
                        4 => UnderlineStyle::Dotted,
                        5 => UnderlineStyle::Dashed,
                        _ => UnderlineStyle::Single,
                    };
                    self.flags.set_underline_style(style);
                }
                7 => self.flags.insert(CellFlags::INVERSE),
                8 => self.flags.insert(CellFlags::HIDDEN),
                9 => self.flags.insert(CellFlags::STRIKETHROUGH),
                21 => self.flags.set_underline_style(UnderlineStyle::Double),
                22 => {
                    self.flags.remove(CellFlags::BOLD);
                    self.flags.remove(CellFlags::DIM);
                }
                23 => self.flags.remove(CellFlags::ITALIC),
                24 => self.flags.set_underline_style(UnderlineStyle::None),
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
                58 => {
                    if let Some(c) = Self::parse_extended_color(param, &mut iter) {
                        self.underline_color = Some(c);
                    }
                }
                59 => self.underline_color = None,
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
        self.underline_color = None;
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

        // Attach ZWJ-joined emoji or zero-width combining marks / variation selectors to previous cell
        if self.zwj_pending {
            self.zwj_pending = false;
            if let Some(prev_col) = self.prev_grapheme_col() {
                self.append_grapheme_to_cell(self.cursor.row, prev_col, c);
                return;
            }
        }
        if width == 0
            || matches!(
                c,
                '\u{200D}' | '\u{FE0E}' | '\u{FE0F}' | '\u{1F3FB}'..='\u{1F3FF}'
            )
        {
            if let Some(prev_col) = self.prev_grapheme_col() {
                self.append_grapheme_to_cell(self.cursor.row, prev_col, c);
                if c == '\u{200D}' {
                    self.zwj_pending = true;
                }
            }
            return;
        }

        if self.cursor.pending_wrap {
            if self.modes.auto_wrap {
                self.grid[self.cursor.row].wrapped = true;
                self.cursor.col = 0;
                self.line_feed();
            }
            self.cursor.pending_wrap = false;
        }

        if width == 2 && self.cursor.col + 1 >= self.cols {
            if self.modes.auto_wrap {
                self.grid[self.cursor.row].cells[self.cursor.col] = self.blank_cell();
                self.grid[self.cursor.row].wrapped = true;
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

        self.grid[self.cursor.row].cells[self.cursor.col] = Cell {
            ch: c,
            fg: self.fg,
            bg: self.bg,
            underline_color: self.underline_color,
            flags,
            link_id: self.active_link_id,
            extra_id: 0,
        };

        if width == 2 && self.cursor.col + 1 < self.cols {
            let mut spacer_flags = self.flags;
            spacer_flags.insert(CellFlags::WIDE_CHAR_SPACER);
            self.grid[self.cursor.row].cells[self.cursor.col + 1] = Cell {
                ch: ' ',
                fg: self.fg,
                bg: self.bg,
                underline_color: self.underline_color,
                flags: spacer_flags,
                link_id: self.active_link_id,
                extra_id: 0,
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
                    underline_color: self.underline_color,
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
                    self.underline_color = saved.underline_color;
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

        // DECSCUSR: CSI Ps SP q — Set Cursor Style (shape + blink)
        if intermediates == b" " && action == 'q' {
            let ps = Self::param_raw(params, 0, 0);
            match ps {
                0 => {
                    self.cursor.shape = self.default_cursor_shape;
                    self.cursor.blink = self.default_cursor_blink;
                }
                1 => {
                    self.cursor.shape = CursorShape::Block;
                    self.cursor.blink = true;
                }
                2 => {
                    self.cursor.shape = CursorShape::Block;
                    self.cursor.blink = false;
                }
                3 => {
                    self.cursor.shape = CursorShape::Underline;
                    self.cursor.blink = true;
                }
                4 => {
                    self.cursor.shape = CursorShape::Underline;
                    self.cursor.blink = false;
                }
                5 => {
                    self.cursor.shape = CursorShape::Bar;
                    self.cursor.blink = true;
                }
                6 => {
                    self.cursor.shape = CursorShape::Bar;
                    self.cursor.blink = false;
                }
                _ => {}
            }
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
                        12 => self.cursor.blink = enable,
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
                            self.grid[self.cursor.row].cells[col] = blank;
                        }
                        self.grid[self.cursor.row].wrapped = false;
                        for row in (self.cursor.row + 1)..self.rows {
                            self.grid[row].clear(blank);
                        }
                    }
                    1 => {
                        for row in 0..self.cursor.row {
                            self.grid[row].clear(blank);
                        }
                        for col in 0..=self.cursor.col {
                            self.grid[self.cursor.row].cells[col] = blank;
                        }
                    }
                    2 => {
                        for row in &mut self.grid {
                            row.clear(blank);
                        }
                    }
                    3 => {
                        for row in &mut self.grid {
                            row.clear(blank);
                        }
                        self.scrollback.clear();
                        self.graphics.clear();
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
                            self.grid[row].cells[col] = blank;
                        }
                        self.grid[row].wrapped = false;
                    }
                    1 => {
                        for col in 0..=self.cursor.col {
                            self.grid[row].cells[col] = blank;
                        }
                    }
                    2 => {
                        self.grid[row].clear(blank);
                    }
                    _ => {}
                }
            }
            'X' => {
                let n = Self::param_or(params, 0, 1);
                let blank = self.blank_cell();
                let end = (self.cursor.col + n).min(self.cols);
                for col in self.cursor.col..end {
                    self.grid[self.cursor.row].cells[col] = blank;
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
                let row = &mut self.grid[self.cursor.row].cells;
                for _ in 0..n {
                    row.pop();
                    row.insert(self.cursor.col, blank);
                }
            }
            'P' => {
                let n = Self::param_or(params, 0, 1).min(self.cols - self.cursor.col);
                let blank = self.blank_cell();
                let row = &mut self.grid[self.cursor.row].cells;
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
                    underline_color: self.underline_color,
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
                            // Real shells (bash/zsh/fish) echo CRLF on Enter before preexec emits OSC 133;C
                            // at col 0 of the next line; inline emitters send OSC 133;C before CRLF.
                            let out_row = if abs_row > block.command_row && col == 0 {
                                abs_row
                            } else {
                                abs_row + 1
                            };
                            block.output_start_row = Some(out_row);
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
                        self.completed_commands = self.completed_commands.wrapping_add(1);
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

/// Minimal, dependency-free standard Base64 decoder for OSC 52 and Kitty Graphics payloads.
pub(super) fn decode_base64(input: &[u8]) -> Option<Vec<u8>> {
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

pub(super) fn find_url_at_col(line: &str, col: usize) -> Option<String> {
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
                    || matches!(
                        ch,
                        '"' | '\'' | '<' | '>' | '[' | ']' | '{' | '}' | '(' | ')'
                    )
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
