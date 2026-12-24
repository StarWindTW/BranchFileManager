use super::*;

fn combo(key: &Keystroke) -> Option<String> {
    let m = key.modifiers;
    if !m.control
        || m.platform
        || m.alt
        || key.key.len() != 1
        || !key.key.as_bytes()[0].is_ascii_alphanumeric()
    {
        return None;
    }
    Some(format!(
        "Ctrl+{}{}",
        if m.shift { "Shift+" } else { "" },
        key.key.to_ascii_uppercase()
    ))
}

impl Manager {
    pub fn shortcut_event(&mut self, key: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_some() {
            let action = match key.key.as_str() {
                "escape" => Action::Cancel,
                "enter" if matches!(self.editing, Some(Edit::Workspace)) => Action::Save,
                _ => return,
            };
            cx.stop_propagation();
            if let Err(e) = self.act(action, w, cx) {
                self.message = e.to_string();
            }
            cx.notify();
            return;
        }
        if self.sorting.active.is_some() {
            if key.key == "escape" {
                cx.stop_active_drag(w);
                self.sorting.active = None;
                cx.notify();
            }
            return;
        }
        if self.recording && self.page == Page::Settings {
            cx.stop_propagation();
            self.message.clear();
            if key.key == "escape" {
                self.recording = false;
            } else if let Some(value) = combo(key) {
                match workspace::save_shortcut(&value) {
                    Ok(()) => {
                        self.shortcut = value;
                        self.recording = false;
                    }
                    Err(e) => self.message = format!("無法儲存快捷鍵 · {e}"),
                }
            } else {
                self.message = "請按 Ctrl 加英文字母或數字，可搭配 Shift".into();
            }
            cx.notify();
        } else if self.editing.is_none()
            && self.search.is_none()
            && combo(key).as_ref() == Some(&self.shortcut)
        {
            cx.stop_propagation();
            if self.root.path.as_os_str().is_empty() {
                self.page = Page::Home;
                self.message = "請先開啟要搜尋的工作區".into();
            } else {
                self.page = Page::Files;
                self.menu = None;
                self.drag = None;
                self.resizing = None;
                self.message.clear();
                self.open_search(w, cx);
            }
            cx.notify();
        }
    }
    pub fn shortcut_row(&self, cx: &Context<Self>) -> Div {
        let p = reader::palette(self.dark);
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
            .gap_2()
            .flex_wrap()
            .child(
                div().child("搜尋快捷鍵").child(
                    div()
                        .mt_1()
                        .text_size(px(12.))
                        .text_color(rgb(p.gray))
                        .child("Ctrl 搭配字母或數字，可加 Shift。按 Esc 取消。"),
                ),
            )
            .child(
                div()
                    .id("record-shortcut")
                    .cursor_pointer()
                    .px_4()
                    .py_2()
                    .rounded_lg()
                    .bg(rgb(if self.recording { ACCENT } else { p.control }))
                    .text_color(rgb(if self.recording { 0xffffff } else { p.ink }))
                    .child(if self.recording {
                        "請按快捷鍵…".to_string()
                    } else {
                        self.shortcut.clone()
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.recording = !this.recording;
                        this.message.clear();
                        cx.notify();
                    })),
            )
    }
}
#[::core::prelude::v1::test]
fn shortcut_matches_only_supported_combinations() {
    for (key, want) in [
        ("ctrl-k", Some("Ctrl+K")),
        ("ctrl-shift-f", Some("Ctrl+Shift+F")),
        ("k", None),
        ("ctrl-alt-k", None),
        ("ctrl-5", Some("Ctrl+5")),
    ] {
        assert_eq!(combo(&Keystroke::parse(key).unwrap()).as_deref(), want);
    }
}
