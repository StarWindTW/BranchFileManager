use super::*;
pub const WIDTH: f32 = 264.;
#[derive(Clone, Copy, PartialEq)]
pub enum Sub {
    Sort,
    Color,
}
#[derive(Clone, Copy)]
pub struct Menu {
    pub pos: Point<Pixels>,
    pub note: Option<usize>,
    pub sub: Option<Sub>,
    y: Pixels,
}
impl Menu {
    pub fn new(pos: Point<Pixels>, note: Option<usize>) -> Self {
        Self {
            pos,
            note,
            sub: None,
            y: pos.y,
        }
    }
}
impl Manager {
    pub fn open_sub(&mut self, sub: Option<Sub>, y: Pixels, cx: &mut Context<Self>) {
        if let Some(menu) = &mut self.menu
            && menu.sub != sub
        {
            menu.sub = sub;
            menu.y = y;
            cx.notify();
        }
    }
    pub fn submenu(
        &self,
        state: Menu,
        sub: Sub,
        left: Pixels,
        size: Size<Pixels>,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let p = reader::palette(self.dark);
        let width = px(212.);
        let height = px(if sub == Sub::Color { 330. } else { 204. });
        let x = if left + px(WIDTH) + width <= size.width {
            left + px(WIDTH)
        } else {
            (left - width).max(px(0.))
        };
        let mut panel = div()
            .id("submenu")
            .absolute()
            .left(x)
            .top((state.y - px(55.)).min(size.height - height).max(px(0.)))
            .w(width)
            .max_h(size.height)
            .overflow_y_scroll()
            .occlude()
            .p_2()
            .rounded(px(16.))
            .border_1()
            .border_color(rgb(p.line))
            .shadow_lg()
            .bg(rgb(p.surface))
            .child(
                div()
                    .px_3()
                    .h(px(32.))
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.gray))
                    .child(if sub == Sub::Color {
                        "標籤顏色"
                    } else {
                        "排序方式"
                    }),
            );
        let row = |label: &'static str, action: Action| {
            div()
                .id(label)
                .flex()
                .items_center()
                .h(px(36.))
                .rounded(px(9.))
                .px_3()
                .cursor_pointer()
                .hover(move |s| s.bg(rgb(p.hover_bg)))
                .gap_2()
                .child(
                    svg()
                        .data(match action {
                            Action::Inherit(_) => {
                                include_bytes!("../assets/material/refresh.svg").as_slice()
                            }
                            Action::Sort(order::Sort::Modified) => {
                                include_bytes!("../assets/material/article.svg").as_slice()
                            }
                            Action::Sort(order::Sort::Size) => {
                                include_bytes!("../assets/material/unfold_more.svg").as_slice()
                            }
                            Action::Sort(order::Sort::Kind) => {
                                include_bytes!("../assets/material/folder.svg").as_slice()
                            }
                            _ => icons::menu(action),
                        })
                        .size(px(17.))
                        .text_color(rgb(p.gray)),
                )
                .child(label)
                .on_click(cx.listener(move |this, _, w, cx| {
                    if let Err(e) = this.act(action, w, cx) {
                        this.message = e.to_string();
                    }
                    cx.notify();
                }))
        };
        match sub {
            Sub::Sort => {
                use order::Sort;
                for (label, sort) in [
                    ("名稱", Sort::Name),
                    ("類型", Sort::Kind),
                    ("大小", Sort::Size),
                    ("最後修改日期", Sort::Modified),
                ] {
                    panel = panel.child(row(label, Action::Sort(sort)));
                }
                panel
            }
            Sub::Color => panel
                .child(self.swatches(state.note, cx))
                .child(div().h(px(1.)).my_1().bg(rgb(p.line)))
                .child(row(
                    if self.selected.is_empty() && state.note.is_none() {
                        "恢復預設色"
                    } else {
                        "繼承父標籤顏色"
                    },
                    Action::Inherit(state.note),
                ))
                .child(row("自訂顏色…", Action::Edit(Edit::Color(state.note)))),
        }
    }
}
