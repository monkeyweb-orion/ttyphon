use std::collections::HashMap;

use crate::pty::Pty;
use crate::terminal::Terminal;

pub type PaneId = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub const fn new(x: u32, y: u32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, px: f64, py: f64) -> bool {
        px >= self.x as f64
            && px < (self.x + self.w) as f64
            && py >= self.y as f64
            && py < (self.y + self.h) as f64
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitDirection {
    /// Side-by-side panes (left | right) separated by a vertical divider.
    Horizontal,
    /// Stacked panes (top / bottom) separated by a horizontal divider.
    Vertical,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusDir {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Debug, Clone)]
pub enum SplitNode {
    Leaf(PaneId),
    Split {
        direction: SplitDirection,
        ratio: f32,
        first: Box<SplitNode>,
        second: Box<SplitNode>,
    },
}

impl SplitNode {
    pub fn split_leaf(
        &mut self,
        target: PaneId,
        new_pane: PaneId,
        direction: SplitDirection,
    ) -> bool {
        match self {
            SplitNode::Leaf(id) if *id == target => {
                let existing = *id;
                *self = SplitNode::Split {
                    direction,
                    ratio: 0.5,
                    first: Box::new(SplitNode::Leaf(existing)),
                    second: Box::new(SplitNode::Leaf(new_pane)),
                };
                true
            }
            SplitNode::Leaf(_) => false,
            SplitNode::Split { first, second, .. } => {
                first.split_leaf(target, new_pane, direction)
                    || second.split_leaf(target, new_pane, direction)
            }
        }
    }

    /// Removes `target` from the tree, promoting its sibling. Returns `None` if the tree becomes empty.
    pub fn remove_leaf(self, target: PaneId) -> Option<SplitNode> {
        match self {
            SplitNode::Leaf(id) => {
                if id == target {
                    None
                } else {
                    Some(SplitNode::Leaf(id))
                }
            }
            SplitNode::Split {
                direction,
                ratio,
                first,
                second,
            } => {
                let first_has = first.contains(target);
                if first_has {
                    match first.remove_leaf(target) {
                        Some(new_first) => Some(SplitNode::Split {
                            direction,
                            ratio,
                            first: Box::new(new_first),
                            second,
                        }),
                        None => Some(*second),
                    }
                } else if second.contains(target) {
                    match second.remove_leaf(target) {
                        Some(new_second) => Some(SplitNode::Split {
                            direction,
                            ratio,
                            first,
                            second: Box::new(new_second),
                        }),
                        None => Some(*first),
                    }
                } else {
                    Some(SplitNode::Split {
                        direction,
                        ratio,
                        first,
                        second,
                    })
                }
            }
        }
    }

    pub fn contains(&self, target: PaneId) -> bool {
        match self {
            SplitNode::Leaf(id) => *id == target,
            SplitNode::Split { first, second, .. } => {
                first.contains(target) || second.contains(target)
            }
        }
    }

    pub fn collect_pane_ids(&self, out: &mut Vec<PaneId>) {
        match self {
            SplitNode::Leaf(id) => out.push(*id),
            SplitNode::Split { first, second, .. } => {
                first.collect_pane_ids(out);
                second.collect_pane_ids(out);
            }
        }
    }

    pub fn first_pane_id(&self) -> PaneId {
        match self {
            SplitNode::Leaf(id) => *id,
            SplitNode::Split { first, .. } => first.first_pane_id(),
        }
    }

    /// Computes exact pixel rectangles for every leaf pane and every split divider.
    pub fn compute_layout(
        &self,
        bounds: Rect,
        divider_px: u32,
        panes_out: &mut Vec<(PaneId, Rect)>,
        dividers_out: &mut Vec<Rect>,
    ) {
        match self {
            SplitNode::Leaf(id) => panes_out.push((*id, bounds)),
            SplitNode::Split {
                direction,
                ratio,
                first,
                second,
            } => match direction {
                SplitDirection::Horizontal => {
                    let usable = bounds.w.saturating_sub(divider_px);
                    let w1 = ((usable as f32 * *ratio).round() as u32).clamp(1, usable.max(1));
                    let w2 = usable.saturating_sub(w1).max(1);
                    let r1 = Rect::new(bounds.x, bounds.y, w1, bounds.h);
                    let div = Rect::new(bounds.x + w1, bounds.y, divider_px, bounds.h);
                    let r2 = Rect::new(bounds.x + w1 + divider_px, bounds.y, w2, bounds.h);
                    dividers_out.push(div);
                    first.compute_layout(r1, divider_px, panes_out, dividers_out);
                    second.compute_layout(r2, divider_px, panes_out, dividers_out);
                }
                SplitDirection::Vertical => {
                    let usable = bounds.h.saturating_sub(divider_px);
                    let h1 = ((usable as f32 * *ratio).round() as u32).clamp(1, usable.max(1));
                    let h2 = usable.saturating_sub(h1).max(1);
                    let r1 = Rect::new(bounds.x, bounds.y, bounds.w, h1);
                    let div = Rect::new(bounds.x, bounds.y + h1, bounds.w, divider_px);
                    let r2 = Rect::new(bounds.x, bounds.y + h1 + divider_px, bounds.w, h2);
                    dividers_out.push(div);
                    first.compute_layout(r1, divider_px, panes_out, dividers_out);
                    second.compute_layout(r2, divider_px, panes_out, dividers_out);
                }
            },
        }
    }
}

pub struct Pane {
    #[allow(dead_code)]
    pub id: PaneId,
    pub pty: Pty,
    pub terminal: Terminal,
}

pub struct Tab {
    pub root: SplitNode,
    pub active_pane: PaneId,
}

impl Tab {
    pub fn new(initial_pane: PaneId) -> Self {
        Self {
            root: SplitNode::Leaf(initial_pane),
            active_pane: initial_pane,
        }
    }

    pub fn layout(&self, bounds: Rect, divider_px: u32) -> (Vec<(PaneId, Rect)>, Vec<Rect>) {
        let mut panes = Vec::new();
        let mut dividers = Vec::new();
        self.root
            .compute_layout(bounds, divider_px, &mut panes, &mut dividers);
        (panes, dividers)
    }

    pub fn pane_ids(&self) -> Vec<PaneId> {
        let mut ids = Vec::new();
        self.root.collect_pane_ids(&mut ids);
        ids
    }
}

/// Manages all tabs and split panes in a `ttyphon` window.
pub struct Workspace {
    next_pane_id: PaneId,
    pub panes: HashMap<PaneId, Pane>,
    pub tabs: Vec<Tab>,
    pub active_tab: usize,
}

impl Workspace {
    pub fn new() -> Self {
        Self {
            next_pane_id: 1,
            panes: HashMap::new(),
            tabs: Vec::new(),
            active_tab: 0,
        }
    }

    pub fn alloc_pane_id(&mut self) -> PaneId {
        let id = self.next_pane_id;
        self.next_pane_id += 1;
        id
    }

    pub fn add_tab(&mut self, pane: Pane) -> usize {
        let id = pane.id;
        self.panes.insert(id, pane);
        self.tabs.push(Tab::new(id));
        self.active_tab = self.tabs.len() - 1;
        self.active_tab
    }

    pub fn split_active_pane(&mut self, new_pane: Pane, direction: SplitDirection) -> bool {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return false;
        };
        let target = tab.active_pane;
        let new_id = new_pane.id;
        if tab.root.split_leaf(target, new_id, direction) {
            self.panes.insert(new_id, new_pane);
            tab.active_pane = new_id;
            true
        } else {
            false
        }
    }

    /// Removes a pane (e.g. when its shell exits or the user closes it).
    /// Returns `true` if no tabs remain and the window should exit.
    pub fn remove_pane(&mut self, pane_id: PaneId) -> bool {
        self.panes.remove(&pane_id);

        let mut tab_idx = None;
        for (i, tab) in self.tabs.iter().enumerate() {
            if tab.root.contains(pane_id) {
                tab_idx = Some(i);
                break;
            }
        }

        if let Some(idx) = tab_idx {
            let tab = self.tabs.remove(idx);
            if let Some(new_root) = tab.root.remove_leaf(pane_id) {
                let new_active = if tab.active_pane == pane_id {
                    new_root.first_pane_id()
                } else {
                    tab.active_pane
                };
                self.tabs.insert(
                    idx,
                    Tab {
                        root: new_root,
                        active_pane: new_active,
                    },
                );
            } else if self.active_tab >= self.tabs.len() && !self.tabs.is_empty() {
                self.active_tab = self.tabs.len() - 1;
            }
        }

        self.tabs.is_empty()
    }

    pub fn active_tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active_tab)
    }

    pub fn active_tab_mut(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.active_tab)
    }

    pub fn active_pane_id(&self) -> Option<PaneId> {
        self.active_tab().map(|t| t.active_pane)
    }

    pub fn active_pane(&self) -> Option<&Pane> {
        let id = self.active_pane_id()?;
        self.panes.get(&id)
    }

    pub fn active_pane_mut(&mut self) -> Option<&mut Pane> {
        let id = self.active_pane_id()?;
        self.panes.get_mut(&id)
    }

    pub fn next_tab(&mut self) {
        if self.tabs.len() > 1 {
            self.active_tab = (self.active_tab + 1) % self.tabs.len();
        }
    }

    pub fn prev_tab(&mut self) {
        if self.tabs.len() > 1 {
            self.active_tab = (self.active_tab + self.tabs.len() - 1) % self.tabs.len();
        }
    }

    pub fn select_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active_tab = index;
        }
    }

    pub fn focus_neighbor(&mut self, dir: FocusDir, bounds: Rect, divider_px: u32) -> bool {
        let Some(tab) = self.tabs.get(self.active_tab) else {
            return false;
        };
        let active_id = tab.active_pane;
        let (rects, _) = tab.layout(bounds, divider_px);
        let Some((_, cur)) = rects.iter().find(|(id, _)| *id == active_id) else {
            return false;
        };

        let cur_cx = cur.x as f64 + cur.w as f64 * 0.5;
        let cur_cy = cur.y as f64 + cur.h as f64 * 0.5;

        let mut best: Option<(PaneId, f64)> = None;
        for &(id, rect) in &rects {
            if id == active_id {
                continue;
            }
            let cx = rect.x as f64 + rect.w as f64 * 0.5;
            let cy = rect.y as f64 + rect.h as f64 * 0.5;
            let dx = cx - cur_cx;
            let dy = cy - cur_cy;

            let valid = match dir {
                FocusDir::Left => dx < -1.0,
                FocusDir::Right => dx > 1.0,
                FocusDir::Up => dy < -1.0,
                FocusDir::Down => dy > 1.0,
            };
            if !valid {
                continue;
            }

            let score = match dir {
                FocusDir::Left | FocusDir::Right => dx.abs() + dy.abs() * 2.5,
                FocusDir::Up | FocusDir::Down => dy.abs() + dx.abs() * 2.5,
            };
            if best.map(|(_, s)| score < s).unwrap_or(true) {
                best = Some((id, score));
            }
        }

        if let Some((next_id, _)) = best {
            if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                tab.active_pane = next_id;
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_layout_computes_rects_and_dividers() {
        let mut root = SplitNode::Leaf(1);
        assert!(root.split_leaf(1, 2, SplitDirection::Horizontal));
        assert!(root.split_leaf(2, 3, SplitDirection::Vertical));

        let mut panes = Vec::new();
        let mut dividers = Vec::new();
        root.compute_layout(Rect::new(0, 0, 1002, 602), 2, &mut panes, &mut dividers);

        assert_eq!(panes.len(), 3);
        assert_eq!(dividers.len(), 2);
        assert_eq!(panes[0], (1, Rect::new(0, 0, 500, 602)));
        assert_eq!(panes[1], (2, Rect::new(502, 0, 500, 300)));
        assert_eq!(panes[2], (3, Rect::new(502, 302, 500, 300)));
    }

    #[test]
    fn removing_leaf_promotes_sibling() {
        let mut root = SplitNode::Leaf(1);
        root.split_leaf(1, 2, SplitDirection::Horizontal);
        let remaining = root.remove_leaf(1).expect("sibling promoted");
        assert_eq!(remaining.first_pane_id(), 2);
        assert!(remaining.remove_leaf(2).is_none());
    }
}
