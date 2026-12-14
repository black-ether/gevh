//! Binary space partitioning for the panel area, modelled on herdr's `src/layout.rs`.
//!
//! The shape Herdr uses, copied here deliberately:
//!
//! * every node is either a `Pane(id)` leaf or a `Split { dir, ratio, first, second }`;
//! * `ratio` is the share given to the **first** child, clamped to `[0.1, 0.9]`;
//! * the first child gets `round(len * ratio)`, the second gets the remainder via
//!   `saturating_sub`, so the two children tile the parent exactly with no lost columns;
//! * splitting a leaf replaces it with a split whose first child is the old pane and second is the
//!   new one, so no reparenting pass is needed;
//! * closing a pane replaces its parent split with the sibling.
//!
//! Herdr's naming is Vim's, and is kept: `Horizontal` divides **width** (side by side),
//! `Vertical` divides **height** (stacked). tmux uses the opposite names.

use ratatui::layout::Rect;

pub type PaneId = u32;

#[derive(Clone, Copy)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

pub fn neighbor(panes: &[(PaneId, Rect)], focused: PaneId, direction: Direction) -> Option<PaneId> {
    use Direction::*;

    let (_, source) = panes.iter().find(|(id, _)| *id == focused)?;
    let axes = |rect: Rect| match direction {
        Left | Right => (rect.x, rect.right(), rect.y, rect.bottom()),
        Up | Down => (rect.y, rect.bottom(), rect.x, rect.right()),
    };
    let (start, end, cross_start, cross_end) = axes(*source);
    panes
        .iter()
        .filter(|(id, rect)| *id != focused && rect.width > 0 && rect.height > 0)
        .filter_map(|&(id, rect)| {
            let (near_start, near_end, other_start, other_end) = axes(rect);
            let gap = match direction {
                Left | Up => start.checked_sub(near_end),
                Right | Down => near_start.checked_sub(end),
            }?;
            let aligned = cross_start < other_end && other_start < cross_end;
            let cross_gap = cross_start
                .saturating_sub(other_end)
                .max(other_start.saturating_sub(cross_end));
            let center_distance = (u32::from(cross_start) + u32::from(cross_end))
                .abs_diff(u32::from(other_start) + u32::from(other_end));
            Some((
                (!aligned, gap, cross_gap, center_distance, other_start, id),
                id,
            ))
        })
        .min_by_key(|(score, _)| *score)
        .map(|(_, id)| id)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    /// Side by side: the parent's width is divided between the children.
    Horizontal,
    /// Stacked: the parent's height is divided between the children.
    Vertical,
}

#[derive(Clone, Debug)]
pub enum Node {
    Pane(PaneId),
    Split {
        /// Stable id for this split, so a mouse drag can keep referring to the same divider while
        /// the tree is being resized every frame.
        id: u32,
        dir: Dir,
        ratio: f32,
        first: Box<Node>,
        second: Box<Node>,
    },
}

/// One pane's placement for this frame.
#[derive(Clone, Copy, Debug)]
pub struct Pane {
    pub id: PaneId,
    pub area: Rect,
}

/// A draggable line between two panes.
#[derive(Clone, Copy, Debug)]
pub struct Divider {
    pub split: u32,
    pub dir: Dir,
    /// The 1-cell line itself, which is what the mouse hits and what gets drawn highlighted.
    pub line: Rect,
    /// The split's whole area, needed to turn a mouse position into a ratio.
    pub parent: Rect,
    pub ratio: f32,
}

pub struct Layout {
    root: Node,
    focus: PaneId,
    next_pane: PaneId,
    next_split: u32,
}

/// A pane narrower than this makes its content useless; the ratio is clamped to keep it.
const MIN_W: u16 = 14;
/// Same for height: the panel needs a title row and at least a couple of content rows.
const MIN_H: u16 = 4;

impl Layout {
    pub fn preferences(&self) -> String {
        use std::fmt::Write;

        fn write_node(node: &Node, output: &mut String) {
            match node {
                Node::Pane(id) => writeln!(output, "pane {id}").unwrap(),
                Node::Split {
                    dir,
                    ratio,
                    first,
                    second,
                    ..
                } => {
                    let axis = match dir {
                        Dir::Horizontal => "horizontal",
                        Dir::Vertical => "vertical",
                    };
                    writeln!(output, "{axis} {ratio}").unwrap();
                    write_node(first, output);
                    write_node(second, output);
                }
            }
        }

        let mut output = format!("focus {}\n", self.focus);
        write_node(&self.root, &mut output);
        output
    }

    pub fn from_preferences(saved: &str) -> Option<Self> {
        use std::collections::HashSet;

        let mut lines = saved.lines();
        let focus = lines.next()?.strip_prefix("focus ")?.parse().ok()?;
        let mut nodes: Vec<(Node, usize)> = Vec::new();
        let mut panes: HashSet<PaneId> = HashSet::new();
        let mut next_split = 1u32;
        for line in lines.rev() {
            let (kind, value) = line.split_once(' ')?;
            let (node, depth) = match kind {
                "pane" => {
                    let id = value.parse().ok()?;
                    if !panes.insert(id) {
                        return None;
                    }
                    (Node::Pane(id), 0)
                }
                "horizontal" | "vertical" => {
                    let ratio: f32 = value.parse().ok()?;
                    let dir = if kind == "horizontal" {
                        Dir::Horizontal
                    } else {
                        Dir::Vertical
                    };
                    let (first, first_depth) = nodes.pop()?;
                    let (second, second_depth) = nodes.pop()?;
                    let depth = 1 + first_depth.max(second_depth);
                    if depth > 256 || !ratio.is_finite() {
                        return None;
                    }
                    let id = next_split;
                    next_split = next_split.checked_add(1)?;
                    (
                        Node::Split {
                            id,
                            dir,
                            ratio: clamp_ratio(ratio),
                            first: Box::new(first),
                            second: Box::new(second),
                        },
                        depth,
                    )
                }
                _ => return None,
            };
            nodes.push((node, depth));
        }
        let (root, _) = nodes.pop()?;
        let next_pane = panes.iter().max()?.checked_add(1)?;
        if !nodes.is_empty() || !panes.contains(&focus) || panes.len() > u16::MAX as usize {
            return None;
        }
        Some(Self {
            root,
            focus,
            next_pane,
            next_split,
        })
    }

    pub fn new(first: PaneId) -> Self {
        Self {
            root: Node::Pane(first),
            focus: first,
            next_pane: first + 1,
            next_split: 1,
        }
    }

    pub fn focus(&self) -> PaneId {
        self.focus
    }

    pub fn set_focus(&mut self, id: PaneId) {
        if self.panes(Rect::new(0, 0, 0, 0)).iter().any(|p| p.id == id) {
            self.focus = id;
        }
    }

    pub fn pane_count(&self) -> u16 {
        count(&self.root)
    }

    /// Whether `id` is a live pane in this tree. Used to drop presentation state that outlived a
    /// pane.
    pub fn contains(&self, id: PaneId) -> bool {
        contains_pane(&self.root, id)
    }

    /// Splits `target` and returns the new pane's id. The new pane is the *second* child, i.e. to
    /// the right or below, matching herdr's `split right` / `split down`.
    pub fn split(&mut self, target: PaneId, dir: Dir, ratio: f32) -> Option<PaneId> {
        let new_pane = self.next_pane;
        let id = self.next_split;
        self.next_pane += 1;
        self.next_split += 1;
        let ratio = clamp_ratio(ratio);
        if !split_at(&mut self.root, target, dir, ratio, id, new_pane) {
            return None;
        }
        self.focus = new_pane;
        Some(new_pane)
    }

    /// Removes a pane. Returns false if it is the last one (a layout always has one pane).
    pub fn close(&mut self, target: PaneId) -> bool {
        if self.pane_count() <= 1 {
            return false;
        }
        let mut closed = false;
        self.root = close_at(
            std::mem::replace(&mut self.root, Node::Pane(0)),
            target,
            &mut closed,
        );
        if closed {
            // Focus the first surviving pane; herdr remembers `prev_focus`, which is nicer but
            // needs history we do not keep in a prototype.
            if let Some(p) = self.panes(Rect::new(0, 0, 0, 0)).first() {
                self.focus = p.id;
            }
        }
        closed
    }

    /// The live ratio of a split. A second drag has to start from what the first one left, not
    /// from the ratio recorded when the border was first painted.
    pub fn ratio_of(&self, split_id: u32) -> Option<f32> {
        fn find(n: &Node, id: u32) -> Option<f32> {
            match n {
                Node::Pane(_) => None,
                Node::Split {
                    id: sid,
                    ratio,
                    first,
                    second,
                    ..
                } => {
                    if *sid == id {
                        Some(*ratio)
                    } else {
                        find(first, id).or_else(|| find(second, id))
                    }
                }
            }
        }
        find(&self.root, split_id)
    }

    /// Sets a split's ratio. This is what a border drag calls, every mouse move.
    pub fn set_ratio(&mut self, split_id: u32, ratio: f32) {
        set_ratio_at(&mut self.root, split_id, clamp_ratio(ratio));
    }

    /// Nudges the deepest split on the given axis that touches the focused pane. Used by the
    /// prefix `r` resize mode.
    pub fn nudge(&mut self, dir: Dir, delta: f32) {
        let focus = self.focus;
        if let Some((id, ratio, sign)) = deepest_split_touching(&self.root, focus, dir) {
            self.set_ratio(id, ratio + delta * sign);
        }
    }

    /// The axis of the deepest split that encloses the focused pane. Used so one key pair can
    /// resize whichever direction actually applies.
    pub fn focused_axis(&self) -> Dir {
        let focus = self.focus;
        fn find(n: &Node, focus: PaneId) -> Option<Dir> {
            let Node::Split {
                dir, first, second, ..
            } = n
            else {
                return None;
            };
            let inside = |x: &Node| match x {
                Node::Pane(p) => *p == focus,
                _ => contains_pane(x, focus),
            };
            // Prefer a deeper split on the side that holds the focus.
            let deeper = if inside(first) {
                find(first, focus)
            } else if inside(second) {
                find(second, focus)
            } else {
                None
            };
            deeper.or(Some(*dir))
        }
        find(&self.root, focus).unwrap_or(Dir::Vertical)
    }

    /// The ratio of the deepest split enclosing the focused pane, if any.
    pub fn ratio_of_focused(&self) -> Option<f32> {
        let focus = self.focus;
        fn find(n: &Node, focus: PaneId) -> Option<f32> {
            let Node::Split {
                ratio,
                first,
                second,
                ..
            } = n
            else {
                return None;
            };
            let inside = match first.as_ref() {
                Node::Pane(p) => *p == focus,
                _ => contains_pane(first, focus),
            };
            if inside {
                find(first, focus).or(Some(*ratio))
            } else {
                find(second, focus).or(Some(*ratio))
            }
        }
        find(&self.root, focus)
    }

    pub fn panes(&self, area: Rect) -> Vec<Pane> {
        let mut out = Vec::new();
        collect(&self.root, area, &mut out);
        out
    }

    /// Divider lines, with the area they divide and the ratio they currently hold.
    pub fn dividers(&self, area: Rect) -> Vec<Divider> {
        let mut out = Vec::new();
        collect_dividers(&self.root, area, &mut out);
        out
    }

    /// The pane whose rectangle contains `(col, row)`. Used by the tests; the app resolves clicks
    /// against rects recorded at draw time instead.
    #[cfg(test)]
    fn pane_at(&self, area: Rect, col: u16, row: u16) -> Option<PaneId> {
        self.panes(area)
            .into_iter()
            .find(|p| {
                col >= p.area.x
                    && col < p.area.x + p.area.width
                    && row >= p.area.y
                    && row < p.area.y + p.area.height
            })
            .map(|p| p.id)
    }
}

fn contains_pane(n: &Node, id: PaneId) -> bool {
    match n {
        Node::Pane(p) => *p == id,
        Node::Split { first, second, .. } => contains_pane(first, id) || contains_pane(second, id),
    }
}

fn count(n: &Node) -> u16 {
    match n {
        Node::Pane(_) => 1,
        Node::Split { first, second, .. } => count(first) + count(second),
    }
}

fn clamp_ratio(r: f32) -> f32 {
    r.clamp(0.1, 0.9)
}

/// Splits a rect into two, mirroring herdr's `split_rect`: round the first child, give the rest to
/// the second. The extra cell goes to a shared divider line rather than to either pane, so both
/// panes keep whole rectangles and the line is clickable on its own.
fn split_rect(area: Rect, dir: Dir, ratio: f32) -> (Rect, Rect, Rect) {
    match dir {
        Dir::Horizontal => {
            let usable = area.width.saturating_sub(1); // one column for the divider
            let raw = (usable as f32 * ratio).round() as u16;
            // Keep both sides usable when the area is big enough to allow it.
            let lo = MIN_W.min(usable / 2);
            let a_w = raw.clamp(lo, usable.saturating_sub(lo).max(lo));
            let b_w = usable.saturating_sub(a_w);
            (
                Rect::new(area.x, area.y, a_w, area.height),
                Rect::new(area.x + a_w + 1, area.y, b_w, area.height),
                Rect::new(area.x + a_w, area.y, 1, area.height),
            )
        }
        Dir::Vertical => {
            let usable = area.height.saturating_sub(1);
            let raw = (usable as f32 * ratio).round() as u16;
            let lo = MIN_H.min(usable / 2);
            let a_h = raw.clamp(lo, usable.saturating_sub(lo).max(lo));
            let b_h = usable.saturating_sub(a_h);
            (
                Rect::new(area.x, area.y, area.width, a_h),
                Rect::new(area.x, area.y + a_h + 1, area.width, b_h),
                Rect::new(area.x, area.y + a_h, area.width, 1),
            )
        }
    }
}

fn collect(n: &Node, area: Rect, out: &mut Vec<Pane>) {
    match n {
        Node::Pane(id) => out.push(Pane { id: *id, area }),
        Node::Split {
            dir,
            ratio,
            first,
            second,
            ..
        } => {
            let (a, b, _) = split_rect(area, *dir, *ratio);
            collect(first, a, out);
            collect(second, b, out);
        }
    }
}

fn collect_dividers(n: &Node, area: Rect, out: &mut Vec<Divider>) {
    match n {
        Node::Pane(_) => {}
        Node::Split {
            id,
            dir,
            ratio,
            first,
            second,
        } => {
            let (a, b, line) = split_rect(area, *dir, *ratio);
            out.push(Divider {
                split: *id,
                dir: *dir,
                line,
                parent: area,
                ratio: *ratio,
            });
            collect_dividers(first, a, out);
            collect_dividers(second, b, out);
        }
    }
}

fn split_at(n: &mut Node, target: PaneId, dir: Dir, ratio: f32, id: u32, new_pane: PaneId) -> bool {
    match n {
        Node::Pane(p) if *p == target => {
            let old = Node::Pane(*p);
            *n = Node::Split {
                id,
                dir,
                ratio,
                first: Box::new(old),
                second: Box::new(Node::Pane(new_pane)),
            };
            true
        }
        Node::Pane(_) => false,
        Node::Split { first, second, .. } => {
            split_at(first, target, dir, ratio, id, new_pane)
                || split_at(second, target, dir, ratio, id, new_pane)
        }
    }
}

/// Closure returns the node that should take this slot's place: the sibling when the target is
/// found under a split. This is herdr's "no reparenting" trick: dropping a split promotes its
/// surviving child without touching anything else.
fn close_at(n: Node, target: PaneId, closed: &mut bool) -> Node {
    let Node::Split {
        id,
        dir,
        ratio,
        first,
        second,
    } = n
    else {
        return n;
    };
    if matches!(*first, Node::Pane(p) if p == target) {
        *closed = true;
        return *second;
    }
    if matches!(*second, Node::Pane(p) if p == target) {
        *closed = true;
        return *first;
    }
    let first = close_at(*first, target, closed);
    let second = close_at(*second, target, closed);
    Node::Split {
        id,
        dir,
        ratio,
        first: Box::new(first),
        second: Box::new(second),
    }
}

fn set_ratio_at(n: &mut Node, split_id: u32, ratio: f32) {
    if let Node::Split {
        id,
        ratio: r,
        first,
        second,
        ..
    } = n
    {
        if *id == split_id {
            *r = ratio;
            return;
        }
        set_ratio_at(first, split_id, ratio);
        set_ratio_at(second, split_id, ratio);
    }
}

/// The deepest split on `dir`'s axis that contains `focus`, plus which side focus is on (so a
/// resize nudge grows the focused pane rather than the neighbour).
fn deepest_split_touching(n: &Node, focus: PaneId, dir: Dir) -> Option<(u32, f32, f32)> {
    fn contains(n: &Node, id: PaneId) -> bool {
        match n {
            Node::Pane(p) => *p == id,
            Node::Split { first, second, .. } => contains(first, id) || contains(second, id),
        }
    }
    let Node::Split {
        id,
        dir: d,
        ratio,
        first,
        second,
    } = n
    else {
        return None;
    };
    let side = if contains(first, focus) {
        Some(1.0)
    } else if contains(second, focus) {
        Some(-1.0)
    } else {
        None
    };
    let side = side?;
    // Prefer a deeper split on the same axis: it is the one the user is looking at.
    if let Some(inner) = deepest_split_touching(first, focus, dir) {
        return Some(inner);
    }
    if let Some(inner) = deepest_split_touching(second, focus, dir) {
        return Some(inner);
    }
    if *d == dir {
        Some((*id, *ratio, side))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitting_makes_the_new_pane_the_second_child() {
        let mut l = Layout::new(0);
        let a = l.split(0, Dir::Horizontal, 0.5).unwrap();
        let area = Rect::new(0, 0, 101, 20);
        let panes = l.panes(area);
        assert_eq!(panes.len(), 2);
        // 101 wide: 1 divider, 100 usable, 50/50.
        assert_eq!(panes[0].area.width, 50);
        assert_eq!(panes[1].area.x, 51);
        assert_eq!(panes[1].area.width, 50);
        assert_eq!(panes[1].id, a);
        assert_eq!(l.focus(), a, "the new pane takes focus, like herdr");
    }

    #[test]
    fn children_tile_their_parent_exactly() {
        let mut l = Layout::new(0);
        l.split(0, Dir::Horizontal, 0.33);
        l.split(1, Dir::Vertical, 0.7);
        let area = Rect::new(3, 2, 80, 24);
        let panes = l.panes(area);
        let covered: u32 = panes
            .iter()
            .map(|p| p.area.width as u32 * p.area.height as u32)
            .sum();
        let dividers = l.dividers(area);
        let lines: u32 = dividers
            .iter()
            .map(|d| d.line.width as u32 * d.line.height as u32)
            .sum();
        assert_eq!(
            covered + lines,
            area.width as u32 * area.height as u32,
            "panes plus divider lines must fill the parent with no gaps or overlaps"
        );
    }

    #[test]
    fn ratio_is_clamped_and_honoured() {
        let mut l = Layout::new(0);
        l.split(0, Dir::Horizontal, 0.9);
        let area = Rect::new(0, 0, 100, 10);
        let panes = l.panes(area);
        assert!(panes[0].area.width >= 10);
        l.set_ratio(1, 5.0); // absurd
        let panes = l.panes(area);
        assert!(
            panes[1].area.width >= 10,
            "clamped, never a zero-width pane"
        );
    }

    #[test]
    fn closing_promotes_the_sibling_without_reparenting() {
        let mut l = Layout::new(0);
        let b = l.split(0, Dir::Horizontal, 0.5).unwrap();
        let c = l.split(b, Dir::Vertical, 0.5).unwrap();
        assert_eq!(l.pane_count(), 3);
        assert!(l.close(c));
        assert_eq!(l.pane_count(), 2);
        let area = Rect::new(0, 0, 40, 10);
        let panes = l.panes(area);
        assert_eq!(panes.len(), 2);
        assert!(l.close(b));
        assert_eq!(l.pane_count(), 1);
        assert!(!l.close(0), "the last pane cannot be closed");
    }

    #[test]
    fn a_second_drag_starts_from_the_current_ratio() {
        let mut l = Layout::new(0);
        l.split(0, Dir::Horizontal, 0.5);
        l.set_ratio(1, 0.75);
        assert_eq!(l.ratio_of(1), Some(0.75));
        // Dragging again from here must not snap back to the 0.5 that was captured at draw time.
        l.set_ratio(1, l.ratio_of(1).unwrap() - 0.25);
        assert!((l.ratio_of(1).unwrap() - 0.5).abs() < 1e-6);
    }

    #[test]
    fn pane_hit_testing_matches_the_computed_rects() {
        let mut l = Layout::new(0);
        l.split(0, Dir::Horizontal, 0.5);
        let area = Rect::new(0, 0, 41, 10);
        let panes = l.panes(area);
        for p in panes {
            let cx = p.area.x + p.area.width / 2;
            let cy = p.area.y + p.area.height / 2;
            assert_eq!(l.pane_at(area, cx, cy), Some(p.id));
        }
        // The divider column belongs to no pane, so a drag there is unambiguous.
        let d = l.dividers(area)[0];
        assert_eq!(l.pane_at(area, d.line.x, d.line.y + 1), None);
    }
}

#[cfg(test)]
mod nudge_tests {
    use super::*;

    #[test]
    fn nudge_grows_the_first_pane_when_it_has_focus() {
        let mut l = Layout::new(0);
        l.split(0, Dir::Vertical, 0.5);
        l.set_focus(0);
        assert_eq!(l.focused_axis(), Dir::Vertical);
        l.nudge(Dir::Vertical, 0.06);
        let r = l.ratio_of(1).unwrap();
        assert!(r > 0.5 + 0.05, "expected the wall to grow, ratio was {r}");
        // And the pane rectangles should agree.
        let panes = l.panes(Rect::new(0, 0, 40, 100));
        assert!(
            panes[0].area.height > 50,
            "wall pane height {}",
            panes[0].area.height
        );
    }

    #[test]
    fn nudge_shrinks_when_the_second_pane_has_focus() {
        let mut l = Layout::new(0);
        let b = l.split(0, Dir::Vertical, 0.5).unwrap();
        l.set_focus(b);
        l.nudge(Dir::Vertical, 0.06);
        let panes = l.panes(Rect::new(0, 0, 40, 100));
        assert!(
            panes[0].area.height < 50,
            "wall should shrink, got {}",
            panes[0].area.height
        );
    }
}
