#![cfg_attr(windows, windows_subsystem = "windows")]
mod icons;
mod preview;
mod tree;
#[cfg(windows)]
mod win;
mod workspace;
use gpui_kit::{
    base::{Input, input::InputState},
    prelude::*,
    *,
};
use std::{io, path::PathBuf, time::Instant};
use tree::{Node, PAGE};

const INK: u32 = 0x172e2b;
const ACCENT: u32 = 0x087862;
const GRAY: u32 = 0x536c68;
const LINE: u32 = 0xd6e1dd;
const COLORS: [u32; 5] = [0x649edb, 0x50b3a0, 0xe79759, 0x9484db, 0xdc769c];
const W: f32 = 264.;
const RADIUS: f32 = 14.;
const H: f32 = 56.;

fn label_size(zoom: f32, text: bool) -> Size<Pixels> {
    size(px(W * zoom), px(if text { 44. } else { H } * zoom))
}
fn file_size(size: u64) -> String {
    let mut value = size as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB"] {
        if value < 1024. || unit == "TiB" {
            return if unit == "B" {
                format!("{size} B")
            } else {
                format!("{value:.1} {unit}")
            };
        }
        value /= 1024.;
    }
    unreachable!()
}
struct Card {
    text: Option<usize>,
    index: Vec<usize>,
    x: f32,
    y: f32,
    color: u32,
    parent: Option<usize>,
}

fn layout(
    n: &Node,
    index: Vec<usize>,
    parent: Option<usize>,
    row: &mut f32,
    out: &mut Vec<Card>,
) -> f32 {
    let id = out.len();
    let color = index.first().map_or(ACCENT, |i| COLORS[i % COLORS.len()]);
    let x = index.len() as f32;
    out.push(Card {
        text: None,
        index: index.clone(),
        x,
        y: 0.,
        color,
        parent,
    });
    let mut range = None;
    if let Some(children) = &n.children {
        for (i, child) in children.iter().enumerate().skip(n.page * PAGE).take(PAGE) {
            let mut key = index.clone();
            key.push(i);
            let y = layout(child, key, Some(id), row, out);
            let (first, _) = range.unwrap_or((y, y));
            range = Some((first, y));
        }
    }
    for i in 0..n.notes.len() {
        let y = *row;
        out.push(Card {
            text: Some(i),
            index: index.clone(),
            x: x + 1.,
            y,
            color,
            parent: Some(id),
        });
        let (first, _) = range.unwrap_or((y, y));
        range = Some((first, y));
        *row += 68.;
    }
    let y = match range {
        Some((first, last)) => (first + last) / 2.,
        None => {
            let y = *row;
            *row += 68.;
            y
        }
    };
    out[id].y = y;
    y
}

const TINT: [u32; 5] = [0x72b7ff, 0x52d4ac, 0xffab53, 0xa48aff, 0xff88ac];
#[derive(Clone, Copy)]
enum Edit {
    Rename,
    Text(Option<usize>),
    New { file: bool, inside: bool },
}
impl Edit {
    fn label(self) -> &'static str {
        match self {
            Self::Rename => "重新命名",
            Self::Text(None) => "新增文字",
            Self::Text(Some(_)) => "編輯文字",
            Self::New {
                file: true,
                inside: true,
            } => "在資料夾內新增檔案",
            Self::New {
                file: false,
                inside: true,
            } => "在資料夾內新增資料夾",
            Self::New {
                file: true,
                inside: false,
            } => "在同一層新增檔案",
            Self::New {
                file: false,
                inside: false,
            } => "在同一層新增資料夾",
        }
    }
}
#[derive(Clone, Copy)]
enum Action {
    Edit(Edit),
    Refresh,
    Open,
    Preview,
    Close,
    SaveWorkspace,
    RemoveText(usize),
    Save,
    Cancel,
    Zoom(f32),
    Reset,
    Page(isize),
}
struct Preview {
    title: String,
    body: SharedString,
    gutter: Option<(SharedString, usize)>,
    id: usize,
}
struct Slide {
    start: Instant,
    from: f32,
    opening: bool,
}
impl Slide {
    fn sample(&self, now: Instant) -> (f32, bool) {
        let (target, seconds) = if self.opening { (1., 0.23) } else { (0., 0.18) };
        let t = now.duration_since(self.start).as_secs_f32() / seconds;
        if t >= 1. {
            return (target, true);
        }
        let eased = t * t * (3. - 2. * t);
        (self.from + (target - self.from) * eased, false)
    }
}

struct Manager {
    root: Node,
    selected: Vec<usize>,
    zoom: f32,
    offset: Point<Pixels>,
    drag: Option<Point<Pixels>>,
    input: Entity<InputState>,

    editing: Option<Edit>,
    menu: Option<Point<Pixels>>,
    preview: Option<Preview>,
    slide: Option<Slide>,
    reveal: f32,
    split: f32,
    resizing: bool,
    serial: usize,
    message: String,
}
// Offsets are measured from the center of the viewport.
fn zoom_at(offset: &mut Point<Pixels>, zoom: &mut f32, delta: f32, anchor: Point<Pixels>) {
    let next = (*zoom + delta).clamp(0.5, 2.);
    if next == *zoom {
        return;
    }
    *offset = anchor + (*offset - anchor) * (next / *zoom);
    *zoom = next;
}
fn map_height(w: &Window) -> Pixels {
    w.viewport_size().height
}
fn panel(width: Pixels, split: f32) -> Pixels {
    let min = px(280.).min(width * 0.45);
    (width * split).clamp(min, width - px(260.).min(width * 0.45))
}
impl Manager {
    fn reset(&mut self) {
        self.offset = point(px(0.), px(0.));
        self.zoom = 1.;
    }

    fn map_width(&self, w: &Window) -> Pixels {
        w.viewport_size().width - panel(w.viewport_size().width, self.split) * self.reveal
    }
    fn slide_to(&mut self, opening: bool) {
        if !opening {
            self.resizing = false;
        }
        if self.preview.is_none() || self.slide.as_ref().is_some_and(|s| s.opening == opening) {
            return;
        }
        if self.reveal == f32::from(opening) {
            self.slide = None;
            if !opening {
                self.preview = None;
            }
            return;
        }
        self.slide = Some(Slide {
            start: Instant::now(),
            from: self.reveal,
            opening,
        });
    }
    fn show(&mut self, cx: &mut Context<Self>) {
        let n = self.root.get(&self.selected);
        let path = n.path.clone();
        self.serial += 1;
        let id = self.serial;
        self.preview = Some(Preview {
            title: n.name(),
            body: "讀取中…".into(),
            gutter: None,
            id,
        });
        self.slide_to(true);
        let job = cx.background_spawn(async move { preview::document(&path) });
        cx.spawn(async move |this, cx| {
            let preview::Document { body, gutter } = job
                .await
                .unwrap_or_else(|body| preview::Document { body, gutter: None });
            let _ = this.update(cx, |this, cx| {
                if let Some(p) = this.preview.as_mut().filter(|p| p.id == id) {
                    p.body = body.into();
                    p.gutter = gutter.map(|(g, n)| (g.into(), n));
                    cx.notify();
                }
            });
        })
        .detach();
    }
    fn act(&mut self, a: Action, w: &mut Window, cx: &mut Context<Self>) -> io::Result<()> {
        self.message.clear();
        self.menu = None;
        let n = self.root.get(&self.selected);
        match a {
            Action::Preview => self.show(cx),
            Action::Close => self.slide_to(false),
            Action::SaveWorkspace => {
                self.save_workspace()?;
                self.message = "已儲存工作區".into();
            }
            Action::RemoveText(i) => {
                self.root
                    .get_mut(&self.selected)
                    .change_text(Some(i), None)?;
                self.editing = None;
            }
            Action::Refresh => {
                self.root = Node::root(self.root.path.clone())?;
                self.selected.clear();
                self.slide_to(false);
            }
            Action::Open => {
                #[cfg(windows)]
                win::open(&n.path)?;
                #[cfg(not(windows))]
                {
                    let mut child = std::process::Command::new("xdg-open")
                        .arg(&n.path)
                        .spawn()?;
                    std::thread::spawn(move || child.wait());
                }
            }
            Action::Edit(mode) => {
                let value = match mode {
                    Edit::Rename => n.name(),
                    Edit::Text(i) => i.map(|i| n.notes[i].clone()).unwrap_or_default(),
                    Edit::New { .. } => String::new(),
                };
                self.editing = Some(mode);
                self.input.update(cx, |s, cx| {
                    s.set_value(value, w, cx);
                    s.focus(w, cx);
                });
            }
            Action::Cancel => self.editing = None,
            Action::Save => {
                let value = self.input.read(cx).value();
                let mode = self.editing.unwrap();
                if let Edit::Text(i) = mode {
                    self.root
                        .get_mut(&self.selected)
                        .change_text(i, Some(&value))?;
                } else {
                    let mut key = self.selected.clone();
                    if !matches!(mode, Edit::New { inside: true, .. }) && key.pop().is_none() {
                        return Err(io::Error::other("無法修改根目錄"));
                    }
                    let old = matches!(mode, Edit::Rename).then(|| n.path.clone());
                    let i = self.root.get_mut(&key).edit(
                        old.as_deref(),
                        &value,
                        matches!(mode, Edit::New { file: true, .. }),
                    )?;
                    key.push(i);
                    self.selected = key;
                    if old.is_some() {
                        self.slide_to(false);
                    }
                }
                self.editing = None;
            }
            Action::Zoom(d) => zoom_at(&mut self.offset, &mut self.zoom, d, Point::default()),
            Action::Reset => self.reset(),
            Action::Page(d) => {
                let n = self.root.get_mut(&self.selected);
                if let Some(c) = &n.children {
                    n.page = n
                        .page
                        .saturating_add_signed(d)
                        .min(c.len().saturating_sub(1) / PAGE);
                }
            }
        }
        Ok(())
    }
    fn button(&self, label: &'static str, a: Action, cx: &Context<Self>) -> impl IntoElement {
        let primary = matches!(a, Action::Save);
        div()
            .id(label)
            .flex()
            .items_center()
            .justify_center()
            .h(px(34.))
            .px_3()
            .rounded_lg()
            .cursor_pointer()
            .bg(rgb(if primary { ACCENT } else { 0xf2f4f5 }))
            .text_color(rgb(if primary { 0xffffff } else { INK }))
            .hover(move |s| s.bg(rgb(if primary { 0x065847 } else { 0xe0ebe8 })))
            .when_else(
                matches!(a, Action::Close),
                |d| {
                    d.px_0()
                        .w(px(34.))
                        .child(svg().data(icons::CLOSE).size(px(19.)).text_color(rgb(INK)))
                },
                |d| d.child(label),
            )
            .on_click(cx.listener(move |this, _, w, cx| {
                if let Err(e) = this.act(a, w, cx) {
                    this.message = e.to_string();
                }
                cx.notify();
            }))
    }
    fn map(&self, w: &Window, cx: &Context<Self>) -> impl IntoElement {
        let mut cards = Vec::new();
        let root_y = layout(&self.root, vec![], None, &mut 0., &mut cards);
        let z = self.zoom;
        // Panel and window dimensions only affect the viewport, never node geometry.
        let depth = cards.iter().map(|c| c.x).fold(0., f32::max);
        let card_width = W;
        let stride = 344.;
        let width = depth * stride + card_width;
        let center_x = self.map_width(w) / 2.;
        // Keep the root reachable on initial load even in a deeply expanded tree.
        let pivot = (px(width / 2.)).min((center_x - px(24.)).max(px(0.)));
        let offset = self.offset
            + point(
                center_x - pivot * z,
                map_height(w) / 2. - px((root_y + H / 2.) * z),
            );
        let pos = |c: &Card| offset + point(px(c.x * stride * z), px(c.y * z));
        let edges: Vec<_> = cards
            .iter()
            .filter_map(|c| Some((pos(&cards[c.parent?]), pos(c), c.color)))
            .collect();
        let mut map = div()
            .id("map")
            .relative()
            .flex_1()
            .overflow_hidden()
            .bg(rgb(0xf8fafc))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, _| this.drag = Some(e.position)),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if e.dragging() {
                    if let Some(last) = this.drag.replace(e.position) {
                        this.offset += e.position - last;
                        cx.notify();
                    }
                } else {
                    this.drag = None;
                }
            }))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, w, cx| {
                let delta = match e.delta {
                    ScrollDelta::Lines(lines) => lines.y.clamp(-1., 1.) * 0.1,
                    ScrollDelta::Pixels(p) => (f32::from(p.y) / 400.).clamp(-0.15, 0.15),
                };
                let anchor = e.position - point(this.map_width(w) / 2., map_height(w) / 2.);
                zoom_at(&mut this.offset, &mut this.zoom, delta, anchor);
                cx.notify();
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, _| {
                        let origin = bounds.origin;
                        // Phase the grid from the same world origin as the nodes, including negative pans.
                        let step = 32. * z;
                        for vertical in [true, false] {
                            let (start, extent) = if vertical {
                                (offset.x, bounds.size.width)
                            } else {
                                (offset.y, bounds.size.height)
                            };
                            let phase = f32::from(start).rem_euclid(4. * step);
                            let mut i = -3;
                            loop {
                                let at = phase + i as f32 * step;
                                if at > f32::from(extent) {
                                    break;
                                }
                                if at >= 0. {
                                    let at = px(at.round());
                                    let (p, sz) = if vertical {
                                        (point(at, px(0.)), size(px(1.), bounds.size.height))
                                    } else {
                                        (point(px(0.), at), size(bounds.size.width, px(1.)))
                                    };
                                    let alpha = if i % 4 == 0 { 0x21 } else { 0x10 };
                                    window.paint_quad(fill(
                                        Bounds::new(origin + p, sz),
                                        rgba(0x46688b00 | alpha),
                                    ));
                                }
                                i += 1;
                            }
                        }
                        for (a, b, col) in edges {
                            let start = origin + a + point(px(card_width * z), px(H * z / 2.));
                            let end = origin + b + point(px(0.), px(H * z / 2.));
                            let d = point(px((stride - card_width) * 0.52 * z), px(0.));
                            let mut path = PathBuilder::stroke(px(2. * z));
                            path.move_to(start);
                            path.cubic_bezier_to(end, start + d, end - d);
                            if let Ok(path) = path.build() {
                                window.paint_path(path, rgba((col << 8) | 0x99));
                            }
                        }
                    },
                )
                .absolute()
                .size_full(),
            );
        for (id, c) in cards.iter().enumerate() {
            let p = pos(c);
            let key = c.index.clone();
            let n = self.root.get(&key);

            if let Some(i) = c.text {
                let accent = c.color;
                map = map.child(
                    div()
                        .id(("text", id))
                        .absolute()
                        .left(p.x)
                        .top(p.y + px(6. * z))
                        .w(label_size(z, true).width)
                        .h(label_size(z, true).height)
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(9. * z))
                        .px(px(12. * z))
                        .rounded(px(RADIUS * z))
                        .bg(rgba(0xffcb4455))
                        .border_l_4()
                        .border_color(rgb(accent))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgba(0xffcb4499)))
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .text_size(px(14. * z))
                                .child(n.notes[i].clone()),
                        )
                        .child(
                            div()
                                .text_color(rgb(GRAY))
                                .text_size(px(12. * z))
                                .child(format!("{:02}", i + 1)),
                        )
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.selected = key.clone();
                            if let Err(e) = this.act(Action::Edit(Edit::Text(Some(i))), w, cx) {
                                this.message = e.to_string();
                            }
                            cx.notify();
                        })),
                );
                continue;
            }
            let selected = self.selected == key;
            let col = c.color;
            let open = n.children.is_some();
            let meta = if let Some(kids) = &n.children {
                format!("{} 個項目", kids.len())
            } else if n.folder {
                "資料夾".into()
            } else {
                format!(
                    "{}  ·  {}",
                    n.path
                        .extension()
                        .unwrap_or_else(|| std::ffi::OsStr::new("檔案"))
                        .to_string_lossy()
                        .to_uppercase(),
                    file_size(n.length)
                )
            };

            let fill = key.first().map_or(0x14b895, |i| TINT[i % TINT.len()]);
            let target = key.clone();
            let icon = div()
                .relative()
                .w(px(30. * z))
                .h(px(30. * z))
                .rounded(px(8. * z))
                .bg(rgba(0xffffff80))
                .flex()
                .justify_center()
                .items_center();
            let icon = if n.folder {
                let paint = rgb(INK);
                icon.child(
                    div()
                        .absolute()
                        .top(px(8. * z))
                        .left(px(6. * z))
                        .w(px(9. * z))
                        .h(px(5. * z))
                        .rounded(px(2. * z))
                        .bg(paint),
                )
                .child(
                    div()
                        .mt(px(3. * z))
                        .w(px(18. * z))
                        .h(px(12. * z))
                        .rounded(px(2. * z))
                        .bg(paint),
                )
            } else {
                icon.child(
                    svg()
                        .data(icons::file(&n.path))
                        .size(px(21. * z))
                        .text_color(rgb(INK)),
                )
            };
            map = map.child(
                div()
                    .id(("node", id))
                    .absolute()
                    .left(p.x)
                    .top(p.y)
                    .w(label_size(z, false).width)
                    .h(label_size(z, false).height)
                    .flex_shrink_0()
                    .rounded(px(RADIUS * z))
                    .border_1()
                    .when(selected, |d| d.border_2())
                    .border_color(rgb(col))
                    .bg(rgba((fill << 8) | 0x4d))
                    .cursor_pointer()
                    .hover(move |s| s.bg(rgba((fill << 8) | 0x88)))
                    .flex()
                    .items_center()
                    .px(px(12. * z))
                    .gap(px(10. * z))
                    .child(icon)
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(15. * z))
                                    .text_color(rgb(INK))
                                    .child(n.name()),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4. * z))
                                    .text_size(px(11. * z))
                                    .text_color(rgb(0x384a54))
                                    .child(div().flex_1().truncate().child(meta))
                                    .when(!n.folder, |d| {
                                        d.child(
                                            div()
                                                .flex_shrink_0()
                                                .whitespace_nowrap()
                                                .child(n.modified.clone()),
                                        )
                                    }),
                            ),
                    )
                    .when(n.folder, |d| {
                        d.child(
                            div()
                                .text_size(px(18. * z))
                                .text_color(rgb(INK))
                                .child(if open { "−" } else { "+" }),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            this.selected = target.clone();
                            this.menu = Some(e.position);
                            this.message.clear();
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                        this.message.clear();
                        this.selected = key.clone();
                        let n = this.root.get_mut(&key);
                        if n.folder {
                            if n.children.is_some() {
                                n.children = None;
                            } else if let Err(e) = n.expand() {
                                this.message = e.to_string();
                            }
                        } else if e.click_count() == 2 {
                            this.show(cx);
                        }
                        cx.notify();
                    })),
            );
        }
        map
    }
}
impl Render for Manager {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(slide) = &self.slide {
            let (visible, finished) = if cx.reduce_motion() {
                (f32::from(slide.opening), true)
            } else {
                slide.sample(Instant::now())
            };
            self.reveal = visible;
            if finished {
                if !slide.opening {
                    self.preview = None;
                }
                self.slide = None;
            } else {
                w.request_animation_frame();
            }
        }
        let n = self.root.get(&self.selected);
        let pages = n.children.as_ref().map_or(0, |c| c.len().div_ceil(PAGE));

        let btn = |label, a| self.button(label, a, cx);
        let mut view = div()
            .size_full()
            .relative()
            .flex()
            .font_family(if cfg!(windows) {
                "Microsoft JhengHei UI"
            } else {
                "Noto Sans CJK TC"
            })
            .text_size(px(13.))
            .text_color(rgb(INK))
            .bg(rgb(0xffffff))
            .child(
                div()
                    .relative()
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(self.map(w, cx))
                    .child(
                        div()
                            .absolute()
                            .bottom_4()
                            .right_4()
                            .occlude()
                            .flex()
                            .items_center()
                            .gap_1()
                            .p_1()
                            .rounded_lg()
                            .shadow_md()
                            .bg(rgb(0xffffff))
                            .when(pages > 1, |d| {
                                d.child(btn("‹", Action::Page(-1)))
                                    .child(format!("{} / {}", n.page + 1, pages))
                                    .child(btn("›", Action::Page(1)))
                            })
                            .child(btn("儲存工作區", Action::SaveWorkspace))
                            .child(btn("−", Action::Zoom(-0.1)))
                            .child(
                                div()
                                    .w(px(52.))
                                    .text_center()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(format!("{:.0}%", self.zoom * 100.)),
                            )
                            .child(btn("＋", Action::Zoom(0.1)))
                            .child(btn("置中", Action::Reset)),
                    ),
            )
            .when_some(self.preview.as_ref(), |v, p| {
                // Clip the moving edge while keeping the document at its final width.
                v.child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .h_full()
                        .overflow_hidden()
                        .w(panel(w.viewport_size().width, self.split) * self.reveal)
                        .child(
                            div()
                                .w(px(12.))
                                .flex_shrink_0()
                                .h_full()
                                .bg(rgb(0xe9eef1))
                                .cursor(CursorStyle::ResizeLeftRight)
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|d| d.bg(rgb(0xb4d8d0)))
                                .child(div().rounded_full().w(px(4.)).h(px(52.)).bg(rgb(0x51756f)))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, _, cx| {
                                        this.drag = None;
                                        this.resizing = this.slide.is_none();
                                        cx.notify();
                                    }),
                                ),
                        )
                        .child(
                            div()
                                .w(panel(w.viewport_size().width, self.split) - px(12.))
                                .flex_shrink_0()
                                .h_full()
                                .border_l_1()
                                .border_color(rgb(LINE))
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .p_4()
                                        .gap_2()
                                        .border_b_1()
                                        .border_color(rgb(LINE))
                                        .child(
                                            div()
                                                .flex_1()
                                                .truncate()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_size(px(18.))
                                                .child(p.title.clone()),
                                        )
                                        .when_some(p.gutter.as_ref(), |d, (_, count)| {
                                            d.child(
                                                div()
                                                    .text_color(rgb(GRAY))
                                                    .child(format!("{count} 行")),
                                            )
                                        })
                                        .child(btn("關閉", Action::Close)),
                                )
                                .child(
                                    div()
                                        .id(("document", p.id))
                                        .flex_1()
                                        .min_h_0()
                                        .overflow_scroll()
                                        .p_4()
                                        .text_size(px(15.))
                                        .line_height(px(26.))
                                        .when_else(
                                            p.gutter.is_some(),
                                            |d| {
                                                let (numbers, _) = p.gutter.as_ref().unwrap();
                                                d.flex()
                                                    .items_start()
                                                    .whitespace_nowrap()
                                                    .font_family(if cfg!(windows) {
                                                        "Consolas"
                                                    } else {
                                                        "DejaVu Sans Mono"
                                                    })
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .text_right()
                                                            .pr_3()
                                                            .mr_3()
                                                            .border_r_1()
                                                            .border_color(rgb(LINE))
                                                            .text_color(rgb(GRAY))
                                                            .child(numbers.clone()),
                                                    )
                                                    .child(
                                                        div().flex_shrink_0().child(p.body.clone()),
                                                    )
                                            },
                                            |d| {
                                                d.font_family(if cfg!(windows) {
                                                    "Microsoft JhengHei UI"
                                                } else {
                                                    "Noto Serif CJK TC"
                                                })
                                                .child(p.body.clone())
                                            },
                                        ),
                                ),
                        ),
                )
            });
        if self.resizing {
            view = view.child(
                div()
                    .absolute()
                    .size_full()
                    .occlude()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, w, cx| {
                        if e.dragging() {
                            let width = w.viewport_size().width;
                            this.split = (1.
                                - f32::from(e.position.x - px(6.)) / f32::from(width).max(1.))
                            .clamp(0., 1.);
                        } else {
                            this.resizing = false;
                        }
                        cx.notify();
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.resizing = false;
                            cx.notify();
                        }),
                    ),
            );
        }
        if !self.message.is_empty() && self.editing.is_none() {
            view = view.child(
                div()
                    .absolute()
                    .bottom_4()
                    .left_4()
                    .p_3()
                    .rounded_lg()
                    .bg(rgb(INK))
                    .text_color(rgb(0xffffff))
                    .child(self.message.clone())
                    .child(btn("知道了", Action::Cancel)),
            );
        }
        if let Some(pos) = self.menu {
            let mut items = Vec::new();
            if !n.folder {
                items.push(("預覽文件", Action::Preview));
                items.push(("使用外部程式開啟", Action::Open));
            }
            let mut edits = vec![];
            if !self.selected.is_empty() {
                edits.push(Edit::Rename);
            }
            edits.push(Edit::Text(None));
            for inside in [false, true] {
                if (inside && n.folder) || (!inside && !self.selected.is_empty()) {
                    for file in [true, false] {
                        edits.push(Edit::New { file, inside });
                    }
                }
            }
            for edit in edits {
                items.push((edit.label(), Action::Edit(edit)));
            }
            items.push(("重新整理", Action::Refresh));
            let size = w.viewport_size();
            let height = px(54. + items.len() as f32 * 36.);
            let mut menu = div()
                .absolute()
                .left(pos.x.min(size.width - px(236.)).max(px(0.)))
                .top(pos.y.min(size.height - height).max(px(0.)))
                .occlude()
                .w(px(228.))
                .p_2()
                .rounded_xl()
                .shadow_lg()
                .bg(rgb(0xffffff))
                .border_1()
                .border_color(rgb(LINE))
                .child(
                    div()
                        .truncate()
                        .px_3()
                        .py_2()
                        .text_color(rgb(GRAY))
                        .child(n.name()),
                );
            for (label, action) in items {
                menu = menu.child(
                    div()
                        .id(label)
                        .h(px(36.))
                        .flex()
                        .items_center()
                        .rounded_md()
                        .px_3()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(0xe3f2ef)))
                        .child(label)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            if let Err(e) = this.act(action, w, cx) {
                                this.message = e.to_string()
                            }
                            cx.notify();
                        })),
                );
            }
            let dismiss = || {
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.menu = None;
                    cx.notify();
                })
            };
            view = view
                .child(
                    div()
                        .absolute()
                        .size_full()
                        .occlude()
                        .on_mouse_down(MouseButton::Left, dismiss())
                        .on_mouse_down(MouseButton::Right, dismiss()),
                )
                .child(menu);
        }
        view.when_some(self.editing.as_ref(), |view, path| {
            view.child(
                div()
                    .absolute()
                    .size_full()
                    .occlude()
                    .bg(rgba(0x0d282766))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .w(px(410.))
                            .bg(rgb(0xffffff))
                            .p_6()
                            .rounded_xl()
                            .shadow_lg()
                            .flex()
                            .flex_col()
                            .gap_4()
                            .child(path.label())
                            .child(
                                div().truncate().text_color(rgb(GRAY)).child(match path {
                                    Edit::New { inside: false, .. } => self
                                        .root
                                        .get(&self.selected[..self.selected.len() - 1])
                                        .name(),
                                    _ => n.name(),
                                }),
                            )
                            .child(
                                div()
                                    .border_1()
                                    .border_color(rgb(ACCENT))
                                    .rounded_lg()
                                    .p_2()
                                    .child(Input::new(&self.input)),
                            )
                            .child(div().text_color(rgb(0xd34b51)).child(self.message.clone()))
                            .child(
                                div()
                                    .flex()
                                    .justify_end()
                                    .gap_2()
                                    .when_some(
                                        if let Edit::Text(i) = path { *i } else { None },
                                        |d, i| {
                                            d.child(btn("刪除這筆文字", Action::RemoveText(i)))
                                                .child(div().flex_1())
                                        },
                                    )
                                    .child(btn("取消", Action::Cancel))
                                    .child(btn("確定", Action::Save)),
                            ),
                    ),
            )
        })
    }
}
fn main() -> io::Result<()> {
    let path = match std::env::args_os().nth(1) {
        Some(path) => PathBuf::from(path),
        #[cfg(windows)]
        None => match win::choose_folder()? {
            Some(p) => p,
            None => return Ok(()),
        },
        #[cfg(not(windows))]
        None => std::env::current_dir()?,
    };
    #[cfg(not(windows))]
    let path = path.canonicalize()?;
    #[cfg(windows)]
    let path = std::path::absolute(path)?;
    let mut root = Node::root(path)?;
    let saved = workspace::Workspace::load(&mut root);
    let (zoom, [x, y], split) = saved
        .map(|s| (s.zoom.clamp(0.5, 2.), s.offset, s.split.clamp(0., 1.)))
        .unwrap_or((1., [0., 0.], 0.38));
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);

        let bounds = Bounds::centered(None, size(px(1130.), px(780.)), cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            cx,
            move |w, cx| {
                w.set_window_title("Branchfile");
                let input = cx.new(|cx| InputState::new(w, cx));
                let manager = cx.new(|_| Manager {
                    root,
                    selected: vec![],
                    zoom,
                    offset: point(px(x), px(y)),
                    drag: None,
                    input,
                    menu: None,
                    preview: None,
                    slide: None,
                    reveal: 0.,
                    split,
                    resizing: false,
                    serial: 0,
                    editing: None,
                    message: String::new(),
                });
                let session = manager.clone();
                cx.on_window_closed(move |cx, _| {
                    if let Err(err) = session.read(cx).save_workspace() {
                        eprintln!("工作區儲存失敗 {err}");
                    }
                    cx.quit()
                })
                .detach();
                manager
            },
        )
        .detach_and_log_err(cx);
    });
    Ok(())
}

#[::core::prelude::v1::test]
fn paged_layout_centers_parent_and_preserves_index() {
    let mut root = Node {
        notes: vec![],
        path: "/".into(),
        folder: true,
        length: 0,
        modified: String::new(),
        page: 1,
        children: Some(
            (0..PAGE + 2)
                .map(|i| Node {
                    notes: vec![],
                    path: i.to_string().into(),
                    folder: false,
                    length: 0,
                    modified: String::new(),
                    page: 0,
                    children: None,
                })
                .collect(),
        ),
    };
    let mut cards = vec![];
    layout(&root, vec![], None, &mut 0., &mut cards);
    assert_eq!(cards.len(), 3);
    assert_eq!(cards[1].index, [PAGE]);
    assert_eq!(cards[0].y, (cards[1].y + cards[2].y) / 2.);
    root.children = None;
    cards.clear();
    layout(&root, vec![], None, &mut 0., &mut cards);
    assert_eq!(cards.len(), 1);
}

#[::core::prelude::v1::test]
fn zoom_keeps_cursor_fixed_after_pan() {
    let original = point(px(-44.), px(20.));
    let mut offset = original;
    let mut zoom = 1.;
    let cursor = point(px(228.), px(-128.));
    for delta in [0.25, -0.25, 4., 1., -5., -1.] {
        zoom_at(&mut offset, &mut zoom, delta, cursor);
        assert_eq!(offset + (cursor - original) * zoom, cursor);
        assert!((0.5..=2.).contains(&zoom));
    }
    assert_eq!(zoom, 0.5);
}

#[::core::prelude::v1::test]
fn text_siblings_have_their_own_rows() {
    let node = Node {
        path: "draft.txt".into(),
        notes: vec!["first".into(), "second".into()],
        folder: false,
        length: 0,
        modified: String::new(),
        page: 0,
        children: None,
    };
    let mut cards = vec![];
    let mut row = 0.;
    layout(&node, vec![1], None, &mut row, &mut cards);
    assert_eq!(cards.len(), 3);
    for (i, c) in cards[1..].iter().enumerate() {
        assert_eq!(c.parent, Some(0));
        assert_eq!(c.text, Some(i));
        assert_eq!(c.x, cards[0].x + 1.);
    }
    assert!(cards[2].y - cards[1].y >= H);
    assert!(row >= cards[2].y + H);
}
#[::core::prelude::v1::test]
fn panel_preserves_both_panes() {
    for width in [320., 600., 1180.] {
        for ratio in [0., 0.38, 0.62, 1.] {
            let p = panel(px(width), ratio);
            assert!(p >= px(280.).min(px(width * 0.45)));
            assert!(px(width) - p >= px(260.).min(px(width * 0.45)));
        }
    }
}

#[::core::prelude::v1::test]
fn fixed_label_sizes_scale_with_canvas() {
    for z in [0.5, 1., 1.5, 2.] {
        assert_eq!(label_size(z, false), size(px(264. * z), px(56. * z)));
        assert_eq!(label_size(z, true), size(px(264. * z), px(44. * z)));
    }
}

#[::core::prelude::v1::test]
fn preview_slide_reverses_without_jumping() {
    use std::time::Duration;
    let start = Instant::now();
    let open = Slide {
        start,
        from: 0.,
        opening: true,
    };
    let mid = start + Duration::from_millis(115);
    let (visible, done) = open.sample(mid);
    assert!(!done && (visible - 0.5).abs() < 0.001);
    assert_eq!(open.sample(start + Duration::from_millis(230)), (1., true));
    let close = Slide {
        start: mid,
        from: visible,
        opening: false,
    };
    assert_eq!(close.sample(mid), (visible, false));
    assert!(close.sample(mid + Duration::from_millis(90)).0 < visible);
    assert_eq!(close.sample(mid + Duration::from_millis(180)), (0., true));
}
