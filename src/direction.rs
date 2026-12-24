use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Direction {
    Left,
    #[default]
    Right,
    Around,
}

impl Direction {
    pub fn arrange(self, root: &Node, center: Pixels) -> (Vec<Card>, Pixels) {
        self.preview(root, center, None, &[])
    }
    pub fn preview(
        self,
        root: &Node,
        center: Pixels,
        drag: Option<&order::Gesture>,
        folder_key: &[usize],
    ) -> (Vec<Card>, Pixels) {
        let mut cards = vec![];
        let y = layout_preview(
            root.get(folder_key),
            folder_key.to_vec(),
            None,
            &mut 0.,
            &mut cards,
            drag,
        );
        for card in &mut cards {
            card.x -= folder_key.len() as f32;
        }
        let depth = cards.iter().map(|c| c.x).fold(0., f32::max);
        let pivot = map_pivot(depth, center);
        for c in &mut cards {
            c.y -= y;
        }
        let anchor = match self {
            Self::Right => pivot,
            Self::Left => {
                for c in &mut cards {
                    c.x = -c.x;
                }
                px(W) - pivot
            }
            Self::Around => {
                surround(&mut cards);
                px(W / 2.)
            }
        };
        (cards, anchor)
    }
}

// Keep a circular silhouette, but let each horizontal label occupy a free
// slot on a nearby row. A crowded branch never expands an entire ring.
fn surround(cards: &mut [Card]) {
    use std::{
        collections::{HashMap, VecDeque},
        f32::consts::TAU,
    };
    const ROW: f32 = H + 18.;
    const PITCH: f32 = W + 24.;
    let mut children = vec![Vec::new(); cards.len()];
    for (i, c) in cards.iter().enumerate().skip(1) {
        children[c.parent.unwrap()].push(i);
    }
    let mut rows = HashMap::from([(0i32, vec![0f32])]);
    let mut queue = VecDeque::from([0usize]);
    while let Some(parent) = queue.pop_front() {
        let px = cards[parent].x * STRIDE;
        let py = cards[parent].y;
        let r = px.hypot(py);
        let n = children[parent].len();
        // Reserve extra rows for expanded folders. Cap each
        // contribution so one large directory only moves its neighbours slightly.
        let spread = if parent == 0 {
            let load: usize = children[0].iter().map(|&i| children[i].len().min(6)).sum();
            (load as f32 / 24.).min(1.)
        } else {
            0.
        };
        // Reserve additional vertical space only for densely expanded branches.
        let dense = if n == 1 {
            spread
        } else {
            ((spread - 0.75) * 4.).max(0.)
        };
        let proximity = if parent == 0 { 0.18 } else { 1.6 };
        let mut targets = Vec::with_capacity(n);
        for (i, &id) in children[parent].iter().enumerate() {
            let (x, y) = if parent == 0 {
                let angle = TAU * i as f32 / n as f32;
                let height = (n as f32 / 4.).ceil().clamp(1., 3.) * ROW;
                (
                    angle.sin() * (300. + 64. * spread - 24. * dense),
                    -angle.cos() * (height + ROW * (spread * 2. + dense * 1.1)),
                )
            } else {
                // Fan siblings around their parent's outward direction.
                let angle = py.atan2(px) + ((i as f32 + 0.5) / n as f32 - 0.5) * 2.35;
                let (sin, cos) = angle.sin_cos();
                (px + cos * PITCH * 0.42, py + sin * ROW * 1.45)
            };
            targets.push((id, x, y));
        }
        // Place the vertical tips before the shoulders of the circle.
        if parent == 0 {
            targets.sort_by(|a, b| a.1.abs().total_cmp(&b.1.abs()));
        }
        for (id, tx, ty) in targets {
            let row = (ty / ROW).round() as i32;
            let mut best = (f32::INFINITY, 0, 0.);
            for distance in 0i32.. {
                if ((distance as f32 - 0.5).max(0.) * ROW).powi(2) > best.0 {
                    break;
                }
                for k in [row - distance, row + distance] {
                    let y = k as f32 * ROW;
                    let occupied = rows.get(&k).map(Vec::as_slice).unwrap_or_default();
                    let limit = ((r + 1.).powi(2) - y * y).max(0.).sqrt();
                    // Nearest feasible position on either side of the target.
                    let mut left = tx.min(-limit);
                    let mut right = tx.max(limit);
                    if limit == 0. {
                        left = tx;
                        right = tx;
                    }
                    for &x in occupied {
                        if (right - x).abs() < PITCH {
                            right = x + PITCH;
                        }
                    }
                    for &x in occupied.iter().rev() {
                        if (left - x).abs() < PITCH {
                            left = x - PITCH;
                        }
                    }
                    for x in [left, right] {
                        let score = (x - tx).powi(2)
                            + (y - ty).powi(2)
                            + proximity * ((x - px).powi(2) + (y - py).powi(2));
                        if score < best.0 {
                            best = (score, k, x);
                        }
                    }
                    if distance == 0 {
                        break;
                    }
                }
            }
            let (_, k, x) = best;
            let line = rows.entry(k).or_default();
            line.insert(line.partition_point(|v| *v < x), x);
            cards[id].x = x / STRIDE;
            cards[id].y = k as f32 * ROW;
            if !children[id].is_empty() {
                queue.push_back(id);
            }
        }
        if parent == 0 {
            // The narrow gaps beside the root have fewer options than the poles.
            queue
                .make_contiguous()
                .sort_by(|&a, &b| cards[a].y.abs().total_cmp(&cards[b].y.abs()));
        }
    }
}

#[::core::prelude::v1::test]
fn directions_preserve_branches_and_separate_labels() {
    let root = Node {
        path: "root".into(),
        folder: true,
        notes: vec!["note".into()],
        length: 0,
        modified: String::new(),
        page_size: PAGE,
        page: 0,
        children: Some(
            (0..12)
                .map(|i| Node {
                    path: i.to_string().into(),
                    folder: false,
                    notes: vec![String::new(); i % 4],
                    length: 0,
                    modified: String::new(),
                    page_size: PAGE,
                    page: 0,
                    children: None,
                })
                .collect(),
        ),
    };
    for mode in [Direction::Left, Direction::Right, Direction::Around] {
        let (cards, pivot) = mode.arrange(&root, px(550.));
        assert_eq!(cards.len(), 32);
        assert_eq!(cards[0].y, 0.);
        for (i, c) in cards.iter().enumerate() {
            assert!(
                cards[..i]
                    .iter()
                    .all(|a| (a.x - c.x).abs() * STRIDE >= W || (a.y - c.y).abs() >= H)
            );
            if let Some(parent) = c.parent {
                assert!(parent < i);
            }
        }
        match mode {
            Direction::Right => assert!(cards[1..].iter().all(|c| c.x > 0.)),
            Direction::Left => assert!(cards[1..].iter().all(|c| c.x < 0.)),
            Direction::Around => {
                assert_eq!(pivot, px(W / 2.));
                let radius = |c: &Card| (c.x * STRIDE).hypot(c.y);
                let first: Vec<_> = cards.iter().filter(|c| c.parent == Some(0)).collect();
                assert!(first.iter().all(|c| radius(c) < 400.));
                assert!(first.iter().any(|c| radius(c) < 250.));
                for sign in [-1., 1.] {
                    assert!(first.iter().any(|c| sign * c.x > 0.7));
                    assert!(first.iter().any(|c| sign * c.y > 140.));
                }
                for c in &cards[1..] {
                    assert!(radius(c) > radius(&cards[c.parent.unwrap()]));
                }
            }
        }
    }
}

#[::core::prelude::v1::test]
fn compact_layout_fits_a_page_and_keeps_clearance() {
    let mut max_radius = 0_f32;
    for count in 1..=PAGE {
        let mut cards: Vec<_> = (0..=count)
            .map(|i| Card {
                text: None,
                index: vec![],
                x: 0.,
                y: 0.,
                color: 0,
                parent: (i > 0).then_some(0),
            })
            .collect();
        surround(&mut cards);
        for (i, c) in cards.iter().enumerate() {
            max_radius = max_radius.max((c.x * STRIDE).hypot(c.y));
            for a in &cards[..i] {
                assert!((a.x - c.x).abs() * STRIDE >= W + 23.9 || (a.y - c.y).abs() >= H + 18.);
            }
        }
    }
    println!("maximum radius {max_radius}");
    assert!(max_radius < 400.);
}

#[::core::prelude::v1::test]
fn expanded_folders_keep_children_nearby() {
    for (folders, files) in [(4, 3), (6, 4), (8, 4), (12, 3), (1, 12)] {
        let make = |parent| Card {
            text: None,
            index: vec![],
            x: 0.,
            y: 0.,
            color: 0,
            parent,
        };
        let mut cards = vec![make(None)];
        for _ in 0..folders {
            let parent = cards.len();
            cards.push(make(Some(0)));
            cards.extend((0..files).map(|_| make(Some(parent))));
        }
        surround(&mut cards);
        let mut max = 0f32;
        let mut sum = 0.;
        for (i, c) in cards.iter().enumerate().skip(1) {
            assert!(cards[..i].iter().all(|a|(a.x-c.x).abs()*STRIDE>=W+23.9 || (a.y-c.y).abs()>=H+18.));
            let p = c.parent.unwrap();
            if p != 0 {
                let d = ((cards[p].x - c.x) * STRIDE).hypot(cards[p].y - c.y);
                max = max.max(d);
                sum += d;
            }
        }
        let mean = sum / (folders * files) as f32;
        assert!(max < 390., "{folders}x{files} maximum distance {max}");
        assert!(mean < 250., "{folders}x{files} mean distance {mean}");
    }
}

#[::core::prelude::v1::test]
fn nested_view_keeps_workspace_keys_and_local_geometry() {
    let node = |name: &str, children: Option<Vec<Node>>| Node {
        path: name.into(),
        folder: children.is_some(),
        notes: vec![],
        length: 0,
        modified: String::new(),
        page_size: PAGE,
        page: 0,
        children,
    };
    let root = node(
        "project",
        Some(vec![
            node("other", None),
            node(
                "folder",
                Some(vec![node("nested", Some(vec![node("file", None)]))]),
            ),
        ]),
    );
    for direction in [Direction::Left, Direction::Right, Direction::Around] {
        let (cards, pivot) = direction.preview(&root, px(550.), None, &[1, 0]);
        let (local, local_pivot) = direction.arrange(root.get(&[1, 0]), px(550.));
        assert_eq!(pivot, local_pivot);
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].index, [1, 0]);
        assert_eq!(cards[1].index, [1, 0, 0]);
        for (actual, expected) in cards.iter().zip(local) {
            assert_eq!((actual.x, actual.y), (expected.x, expected.y));
        }
    }
}
