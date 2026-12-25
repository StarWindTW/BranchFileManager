use super::{Action, Manager, Node, Page, STRIDE, W, icons, reader, tree};
use gpui_kit::{
    base::{
        Input,
        input::{InputEvent, InputState},
    },
    prelude::*,
    *,
};
use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(crate) enum Kind {
    #[default]
    All,
    Folder,
    Document,
    Code,
    Picture,
    Media,
    Archive,
    Other,
}
pub(crate) fn kind(path: &Path, folder: bool) -> Kind {
    if folder {
        return Kind::Folder;
    }
    match path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
        .as_str()
    {
        "doc" | "docx" | "rtf" | "txt" | "md" | "markdown" | "pdf" | "ppt" | "pptx" | "pptm"
        | "xls" | "xlsx" | "xlsm" | "csv" | "tsv" | "ods" | "odt" | "odp" | "epub" => {
            Kind::Document
        }
        "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp" | "svg" | "avif" | "heic" | "ico"
        | "tiff" | "tif" => Kind::Picture,
        "mp4" | "webm" | "mov" | "mkv" | "avi" | "m4v" | "wmv" | "mpeg" | "mpg" | "mp3" | "wav"
        | "m4a" | "ogg" | "flac" | "aac" => Kind::Media,
        "zip" | "rar" | "7z" | "bz2" | "tar" | "gz" | "xz" | "jar" | "war" | "apk" => Kind::Archive,
        "py" | "pyw" | "pyi" | "pyx" | "ipynb" | "js" | "mjs" | "cjs" | "ts" | "jsx" | "tsx"
        | "css" | "html" | "htm" | "json" | "jsonl" | "xml" | "yaml" | "yml" | "toml" | "rs"
        | "go" | "c" | "cpp" | "h" | "hpp" | "cs" | "java" | "php" | "kt" | "vue" | "svelte"
        | "swift" | "dart" | "rb" | "sh" | "ps1" | "bat" | "cmd" | "lua" | "sql" => Kind::Code,
        _ => Kind::Other,
    }
}
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Sort {
    #[default]
    Rank,
    Name,
    Size,
    Date,
}
#[derive(Default, Clone, Copy, PartialEq, Eq)]
struct Filter {
    kind: Kind,
    days: u32,
    sort: Sort,
    reverse: bool,
}
#[derive(Clone, Copy)]
enum Change {
    Kind(Kind),
    Days(u32),
    Order(Sort),
    Reset,
}
impl Filter {
    fn apply(&mut self, change: Change) {
        match change {
            Change::Kind(k) => self.kind = k,
            Change::Days(days) => self.days = days,
            Change::Order(key) => *self = self.sorted(key),
            Change::Reset => *self = Self::default(),
        }
    }
    fn sorted(self, key: Sort) -> Self {
        Self {
            sort: key,
            reverse: key != Sort::Rank && self.sort == key && !self.reverse,
            ..self
        }
    }
    fn indices(self, hits: &[Hit], now: std::time::SystemTime) -> Vec<usize> {
        let cutoff = now - Duration::from_secs(self.days as u64 * 86400);
        let mut rows: Vec<_> = hits
            .iter()
            .enumerate()
            .filter(|(_, h)| {
                (self.kind == Kind::All || self.kind == h.kind)
                    && (self.days == 0 || h.time.is_some_and(|t| t >= cutoff))
            })
            .map(|(i, _)| i)
            .collect();
        if self.sort != Sort::Rank {
            rows.sort_by(|&i, &j| {
                let (a, b) = (&hits[i], &hits[j]);
                let order = match self.sort {
                    Sort::Name => a.lower.cmp(&b.lower),
                    Sort::Date => b.time.cmp(&a.time),
                    Sort::Size => {
                        if a.folder != b.folder {
                            return a.folder.cmp(&b.folder);
                        }
                        b.bytes.cmp(&a.bytes)
                    }
                    Sort::Rank => unreachable!(),
                };
                if self.reverse { order.reverse() } else { order }
            });
        }
        rows
    }
}
fn file_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64;
    for unit in ["KB", "MB", "GB", "TB"] {
        value /= 1024.;
        if value < 1024. || unit == "TB" {
            return format!("{value:.1} {unit}");
        }
    }
    unreachable!()
}

struct Hit {
    lower: String,
    kind: Kind,
    time: Option<std::time::SystemTime>,
    bytes: u64,
    path: PathBuf,
    name: String,
    parent: String,
    modified: String,
    folder: bool,
    rank: u8,
}
#[derive(Default)]
struct Results {
    hits: Vec<Hit>,
    skipped: usize,
}

pub struct Search {
    pub(super) closing: Option<super::Slide>,
    opened: std::time::Instant,
    input: Entity<InputState>,
    pub body: bool,
    cancel: Arc<AtomicBool>,
    results: Arc<Results>,
    filter: Filter,
    visible: Arc<Vec<usize>>,
    generation: usize,
    busy: bool,
    error: String,
    _events: Subscription,
}
impl Search {
    fn refresh(&mut self) {
        self.generation += 1;
        self.visible = Arc::new(
            self.filter
                .indices(&self.results.hits, std::time::SystemTime::now()),
        );
    }
    fn progress(&self, now: std::time::Instant) -> f32 {
        if let Some(slide) = &self.closing {
            return slide.sample(now).0;
        }
        let t = (now.duration_since(self.opened).as_secs_f32() / 0.20).min(1.);
        1. - (1. - t).powi(3)
    }
}
impl Drop for Search {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}
fn contains(path: &Path, query: &str, cancel: &AtomicBool) -> io::Result<bool> {
    // Bound memory even for minified source files. Carry UTF-8 fragments
    // and enough lowercase text to match across read boundaries.
    let mut file = fs::File::open(path)?;
    let mut buf = [0u8; 32768];
    let mut pending = 0;
    let mut text = String::new();
    while !cancel.load(Ordering::Relaxed) {
        let count = file.read(&mut buf[pending..])?;
        if count == 0 {
            break;
        }
        let end = pending + count;
        if buf[..end].contains(&0) {
            break;
        }
        let valid = match std::str::from_utf8(&buf[..end]) {
            Ok(s) => s,
            Err(e) if e.error_len().is_none() => {
                std::str::from_utf8(&buf[..e.valid_up_to()]).unwrap()
            }
            Err(_) => break,
        };
        let used = valid.len();
        text.push_str(&valid.to_lowercase());
        if text.contains(query) {
            return Ok(true);
        }
        let keep = text.floor_char_boundary(text.len().saturating_sub(query.len()));
        text.drain(..keep);
        buf.copy_within(used..end, 0);
        pending = end - used;
    }
    Ok(false)
}
fn scan(root: &Path, query: &str, body: bool, cancel: &AtomicBool) -> Results {
    let q = query.trim().to_lowercase();
    let mut todo = vec![root.to_owned()];
    let mut result = Results::default();
    while let Some(dir) = todo.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            result.skipped += 1;
            continue;
        };
        for entry in entries {
            if cancel.load(Ordering::Relaxed) {
                return Results::default();
            }
            let Ok(e) = entry else {
                result.skipped += 1;
                continue;
            };
            let Ok(m) = e.metadata() else {
                result.skipped += 1;
                continue;
            };
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if m.file_attributes()
                    & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
                    != 0
                {
                    continue;
                }
            }
            if !m.is_dir() && !m.is_file() {
                continue;
            }
            let path = e.path();
            if m.is_dir() {
                todo.push(path.clone())
            }
            let name = e.file_name().to_string_lossy().into_owned();
            let lower = name.to_lowercase();
            let relative = path.strip_prefix(root).unwrap();
            let rank = if lower == q {
                0
            } else if lower.starts_with(&q) {
                1
            } else if lower.contains(&q) {
                2
            } else if relative.to_string_lossy().to_lowercase().contains(&q) {
                3
            } else if body
                && (tree::notes(&path)
                    .iter()
                    .any(|s| s.to_lowercase().contains(&q))
                    || m.is_file()
                        && contains(&path, &q, cancel).unwrap_or_else(|_| {
                            result.skipped += 1;
                            false
                        }))
            {
                4
            } else {
                continue;
            };
            let parent = relative.parent().unwrap().to_string_lossy();
            let parent = if parent.is_empty() {
                "根目錄".to_string()
            } else {
                parent.into_owned()
            };
            result.hits.push(Hit {
                lower,
                kind: kind(&path, m.is_dir()),
                time: m.modified().ok(),
                bytes: m.len(),
                path,
                name,
                parent,
                folder: m.is_dir(),
                rank,
                modified: m
                    .modified()
                    .ok()
                    .and_then(tree::timestamp)
                    .unwrap_or_else(|| "—".into()),
            });
        }
    }
    result
        .hits
        .sort_unstable_by(|a, b| (a.rank, &a.name, &a.path).cmp(&(b.rank, &b.name, &b.path)));
    result
}

fn reveal(root: &mut Node, path: &Path, orders: &crate::order::Orders) -> io::Result<Vec<usize>> {
    let missing = || io::Error::other("項目已移動或無法存取，請重新搜尋");
    let relative = path.strip_prefix(&root.path).map_err(|_| missing())?;
    let mut key = vec![];
    let mut node = root;
    for part in relative.components() {
        let std::path::Component::Normal(name) = part else {
            return Err(missing());
        };
        if !node.folder {
            return Err(missing());
        }
        node.expand()?;
        orders.apply(node);
        let children = node.children.as_mut().unwrap();
        let index = children
            .iter()
            .position(|n| n.path.file_name() == Some(name))
            .ok_or_else(missing)?;
        node.page = index / node.page_size;
        key.push(index);
        node = &mut children[index];
        if node.path.is_symlink() {
            return Err(missing());
        }
    }
    Ok(key)
}
impl Manager {
    pub fn open_search(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(w, cx).placeholder("搜尋檔名、資料夾或路徑"));
        let events = cx.subscribe_in(
            &input,
            w,
            |this, _, event: &InputEvent, w, cx| match event {
                InputEvent::Change => this.query(cx),
                InputEvent::PressEnter { .. } => this.jump(0, w, cx),
                _ => {}
            },
        );
        input.update(cx, |s, cx| s.focus(w, cx));
        self.spotlight = None;
        self.search = Some(Search {
            closing: None,
            opened: std::time::Instant::now(),
            input,
            body: false,
            cancel: Arc::default(),
            results: Arc::default(),
            filter: Default::default(),
            visible: Arc::default(),
            generation: 0,
            busy: false,
            error: String::new(),
            _events: events,
        });
        self.query(cx);
    }
    fn filter_search(&mut self, change: Change, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.search {
            s.filter.apply(change);
            s.error.clear();
            s.refresh();
            s.input.update(cx, |i, cx| i.focus(w, cx));
            cx.notify();
        }
    }
    pub fn query(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &mut self.search else { return };
        s.cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        s.cancel = cancel.clone();
        s.busy = true;
        s.error.clear();
        s.results = Arc::default();
        s.refresh();
        let root = self.root.path.clone();
        let q = s.input.read(cx).value().to_string();
        let body = s.body;
        let delay = cx.background_executor().timer(Duration::from_millis(160));
        let job = cx.background_spawn(async move {
            delay.await;
            if cancel.load(Ordering::Relaxed) {
                return None;
            }
            let results = scan(&root, &q, body, &cancel);
            Some((cancel, results))
        });
        cx.spawn(async move |this, cx| {
            let Some((cancel, results)) = job.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if let Some(s) = &mut this.search
                    && Arc::ptr_eq(&cancel, &s.cancel)
                {
                    s.results = Arc::new(results);
                    s.refresh();
                    s.busy = false;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn close_search(&mut self) {
        if let Some(s) = &mut self.search
            && s.closing.is_none()
        {
            let now = std::time::Instant::now();
            s.closing = Some(super::Slide {
                start: now,
                from: s.progress(now),
                opening: false,
            });
        }
    }
    fn jump(&mut self, i: usize, w: &Window, cx: &mut Context<Self>) {
        let Some(s) = &self.search else { return };
        if s.closing.is_some() {
            return;
        }
        let Some(path) = s
            .visible
            .get(i)
            .and_then(|&index| s.results.hits.get(index))
            .map(|hit| hit.path.clone())
        else {
            return;
        };
        if let Err(e) = self.show_path(&path, w, cx)
            && let Some(s) = &mut self.search
        {
            s.error = e.to_string();
        }
        cx.notify();
    }
    /// Opens the branches down to `path`, selects it and brings it to the
    /// middle of the map. Used by search results and by the MCP bridge.
    pub(super) fn show_path(
        &mut self,
        path: &Path,
        w: &Window,
        cx: &mut Context<Self>,
    ) -> io::Result<()> {
        self.folder_key.clear();
        self.selected.clear();
        let key = reveal(&mut self.root, path, &self.orders)?;
        self.selected = key;
        self.spotlight = Some((
            self.root.get(&self.selected).path.clone(),
            std::time::Instant::now(),
        ));
        if self.page != Page::Files {
            self.page = Page::Files;
        }
        self.close_search();
        self.preview = None;
        self.reveal = 0.;
        self.slide = None;
        let (cards, pivot) =
            self.direction
                .arrange(&self.root, self.map_width(w) / 2., self.thumbs.on);
        if let Some(c) = cards
            .iter()
            .find(|c| c.index == self.selected && c.text.is_none())
        {
            self.zoom_motion = None;
            self.offset = point(
                (pivot - px(c.x * STRIDE + W / 2.)) * self.zoom,
                px(-c.y * self.zoom),
            );
        }
        self.schedule_save(cx);
        Ok(())
    }

    pub fn search_dialog(&self, s: &Search, w: &mut Window, cx: &Context<Self>) -> AnyElement {
        let progress = if cx.reduce_motion() {
            1.
        } else {
            s.progress(std::time::Instant::now())
        };
        if progress < 1. {
            w.request_animation_frame();
        }
        let pal = reader::palette(self.dark);
        let results = s.results.clone();
        let visible = s.visible.clone();
        let n = visible.len();
        let owner = cx.entity().downgrade();
        let size = w.viewport_size();
        let status = if !s.error.is_empty() {
            s.error.clone()
        } else if s.busy {
            "搜尋中…".into()
        } else if results.skipped > 0 {
            format!("{n} 個結果 · {} 項無法讀取", results.skipped)
        } else {
            if n < results.hits.len() {
                format!("顯示 {n} / {} 個結果", results.hits.len())
            } else {
                format!("{n} 個結果")
            }
        };
        let dark = self.dark;
        let focused = s.input.read(cx).focus_handle(cx).is_focused(w);
        let spinning = s.busy && !cx.reduce_motion();
        if spinning {
            w.request_animation_frame();
        }
        let angle = if spinning {
            s.opened.elapsed().as_secs_f32() * std::f32::consts::TAU / 0.85
        } else {
            0.
        };
        let hover_tint = rgba(if dark { 0x80baff18 } else { 0x2563eb10 });
        let wide = size.width > px(660.);
        let list = uniform_list(("search-results", s.generation), n, move |range, _, _| {
            range
                .map(|i| {
                    let h = &results.hits[visible[i]];
                    let owner = owner.clone();
                    div()
                        .id(("result", i))
                        .w_full()
                        .h(px(62.))
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .rounded_lg()
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover_tint))
                        .child({
                            let (glyph, color) = icons::item(&h.path, h.folder, dark);
                            svg()
                                .data(glyph)
                                .size(px(26.))
                                .flex_shrink_0()
                                .text_color(rgb(color))
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .truncate()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(h.name.clone()),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(rgb(pal.gray))
                                        .child(h.parent.clone()),
                                ),
                        )
                        .when(wide, |d| {
                            d.child(
                                div()
                                    .w(px(88.))
                                    .text_size(px(12.))
                                    .text_color(rgb(pal.gray))
                                    .child(if h.folder {
                                        "—".to_string()
                                    } else {
                                        file_size(h.bytes)
                                    }),
                            )
                        })
                        .child(
                            div()
                                .w(px(if wide { 145. } else { 88. }))
                                .text_size(px(12.))
                                .text_color(rgb(pal.gray))
                                .child(if wide {
                                    h.modified.clone()
                                } else {
                                    h.modified.chars().take(10).collect()
                                }),
                        )
                        .on_click(move |_, w, cx| {
                            let _ = owner.update(cx, |this, cx| this.jump(i, w, cx));
                        })
                })
                .collect()
        })
        .flex_1()
        .w_full()
        .min_h_0();
        let blue = if dark { 0x93c5fd } else { super::ACCENT };
        let f = s.filter;
        let chip = |label: &'static str, active: bool, next: Change| {
            div()
                .id(label)
                .flex_shrink_0()
                .rounded(px(9.))
                .border_1()
                .border_color(if active {
                    rgba((blue << 8) | 0x62)
                } else {
                    rgba(0)
                })
                .px_3()
                .py_1()
                .text_size(px(13.))
                .cursor_pointer()
                .text_color(rgb(if active { blue } else { pal.gray }))
                .bg(rgb(if active { pal.hover_bg } else { pal.canvas_bg }))
                .hover(move |d| d.bg(rgb(if active { pal.hover_bg } else { pal.control })))
                .child(label)
                .on_click(cx.listener(move |this, _, w, cx| this.filter_search(next, w, cx)))
        };
        let mut kinds = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .text_color(rgb(pal.gray))
            .child("檔案類型");
        for (kind, label) in [
            (Kind::All, "全部"),
            (Kind::Folder, "資料夾"),
            (Kind::Document, "文件"),
            (Kind::Code, "程式碼"),
            (Kind::Picture, "圖片"),
            (Kind::Media, "影音"),
            (Kind::Archive, "壓縮檔"),
            (Kind::Other, "其他"),
        ] {
            kinds = kinds.child(chip(label, kind == f.kind, Change::Kind(kind)));
        }
        let mut dates = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .text_color(rgb(pal.gray))
            .child("修改時間");
        for (days, label) in [
            (0, "不限"),
            (1, "24 小時內"),
            (7, "近 7 天"),
            (30, "近 30 天"),
        ] {
            dates = dates.child(chip(label, days == f.days, Change::Days(days)));
        }
        let header = |label: &'static str, sort: Sort| {
            let active = f.sort == sort;
            let up = (sort == Sort::Name) != f.reverse;
            let next = Change::Order(sort);
            div()
                .id(label)
                .cursor_pointer()
                .rounded_md()
                .px_1()
                .py_1()
                .text_color(rgb(if active { blue } else { pal.gray }))
                .hover(move |d| d.bg(hover_tint))
                .flex()
                .items_center()
                .gap_1()
                .child(label)
                .when(sort != Sort::Rank, |d| {
                    let glyph: &'static [u8] = if !active {
                        include_bytes!("../assets/material/unfold_more.svg")
                    } else if up {
                        include_bytes!("../assets/material/arrow_upward.svg")
                    } else {
                        include_bytes!("../assets/material/arrow_downward.svg")
                    };
                    d.child(svg().data(glyph).size(px(14.)).text_color(rgb(if active {
                        blue
                    } else {
                        pal.gray
                    })))
                })
                .on_click(cx.listener(move |this, _, w, cx| this.filter_search(next, w, cx)))
        };
        div()
            .absolute()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .opacity(progress)
            .bg(rgba(0x04102091))
            .child(div().absolute().size_full().on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.close_search();
                    cx.notify();
                }),
            ))
            .child(
                div()
                    .relative()
                    .top(px(18. * (1. - progress)))
                    .occlude()
                    .w(px(780.).min(size.width * 0.92))
                    .h(px(646.).min(size.height * 0.82))
                    .bg(rgb(pal.surface))
                    .border_1()
                    .border_color(rgb(pal.line))
                    .rounded(px(20.))
                    .overflow_hidden()
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                        if e.keystroke.key == "escape" {
                            this.close_search();
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .w_full()
                            .h(px(64.))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap_3()
                            .px(px(20.))
                            .border_b_1()
                            .border_color(rgb(pal.line))
                            .child(
                                svg()
                                    .data(icons::SEARCH)
                                    .size(px(22.))
                                    .flex_shrink_0()
                                    .text_color(rgb(if focused { blue } else { pal.gray })),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(16.))
                                    .child(Input::new(&s.input)),
                            )
                            .child(
                                div()
                                    .size(px(22.))
                                    .flex_shrink_0()
                                    .when(s.busy, |d| d.child(search_spinner(blue, angle))),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .px(px(20.))
                            .py_3()
                            .child(kinds)
                            .child(dates.child(div().flex_1()).child(self.button(
                                "含內文",
                                Action::SearchBody,
                                cx,
                            )))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .px_3()
                                    .py_1()
                                    .bg(rgb(pal.control))
                                    .rounded_lg()
                                    .text_size(px(12.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .gap_2()
                                            .items_center()
                                            .child(header("相關度", Sort::Rank))
                                            .child(header("名稱", Sort::Name))
                                            .when(!wide, |d| d.child(header("大小", Sort::Size))),
                                    )
                                    .when(wide, |d| {
                                        d.child(div().w(px(88.)).child(header("大小", Sort::Size)))
                                    })
                                    .child(
                                        div()
                                            .w(px(if wide { 145. } else { 88. }))
                                            .child(header("修改日期", Sort::Date)),
                                    ),
                            )
                            .when_else(
                                n > 0,
                                |d| d.child(list),
                                |d| {
                                    d.child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .text_color(rgb(pal.gray))
                                            .child(if s.busy {
                                                "正在搜尋工作區…"
                                            } else {
                                                "找不到符合的項目"
                                            }),
                                    )
                                },
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .border_t_1()
                                    .border_color(rgb(pal.line))
                                    .pt_3()
                                    .text_size(px(12.))
                                    .text_color(rgb(pal.gray))
                                    .child(div().flex_1().truncate().child(status))
                                    .when(f != Filter::default() || s.body, |d| {
                                        d.child(
                                            div()
                                                .id("clear-filters")
                                                .cursor_pointer()
                                                .text_color(rgb(blue))
                                                .child("重設篩選")
                                                .on_click(cx.listener(|this, _, w, cx| {
                                                    let body = this
                                                        .search
                                                        .as_ref()
                                                        .is_some_and(|s| s.body);
                                                    this.filter_search(Change::Reset, w, cx);
                                                    if body {
                                                        if let Some(s) = &mut this.search {
                                                            s.body = false;
                                                        }
                                                        this.query(cx);
                                                    }
                                                })),
                                        )
                                    })
                                    .when(wide, |d| d.child("Enter 前往首筆　 Esc 關閉")),
                            ),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn nested_search_and_reveal() {
        let dir = std::env::temp_dir().join(format!("branch-search-{}", std::process::id()));
        let folder = dir.join("z").join("相簿");
        fs::create_dir_all(&folder).unwrap();
        for i in 0..tree::PAGE {
            fs::create_dir_all(dir.join(format!("{i:02}"))).unwrap();
            fs::write(folder.join(format!("{i:02}.txt")), "").unwrap();
        }
        let path = folder.join("Trip.TXT");
        fs::write(&path, "行程\nTaIPEI").unwrap();
        fs::write(dir.join("Trip.TXT"), "").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&dir, folder.join("zz-loop")).unwrap();
        let stop = AtomicBool::new(false);
        assert_eq!(scan(&dir, "trip.txt", false, &stop).hits.len(), 2);
        assert_eq!(scan(&dir, "相簿", false, &stop).hits[0].path, folder);
        assert!(scan(&dir, "taipei", false, &stop).hits.is_empty());
        let hits = scan(&dir, "taipei", true, &stop).hits;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, path);
        fs::write(&path, format!("{}旅行TaIPEI", "a".repeat(32767))).unwrap();
        assert!(contains(&path, "a旅行taipei", &stop).unwrap());
        let mut root = Node::root(dir.clone()).unwrap();
        let key = reveal(&mut root, &hits[0].path, &Default::default()).unwrap();
        assert_eq!(root.page, 1);
        assert_eq!(root.get(&key[..2]).page, 1);
        assert_eq!(root.get(&key).path, path);
        let mut cards = vec![];
        crate::layout(&root, vec![], None, &mut 0., &mut cards);
        assert!(cards.iter().any(|c| c.index == key));
        for (size, expected) in [(5, 2), (usize::MAX, 0)] {
            root.repaginate(size, None);
            let found = reveal(&mut root, &path, &Default::default()).unwrap();
            assert_eq!(root.page, expected);
            assert_eq!(root.get(&found[..2]).page, expected);
        }
        let mut order = crate::order::Orders::default();
        assert!(order.reorder(&mut root, key[0], 0));
        let new_key = reveal(&mut root, &path, &order).unwrap();
        assert_eq!(new_key[0], 0);
        assert_eq!(root.get(&new_key).path, path);
        assert_eq!(root.page, 0);
        assert!(reveal(&mut root, &dir.join("missing"), &Default::default()).is_err());
        stop.store(true, Ordering::Relaxed);
        assert!(scan(&dir, "", false, &stop).hits.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    /// Timing probe: `cargo test --release perf_ -- --ignored --nocapture`.
    #[::core::prelude::v1::test]
    #[ignore = "timing probe"]
    fn perf_search_on_a_big_tree() {
        let dir = std::env::temp_dir().join(format!("branch-perf-{}", std::process::id()));
        let mut files = 0;
        for d in 0..200 {
            let folder = dir
                .join(format!("group-{d:03}"))
                .join(format!("inner-{}", d % 7));
            fs::create_dir_all(&folder).unwrap();
            for f in 0..200 {
                fs::write(folder.join(format!("document-{d}-{f}.txt")), "x").unwrap();
                files += 1;
            }
        }
        fs::write(dir.join("group-150").join("needle-report.xlsx"), "x").unwrap();
        let stop = AtomicBool::new(false);
        for (what, query) in [
            ("rare name", "needle"),
            ("common name", "document-1"),
            ("no match", "zzzz"),
        ] {
            let t = std::time::Instant::now();
            let found = scan(&dir, query, false, &stop).hits.len();
            println!(
                "app search, {files} files, {what}: {found} hits in {:.0} ms",
                t.elapsed().as_secs_f64() * 1000.
            );
        }
        for (what, query) in [
            ("rare name", "needle"),
            ("common name", "document-1"),
            ("no match", "zzzz"),
        ] {
            let mut q = crate::finder::Query::new(dir.clone());
            q.text = query.into();
            let t = std::time::Instant::now();
            let found = crate::finder::search(&dir, &q, &stop);
            println!(
                "mcp search, {files} files, {what}: {} total in {:.0} ms",
                found.total,
                t.elapsed().as_secs_f64() * 1000.
            );
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}

#[::core::prelude::v1::test]
fn combined_filters_and_sort_direction() {
    let dir = tempfile::tempdir().unwrap();
    let now = std::time::SystemTime::now();
    for (name, len, days) in [
        ("z.PY", 3, 0),
        ("A.rs", 15, 2),
        ("old.py", 1, 10),
        ("photo.jpg", 9, 1),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, vec![0; len]).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(now - Duration::from_secs(days * 86400))
            .unwrap();
    }
    fs::create_dir(dir.path().join("fake.py")).unwrap();
    let hits = scan(dir.path(), "", false, &AtomicBool::new(false)).hits;
    let names = |filter: Filter| {
        filter
            .indices(&hits, now)
            .into_iter()
            .map(|i| hits[i].name.as_str())
            .collect::<Vec<_>>()
    };
    let f = Filter {
        kind: Kind::Code,
        days: 7,
        ..Default::default()
    };
    assert_eq!(names(f.sorted(Sort::Name)), ["A.rs", "z.PY"]);
    assert_eq!(names(f.sorted(Sort::Size)), ["A.rs", "z.PY"]);
    assert_eq!(
        names(f.sorted(Sort::Size).sorted(Sort::Size)),
        ["z.PY", "A.rs"]
    );
    assert_eq!(names(f.sorted(Sort::Date)), ["z.PY", "A.rs"]);
    assert_eq!(
        names(Filter {
            kind: Kind::Folder,
            ..Filter::default()
        }),
        ["fake.py"]
    );
    assert_eq!(names(Filter::default()).len(), 5);
}

#[::core::prelude::v1::test]
fn sequential_search_controls_compose() {
    let mut f = Filter::default();
    f.apply(Change::Kind(Kind::Document));
    f.apply(Change::Days(7));
    f.apply(Change::Order(Sort::Size));
    assert!(f.kind == Kind::Document && f.days == 7 && f.sort == Sort::Size);
    f.apply(Change::Reset);
    assert!(f == Filter::default());
}

fn search_spinner(color: u32, angle: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mut arc = PathBuilder::stroke(px(2.4));
            for i in 0..=36 {
                let theta = angle + i as f32 * std::f32::consts::TAU / 48.;
                let pos = bounds.center() + point(px(8.5 * theta.cos()), px(8.5 * theta.sin()));
                if i == 0 {
                    arc.move_to(pos)
                } else {
                    arc.line_to(pos)
                }
            }
            if let Ok(path) = arc.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .size_full()
}
