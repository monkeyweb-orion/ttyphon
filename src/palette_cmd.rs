use crate::config::THEME_PRESETS;
use crate::i18n::Strings;
use crate::workspace::Rect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteAction {
    NewTab,
    SplitHorizontal,
    SplitVertical,
    ClosePane,
    TogglePaneZoom,
    EqualizeSplits,
    RenameTab,
    Copy,
    Paste,
    CopyLastCommand,
    ToggleSearch,
    JumpPrevPrompt,
    JumpNextPrompt,
    ClearScreen,
    ResetTerminal,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    ToggleMenuBar,
    ToggleIpc,
    CopyMcpConfig,
    CopyShellIntegration,
    OpenPreferences,
    ApplyTheme(usize),
    Quit,
}

#[derive(Debug, Clone)]
pub struct PaletteItem {
    pub label: String,
    pub shortcut: &'static str,
    pub keywords: &'static str,
    pub action: PaletteAction,
}

#[derive(Debug, Clone)]
pub struct PaletteRowView {
    pub label: String,
    pub shortcut: &'static str,
    pub action: PaletteAction,
    pub rect: Rect,
    pub selected: bool,
    pub hovered: bool,
}

#[derive(Debug, Clone)]
pub struct CommandPaletteRenderData {
    pub rect: Rect,
    pub title: &'static str,
    pub query: String,
    pub input_rect: Rect,
    pub rows: Vec<PaletteRowView>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteOutcome {
    Redraw,
    Trigger(PaletteAction),
    Close,
}

/// Interactive searchable Command Palette (`Ctrl+Shift+P`).
#[derive(Debug, Default)]
pub struct CommandPaletteState {
    pub open: bool,
    pub query: String,
    pub selected_idx: usize,
    pub hovered_idx: Option<usize>,
}

impl CommandPaletteState {
    pub fn open(&mut self) {
        self.open = true;
        self.query.clear();
        self.selected_idx = 0;
        self.hovered_idx = None;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.selected_idx = 0;
        self.hovered_idx = None;
    }

    pub fn filtered_items(&self, s: &'static Strings) -> Vec<PaletteItem> {
        let mut all = all_palette_items(s);
        let q = self.query.trim().to_lowercase();
        if q.is_empty() {
            return all;
        }
        let mut scored: Vec<(i32, PaletteItem)> = all
            .drain(..)
            .filter_map(|item| {
                let score = fuzzy_score(&q, &item.label, item.keywords)?;
                Some((score, item))
            })
            .collect();
        scored.sort_by_key(|b| std::cmp::Reverse(b.0));
        scored.into_iter().map(|(_, item)| item).collect()
    }

    pub fn move_selection(&mut self, s: &'static Strings, delta: isize) {
        let count = self.filtered_items(s).len();
        if count == 0 {
            self.selected_idx = 0;
            return;
        }
        let n = count as isize;
        self.selected_idx = ((self.selected_idx as isize + delta).rem_euclid(n)) as usize;
    }

    pub fn push_query(&mut self, text: &str) {
        let filtered: String = text.chars().filter(|c| !c.is_control()).collect();
        if !filtered.is_empty() {
            self.query.push_str(&filtered);
            self.selected_idx = 0;
        }
    }

    pub fn pop_query(&mut self) {
        self.query.pop();
        self.selected_idx = 0;
    }

    pub fn activate_selected(&mut self, s: &'static Strings) -> Option<PaletteAction> {
        let items = self.filtered_items(s);
        let action = items.get(self.selected_idx).map(|i| i.action);
        self.close();
        action
    }

    #[allow(clippy::too_many_arguments)]
    pub fn compute_render_data(
        &self,
        s: &'static Strings,
        win_w: u32,
        win_h: u32,
        cell_w: u32,
        cell_h: u32,
    ) -> CommandPaletteRenderData {
        let items = self.filtered_items(s);
        let max_visible = 10usize;
        let visible_count = items.len().min(max_visible);
        let row_h = cell_h + 10;
        let input_h = cell_h + 14;
        let header_h = cell_h + 10;
        let desired_w = (cell_w * 64 + 28).max(420);
        let panel_w = desired_w.min(win_w.saturating_sub(24).max(260));
        let panel_h = (header_h + input_h + (visible_count.max(1) as u32) * row_h + 16)
            .min(win_h.saturating_sub(40).max(120));

        let x0 = win_w.saturating_sub(panel_w) / 2;
        let y0 = (win_h / 9).clamp(24, 96).min(win_h.saturating_sub(panel_h));
        let rect = Rect::new(x0, y0, panel_w, panel_h);
        let input_rect = Rect::new(x0 + 10, y0 + header_h, panel_w.saturating_sub(20), input_h);

        let sel = self.selected_idx.min(items.len().saturating_sub(1));
        let scroll_start = if sel >= max_visible {
            sel + 1 - max_visible
        } else {
            0
        };

        let mut rows = Vec::with_capacity(visible_count);
        let mut cy = input_rect.y + input_rect.h + 6;
        let max_bottom = y0 + panel_h.saturating_sub(6);

        for (offset, item) in items
            .into_iter()
            .skip(scroll_start)
            .take(max_visible)
            .enumerate()
        {
            if cy + row_h > max_bottom {
                break;
            }
            let idx = scroll_start + offset;
            rows.push(PaletteRowView {
                label: item.label,
                shortcut: item.shortcut,
                action: item.action,
                rect: Rect::new(x0 + 8, cy, panel_w.saturating_sub(16), row_h),
                selected: idx == sel,
                hovered: self.hovered_idx == Some(idx),
            });
            cy += row_h;
        }

        CommandPaletteRenderData {
            rect,
            title: s.palette_title,
            query: self.query.clone(),
            input_rect,
            rows,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn on_cursor_move(
        &mut self,
        s: &'static Strings,
        px: f64,
        py: f64,
        win_w: u32,
        win_h: u32,
        cell_w: u32,
        cell_h: u32,
    ) -> bool {
        let data = self.compute_render_data(s, win_w, win_h, cell_w, cell_h);
        let prev = self.hovered_idx;
        let items = self.filtered_items(s);
        let sel = self.selected_idx.min(items.len().saturating_sub(1));
        let scroll_start = sel.saturating_sub(9);
        self.hovered_idx = data
            .rows
            .iter()
            .enumerate()
            .find(|(_, r)| r.rect.contains(px, py))
            .map(|(i, _)| scroll_start + i);
        prev != self.hovered_idx
    }

    #[allow(clippy::too_many_arguments)]
    pub fn on_left_click(
        &mut self,
        s: &'static Strings,
        px: f64,
        py: f64,
        win_w: u32,
        win_h: u32,
        cell_w: u32,
        cell_h: u32,
    ) -> PaletteOutcome {
        let data = self.compute_render_data(s, win_w, win_h, cell_w, cell_h);
        if !data.rect.contains(px, py) {
            self.close();
            return PaletteOutcome::Close;
        }
        for row in &data.rows {
            if row.rect.contains(px, py) {
                let action = row.action;
                self.close();
                return PaletteOutcome::Trigger(action);
            }
        }
        PaletteOutcome::Redraw
    }
}

fn all_palette_items(s: &'static Strings) -> Vec<PaletteItem> {
    let mut items = vec![
        PaletteItem {
            label: s.act_new_tab.to_string(),
            shortcut: "Ctrl+Shift+T",
            keywords: "tab new open",
            action: PaletteAction::NewTab,
        },
        PaletteItem {
            label: s.act_split_h.to_string(),
            shortcut: "Ctrl+Shift+D",
            keywords: "split horizontal pane right",
            action: PaletteAction::SplitHorizontal,
        },
        PaletteItem {
            label: s.act_split_v.to_string(),
            shortcut: "Ctrl+Shift+E",
            keywords: "split vertical pane down",
            action: PaletteAction::SplitVertical,
        },
        PaletteItem {
            label: s.act_toggle_pane_zoom.to_string(),
            shortcut: "Ctrl+Shift+Z",
            keywords: "zoom maximize restore pane",
            action: PaletteAction::TogglePaneZoom,
        },
        PaletteItem {
            label: s.act_equalize_splits.to_string(),
            shortcut: "Ctrl+Alt+0",
            keywords: "equalize balance splits reset",
            action: PaletteAction::EqualizeSplits,
        },
        PaletteItem {
            label: s.act_rename_tab.to_string(),
            shortcut: "Ctrl+Shift+R",
            keywords: "rename tab title",
            action: PaletteAction::RenameTab,
        },
        PaletteItem {
            label: s.act_close_pane.to_string(),
            shortcut: "Ctrl+Shift+W",
            keywords: "close pane tab",
            action: PaletteAction::ClosePane,
        },
        PaletteItem {
            label: s.act_search_scrollback.to_string(),
            shortcut: "Ctrl+Shift+F",
            keywords: "search find scrollback",
            action: PaletteAction::ToggleSearch,
        },
        PaletteItem {
            label: s.act_copy.to_string(),
            shortcut: "Ctrl+Shift+C",
            keywords: "copy clipboard",
            action: PaletteAction::Copy,
        },
        PaletteItem {
            label: s.act_paste.to_string(),
            shortcut: "Ctrl+Shift+V",
            keywords: "paste clipboard",
            action: PaletteAction::Paste,
        },
        PaletteItem {
            label: s.act_copy_last_cmd.to_string(),
            shortcut: "Ctrl+Shift+G",
            keywords: "copy last command output osc133 ai",
            action: PaletteAction::CopyLastCommand,
        },
        PaletteItem {
            label: s.act_prev_prompt.to_string(),
            shortcut: "Ctrl+Shift+PgUp",
            keywords: "jump previous prompt osc133",
            action: PaletteAction::JumpPrevPrompt,
        },
        PaletteItem {
            label: s.act_next_prompt.to_string(),
            shortcut: "Ctrl+Shift+PgDn",
            keywords: "jump next prompt osc133",
            action: PaletteAction::JumpNextPrompt,
        },
        PaletteItem {
            label: s.act_preferences.to_string(),
            shortcut: "Ctrl+,",
            keywords: "preferences settings config toml",
            action: PaletteAction::OpenPreferences,
        },
        PaletteItem {
            label: s.act_zoom_in.to_string(),
            shortcut: "Ctrl++",
            keywords: "font zoom in larger",
            action: PaletteAction::ZoomIn,
        },
        PaletteItem {
            label: s.act_zoom_out.to_string(),
            shortcut: "Ctrl+-",
            keywords: "font zoom out smaller",
            action: PaletteAction::ZoomOut,
        },
        PaletteItem {
            label: s.act_zoom_reset.to_string(),
            shortcut: "Ctrl+0",
            keywords: "font zoom reset default",
            action: PaletteAction::ZoomReset,
        },
        PaletteItem {
            label: s.act_toggle_menu_bar.to_string(),
            shortcut: "",
            keywords: "menu bar show hide toggle",
            action: PaletteAction::ToggleMenuBar,
        },
        PaletteItem {
            label: s.act_clear_screen.to_string(),
            shortcut: "",
            keywords: "clear screen",
            action: PaletteAction::ClearScreen,
        },
        PaletteItem {
            label: s.act_reset_terminal.to_string(),
            shortcut: "",
            keywords: "reset terminal ris",
            action: PaletteAction::ResetTerminal,
        },
        PaletteItem {
            label: s.act_toggle_ipc.to_string(),
            shortcut: "",
            keywords: "ipc mcp server ai socket",
            action: PaletteAction::ToggleIpc,
        },
        PaletteItem {
            label: s.act_copy_mcp_config.to_string(),
            shortcut: "",
            keywords: "copy mcp json config ai claude cursor gemini zed",
            action: PaletteAction::CopyMcpConfig,
        },
        PaletteItem {
            label: s.act_copy_shell_integration.to_string(),
            shortcut: "",
            keywords: "copy shell integration osc133 bash zsh fish",
            action: PaletteAction::CopyShellIntegration,
        },
        PaletteItem {
            label: s.act_quit.to_string(),
            shortcut: "",
            keywords: "quit exit close",
            action: PaletteAction::Quit,
        },
    ];

    for (idx, preset) in THEME_PRESETS.iter().enumerate() {
        items.push(PaletteItem {
            label: format!("{}: {}", s.pref_theme, preset.name),
            shortcut: "",
            keywords: "theme color preset palette",
            action: PaletteAction::ApplyTheme(idx),
        });
    }

    items
}

/// Simple deterministic fuzzy + substring scorer (higher is better).
fn fuzzy_score(query: &str, label: &str, keywords: &str) -> Option<i32> {
    let label_l = label.to_lowercase();
    let hay = format!("{label_l} {keywords}");

    if label_l.starts_with(query) {
        return Some(1000 - label_l.len() as i32);
    }
    if let Some(pos) = label_l.find(query) {
        return Some(700 - pos as i32 * 4);
    }
    if let Some(pos) = hay.find(query) {
        return Some(450 - pos as i32);
    }

    // Subsequence fuzzy match across label + keywords
    let mut hay_chars = hay.chars();
    let mut score = 100i32;
    for qc in query.chars() {
        let mut found = false;
        let mut skipped = 0i32;
        for hc in hay_chars.by_ref() {
            if hc == qc {
                found = true;
                break;
            }
            skipped += 1;
        }
        if !found {
            return None;
        }
        score += 10 - skipped.min(8);
    }
    Some(score)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Locale;

    #[test]
    fn filters_and_ranks_command_palette_entries() {
        let s = Locale::EnUs.strings();
        let mut pal = CommandPaletteState::default();
        pal.open();
        let all_count = pal.filtered_items(s).len();
        assert!(all_count >= 25);

        pal.push_query("dracula");
        let theme_hits = pal.filtered_items(s);
        assert_eq!(theme_hits.len(), 1);
        assert!(matches!(theme_hits[0].action, PaletteAction::ApplyTheme(_)));

        pal.close();
        pal.open();
        pal.push_query("zoom");
        let zoom_hits = pal.filtered_items(s);
        assert!(zoom_hits
            .iter()
            .any(|i| i.action == PaletteAction::TogglePaneZoom));
        assert!(zoom_hits.iter().any(|i| i.action == PaletteAction::ZoomIn));
    }
}
