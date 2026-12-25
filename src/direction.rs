use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Direction {
    Left,
    #[default]
    Right,
    Around,
}

impl Direction {
    pub fn arrange(self, root: &Node, center: Pixels, thumbs: bool) -> (Vec<Card>, Pixels) {
        self.preview(root, center, None, &[], thumbs)
    }
    pub fn preview(
        self,
        root: &Node,
        center: Pixels,
        drag: Option<&order::Gesture>,
        folder_key: &[usize],
        thumbs: bool,
    ) -> (Vec<Card>, Pixels) {
        let mut cards = vec![];
        let y = layout_preview(
            root.get(folder_key),
            folder_key.to_vec(),
            None,
            &mut 0.,
            &mut cards,
            drag,
            thumbs,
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

// Root-centred arrangement. See `radial` for how cards find their place.
fn surround(cards: &mut [Card]) {
    let parents: Vec<_> = cards.iter().map(|c| c.parent).collect();
    let heights: Vec<_> = cards.iter().map(|c| c.height).collect();
    let layout = radial::place(&parents, &heights);
    for (card, at) in cards.iter_mut().zip(&layout.places) {
        // Cards are positioned by the left edge and the middle of the 56px
        // reference box, both measured from the root.
        card.x = at.rect.x / STRIDE;
        card.y = at.rect.y;
        card.polar = at.ring.map(|ring| radial::Polar {
            angle: at.angle,
            sector: at.sector,
            ring: layout.rings[ring],
        });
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
        let (cards, pivot) = mode.arrange(&root, px(550.), false);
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
                let first: Vec<_> = cards.iter().filter(|c| c.parent == Some(0)).collect();
                for sign in [-1., 1.] {
                    assert!(first.iter().any(|c| sign * c.x > 0.7));
                    assert!(first.iter().any(|c| sign * c.y > 140.));
                }
            }
        }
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
        let (cards, pivot) = direction.preview(&root, px(550.), None, &[1, 0], false);
        let (local, local_pivot) = direction.arrange(root.get(&[1, 0]), px(550.), false);
        assert_eq!(pivot, local_pivot);
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].index, [1, 0]);
        assert_eq!(cards[1].index, [1, 0, 0]);
        for (actual, expected) in cards.iter().zip(local) {
            assert_eq!((actual.x, actual.y), (expected.x, expected.y));
        }
    }
}
