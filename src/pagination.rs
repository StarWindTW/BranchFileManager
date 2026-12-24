use super::*;
use std::num::NonZeroUsize;
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Pagination {
    pub limit: NonZeroUsize,
    unlimited: bool,
}
impl Default for Pagination {
    fn default() -> Self {
        Self {
            limit: NonZeroUsize::new(tree::PAGE).unwrap(),
            unlimited: false,
        }
    }
}
impl Pagination {
    pub fn size(self) -> usize {
        if self.unlimited {
            usize::MAX
        } else {
            self.limit.get()
        }
    }
}
impl Manager {
    fn apply_pagination(&mut self, unlimited: bool, cx: &mut Context<Self>) {
        let mut next = self.pagination;
        next.unlimited = unlimited;
        if !unlimited {
            let Ok(value) = self
                .page_input
                .read(cx)
                .value()
                .trim()
                .parse::<NonZeroUsize>()
            else {
                self.message = "每頁項目數請輸入大於 0 的整數".into();
                cx.notify();
                return;
            };
            next.limit = value;
        }
        if let Err(e) = workspace::save_pagination(next) {
            self.message = format!("無法儲存分頁設定 · {e}");
        } else {
            self.pagination = next;
            self.root.repaginate(next.size(), Some(&self.selected));
            self.sorting = Default::default();
            self.message.clear();
            self.schedule_save(cx);
        }
        cx.notify();
    }
    pub fn pagination_row(&self, cx: &Context<Self>) -> Div {
        let p = reader::palette(self.dark);
        let all = self.pagination.unlimited;
        let choice = |label: &'static str, unlimited: bool| {
            let active = all == unlimited;
            div()
                .id(label)
                .px_3()
                .py_2()
                .rounded_lg()
                .cursor_pointer()
                .bg(rgb(if active { ACCENT } else { p.control }))
                .text_color(rgb(if active { 0xffffff } else { p.ink }))
                .hover(move |s| s.bg(rgb(if active { 0x1d4ed8 } else { p.hover_bg })))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| this.apply_pagination(unlimited, cx)))
        };
        div()
            .mt_4()
            .p_5()
            .rounded(px(16.))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.surface))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div().child("每頁項目數").child(
                    div()
                        .mt_1()
                        .text_sm()
                        .text_color(rgb(p.gray))
                        .child(if all {
                            "目前顯示全部項目".to_string()
                        } else {
                            format!("目前每頁 {} 項", self.pagination.limit)
                        }),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().w(px(86.)).child(Input::new(&self.page_input)))
                    .child(choice("套用數量", false))
                    .child(choice("不設限", true)),
            )
    }
}

#[::core::prelude::v1::test]
fn all_items_preserves_limit_and_hides_page_actions() {
    let settings = Pagination {
        limit: NonZeroUsize::new(5).unwrap(),
        unlimited: true,
    };
    let mut restored: Pagination =
        serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    for i in 0..27 {
        std::fs::write(dir.path().join(format!("{i:02}")), "").unwrap();
    }
    let mut root = Node::root(dir.path().to_owned()).unwrap();
    root.repaginate(restored.size(), Some(&[23]));
    assert_eq!(root.page, 0);
    let mut cards = vec![];
    layout(&root, vec![], None, &mut 0., &mut cards);
    assert_eq!(cards.len(), 28);
    assert!(
        !context_groups(root.get(&[23]), Some((23, 27)))
            .into_iter()
            .flatten()
            .any(|(_, a)| matches!(a, Action::MovePage(_)))
    );
    restored.unlimited = false;
    root.repaginate(restored.size(), Some(&[23]));
    assert_eq!(root.page, 4);
    cards.clear();
    layout(&root, vec![], None, &mut 0., &mut cards);
    assert_eq!(cards.len(), 6);
    assert_eq!(cards[1].index, [20]);
    assert!(serde_json::from_str::<Pagination>(r#"{"limit":0,"unlimited":false}"#).is_err());
}
