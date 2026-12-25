use super::*;
use std::path::Path;

// Total occupied width includes the outer left gutter.
pub const SIDE: f32 = 64. + INSET;
pub fn content_width(w: &Window) -> Pixels {
    (w.viewport_size().width - px(SIDE + 2. * INSET)).max(px(1.))
}
#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Home,
    Files,
    Agents,
    Settings,
}

pub fn open(path: PathBuf) -> io::Result<Node> {
    #[cfg(windows)]
    let path = std::path::absolute(path)?;
    #[cfg(not(windows))]
    let path = path.canonicalize()?;
    Node::root(path)
}
pub fn remember(history: &mut Vec<PathBuf>, path: &Path) {
    history.retain(|p| p != path);
    history.insert(0, path.to_owned());
}
impl Manager {
    pub fn navigate(&mut self, page: Page, cx: &mut Context<Self>) {
        self.plan = None;
        self.recording = false;
        self.message.clear();
        self.copied = None;
        self.menu = None;
        self.drag = None;
        self.resizing = None;
        if page == Page::Files && self.root.path.as_os_str().is_empty() {
            self.page = Page::Home;
            self.message = "請從首頁選擇或建立工作區".into();
        } else {
            self.page = page
        }
        cx.notify()
    }
    pub fn workspace_name(&self, path: &Path) -> String {
        self.names.get(path).cloned().unwrap_or_else(|| {
            path.file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned()
        })
    }
    fn switch(&mut self, path: PathBuf, name: Option<String>, cx: &mut Context<Self>) {
        if name.is_some() && self.names.contains_key(&path) {
            self.message = "此資料夾已有工作區，請選擇其他資料夾".into();
            cx.notify();
            return;
        }
        if path != self.root.path {
            let mut root = match open(path.clone()).and_then(|root| {
                self.save_workspace()?;
                Ok(root)
            }) {
                Ok(root) => root,
                Err(e) => {
                    self.message = format!("無法切換工作區 {} · {e}", path.display());
                    cx.notify();
                    return;
                }
            };
            root.repaginate(self.pagination.size(), None);
            let saved = workspace::Workspace::load(&mut root);
            self.colors = Default::default();
            self.orders = Default::default();
            self.reset();
            self.split = 0.38;
            if let Some(s) = saved {
                self.fit = false;
                self.zoom = s.zoom.clamp(0.5, 2.);
                let [x, y] = s.offset_for(self.direction);
                self.zoom_motion = None;
                self.offset = point(px(x), px(y));
                self.split = s.split.clamp(0., 1.);
                self.colors = s.colors;
                self.orders = s.orders;
                self.dark = workspace::theme().unwrap_or(s.dark);
                reader::theme(self.dark, cx);
            }
            self.agent_root = agents::bind(&root.path);
            self.plan = None;
            self.root = root;
            self.folder_key.clear();
            self.selected.clear();
            self.preview = None;
            self.slide = None;
            self.reveal = 0.;
            self.search = None;
            self.editing = None;
        }
        if let Some(name) = name {
            self.names.insert(self.root.path.clone(), name);
        }
        self.editing = None;
        self.page = Page::Files;
        self.opened = workspace::now();
        remember(&mut self.history, &self.root.path);
        self.message = self
            .save_workspace()
            .err()
            .map(|e| format!("無法儲存工作區 · {e}"))
            .unwrap_or_default();
        cx.notify();
    }
    /// Asks for the folder of a new workspace. The picker must not run on the
    /// window's thread: a modal dialog there delivers timers and messages while
    /// the app is still borrowed, and the first one (the name box's blinking
    /// cursor) panics inside a window procedure, which aborts the program.
    pub fn choose(&mut self, name: String, cx: &mut Context<Self>) {
        if self.picking {
            return;
        }
        self.picking = true;
        let pick = cx.prompt_for_paths(PathPromptOptions {
            directories: true,
            files: false,
            multiple: false,
            prompt: Some("建立工作區".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = pick.await;
            let _ = this.update(cx, |this, cx| {
                this.picking = false;
                match result {
                    Ok(Ok(Some(mut paths))) => {
                        if let Some(path) = paths.pop() {
                            this.switch(path, Some(name), cx)
                        }
                    }
                    Ok(Ok(None)) => (),
                    Ok(Err(e)) => {
                        this.message = format!("無法開啟資料夾選擇器 · {e}");
                        cx.notify()
                    }
                    Err(_) => {
                        this.message = "無法開啟資料夾選擇器".into();
                        cx.notify()
                    }
                }
            });
        })
        .detach();
    }
    pub fn sidebar(&self, cx: &Context<Self>) -> Div {
        let p = reader::palette(self.dark);
        let nav =
            |page: Page, label: &'static str, icon: &'static [u8]| {
                let active = self.page == page;
                div()
                    .id(label)
                    .size(px(44.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(15.))
                    .cursor_pointer()
                    .bg(rgb(if active { p.hover_bg } else { p.surface }))
                    .hover(move |s| s.bg(rgb(p.hover_bg)))
                    .child(svg().data(icon).size(px(24.)).text_color(rgb(
                        match (active, self.dark) {
                            (true, true) => 0x93c5fd,
                            (true, false) => ACCENT,
                            _ => p.ink,
                        },
                    )))
                    .on_click(cx.listener(move |this, _, _, cx| this.navigate(page, cx)))
            };
        div()
            .w(px(SIDE - INSET))
            .ml(px(INSET))
            .my(px(INSET))
            .rounded(px(PANE_RADIUS))
            .bg(rgb(p.surface))
            .shadow_sm()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_center()
            .py_4()
            .gap_2()
            .border_1()
            .border_color(rgb(p.line))
            .child(nav(Page::Home, "首頁", icons::HOME))
            .child(nav(Page::Files, "檔案", icons::FOLDER_OPEN))
            .child(nav(
                Page::Agents,
                "Agents",
                include_bytes!("../assets/material/auto_awesome.svg"),
            ))
            .child(div().flex_1())
            .child(nav(Page::Settings, "設定", icons::SETTINGS))
    }
    pub fn dashboard(&self, cx: &Context<Self>) -> impl IntoElement {
        let p = reader::palette(self.dark);
        let title = |s: &'static str| {
            div()
                .text_size(px(26.))
                .font_weight(FontWeight::BOLD)
                .child(s)
        };
        let mut body = div()
            // Each page keeps its own scroll position.
            .id(("dashboard", self.page as usize))
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .bg(rgb(p.canvas_bg))
            .p_8();
        if self.page == Page::Agents {
            return body.child(self.agent_page(cx));
        }
        if self.page == Page::Settings {
            if !self.message.is_empty() && self.editing.is_none() {
                body = body.child(self.message.clone());
            }
            let mut options = div()
                .flex()
                .p_1()
                .rounded(px(12.))
                .bg(rgb(p.control))
                .gap_1()
                .flex_wrap();
            for (mode, label) in [
                (Direction::Left, "向左"),
                (Direction::Right, "向右"),
                (Direction::Around, "向四周"),
            ] {
                let active = self.direction == mode;
                options = options.child(
                    div()
                        .id(label)
                        .cursor_pointer()
                        .px_4()
                        .py_2()
                        .rounded_lg()
                        .bg(rgb(if active { ACCENT } else { p.control }))
                        .text_color(rgb(if active { 0xffffff } else { p.ink }))
                        .hover(move |s| s.bg(rgb(if active { 0x1d4ed8 } else { p.hover_bg })))
                        .child(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.direction == mode {
                                return;
                            }
                            match workspace::save_direction(mode) {
                                Ok(()) => {
                                    this.direction = mode;
                                    this.zoom_motion = None;
                                    this.offset = Point::default();
                                    this.fit = true;
                                    this.message.clear();
                                    this.schedule_save(cx);
                                }
                                Err(e) => this.message = format!("無法儲存排列方向 · {e}"),
                            }
                            cx.notify();
                        })),
                );
            }
            return body
                .child(title("設定"))
                .child(self.shortcut_row(cx))
                .child(self.pagination_row(cx))
                .child(
                    div()
                        .mt_4()
                        .p_5()
                        .rounded(px(16.))
                        .border_1()
                        .border_color(rgb(p.line))
                        .bg(rgb(p.surface))
                        .flex()
                        .flex_wrap()
                        .gap_3()
                        .items_center()
                        .justify_between()
                        .child("思維導圖排列方向")
                        .child(options),
                )
                .child(self.scheme_row(cx))
                .child(
                    div()
                        .mt_4()
                        .p_5()
                        .rounded(px(16.))
                        .border_1()
                        .border_color(rgb(p.line))
                        .bg(rgb(p.surface))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child("深色模式")
                        .child(
                            base::Switch::new("dark-mode")
                                .checked(self.dark)
                                .accessibility_label("深色模式")
                                .cursor_pointer()
                                .child(
                                    div()
                                        .w(px(46.))
                                        .h(px(26.))
                                        .rounded_full()
                                        .p(px(3.))
                                        .flex()
                                        .items_center()
                                        .bg(rgb(if self.dark { ACCENT } else { 0x8798b0 }))
                                        .child(
                                            div()
                                                .ml(px(20.
                                                    * self
                                                        .theme_slide
                                                        .as_ref()
                                                        .map_or(f32::from(self.dark), |s| {
                                                            s.sample(Instant::now()).0
                                                        })))
                                                .size(px(20.))
                                                .rounded_full()
                                                .bg(rgb(0xffffff))
                                                .shadow_sm(),
                                        ),
                                )
                                .on_change({
                                    let owner = cx.entity().downgrade();
                                    move |dark, _, w, cx| {
                                        let _ = owner.update(cx, |this, cx| {
                                            if this.dark != dark {
                                                if let Err(err) = this.act(Action::Theme, w, cx) {
                                                    this.message = err.to_string();
                                                }
                                                cx.notify();
                                            }
                                        });
                                    }
                                }),
                        ),
                );
        }
        body = body
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(title("工作區"))
                    .child(
                        div()
                            .id("create")
                            .cursor_pointer()
                            .bg(rgb(ACCENT))
                            .hover(|s| s.bg(rgb(0x1d4ed8)))
                            .text_color(rgb(0xffffff))
                            .px_4()
                            .py_2()
                            .rounded_lg()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                svg()
                                    .data(icons::ADD)
                                    .size(px(20.))
                                    .text_color(rgb(0xffffff)),
                            )
                            .child("建立工作區")
                            .on_click(cx.listener(|this, _, w, cx| {
                                let _ = this.act(Action::Edit(Edit::Workspace), w, cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .mt_2()
                    .text_color(rgb(p.gray))
                    .child("為工作區命名並選擇資料夾，或繼續上次的進度。"),
            );
        if self.guide {
            body = body.child(self.guide_card(cx));
        }
        if !self.message.is_empty() && self.editing.is_none() {
            body = body.child(
                div()
                    .mt_4()
                    .text_color(rgb(0xe05252))
                    .child(self.message.clone()),
            )
        }
        let mut all = self.history.clone();
        all.sort_by_cached_key(|path| self.workspace_name(path).to_lowercase());
        for (recent, paths) in [(true, &self.history), (false, &all)] {
            let heading = if recent {
                "最近開啟".to_string()
            } else {
                format!("所有工作區  ·  {}", all.len())
            };
            body = body.child(
                div()
                    .mt_8()
                    .mb_3()
                    .text_size(px(16.))
                    .font_weight(FontWeight::BOLD)
                    .child(heading),
            );
            if paths.is_empty() {
                body = body.child(
                    div()
                        .rounded_lg()
                        .p_5()
                        .bg(rgb(p.surface))
                        .text_color(rgb(p.gray))
                        .child(if recent {
                            "尚無開啟紀錄"
                        } else {
                            "尚未建立工作區"
                        }),
                );
                continue;
            }
            let mut list = div().flex().gap_3().when(!recent, |d| d.flex_col());
            for (i, path) in paths
                .iter()
                .take(if recent { 3 } else { paths.len() })
                .enumerate()
            {
                let name = self.workspace_name(path);
                let target = path.clone();
                list = list.child(
                    div()
                        .id((if recent { "recent" } else { "all" }, i))
                        .flex()
                        .min_w_0()
                        .gap_3()
                        .p_4()
                        .rounded_xl()
                        .border_1()
                        .border_color(rgb(p.line))
                        .bg(rgb(p.surface))
                        .when_else(
                            recent,
                            |d| d.flex_1().flex_col(),
                            |d| d.w_full().items_center(),
                        )
                        .cursor_pointer()
                        .hover(move |s| s.border_color(rgb(ACCENT)).bg(rgb(p.control)))
                        .child(
                            svg()
                                .data(icons::FOLDER)
                                .flex_shrink_0()
                                .size(px(if recent { 26. } else { 20. }))
                                .text_color(rgb(icons::folder_color(self.dark))),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .when(!recent, |d| d.flex_1())
                                .child(div().truncate().font_weight(FontWeight::BOLD).child(name))
                                .child(
                                    div()
                                        .truncate()
                                        .text_color(rgb(p.gray))
                                        .text_size(px(12.))
                                        .child(path.display().to_string()),
                                ),
                        )
                        .when(!recent, |d| {
                            if path == &self.root.path {
                                d.child("目前工作區")
                            } else {
                                d.child(
                                    svg()
                                        .data(icons::CHEVRON_RIGHT)
                                        .size(px(20.))
                                        .text_color(rgb(p.gray)),
                                )
                            }
                        })
                        .on_click(
                            cx.listener(move |this, _, _, cx| {
                                this.switch(target.clone(), None, cx)
                            }),
                        ),
                );
            }
            body = body.child(list);
        }
        body
    }
}

#[::core::prelude::v1::test]
fn reopening_moves_workspace_to_front() {
    let mut paths = vec!["first".into(), "second".into()];
    remember(&mut paths, Path::new("second"));
    assert_eq!(paths, [PathBuf::from("second"), PathBuf::from("first")]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, atomic::AtomicBool, atomic::Ordering};

    /// Adding a folder once ran a modal dialog on the window's thread, which
    /// aborted the program. `choose` must hand the picker to the platform and
    /// return at once. A dialog of its own would block here, so time it out.
    #[::core::prelude::v1::test]
    fn adding_a_folder_leaves_the_window_thread_free() {
        let done = Arc::new(AtomicBool::new(false));
        let watched = done.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(20));
            if !watched.load(Ordering::SeqCst) {
                // Written directly: the harness would swallow `eprintln!`.
                let why = b"the folder picker blocked the window thread\n";
                let _ = std::io::Write::write_all(&mut std::io::stderr(), why);
                std::process::exit(101);
            }
        });
        let mut cx = TestAppContext::single();
        cx.update(gpui_kit::init);
        let window = cx.add_window(|w, cx| {
            let input = cx.new(|cx| InputState::new(w, cx));
            let page_input = cx.new(|cx| InputState::new(w, cx));
            Manager::empty(input, page_input)
        });
        let choose = |cx: &mut TestAppContext| {
            window
                .update(cx, |this, _, cx| this.choose("name".into(), cx))
                .unwrap();
        };

        // A second request while the picker is open does not open another.
        choose(&mut cx);
        choose(&mut cx);
        assert!(cx.did_prompt_for_paths());
        cx.simulate_path_prompt_response(|options| {
            assert!(options.directories && !options.files);
            None
        });
        assert!(!cx.did_prompt_for_paths());
        cx.run_until_parked();

        // After cancelling it can be asked again, and the answer is used.
        // A folder that does not exist, so that nothing is saved.
        let missing = std::env::temp_dir().join("branchfile-no-such-folder");
        choose(&mut cx);
        cx.simulate_path_prompt_response(|_| Some(vec![missing.clone()]));
        cx.run_until_parked();
        window
            .update(&mut cx, |this, _, _| {
                assert!(this.message.contains("branchfile-no-such-folder"));
                assert!(this.page == Page::Home);
                assert!(!this.picking);
            })
            .unwrap();
        done.store(true, Ordering::SeqCst);
    }
}
