use super::*;
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Colors(BTreeMap<PathBuf, Overrides>);
#[derive(Clone, Default, serde::Serialize, serde::Deserialize)]
struct Overrides {
    label: Option<u32>,
    notes: BTreeMap<usize, u32>,
}
impl Colors {
    pub fn resolve(&self, path: &Path, note: Option<usize>) -> Option<u32> {
        if let Some(i) = note
            && let Some(&color) = self.0.get(path).and_then(|v| v.notes.get(&i))
        {
            return Some(color);
        }
        path.ancestors().find_map(|p| self.0.get(p)?.label)
    }
    pub fn set(&mut self, path: &Path, note: Option<usize>, color: Option<u32>) {
        let entry = self.0.entry(path.to_owned()).or_default();
        match (note, color) {
            (None, c) => entry.label = c,
            (Some(i), Some(c)) => {
                entry.notes.insert(i, c);
            }
            (Some(i), None) => {
                entry.notes.remove(&i);
            }
        }
        if entry.label.is_none() && entry.notes.is_empty() {
            self.0.remove(path);
        }
    }
    pub fn remove_note(&mut self, path: &Path, index: usize) {
        self.set(path, Some(index), None);
        if let Some(entry) = self.0.get_mut(path) {
            entry.notes = std::mem::take(&mut entry.notes)
                .into_iter()
                .map(|(i, c)| (if i > index { i - 1 } else { i }, c))
                .collect();
        }
    }
    pub fn forget(&mut self, path: &Path) {
        self.0.remove(path);
    }
    pub fn rename(&mut self, old: &Path, new: &Path) {
        self.0 = std::mem::take(&mut self.0)
            .into_iter()
            .map(|(path, value)| {
                let key = match path.strip_prefix(old) {
                    Ok(rest) if rest.as_os_str().is_empty() => new.to_owned(),
                    Ok(rest) => new.join(rest),
                    Err(_) => path,
                };
                (key, value)
            })
            .collect();
    }
}
pub fn parse(text: &str) -> io::Result<u32> {
    let text = text.trim();
    let hex = text.strip_prefix('#').unwrap_or(text);
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(io::Error::other("請輸入六位色碼，例如 #2563EB"));
    }
    u32::from_str_radix(hex, 16).map_err(io::Error::other)
}
impl Manager {
    pub fn swatches(&self, note: Option<usize>, cx: &Context<Self>) -> Div {
        let current = self
            .colors
            .resolve(&self.root.get(&self.selected).path, note);
        let ink = reader::palette(self.dark).ink;
        let mut row = div().flex().flex_wrap().justify_center().gap(px(4.)).py_1();
        for color in [
            0x2563eb, 0x38bdf8, 0x06b6d4, 0x14b8a6, 0x22c55e, 0x84cc16, 0xeab308, 0xf97316,
            0xf43f5e, 0xec4899, 0xd946ef, 0x8b5cf6, 0x6366f1, 0x64748b, 0x171717, 0xffffff,
        ] {
            row = row.child(
                div()
                    .id(("color", color as usize))
                    .size(px(42.))
                    .rounded_full()
                    .p(px(3.))
                    .cursor_pointer()
                    .border_2()
                    .border_color(if current == Some(color) {
                        rgb(ink).into()
                    } else {
                        rgba(0)
                    })
                    .hover(move |s| s.border_color(rgb(ink)))
                    .child(
                        div()
                            .size_full()
                            .rounded_full()
                            .border_1()
                            .border_color(rgba(0x77889955))
                            .bg(rgb(color))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(current == Some(color), |d| {
                                let light = ((color >> 16) * 299
                                    + ((color >> 8) & 255) * 587
                                    + (color & 255) * 114)
                                    > 145000;
                                d.child(
                                    svg()
                                        .data(icons::CHECK)
                                        .size(px(19.))
                                        .text_color(rgb(if light { 0x142032 } else { 0xffffff })),
                                )
                            }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.colors
                            .set(&this.root.get(&this.selected).path, note, Some(color));
                        this.schedule_save(cx);
                        this.menu = None;
                        cx.notify();
                    })),
            );
        }
        row
    }
}
#[::core::prelude::v1::test]
fn closest_custom_color_wins() {
    let mut c = Colors::default();
    let a = Path::new("root");
    let b = a.join("sub");
    let f = b.join("file");
    c.set(a, None, Some(1));
    assert_eq!(c.resolve(&f, None), Some(1));
    c.set(&b, None, Some(2));
    c.set(&f, Some(1), Some(3));
    c.set(a, None, Some(4));
    assert_eq!(c.resolve(&f, Some(0)), Some(2));
    c.remove_note(&f, 0);
    c.rename(&b, &a.join("new"));
    let f = a.join("new/file");
    let mut c: Colors = serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
    assert_eq!(c.resolve(&f, Some(0)), Some(3));
    c.set(&f, Some(0), None);
    assert_eq!(c.resolve(&f, Some(0)), Some(2));
    c.set(&a.join("new"), None, None);
    assert_eq!(c.resolve(&f, None), Some(4));
    assert_eq!(parse("#00aAFf").unwrap(), 0xaaff);
    assert!(parse("#xyzxyz").is_err());
}
