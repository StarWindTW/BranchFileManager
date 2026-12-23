use super::{
    Action, GRAY, INK, LINE, Manager, Preview,
    media::{Picture, View},
    preview::Document,
};
use gpui_kit::{prelude::*, *};
use std::{cell::RefCell, collections::HashMap, rc::Rc, time::Instant};

#[derive(Clone, Copy)]
pub struct Palette {
    pub ink: u32,
    pub gray: u32,
    pub line: u32,
    pub surface: u32,
    pub control: u32,
    pub hover_bg: u32,
    pub canvas_bg: u32,
}
pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            ink: 0xe9f2fa,
            gray: 0xb3c5d6,
            line: 0x344458,
            surface: 0x172230,
            control: 0x263648,
            hover_bg: 0x234479,
            canvas_bg: 0x101923,
        }
    } else {
        Palette {
            ink: INK,
            gray: GRAY,
            line: LINE,
            surface: 0xffffff,
            control: 0xeff4fc,
            hover_bg: 0xdbeafe,
            canvas_bg: 0xf8fafc,
        }
    }
}
pub fn theme(dark: bool, cx: &mut App) {
    let theme = base::Theme::global_mut(cx);
    theme.appearance = if dark {
        base::ThemeAppearance::Dark
    } else {
        base::ThemeAppearance::Light
    };
    theme.tokens.colors = if dark {
        base::ColorTokens::dark()
    } else {
        base::ColorTokens::light()
    };
    theme.tokens.colors.primary = rgb(super::ACCENT).into();
    theme.tokens.colors.ring = rgb(if dark { 0x93c5fd } else { super::ACCENT }).into();
    theme.tokens.colors.accent = rgb(palette(dark).hover_bg).into();
    theme.tokens.colors.selection = rgba(0x4285ff55).into();
}

struct Fade {
    at: Instant,
    from: f32,
    active: bool,
}
impl Fade {
    fn level(&self, now: Instant) -> f32 {
        let t = (now.duration_since(self.at).as_secs_f32() / 0.30).min(1.);
        self.from + (f32::from(self.active) - self.from) * t * t * (3. - 2. * t)
    }
}
#[derive(Default)]
pub struct Lines {
    rows: Rc<Vec<(SharedString, SharedString)>>,
    fades: Rc<RefCell<HashMap<usize, Fade>>>,
    longest: usize,
}
impl Lines {
    pub fn new(doc: &Document) -> Self {
        let mut nums = doc
            .gutter
            .as_ref()
            .map(|(s, _)| s.as_str())
            .unwrap_or("")
            .lines();
        let rows: Vec<_> = doc
            .body
            .lines()
            .map(|line| {
                (
                    SharedString::from(nums.next().unwrap_or("").to_owned()),
                    SharedString::from(line.replace('\t', "    ")),
                )
            })
            .collect();
        let longest = rows
            .iter()
            .enumerate()
            .max_by_key(|(_, (_, s))| s.len())
            .map_or(0, |(i, _)| i);
        Self {
            rows: Rc::new(rows),
            longest,
            ..Self::default()
        }
    }
    fn list(&self, id: usize, dark: bool, w: &mut Window, cx: &Context<Manager>) -> AnyElement {
        let now = Instant::now();
        let mut fades = self.fades.borrow_mut();
        fades.retain(|_, f| f.active || f.level(now) > 0.);
        if fades.values().any(|f| f.level(now) != f32::from(f.active)) {
            w.request_animation_frame()
        }
        let rows = self.rows.clone();
        let state = self.fades.clone();
        let manager = cx.entity().downgrade();
        let tint = if dark { 0xffffff00 } else { 0x20242800 };
        uniform_list(("lines", id), rows.len(), move |range, _, _| {
            range
                .map(|i| {
                    let state = state.clone();
                    let manager = manager.clone();
                    let alpha = state.borrow().get(&i).map_or(0., |f| f.level(now));
                    let (num, body) = &rows[i];
                    div()
                        .id(("row", i))
                        .flex()
                        .items_center()
                        .h(px(29.))
                        .min_w_full()
                        .rounded_md()
                        .border_2()
                        .border_color(rgba(tint | (alpha * 255.) as u32))
                        .bg(rgba(tint | (alpha * 22.) as u32))
                        .whitespace_nowrap()
                        .text_size(px(14.))
                        .font_family(if cfg!(windows) {
                            "Consolas"
                        } else {
                            "DejaVu Sans Mono"
                        })
                        .when(!num.is_empty(), |row| {
                            row.child(
                                div()
                                    .w(px(58.))
                                    .flex_shrink_0()
                                    .text_right()
                                    .pr_3()
                                    .text_color(rgb(palette(dark).gray))
                                    .child(num.clone()),
                            )
                        })
                        .child(div().flex_shrink_0().px_2().child(body.clone()))
                        .on_hover(move |active, _, cx| {
                            let now = Instant::now();
                            let mut state = state.borrow_mut();
                            let from = if cx.reduce_motion() {
                                f32::from(*active)
                            } else {
                                state.get(&i).map_or(0., |f| f.level(now))
                            };
                            state.insert(
                                i,
                                Fade {
                                    at: now,
                                    from,
                                    active: *active,
                                },
                            );
                            let _ = manager.update(cx, |_, cx| cx.notify());
                        })
                })
                .collect()
        })
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .with_width_from_item(Some(self.longest))
        .size_full()
        .into_any_element()
    }
}
impl Preview {
    pub fn count(&self) -> Option<String> {
        match &self.view {
            View::Text(d) => d.gutter.as_ref().map(|(_, n)| format!("{n} 行")),
            View::Pdf(_, n) => Some(format!("{} / {n}", self.page + 1)),
            View::Sheet { total, .. } => Some(format!("{} / {total}", self.page + 1)),
            _ => None,
        }
    }
}
fn picture(pic: &Picture, width: Pixels) -> impl IntoElement {
    let s = pic.size(0);
    img(pic.clone())
        .w(width)
        .h(width * (s.height.0 as f32 / s.width.0 as f32))
        .object_fit(ObjectFit::Contain)
}
impl Manager {
    pub fn reader(&self, p: &Preview, w: &mut Window, cx: &Context<Self>) -> AnyElement {
        let width = (super::panel(w.viewport_size().width, self.split) - px(48.)).max(px(12.));
        let colors = palette(self.dark);
        let mut pane = div().flex_1().min_h_0().flex().flex_col().p_2();
        let mut scroll = div()
            .id(("document", p.id))
            .flex_1()
            .min_h_0()
            .overflow_scroll()
            .p_2()
            .text_size(px(15.))
            .line_height(px(26.));
        if let View::Pdf(_, total) | View::Sheet { total, .. } = &p.view {
            pane = pane.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .pb_2()
                    .when(p.page > 0, |d| {
                        d.child(self.button("‹", Action::Turn(-1), cx))
                    })
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .text_color(rgb(colors.gray))
                            .child(match &p.view {
                                View::Sheet { title, .. } => format!("{title} · 前 500 列 / 40 欄"),
                                _ => format!("第 {} 頁", p.page + 1),
                            }),
                    )
                    .when(p.page + 1 < *total, |d| {
                        d.child(self.button("›", Action::Turn(1), cx))
                    }),
            );
        }
        match &p.view {
            View::Message(s) => scroll = scroll.child(s.clone()),
            View::Text(_) => {
                return pane
                    .child(p.lines.list(p.id, self.dark, w, cx))
                    .into_any_element();
            }
            View::Markdown(s) => {
                let style = base::text::TextViewStyle::from_theme(&base::Theme::global(cx))
                    .with_foreground(rgb(colors.ink).into())
                    .with_border(rgb(colors.line).into())
                    .with_link(rgb(if self.dark { 0x93c5fd } else { super::ACCENT }).into())
                    .with_code_background(rgb(colors.control).into());
                scroll = scroll.p_4().child(
                    base::text::TextView::markdown(("md", p.id), s.clone())
                        .style(style)
                        .image_source(|_| ImageSource::from("disabled-markdown-image"))
                        .on_link_click(|_, _, _, _| {})
                        .scrollable(false),
                )
            }
            View::Picture(pic) | View::Pdf(pic, _) => scroll = scroll.child(picture(pic, width)),
            View::Movie(v) => {
                if let Some(pic) = &v.current {
                    scroll = scroll.child(picture(pic, width))
                } else {
                    scroll = scroll.child(if v.ended {
                        "無法解碼影片"
                    } else {
                        "正在解碼…"
                    })
                }
                scroll = scroll.child(
                    div()
                        .flex()
                        .pt_3()
                        .gap_3()
                        .items_center()
                        .child(self.button(
                            if v.ended {
                                "重播"
                            } else if v.paused {
                                "播放"
                            } else {
                                "暫停"
                            },
                            Action::Play,
                            cx,
                        ))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(rgb(colors.gray))
                                .child("靜音預覽 · 15 fps"),
                        ),
                );
            }
            View::Sheet { rows, .. } => {
                if rows.is_empty() {
                    scroll = scroll.child("空白工作表")
                } else {
                    let rows = rows.clone();
                    return pane
                        .child(
                            uniform_list(("sheet", p.id), rows.len(), move |range, _, _| {
                                range
                                    .map(|i| {
                                        div()
                                            .flex()
                                            .h(px(34.))
                                            .items_center()
                                            .text_size(px(13.))
                                            .border_b_1()
                                            .border_color(rgb(colors.line))
                                            .when(i == 0, |d| {
                                                d.bg(rgb(colors.control))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                            })
                                            .child(
                                                div()
                                                    .w(px(44.))
                                                    .flex_shrink_0()
                                                    .text_center()
                                                    .text_color(rgb(colors.gray))
                                                    .child((i + 1).to_string()),
                                            )
                                            .children(rows[i].iter().map(|cell| {
                                                div()
                                                    .w(px(140.))
                                                    .flex_shrink_0()
                                                    .border_l_1()
                                                    .border_color(rgb(colors.line))
                                                    .px_2()
                                                    .truncate()
                                                    .child(cell.clone())
                                            }))
                                    })
                                    .collect()
                            })
                            .size_full()
                            .with_horizontal_sizing_behavior(
                                ListHorizontalSizingBehavior::Unconstrained,
                            ),
                        )
                        .into_any_element();
                }
            }
        }
        pane.child(scroll).into_any_element()
    }
}

#[::core::prelude::v1::test]
fn highlight_fades_in_and_out() {
    use std::time::Duration;
    let at = Instant::now();
    let enter = Fade {
        at,
        from: 0.,
        active: true,
    };
    let mid = at + Duration::from_millis(150);
    let half = enter.level(mid);
    assert_eq!(enter.level(at + Duration::from_millis(300)), 1.);
    assert!((half - 0.5).abs() < 0.001);
    let exit = Fade {
        at: mid,
        from: half,
        active: false,
    };
    assert_eq!(exit.level(mid), half);
    assert_eq!(exit.level(mid + Duration::from_millis(300)), 0.);
}
