//! Squarified treemap layout (Bruls, Huizing, van Wijk). Geometry only.

use crate::tree::{NodeId, Tree};

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Rect { x, y, w, h }
    }
    pub fn area(&self) -> f32 {
        self.w * self.h
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileKind {
    /// A folder. `header` leaves room for a name. `open` means its contents
    /// are drawn on top; otherwise it was too small for that.
    Folder { header: bool, open: bool },
    File,
    /// Everything in the folder too small to draw separately.
    Rest,
}

#[derive(Clone, Copy, Debug)]
pub struct Tile {
    /// For [`TileKind::Rest`], the folder the small items are in.
    pub node: NodeId,
    pub rect: Rect,
    pub depth: u16,
    /// Which child of the root this belongs to, for colouring.
    pub branch: u16,
    pub kind: TileKind,
}

pub const HEADER: f32 = 16.0;
const PAD: f32 = 2.0;
/// Below this many square points a tile can't be seen or clicked.
const MIN_AREA: f32 = 24.0;

/// Splits `rect` into areas proportional to `sizes`, which must be sorted
/// largest first and all positive.
pub fn squarify(sizes: &[f64], rect: Rect) -> Vec<Rect> {
    let total: f64 = sizes.iter().sum();
    if total <= 0.0 || rect.w <= 0.0 || rect.h <= 0.0 {
        return vec![Rect { w: 0.0, h: 0.0, ..rect }; sizes.len()];
    }
    let scale = f64::from(rect.w) * f64::from(rect.h) / total;
    let (mut x, mut y, mut w, mut h) = (f64::from(rect.x), f64::from(rect.y), f64::from(rect.w), f64::from(rect.h));
    let mut out = Vec::with_capacity(sizes.len());
    let mut rest = sizes;
    while !rest.is_empty() {
        let side = w.min(h).max(f64::MIN_POSITIVE);
        // Grow the row while its worst aspect ratio keeps improving.
        let largest = rest[0] * scale;
        let (mut sum, mut count, mut worst) = (0.0, 0, f64::INFINITY);
        for s in rest {
            let area = s * scale;
            let new_sum = sum + area;
            let ratio = |a: f64| {
                let r = side * side * a / (new_sum * new_sum);
                r.max(1.0 / r)
            };
            let new_worst = ratio(largest).max(ratio(area));
            if new_worst > worst {
                break;
            }
            (sum, worst) = (new_sum, new_worst);
            count += 1;
        }
        let thick = sum / side;
        let mut along = 0.0;
        for s in &rest[..count] {
            let len = s * scale / thick;
            let r = if w >= h { (x, y + along, thick, len) } else { (x + along, y, len, thick) };
            out.push(Rect::new(r.0 as f32, r.1 as f32, r.2 as f32, r.3 as f32));
            along += len;
        }
        if w >= h {
            x += thick;
            w -= thick;
        } else {
            y += thick;
            h -= thick;
        }
        rest = &rest[count..];
    }
    out
}

/// Tiles for `root` filling `rect`, parents before the things inside them.
pub fn layout(tree: &Tree, root: NodeId, rect: Rect) -> Vec<Tile> {
    let mut tiles = Vec::new();
    fill(tree, root, rect, 0, 0, &mut tiles);
    tiles
}

fn fill(tree: &Tree, folder: NodeId, rect: Rect, depth: u16, branch: u16, tiles: &mut Vec<Tile>) {
    let children = tree.children_by_size(folder);
    let total: f64 = children.iter().map(|&c| tree.node(c).alloc as f64).sum();
    if total <= 0.0 || rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    let per_byte = f64::from(rect.area()) / total;
    let visible = children.partition_point(|&c| tree.node(c).alloc as f64 * per_byte >= f64::from(MIN_AREA));
    let mut sizes: Vec<f64> = children[..visible].iter().map(|&c| tree.node(c).alloc as f64).collect();
    let rest: f64 = children[visible..].iter().map(|&c| tree.node(c).alloc as f64).sum();
    // Put the leftovers where they belong in size order.
    let rest_at = (rest > 0.0).then(|| {
        let i = sizes.partition_point(|&s| s >= rest);
        sizes.insert(i, rest);
        i
    });

    for (i, r) in squarify(&sizes, rect).into_iter().enumerate() {
        let index = match rest_at {
            Some(at) if i == at => {
                let branch = if depth == 0 { u16::MAX } else { branch };
                tiles.push(Tile { node: folder, rect: r, depth, branch, kind: TileKind::Rest });
                continue;
            }
            Some(at) if i > at => i - 1,
            _ => i,
        };
        let node = children[index];
        let branch = if depth == 0 { tree.scan_index(node).min(u32::from(u16::MAX) - 1) as u16 } else { branch };
        if !tree.node(node).is_dir() {
            tiles.push(Tile { node, rect: r, depth, branch, kind: TileKind::File });
            continue;
        }
        let header = r.w > 48.0 && r.h > HEADER * 2.0;
        let top = if header { HEADER } else { PAD };
        let inner = Rect::new(r.x + PAD, r.y + top, r.w - 2.0 * PAD, r.h - top - PAD);
        let open = inner.w > 4.0 && inner.h > 4.0;
        tiles.push(Tile { node, rect: r, depth, branch, kind: TileKind::Folder { header, open } });
        if open {
            fill(tree, node, inner, depth + 1, branch, tiles);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect { x: 10.0, y: 20.0, w: 600.0, h: 400.0 };

    fn inside(r: &Rect, outer: &Rect) -> bool {
        let e = 0.05;
        r.x >= outer.x - e && r.y >= outer.y - e && r.x + r.w <= outer.x + outer.w + e && r.y + r.h <= outer.y + outer.h + e
    }

    fn overlap(a: &Rect, b: &Rect) -> f32 {
        let w = (a.x + a.w).min(b.x + b.w) - a.x.max(b.x);
        let h = (a.y + a.h).min(b.y + b.h) - a.y.max(b.y);
        w.max(0.0) * h.max(0.0)
    }

    #[test]
    fn fills_the_area_proportionally_without_overlap() {
        for sizes in [vec![1.0], vec![6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0], (1..=60).rev().map(|i| (i * i) as f64).collect()] {
            let total: f64 = sizes.iter().sum();
            let rects = squarify(&sizes, AREA);
            assert_eq!(rects.len(), sizes.len());
            for (i, (r, s)) in rects.iter().zip(&sizes).enumerate() {
                assert!(inside(r, &AREA), "{r:?}");
                let want = (s / total) as f32 * AREA.area();
                assert!((r.area() - want).abs() < want * 0.02 + 0.5, "{} vs {want}", r.area());
                assert!(rects[..i].iter().all(|o| overlap(o, r) < 0.5));
            }
        }
    }

    #[test]
    fn rectangles_are_roughly_square() {
        let rects = squarify(&[6.0, 6.0, 4.0, 3.0, 2.0, 2.0, 1.0], AREA);
        assert!(rects.iter().all(|r| (r.w / r.h).max(r.h / r.w) < 4.0), "{rects:?}");
    }

    #[test]
    fn nothing_to_draw() {
        assert!(squarify(&[], AREA).is_empty());
        assert_eq!(squarify(&[1.0], Rect::default())[0].area(), 0.0);
    }

    #[test]
    fn small_items_are_merged() {
        use crate::tree::{Entry, tests::root};
        let mut items = vec![Entry::file("big", 1_000_000)];
        items.extend((0..5000).map(|i| Entry::file(&format!("tiny{i}"), 1)));
        let t = Tree::new(root(), Entry::dir("", vec![Entry::dir("d", items)]));
        let tiles = layout(&t, Tree::ROOT, AREA);
        assert_eq!(tiles.len(), 3, "folder, big file, leftovers");
        assert!(tiles.iter().any(|t| t.kind == TileKind::Rest));
        assert!(tiles.iter().all(|t| inside(&t.rect, &AREA)));
    }
}
