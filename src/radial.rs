//! Circular ("向四周") arrangement.
//!
//! The root sits in the middle and every depth owns a ring. A card hangs just
//! outside its ring, so the inner edge of each label follows a clean circle and
//! links leave the parent along straight rays. Around a ring, cards are spread
//! so that the visible gap between neighbours is even: wide labels near the top
//! and bottom need more angle than the stacked ones at the sides. Children fan
//! out inside their parent's wedge on the next ring, rings only grow as far as
//! needed to keep every label clear, and crowded levels are split over several
//! tracks (rings) so hundreds of items stay bounded.
use super::*;
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// Clear space kept between two cards.
pub const CLEARANCE: f32 = 22.;
/// Minimum length of the visible link between a parent and its child.
pub const LINK: f32 = 58.;
/// Clear space between the root card and the first ring.
const HUB: f32 = 50.;
/// Distance between neighbouring tracks of one crowded level.
const TRACK_GAP: f32 = 34.;
const GROW: f32 = 6.;
/// Outward step while a card looks for a free spot.
const STEP: f32 = 6.;
/// Soft capacity of the first ring.
const FIRST_RING: usize = 22;
const MAX_TRACKS: usize = 40;
/// Ring length one card needs on a crowded first level.
const PITCH: f32 = 105.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub hw: f32,
    pub hh: f32,
}
impl Rect {
    fn near(&self, other: &Rect, gap: f32) -> bool {
        (self.x - other.x).abs() < self.hw + other.hw + gap
            && (self.y - other.y).abs() < self.hh + other.hh + gap
    }
}

/// Anchor ellipse of one ring. Cards hang outside it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    pub rx: f32,
    pub ry: f32,
}
impl Ring {
    /// Distance from the centre to the ring along the ray at `phi`.
    pub fn radius(&self, phi: f32) -> f32 {
        let (s, c) = phi.sin_cos();
        (c * c / (self.rx * self.rx) + s * s / (self.ry * self.ry))
            .sqrt()
            .recip()
    }
    fn rect(&self, phi: f32, height: f32) -> Rect {
        let (s, c) = phi.sin_cos();
        let r = self.radius(phi);
        let reach = reach(c, s, height);
        Rect {
            x: c * (r + reach),
            y: s * (r + reach),
            hw: W / 2.,
            hh: height / 2.,
        }
    }
    fn grown(&self, by: f32) -> Ring {
        Ring {
            rx: self.rx + by,
            ry: self.ry + by,
        }
    }
    fn track(&self) -> Ring {
        Ring {
            rx: self.rx + W + TRACK_GAP,
            ry: self.ry + H + TRACK_GAP,
        }
    }
}

/// Distance from a card centre to its edge when leaving along `(ux, uy)`.
pub fn reach(ux: f32, uy: f32, height: f32) -> f32 {
    let k = (ux.abs() / (W / 2.)).max(uy.abs() / (height / 2.));
    if k == 0. { 0. } else { 1. / k }
}

/// Uniform grid so that placing hundreds of cards stays close to linear.
struct Grid {
    cells: std::collections::HashMap<(i32, i32), Vec<usize>>,
}
const CELL: f32 = 180.;
impl Grid {
    fn span(r: &Rect, gap: f32) -> (i32, i32, i32, i32) {
        let f = |v: f32| (v / CELL).floor() as i32;
        (
            f(r.x - r.hw - gap),
            f(r.x + r.hw + gap),
            f(r.y - r.hh - gap),
            f(r.y + r.hh + gap),
        )
    }
    fn insert(&mut self, id: usize, r: &Rect) {
        let (x0, x1, y0, y1) = Self::span(r, 0.);
        for gx in x0..=x1 {
            for gy in y0..=y1 {
                self.cells.entry((gx, gy)).or_default().push(id);
            }
        }
    }
    /// Does `r` clash with a placed card? The parent gets a wider berth.
    fn clashes(&self, r: &Rect, rects: &[Rect], parent: Option<usize>) -> bool {
        let (x0, x1, y0, y1) = Self::span(r, LINK);
        for gx in x0..=x1 {
            for gy in y0..=y1 {
                for &id in self.cells.get(&(gx, gy)).into_iter().flatten() {
                    let gap = if Some(id) == parent { LINK } else { CLEARANCE };
                    if r.near(&rects[id], gap) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// Final geometry of a card in pixels, relative to the root centre.
#[derive(Clone, Copy, Debug)]
pub struct Place {
    pub rect: Rect,
    /// Angle of the ray the card sits on, in radians (0 = right, clockwise).
    pub angle: f32,
    /// Index into `Layout::rings`, `None` for the root.
    pub ring: Option<usize>,
    /// Wedge owned by the card, in the same unwrapped angle range as `angle`.
    pub sector: (f32, f32),
}
/// What a drawn card needs to know about its place on the circle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Polar {
    pub angle: f32,
    pub sector: (f32, f32),
    pub ring: Ring,
}
#[derive(Clone, Debug)]
pub struct Layout {
    pub places: Vec<Place>,
    pub rings: Vec<Ring>,
}

/// Smallest extra angle after `phi` from which a card of height `next` stays
/// clear of one of height `this`, however much further round it goes (up to
/// half a turn). `None` when the ring is too small for that.
fn advance(ring: &Ring, phi: f32, this: f32, next: f32, gap: f32) -> Option<f32> {
    const SCAN: f32 = 0.02;
    let a = ring.rect(phi, this);
    let near = |d: f32| a.near(&ring.rect(phi + d, next), gap);
    if near(PI) {
        return None;
    }
    // Wide labels near the poles can clear each other for a moment and then
    // meet again, so look for the last angle that is still too close.
    let mut last = 0f32;
    let mut d = SCAN;
    while d < PI {
        if near(d) {
            last = d;
        }
        d += SCAN;
    }
    let (mut lo, mut hi) = (last, (last + SCAN).min(PI));
    for _ in 0..10 {
        let mid = (lo + hi) / 2.;
        if near(mid) { lo = mid } else { hi = mid }
    }
    Some(hi)
}

/// Lays the items of the first ring out one after another with the same
/// visible gap between every pair of neighbours (a little wider next to
/// heavier subtrees), as wide as the ring allows. `None` when even the
/// smallest gap does not fit.
fn pack(ring: &Ring, start: f32, heights: &[f32], weights: &[f32]) -> Option<Vec<f32>> {
    let n = heights.len();
    if n == 0 {
        return Some(vec![]);
    }
    if n == 1 {
        return Some(vec![start]);
    }
    let walk = |gap: f32| -> Option<(Vec<f32>, f32)> {
        let mut phis = vec![start];
        let mut end = start;
        for i in 0..n {
            let j = (i + 1) % n;
            let wide = gap * (weights[i] + weights[j]) / 2.;
            end = phis[i] + advance(ring, phis[i], heights[i], heights[j], wide)?;
            if i + 1 < n {
                phis.push(end);
            }
        }
        Some((phis, end - start - TAU))
    };
    if walk(CLEARANCE)?.1 > 0. {
        return None;
    }
    let (mut lo, mut hi) = (CLEARANCE, 1200f32);
    for _ in 0..16 {
        let mid = (lo + hi) / 2.;
        match walk(mid) {
            Some((_, over)) if over <= 0. => lo = mid,
            _ => hi = mid,
        }
    }
    walk(lo).map(|(phis, _)| phis)
}

/// Rows between stacked cards of one group.
const ROW: f32 = 14.;
/// Cards per column before a group continues in another column.
const PER_COLUMN: usize = 10;

/// Hangs the children of a folder as tidy columns on the outer side of their
/// parent (left or right, whichever faces away from the root) and pushes the
/// whole block outward until it is clear of everything already placed.
fn hang(
    parent: &Rect,
    kids: &[usize],
    heights: &[f32],
    clashes: impl Fn(&Rect) -> bool,
) -> Vec<Rect> {
    let m = kids.len();
    let per = if m > PER_COLUMN + 2 { PER_COLUMN } else { m };
    let phi = parent.y.atan2(parent.x);
    let (s, c) = phi.sin_cos();
    let side = if c >= 0. { 1. } else { -1. };
    let column_height = |column: usize| -> f32 {
        let rows = column * per..((column + 1) * per).min(m);
        rows.clone().map(|j| heights[kids[j]]).sum::<f32>()
            + (rows.len().saturating_sub(1)) as f32 * ROW
    };
    let mut rects = Vec::with_capacity(m);
    for (j, &kid) in kids.iter().enumerate() {
        let column = j / per;
        let h = heights[kid];
        let above: f32 = (column * per..j).map(|i| heights[kids[i]] + ROW).sum();
        // Lean away from the centre so the block grows outward, never further
        // than keeps the parent level with the block.
        let lean = s * (column_height(0) / 2. - parent.hh).max(0.);
        rects.push(Rect {
            x: parent.x + side * (W + LINK + column as f32 * (W + CLEARANCE + 16.)),
            y: parent.y + above + h / 2. - column_height(column) / 2. + lean,
            hw: W / 2.,
            hh: h / 2.,
        });
    }
    // The bound only guards against a bug: a free spot always exists further out.
    for _ in 0..20_000 {
        if rects.iter().all(|r| !clashes(r)) {
            break;
        }
        for r in &mut rects {
            r.x += side * STEP;
        }
    }
    rects
}

/// Turn `parent` links and card heights into positions. Parents must precede
/// their children, which the preorder in `layout_preview` guarantees.
/// Layouts worth keeping: the map asks for the same one every frame while the
/// user pans or zooms, and solving it takes milliseconds.
const REMEMBERED: usize = 4;
type Memory = Vec<(Vec<Option<usize>>, Vec<f32>, Layout)>;
thread_local! {
    static MEMORY: std::cell::RefCell<Memory> = const { std::cell::RefCell::new(Vec::new()) };
}

/// `solve`, remembering the last few answers (it only depends on its inputs).
pub fn place(parents: &[Option<usize>], heights: &[f32]) -> Layout {
    MEMORY.with(|memory| {
        let mut memory = memory.borrow_mut();
        if let Some(at) = memory
            .iter()
            .position(|(p, h, _)| p == parents && h == heights)
        {
            // Most recent first.
            let hit = memory.remove(at);
            let layout = hit.2.clone();
            memory.insert(0, hit);
            return layout;
        }
        let layout = solve(parents, heights);
        memory.insert(0, (parents.to_vec(), heights.to_vec(), layout.clone()));
        memory.truncate(REMEMBERED);
        layout
    })
}

fn solve(parents: &[Option<usize>], heights: &[f32]) -> Layout {
    let n = parents.len();
    let root = Place {
        rect: Rect {
            x: 0.,
            y: 0.,
            hw: W / 2.,
            hh: heights.first().map_or(H, |h| h / 2.),
        },
        angle: -FRAC_PI_2,
        ring: None,
        sector: (-FRAC_PI_2 - PI, -FRAC_PI_2 + PI),
    };
    let mut out = vec![root; n];
    let mut layout = Layout {
        places: vec![],
        rings: vec![],
    };
    if n <= 1 {
        layout.places = out;
        return layout;
    }
    let mut children = vec![Vec::new(); n];
    let mut depth = vec![0usize; n];
    for i in 1..n {
        let p = parents[i].unwrap_or(0);
        children[p].push(i);
        depth[i] = depth[p] + 1;
    }
    // A folder with many children claims a wider wedge, but not proportionally
    // wider, so its siblings stay readable.
    let mut weight = vec![1f32; n];
    for i in (0..n).rev() {
        if !children[i].is_empty() {
            let sum: f32 = children[i].iter().map(|&c| weight[c]).sum();
            weight[i] = 1. + 0.45 * (sum - 1.);
        }
    }
    let levels = *depth.iter().max().unwrap();
    let mut by_level = vec![Vec::new(); levels + 1];
    for i in 1..n {
        by_level[depth[i]].push(i);
    }
    let mut rects = vec![out[0].rect; n];
    let mut grid = Grid {
        cells: Default::default(),
    };
    grid.insert(0, &rects[0]);
    let hub = Ring {
        rx: W / 2. + HUB,
        ry: W / 2. + HUB,
    };
    for level in 1..=levels {
        let nodes = &by_level[level];
        // Wedges and the ideal angle of every node on this level.
        let mut targets = vec![0f32; n];
        let mut slots: Vec<(usize, f32, f32)> = vec![];
        if level == 1 {
            slots.push((0, 0., 0.));
        } else {
            for &p in &by_level[level - 1] {
                slots.push((p, out[p].sector.0, out[p].sector.1));
            }
        }
        for &(p, lo, hi) in &slots {
            let kids = &children[p];
            if kids.is_empty() {
                continue;
            }
            let total: f32 = kids.iter().map(|&c| weight[c]).sum();
            let (mut cursor, width) = if p == 0 {
                let unit = TAU / total;
                let first = weight[kids[0]] * unit;
                let shift = match kids.len() {
                    2 => FRAC_PI_2,
                    4 => PI / 4.,
                    _ => 0.,
                };
                (-FRAC_PI_2 - first / 2. + shift, TAU)
            } else {
                (lo, hi - lo)
            };
            for &c in kids {
                let share = weight[c] / total * width;
                targets[c] = cursor + share / 2.;
                out[c].sector = (cursor, cursor + share);
                cursor += share;
            }
        }
        if level == 1 {
            // Outer tracks are longer, so they take proportionally more cards.
            let radius = |t: usize| hub.rx + t as f32 * (W + TRACK_GAP);
            let mut tracks = 1;
            let mut room = FIRST_RING as f32;
            while room < nodes.len() as f32 && tracks < MAX_TRACKS {
                room += TAU * (radius(tracks) + 60.) / PITCH;
                tracks += 1;
            }
            let mut groups = vec![Vec::new(); tracks];
            for &i in nodes {
                let fullest = (0..tracks)
                    .min_by(|&a, &b| {
                        let load = |t: usize| (groups[t].len() + 1) as f32 / radius(t);
                        load(a).total_cmp(&load(b))
                    })
                    .unwrap();
                groups[fullest].push(i);
            }
            let mut ring = hub;
            for (t, group) in groups.into_iter().enumerate() {
                if group.is_empty() {
                    continue;
                }
                if t > 0 {
                    ring = ring.track();
                }
                let tall: Vec<f32> = group.iter().map(|&i| heights[i]).collect();
                let weights: Vec<f32> = group.iter().map(|&i| weight[i]).collect();
                let stagger = t as f32 / tracks as f32 * TAU / group.len() as f32;
                let start = targets[group[0]] + stagger;
                let phis = loop {
                    if let Some(phis) = pack(&ring, start, &tall, &weights) {
                        // Siblings on this track never clash with each other; the
                        // grid only knows the root and earlier tracks.
                        let fits = group.iter().zip(&phis).all(|(&i, &phi)| {
                            !grid.clashes(&ring.rect(phi, heights[i]), &rects, parents[i])
                        });
                        if fits {
                            break phis;
                        }
                    }
                    ring = ring.grown(GROW);
                };
                layout.rings.push(ring);
                for (&i, &phi) in group.iter().zip(&phis) {
                    let rect = ring.rect(phi, heights[i]);
                    rects[i] = rect;
                    grid.insert(i, &rect);
                    out[i].rect = rect;
                    out[i].angle = phi;
                    out[i].ring = Some(layout.rings.len() - 1);
                }
            }
        } else {
            for &(p, _, _) in &slots {
                let kids = &children[p];
                if kids.is_empty() {
                    continue;
                }
                let shifted = hang(&out[p].rect, kids, heights, |rect: &Rect| {
                    grid.clashes(rect, &rects, Some(p))
                });
                for (&c, rect) in kids.iter().zip(shifted) {
                    rects[c] = rect;
                    grid.insert(c, &rect);
                    out[c].rect = rect;
                    out[c].angle = rect.y.atan2(rect.x);
                    out[c].ring = out[p].ring;
                }
            }
        }
        // Settle every wedge on the angles the cards really ended up at, so
        // the next level fans out around them.
        let mut order = nodes.clone();
        order.sort_by(|&a, &b| out[a].angle.total_cmp(&out[b].angle));
        for (k, &i) in order.iter().enumerate() {
            let prev = order[(k + order.len() - 1) % order.len()];
            let next = order[(k + 1) % order.len()];
            let before = out[prev].angle + if k == 0 { -TAU } else { 0. };
            let after = out[next].angle + if k + 1 == order.len() { TAU } else { 0. };
            out[i].sector = if order.len() == 1 {
                (out[i].angle - PI, out[i].angle + PI)
            } else {
                ((before + out[i].angle) / 2., (after + out[i].angle) / 2.)
            };
        }
    }
    layout.places = out;
    layout
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `shape[i]` is how many children the i-th root child has.
    fn tree(shape: &[usize]) -> (Vec<Option<usize>>, Vec<f32>) {
        let mut parents = vec![None];
        let mut heights = vec![H];
        for &kids in shape {
            let id = parents.len();
            parents.push(Some(0));
            heights.push(if kids > 0 { H } else { SHORT_H });
            for _ in 0..kids {
                parents.push(Some(id));
                heights.push(SHORT_H);
            }
        }
        (parents, heights)
    }
    fn flat(count: usize) -> (Vec<Option<usize>>, Vec<f32>) {
        // Every third item is a folder, like a typical directory.
        let shape: Vec<usize> = (0..count).map(|_| 0).collect();
        let (parents, mut heights) = tree(&shape);
        for (i, h) in heights.iter_mut().enumerate().skip(1) {
            *h = if i % 3 == 0 { H } else { SHORT_H };
        }
        (parents, heights)
    }
    fn assert_clear(layout: &Layout, parents: &[Option<usize>]) {
        let cards = &layout.places;
        for (i, a) in cards.iter().enumerate() {
            for (j, b) in cards.iter().enumerate().take(i) {
                let gap = if parents[i] == Some(j) || parents[j] == Some(i) {
                    LINK
                } else if parents[i] == parents[j] && parents[i] != Some(0) {
                    ROW
                } else {
                    CLEARANCE
                };
                assert!(
                    !a.rect.near(&b.rect, gap - 0.01),
                    "cards {j} and {i} are too close: {:?} {:?}",
                    b.rect,
                    a.rect
                );
            }
        }
    }

    #[::core::prelude::v1::test]
    fn labels_never_overlap_at_any_count() {
        for count in [0, 1, 2, 3, 4, 5, 6, 7, 9, 12, 13, 21, 22, 23, 45, 100, 400] {
            let (parents, heights) = flat(count);
            let layout = place(&parents, &heights);
            assert_eq!(layout.places.len(), count + 1);
            assert_clear(&layout, &parents);
        }
    }

    #[::core::prelude::v1::test]
    fn expanded_folders_keep_clear_of_everything() {
        for shape in [
            vec![0, 0, 4, 0, 0, 0, 7, 0, 0, 0, 0, 0],
            vec![6; 12],
            vec![30],
            vec![0, 25, 0, 25, 0, 25],
            vec![
                3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3, 3,
            ],
        ] {
            let (parents, heights) = tree(&shape);
            assert_clear(&place(&parents, &heights), &parents);
        }
    }

    #[::core::prelude::v1::test]
    fn first_level_sits_on_clean_rings_in_order() {
        for count in [3, 8, 12, 20] {
            let (parents, heights) = flat(count);
            let layout = place(&parents, &heights);
            assert_eq!(layout.rings.len(), 1, "{count} items use one ring");
            let ring = layout.rings[0];
            assert_eq!(ring.rx, ring.ry, "the first ring is a circle");
            let mut last = f32::MIN;
            for (card, h) in layout.places.iter().zip(&heights).skip(1) {
                // The inner edge of the label touches the ring.
                let (s, c) = card.angle.sin_cos();
                let inner =
                    (card.rect.x - c * reach(c, s, *h)).hypot(card.rect.y - s * reach(c, s, *h));
                assert!((inner - ring.radius(card.angle)).abs() < 0.5);
                assert!(card.angle > last, "angles ascend around the circle");
                last = card.angle;
            }
            assert!(last - layout.places[1].angle < TAU);
        }
    }

    #[::core::prelude::v1::test]
    fn gaps_between_neighbours_are_even() {
        for count in [9, 12, 16, 20] {
            let (parents, heights) = flat(count);
            let layout = place(&parents, &heights);
            let cards = &layout.places[1..];
            let mut sides: Vec<f32> = vec![];
            for pair in cards.windows(2) {
                let (a, b) = (&pair[0], &pair[1]);
                let gap = (a.rect.y - b.rect.y).abs() - (a.rect.hh + b.rect.hh);
                assert!(
                    gap.max((a.rect.x - b.rect.x).abs() - W) >= CLEARANCE - 0.5,
                    "{count}: neighbours are too close"
                );
                // Neighbours that stack one above the other share a column.
                if (a.rect.x - b.rect.x).abs() < 120. && a.angle.cos().abs() > 0.6 {
                    sides.push(gap);
                }
            }
            let min = sides.iter().copied().fold(f32::MAX, f32::min);
            let max = sides.iter().copied().fold(f32::MIN, f32::max);
            assert!(!sides.is_empty(), "{count}: no stacked labels");
            assert!(
                max - min < 12.,
                "{count}: stacked gaps vary from {min} to {max}"
            );
        }
    }

    #[::core::prelude::v1::test]
    fn children_hang_beside_their_parent_and_farther_out() {
        let (parents, heights) = tree(&[0, 0, 5, 0, 8, 0, 0]);
        let layout = place(&parents, &heights);
        let centre = |i: usize| layout.places[i].rect.x.hypot(layout.places[i].rect.y);
        for (i, parent) in parents.iter().enumerate().skip(1) {
            let p = parent.unwrap();
            if p != 0 {
                assert!(centre(i) > centre(p), "{i} lies beyond its parent");
                let (a, b) = (&layout.places[i].rect, &layout.places[p].rect);
                assert!(
                    (a.x - b.x).abs() >= W + LINK - 0.5,
                    "children sit to the side"
                );
            }
        }
        // Siblings of one folder form a column.
        let kids: Vec<_> = (0..parents.len())
            .filter(|&i| parents[i] == Some(3))
            .map(|i| layout.places[i].rect)
            .collect();
        assert_eq!(kids.len(), 5);
        assert!(kids.windows(2).all(|w| w[0].x == w[1].x && w[0].y < w[1].y));
    }

    #[::core::prelude::v1::test]
    fn wedges_tile_the_circle() {
        let (parents, heights) = tree(&[0, 3, 0, 0, 5, 0, 0, 0]);
        let layout = place(&parents, &heights);
        let wedges: f32 = parents
            .iter()
            .zip(&layout.places)
            .filter(|(p, _)| **p == Some(0))
            .map(|(_, p)| p.sector.1 - p.sector.0)
            .sum();
        assert!((wedges - TAU).abs() < 1e-3, "{wedges}");
        for (p, at) in parents.iter().zip(&layout.places).skip(1) {
            if *p == Some(0) {
                assert!(at.sector.0 < at.angle && at.angle < at.sector.1);
            }
        }
    }

    #[::core::prelude::v1::test]
    fn crowded_levels_use_extra_tracks_and_stay_bounded() {
        let (parents, heights) = flat(400);
        let layout = place(&parents, &heights);
        assert!(layout.rings.len() >= 4);
        let extent = layout
            .places
            .iter()
            .map(|p| p.rect.x.abs().max(p.rect.y.abs()))
            .fold(0., f32::max);
        assert!(extent < 5000., "{extent}");
        // Same input, same picture, whether remembered or solved again.
        for again in [place(&parents, &heights), solve(&parents, &heights)] {
            assert!(
                layout
                    .places
                    .iter()
                    .zip(&again.places)
                    .all(|(a, b)| a.rect == b.rect)
            );
        }
    }

    #[::core::prelude::v1::test]
    fn remembered_layouts_follow_their_inputs() {
        let (parents, heights) = flat(7);
        let first = place(&parents, &heights);
        let (more, taller) = flat(8);
        let other = place(&more, &taller);
        assert_eq!(first.places.len(), 8);
        assert_eq!(other.places.len(), 9);
        let mut changed = heights.clone();
        changed[3] = 80.;
        let third = place(&parents, &changed);
        assert!(
            third.places[3].rect.hh > first.places[3].rect.hh,
            "a different height must not reuse the old answer"
        );
        // Asking again in any order still answers each input correctly.
        assert_eq!(
            place(&parents, &heights).places[3].rect,
            first.places[3].rect
        );
        assert_eq!(place(&more, &taller).places[8].rect, other.places[8].rect);
    }
}
