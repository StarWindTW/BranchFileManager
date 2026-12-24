use super::*;
use std::{cell::Cell, f32::consts::TAU, rc::Rc, sync::OnceLock};
type Pos = Point<Pixels>;
const D: f32 = 208.;
const SLIDER: f32 = 208.;

#[derive(Default)]
pub struct Picker {
    x: f32,
    y: f32,
    value: f32,
    drag: Option<(bool, Pos)>,
}
impl Picker {
    pub fn set(&mut self, color: u32) {
        let [_, r, g, b] = color.to_be_bytes();
        let (r, g, b) = (r as f32, g as f32, b as f32);
        let max = r.max(g).max(b);
        let delta = max - r.min(g).min(b);
        self.value = max / 255.;
        if delta == 0. {
            self.x = 0.;
            self.y = 0.;
            return;
        }
        let angle = if max == r {
            (g - b) / delta
        } else if max == g {
            2. + (b - r) / delta
        } else {
            4. + (r - g) / delta
        } * (TAU / 6.);
        self.x = angle.cos() * delta / max;
        self.y = angle.sin() * delta / max;
    }
    fn rgb(&self) -> u32 {
        let h = self.y.atan2(self.x) * 6. / TAU;
        let s = self.x.hypot(self.y).min(1.);
        let channel = |n: f32| {
            let k = (h + n).rem_euclid(6.);
            (255. * self.value * (1. - s * k.min(4. - k).clamp(0., 1.))).round() as u8
        };
        u32::from_be_bytes([0, channel(5.), channel(3.), channel(1.)])
    }
    fn sample(&mut self, slider: bool, delta: Pos) {
        if slider {
            self.value = (f32::from(delta.x) / SLIDER).clamp(0., 1.);
        } else {
            let x = f32::from(delta.x) * 2. / D - 1.;
            let y = f32::from(delta.y) * 2. / D - 1.;
            let len = x.hypot(y).max(1.);
            self.x = x / len;
            self.y = y / len;
        }
    }
}
// One reusable full-brightness disk. The overlay handles value changes.
fn wheel() -> media::Picture {
    static IMAGE: OnceLock<media::Picture> = OnceLock::new();
    IMAGE
        .get_or_init(|| {
            let buf = image::RgbaImage::from_fn(416, 416, |i, j| {
                let x = (i as f32 + 0.5) / D - 1.;
                let y = (j as f32 + 0.5) / D - 1.;
                let [_, r, g, b] = Picker {
                    x,
                    y,
                    value: 1.,
                    drag: None,
                }
                .rgb()
                .to_be_bytes();
                let a = ((1. - x.hypot(y)) * D + 0.5).clamp(0., 1.);
                image::Rgba([b, g, r, (a * 255.) as u8])
            });
            std::sync::Arc::new(RenderImage::new([image::Frame::new(buf)]))
        })
        .clone()
}
impl Manager {
    pub fn sync_picker(&mut self, cx: &mut Context<Self>) {
        if matches!(self.editing, Some(Edit::Color(_))) {
            if let Ok(c) = colors::parse(&self.input.read(cx).value())
                && c != self.picker.rgb()
            {
                self.picker.set(c);
            }
            cx.notify();
        }
    }
    fn pick(&mut self, position: Pos, w: &mut Window, cx: &mut Context<Self>) {
        if let Some((slider, origin)) = self.picker.drag {
            self.picker.sample(slider, position - origin);
            let text = format!("#{:06X}", self.picker.rgb());
            if self.input.read(cx).value().as_ref() != text.as_str() {
                self.input.update(cx, |s, cx| s.set_value(text, w, cx));
            }
            self.message.clear();
            cx.notify();
        }
    }
    fn color_control(&self, slider: bool, cx: &Context<Self>) -> impl IntoElement {
        let origin = Rc::new(Cell::new(Pos::default()));
        let paint = origin.clone();
        let c = &self.picker;
        let full = Picker {
            x: c.x,
            y: c.y,
            value: 1.,
            drag: None,
        }
        .rgb();
        let (x, y) = if slider {
            (c.value * SLIDER, 10.)
        } else {
            ((c.x + 1.) * D / 2., (c.y + 1.) * D / 2.)
        };
        div()
            .id(if slider { "brightness" } else { "hue-wheel" })
            .relative()
            .flex_shrink_0()
            .w(px(if slider { SLIDER } else { D }))
            .h(px(if slider { 20. } else { D }))
            .cursor_pointer()
            .child(
                canvas(|_, _, _| (), move |b, _, _, _| paint.set(b.origin))
                    .absolute()
                    .size_full(),
            )
            .when_else(
                slider,
                |d| {
                    d.child(
                        div()
                            .absolute()
                            .top(px(5.))
                            .w_full()
                            .h(px(10.))
                            .rounded_full()
                            .bg(linear_gradient(
                                90.,
                                linear_color_stop(rgb(0), 0.),
                                linear_color_stop(rgb(full), 1.),
                            )),
                    )
                },
                |d| {
                    d.child(img(wheel()).absolute().size_full()).child(
                        div()
                            .absolute()
                            .size_full()
                            .rounded_full()
                            .bg(rgba(((1. - c.value) * 255.) as u32)),
                    )
                },
            )
            .child(
                div()
                    .absolute()
                    .left(px(x - 8.))
                    .top(px(y - 8.))
                    .size(px(16.))
                    .rounded_full()
                    .shadow_md()
                    .border_2()
                    .border_color(rgb(0xffffff))
                    .bg(rgb(c.rgb()))
                    .child(
                        div()
                            .size_full()
                            .rounded_full()
                            .border_1()
                            .border_color(rgba(0x00000048)),
                    ),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                    let delta = e.position - origin.get();
                    if !slider
                        && (delta - point(px(D / 2.), px(D / 2.))).magnitude() > D as f64 / 2. + 8.
                    {
                        return;
                    }
                    this.picker.drag = Some((slider, origin.get()));
                    this.pick(e.position, w, cx);
                    cx.stop_propagation();
                }),
            )
    }
    fn color_body(&self, name: String, cx: &Context<Self>) -> Div {
        let p = reader::palette(self.dark);
        let color = self.picker.rgb();
        let [_, r, g, b] = color.to_be_bytes();
        let invalid = colors::parse(&self.input.read(cx).value()).is_err();
        let mut channels = div().flex().gap_2();
        for (channel, value, dot) in [("R", r, 0xef6170), ("G", g, 0x22b880), ("B", b, 0x438bff)] {
            channels = channels.child(
                div()
                    .flex_1()
                    .h(px(34.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .rounded_lg()
                    .bg(rgb(p.control))
                    .child(div().size(px(6.)).rounded_full().bg(rgb(dot)))
                    .child(div().text_color(rgb(p.gray)).child(channel))
                    .child(value.to_string()),
            );
        }
        div()
            .flex()
            .items_center()
            .justify_center()
            .flex_wrap()
            .gap(px(28.))
            .child(self.color_control(false, cx))
            .child(
                div()
                    .w(px(SLIDER))
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .h(px(42.))
                            .rounded_lg()
                            .border_1()
                            .border_color(rgb(color))
                            .bg(rgba((color << 8) | 0x44))
                            .child(div().size(px(14.)).rounded_full().bg(rgb(color)))
                            .child(div().flex_1().truncate().child(name)),
                    )
                    .child(channels)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_3()
                            .child(div().text_color(rgb(p.gray)).child("HEX"))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .rounded_lg()
                                    .border_1()
                                    .border_color(rgb(if invalid { 0xe76167 } else { p.line }))
                                    .px_2()
                                    .py_1()
                                    .child(Input::new(&self.input)),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .text_color(rgb(p.gray))
                                    .child("亮度")
                                    .child(format!("{:.0}%", self.picker.value * 100.)),
                            )
                            .child(self.color_control(true, cx)),
                    ),
            )
    }
    pub fn editor(&self, mode: Edit, viewport: Size<Pixels>, cx: &Context<Self>) -> Div {
        let p = reader::palette(self.dark);
        let danger = matches!(mode, Edit::Delete);
        let color = matches!(mode, Edit::Color(_));
        let accent = match (danger, self.dark) {
            (true, true) => 0xff949e,
            (true, false) => 0xbf263c,
            (false, true) => 0x91bfff,
            _ => ACCENT,
        };
        let n = self.root.get(&self.selected);
        let target = match mode {
            Edit::Workspace => "先命名，再選擇要管理的資料夾".to_string(),
            Edit::New { inside: false, .. } => self
                .root
                .get(&self.selected[..self.selected.len().saturating_sub(1)])
                .name(),
            Edit::Color(Some(i)) => n.notes[i].clone(),
            _ if self.selected.is_empty() => self.workspace_name(&self.root.path),
            _ => n.name(),
        };
        let (field, confirm) = match mode {
            Edit::Workspace => ("工作區名稱", "選擇資料夾"),
            Edit::Rename => ("新名稱", "重新命名"),
            Edit::Text(None) => ("文字內容", "新增文字"),
            Edit::Text(Some(_)) => ("文字內容", "儲存變更"),
            Edit::Delete => ("", "移至資源回收筒"),
            Edit::Color(_) => ("", "套用顏色"),
            Edit::New { file: true, .. } => ("檔案名稱（含副檔名）", "建立檔案"),
            Edit::New { file: false, .. } => ("資料夾名稱", "建立資料夾"),
        };
        let head = div()
            .flex()
            .items_center()
            .gap_3()
            .child(
                div()
                    .size(px(44.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(14.))
                    .bg(rgba((accent << 8) | 0x20))
                    .child(
                        svg()
                            .data(icons::menu(Action::Edit(mode)))
                            .size(px(24.))
                            .text_color(rgb(accent)),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(18.))
                            .child(mode.label()),
                    )
                    .child(div().truncate().text_color(rgb(p.gray)).child(if color {
                        "拖曳色盤選色，或輸入六位 HEX 色碼".into()
                    } else if danger {
                        "此動作會移動磁碟上的檔案".into()
                    } else {
                        target.clone()
                    })),
            )
            .child(
                div()
                    .id("dismiss-editor")
                    .cursor_pointer()
                    .rounded_full()
                    .size(px(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(move |s| s.bg(rgb(p.control)))
                    .child(
                        svg()
                            .data(icons::CLOSE)
                            .size(px(18.))
                            .text_color(rgb(p.gray)),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.editing = None;
                        this.message.clear();
                        cx.notify();
                    })),
            );
        let body = if color {
            self.color_body(target, cx)
        } else if danger {
            div()
                .rounded_lg()
                .px_4()
                .py_3()
                .bg(rgba((accent << 8) | 0x13))
                .text_color(rgb(accent))
                .child(n.name())
        } else {
            div()
                .flex()
                .flex_col()
                .gap_2()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(field))
                .child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded(px(11.))
                        .border_1()
                        .border_color(rgb(if self.message.is_empty() {
                            ACCENT
                        } else {
                            0xe35463
                        }))
                        .bg(rgb(p.canvas_bg))
                        .child(Input::new(&self.input)),
                )
        };
        let mut footer = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .border_t_1()
            .border_color(rgb(p.line))
            .px_5()
            .py_4();
        if let Edit::Text(Some(i)) = mode {
            footer = footer.child(self.button("刪除這筆文字", Action::RemoveText(i), cx));
        }
        if let Edit::Color(note) = mode {
            footer = footer.child(self.button(
                if self.selected.is_empty() && note.is_none() {
                    "恢復預設色"
                } else {
                    "繼承父標籤顏色"
                },
                Action::Inherit(note),
                cx,
            ));
        }
        footer = footer
            .child(div().flex_1())
            .child(self.button("取消", Action::Cancel, cx))
            .child(self.button(confirm, Action::Save, cx));
        div()
            .absolute()
            .size_full()
            .occlude()
            .bg(rgba(0x04102091))
            .flex()
            .items_center()
            .justify_center()
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, w, cx| {
                if e.dragging() {
                    this.pick(e.position, w, cx)
                } else {
                    this.picker.drag = None;
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.picker.drag = None),
            )
            .child(
                div()
                    .id("editor-panel")
                    .w(px(if color { 520. } else { 436. }).min(viewport.width - px(24.)))
                    .max_h(viewport.height - px(24.))
                    .overflow_y_scroll()
                    .rounded(px(20.))
                    .bg(rgb(p.surface))
                    .border_1()
                    .border_color(rgb(p.line))
                    .shadow_lg()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_5()
                            .p_6()
                            .child(head)
                            .child(body)
                            .when(!self.message.is_empty(), |d| {
                                d.child(
                                    div()
                                        .text_color(rgb(if self.dark {
                                            0xff939e
                                        } else {
                                            0xb42336
                                        }))
                                        .child(self.message.clone()),
                                )
                            }),
                    )
                    .child(footer),
            )
    }
}
#[::core::prelude::v1::test]
fn color_disk_roundtrip() {
    let mut picker = Picker::default();
    for color in [
        0, 0xffffff, 0xff0000, 0x00ff00, 0x0000ff, 0xff21c4, 0x1567ba, 0x808080, 0xffee00,
    ] {
        picker.set(color);
        assert_eq!(picker.rgb(), color);
    }
    picker.sample(false, point(px(D / 2.), px(D / 2.)));
    assert_eq!(picker.rgb(), 0xffffff);
    picker.sample(false, point(px(D * 2.), px(D / 2.)));
    assert_eq!(picker.rgb(), 0xff0000);
    picker.sample(true, point(px(SLIDER / 2.), px(0.)));
    assert_eq!(picker.rgb(), 0x800000);
}
