use std::collections::HashMap;

use crate::pty::Pty;
use crate::terminal::Terminal;

pub type PaneId = u64;

const MIN_SPLIT_RATIO: f32 = 0.10;
const MAX_SPLIT_RATIO: f32 = 0.90;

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

    pub fn contains_expanded(&self, px: f64, py: f64, margin: u32) -> bool {
        let m = margin as f64;
        px >= self.x as f64 - m
            && px < (self.x + self.w) as f64 + m
            && py >= self.y as f64 - m
            && py < (self.y + self.h) as f64 + m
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

/// Interactive handle representing a single split divider in the binary layout tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DividerHandle {
    /// Path from `Tab::root` to this `SplitNode::Split` (`false = first`, `true = second`).
    pub path: Vec<bool>,
    pub direction: SplitDirection,
    pub rect: Rect,
    /// Bounding rectangle of the parent split container (used to map drag coordinates to ratio).
    pub container: Rect,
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

    /// Sets the split ratio at `path` (`false = first`, `true = second`), clamped to `[0.10, 0.90]`.
    pub fn set_ratio_at_path(&mut self, path: &[bool], new_ratio: f32) -> bool {
        match (self, path.split_first()) {
            (SplitNode::Split { ratio, .. }, None) => {
                let clamped = new_ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
                if (clamped - *ratio).abs() > 1e-4 {
                    *ratio = clamped;
                    true
                } else {
                    false
                }
            }
            (SplitNode::Split { first, second, .. }, Some((&go_second, rest))) => {
                if go_second {
                    second.set_ratio_at_path(rest, new_ratio)
                } else {
                    first.set_ratio_at_path(rest, new_ratio)
                }
            }
            _ => false,
        }
    }

    /// Adjusts the closest ancestor split matching the axis of `dir` for `target` by `±step`.
    pub fn resize_pane(&mut self, target: PaneId, dir: FocusDir, step: f32) -> bool {
        let wanted_axis = match dir {
            FocusDir::Left | FocusDir::Right => SplitDirection::Horizontal,
            FocusDir::Up | FocusDir::Down => SplitDirection::Vertical,
        };
        let delta = match dir {
            FocusDir::Left | FocusDir::Up => -step.abs(),
            FocusDir::Right | FocusDir::Down => step.abs(),
        };
        self.resize_innermost_ancestor(target, wanted_axis, delta)
    }

    fn resize_innermost_ancestor(
        &mut self,
        target: PaneId,
        axis: SplitDirection,
        delta: f32,
    ) -> bool {
        match self {
            SplitNode::Leaf(_) => false,
            SplitNode::Split {
                direction,
                ratio,
                first,
                second,
            } => {
                let in_first = first.contains(target);
                let in_second = !in_first && second.contains(target);
                if !in_first && !in_second {
                    return false;
                }
                // Try a closer (inner) matching split first
                let handled_deeper = if in_first {
                    first.resize_innermost_ancestor(target, axis, delta)
                } else {
                    second.resize_innermost_ancestor(target, axis, delta)
                };
                if handled_deeper {
                    return true;
                }
                if *direction == axis {
                    let next = (*ratio + delta).clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
                    if (next - *ratio).abs() > 1e-4 {
                        *ratio = next;
                        return true;
                    }
                }
                false
            }
        }
    }

    /// Resets every split ratio in this subtree back to `0.5`.
    pub fn equalize(&mut self) -> bool {
        match self {
            SplitNode::Leaf(_) => false,
            SplitNode::Split {
                ratio,
                first,
                second,
                ..
            } => {
                let mut changed = (*ratio - 0.5).abs() > 1e-4;
                *ratio = 0.5;
                changed |= first.equalize();
                changed |= second.equalize();
                changed
            }
        }
    }

    /// Computes exact pixel rectangles for every leaf pane and every split divider.
    #[cfg(test)]
    pub fn compute_layout(
        &self,
        bounds: Rect,
        divider_px: u32,
        panes_out: &mut Vec<(PaneId, Rect)>,
        dividers_out: &mut Vec<Rect>,
    ) {
        let mut handles = Vec::new();
        let mut path = Vec::new();
        self.compute_layout_detailed(bounds, divider_px, &mut path, panes_out, &mut handles);
        dividers_out.extend(handles.into_iter().map(|h| h.rect));
    }

    /// Computes exact pixel rectangles for every leaf pane and interactive `DividerHandle`s.
    pub fn compute_layout_detailed(
        &self,
        bounds: Rect,
        divider_px: u32,
        path: &mut Vec<bool>,
        panes_out: &mut Vec<(PaneId, Rect)>,
        dividers_out: &mut Vec<DividerHandle>,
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
                    dividers_out.push(DividerHandle {
                        path: path.clone(),
                        direction: *direction,
                        rect: div,
                        container: bounds,
                    });
                    path.push(false);
                    first.compute_layout_detailed(r1, divider_px, path, panes_out, dividers_out);
                    path.pop();
                    path.push(true);
                    second.compute_layout_detailed(r2, divider_px, path, panes_out, dividers_out);
                    path.pop();
                }
                SplitDirection::Vertical => {
                    let usable = bounds.h.saturating_sub(divider_px);
                    let h1 = ((usable as f32 * *ratio).round() as u32).clamp(1, usable.max(1));
                    let h2 = usable.saturating_sub(h1).max(1);
                    let r1 = Rect::new(bounds.x, bounds.y, bounds.w, h1);
                    let div = Rect::new(bounds.x, bounds.y + h1, bounds.w, divider_px);
                    let r2 = Rect::new(bounds.x, bounds.y + h1 + divider_px, bounds.w, h2);
                    dividers_out.push(DividerHandle {
                        path: path.clone(),
                        direction: *direction,
                        rect: div,
                        container: bounds,
                    });
                    path.push(false);
                    first.compute_layout_detailed(r1, divider_px, path, panes_out, dividers_out);
                    path.pop();
                    path.push(true);
                    second.compute_layout_detailed(r2, divider_px, path, panes_out, dividers_out);
                    path.pop();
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
    pub zoomed_pane: Option<PaneId>,
    pub custom_title: Option<String>,
    pub has_activity: bool,
}

impl Tab {
    pub fn new(initial_pane: PaneId) -> Self {
        Self {
            root: SplitNode::Leaf(initial_pane),
            active_pane: initial_pane,
            zoomed_pane: None,
            custom_title: None,
            has_activity: false,
        }
    }

    pub fn is_zoomed(&self) -> bool {
        self.zoomed_pane
            .map(|id| self.root.contains(id) && self.pane_ids().len() > 1)
            .unwrap_or(false)
    }

    /// Toggles zoom on `active_pane`. Returns `true` if zoom state changed.
    pub fn toggle_zoom(&mut self) -> bool {
        if self.pane_ids().len() <= 1 {
            let had = self.zoomed_pane.take().is_some();
            return had;
        }
        if self.zoomed_pane == Some(self.active_pane) {
            self.zoomed_pane = None;
        } else {
            self.zoomed_pane = Some(self.active_pane);
        }
        true
    }

    pub fn layout(&self, bounds: Rect, divider_px: u32) -> (Vec<(PaneId, Rect)>, Vec<Rect>) {
        let (panes, handles) = self.layout_detailed(bounds, divider_px);
        let dividers = handles.into_iter().map(|h| h.rect).collect();
        (panes, dividers)
    }

    pub fn layout_detailed(
        &self,
        bounds: Rect,
        divider_px: u32,
    ) -> (Vec<(PaneId, Rect)>, Vec<DividerHandle>) {
        if let Some(zoom_id) = self.zoomed_pane {
            if self.root.contains(zoom_id) && self.pane_ids().len() > 1 {
                return (vec![(zoom_id, bounds)], Vec::new());
            }
        }
        let mut panes = Vec::new();
        let mut dividers = Vec::new();
        let mut path = Vec::new();
        self.root
            .compute_layout_detailed(bounds, divider_px, &mut path, &mut panes, &mut dividers);
        (panes, dividers)
    }

    pub fn hit_test_divider(
        &self,
        px: f64,
        py: f64,
        bounds: Rect,
        divider_px: u32,
        margin_px: u32,
    ) -> Option<DividerHandle> {
        let (_, handles) = self.layout_detailed(bounds, divider_px);
        handles
            .into_iter()
            .find(|h| h.rect.contains_expanded(px, py, margin_px))
    }

    pub fn set_divider_ratio(&mut self, path: &[bool], ratio: f32) -> bool {
        self.root.set_ratio_at_path(path, ratio)
    }

    pub fn resize_active_pane(&mut self, dir: FocusDir, step: f32) -> bool {
        if self.is_zoomed() {
            return false;
        }
        self.root.resize_pane(self.active_pane, dir, step)
    }

    pub fn equalize_splits(&mut self) -> bool {
        if self.is_zoomed() {
            return false;
        }
        self.root.equalize()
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
            tab.zoomed_pane = None;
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
                let mut remaining_ids = Vec::new();
                new_root.collect_pane_ids(&mut remaining_ids);
                let new_zoom = tab
                    .zoomed_pane
                    .filter(|&z| z != pane_id && remaining_ids.len() > 1 && new_root.contains(z));
                self.tabs.insert(
                    idx,
                    Tab {
                        root: new_root,
                        active_pane: new_active,
                        zoomed_pane: new_zoom,
                        custom_title: tab.custom_title,
                        has_activity: tab.has_activity,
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
            if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                tab.has_activity = false;
            }
        }
    }

    pub fn prev_tab(&mut self) {
        if self.tabs.len() > 1 {
            self.active_tab = (self.active_tab + self.tabs.len() - 1) % self.tabs.len();
            if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                tab.has_activity = false;
            }
        }
    }

    pub fn select_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active_tab = index;
            if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                tab.has_activity = false;
            }
        }
    }

    /// Marks the tab owning `pane_id` with `has_activity = true` if it is not the currently active tab.
    pub fn mark_pane_activity(&mut self, pane_id: PaneId) -> bool {
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if tab.root.contains(pane_id) {
                if i != self.active_tab && !tab.has_activity {
                    tab.has_activity = true;
                    return true;
                }
                return false;
            }
        }
        false
    }

    pub fn focus_neighbor(&mut self, dir: FocusDir, bounds: Rect, divider_px: u32) -> bool {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return false;
        };
        let was_zoomed = tab.zoomed_pane.take().is_some();
        let active_id = tab.active_pane;
        let (rects, _) = tab.layout(bounds, divider_px);
        let Some((_, cur)) = rects.iter().find(|(id, _)| *id == active_id) else {
            return was_zoomed;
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
            tab.active_pane = next_id;
            return true;
        }
        was_zoomed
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

    #[test]
    fn divider_hit_test_and_ratio_resize() {
        let mut tab = Tab::new(1);
        assert!(tab.root.split_leaf(1, 2, SplitDirection::Horizontal));
        assert!(tab.root.split_leaf(2, 3, SplitDirection::Vertical));
        tab.active_pane = 3;

        let bounds = Rect::new(0, 0, 1002, 602);
        // Hit-test vertical divider at x=500 with 4px margin
        let hit = tab
            .hit_test_divider(498.0, 200.0, bounds, 2, 4)
            .expect("should hit root horizontal split divider");
        assert_eq!(hit.path, Vec::<bool>::new());
        assert_eq!(hit.direction, SplitDirection::Horizontal);

        // Set ratio beyond upper clamp -> clamped to 0.90
        assert!(tab.set_divider_ratio(&hit.path, 0.98));
        let (panes, _) = tab.layout(bounds, 2);
        assert_eq!(panes[0].1.w, 900);

        // Keyboard resize pane 3 along vertical axis (innermost vertical split)
        assert!(tab.resize_active_pane(FocusDir::Down, 0.10));
        let (panes_after, _) = tab.layout(bounds, 2);
        assert_eq!(panes_after[1].1.h, 360);

        // Equalize resets all splits back to 50/50
        assert!(tab.equalize_splits());
        let (panes_eq, _) = tab.layout(bounds, 2);
        assert_eq!(panes_eq[0].1.w, 500);
        assert_eq!(panes_eq[1].1.h, 300);
    }

    #[test]
    fn pane_zoom_toggles_and_resets_on_split_or_close() {
        let bounds = Rect::new(0, 0, 800, 600);
        let mut tab = Tab::new(1);

        // Single pane cannot zoom
        assert!(!tab.toggle_zoom());
        assert!(!tab.is_zoomed());

        // Split to 2 panes -> zoom pane 2
        assert!(tab.root.split_leaf(1, 2, SplitDirection::Horizontal));
        tab.active_pane = 2;
        assert!(tab.toggle_zoom());
        assert!(tab.is_zoomed());

        let (panes, dividers) = tab.layout(bounds, 2);
        assert_eq!(panes, vec![(2, bounds)]);
        assert!(dividers.is_empty());

        // Toggle off restores both panes + divider
        assert!(tab.toggle_zoom());
        assert!(!tab.is_zoomed());
        let (panes2, dividers2) = tab.layout(bounds, 2);
        assert_eq!(panes2.len(), 2);
        assert_eq!(dividers2.len(), 1);
    }
}
