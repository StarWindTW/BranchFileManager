use super::*;
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};

#[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct Orders(BTreeMap<PathBuf, Vec<PathBuf>>);
impl Orders {
    pub fn apply(&self, node: &mut Node) {
        let Some(order) = self.0.get(&node.path) else {
            return;
        };
        if let Some(items) = &mut node.children {
            let ranks: HashMap<_, _> = order.iter().enumerate().map(|(i, p)| (p, i)).collect();
            items.sort_by_key(|item| ranks.get(&item.path).copied().unwrap_or(usize::MAX));
        }
    }
    pub fn rename(&mut self, old: &Path, new: &Path) {
        let update = |path: PathBuf| match path.strip_prefix(old) {
            Ok(rest) if rest.as_os_str().is_empty() => new.to_owned(),
            Ok(rest) => new.join(rest),
            Err(_) => path,
        };
        self.0 = std::mem::take(&mut self.0)
            .into_iter()
            .map(|(p, list)| (update(p), list.into_iter().map(update).collect()))
            .collect();
    }
    pub fn forget(&mut self, path: &Path) {
        if let Some(list) = path.parent().and_then(|p| self.0.get_mut(p)) {
            list.retain(|v| v != path);
        }
    }
    pub fn reset(&mut self, node: &mut Node) {
        self.0.remove(&node.path);
        node.page = 0;
        if let Some(items) = &mut node.children {
            items.sort_by_cached_key(tree::sort_key);
        }
    }
    pub(crate) fn reorder(&mut self, node: &mut Node, from: usize, to: usize) -> bool {
        let Some(items) = &mut node.children else {
            return false;
        };
        if from == to || from >= items.len() || to >= items.len() {
            return false;
        }
        let item = items.remove(from);
        items.insert(to, item);
        node.page = to / node.page_size;
        self.0.insert(
            node.path.clone(),
            items.iter().map(|n| n.path.clone()).collect(),
        );
        true
    }
}

// GPUI handles pointer capture. The canvas paints the full card itself.
pub struct DragLabel;
impl Render for DragLabel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
impl Manager {
    pub fn move_label(
        &mut self,
        source: &std::path::Path,
        destination: &[usize],
        cx: &mut Context<Self>,
    ) {
        let Some((&to, key)) = destination.split_last() else {
            return;
        };
        let parent = self.root.get_mut(key);
        let Some(from) = parent
            .children
            .as_ref()
            .and_then(|items| items.iter().position(|n| n.path == source))
        else {
            return;
        };
        if self.orders.reorder(parent, from, to) {
            self.selected = destination.to_vec();
            self.drag = None;
            self.schedule_save(cx);
            cx.notify();
        }
    }
}

#[::core::prelude::v1::test]
fn order_persists_across_pages_refresh_and_rename() {
    let path = std::env::temp_dir().join(format!("branchfile-sort-{}", std::process::id()));
    std::fs::create_dir(&path).unwrap();
    for i in 0..=PAGE {
        std::fs::write(path.join(format!("{i:02}")), []).unwrap();
    }
    let mut root = Node::root(path.clone()).unwrap();
    let mut orders = Orders::default();
    assert!(orders.reorder(&mut root, 0, PAGE));
    assert_eq!(root.page, 1);
    assert_eq!(root.get(&[PAGE]).name(), "00");
    let mut loaded: Orders = serde_json::from_slice(&serde_json::to_vec(&orders).unwrap()).unwrap();
    root.children = None;
    root.expand().unwrap();
    loaded.apply(&mut root);
    assert_eq!(root.get(&[0]).name(), "01");
    let old = path.join("00");
    root.edit(Some(&old), "000", false).unwrap();
    loaded.rename(&old, &path.join("000"));
    loaded.apply(&mut root);
    assert_eq!(root.get(&[PAGE]).name(), "000");
    loaded.reset(&mut root);
    assert_eq!(root.page, 0);
    assert_eq!(root.get(&[0]).name(), "000");
    assert!(loaded.0.is_empty());
    std::fs::remove_dir_all(path).unwrap();
}

type Pos = Point<Pixels>;
#[derive(Default)]
pub struct Sorting {
    pub press: Pos,
    pub active: Option<Gesture>,
    motions: HashMap<(PathBuf, Option<usize>), Motion>,
}
impl Sorting {
    pub fn motions_idle(&self) -> bool {
        self.motions.is_empty()
    }
}
pub struct Gesture {
    pub trail: goo::Trail,
    pub source: Vec<usize>,
    pub target: usize,
    press: Pos,
    delta: Pos,
    slots: Vec<(usize, Pos)>,
    origin: Pos,
    zoom: f32,
    radial: bool,
}
impl Gesture {
    // Keep original indices in the preview so selection, colors and paths stay attached.
    pub fn source_at(&self, parent: &[usize], slot: usize) -> usize {
        let (&from, key) = self.source.split_last().unwrap();
        if parent != key {
            return slot;
        }
        if slot == self.target {
            from
        } else if from <= slot && slot < self.target {
            slot + 1
        } else if self.target < slot && slot <= from {
            slot - 1
        } else {
            slot
        }
    }
    pub fn update(&mut self, position: Pos) {
        self.delta = (position - self.press) / self.zoom;
        let center = self.origin + self.delta;
        let mut distance = px(f32::MAX);
        self.target = *self.source.last().unwrap();
        for &(index, slot) in &self.slots {
            let diff = center - slot;
            let d = if self.radial {
                px(diff.magnitude() as f32)
            } else {
                diff.y.abs()
            };
            if d < distance
                && diff.x.abs() <= px(W * 0.85)
                && (d <= px(H * 1.6) || (!self.radial && d <= px(H * 3.)))
            {
                distance = d;
                self.target = index;
            }
        }
    }
}
struct Motion {
    from: Pos,
    to: Pos,
    start: Instant,
}
impl Motion {
    fn sample(&self, now: Instant) -> Pos {
        let t = (now.duration_since(self.start).as_secs_f32() / 0.26).min(1.);
        // A single soft overshoot, bounded to avoid flinging long drops.
        let remaining = (1. - t).powi(2) * (1. - 2.2 * t);
        let diff = self.from - self.to;
        self.to + diff * remaining.max(-8. / (diff.magnitude() as f32).max(1.))
    }
}
fn position(c: &Card) -> Pos {
    point(px(c.x * STRIDE), px(c.y))
}
impl Manager {
    pub fn start_sort(&mut self, source: Vec<usize>, w: &Window) {
        self.zoom_motion = None;
        let (cards, _) = self.direction.preview(
            &self.root,
            self.map_width(w) / 2.,
            None,
            &self.folder_key,
            self.thumbs.on,
        );
        let (&target, parent) = source.split_last().unwrap();
        let mut slots = vec![];
        let mut origin = Point::default();
        let now = Instant::now();
        self.sorting.motions.clear();
        for c in &cards {
            let p = position(c);
            if c.index == source && c.text.is_none() {
                origin = p;
            }
            if c.text.is_none()
                && let Some((&i, key)) = c.index.split_last()
                && key == parent
            {
                slots.push((i, p));
            }
            self.sorting.motions.insert(
                (self.root.get(&c.index).path.clone(), c.text),
                Motion {
                    from: p,
                    to: p,
                    start: now,
                },
            );
        }
        let mut drag = Gesture {
            trail: goo::Trail::new(origin, now),
            source,
            target,
            slots,
            origin,
            press: self.sorting.press,
            delta: Point::default(),
            zoom: self.zoom,
            radial: self.direction == Direction::Around,
        };
        drag.update(w.mouse_position());
        self.sorting.active = Some(drag);
    }
    pub fn map_geometry(&mut self, w: &mut Window, cx: &Context<Self>) -> (Vec<Card>, Pixels) {
        if !cx.has_active_drag() {
            self.sorting.active = None;
        }
        if let Some(d) = self.sorting.active.as_mut()
            && !cx.reduce_motion()
            && d.trail.follow(d.origin + d.delta, Instant::now())
        {
            w.request_animation_frame();
        }
        let drag = self.sorting.active.as_ref();
        let (mut cards, pivot) = self.direction.preview(
            &self.root,
            self.map_width(w) / 2.,
            drag,
            &self.folder_key,
            self.thumbs.on,
        );
        if self.sorting.motions.is_empty() {
            return (cards, pivot);
        }
        let now = Instant::now();
        let mut moving = false;
        for c in &mut cards {
            let Some(m) = self
                .sorting
                .motions
                .get_mut(&(self.root.get(&c.index).path.clone(), c.text))
            else {
                continue;
            };
            let dest = position(c);
            let p = if let Some(d) = drag
                && d.source == c.index
                && c.text.is_none()
            {
                let p = d.origin + d.delta;
                m.from = p;
                m.to = p;
                p
            } else {
                if m.to != dest {
                    m.from = m.sample(now);
                    m.to = dest;
                    m.start = now;
                }
                let p = if cx.reduce_motion() {
                    dest
                } else {
                    m.sample(now)
                };
                moving |= !cx.reduce_motion()
                    && m.from != m.to
                    && now.duration_since(m.start).as_secs_f32() < 0.26;
                p
            };
            c.x = f32::from(p.x) / STRIDE;
            c.y = p.y.into();
        }
        if moving {
            w.request_animation_frame();
        } else if drag.is_none() {
            self.sorting.motions.clear();
        }
        (cards, pivot)
    }
}

#[::core::prelude::v1::test]
fn sort_drag_moves_siblings_both_ways_at_any_zoom() {
    for zoom in [0.5, 1., 2.] {
        let mut d = Gesture {
            trail: goo::Trail::new(Pos::default(), Instant::now()),
            source: vec![3, 1],
            target: 1,
            press: point(px(50.), px(80.)),
            delta: Point::default(),
            slots: (0..4)
                .map(|i| (i, point(px(0.), px(i as f32 * 68.))))
                .collect(),
            origin: point(px(0.), px(68.)),
            zoom,
            radial: false,
        };
        let order = |d: &Gesture| (0..4).map(|i| d.source_at(&[3], i)).collect::<Vec<_>>();
        d.update(d.press + point(px(0.), px(136. * zoom)));
        assert_eq!(order(&d), [0, 2, 3, 1]);
        assert_eq!(d.source_at(&[2], 1), 1);
        d.update(d.press - point(px(0.), px(68. * zoom)));
        assert_eq!(order(&d), [1, 0, 2, 3]);
        d.update(d.press);
        assert_eq!(order(&d), [0, 1, 2, 3]);
    }
}
#[::core::prelude::v1::test]
fn motion_reverses_without_jumping() {
    let start = Instant::now();
    let m = Motion {
        from: point(px(0.), px(68.)),
        to: Point::default(),
        start,
    };
    let mid = start + std::time::Duration::from_millis(70);
    let pos = m.sample(mid);
    assert!(pos.y > px(0.) && pos.y < px(68.));
    let back = Motion {
        from: pos,
        to: m.from,
        start: mid,
    };
    assert!((back.sample(mid) - pos).magnitude() < 0.001);
    let rebound = back.sample(mid + std::time::Duration::from_millis(180));
    assert!(rebound.y > m.from.y && rebound.y <= m.from.y + px(8.));
    assert_eq!(
        back.sample(mid + std::time::Duration::from_millis(260)),
        m.from
    );
}

#[derive(Clone, Copy)]
pub enum Sort {
    Name,
    Kind,
    Size,
    Modified,
}
impl Orders {
    pub fn sort(&mut self, node: &mut Node, by: Sort) -> io::Result<()> {
        if node.children.is_none() {
            node.expand()?;
        }
        self.reset(node);
        let items = node.children.as_mut().unwrap();
        // Stable sorting keeps the default alphabetical order for ties.
        match by {
            Sort::Name => return Ok(()),
            Sort::Kind => items.sort_by_cached_key(|n| {
                (
                    !n.folder,
                    if n.folder {
                        String::new()
                    } else {
                        n.path
                            .extension()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_lowercase()
                    },
                )
            }),
            Sort::Size => items.sort_by_key(|n| {
                (
                    !n.folder,
                    std::cmp::Reverse(if n.folder { 0 } else { n.length }),
                )
            }),
            Sort::Modified => items.sort_by_cached_key(|n| {
                std::cmp::Reverse(
                    std::fs::symlink_metadata(&n.path)
                        .and_then(|m| m.modified())
                        .ok(),
                )
            }),
        }
        self.0.insert(
            node.path.clone(),
            items.iter().map(|n| n.path.clone()).collect(),
        );
        Ok(())
    }
}
#[::core::prelude::v1::test]
fn submenu_order_is_saved_and_resettable() {
    let dir = tempfile::tempdir().unwrap();
    for (name, len) in [("a.txt", 4), ("b.csv", 1), ("c.txt", 9)] {
        std::fs::write(dir.path().join(name), vec![0; len]).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(dir.path().join(name))
            .unwrap()
            .set_modified(
                std::time::UNIX_EPOCH + std::time::Duration::from_secs((10 - len) as u64 * 100),
            )
            .unwrap();
    }
    let mut root = Node::root(dir.path().into()).unwrap();
    let mut orders = Orders::default();
    for (mode, first) in [
        (Sort::Kind, "b.csv"),
        (Sort::Size, "c.txt"),
        (Sort::Modified, "b.csv"),
        (Sort::Name, "a.txt"),
    ] {
        root.children = None;
        orders.sort(&mut root, mode).unwrap();
        assert_eq!(root.get(&[0]).name(), first);
        root.expand().unwrap();
        orders.apply(&mut root);
        assert_eq!(root.get(&[0]).name(), first);
    }
}
