#![cfg_attr(windows, windows_subsystem = "windows")]
mod agents;
mod bridge;
mod colors;
mod crash;
mod dialog;
mod direction;
mod finder;
mod mcp;
use direction::Direction;
mod glass;
mod goo;
mod guide;
mod home;
mod launch;
mod order;
mod submenu;
mod thumbs;
use order::DragLabel;
use submenu::{Menu, Sub};
#[cfg(target_os = "linux")]
mod file_clipboard;
use home::{Page, SIDE, content_width};
mod icons;
mod media;
mod pages;
mod preview;
mod reader;
mod ripple;
mod search;
mod serve;
mod shortcut;
mod tools;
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
use tree::Node;
#[cfg(test)]
use tree::PAGE;
mod pagination;
mod radial;
mod scheme;

const INK: u32 = 0x162642;
const INSET: f32 = 12.;
const GAP: f32 = 14.;
const PANE_RADIUS: f32 = 16.;
const TOOLBAR_WIDTH: f32 = 224.;
const ACCENT: u32 = 0x2563eb;
const GRAY: u32 = 0x506480;
const LINE: u32 = 0xd7e2f2;
const COLORS: [u32; 5] = [0x649edb, 0x50b3a0, 0xe79759, 0x9484db, 0xdc769c];
const STRIDE: f32 = W + 80.;
const W: f32 = 320.;
const RADIUS: f32 = 14.;
const H: f32 = 56.;

const SHORT_H: f32 = 44.;
fn label_size(zoom: f32, height: f32) -> Size<Pixels> {
    size(px(W * zoom), px(height * zoom))
}
struct Card {
    text: Option<usize>,
    index: Vec<usize>,
    x: f32,
    y: f32,
    color: u32,
    parent: Option<usize>,
    /// Card height in pixels at 100% zoom: `H` for folders, `SHORT_H` otherwise,
    /// `thumbs::CARD_H` for images while thumbnails are shown.
    height: f32,
    /// Ray, wedge and ring of the circular arrangement; `None` elsewhere.
    polar: Option<radial::Polar>,
}

#[cfg(test)]
fn layout(
    n: &Node,
    index: Vec<usize>,
    parent: Option<usize>,
    row: &mut f32,
    out: &mut Vec<Card>,
) -> f32 {
    layout_preview(n, index, parent, row, out, None, false)
}
const ROW_GAP: f32 = 12.;
// The cursor tracks the next visible top. Card coordinates use the 56px reference box.
fn allocate_row(row: &mut f32, height: f32) -> f32 {
    let y = *row + (height - H) * 0.5;
    *row += height + ROW_GAP;
    y
}

fn layout_preview(
    n: &Node,
    index: Vec<usize>,
    parent: Option<usize>,
    row: &mut f32,
    out: &mut Vec<Card>,
    drag: Option<&order::Gesture>,
    thumbnails: bool,
) -> f32 {
    let top = *row;
    let height = thumbs::card_height(n, thumbnails);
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
        height,
        polar: None,
    });
    let mut range = None;
    if let Some(children) = &n.children {
        let start = n.page.saturating_mul(n.page_size);
        for slot in start..start.saturating_add(n.page_size).min(children.len()) {
            let i = drag.map_or(slot, |d| d.source_at(&index, slot));
            let child = &children[i];
            let mut key = index.clone();
            key.push(i);
            let y = layout_preview(child, key, Some(id), row, out, drag, thumbnails);
            let (first, _) = range.unwrap_or((y, y));
            range = Some((first, y));
        }
    }
    for i in 0..n.notes.len() {
        let y = allocate_row(row, SHORT_H);
        out.push(Card {
            text: Some(i),
            index: index.clone(),
            x: x + 1.,
            y,
            color,
            parent: Some(id),
            height: SHORT_H,
            polar: None,
        });
        let (first, _) = range.unwrap_or((y, y));
        range = Some((first, y));
    }
    let y = match range {
        Some((first, last)) => {
            // A single short child still needs room for its taller parent.
            let extra = (height + ROW_GAP - (*row - top)).max(0.);
            if extra > 0. {
                for child in &mut out[id + 1..] {
                    child.y += extra * 0.5;
                }
                *row += extra;
            }
            (first + last + extra) * 0.5
        }
        None => allocate_row(row, height),
    };
    out[id].y = y;
    y
}

#[derive(Clone, Copy)]
enum Edit {
    Workspace,
    Color(Option<usize>),
    Delete,
    Rename,
    Text(Option<usize>),
    New { file: bool, inside: bool },
}
impl Edit {
    fn label(self) -> &'static str {
        match self {
            Self::Workspace => "建立工作區",
            Self::Color(_) => "標籤顏色",
            Self::Delete => "刪除檔案",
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
    Thumbnails,
    Inherit(Option<usize>),
    Search,
    SearchBody,
    Theme,
    Turn(isize),
    Play,
    Edit(Edit),
    Refresh,
    Open,
    CopyFile,
    CopyPath,
    Reveal,
    Sort(order::Sort),
    MovePage(isize),
    Preview,
    Close,
    RemoveText(usize),
    Save,
    Cancel,
    Zoom(f32),
    Page(isize),
}
struct Preview {
    path: PathBuf,
    title: String,
    view: media::View,
    page: usize,
    pages: Option<pages::Pages>,
    lines: reader::Lines,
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
    colors: colors::Colors,
    glass: glass::Cache,
    sorting: order::Sorting,
    orders: order::Orders,
    last_page: Page,
    transition: Option<Instant>,
    pagination: pagination::Pagination,
    page_input: Entity<InputState>,
    shortcut: String,
    recording: bool,
    direction: Direction,
    scheme: scheme::Scheme,
    thumbs: thumbs::Cache,
    bridge: Option<bridge::Bridge>,
    last_request: Option<guide::LastRequest>,
    /// The copy button that was just used, until its label goes back.
    copied: Option<(&'static str, Task<()>)>,
    /// The new user's card on the home page is still shown.
    guide: bool,
    theme_slide: Option<Slide>,
    /// The item a ripple is playing on, and when it started.
    spotlight: Option<(PathBuf, Instant)>,
    ripple_timer: Option<Task<()>>,
    autosave: Option<Task<()>>,
    /// The system folder picker is open.
    picking: bool,
    page: Page,
    names: workspace::Names,
    history: Vec<PathBuf>,
    opened: u64,
    search: Option<search::Search>,
    dark: bool,
    root: Node,
    agent_root: Option<agents::Identity>,
    plan: Option<agents::Plan>,
    folder_key: Vec<usize>,
    selected: Vec<usize>,
    zoom_motion: Option<ZoomMotion>,
    /// Zoom out to show the whole circle on the next frame.
    fit: bool,
    glide: Glide,
    zoom: f32,
    offset: Point<Pixels>,
    drag: Option<Point<Pixels>>,
    input: Entity<InputState>,

    editing: Option<Edit>,
    picker: dialog::Picker,
    menu: Option<Menu>,
    preview: Option<Preview>,
    slide: Option<Slide>,
    reveal: f32,
    split: f32,
    resizing: Option<(Pixels, Pixels)>,
    serial: usize,
    message: String,
}
impl Manager {
    /// The home page with nothing loaded and default settings.
    fn empty(input: Entity<InputState>, page_input: Entity<InputState>) -> Self {
        Manager {
            pagination: Default::default(),
            page_input,
            glass: Default::default(),
            sorting: Default::default(),
            colors: Default::default(),
            orders: Default::default(),
            last_page: Page::Home,
            transition: None,
            shortcut: Default::default(),
            recording: false,
            direction: Default::default(),
            scheme: Default::default(),
            thumbs: thumbs::Cache::new(false),
            bridge: None,
            last_request: None,
            copied: None,
            guide: true,
            theme_slide: None,
            spotlight: None,
            ripple_timer: None,
            autosave: None,
            picking: false,
            page: Page::Home,
            names: Default::default(),
            history: vec![],
            opened: workspace::now(),
            search: None,
            dark: false,
            agent_root: None,
            plan: None,
            root: Node::unloaded(),
            folder_key: vec![],
            selected: vec![],
            zoom_motion: None,
            fit: true,
            glide: Default::default(),
            zoom: 1.,
            offset: Point::default(),
            drag: None,
            input,
            menu: None,
            preview: None,
            slide: None,
            reveal: 0.,
            split: 0.38,
            resizing: None,
            serial: 0,
            editing: None,
            picker: Default::default(),
            message: String::new(),
        }
    }
}
/// Where every card of the circular arrangement is headed and where it was
/// last drawn, so a changed layout slides into place instead of jumping.
#[derive(Default)]
struct Glide {
    start: Option<Instant>,
    from: std::collections::HashMap<(Vec<usize>, Option<usize>), (f32, f32)>,
    target: std::collections::HashMap<(Vec<usize>, Option<usize>), (f32, f32)>,
    shown: std::collections::HashMap<(Vec<usize>, Option<usize>), (f32, f32)>,
}
const GLIDE_SECONDS: f32 = 0.3;
impl Glide {
    /// Moves `cards` to where they should be drawn now. Returns whether the
    /// animation is still running.
    fn apply(&mut self, cards: &mut [Card], now: Instant) -> bool {
        let key = |c: &Card| (c.index.clone(), c.text);
        let target: std::collections::HashMap<_, _> = cards
            .iter()
            .map(|c| (key(c), (c.x * STRIDE, c.y)))
            .collect();
        if target != self.target {
            if !self.shown.is_empty() {
                // Newcomers grow out of their parent; the rest start where they were drawn.
                self.from = cards
                    .iter()
                    .filter_map(|c| {
                        let at = self.shown.get(&key(c)).copied().or_else(|| {
                            let parent = &cards[c.parent?];
                            self.shown.get(&key(parent)).copied()
                        })?;
                        Some((key(c), at))
                    })
                    .collect();
                self.start = Some(now);
            }
            self.target = target;
        }
        let t = self
            .start
            .map_or(1., |s| now.duration_since(s).as_secs_f32() / GLIDE_SECONDS);
        if t >= 1. {
            self.start = None;
        } else {
            let eased = 1. - (1. - t).powi(3);
            for c in cards.iter_mut() {
                if let Some(&(x, y)) = self.from.get(&key(c)) {
                    c.x = (x + (c.x * STRIDE - x) * eased) / STRIDE;
                    c.y = y + (c.y - y) * eased;
                }
            }
        }
        self.shown = cards
            .iter()
            .map(|c| (key(c), (c.x * STRIDE, c.y)))
            .collect();
        self.start.is_some()
    }
}

struct ZoomMotion {
    start: Instant,
    from: f32,
    target: f32,
    anchor: Point<Pixels>,
}
impl ZoomMotion {
    fn sample(&self, now: Instant) -> f32 {
        let t = (now.duration_since(self.start).as_secs_f32() / 0.18).min(1.);
        self.target + (self.from - self.target) * (1. - t).powi(3)
    }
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
/// Zoom that shows the whole circular arrangement, never above 100%.
fn fit_zoom(cards: &[Card], width: Pixels, height: Pixels) -> f32 {
    let (mut half_w, mut half_h) = (W / 2., H / 2.);
    for c in cards {
        half_w = half_w.max((c.x * STRIDE).abs() + W / 2.);
        half_h = half_h.max(c.y.abs() + c.height / 2.);
    }
    let room = (f32::from(width) / 2. - 28., f32::from(height) / 2. - 44.);
    (room.0 / half_w).min(room.1 / half_h).clamp(0.5, 1.)
}
fn map_pivot(depth: f32, center_x: Pixels) -> Pixels {
    px((depth * STRIDE + W) / 2.).min((center_x - px(24.)).max(px(0.)))
}
fn map_height(w: &Window) -> Pixels {
    (w.viewport_size().height - px(2. * (INSET + 1.))).max(px(1.))
}
fn panel(width: Pixels, split: f32) -> Pixels {
    let min = px(280.).min(width * 0.45);
    (width * split).clamp(min, width - px(260.).min(width * 0.45))
}
impl Manager {
    fn enter_folder(&mut self, key: Vec<usize>, cx: &mut Context<Self>) {
        let node = self.root.get_mut(&key);
        if node.children.is_none() {
            if let Err(err) = node.expand() {
                self.message = err.to_string();
                return;
            }
            self.orders.apply(node);
        }
        self.folder_key = key.clone();
        self.selected = key;
        self.sorting = Default::default();
        self.drag = None;
        self.slide_to(false);
        self.reset();
        self.transition = Some(Instant::now());
        self.schedule_save(cx);
    }

    fn breadcrumbs(&self, width: Pixels, cx: &Context<Self>) -> impl IntoElement {
        let reader::Palette {
            surface,
            line,
            ink,
            gray,
            hover_bg,
            ..
        } = reader::palette(self.dark);
        let mut bar = div()
            .absolute()
            .left_4()
            .when_else(
                width < px(TOOLBAR_WIDTH + 180.),
                |d| d.right_4().top(px(70.)),
                |d| d.right(px(TOOLBAR_WIDTH + 28.)).top_4(),
            )
            .flex()
            .items_center();
        let mut trail = div()
            .id(("breadcrumbs", self.folder_key.len()))
            .occlude()
            .min_w_0()
            .overflow_x_scroll()
            .flex()
            .items_center()
            .gap_1()
            .p_1()
            .rounded_xl()
            .border_1()
            .border_color(rgb(line))
            .bg(rgb(surface))
            .shadow_sm()
            .text_sm();
        for depth in 0..=self.folder_key.len() {
            let key = self.folder_key[..depth].to_vec();
            let current = depth == self.folder_key.len();
            if depth > 0 {
                trail = trail.child(
                    svg()
                        .data(icons::CHEVRON_RIGHT)
                        .size(px(16.))
                        .flex_shrink_0()
                        .text_color(rgb(gray)),
                );
            }
            trail = trail.child(
                div()
                    .id(("crumb", depth))
                    .px_2()
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .rounded_md()
                    .min_w(px(44.))
                    .max_w(px(180.))
                    .child(div().truncate().child(if key.is_empty() {
                        self.workspace_name(&self.root.path)
                    } else {
                        self.root.get(&key).name()
                    }))
                    .when_else(
                        current,
                        |d| {
                            d.bg(rgb(hover_bg))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(if self.dark { 0x93c5fd } else { ACCENT }))
                        },
                        |d| {
                            d.text_color(rgb(ink))
                                .cursor_pointer()
                                .hover(move |s| s.bg(rgb(hover_bg)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.enter_folder(key.clone(), cx);
                                    cx.notify();
                                }))
                        },
                    ),
            );
        }
        bar = bar.child(trail);
        bar
    }
    fn queue_zoom(&mut self, delta: f32, anchor: Point<Pixels>) {
        let target =
            (self.zoom_motion.as_ref().map_or(self.zoom, |m| m.target) + delta).clamp(0.5, 2.);
        self.zoom_motion = Some(ZoomMotion {
            start: Instant::now(),
            from: self.zoom,
            target,
            anchor,
        });
    }
    fn reset(&mut self) {
        self.zoom_motion = None;
        self.offset = point(px(0.), px(0.));
        self.zoom = 1.;
        self.fit = true;
    }

    fn map_width(&self, w: &Window) -> Pixels {
        (content_width(w) - panel(content_width(w), self.split) * self.reveal - px(2.)).max(px(1.))
    }
    fn slide_to(&mut self, opening: bool) {
        if !opening {
            self.resizing = None;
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
        self.load_preview(n.path.clone(), n.name(), 0, cx);
    }
    fn load_preview(&mut self, path: PathBuf, title: String, page: usize, cx: &mut Context<Self>) {
        self.serial += 1;
        let id = self.serial;
        self.preview = Some(Preview {
            path: path.clone(),
            title,
            page,
            pages: None,
            lines: Default::default(),
            view: media::View::Message("讀取中…".into()),
            id,
        });
        self.slide_to(true);
        let job = cx.background_spawn(async move {
            media::load(&path, page).unwrap_or_else(media::View::Message)
        });
        cx.spawn(async move |this, cx| {
            let view = job.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(p) = this.preview.as_mut().filter(|p| p.id == id) {
                    if let media::View::Text(doc) = &view {
                        p.lines = reader::Lines::new(doc);
                    }
                    if let media::View::Pdf(doc) = &view {
                        p.pages = Some(pages::Pages::new(doc));
                    }
                    p.view = view;
                    cx.notify();
                }
            });
        })
        .detach();
    }
    /// Runs a shell call off the window's thread: these can show dialogs of
    /// their own, which there would abort the program (see `choose`).
    #[cfg(windows)]
    fn shell(
        &mut self,
        cx: &mut Context<Self>,
        call: impl FnOnce() -> io::Result<()> + Send + 'static,
    ) {
        let job = cx.background_spawn(async move { call() });
        cx.spawn(async move |this, cx| {
            if let Err(e) = job.await {
                let _ = this.update(cx, |this, cx| {
                    this.message = e.to_string();
                    cx.notify();
                });
            }
        })
        .detach();
    }
    fn act(&mut self, a: Action, w: &mut Window, cx: &mut Context<Self>) -> io::Result<()> {
        self.message.clear();
        self.menu = None;
        if matches!(a, Action::Save) && matches!(self.editing, Some(Edit::Workspace)) {
            let name = self.input.read(cx).value().trim().to_owned();
            if name.is_empty() {
                return Err(io::Error::other("請輸入工作區名稱"));
            }
            self.choose(name, cx);
            return Ok(());
        }
        if matches!(
            a,
            Action::Zoom(_) | Action::Page(_) | Action::Refresh | Action::Save
        ) {
            self.schedule_save(cx);
        }
        let n = self.root.get(&self.selected);
        self.thumbs.dismiss();
        match a {
            Action::Thumbnails => {
                let on = !self.thumbs.on;
                workspace::save_thumbnails(on)?;
                if on {
                    self.thumbs.on = true;
                } else {
                    self.thumbs.clear();
                    self.thumbs.on = false;
                }
                // A circle still where it was first placed is fitted again.
                if self.offset == Point::default() {
                    self.fit = true;
                }
            }
            Action::Search => self.open_search(w, cx),
            Action::SearchBody => {
                if let Some(s) = &mut self.search {
                    s.body = !s.body;
                    self.query(cx);
                }
            }
            Action::Theme => {
                let now = Instant::now();
                let from = self
                    .theme_slide
                    .as_ref()
                    .map_or(f32::from(self.dark), |s| s.sample(now).0);
                self.dark = !self.dark;
                self.theme_slide = Some(Slide {
                    start: now,
                    from,
                    opening: self.dark,
                });
                reader::theme(self.dark, cx);
                workspace::save_theme(self.dark)?;
            }
            Action::Turn(d) => {
                if let Some(p) = &self.preview {
                    self.load_preview(
                        p.path.clone(),
                        p.title.clone(),
                        p.page.saturating_add_signed(d),
                        cx,
                    );
                }
            }
            Action::Play => {
                if let Some(p) = &mut self.preview
                    && let media::View::Movie(v) = &mut p.view
                {
                    if v.ended {
                        let path = p.path.clone();
                        let title = p.title.clone();
                        self.load_preview(path, title, 0, cx);
                    } else {
                        v.paused = !v.paused;
                    }
                }
            }
            Action::Preview => self.show(cx),
            Action::Close => self.slide_to(false),
            Action::Inherit(note) => {
                self.colors.set(&n.path, note, None);
                self.editing = None;
                self.schedule_save(cx);
            }
            Action::RemoveText(i) => {
                self.root
                    .get_mut(&self.selected)
                    .change_text(Some(i), None)?;
                self.colors
                    .remove_note(&self.root.get(&self.selected).path, i);
                self.schedule_save(cx);
                self.editing = None;
            }
            Action::Refresh => {
                let folder = self.root.get_mut(&self.folder_key);
                folder.expand()?;
                self.orders.apply(folder);
                self.selected = self.folder_key.clone();
                self.slide_to(false);
            }
            Action::Sort(by) => {
                self.orders.sort(self.root.get_mut(&self.selected), by)?;
                self.schedule_save(cx);
            }
            Action::MovePage(delta) => {
                let source = n.path.clone();
                let mut dest = self.selected.clone();
                if let Some(i) = dest.last_mut() {
                    let page = (*i / n.page_size).saturating_add_signed(delta);
                    *i = page * n.page_size + if delta < 0 { n.page_size - 1 } else { 0 };
                    self.move_label(&source, &dest, cx);
                }
            }
            Action::CopyPath => cx.write_to_clipboard(ClipboardItem::new_string(
                n.path.to_string_lossy().into_owned(),
            )),
            Action::CopyFile => {
                #[cfg(windows)]
                win::copy_file(&n.path)?;
                #[cfg(target_os = "linux")]
                file_clipboard::copy_file(&n.path).map_err(|e| io::Error::other(e.to_string()))?;
            }
            Action::Reveal => {
                #[cfg(windows)]
                {
                    let path = n.path.clone();
                    self.shell(cx, move || win::reveal(&path));
                }
                #[cfg(not(windows))]
                {
                    let mut child = std::process::Command::new("xdg-open")
                        .arg(n.path.parent().unwrap_or(&n.path))
                        .spawn()?;
                    std::thread::spawn(move || child.wait());
                }
            }
            Action::Open => {
                #[cfg(windows)]
                {
                    let path = n.path.clone();
                    self.shell(cx, move || win::open(&path));
                }
                #[cfg(not(windows))]
                {
                    let mut child = std::process::Command::new("xdg-open")
                        .arg(&n.path)
                        .spawn()?;
                    std::thread::spawn(move || child.wait());
                }
            }
            Action::Edit(mode) => {
                self.picker = Default::default();
                if matches!(mode, Edit::Delete) {
                    if n.folder || self.selected.is_empty() {
                        return Err(io::Error::other("僅能刪除一般檔案"));
                    }
                    self.editing = Some(mode);
                    return Ok(());
                }
                let value = match mode {
                    Edit::Color(note) => format!(
                        "#{:06X}",
                        self.colors.resolve(&n.path, note).unwrap_or_else(|| self
                            .selected
                            .first()
                            .map_or(ACCENT, |i| COLORS[i % COLORS.len()]))
                    ),
                    Edit::Delete => unreachable!(),
                    Edit::Rename => n.name(),
                    Edit::Text(i) => i.map(|i| n.notes[i].clone()).unwrap_or_default(),
                    Edit::Workspace | Edit::New { .. } => String::new(),
                };
                if matches!(mode, Edit::Color(_)) {
                    self.picker.set(colors::parse(&value)?);
                }
                self.editing = Some(mode);
                self.input.update(cx, |s, cx| {
                    s.set_value(value, w, cx);
                    s.focus(w, cx);
                });
            }
            Action::Cancel => self.editing = None,
            Action::Save => {
                if matches!(self.editing, Some(Edit::Delete)) {
                    let (&index, parent) = self
                        .selected
                        .split_last()
                        .ok_or_else(|| io::Error::other("無法刪除根目錄"))?;
                    let close = self.preview.as_ref().is_some_and(|p| p.path == n.path);
                    let deleted = n.path.clone();
                    self.root
                        .get_mut(parent)
                        .delete_file(index, tree::recycle)?;
                    self.orders.forget(&deleted);
                    self.colors.forget(&deleted);
                    self.selected.pop();
                    self.editing = None;
                    if close {
                        self.slide_to(false);
                    }
                    self.message = "已刪除檔案".into();
                    return Ok(());
                }
                let value = self.input.read(cx).value();
                let mode = self.editing.unwrap();
                if let Edit::Color(note) = mode {
                    self.colors.set(&n.path, note, Some(colors::parse(&value)?));
                } else if let Edit::Text(i) = mode {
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
                    let parent = self.root.get_mut(&key);
                    let dest = parent.get(&[i]).path.clone();
                    if let Some(old) = &old {
                        self.orders.rename(old, &dest);
                        self.colors.rename(old, &dest);
                    }
                    self.orders.apply(parent);
                    let i = parent
                        .children
                        .as_ref()
                        .unwrap()
                        .iter()
                        .position(|item| item.path == dest)
                        .unwrap();
                    parent.page = i / parent.page_size;
                    key.push(i);
                    self.selected = key;
                    if old.is_some() {
                        self.slide_to(false);
                    }
                }
                self.editing = None;
            }
            Action::Zoom(d) => self.queue_zoom(d, Point::default()),
            Action::Page(d) => {
                self.transition = Some(Instant::now());
                let n = self.root.get_mut(&self.selected);
                if let Some(c) = &n.children {
                    n.page = n
                        .page
                        .saturating_add_signed(d)
                        .min(c.len().saturating_sub(1) / n.page_size);
                }
            }
        }
        Ok(())
    }
    fn button(&self, label: &'static str, a: Action, cx: &Context<Self>) -> impl IntoElement {
        let reader::Palette {
            ink,
            control,
            hover_bg,
            ..
        } = reader::palette(self.dark);
        let primary = matches!(a, Action::Save | Action::Search)
            || (matches!(a, Action::SearchBody) && self.search.as_ref().is_some_and(|s| s.body))
            || (matches!(a, Action::Thumbnails) && self.thumbs.on);
        // The highlight shows the state; a tooltip would keep the one it was opened with.
        let tip = matches!(a, Action::Thumbnails)
            .then(|| (SharedString::from("圖片縮圖開關"), self.dark));
        let danger = (primary && matches!(self.editing, Some(Edit::Delete)))
            || matches!(a, Action::RemoveText(_));
        div()
            .id(label)
            .flex()
            .items_center()
            .justify_center()
            .when_some(tip, |d, (text, dark)| {
                d.tooltip(move |_, cx| cx.new(|_| Tip(text.clone(), dark)).into())
            })
            .h(px(if self.editing.is_some() { 38. } else { 34. }))
            .px_3()
            .rounded(px(10.))
            .cursor_pointer()
            .bg(rgb(if danger {
                0xb42336
            } else if primary {
                ACCENT
            } else {
                control
            }))
            .text_color(rgb(if primary || danger { 0xffffff } else { ink }))
            .hover(move |s| {
                s.bg(rgb(if danger {
                    0x951c2e
                } else if primary {
                    0x1d4ed8
                } else {
                    hover_bg
                }))
            })
            .when_else(
                matches!(a, Action::Close | Action::Search),
                |d| {
                    if matches!(a, Action::Search) {
                        return d.px_0().size(px(34.)).child(
                            svg()
                                .data(icons::SEARCH)
                                .size(px(22.))
                                .text_color(rgb(0xffffff)),
                        );
                    }
                    d.px_0()
                        .w(px(34.))
                        .child(svg().data(icons::CLOSE).size(px(19.)).text_color(rgb(ink)))
                },
                |d| {
                    let glyph = match a {
                        Action::Thumbnails => {
                            return d.px_0().w(px(34.)).child(
                                svg()
                                    .data(icons::IMAGE)
                                    .size(px(21.))
                                    .text_color(rgb(if primary { 0xffffff } else { ink })),
                            );
                        }
                        Action::Page(i) | Action::Turn(i) => {
                            if i < 0 {
                                icons::CHEVRON_LEFT
                            } else {
                                icons::CHEVRON_RIGHT
                            }
                        }
                        Action::Zoom(z) => {
                            if z < 0. {
                                icons::REMOVE
                            } else {
                                icons::ADD
                            }
                        }
                        Action::SearchBody if primary => {
                            return d
                                .gap_1()
                                .child(
                                    svg()
                                        .data(icons::CHECK)
                                        .size(px(17.))
                                        .text_color(rgb(0xffffff)),
                                )
                                .child(label);
                        }
                        _ => return d.child(label),
                    };
                    d.px_0()
                        .w(px(34.))
                        .child(svg().data(glyph).size(px(21.)).text_color(rgb(ink)))
                },
            )
            .on_click(cx.listener(move |this, _, w, cx| {
                if let Err(e) = this.act(a, w, cx) {
                    this.message = e.to_string();
                }
                cx.notify();
            }))
    }
    /// Chooses the accent of every card from the colour preset, then lets
    /// colours picked by hand win. Returns the fill tint of every card.
    fn paint_colors(&self, cards: &mut [Card]) -> Vec<u32> {
        let depth = self.folder_key.len();
        let top: Vec<Option<usize>> = cards
            .iter()
            .filter(|c| c.parent == Some(0) && c.text.is_none())
            .map(|c| c.index.get(depth).copied())
            .collect();
        let count = top.len().max(1) as f32;
        let mut tints = Vec::with_capacity(cards.len());
        for c in cards.iter_mut() {
            let branch = c.index.get(depth).copied();
            let turn = match &c.polar {
                Some(p) => (p.angle + std::f32::consts::FRAC_PI_2) / std::f32::consts::TAU,
                None => top.iter().position(|&t| t == branch).unwrap_or(0) as f32 / count,
            };
            let (accent, tint) = self.scheme.pick(scheme::Spot { branch, turn }, self.dark);
            c.color = accent;
            tints.push(tint);
            if let Some(color) = self.colors.resolve(&self.root.get(&c.index).path, c.text) {
                c.color = color;
            }
        }
        tints
    }
    fn map(
        &self,
        w: &Window,
        cx: &Context<Self>,
        geometry: (Vec<Card>, Pixels),
    ) -> impl IntoElement {
        let reader::Palette { ink, canvas_bg, .. } = reader::palette(self.dark);
        let dark = self.dark;
        let z = self.zoom;
        let (mut cards, pivot) = geometry;
        let tints = self.paint_colors(&mut cards);
        let stride = STRIDE;
        let offset = self.map_origin(pivot, w);
        let pos = |c: &Card| offset + point(px(c.x * stride * z), px(c.y * z));
        let radial = self.direction == Direction::Around;
        let heights: Vec<f32> = cards.iter().map(|c| c.height).collect();
        let height = |i: usize| heights[i];
        let edges: Vec<_> = cards
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                Some((
                    pos(&cards[c.parent?]),
                    pos(c),
                    c.color,
                    height(c.parent?),
                    height(i),
                    c.parent == Some(0),
                ))
            })
            .collect();
        let lifted = self.sorting.active.as_ref().and_then(|d| {
            cards
                .iter()
                .position(|c| c.text.is_none() && c.index == d.source)
        });
        let shapes = match (lifted, &self.sorting.active) {
            (Some(id), Some(d)) if !cx.reduce_motion() => goo::shapes(&cards, id, d.trail.lag),
            _ => Default::default(),
        };
        let glass = self.glass.clone();
        let labels: Vec<_> = cards
            .iter()
            .enumerate()
            // The lifted liquid shape paints its own opaque, deforming backing.
            .filter(|(id, _)| Some(*id) != lifted || !shapes.contains_key(id))
            .map(|(i, c)| {
                Bounds::new(
                    pos(c) + point(px(0.), px((H - height(i)) * 0.5 * z)),
                    label_size(z, height(i)),
                )
            })
            .collect();
        // Sunburst wedges and ring guides of the circular arrangement.
        let guides = radial.then(|| {
            let center = pos(&cards[0]) + point(px(W * z / 2.), px(H * z / 2.));
            let mut rings: Vec<(f32, f32)> = vec![];
            let mut wedges = vec![];
            let mut reach = 0f32;
            for c in &cards {
                reach = reach.max((c.x * STRIDE).hypot(c.y) + W / 2.);
                if c.parent == Some(0)
                    && c.text.is_none()
                    && let Some(p) = &c.polar
                {
                    let ring = (p.ring.rx, p.ring.ry);
                    if !rings.contains(&ring) {
                        rings.push(ring);
                    }
                    wedges.push((p.sector.0, p.sector.1, c.color));
                }
            }
            // Dozens of wedges would only add noise.
            if wedges.len() > 48 {
                wedges.clear();
            }
            Guides {
                center,
                rings,
                wedges,
                reach: (reach + 36.) * z,
                z,
                dark,
            }
        });
        // Many spokes are drawn lighter so they do not bury the labels.
        let busy = cards.iter().filter(|c| c.parent == Some(0)).count();
        let spoke_alpha = if radial && busy > 24 {
            (0x99 as f32 * (24. / busy as f32).powf(0.75)).max(0x14 as f32) as u32
        } else {
            0x99
        };
        let mut map = div()
            .id("map")
            .on_drag_move::<DragLabel>(cx.listener(|this, e: &DragMoveEvent<DragLabel>, _, cx| {
                if let Some(d) = &mut this.sorting.active {
                    d.update(e.event.position);
                    cx.notify();
                }
            }))
            .on_drop(cx.listener(|this, _: &DragLabel, w, cx| {
                if let Some(mut d) = this.sorting.active.take() {
                    d.update(w.mouse_position());
                    let path = this.root.get(&d.source).path.clone();
                    let mut dest = d.source;
                    *dest.last_mut().unwrap() = d.target;
                    this.move_label(&path, &dest, cx);
                    cx.notify();
                }
            }))
            .relative()
            .flex_1()
            .overflow_hidden()
            .rounded(px(PANE_RADIUS - 1.))
            .bg(rgb(canvas_bg))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, _| {
                    this.thumbs.dismiss();
                    this.zoom_motion = None;
                    this.drag = Some(e.position)
                }),
            )
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if e.dragging() {
                    if let Some(last) = this.drag.as_mut() {
                        this.offset += e.position - *last;
                        *last = e.position;
                        this.schedule_save(cx);
                        cx.notify();
                    }
                } else {
                    this.drag = None;
                }
            }))
            .on_scroll(cx.listener(|this, e: &ScrollEvent, w, cx| {
                if this.sorting.active.is_some() {
                    return;
                }
                let delta = match e.delta {
                    ScrollDelta::Lines(lines) => lines.y.clamp(-1., 1.) * 0.1,
                    ScrollDelta::Pixels(p) => (f32::from(p.y) / 400.).clamp(-0.15, 0.15),
                };
                let anchor = e.position
                    - point(
                        px(SIDE + INSET + 1.) + this.map_width(w) / 2.,
                        w.viewport_size().height / 2.,
                    );
                this.thumbs.dismiss();
                this.queue_zoom(delta, anchor);
                this.schedule_save(cx);
                cx.notify();
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        let origin = bounds.origin;
                        let mut scene = glass::Scene {
                            size: bounds.size,
                            background: canvas_bg,
                            lines: vec![],
                            curves: vec![],
                            zoom: z,
                        };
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
                                    let color =
                                        (if dark { 0xa0c1d800 } else { 0x46688b00 }) | alpha;
                                    scene.lines.push((vertical, at, color));
                                    window
                                        .paint_quad(fill(Bounds::new(origin + p, sz), rgba(color)));
                                }
                                i += 1;
                            }
                        }
                        if let Some(guides) = &guides {
                            guides.paint(window, origin);
                        }
                        for (a, b, col, ha, hb, spoke) in edges {
                            let (port, end_port, d) = if radial && spoke {
                                // First ring: straight spokes along the ray from the centre.
                                let delta = b - a;
                                if delta.magnitude() < 1. {
                                    continue;
                                }
                                let scale = |h: f32| {
                                    0.5 * z
                                        / (f32::from(delta.x).abs() / W)
                                            .max(f32::from(delta.y).abs() / h)
                                };
                                (delta * scale(ha), delta * scale(hb), Point::default())
                            } else if radial {
                                // Deeper cards hang beside their parent like a tree branch.
                                let sign = if b.x > a.x { 1. } else { -1. };
                                let gap = (f32::from((b - a).x).abs() - W * z).max(0.);
                                (
                                    point(px(sign * W * z / 2.), px(0.)),
                                    point(px(sign * W * z / 2.), px(0.)),
                                    point(px(sign * gap * 0.52), px(0.)),
                                )
                            } else {
                                let sign = if b.x > a.x { 1. } else { -1. };
                                (
                                    point(px(sign * W * z / 2.), px(0.)),
                                    point(px(sign * W * z / 2.), px(0.)),
                                    point(px(sign * (stride - W) * 0.52 * z), px(0.)),
                                )
                            };
                            let mid = origin + point(px(W * z / 2.), px(H * z / 2.));
                            let start = mid + a + port;
                            let end = mid + b - end_port;
                            let mut path = PathBuilder::stroke(px(2. * z));
                            path.move_to(start);
                            path.cubic_bezier_to(end, start + d, end - d);
                            if let Ok(path) = path.build() {
                                let color = (col << 8) | if spoke { spoke_alpha } else { 0x99 };
                                scene.curves.push((start - origin, end - origin, d, color));
                                window.paint_path(path, rgba(color));
                            }
                        }
                        glass.paint(window, cx, bounds, scene, &labels);
                    },
                )
                .absolute()
                .size_full(),
            );
        let mut ripple_on = None;
        // Paint the original card last, above its moving siblings.
        for id in (0..cards.len())
            .filter(|i| Some(*i) != lifted)
            .chain(lifted)
        {
            let c = &cards[id];
            let p = pos(c) + point(px(0.), px((H - height(id)) * 0.5 * z));
            let key = c.index.clone();
            let n = self.root.get(&key);

            if let Some(i) = c.text {
                let accent = c.color;
                let note_key = key.clone();
                map = map.child(
                    div()
                        .id(("text", id))
                        .absolute()
                        .left(p.x)
                        .top(p.y)
                        .w(label_size(z, SHORT_H).width)
                        .h(label_size(z, SHORT_H).height)
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(9. * z))
                        .px(px(12. * z))
                        .rounded(px(RADIUS * z))
                        .bg(rgba((accent << 8) | 0x55))
                        .border_l_4()
                        .border_color(rgb(accent))
                        .cursor_pointer()
                        .hover(move |s| s.bg(rgba((accent << 8) | if dark { 0x68 } else { 0x99 })))
                        .child(
                            div()
                                .flex_1()
                                .truncate()
                                .text_size(px(14. * z))
                                .child(n.notes[i].clone()),
                        )
                        .child(
                            div()
                                .text_color(rgb(scheme::subtle(dark)))
                                .text_size(px(12. * z))
                                .child(format!("{:02}", i + 1)),
                        )
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                                this.selected = note_key.clone();
                                this.menu = Some(Menu::new(e.position, Some(i)));
                                this.message.clear();
                                cx.stop_propagation();
                                cx.notify();
                            }),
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
            if self.search.is_none()
                && let Some((path, start)) = &self.spotlight
                && path == &n.path
            {
                ripple_on = Some((id, p, start.elapsed().as_secs_f32()));
            }
            let col = c.color;
            let open = n.children.is_some();
            let fill = self.colors.resolve(&n.path, None).unwrap_or(tints[id]);
            let liquid = shapes.get(&id);
            if let Some(shape) = liquid {
                map = map.child(shape.layer(
                    p,
                    z,
                    fill,
                    col,
                    selected,
                    lifted == Some(id),
                    canvas_bg,
                ));
            }
            let p = p + liquid.map_or(Point::default(), |s| s.content_offset() * z);
            let full = if key.is_empty() {
                self.workspace_name(&self.root.path)
            } else {
                n.name()
            };
            let pictured = !n.folder && c.height == thumbs::CARD_H;
            // Files share their row with the modified time; keep the extension visible.
            let shown = if n.folder {
                full.clone()
            } else {
                shorten(&full, if pictured { 180. } else { 150. }, 15.)
            };
            let tip: SharedString = if n.folder {
                full.clone().into()
            } else {
                format!("{full}\n{}", n.modified).into()
            };
            let target = key.clone();
            let source = key.clone();
            let toggle = key.clone();
            let owner = cx.entity().downgrade();
            let (glyph, color) = icons::item(&n.path, n.folder, dark);
            let icon = svg()
                .data(glyph)
                .size(px(27. * z))
                .flex_shrink_0()
                .text_color(rgb(color));
            // Over a thumbnail the enlarged picture names the file instead.
            let tooltip = !(pictured && self.thumbs.hover.as_ref() == Some(&n.path));
            map = map.child(
                div()
                    .id(("node", id))
                    .absolute()
                    .left(p.x)
                    .top(p.y)
                    .w(label_size(z, c.height).width)
                    .h(label_size(z, c.height).height)
                    .flex_shrink_0()
                    .rounded(px(RADIUS * z))
                    .border_1()
                    .when(selected, |d| {
                        d.border_2().shadow(vec![BoxShadow {
                            color: rgba((col << 8) | if dark { 0x80 } else { 0x66 }).into(),
                            offset: point(px(0.), px(2. * z)),
                            blur_radius: px(18. * z),
                            spread_radius: px(1. * z),
                            inset: false,
                        }])
                    })
                    .cursor_pointer()
                    .when(tooltip, |d| {
                        d.tooltip(move |_, cx| cx.new(|_| Tip(tip.clone(), dark)).into())
                    })
                    .when_else(
                        liquid.is_some(),
                        |d| d.border_color(rgba(0)),
                        |d| {
                            d.border_color(rgb(col))
                                .bg(rgba((fill << 8) | 0x5c))
                                .hover(move |s| {
                                    s.bg(rgba((fill << 8) | if dark { 0x73 } else { 0x88 }))
                                })
                        },
                    )
                    .flex()
                    .items_center()
                    .px(px(if pictured { thumbs::PAD - 1. } else { 12. } * z))
                    .gap(px(10. * z))
                    .map(|d| {
                        if pictured {
                            d.child(self.thumb_box(&c.index, &n.path, icon, cx))
                        } else {
                            d.child(icon)
                        }
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .flex()
                            .when(n.folder || pictured, |d| d.flex_col())
                            .when(!n.folder && !pictured, |d| {
                                d.items_center().gap(px(10. * z))
                            })
                            .child(
                                div()
                                    .min_w_0()
                                    .when(!n.folder && !pictured, |d| d.flex_1())
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(px(15. * z))
                                    .text_color(rgb(ink))
                                    .child(shown),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .text_size(px(11. * z))
                                    .text_color(rgb(scheme::subtle(dark)))
                                    .child(if n.folder {
                                        n.children.as_ref().map_or_else(
                                            || "資料夾".to_string(),
                                            |kids| format!("{} 個項目", kids.len()),
                                        )
                                    } else {
                                        n.modified.clone()
                                    }),
                            ),
                    )
                    .when(n.folder, |d| {
                        d.child(
                            div()
                                .id("expand")
                                .size(px(26. * z))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.selected = toggle.clone();
                                    let n = this.root.get_mut(&toggle);
                                    if n.children.is_some() {
                                        n.children = None;
                                    } else if let Err(e) = n.expand() {
                                        this.message = e.to_string();
                                    } else {
                                        this.orders.apply(n);
                                    }
                                    this.schedule_save(cx);
                                    cx.notify();
                                }))
                                .text_size(px(18. * z))
                                .text_color(rgb(ink))
                                .child(
                                    svg()
                                        .data(if open { icons::REMOVE } else { icons::ADD })
                                        .size(px(19. * z))
                                        .text_color(rgb(ink)),
                                ),
                        )
                    })
                    .when(key != self.folder_key, |d| {
                        d.on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, e: &MouseDownEvent, _, cx| {
                                this.sorting.press = e.position;
                                this.drag = None;
                                cx.stop_propagation();
                            }),
                        )
                        .on_drag(DragLabel, move |_, _, w, cx| {
                            let _ = owner.update(cx, |this, cx| {
                                this.start_sort(source.clone(), w);
                                cx.notify();
                            });
                            cx.new(|_| DragLabel)
                        })
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            this.selected = target.clone();
                            this.menu = Some(Menu::new(e.position, None));
                            this.message.clear();
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                        this.message.clear();
                        this.selected = key.clone();
                        if e.click_count() == 2 {
                            if this.root.get(&key).folder {
                                this.enter_folder(key.clone(), cx);
                            } else {
                                this.show(cx);
                            }
                        }
                        cx.notify();
                    })),
            );
        }
        if let Some((id, at, elapsed)) = ripple_on {
            map = map.child(ripple::view(
                at,
                size(px(W * z), px(height(id) * z)),
                z,
                cards[id].color,
                tints[id],
                elapsed,
                cx.reduce_motion(),
            ));
        }
        let canvas = size(self.map_width(w), map_height(w));
        map.children(self.thumb_overlays(canvas, cx.reduce_motion()))
    }
    /// Where the root card's reference box starts, in canvas pixels.
    fn map_origin(&self, pivot: Pixels, w: &Window) -> Point<Pixels> {
        self.offset
            + point(
                self.map_width(w) / 2. - pivot * self.zoom,
                map_height(w) / 2. - px(H / 2. * self.zoom),
            )
    }
}
/// Rough rendered width of `name` in pixels, enough to decide on shortening.
fn text_width(name: &str, size: f32) -> f32 {
    name.chars()
        .map(|c| {
            size * if c.is_ascii() {
                if c.is_ascii_uppercase() {
                    0.68
                } else if c.is_ascii_digit() {
                    0.56
                } else if "-._ ()',".contains(c) {
                    0.38
                } else {
                    0.52
                }
            } else {
                0.98
            }
        })
        .sum()
}
/// Keeps both ends of a long file name: the start says what it is and the end
/// keeps the extension that says what kind it is.
fn shorten(name: &str, room: f32, size: f32) -> String {
    if text_width(name, size) <= room {
        return name.to_owned();
    }
    let chars: Vec<char> = name.chars().collect();
    let dot = name.rfind('.').filter(|&i| i > 0 && name.len() - i <= 8);
    let tail = dot.map_or(0, |i| name[i..].chars().count()) + 3;
    let tail = tail.min(chars.len() / 2);
    let suffix: String = chars[chars.len() - tail..].iter().collect();
    let budget = room - text_width(&suffix, size) - size;
    let mut head = String::new();
    for &c in &chars[..chars.len() - tail] {
        let next = text_width(&format!("{head}{c}"), size);
        if next > budget {
            break;
        }
        head.push(c);
    }
    format!("{head}…{suffix}")
}
/// Full name shown while hovering a label.
struct Tip(SharedString, bool);
impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let p = reader::palette(self.1);
        div()
            .max_w(px(560.))
            .px_3()
            .py_2()
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.surface))
            .text_color(rgb(p.ink))
            .text_size(px(13.))
            .shadow_md()
            .child(self.0.clone())
    }
}

/// Decoration behind the circular arrangement: one faint wedge per branch
/// and a guide for every ring the first level sits on.
struct Guides {
    center: Point<Pixels>,
    rings: Vec<(f32, f32)>,
    wedges: Vec<(f32, f32, u32)>,
    reach: f32,
    z: f32,
    dark: bool,
}
impl Guides {
    fn paint(&self, window: &mut Window, origin: Point<Pixels>) {
        let center = origin + self.center;
        let at = |radius: f32, angle: f32| {
            center + point(px(radius * angle.cos()), px(radius * angle.sin()))
        };
        let inner = 26. * self.z;
        // Each wedge is painted in a few bands that fade towards the rim.
        const BANDS: usize = 5;
        for &(lo, hi, color) in &self.wedges {
            // A hairline gap keeps neighbouring wedges apart.
            let (lo, hi) = (lo + 0.004, hi - 0.004);
            if hi <= lo {
                continue;
            }
            let steps = (((hi - lo) / 0.08).ceil() as usize).max(2);
            for band in 0..BANDS {
                let from = inner + (self.reach - inner) * band as f32 / BANDS as f32;
                let to = inner + (self.reach - inner) * (band + 1) as f32 / BANDS as f32;
                let mut path = PathBuilder::fill();
                path.move_to(at(from, lo));
                for i in 0..=steps {
                    path.line_to(at(to, lo + (hi - lo) * i as f32 / steps as f32));
                }
                for i in (0..=steps).rev() {
                    path.line_to(at(from, lo + (hi - lo) * i as f32 / steps as f32));
                }
                path.close();
                if let Ok(path) = path.build() {
                    let fade = 1. - band as f32 / (BANDS as f32 + 1.);
                    let base = if self.dark { 0x1a } else { 0x14 } as f32;
                    window.paint_path(path, rgba((color << 8) | (base * fade) as u32));
                }
            }
        }
        let ink = if self.dark { 0xa0c1d8 } else { 0x46688b };
        for &(rx, ry) in &self.rings {
            let mut path = PathBuilder::stroke(px(1.2 * self.z.max(0.8)));
            for i in 0..=96 {
                let t = i as f32 / 96. * std::f32::consts::TAU;
                let p = center + point(px(rx * self.z * t.cos()), px(ry * self.z * t.sin()));
                if i == 0 {
                    path.move_to(p)
                } else {
                    path.line_to(p)
                }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, rgba((ink << 8) | 0x26));
            }
        }
    }
}

fn context_groups(n: &Node, siblings: Option<(usize, usize)>) -> Vec<Vec<(&'static str, Action)>> {
    let edit = |e: Edit| (e.label(), Action::Edit(e));
    let mut open = vec![];
    if !n.folder {
        open.push(("預覽文件", Action::Preview));
    }
    open.extend([("打開", Action::Open), ("在檔案總管中開啟", Action::Reveal)]);
    let mut manage = vec![("複製", Action::CopyFile), ("複製路徑", Action::CopyPath)];
    if siblings.is_some() {
        manage.push(edit(Edit::Rename));
    }
    let mut create = vec![];
    for (inside, available) in [(false, siblings.is_some()), (true, n.folder)] {
        if available {
            for file in [true, false] {
                create.push(edit(Edit::New { file, inside }));
            }
        }
    }
    let annotate = vec![edit(Edit::Text(None)), edit(Edit::Color(None))];
    let mut arrange = vec![];
    if let Some((i, len)) = siblings {
        if i >= n.page_size {
            arrange.push(("移到上一頁", Action::MovePage(-1)));
        }
        if i / n.page_size + 1 < len.div_ceil(n.page_size) {
            arrange.push(("移到下一頁", Action::MovePage(1)));
        }
    }
    if n.folder {
        arrange.push(("預設排序", Action::Sort(order::Sort::Name)));
    }
    arrange.push(("重新整理", Action::Refresh));
    let mut groups = vec![open, manage, create, annotate, arrange];
    groups.retain(|g| !g.is_empty());
    if !n.folder && n.path.is_file() && !n.path.is_symlink() {
        groups.push(vec![edit(Edit::Delete)]);
    }
    groups
}

// GPUI clips children to rectangular bounds. Cover the four cutouts after
// painting the map, then put the antialiased outline above the moving cards.
fn pane_frame(backdrop: u32, line: u32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let r = px(PANE_RADIUS)
                .min(bounds.size.width / 2.)
                .min(bounds.size.height / 2.);
            if r <= px(0.) {
                return;
            }
            let mut mask = PathBuilder::fill();
            for (corner, dx, dy) in [
                (bounds.origin, 1., 1.),
                (bounds.top_right(), -1., 1.),
                (bounds.bottom_right(), -1., -1.),
                (bounds.bottom_left(), 1., -1.),
            ] {
                let at = |x: f32, y: f32| corner + point(r * (x * dx), r * (y * dy));
                // Cubic approximation of a quarter circle, mirrored into each corner.
                let k = 1. - 0.5522848;
                mask.move_to(corner);
                mask.line_to(at(1., 0.));
                mask.cubic_bezier_to(at(0., 1.), at(k, 0.), at(0., k));
                mask.close();
            }
            if let Ok(path) = mask.build() {
                window.paint_path(path, rgb(backdrop));
            }
            window.paint_quad(outline(bounds, rgb(line), BorderStyle::Solid).corner_radii(r));
        },
    )
    .absolute()
    .inset_0()
}

impl Render for Manager {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        if let Some(m) = &self.zoom_motion {
            let next = if cx.reduce_motion() {
                m.target
            } else {
                m.sample(now)
            };
            let delta = next - self.zoom;
            zoom_at(&mut self.offset, &mut self.zoom, delta, m.anchor);
            if next == m.target {
                self.zoom_motion = None;
            } else {
                w.request_animation_frame();
            }
        }
        if let Some(slide) = &self.theme_slide {
            if cx.reduce_motion() || slide.sample(now).1 {
                self.theme_slide = None;
            } else {
                w.request_animation_frame();
            }
        }
        if let Some(closing) = self.search.as_ref().and_then(|s| s.closing.as_ref()) {
            if cx.reduce_motion() || closing.sample(now).1 {
                self.search = None;
                if let Some((_, start)) = &mut self.spotlight {
                    *start = now;
                }
            } else {
                w.request_animation_frame();
            }
        }
        if let Some((_, start)) = &self.spotlight
            && self.search.is_none()
        {
            let elapsed = start.elapsed().as_secs_f32();
            let still = cx.reduce_motion();
            if ripple::over(elapsed, still) || self.page != Page::Files {
                self.spotlight = None;
            } else if !still {
                w.request_animation_frame();
            } else if self.ripple_timer.is_none() {
                // Reduced motion draws no frames of its own: wake once to clear the ring.
                let left = ripple::STILL_SECONDS - elapsed + 0.05;
                self.ripple_timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs_f32(left))
                        .await;
                    let _ = this.update(cx, |this, cx| {
                        this.ripple_timer = None;
                        cx.notify();
                    });
                }));
            }
        }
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
        if let Some(p) = &mut self.preview
            && let media::View::Movie(v) = &mut p.view
            && v.tick()
        {
            w.request_animation_frame();
        }
        let mut geometry = if self.page == Page::Files {
            Some(self.map_geometry(w, cx))
        } else {
            self.sorting = Default::default();
            None
        };
        if let Some((cards, _)) = &mut geometry
            && self.direction == Direction::Around
            && !cx.reduce_motion()
            && self.sorting.active.is_none()
            && self.sorting.motions_idle()
        {
            if self.glide.apply(cards, now) {
                w.request_animation_frame();
            }
        } else {
            self.glide = Default::default();
        }
        if self.fit {
            self.fit = false;
            if self.direction == Direction::Around
                && let Some((cards, _)) = &geometry
            {
                let target = fit_zoom(cards, self.map_width(w), map_height(w));
                if (target - self.zoom).abs() > 0.005 {
                    self.queue_zoom(target - self.zoom, Point::default());
                }
            }
        }
        self.thumbs_frame(geometry.as_ref(), w, cx);
        let n = self.root.get(&self.selected);
        let pages = n
            .children
            .as_ref()
            .map_or(0, |c| c.len().div_ceil(n.page_size));

        let reader::Palette {
            ink,
            gray,
            line,
            surface,
            hover_bg,
            ..
        } = reader::palette(self.dark);
        if self.last_page != self.page {
            self.last_page = self.page;
            self.transition = Some(Instant::now());
        }
        let mut progress = 1.;
        if let Some(start) = self.transition {
            let t = start.elapsed().as_secs_f32() / 0.19;
            if t >= 1. || cx.reduce_motion() {
                self.transition = None;
            } else {
                progress = 1. - (1. - t).powi(3);
                w.request_animation_frame();
            }
        }
        let btn = |label, a| self.button(label, a, cx);
        let backdrop = if self.dark { 0x0a111c } else { 0xe8eef6 };
        let shell = div()
            .size_full()
            .relative()
            .flex()
            .font_family(if cfg!(windows) {
                "Microsoft JhengHei UI"
            } else {
                "Noto Sans CJK TC"
            })
            .text_size(px(13.))
            .text_color(rgb(ink))
            .bg(rgb(backdrop))
            .child(self.sidebar(cx));
        let viewport = w.viewport_size();
        let with_editor = |view: Div| {
            view.when_some(self.editing, |view, mode| {
                view.child(self.editor(mode, viewport, cx))
            })
        };
        if self.page != Page::Files {
            return with_editor(
                shell.child(
                    div()
                        .flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .relative()
                        .top(px(10. * (1. - progress)))
                        .opacity(progress)
                        .child(self.dashboard(cx)),
                ),
            );
        }
        let mut view = shell.child(
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .p(px(INSET))
                .child(
                    div()
                        .relative()
                        .min_w_0()
                        .flex_1()
                        .min_h_0()
                        .rounded(px(PANE_RADIUS))
                        .overflow_hidden()
                        .p(px(1.))
                        .shadow_sm()
                        .flex()
                        .flex_col()
                        .opacity(progress)
                        .top(px(10. * (1. - progress)))
                        .child(self.map(w, cx, geometry.unwrap()))
                        .child(self.breadcrumbs(self.map_width(w), cx))
                        .child(
                            div()
                                .absolute()
                                .top_4()
                                .right_4()
                                .occlude()
                                .w(px(TOOLBAR_WIDTH))
                                .flex()
                                .items_center()
                                .justify_between()
                                .p_1()
                                .border_1()
                                .border_color(rgb(line))
                                .shadow_md()
                                .rounded_xl()
                                .bg(rgb(surface))
                                .child(btn("搜尋", Action::Search))
                                .child(btn("圖片縮圖", Action::Thumbnails))
                                .child(div().w(px(1.)).h(px(20.)).bg(rgb(line)))
                                .child(btn("−", Action::Zoom(-0.1)))
                                .child(
                                    div()
                                        .id("zoom-fit")
                                        .w(px(52.))
                                        .text_center()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .cursor_pointer()
                                        .child(format!("{:.0}%", self.zoom * 100.))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            // Re-centre; the circle also zooms to fit.
                                            this.offset = Point::default();
                                            if this.direction == Direction::Around {
                                                this.fit = true;
                                            } else {
                                                let back = 1. - this.zoom;
                                                this.queue_zoom(back, Point::default());
                                            }
                                            this.schedule_save(cx);
                                            cx.notify();
                                        })),
                                )
                                .child(btn("＋", Action::Zoom(0.1))),
                        )
                        .when(pages > 1, |d| {
                            d.child(
                                div()
                                    .absolute()
                                    .bottom_4()
                                    .right_4()
                                    .occlude()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .p_1()
                                    .rounded_xl()
                                    .shadow_md()
                                    .bg(rgb(surface))
                                    .child(btn("‹", Action::Page(-1)))
                                    .child(format!("{} / {}", n.page + 1, pages))
                                    .child(btn("›", Action::Page(1))),
                            )
                        })
                        .child(pane_frame(backdrop, line)),
                )
                .when_some(self.preview.as_ref(), |v, p| {
                    // Clip the moving edge while keeping the document at its final width.
                    v.child(
                        div()
                            .flex()
                            .flex_shrink_0()
                            .h_full()
                            .overflow_hidden()
                            .w(panel(content_width(w), self.split) * self.reveal)
                            .child(
                                div()
                                    .w(px(GAP))
                                    .flex_shrink_0()
                                    .h_full()
                                    .rounded_full()
                                    .cursor(CursorStyle::ResizeLeftRight)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        div().rounded_full().w(px(4.)).h(px(52.)).bg(rgb(0x4974b9)),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, e: &MouseDownEvent, w, cx| {
                                            this.drag = None;
                                            this.resizing = this.slide.is_none().then(|| {
                                                (e.position.x, panel(content_width(w), this.split))
                                            });
                                            cx.notify();
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .w((panel(content_width(w), self.split) - px(GAP)).max(px(1.)))
                                    .flex_shrink_0()
                                    .h_full()
                                    .rounded(px(PANE_RADIUS))
                                    .bg(rgb(surface))
                                    .overflow_hidden()
                                    .border_1()
                                    .border_color(rgb(line))
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .p_4()
                                            .gap_2()
                                            .border_b_1()
                                            .border_color(rgb(line))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .truncate()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_size(px(18.))
                                                    .child(p.title.clone()),
                                            )
                                            .when_some(p.count(), |d, count| {
                                                d.child(div().text_color(rgb(gray)).child(count))
                                            })
                                            .child(btn("關閉", Action::Close)),
                                    )
                                    .child(self.reader(p, w, cx)),
                            ),
                    )
                }),
        );
        if self.resizing.is_some() {
            view = view.child(
                div()
                    .absolute()
                    .size_full()
                    .occlude()
                    .cursor(CursorStyle::ResizeLeftRight)
                    .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, w, cx| {
                        if e.dragging()
                            && let Some((start, initial)) = this.resizing
                        {
                            let width = content_width(w);
                            let desired = initial + (start - e.position.x);
                            this.split =
                                f32::from(panel(width, f32::from(desired) / f32::from(width)))
                                    / f32::from(width);
                            this.schedule_save(cx);
                        } else {
                            this.resizing = None;
                        }
                        cx.notify();
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.resizing = None;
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
                    .left(px(SIDE + 16.))
                    .p_3()
                    .rounded_lg()
                    .bg(rgb(ink))
                    .text_color(rgb(surface))
                    .child(self.message.clone())
                    .child(btn("知道了", Action::Cancel)),
            );
        }
        if let Some(state) = self.menu {
            let pos = state.pos;
            let siblings = self
                .selected
                .split_last()
                .map(|(&i, key)| (i, self.root.get(key).children.as_ref().unwrap().len()));
            let groups = if let Some(i) = state.note {
                vec![vec![
                    ("編輯文字", Action::Edit(Edit::Text(Some(i)))),
                    ("標籤顏色", Action::Edit(Edit::Color(Some(i)))),
                ]]
            } else {
                context_groups(n, siblings.filter(|_| self.selected != self.folder_key))
            };
            let size = w.viewport_size();
            let rows = groups.iter().map(Vec::len).sum::<usize>();
            let height = px(80. + rows as f32 * 36. + (groups.len() - 1) as f32 * 11.);
            let left = pos.x.min(size.width - px(submenu::WIDTH + 8.)).max(px(0.));
            let mut menu = div()
                .id("context-menu")
                .max_h(size.height)
                .overflow_y_scroll()
                .absolute()
                .left(left)
                .top(pos.y.min(size.height - height).max(px(0.)))
                .occlude()
                .w(px(submenu::WIDTH))
                .p_2()
                .rounded(px(16.))
                .shadow_lg()
                .bg(rgb(surface))
                .border_1()
                .border_color(rgb(line))
                .child({
                    let (glyph, tint) = icons::item(&n.path, n.folder, self.dark);
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_3()
                        .h(px(44.))
                        .mb_2()
                        .rounded(px(10.))
                        .bg(rgb(reader::palette(self.dark).canvas_bg))
                        .child(
                            svg()
                                .data(glyph)
                                .size(px(21.))
                                .flex_shrink_0()
                                .text_color(rgb(tint)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(if self.selected.is_empty() {
                                    self.workspace_name(&n.path)
                                } else {
                                    n.name()
                                }),
                        )
                });
            for (index, items) in groups.into_iter().enumerate() {
                if index > 0 {
                    menu = menu.child(div().mx_2().my(px(5.)).h(px(1.)).bg(rgb(line)));
                }
                for (label, action) in items {
                    let sub = match action {
                        Action::Sort(_) => Some(Sub::Sort),
                        Action::Edit(Edit::Color(_)) => Some(Sub::Color),
                        _ => None,
                    };
                    let danger = matches!(action, Action::Edit(Edit::Delete));
                    let red = if self.dark { 0xff929a } else { 0xb42336 };
                    let danger_bg = if self.dark { 0x50232f } else { 0xffeded };
                    menu = menu.child(
                        div()
                            .id(label)
                            .h(px(36.))
                            .flex()
                            .items_center()
                            .rounded(px(9.))
                            .px_3()
                            .cursor_pointer()
                            .gap(px(10.))
                            .text_color(rgb(if danger { red } else { ink }))
                            .hover(move |s| s.bg(rgb(if danger { danger_bg } else { hover_bg })))
                            .child(
                                svg()
                                    .data(icons::menu(action))
                                    .size(px(19.))
                                    .flex_shrink_0()
                                    .text_color(rgb(if danger { red } else { gray })),
                            )
                            .child(label)
                            .when(sub.is_some(), |d| {
                                d.child(div().flex_1()).child(
                                    svg()
                                        .data(icons::CHEVRON_RIGHT)
                                        .size(px(17.))
                                        .text_color(rgb(gray)),
                                )
                            })
                            .when(sub.is_some() && state.sub == sub, |d| {
                                d.bg(rgb(hover_bg)).text_color(rgb(if self.dark {
                                    0x93c5fd
                                } else {
                                    ACCENT
                                }))
                            })
                            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                                this.open_sub(sub, e.position.y, cx)
                            }))
                            .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                                if sub.is_some() {
                                    this.open_sub(sub, e.position().y, cx);
                                    return;
                                }
                                if let Err(e) = this.act(action, w, cx) {
                                    this.message = e.to_string()
                                }
                                cx.notify();
                            })),
                    );
                }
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
                .child(menu)
                .when_some(state.sub, |d, sub| {
                    d.child(self.submenu(state, sub, left, size, cx))
                });
        }
        if let Some(state) = &self.search {
            view = view.child(self.search_dialog(state, w, cx));
        }
        with_editor(view)
    }
}
fn window_icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    let png = include_bytes!("../assets/icon/branchfile.png");
    Some(std::sync::Arc::new(
        image::load_from_memory(png).ok()?.into_rgba8(),
    ))
}
fn main() -> io::Result<()> {
    crash::install();
    if std::env::args_os().nth(1).is_some_and(|a| a == "--mcp") {
        std::process::exit(mcp::run());
    }
    let mut names = workspace::Names::new();
    let mut history = workspace::history(&mut names);
    let mut notice = String::new();
    let mut root = match std::env::args_os().nth(1) {
        // Used by the MCP server: the last folder, or the home page. Never another.
        Some(flag) if flag == launch::OPEN_LAST => {
            match history.first().map(|last| home::open(last.clone())) {
                Some(Ok(root)) => root,
                Some(Err(_)) => {
                    notice = "上次使用的資料夾已無法開啟，請從首頁選擇工作區".into();
                    Node::unloaded()
                }
                None => {
                    notice = "請從首頁選擇或建立工作區".into();
                    Node::unloaded()
                }
            }
        }
        Some(path) => home::open(path.into())?,
        None => Node::unloaded(),
    };
    let page = if root.path.as_os_str().is_empty() {
        Page::Home
    } else {
        home::remember(&mut history, &root.path);
        Page::Files
    };
    let pagination = workspace::pagination();
    root.repaginate(pagination.size(), None);
    let direction = workspace::direction();
    let saved = workspace::Workspace::load(&mut root);
    let colors = saved.as_ref().map(|s| s.colors.clone()).unwrap_or_default();
    let orders = saved.as_ref().map(|s| s.orders.clone()).unwrap_or_default();
    let dark = workspace::theme().unwrap_or_else(|| saved.as_ref().is_some_and(|s| s.dark));
    let first_run = saved.is_none();
    let (zoom, [x, y], split) = saved
        .map(|s| {
            (
                s.zoom.clamp(0.5, 2.),
                s.offset_for(direction),
                s.split.clamp(0., 1.),
            )
        })
        .unwrap_or((1., [0., 0.], 0.38));
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        reader::theme(dark, cx);

        let bounds = Bounds::centered(None, size(px(1130.), px(780.)), cx);
        gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                // X11 takes the icon from the window; Windows from the executable.
                icon: (!cfg!(windows)).then(window_icon).flatten(),
                ..Default::default()
            },
            cx,
            move |w, cx| {
                w.set_window_title("Branchfile");
                let input = cx.new(|cx| InputState::new(w, cx));
                let page_input =
                    cx.new(|cx| InputState::new(w, cx).default_value(pagination.limit.to_string()));
                let manager = cx.new(|_| Manager {
                    pagination,
                    colors,
                    orders,
                    last_page: page,
                    shortcut: workspace::shortcut(),
                    direction,
                    scheme: workspace::scheme(),
                    thumbs: thumbs::Cache::new(workspace::thumbnails()),
                    guide: !workspace::guide_dismissed(),
                    page,
                    names,
                    history,
                    dark,
                    agent_root: agents::bind(&root.path),
                    root,
                    fit: first_run,
                    zoom,
                    offset: point(px(x), px(y)),
                    split,
                    message: notice,
                    ..Manager::empty(input, page_input)
                });
                let owner = manager.downgrade();
                cx.intercept_keystrokes(move |event, w, cx| {
                    let _ =
                        owner.update(cx, |this, cx| this.shortcut_event(&event.keystroke, w, cx));
                })
                .detach();
                manager.update(cx, |this, cx| {
                    this.listen(w, cx);
                    // Back from another program: the pictures may have changed.
                    cx.observe_window_activation(w, |this, w, cx| {
                        if this.thumbs.on && w.is_window_active() {
                            this.thumbs.stale();
                            cx.notify();
                        }
                    })
                    .detach();
                    cx.subscribe(
                        &this.input,
                        |this, _, event: &base::input::InputEvent, cx| {
                            if matches!(event, base::input::InputEvent::Change) {
                                this.sync_picker(cx);
                            }
                        },
                    )
                    .detach();
                    cx.on_app_quit(|this, _| {
                        this.unload_workspace();
                        std::future::ready(())
                    })
                    .detach();
                });
                // Retain the manager through window teardown, then release it immediately.
                let id = w.window_handle().window_id();
                let mut session = Some(manager.clone());
                cx.on_window_closed(move |cx, closed| {
                    if closed == id
                        && let Some(owner) = session.take()
                    {
                        owner.update(cx, |this, _| this.unload_workspace());
                        drop(owner);
                        cx.quit();
                    }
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
        page_size: PAGE,
        page: 1,
        children: Some(
            (0..PAGE + 2)
                .map(|i| Node {
                    notes: vec![],
                    path: i.to_string().into(),
                    folder: false,
                    length: 0,
                    modified: String::new(),
                    page_size: PAGE,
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
        page_size: PAGE,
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
        assert_eq!(label_size(z, H), size(px(320. * z), px(56. * z)));
        assert_eq!(label_size(z, SHORT_H), size(px(320. * z), px(44. * z)));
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

#[::core::prelude::v1::test]
fn menu_groups_follow_selection() {
    let mut node = Node {
        path: "Cargo.toml".into(),
        folder: false,
        notes: vec![],
        length: 0,
        modified: String::new(),
        page_size: PAGE,
        page: 0,
        children: None,
    };
    let groups = context_groups(&node, Some((PAGE, PAGE * 2 + 1)));
    assert_eq!(
        groups.iter().map(Vec::len).collect::<Vec<_>>(),
        [3, 3, 2, 2, 3, 1]
    );
    assert!(matches!(groups[5][0].1, Action::Edit(Edit::Delete)));
    node.folder = true;
    for group in groups
        .iter()
        .chain(context_groups(&node, Some((PAGE, PAGE * 2 + 1))).iter())
    {
        for (_, action) in group {
            assert!(icons::menu(*action).starts_with(b"<svg"));
        }
    }
    let root = context_groups(&node, None);
    assert_eq!(
        root.iter().map(Vec::len).collect::<Vec<_>>(),
        [2, 2, 2, 2, 2]
    );
    assert!(matches!(
        root[2][0].1,
        Action::Edit(Edit::New { inside: true, .. })
    ));
    assert_eq!(context_groups(&node, Some((0, 1)))[2].len(), 4);
}

#[::core::prelude::v1::test]
fn zoom_motion_is_smooth_and_keeps_anchor() {
    let start = Instant::now();
    let anchor = point(px(90.), px(-72.));
    let m = ZoomMotion {
        start,
        from: 1.,
        target: 1.5,
        anchor,
    };
    let mut zoom = 1.;
    let mut offset = Point::default();
    for t in [16, 48, 96, 180] {
        let next = m.sample(start + std::time::Duration::from_millis(t));
        assert!(next > zoom && next <= 1.5);
        let d = next - zoom;
        zoom_at(&mut offset, &mut zoom, d, anchor);
        assert!((f32::from((anchor - offset).x) / zoom - 90.).abs() < 0.001);
    }
    assert_eq!(zoom, 1.5);
}

#[::core::prelude::v1::test]
fn mixed_rows_keep_visible_gap() {
    let mut root = Node::unloaded();
    let kinds = [true, true, false, false, true, false];
    root.children = Some(
        kinds
            .iter()
            .map(|&folder| Node {
                folder,
                ..Node::unloaded()
            })
            .collect(),
    );
    for direction in [Direction::Left, Direction::Right] {
        let (cards, _) = direction.arrange(&root, px(600.), false);
        for (pair, types) in cards[1..].windows(2).zip(kinds.windows(2)) {
            let half = |folder: bool| if folder { H / 2. } else { SHORT_H / 2. };
            assert_eq!(pair[1].y - pair[0].y - half(types[0]) - half(types[1]), 12.);
        }
    }
    let children = root.children.as_mut().unwrap();
    children[0].children = Some(vec![Node {
        folder: false,
        ..Node::unloaded()
    }]);
    let (cards, _) = Direction::Right.arrange(&root, px(600.), false);
    assert_eq!(cards[1].y, cards[2].y);
    assert_eq!(cards[3].y - cards[1].y, H + ROW_GAP);
}

#[::core::prelude::v1::test]
fn long_names_keep_their_extension_and_short_ones_are_untouched() {
    assert_eq!(shorten("notes.txt", 150., 15.), "notes.txt");
    for name in [
        "a-very-long-english-file-name-for-testing-truncation-behaviour.xlsx",
        "這是一個非常非常長的中文檔案名稱用來測試截斷與可讀性的情況.docx",
        "no-extension-but-still-a-quite-long-name-for-a-label",
    ] {
        let short = shorten(name, 150., 15.);
        assert!(short.contains('…'), "{short}");
        assert!(short.chars().count() < name.chars().count());
        assert!(text_width(&short, 15.) <= 150. + 15., "{short}");
        let ext = name.rfind('.').filter(|i| name.len() - i <= 8);
        if let Some(i) = ext {
            assert!(short.ends_with(&name[i..]), "{short} keeps {}", &name[i..]);
        }
        assert!(short.starts_with(name.chars().next().unwrap()));
    }
}

#[::core::prelude::v1::test]
fn fit_zoom_shrinks_only_what_does_not_fit() {
    let card = |x: f32, y: f32| Card {
        text: None,
        index: vec![],
        x: x / STRIDE,
        y,
        color: 0,
        parent: None,
        height: H,
        polar: None,
    };
    let (width, height) = (px(1010.), px(715.));
    assert_eq!(
        fit_zoom(&[card(0., 0.), card(200., 150.)], width, height),
        1.
    );
    let wide = fit_zoom(
        &[card(0., 0.), card(-900., 0.), card(900., 40.)],
        width,
        height,
    );
    assert!((0.5..0.7).contains(&wide), "{wide}");
    // Never below the smallest zoom the canvas allows.
    assert_eq!(fit_zoom(&[card(9000., 0.)], width, height), 0.5);
    let tall = fit_zoom(&[card(0., 0.), card(0., 700.)], width, height);
    assert!((0.5..0.85).contains(&tall));
}

#[::core::prelude::v1::test]
fn glide_moves_cards_between_layouts_and_grows_newcomers_from_their_parent() {
    use std::time::Duration;
    let card = |index: Vec<usize>, x: f32, y: f32, parent| Card {
        text: None,
        index,
        x: x / STRIDE,
        y,
        color: 0,
        parent,
        height: H,
        polar: None,
    };
    let start = Instant::now();
    let mut glide = Glide::default();
    let mut first = vec![card(vec![], 0., 0., None), card(vec![0], 400., 0., Some(0))];
    assert!(!glide.apply(&mut first, start));
    assert_eq!(first[1].x * STRIDE, 400.);
    // The child moves and a grandchild appears.
    let mut next = vec![
        card(vec![], 0., 0., None),
        card(vec![0], 400., 200., Some(0)),
        card(vec![0, 0], 900., 200., Some(1)),
    ];
    let later = start + Duration::from_millis(10);
    assert!(glide.apply(&mut next, later));
    // Just after the change everything is still near its old place.
    assert!((next[1].y - 0.).abs() < 40.);
    assert!(
        (next[2].x * STRIDE - 400.).abs() < 120.,
        "grows out of its parent"
    );
    let mut mid = vec![
        card(vec![], 0., 0., None),
        card(vec![0], 400., 200., Some(0)),
        card(vec![0, 0], 900., 200., Some(1)),
    ];
    assert!(glide.apply(&mut mid, start + Duration::from_millis(150)));
    assert!(mid[1].y > 40. && mid[1].y < 200.);
    let mut done = vec![
        card(vec![], 0., 0., None),
        card(vec![0], 400., 200., Some(0)),
        card(vec![0, 0], 900., 200., Some(1)),
    ];
    assert!(!glide.apply(&mut done, start + Duration::from_millis(400)));
    assert_eq!((done[1].y, done[2].x * STRIDE), (200., 900.));
}

/// Timing probes for the circular arrangement. Run with
/// `cargo test --release perf_ -- --ignored --nocapture`.
#[cfg(test)]
fn wide_tree(top: usize, expanded: usize) -> Node {
    let leaf = |name: String| Node {
        notes: vec![],
        path: name.into(),
        folder: false,
        length: 0,
        modified: String::new(),
        page_size: usize::MAX,
        page: 0,
        children: None,
    };
    let children = (0..top)
        .map(|i| {
            let mut n = leaf(format!("item-{i}"));
            if i < expanded {
                n.folder = true;
                n.children = Some((0..3).map(|j| leaf(format!("item-{i}/f{j}"))).collect());
            }
            n
        })
        .collect();
    Node {
        children: Some(children),
        folder: true,
        ..leaf("/".into())
    }
}
#[::core::prelude::v1::test]
#[ignore = "timing probe"]
fn perf_circular_layout() {
    for (top, open) in [(12, 0), (40, 4), (400, 40), (1500, 0)] {
        let root = wide_tree(top, open);
        let t = Instant::now();
        Direction::Around.arrange(&root, px(500.), false);
        let cold = t.elapsed().as_secs_f64() * 1000.;
        let t = Instant::now();
        let runs = 20;
        let mut count = 0;
        for _ in 0..runs {
            count = Direction::Around.arrange(&root, px(500.), false).0.len();
        }
        let each = t.elapsed().as_secs_f64() * 1000. / runs as f64;
        let (mut cards, _) = Direction::Around.arrange(&root, px(500.), false);
        let mut glide = Glide::default();
        let t = Instant::now();
        for _ in 0..runs {
            glide.apply(&mut cards, Instant::now());
        }
        let glide_ms = t.elapsed().as_secs_f64() * 1000. / runs as f64;
        println!(
            "circular layout: {top} top-level ({count} cards): {cold:.2} ms first time, {each:.2} ms when unchanged, {glide_ms:.2} ms glide bookkeeping"
        );
    }
}
