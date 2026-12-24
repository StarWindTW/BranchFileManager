use super::*;
use std::{cell::RefCell, rc::Rc, sync::Arc};
type Pos = Point<Pixels>;
#[derive(Default, Clone)]
pub struct Cache(Rc<RefCell<State>>);
#[derive(Default)]
struct State {
    key: Option<Arc<Scene>>,
    image: Option<media::Picture>,
    pending: Option<Task<()>>,
}

// Rasterize the same grid and cubic connectors once at quarter resolution.
#[derive(PartialEq)]
pub struct Scene {
    pub size: Size<Pixels>,
    pub background: u32,
    pub lines: Vec<(bool, Pixels, u32)>,
    pub curves: Vec<(Pos, Pos, Pos, u32)>,
    pub zoom: f32,
}
impl Scene {
    fn render(&self) -> media::Picture {
        let scale = 4f32.max(f32::from(self.size.width.max(self.size.height)) / 1600.);
        let mut buf = image::RgbaImage::from_pixel(
            (f32::from(self.size.width) / scale).ceil() as u32,
            (f32::from(self.size.height) / scale).ceil() as u32,
            image::Rgba([
                (self.background) as u8,
                (self.background >> 8) as u8,
                (self.background >> 16) as u8,
                255,
            ]),
        );
        let mix = |pixel: &mut image::Rgba<u8>, color: u32, coverage: f32| {
            let alpha = (coverage * (color & 255) as f32 / 255.).min(1.);
            for i in 0..3 {
                let c = (color >> (8 + i * 8)) as u8;
                pixel[i] = (pixel[i] as f32 * (1. - alpha) + c as f32 * alpha).round() as u8;
            }
        };
        for &(vertical, at, color) in &self.lines {
            let index = (f32::from(at) / scale) as u32;
            let len = if vertical { buf.height() } else { buf.width() };
            for i in 0..len {
                let (x, y) = if vertical { (index, i) } else { (i, index) };
                if let Some(pixel) = buf.get_pixel_mut_checked(x, y) {
                    mix(pixel, color, 1. / scale);
                }
            }
        }
        for &(a, b, d, color) in &self.curves {
            let steps = (((b - a).magnitude() as f32 + 2. * d.magnitude() as f32) / scale)
                .ceil()
                .clamp(1., 4096.) as usize;
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let p =
                    a + (b - a) * (t * t * (3. - 2. * t)) + d * (3. * t * (1. - t) * (1. - 2. * t));
                if p.x >= px(0.)
                    && p.y >= px(0.)
                    && let Some(pixel) = buf.get_pixel_mut_checked(
                        (f32::from(p.x) / scale) as u32,
                        (f32::from(p.y) / scale) as u32,
                    )
                {
                    mix(pixel, color, 2. * self.zoom / scale);
                }
            }
        }
        let softened = image::imageops::fast_blur(&buf, 1.65);
        Arc::new(RenderImage::new([image::Frame::new(softened)]))
    }
}
impl Cache {
    pub fn paint(
        &self,
        window: &mut Window,
        cx: &mut App,
        bounds: Bounds<Pixels>,
        scene: Scene,
        labels: &[Bounds<Pixels>],
    ) {
        if bounds.size.width <= px(0.) || bounds.size.height <= px(0.) {
            return;
        }
        let mut cache = self.0.borrow_mut();
        let radius = px(RADIUS * scene.zoom);
        let bg = scene.background;
        if cache.key.as_deref() != Some(&scene) {
            if let Some(old) = cache.image.take() {
                let _ = window.drop_image(old);
            }
            let scene = Arc::new(scene);
            cache.key = Some(scene.clone());
            let state = Rc::downgrade(&self.0);
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(100));
            // Replacing the task cancels the previous delay while the canvas moves.
            cache.pending = Some(window.spawn(cx, async move |cx| {
                timer.await;
                let source = scene.clone();
                let image = cx.background_spawn(async move { source.render() }).await;
                let _ = cx.update(|window, _| {
                    if let Some(state) = state.upgrade() {
                        let mut state = state.borrow_mut();
                        if state
                            .key
                            .as_ref()
                            .is_some_and(|key| Arc::ptr_eq(key, &scene))
                        {
                            state.image = Some(image);
                            window.refresh();
                        }
                    }
                });
            }));
        }
        for rect in labels {
            let card = Bounds::new(bounds.origin + rect.origin, rect.size);
            if !card.intersects(&bounds) {
                continue;
            }
            let Some(image) = &cache.image else {
                window.paint_quad(fill(card, rgb(bg)).corner_radii(radius));
                continue;
            };
            let _ = window.paint_image(card, bounds, Corners::all(radius), image.clone(), 0, false);
        }
    }
}

#[::core::prelude::v1::test]
fn grid_blur_spreads_light_without_erasing_contrast() {
    let scene = Scene {
        size: size(px(128.), px(64.)),
        background: 0,
        lines: vec![(true, px(64.), 0xffffffff)],
        curves: vec![],
        zoom: 1.,
    };
    let image = scene.render();
    let bytes = image.as_bytes(0).unwrap();
    assert!(bytes[16 * 4] < 64);
    assert!(bytes[15 * 4] > bytes[0]);
    assert!(bytes[16 * 4] >= bytes[15 * 4]);
}
