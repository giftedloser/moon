//! The pane grid: documents side by side and stacked, as Orbit splits its
//! terminals. Each leaf is a tab (by id); a split holds its children in a
//! row (`Axis::Right`) or a column (`Axis::Down`) with their shares of it.

use super::extras::Axis;
use gpui::{Bounds, Pixels};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub enum Pane {
    Leaf(u64),
    Split {
        axis: Axis,
        children: Vec<Pane>,
        /// Each child's share, summing to 1.
        ratios: Vec<f32>,
    },
}

/// A direction to move the keyboard (or a divider) in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dir {
    Left,
    Right,
    Up,
    Down,
}

impl Dir {
    pub fn axis(self) -> Axis {
        match self {
            Dir::Left | Dir::Right => Axis::Right,
            Dir::Up | Dir::Down => Axis::Down,
        }
    }

    /// +1 toward the right or bottom, -1 toward the left or top.
    pub fn sign(self) -> f32 {
        match self {
            Dir::Right | Dir::Down => 1.0,
            Dir::Left | Dir::Up => -1.0,
        }
    }
}

impl Pane {
    /// The tabs shown, in reading order (left to right, top to bottom).
    pub fn leaves(&self) -> Vec<u64> {
        let mut out = Vec::new();
        self.collect(&mut out);
        out
    }

    fn collect(&self, out: &mut Vec<u64>) {
        match self {
            Pane::Leaf(id) => out.push(*id),
            Pane::Split { children, .. } => children.iter().for_each(|c| c.collect(out)),
        }
    }

    pub fn contains(&self, id: u64) -> bool {
        match self {
            Pane::Leaf(x) => *x == id,
            Pane::Split { children, .. } => children.iter().any(|c| c.contains(id)),
        }
    }

    /// `id`'s share of this node's width and height (0..1 each), from the
    /// ratios alone, so it's right before anything is drawn.
    pub fn share(&self, id: u64) -> Option<(f32, f32)> {
        match self {
            Pane::Leaf(x) => (*x == id).then_some((1.0, 1.0)),
            Pane::Split {
                axis,
                children,
                ratios,
            } => children.iter().zip(ratios).find_map(|(c, r)| {
                let (w, h) = c.share(id)?;
                Some(match axis {
                    Axis::Right => (w * r, h),
                    Axis::Down => (w, h * r),
                })
            }),
        }
    }

    /// Split the pane showing `target` along `axis`, putting `new` after
    /// it. Splitting along a row's own direction adds a sibling and shares
    /// the row out evenly, so splitting again and again tiles instead of
    /// halving the last pane (as Orbit does).
    pub fn split(&mut self, target: u64, axis: Axis, new: u64) -> bool {
        match self {
            Pane::Leaf(x) if *x == target => {
                *self = Pane::Split {
                    axis,
                    children: vec![Pane::Leaf(target), Pane::Leaf(new)],
                    ratios: vec![0.5, 0.5],
                };
                true
            }
            Pane::Leaf(_) => false,
            Pane::Split {
                axis: a,
                children,
                ratios,
            } => {
                if *a == axis {
                    if let Some(i) = children
                        .iter()
                        .position(|c| matches!(c, Pane::Leaf(x) if *x == target))
                    {
                        children.insert(i + 1, Pane::Leaf(new));
                        let n = children.len();
                        *ratios = vec![1.0 / n as f32; n];
                        return true;
                    }
                }
                children
                    .iter_mut()
                    .find(|c| c.contains(target))
                    .is_some_and(|c| c.split(target, axis, new))
            }
        }
    }

    /// Show `new` where `old` is. False when `old` isn't shown.
    pub fn replace(&mut self, old: u64, new: u64) -> bool {
        match self {
            Pane::Leaf(x) if *x == old => {
                *x = new;
                true
            }
            Pane::Leaf(_) => false,
            Pane::Split { children, .. } => children.iter_mut().any(|c| c.replace(old, new)),
        }
    }

    /// Remove the pane showing `id`; its space goes to its neighbours, and a
    /// split left with one child becomes that child. False when nothing
    /// would be left.
    pub fn remove(&mut self, id: u64) -> bool {
        match self {
            Pane::Leaf(x) => *x != id,
            Pane::Split {
                children, ratios, ..
            } => {
                if let Some(i) = children
                    .iter()
                    .position(|c| matches!(c, Pane::Leaf(x) if *x == id))
                {
                    let freed = ratios.remove(i);
                    children.remove(i);
                    let total: f32 = ratios.iter().sum();
                    if total > 0.0 {
                        for r in ratios.iter_mut() {
                            *r += freed * (*r / total);
                        }
                    }
                } else if let Some(c) = children.iter_mut().find(|c| c.contains(id)) {
                    if !c.remove(id) {
                        return false;
                    }
                }
                if children.is_empty() {
                    return false;
                }
                if children.len() == 1 {
                    *self = children.remove(0);
                }
                true
            }
        }
    }

    /// Move the divider beside `id` along `axis` by `step` (a share of the
    /// split): the one on the `dir` side (+1 right or down), or the other
    /// one at an edge. The innermost split along that axis moves. False when
    /// there's no divider to move.
    pub fn nudge(&mut self, id: u64, axis: Axis, dir: f32, step: f32) -> bool {
        let Pane::Split {
            axis: a,
            children,
            ratios,
        } = self
        else {
            return false;
        };
        let Some(i) = children.iter().position(|c| c.contains(id)) else {
            return false;
        };
        if children[i].nudge(id, axis, dir, step) {
            return true;
        }
        let n = children.len();
        if *a != axis || n < 2 {
            return false;
        }
        let d = if dir > 0.0 {
            if i + 1 < n {
                i
            } else {
                i - 1
            }
        } else if i > 0 {
            i - 1
        } else {
            i
        };
        let pair = ratios[d] + ratios[d + 1];
        let new = (ratios[d] + dir * step).clamp(0.05, pair - 0.05);
        ratios[d] = new;
        ratios[d + 1] = pair - new;
        true
    }

    /// The split at `path` (child indexes from this node).
    pub fn at_path(&mut self, path: &[usize]) -> Option<&mut Pane> {
        let mut node = self;
        for &i in path {
            match node {
                Pane::Split { children, .. } => node = children.get_mut(i)?,
                Pane::Leaf(_) => return None,
            }
        }
        Some(node)
    }

    /// The narrowest this grid can be drawn with every pane at least
    /// `min_doc` wide and `divider` between neighbours.
    pub fn min_width(&self, min_doc: f32, divider: f32) -> f32 {
        match self {
            Pane::Leaf(_) => min_doc,
            Pane::Split { axis, children, .. } => {
                let widths = children.iter().map(|c| c.min_width(min_doc, divider));
                match axis {
                    Axis::Right => widths.sum::<f32>() + divider * (children.len() as f32 - 1.0),
                    Axis::Down => widths.fold(0.0, f32::max),
                }
            }
        }
    }
}

/// The nearest pane in `dir` from `from`, by where the panes were last
/// drawn; panes lined up with `from` win over ones further across.
pub fn neighbor(
    leaves: &[u64],
    from: u64,
    dir: Dir,
    bounds: &HashMap<u64, Bounds<Pixels>>,
) -> Option<u64> {
    let src = *bounds.get(&from)?;
    let c = src.center();
    let slack = gpui::px(2.0);
    leaves
        .iter()
        .filter(|id| **id != from)
        .filter_map(|id| {
            let b = *bounds.get(id)?;
            let beyond = match dir {
                Dir::Left => b.right() <= src.left() + slack,
                Dir::Right => b.left() >= src.right() - slack,
                Dir::Up => b.bottom() <= src.top() + slack,
                Dir::Down => b.top() >= src.bottom() - slack,
            };
            if !beyond {
                return None;
            }
            let o = b.center();
            let (dx, dy) = (f32::from(o.x - c.x).abs(), f32::from(o.y - c.y).abs());
            let d = match dir {
                Dir::Left | Dir::Right => dx + dy * 2.0,
                Dir::Up | Dir::Down => dy + dx * 2.0,
            };
            Some((d, *id))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, id)| id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> Pane {
        let mut p = Pane::Leaf(1);
        assert!(p.split(1, Axis::Right, 2));
        assert!(p.split(2, Axis::Down, 3));
        p
    }

    #[test]
    fn splitting_again_builds_a_grid() {
        let p = grid();
        assert_eq!(p.leaves(), vec![1, 2, 3]);
        assert_eq!(p.share(1), Some((0.5, 1.0)));
        assert_eq!(p.share(3), Some((0.5, 0.5)));
    }

    #[test]
    fn same_direction_splits_share_the_row_evenly() {
        let mut p = Pane::Leaf(1);
        p.split(1, Axis::Right, 2);
        p.split(2, Axis::Right, 3);
        assert_eq!(p.leaves(), vec![1, 2, 3]);
        let (w, _) = p.share(3).unwrap();
        assert!((w - 1.0 / 3.0).abs() < 1e-6);
    }

    #[test]
    fn removing_a_pane_gives_its_space_back() {
        let mut p = grid();
        assert!(p.remove(3));
        assert_eq!(p.leaves(), vec![1, 2]);
        assert_eq!(p.share(2), Some((0.5, 1.0)));
        assert!(p.remove(2));
        assert_eq!(p, Pane::Leaf(1));
        assert!(!p.remove(1));
    }

    #[test]
    fn replacing_keeps_the_place() {
        let mut p = grid();
        assert!(p.replace(2, 9));
        assert_eq!(p.leaves(), vec![1, 9, 3]);
        assert!(!p.replace(7, 8));
    }

    #[test]
    fn nudging_moves_the_nearest_divider() {
        let mut p = grid();
        assert!(p.nudge(1, Axis::Right, 1.0, 0.1));
        let (w, _) = p.share(1).unwrap();
        assert!((w - 0.6).abs() < 1e-6);
        // No row divider beside pane 1 in a column direction.
        assert!(!p.nudge(1, Axis::Down, 1.0, 0.1));
        assert!(p.nudge(3, Axis::Down, -1.0, 0.1));
    }

    #[test]
    fn the_grid_knows_how_narrow_it_can_get() {
        let p = grid();
        assert_eq!(p.min_width(300.0, 10.0), 610.0);
    }

    #[test]
    fn neighbours_are_found_by_where_panes_are() {
        let b = |x: f32, y: f32, w: f32, h: f32| {
            Bounds::new(
                gpui::point(gpui::px(x), gpui::px(y)),
                gpui::size(gpui::px(w), gpui::px(h)),
            )
        };
        let bounds: HashMap<u64, Bounds<Pixels>> = [
            (1, b(0., 0., 100., 200.)),
            (2, b(100., 0., 100., 100.)),
            (3, b(100., 100., 100., 100.)),
        ]
        .into_iter()
        .collect();
        let leaves = [1, 2, 3];
        assert_eq!(neighbor(&leaves, 1, Dir::Right, &bounds), Some(2));
        assert_eq!(neighbor(&leaves, 3, Dir::Up, &bounds), Some(2));
        assert_eq!(neighbor(&leaves, 3, Dir::Left, &bounds), Some(1));
        assert_eq!(neighbor(&leaves, 1, Dir::Left, &bounds), None);
    }
}
