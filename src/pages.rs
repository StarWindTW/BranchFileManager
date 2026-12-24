use crate::media::{self, Picture};
use gpui_kit::{prelude::*, *};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
};

// Keep converted documents alive until the last outstanding render finishes.
pub struct Source {
    pub path: PathBuf,
    pub _temp: Option<tempfile::TempDir>,
}
pub struct Document {
    pub source: Arc<Source>,
    pub total: usize,
    pub first: Picture,
}
impl Document {
    pub fn open(path: PathBuf, temp: Option<tempfile::TempDir>) -> Result<Self, String> {
        let (first, total) = media::pdf(&path, 0)?;
        Ok(Self {
            source: Arc::new(Source { path, _temp: temp }),
            first,
            total,
        })
    }
}
#[derive(Default)]
struct Cache {
    ready: HashMap<usize, Result<Picture, String>>,
    pending: HashSet<usize>,
}
pub struct Pages {
    state: ListState,
    cache: Rc<RefCell<Cache>>,
    ratio: f32,
}
impl Pages {
    pub fn new(doc: &Document) -> Self {
        let s = doc.first.size(0);
        Self {
            state: ListState::new(doc.total, ListAlignment::Top, px(420.)),
            cache: Default::default(),
            ratio: s.height.0 as f32 / s.width.0 as f32,
        }
    }
    pub fn render(
        &self,
        doc: &Document,
        width: Pixels,
        cx: &Context<crate::Manager>,
    ) -> AnyElement {
        let cache = self.cache.clone();
        let source = doc.source.clone();
        let first = doc.first.clone();
        let ratio = self.ratio;
        let owner = cx.entity().downgrade();
        list(self.state.clone(), move |i, _, app| {
            let mut data = cache.borrow_mut();
            let page = if i == 0 {
                Some(Ok(first.clone()))
            } else {
                data.ready.get(&i).cloned()
            };
            if page.is_none() && data.pending.len() < 3 && data.pending.insert(i) {
                let source = source.clone();
                let weak = Rc::downgrade(&cache);
                let owner = owner.clone();
                let job =
                    app.background_spawn(
                        async move { media::pdf(&source.path, i).map(|(pic, _)| pic) },
                    );
                app.spawn(async move |cx| {
                    let result = job.await;
                    if let Some(cache) = weak.upgrade() {
                        let mut data = cache.borrow_mut();
                        data.pending.remove(&i);
                        data.ready.insert(i, result);
                        drop(data);
                        let _ = owner.update(cx, |_, cx| cx.notify());
                    }
                })
                .detach();
            }
            // Evict offscreen bitmaps, retaining nearby pages for reverse scrolling.
            if data.ready.len() > 10 {
                data.ready.retain(|j, _| j.abs_diff(i) <= 5);
            }
            let row = div().w_full().flex().flex_col().items_center().pb_3();
            let body = match page {
                Some(Ok(pic)) => crate::reader::picture(&pic, width).into_any_element(),
                other => div()
                    .w(width)
                    .h(width * ratio)
                    .bg(rgb(0xffffff))
                    .text_color(rgb(0x475569))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(match other {
                        Some(Err(e)) => e,
                        _ => format!("正在載入第 {} 頁…", i + 1),
                    })
                    .into_any_element(),
            };
            row.child(body)
                .child(
                    div()
                        .text_size(px(12.))
                        .pt_1()
                        .child(format!("第 {} 頁", i + 1)),
                )
                .into_any_element()
        })
        .size_full()
        .into_any_element()
    }
}
