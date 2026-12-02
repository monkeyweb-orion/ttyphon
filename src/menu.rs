use crate::i18n::Strings;
use crate::workspace::Rect;

pub const MENU_CATEGORY_COUNT: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    NewTab,
    SplitHorizontal,
    SplitVertical,
    ClosePane,
    Quit,
    Copy,
    Paste,
    CopyLastCommand,
    ToggleSearch,
    ClearScreen,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    TogglePaneZoom,
    EqualizeSplits,
    OpenCommandPalette,
    RenameTab,
    ToggleMenuBar,
    ResetTerminal,
    ToggleIpc,
    OpenPreferences,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuEntry {
    Item {
        label: &'static str,
        shortcut: &'static str,
        action: MenuAction,
    },
    Separator,
}

fn category_titles(s: &'static Strings) -> [&'static str; MENU_CATEGORY_COUNT] {
    [s.menu_file, s.menu_edit, s.menu_view, s.menu_terminal]
}

fn category_entries(idx: usize, s: &'static Strings) -> Vec<MenuEntry> {
    match idx {
        0 => vec![
            MenuEntry::Item {
                label: s.act_new_tab,
                shortcut: "Ctrl+Shift+T",
                action: MenuAction::NewTab,
            },
            MenuEntry::Item {
                label: s.act_split_h,
                shortcut: "Ctrl+Shift+D",
                action: MenuAction::SplitHorizontal,
            },
            MenuEntry::Item {
                label: s.act_split_v,
                shortcut: "Ctrl+Shift+E",
                action: MenuAction::SplitVertical,
            },
            MenuEntry::Separator,
            MenuEntry::Item {
                label: s.act_close_pane,
                shortcut: "Ctrl+Shift+W",
                action: MenuAction::ClosePane,
            },
            MenuEntry::Item {
                label: s.act_quit,
                shortcut: "",
                action: MenuAction::Quit,
            },
        ],
        1 => vec![
            MenuEntry::Item {
                label: s.act_copy,
                shortcut: "Ctrl+Shift+C",
                action: MenuAction::Copy,
            },
            MenuEntry::Item {
                label: s.act_paste,
                shortcut: "Ctrl+Shift+V",
                action: MenuAction::Paste,
            },
            MenuEntry::Item {
                label: s.act_copy_last_cmd,
                shortcut: "Ctrl+Shift+G",
                action: MenuAction::CopyLastCommand,
            },
            MenuEntry::Separator,
            MenuEntry::Item {
                label: s.act_search_scrollback,
                shortcut: "Ctrl+Shift+F",
                action: MenuAction::ToggleSearch,
            },
            MenuEntry::Item {
                label: s.act_clear_screen,
                shortcut: "",
                action: MenuAction::ClearScreen,
            },
            MenuEntry::Separator,
            MenuEntry::Item {
                label: s.act_preferences,
                shortcut: "Ctrl+,",
                action: MenuAction::OpenPreferences,
            },
        ],
        2 => vec![
            MenuEntry::Item {
                label: s.act_zoom_in,
                shortcut: "Ctrl++",
                action: MenuAction::ZoomIn,
            },
            MenuEntry::Item {
                label: s.act_zoom_out,
                shortcut: "Ctrl+-",
                action: MenuAction::ZoomOut,
            },
            MenuEntry::Item {
                label: s.act_zoom_reset,
                shortcut: "Ctrl+0",
                action: MenuAction::ZoomReset,
            },
            MenuEntry::Separator,
            MenuEntry::Item {
                label: s.act_toggle_pane_zoom,
                shortcut: "Ctrl+Shift+Z",
                action: MenuAction::TogglePaneZoom,
            },
            MenuEntry::Item {
                label: s.act_equalize_splits,
                shortcut: "Ctrl+Alt+0",
                action: MenuAction::EqualizeSplits,
            },
            MenuEntry::Item {
                label: s.act_rename_tab,
                shortcut: "Ctrl+Shift+R",
                action: MenuAction::RenameTab,
            },
            MenuEntry::Item {
                label: s.act_command_palette,
                shortcut: "Ctrl+Shift+P",
                action: MenuAction::OpenCommandPalette,
            },
            MenuEntry::Separator,
            MenuEntry::Item {
                label: s.act_hide_menu_bar,
                shortcut: "",
                action: MenuAction::ToggleMenuBar,
            },
        ],
        3 => vec![
            MenuEntry::Item {
                label: s.act_reset_terminal,
                shortcut: "",
                action: MenuAction::ResetTerminal,
            },
            MenuEntry::Item {
                label: s.act_toggle_ipc,
                shortcut: "",
                action: MenuAction::ToggleIpc,
            },
        ],
        _ => Vec::new(),
    }
}

fn context_entries(s: &'static Strings) -> Vec<MenuEntry> {
    vec![
        MenuEntry::Item {
            label: s.act_copy,
            shortcut: "Ctrl+Shift+C",
            action: MenuAction::Copy,
        },
        MenuEntry::Item {
            label: s.act_paste,
            shortcut: "Ctrl+Shift+V",
            action: MenuAction::Paste,
        },
        MenuEntry::Item {
            label: s.act_copy_last_cmd,
            shortcut: "Ctrl+Shift+G",
            action: MenuAction::CopyLastCommand,
        },
        MenuEntry::Separator,
        MenuEntry::Item {
            label: s.act_new_tab,
            shortcut: "Ctrl+Shift+T",
            action: MenuAction::NewTab,
        },
        MenuEntry::Item {
            label: s.act_split_h,
            shortcut: "Ctrl+Shift+D",
            action: MenuAction::SplitHorizontal,
        },
        MenuEntry::Item {
            label: s.act_split_v,
            shortcut: "Ctrl+Shift+E",
            action: MenuAction::SplitVertical,
        },
        MenuEntry::Item {
            label: s.act_toggle_pane_zoom,
            shortcut: "Ctrl+Shift+Z",
            action: MenuAction::TogglePaneZoom,
        },
        MenuEntry::Item {
            label: s.act_equalize_splits,
            shortcut: "Ctrl+Alt+0",
            action: MenuAction::EqualizeSplits,
        },
        MenuEntry::Separator,
        MenuEntry::Item {
            label: s.act_search_short,
            shortcut: "Ctrl+Shift+F",
            action: MenuAction::ToggleSearch,
        },
        MenuEntry::Item {
            label: s.act_zoom_in,
            shortcut: "Ctrl++",
            action: MenuAction::ZoomIn,
        },
        MenuEntry::Item {
            label: s.act_zoom_out,
            shortcut: "Ctrl+-",
            action: MenuAction::ZoomOut,
        },
        MenuEntry::Separator,
        MenuEntry::Item {
            label: s.act_toggle_menu_bar,
            shortcut: "",
            action: MenuAction::ToggleMenuBar,
        },
        MenuEntry::Item {
            label: s.act_preferences,
            shortcut: "Ctrl+,",
            action: MenuAction::OpenPreferences,
        },
    ]
}

#[derive(Debug, Clone)]
pub struct MenuBarButton {
    pub index: usize,
    pub title: &'static str,
    pub rect: Rect,
    pub hovered: bool,
    pub open: bool,
}

#[derive(Debug, Clone)]
pub struct PopupRowLayout {
    pub entry: MenuEntry,
    pub rect: Rect,
    pub hovered: bool,
}

#[derive(Debug, Clone)]
pub struct PopupLayout {
    pub rect: Rect,
    pub rows: Vec<PopupRowLayout>,
}

#[derive(Debug, Clone)]
pub struct MenuRenderData {
    pub bar_height: u32,
    pub bar_buttons: Vec<MenuBarButton>,
    pub popup: Option<PopupLayout>,
    pub ipc_enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuClickResult {
    Ignored,
    Consumed,
    Trigger(MenuAction),
}

/// Independent self-drawn menu state for ttyphon (top menu bar + right-click context menu).
#[derive(Debug, Clone)]
pub struct MenuState {
    pub show_bar: bool,
    pub hovered_bar_idx: Option<usize>,
    pub open_bar_idx: Option<usize>,
    pub context_pos: Option<(f64, f64)>,
    pub hovered_popup_idx: Option<usize>,
}

impl MenuState {
    pub fn new(show_bar: bool) -> Self {
        Self {
            show_bar,
            hovered_bar_idx: None,
            open_bar_idx: None,
            context_pos: None,
            hovered_popup_idx: None,
        }
    }

    pub fn bar_height(&self, cell_h: u32) -> u32 {
        if self.show_bar {
            cell_h + 10
        } else {
            0
        }
    }

    pub fn is_popup_open(&self) -> bool {
        self.open_bar_idx.is_some() || self.context_pos.is_some()
    }

    pub fn close_popups(&mut self) {
        self.open_bar_idx = None;
        self.context_pos = None;
        self.hovered_popup_idx = None;
    }

    pub fn open_context_menu(&mut self, x: f64, y: f64) {
        self.open_bar_idx = None;
        self.context_pos = Some((x, y));
        self.hovered_popup_idx = None;
    }

    fn active_popup_entries(&self, strings: &'static Strings) -> Option<Vec<MenuEntry>> {
        if let Some(idx) = self.open_bar_idx {
            let entries = category_entries(idx, strings);
            if entries.is_empty() {
                None
            } else {
                Some(entries)
            }
        } else if self.context_pos.is_some() {
            Some(context_entries(strings))
        } else {
            None
        }
    }

    pub fn compute_render_data(
        &self,
        strings: &'static Strings,
        win_w: u32,
        win_h: u32,
        cell_w: u32,
        cell_h: u32,
        ipc_enabled: bool,
    ) -> MenuRenderData {
        let bar_h = self.bar_height(cell_h);
        let mut bar_buttons = Vec::new();

        if self.show_bar {
            let mut x = 6u32;
            for (i, title) in category_titles(strings).into_iter().enumerate() {
                let text_w = title.chars().count() as u32 * cell_w;
                let w = text_w + 18;
                bar_buttons.push(MenuBarButton {
                    index: i,
                    title,
                    rect: Rect::new(x, 2, w, bar_h.saturating_sub(4)),
                    hovered: self.hovered_bar_idx == Some(i),
                    open: self.open_bar_idx == Some(i),
                });
                x += w + 4;
            }
        }

        let popup =
            self.compute_popup_layout(strings, &bar_buttons, bar_h, win_w, win_h, cell_w, cell_h);

        MenuRenderData {
            bar_height: bar_h,
            bar_buttons,
            popup,
            ipc_enabled,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn compute_popup_layout(
        &self,
        strings: &'static Strings,
        bar_buttons: &[MenuBarButton],
        bar_h: u32,
        win_w: u32,
        win_h: u32,
        cell_w: u32,
        cell_h: u32,
    ) -> Option<PopupLayout> {
        let entries = self.active_popup_entries(strings)?;

        let (raw_x, raw_y) = if let Some(idx) = self.open_bar_idx {
            let btn_x = bar_buttons.get(idx).map(|b| b.rect.x).unwrap_or(6);
            (btn_x as i32, bar_h as i32)
        } else if let Some((cx, cy)) = self.context_pos {
            (cx.round() as i32, cy.round() as i32)
        } else {
            return None;
        };

        let item_h = cell_h + 8;
        let sep_h = 9u32;
        let pad_v = 5u32;
        let pad_h = 12u32;

        let mut max_chars = 16usize;
        let mut total_h = pad_v * 2;
        for entry in &entries {
            match entry {
                MenuEntry::Item {
                    label, shortcut, ..
                } => {
                    let needed = label.chars().count()
                        + if shortcut.is_empty() {
                            0
                        } else {
                            3 + shortcut.chars().count()
                        };
                    max_chars = max_chars.max(needed);
                    total_h += item_h;
                }
                MenuEntry::Separator => {
                    total_h += sep_h;
                }
            }
        }

        let popup_w = (max_chars as u32 * cell_w + pad_h * 2).min(win_w.saturating_sub(8).max(80));
        let popup_h = total_h.min(win_h.saturating_sub(8).max(40));

        let max_x = win_w.saturating_sub(popup_w + 4) as i32;
        let max_y = win_h.saturating_sub(popup_h + 4) as i32;
        let px = raw_x.clamp(4, max_x.max(4)) as u32;
        let py = raw_y.clamp(4, max_y.max(4)) as u32;

        let mut rows = Vec::with_capacity(entries.len());
        let mut cy = py + pad_v;
        for (i, &entry) in entries.iter().enumerate() {
            let rh = match entry {
                MenuEntry::Item { .. } => item_h,
                MenuEntry::Separator => sep_h,
            };
            rows.push(PopupRowLayout {
                entry,
                rect: Rect::new(px + 3, cy, popup_w.saturating_sub(6), rh),
                hovered: self.hovered_popup_idx == Some(i)
                    && matches!(entry, MenuEntry::Item { .. }),
            });
            cy += rh;
        }

        Some(PopupLayout {
            rect: Rect::new(px, py, popup_w, popup_h),
            rows,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn on_cursor_move(
        &mut self,
        strings: &'static Strings,
        px: f64,
        py: f64,
        win_w: u32,
        win_h: u32,
        cell_w: u32,
        cell_h: u32,
    ) -> bool {
        let prev = (
            self.hovered_bar_idx,
            self.open_bar_idx,
            self.hovered_popup_idx,
        );
        let data = self.compute_render_data(strings, win_w, win_h, cell_w, cell_h, false);

        self.hovered_bar_idx = data
            .bar_buttons
            .iter()
            .find(|b| b.rect.contains(px, py))
            .map(|b| b.index);

        if self.open_bar_idx.is_some() {
            if let Some(idx) = self.hovered_bar_idx {
                if self.open_bar_idx != Some(idx) {
                    self.open_bar_idx = Some(idx);
                    self.hovered_popup_idx = None;
                }
            }
        }

        if let Some(ref popup) = data.popup {
            self.hovered_popup_idx = popup
                .rows
                .iter()
                .enumerate()
                .find(|(_, r)| matches!(r.entry, MenuEntry::Item { .. }) && r.rect.contains(px, py))
                .map(|(i, _)| i);
        } else {
            self.hovered_popup_idx = None;
        }

        prev != (
            self.hovered_bar_idx,
            self.open_bar_idx,
            self.hovered_popup_idx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn on_left_click(
        &mut self,
        strings: &'static Strings,
        px: f64,
        py: f64,
        win_w: u32,
        win_h: u32,
        cell_w: u32,
        cell_h: u32,
    ) -> MenuClickResult {
        let data = self.compute_render_data(strings, win_w, win_h, cell_w, cell_h, false);

        if let Some(ref popup) = data.popup {
            for row in &popup.rows {
                if let MenuEntry::Item { action, .. } = row.entry {
                    if row.rect.contains(px, py) {
                        self.close_popups();
                        return MenuClickResult::Trigger(action);
                    }
                }
            }
            if popup.rect.contains(px, py) {
                return MenuClickResult::Consumed;
            }
        }

        if data.bar_height > 0 && py < data.bar_height as f64 {
            if let Some(btn) = data.bar_buttons.iter().find(|b| b.rect.contains(px, py)) {
                self.context_pos = None;
                self.hovered_popup_idx = None;
                if self.open_bar_idx == Some(btn.index) {
                    self.open_bar_idx = None;
                } else {
                    self.open_bar_idx = Some(btn.index);
                }
                return MenuClickResult::Consumed;
            }
            self.close_popups();
            return MenuClickResult::Consumed;
        }

        if self.is_popup_open() {
            self.close_popups();
            return MenuClickResult::Consumed;
        }

        MenuClickResult::Ignored
    }

    pub fn move_selection(&mut self, strings: &'static Strings, delta: isize) {
        let Some(entries) = self.active_popup_entries(strings) else {
            return;
        };
        let selectable: Vec<usize> = entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| matches!(e, MenuEntry::Item { .. }).then_some(i))
            .collect();
        if selectable.is_empty() {
            return;
        }
        let next = match self.hovered_popup_idx {
            Some(cur) => {
                let pos = selectable.iter().position(|&x| x == cur).unwrap_or(0) as isize;
                let n = selectable.len() as isize;
                selectable[((pos + delta).rem_euclid(n)) as usize]
            }
            None => {
                if delta >= 0 {
                    selectable[0]
                } else {
                    *selectable.last().unwrap()
                }
            }
        };
        self.hovered_popup_idx = Some(next);
    }

    pub fn activate_selected(&mut self, strings: &'static Strings) -> Option<MenuAction> {
        let entries = self.active_popup_entries(strings)?;
        let idx = self.hovered_popup_idx?;
        if let Some(MenuEntry::Item { action, .. }) = entries.get(idx) {
            let act = *action;
            self.close_popups();
            Some(act)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Locale;

    #[test]
    fn context_menu_clamps_inside_window_bounds() {
        let s = Locale::PtBr.strings();
        let mut menu = MenuState::new(true);
        menu.open_context_menu(950.0, 590.0);
        let data = menu.compute_render_data(s, 960, 600, 8, 15, false);
        let popup = data.popup.expect("context popup");
        assert!(popup.rect.x + popup.rect.w <= 960);
        assert!(popup.rect.y + popup.rect.h <= 600);
    }

    #[test]
    fn dropdown_click_and_keyboard_navigation() {
        let s = Locale::EnUs.strings();
        let mut menu = MenuState::new(true);
        let res = menu.on_left_click(s, 20.0, 10.0, 960, 600, 8, 15);
        assert_eq!(res, MenuClickResult::Consumed);
        assert_eq!(menu.open_bar_idx, Some(0));

        menu.move_selection(s, 1);
        assert_eq!(menu.activate_selected(s), Some(MenuAction::NewTab));
        assert!(!menu.is_popup_open());
    }
}
