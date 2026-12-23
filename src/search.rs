use super::{Action, Manager, Node, PAGE, STRIDE, W, icons, layout, map_pivot, reader, tree};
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

struct Hit {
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
    input: Entity<InputState>,
    pub body: bool,
    cancel: Arc<AtomicBool>,
    results: Arc<Results>,
    busy: bool,
    error: String,
    _events: Subscription,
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

fn reveal(root: &mut Node, path: &Path) -> io::Result<Vec<usize>> {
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
        let children = node.children.as_mut().unwrap();
        let index = children
            .iter()
            .position(|n| n.path.file_name() == Some(name))
            .ok_or_else(missing)?;
        node.page = index / PAGE;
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
        self.search = Some(Search {
            input,
            body: false,
            cancel: Arc::default(),
            results: Arc::default(),
            busy: false,
            error: String::new(),
            _events: events,
        });
        self.query(cx);
    }
    pub fn query(&mut self, cx: &mut Context<Self>) {
        let Some(s) = &mut self.search else { return };
        s.cancel.store(true, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        s.cancel = cancel.clone();
        s.busy = true;
        s.error.clear();
        s.results = Arc::default();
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
                    s.busy = false;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
    fn jump(&mut self, i: usize, w: &Window, cx: &mut Context<Self>) {
        let Some(s) = &mut self.search else { return };
        let Some(hit) = s.results.hits.get(i) else {
            return;
        };
        self.selected.clear();
        match reveal(&mut self.root, &hit.path) {
            Err(e) => s.error = e.to_string(),
            Ok(key) => {
                self.selected = key;
                self.search = None;
                self.preview = None;
                self.reveal = 0.;
                self.slide = None;
                let mut cards = vec![];
                let y = layout(&self.root, vec![], None, &mut 0., &mut cards);
                let depth = cards.iter().map(|c| c.x).fold(0., f32::max);
                let pivot = map_pivot(depth, self.map_width(w) / 2.);
                if let Some(c) = cards
                    .iter()
                    .find(|c| c.index == self.selected && c.text.is_none())
                {
                    self.offset = point(
                        (pivot - px(c.x * STRIDE + W / 2.)) * self.zoom,
                        px((y - c.y) * self.zoom),
                    );
                }
            }
        }
        cx.notify();
    }

    pub fn search_dialog(&self, s: &Search, w: &Window, cx: &Context<Self>) -> AnyElement {
        let pal = reader::palette(self.dark);
        let results = s.results.clone();
        let n = results.hits.len();
        let owner = cx.entity().downgrade();
        let size = w.viewport_size();
        let status = if !s.error.is_empty() {
            s.error.clone()
        } else if s.busy {
            "搜尋中…".into()
        } else if results.skipped > 0 {
            format!("{n} 個結果 · {} 項無法讀取", results.skipped)
        } else {
            format!("{n} 個結果")
        };
        let list = uniform_list("search-results", n, move |range, _, _| {
            range
                .map(|i| {
                    let h = &results.hits[i];
                    let owner = owner.clone();
                    div()
                        .id(("result", i))
                        .w_full()
                        .h(px(58.))
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .rounded_lg()
                        .cursor_pointer()
                        .hover(move |d| d.bg(rgb(pal.hover_bg)))
                        .child(
                            svg()
                                .data(if h.folder {
                                    icons::FOLDER
                                } else {
                                    icons::file(&h.path)
                                })
                                .size(px(21.))
                                .flex_shrink_0()
                                .text_color(rgb(pal.ink)),
                        )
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
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_color(rgb(pal.gray))
                                .text_size(px(12.))
                                .child(h.modified.clone()),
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
        div()
            .absolute()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .occlude()
            .bg(rgba(0x07152680))
            .child(div().absolute().size_full().on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.search = None;
                    cx.notify();
                }),
            ))
            .child(
                div()
                    .relative()
                    .occlude()
                    .w(px(680.).min(size.width * 0.88))
                    .h(px(540.).min(size.height * 0.75))
                    .bg(rgb(pal.surface))
                    .border_1()
                    .border_color(rgb(pal.line))
                    .rounded_xl()
                    .shadow_lg()
                    .p_4()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                        if e.keystroke.key == "escape" {
                            this.search = None;
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(rgb(if self.dark {
                                        0x93c5fd
                                    } else {
                                        super::ACCENT
                                    }))
                                    .p_2()
                                    .child(Input::new(&s.input)),
                            )
                            .child(self.button(
                                if s.body { "✓ 含內文" } else { "含內文" },
                                Action::SearchBody,
                                cx,
                            ))
                            .child(self.button("關閉搜尋", Action::CloseSearch, cx)),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .px_3()
                            .py_2()
                            .border_b_1()
                            .border_color(rgb(pal.line))
                            .text_color(rgb(pal.gray))
                            .child(status)
                            .child("最後修改時間"),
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
        for i in 0..PAGE {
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
        let key = reveal(&mut root, &hits[0].path).unwrap();
        assert_eq!(root.page, 1);
        assert_eq!(root.get(&key[..2]).page, 1);
        assert_eq!(root.get(&key).path, path);
        let mut cards = vec![];
        layout(&root, vec![], None, &mut 0., &mut cards);
        assert!(cards.iter().any(|c| c.index == key));
        assert!(reveal(&mut root, &dir.join("missing")).is_err());
        stop.store(true, Ordering::Relaxed);
        assert!(scan(&dir, "", false, &stop).hits.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }
}
