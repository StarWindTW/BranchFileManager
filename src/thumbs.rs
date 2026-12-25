//! Picture thumbnails on the map: which files get one, decoding them away
//! from the window thread under a memory limit, and the larger picture that
//! grows out of a thumbnail under the pointer. Everything lives in memory.
use super::*;
use crate::media::Picture;
use std::{
    collections::HashMap,
    path::Path,
    time::{Duration, SystemTime},
};

/// Card height at 100% zoom of an image file while thumbnails are on.
pub const CARD_H: f32 = 84.;
/// The box a thumbnail is fitted into, and its distance from the card's left.
pub const BOX_W: f32 = 96.;
pub const BOX_H: f32 = 72.;
pub const PAD: f32 = 8.;

/// Long side in pixels of the decoded card thumbnail and enlarged picture.
const SMALL_SIDE: u32 = 256;
const LARGE_SIDE: u32 = 800;
/// Memory for card thumbnails; the ones on screen are never thrown away.
const BUDGET: usize = 48 << 20;
/// Enlarged pictures kept for going back and forth.
const LARGE_KEPT: usize = 4;
const MAX_JOBS: usize = 3;
/// How often a thumbnail still in use is compared with its file again.
const RECHECK: Duration = Duration::from_secs(2);
const MAX_FILE: u64 = 64 << 20;

/// The pointer has to rest this long before a picture grows, so sweeping
/// across many thumbnails shows nothing.
pub const DWELL: Duration = Duration::from_millis(90);
const GROW_SECONDS: f32 = 0.16;
const SHRINK_SECONDS: f32 = 0.12;

/// The formats the preview panel decodes.
pub fn supported(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "jpg" | "jpeg" | "png" | "webp" | "gif" | "bmp" | "tiff" | "tif" | "ico"
        )
    })
}

/// Card height at 100% zoom. The layout depends on the name only, never on
/// whether the picture has arrived, so nothing moves while loading.
pub fn card_height(node: &Node, thumbs: bool) -> f32 {
    if node.folder {
        H
    } else if thumbs && supported(&node.path) {
        CARD_H
    } else {
        SHORT_H
    }
}

/// Windows marks files whose content is only in the cloud with these.
fn online_only_attributes(attributes: u32) -> bool {
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    attributes & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}

/// Google Drive's streaming drive does not mark its files, so the whole drive
/// is treated as online only.
#[cfg(windows)]
fn cloud_drive(path: &Path) -> bool {
    use std::{os::windows::ffi::OsStrExt, sync::Mutex};
    use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW;
    static KNOWN: Mutex<Vec<(std::ffi::OsString, bool)>> = Mutex::new(Vec::new());
    let Some(std::path::Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let mut root = prefix.as_os_str().to_owned();
    root.push("\\");
    if let Ok(known) = KNOWN.lock()
        && let Some((_, cloud)) = known.iter().find(|(r, _)| *r == root)
    {
        return *cloud;
    }
    let wide: Vec<u16> = root.encode_wide().chain([0]).collect();
    let mut label = [0u16; 64];
    let ok = unsafe {
        GetVolumeInformationW(
            wide.as_ptr(),
            label.as_mut_ptr(),
            label.len() as u32,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    } != 0;
    let end = label.iter().position(|&c| c == 0).unwrap_or(0);
    let cloud = ok && String::from_utf16_lossy(&label[..end]).starts_with("Google Drive");
    if let Ok(mut known) = KNOWN.lock() {
        known.push((root, cloud));
    }
    cloud
}

fn online_only(path: &Path, meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        online_only_attributes(meta.file_attributes()) || cloud_drive(path)
    }
    #[cfg(not(windows))]
    {
        let _ = (path, meta, online_only_attributes);
        false
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Stamp {
    length: u64,
    modified: Option<SystemTime>,
}

pub enum Outcome {
    /// The file is as it was; keep what is there.
    Unchanged,
    Ready(Stamp, Picture),
    /// Broken, too big or not really a picture: the icon stays until the file changes.
    Failed(Stamp),
    /// Gone, a link or only in the cloud: nothing was read.
    Skipped,
}

/// Runs on a background thread.
pub fn load(path: &Path, known: Option<Stamp>, side: u32) -> Outcome {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return Outcome::Skipped;
    };
    if !meta.is_file() || online_only(path, &meta) {
        return Outcome::Skipped;
    }
    let stamp = Stamp {
        length: meta.len(),
        modified: meta.modified().ok(),
    };
    if known == Some(stamp) {
        return Outcome::Unchanged;
    }
    if stamp.length > MAX_FILE {
        return Outcome::Failed(stamp);
    }
    let Ok(bytes) = std::fs::read(path) else {
        return Outcome::Skipped;
    };
    // A decoder tripping over a damaged file must not take the app down.
    match std::panic::catch_unwind(|| media::decode_scaled(bytes, side)) {
        Ok(Ok(picture)) => Outcome::Ready(stamp, picture),
        _ => Outcome::Failed(stamp),
    }
}

/// A file and which of its two sizes.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Key {
    pub path: PathBuf,
    pub large: bool,
}
impl Key {
    pub fn side(&self) -> u32 {
        if self.large { LARGE_SIDE } else { SMALL_SIDE }
    }
}

#[derive(Default)]
struct Entry {
    picture: Option<Picture>,
    stamp: Option<Stamp>,
    checked: Option<Instant>,
    used: u64,
    busy: bool,
}
impl Entry {
    fn bytes(&self) -> usize {
        self.picture.as_ref().map_or(0, |p| {
            let s = p.size(0);
            (s.width.0 * s.height.0 * 4) as usize
        })
    }
}

/// One picture growing out of, or shrinking back into, its thumbnail.
#[derive(Clone, Debug)]
pub struct Zoom {
    pub path: PathBuf,
    start: Instant,
    from: f32,
    opening: bool,
}
impl Zoom {
    /// 0 is the thumbnail, 1 the full enlarged picture; and whether it is done.
    pub fn level(&self, now: Instant, still: bool) -> (f32, bool) {
        let target = f32::from(self.opening);
        let seconds = if self.opening {
            GROW_SECONDS
        } else {
            SHRINK_SECONDS
        };
        let t = now.saturating_duration_since(self.start).as_secs_f32() / seconds;
        if still || t >= 1. {
            return (target, true);
        }
        let eased = 1. - (1. - t).powi(3);
        (self.from + (target - self.from) * eased, false)
    }
}

#[derive(Default)]
pub struct Cache {
    pub on: bool,
    entries: HashMap<Key, Entry>,
    queue: Vec<Key>,
    running: usize,
    frame: u64,
    /// Bumped when everything is thrown away, so late results are ignored.
    epoch: u64,
    /// Pictures whose video memory has to be released.
    dead: Vec<Picture>,
    /// Where each loaded thumbnail was drawn this frame, in canvas pixels.
    pub shown: HashMap<PathBuf, Bounds<Pixels>>,
    pub hover: Option<PathBuf>,
    pub zooms: Vec<Zoom>,
    pub dwell: Option<Task<()>>,
}
impl Cache {
    pub fn new(on: bool) -> Self {
        Self {
            on,
            ..Self::default()
        }
    }
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        self.queue.clear();
        self.shown.clear();
    }
    /// Says a picture is needed now and hands back what there is.
    pub fn want(&mut self, key: Key, now: Instant) -> Option<Picture> {
        let frame = self.frame;
        let entry = self.entries.entry(key.clone()).or_default();
        entry.used = frame;
        let due = entry
            .checked
            .is_none_or(|at| now.saturating_duration_since(at) >= RECHECK);
        let picture = entry.picture.clone();
        if due && !entry.busy {
            self.queue.push(key);
        }
        picture
    }
    pub fn picture(&self, path: &Path, large: bool) -> Option<Picture> {
        let key = Key {
            path: path.to_owned(),
            large,
        };
        self.entries.get(&key)?.picture.clone()
    }
    /// Jobs to start now, pictures never seen before first.
    pub fn take_jobs(&mut self) -> Vec<(Key, Option<Stamp>, u64)> {
        let mut jobs = vec![];
        while self.running < MAX_JOBS && !self.queue.is_empty() {
            let at = self
                .queue
                .iter()
                .position(|k| self.entries.get(k).is_some_and(|e| e.checked.is_none()))
                .unwrap_or(0);
            let key = self.queue.remove(at);
            let Some(entry) = self.entries.get_mut(&key) else {
                continue;
            };
            if entry.busy {
                continue;
            }
            entry.busy = true;
            self.running += 1;
            jobs.push((key, entry.stamp, self.epoch));
        }
        jobs
    }
    /// Takes a finished job. Returns whether the map looks different now.
    pub fn finish(&mut self, key: &Key, epoch: u64, outcome: Outcome, now: Instant) -> bool {
        if epoch != self.epoch {
            return false;
        }
        self.running -= 1;
        let Some(entry) = self.entries.get_mut(key) else {
            return false;
        };
        entry.busy = false;
        entry.checked = Some(now);
        let (picture, stamp) = match outcome {
            Outcome::Unchanged => return false,
            Outcome::Ready(stamp, picture) => (Some(picture), Some(stamp)),
            Outcome::Failed(stamp) => (None, Some(stamp)),
            Outcome::Skipped => (None, None),
        };
        let changed = picture.is_some() || entry.picture.is_some();
        self.dead
            .extend(std::mem::replace(&mut entry.picture, picture));
        entry.stamp = stamp;
        changed
    }
    /// Forgets the least recently seen pictures beyond the memory limit.
    pub fn trim(&mut self) {
        self.trim_to(BUDGET, LARGE_KEPT);
    }
    fn trim_to(&mut self, budget: usize, large_kept: usize) {
        let mut idle: Vec<(u64, Key, usize)> = self
            .entries
            .iter()
            .filter(|(_, e)| e.used != self.frame && !e.busy)
            .map(|(k, e)| (e.used, k.clone(), e.bytes()))
            .collect();
        // Newest first: what no longer fits is at the end.
        idle.sort_by_key(|(used, ..)| std::cmp::Reverse(*used));
        let mut total: usize = self
            .entries
            .iter()
            .filter(|(k, e)| !k.large && (e.used == self.frame || e.busy))
            .map(|(_, e)| e.bytes())
            .sum();
        let mut large = 0;
        for (_, key, bytes) in idle {
            let keep = if key.large {
                large += 1;
                large <= large_kept
            } else {
                total += bytes;
                total <= budget
            };
            if !keep && let Some(entry) = self.entries.remove(&key) {
                self.dead.extend(entry.picture);
            }
        }
    }
    /// The files may have changed: compare them all again when next seen.
    pub fn stale(&mut self) {
        for entry in self.entries.values_mut() {
            entry.checked = None;
        }
    }
    pub fn clear(&mut self) {
        self.epoch += 1;
        self.running = 0;
        self.queue.clear();
        self.shown.clear();
        self.dead
            .extend(self.entries.drain().filter_map(|(_, e)| e.picture));
        self.dismiss();
    }
    pub fn take_dead(&mut self) -> Vec<Picture> {
        std::mem::take(&mut self.dead)
    }
    /// Removes the enlarged picture at once, for clicks, scrolls and menus.
    pub fn dismiss(&mut self) {
        self.hover = None;
        self.dwell = None;
        self.zooms.clear();
    }
    /// The dwell time passed with the pointer still on `path`.
    pub fn open(&mut self, path: &Path, now: Instant) {
        if self.hover.as_deref() != Some(path) {
            return;
        }
        let from = self
            .zooms
            .iter()
            .find(|z| z.path == path)
            .map_or(0., |z| z.level(now, false).0);
        self.zooms.retain(|z| z.path != path);
        self.zooms.push(Zoom {
            path: path.to_owned(),
            start: now,
            from,
            opening: true,
        });
    }
    /// The pointer left `path`: shrink it back.
    pub fn leave(&mut self, path: &Path, now: Instant) {
        if self.hover.as_deref() == Some(path) {
            self.hover = None;
            self.dwell = None;
        }
        for z in &mut self.zooms {
            if z.path == path && z.opening {
                z.from = z.level(now, false).0;
                z.start = now;
                z.opening = false;
            }
        }
    }
    /// Drops pictures that have shrunk away or whose card is gone. Returns
    /// whether something is still moving.
    pub fn settle(&mut self, now: Instant, still: bool) -> bool {
        let shown = &self.shown;
        self.zooms
            .retain(|z| shown.contains_key(&z.path) && (z.opening || !z.level(now, still).1));
        self.zooms.iter().any(|z| !z.level(now, still).1)
    }
}

/// Where the thumbnail of a picture of size `natural` sits on a card whose
/// top-left corner is `card`.
pub fn thumbnail_bounds(card: Point<Pixels>, zoom: f32, natural: (f32, f32)) -> Bounds<Pixels> {
    let (w, h) = fit(natural, (BOX_W, BOX_H));
    Bounds::new(
        card + point(
            px((PAD + (BOX_W - w) / 2.) * zoom),
            px(((CARD_H - h) / 2.) * zoom),
        ),
        size(px(w * zoom), px(h * zoom)),
    )
}

/// The largest size with the shape of `natural` that fits in `room`.
fn fit(natural: (f32, f32), room: (f32, f32)) -> (f32, f32) {
    let (w, h) = (natural.0.max(1.), natural.1.max(1.));
    let k = (room.0 / w).min(room.1 / h);
    // Very long strips stay visible.
    ((w * k).max(2.), (h * k).max(2.))
}

/// Margin of the enlarged frame and the height of the name under it.
pub const FRAME: f32 = 6.;
pub const CAPTION: f32 = 24.;
const CAPTION_WIDTH: f32 = 200.;

/// The frame of the enlarged picture: centred on the thumbnail, then moved
/// until it is inside the canvas, below the toolbar when there is room.
pub fn enlarged(
    thumb: Bounds<Pixels>,
    natural: (f32, f32),
    canvas: Size<Pixels>,
) -> Bounds<Pixels> {
    let (cw, ch) = (f32::from(canvas.width), f32::from(canvas.height));
    let tw = f32::from(thumb.size.width);
    let th = f32::from(thumb.size.height);
    // Clearly larger than the thumbnail at any zoom; small images are not
    // blown up further than that needs.
    let side = natural.0.max(natural.1).min(400.).max(tw.max(th) * 2.5);
    let room = (
        (cw - 16. - 2. * FRAME).clamp(1., side),
        (ch - 16. - 2. * FRAME - CAPTION).clamp(1., side),
    );
    let (w, h) = fit(natural, room);
    let width = (w + 2. * FRAME).max(CAPTION_WIDTH.min(cw - 16.));
    let height = h + 2. * FRAME + CAPTION;
    let place = |centre: f32, length: f32, extent: f32, top: f32| {
        let low = if length + top + 8. <= extent { top } else { 8. };
        (centre - length / 2.).clamp(low, (extent - length - 8.).max(low))
    };
    let x = place(f32::from(thumb.center().x), width, cw, 8.);
    let y = place(f32::from(thumb.center().y), height, ch, 64.);
    Bounds::new(point(px(x), px(y)), size(px(width), px(height)))
}

/// Part of the way from the thumbnail to the enlarged frame.
pub fn between(a: Bounds<Pixels>, b: Bounds<Pixels>, t: f32) -> Bounds<Pixels> {
    let mix = |a: Pixels, b: Pixels| a + (b - a) * t;
    Bounds::new(
        point(mix(a.origin.x, b.origin.x), mix(a.origin.y, b.origin.y)),
        size(
            mix(a.size.width, b.size.width),
            mix(a.size.height, b.size.height),
        ),
    )
}

fn natural(picture: &Picture) -> (f32, f32) {
    let s = picture.size(0);
    (s.width.0 as f32, s.height.0 as f32)
}

impl Manager {
    /// Once a frame, before the map is built: asks for the pictures on and
    /// near the screen, checks the hover and releases old textures.
    pub fn thumbs_frame(
        &mut self,
        geometry: Option<&(Vec<Card>, Pixels)>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for picture in self.thumbs.take_dead() {
            let _ = w.drop_image(picture);
        }
        if !self.thumbs.on {
            return;
        }
        self.thumbs.begin_frame();
        let now = Instant::now();
        if let Some((cards, pivot)) = geometry {
            let z = self.zoom;
            let canvas = size(self.map_width(w), map_height(w));
            let origin = self.map_origin(*pivot, w);
            let near = Bounds::new(point(px(0.), px(0.)), canvas).dilate(px(240.));
            let mut wanted: Vec<(f32, PathBuf, Point<Pixels>)> = cards
                .iter()
                .filter(|c| c.text.is_none() && c.height == CARD_H)
                .filter_map(|c| {
                    let at =
                        origin + point(px(c.x * STRIDE * z), px((c.y + (H - c.height) / 2.) * z));
                    let card = Bounds::new(at, size(px(W * z), px(c.height * z)));
                    if !near.intersects(&card) {
                        return None;
                    }
                    let away = (card.center() - point(canvas.width / 2., canvas.height / 2.))
                        .magnitude() as f32;
                    Some((away, self.root.get(&c.index).path.clone(), at))
                })
                .collect();
            // The middle of the view loads first.
            wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, path, at) in wanted {
                let key = Key {
                    path: path.clone(),
                    large: false,
                };
                if let Some(picture) = self.thumbs.want(key, now) {
                    let bounds = thumbnail_bounds(at, z, natural(&picture));
                    self.thumbs.shown.insert(path, bounds);
                }
            }
            // The pointer may have been left behind by a scroll or a new layout.
            if let Some(path) = self.thumbs.hover.clone() {
                let pointer = w.mouse_position() - point(px(SIDE + INSET + 1.), px(INSET + 1.));
                if self
                    .thumbs
                    .shown
                    .get(&path)
                    .is_none_or(|b| !b.dilate(px(3.)).contains(&pointer))
                {
                    self.thumbs.leave(&path, now);
                }
            }
        }
        if self.menu.is_some()
            || self.search.is_some()
            || self.editing.is_some()
            || self.drag.is_some() && cx.has_active_drag()
            || self.sorting.active.is_some()
        {
            self.thumbs.dismiss();
        }
        // A larger decode only for what is being enlarged.
        for path in self
            .thumbs
            .zooms
            .iter()
            .map(|z| z.path.clone())
            .collect::<Vec<_>>()
        {
            self.thumbs.want(Key { path, large: true }, now);
        }
        if self.thumbs.settle(now, cx.reduce_motion()) {
            w.request_animation_frame();
        }
        self.thumbs.trim();
        self.pump_thumbs(cx);
    }

    fn pump_thumbs(&mut self, cx: &mut Context<Self>) {
        for (key, known, epoch) in self.thumbs.take_jobs() {
            let (path, side) = (key.path.clone(), key.side());
            let job = cx.background_spawn(async move { load(&path, known, side) });
            cx.spawn(async move |this, cx| {
                let outcome = job.await;
                let _ = this.update(cx, |this, cx| {
                    if this.thumbs.finish(&key, epoch, outcome, Instant::now()) {
                        cx.notify();
                    }
                    this.pump_thumbs(cx);
                });
            })
            .detach();
        }
    }

    pub fn hover_thumb(&mut self, path: &Path, inside: bool, cx: &mut Context<Self>) {
        let now = Instant::now();
        if !inside {
            self.thumbs.leave(path, now);
        } else if self.thumbs.hover.as_deref() != Some(path) {
            self.thumbs.hover = Some(path.to_owned());
            let path = path.to_owned();
            self.thumbs.dwell = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(DWELL).await;
                let _ = this.update(cx, |this, cx| {
                    this.thumbs.open(&path, Instant::now());
                    cx.notify();
                });
            }));
        }
        cx.notify();
    }

    /// The thumbnail area of an image card: icon until the picture is ready.
    pub fn thumb_box(
        &self,
        key: &[usize],
        path: &Path,
        icon: Svg,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let z = self.zoom;
        let frame = div()
            .w(px(BOX_W * z))
            .h(px(BOX_H * z))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center();
        let Some(picture) = self.thumbs.picture(path, false) else {
            return frame.child(icon);
        };
        let (w, h) = fit(natural(&picture), (BOX_W, BOX_H));
        let mut id = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(path, &mut id);
        let key = key.to_vec();
        let hovered = path.to_owned();
        frame.child(
            div()
                .id(("thumb", std::hash::Hasher::finish(&id)))
                .w(px(w * z))
                .h(px(h * z))
                .cursor_pointer()
                .on_hover(cx.listener(move |this, inside: &bool, _, cx| {
                    this.hover_thumb(&hovered, *inside, cx);
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.message.clear();
                    this.thumbs.dismiss();
                    this.selected = key.clone();
                    let path = &this.root.get(&key).path;
                    let open = this.preview.as_ref().is_some_and(|p| &p.path == path)
                        && this.slide.as_ref().is_none_or(|s| s.opening);
                    if !open {
                        this.show(cx);
                    }
                    cx.notify();
                }))
                .child(
                    img(picture)
                        .size_full()
                        .rounded(px(5. * z))
                        .object_fit(ObjectFit::Contain),
                ),
        )
    }

    /// The enlarged pictures, painted over the map. They take no clicks or
    /// hovers, so the pointer keeps talking to the thumbnail underneath.
    pub fn thumb_overlays(&self, canvas: Size<Pixels>, still: bool) -> Vec<Div> {
        let p = reader::palette(self.dark);
        let now = Instant::now();
        self.thumbs
            .zooms
            .iter()
            .filter_map(|zoom| {
                let thumb = *self.thumbs.shown.get(&zoom.path)?;
                let small = self.thumbs.picture(&zoom.path, false)?;
                let picture = self.thumbs.picture(&zoom.path, true).unwrap_or(small);
                let (level, _) = zoom.level(now, still);
                let full = enlarged(thumb, natural(&picture), canvas);
                let at = between(thumb, full, level);
                let caption = zoom
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                Some(
                    div()
                        .absolute()
                        .left(at.origin.x)
                        .top(at.origin.y)
                        .w(at.size.width)
                        .h(at.size.height)
                        .p(px(FRAME * level))
                        .rounded(px(5. + 7. * level))
                        .bg(rgb(p.surface))
                        .border_1()
                        .border_color(rgb(p.line))
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .child(
                            div().flex_1().min_h_0().w_full().child(
                                img(picture)
                                    .size_full()
                                    .rounded(px(5.))
                                    .object_fit(ObjectFit::Contain),
                            ),
                        )
                        .child(
                            div()
                                .h(px(CAPTION * level))
                                .flex_shrink_0()
                                .w_full()
                                .overflow_hidden()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(13.))
                                .text_color(rgb(p.ink))
                                .opacity(level)
                                .child(div().min_w_0().truncate().child(caption)),
                        ),
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(path: &str, folder: bool) -> Node {
        Node {
            path: path.into(),
            folder,
            ..Node::unloaded()
        }
    }
    fn key(name: &str) -> Key {
        Key {
            path: name.into(),
            large: false,
        }
    }
    fn picture(w: u32, h: u32) -> Picture {
        std::sync::Arc::new(RenderImage::new([image::Frame::new(
            image::RgbaImage::new(w, h),
        )]))
    }
    fn stamp(length: u64) -> Stamp {
        Stamp {
            length,
            modified: None,
        }
    }
    fn png(path: &Path, w: u32, h: u32) {
        image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255]))
            .save(path)
            .unwrap();
    }

    #[::core::prelude::v1::test]
    fn only_images_grow_and_only_when_switched_on() {
        for name in [
            "a.PNG", "a.jpg", "a.jpeg", "a.webp", "a.gif", "a.bmp", "a.tif", "a.ico",
        ] {
            assert_eq!(card_height(&node(name, false), true), CARD_H, "{name}");
            assert_eq!(card_height(&node(name, false), false), SHORT_H);
        }
        for name in ["a.svg", "a.heic", "a.txt", "png"] {
            assert_eq!(card_height(&node(name, false), true), SHORT_H, "{name}");
        }
        assert_eq!(card_height(&node("folder.png", true), true), H);
    }

    #[::core::prelude::v1::test]
    fn cloud_placeholders_are_recognised() {
        assert!(!online_only_attributes(0x20));
        assert!(!online_only_attributes(0x8_0000), "pinned files are local");
        for bit in [0x1000, 0x4_0000, 0x40_0000] {
            assert!(online_only_attributes(0x20 | bit));
        }
    }

    #[::core::prelude::v1::test]
    fn loading_scales_down_keeps_shape_and_follows_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wide.png");
        png(&path, 900, 300);
        let Outcome::Ready(first, pic) = load(&path, None, SMALL_SIDE) else {
            panic!("not decoded")
        };
        assert_eq!(natural(&pic), (256., 85.));
        assert_eq!(&pic.as_bytes(0).unwrap()[..4], &[30, 20, 10, 255]);
        assert!(matches!(
            load(&path, Some(first), SMALL_SIDE),
            Outcome::Unchanged
        ));
        png(&path, 40, 80);
        let Outcome::Ready(second, pic) = load(&path, Some(first), SMALL_SIDE) else {
            panic!("change not noticed")
        };
        assert_ne!(first, second);
        assert_eq!(natural(&pic), (40., 80.), "small pictures are not enlarged");
        std::fs::write(&path, b"not a picture").unwrap();
        let Outcome::Failed(bad) = load(&path, Some(second), SMALL_SIDE) else {
            panic!("broken file accepted")
        };
        assert!(matches!(
            load(&path, Some(bad), SMALL_SIDE),
            Outcome::Unchanged
        ));
        assert!(matches!(
            load(&dir.path().join("gone.png"), None, SMALL_SIDE),
            Outcome::Skipped
        ));
        // A header claiming a gigantic picture is refused before decoding.
        let huge = dir.path().join("huge.bmp");
        let mut header = b"BM".to_vec();
        header.extend([0; 4 + 4]);
        header.extend(54u32.to_le_bytes());
        header.extend(40u32.to_le_bytes());
        header.extend(60_000i32.to_le_bytes());
        header.extend(60_000i32.to_le_bytes());
        header.extend([1, 0, 24, 0]);
        header.extend([0; 24]);
        std::fs::write(&huge, header).unwrap();
        assert!(matches!(load(&huge, None, SMALL_SIDE), Outcome::Failed(_)));
    }

    #[::core::prelude::v1::test]
    fn work_is_limited_and_failures_are_not_retried() {
        let mut cache = Cache::new(true);
        let now = Instant::now();
        cache.begin_frame();
        for i in 0..10 {
            assert!(cache.want(key(&i.to_string()), now).is_none());
        }
        let jobs = cache.take_jobs();
        assert_eq!(jobs.len(), MAX_JOBS);
        assert!(cache.take_jobs().is_empty());
        let (first, _, epoch) = jobs[0].clone();
        assert!(!cache.finish(&first, epoch, Outcome::Failed(stamp(1)), now));
        assert_eq!(cache.take_jobs().len(), 1);
        // Still in view a moment later: not asked again.
        cache.begin_frame();
        cache.want(first.clone(), now + Duration::from_millis(500));
        assert!(cache.queue.is_empty());
        // Later the file is compared again, carrying what is known about it.
        cache.begin_frame();
        cache.want(first.clone(), now + RECHECK);
        assert_eq!(cache.queue, std::slice::from_ref(&first));
        assert_eq!(cache.entries[&first].stamp, Some(stamp(1)));
        // Leaving a view drops what was queued for it.
        cache.begin_frame();
        assert!(cache.queue.is_empty());
    }

    #[::core::prelude::v1::test]
    fn memory_is_capped_but_what_is_on_screen_stays() {
        let mut cache = Cache::new(true);
        let now = Instant::now();
        let bytes = 10 * 10 * 4;
        let add = |cache: &mut Cache, name: &str| {
            cache.begin_frame();
            cache.want(key(name), now);
            let (k, _, epoch) = cache.take_jobs().remove(0);
            assert!(cache.finish(&k, epoch, Outcome::Ready(stamp(1), picture(10, 10)), now));
        };
        for name in ["a", "b", "c", "d"] {
            add(&mut cache, name);
        }
        // "d" is on screen; the budget holds it and one more.
        cache.trim_to(2 * bytes, 0);
        let mut left: Vec<_> = cache.entries.keys().map(|k| k.path.clone()).collect();
        left.sort();
        assert_eq!(left, [PathBuf::from("c"), PathBuf::from("d")]);
        assert_eq!(cache.take_dead().len(), 2);
        // Everything on screen survives even a zero budget.
        cache.begin_frame();
        cache.want(key("c"), now);
        cache.want(key("d"), now);
        cache.trim_to(0, 0);
        assert_eq!(cache.entries.len(), 2);
        let epoch = cache.epoch;
        cache.clear();
        assert_eq!(cache.take_dead().len(), 2);
        assert!(
            !cache.finish(&key("c"), epoch, Outcome::Skipped, now),
            "late results are ignored"
        );
    }

    #[::core::prelude::v1::test]
    fn enlarged_pictures_stay_inside_and_are_clearly_larger() {
        let canvas = size(px(900.), px(700.));
        for zoom in [0.5, 1., 2.] {
            for natural in [(256., 170.), (170., 256.), (256., 8.), (32., 32.)] {
                for at in [(-50., -20.), (400., 300.), (880., 690.), (0., 690.)] {
                    let thumb = thumbnail_bounds(point(px(at.0), px(at.1)), zoom, natural);
                    let big = enlarged(thumb, natural, canvas);
                    assert!(big.left() >= px(0.) && big.top() >= px(0.), "{big:?}");
                    assert!(big.right() <= canvas.width && big.bottom() <= canvas.height);
                    assert!(
                        big.size.width.max(big.size.height)
                            > thumb.size.width.max(thumb.size.height) * 1.6,
                        "{zoom} {natural:?}"
                    );
                    assert_eq!(between(thumb, big, 0.), thumb);
                    assert_eq!(between(thumb, big, 1.), big);
                }
            }
        }
        // A tiny canvas still contains it.
        let tiny = size(px(200.), px(150.));
        let thumb = thumbnail_bounds(point(px(0.), px(0.)), 2., (200., 100.));
        let big = enlarged(thumb, (200., 100.), tiny);
        assert!(big.right() <= tiny.width && big.bottom() <= tiny.height);
    }

    #[::core::prelude::v1::test]
    fn thumbnails_keep_their_shape_inside_the_card() {
        for natural in [(400., 100.), (100., 400.), (64., 64.)] {
            let b = thumbnail_bounds(Point::default(), 1., natural);
            let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
            assert!((w / h - natural.0 / natural.1).abs() < 0.01);
            assert!(w <= BOX_W && h <= BOX_H && f32::from(b.bottom()) <= CARD_H);
        }
    }

    #[::core::prelude::v1::test]
    fn sweeping_past_opens_nothing_and_leaving_shrinks_smoothly() {
        let mut cache = Cache::new(true);
        let t = Instant::now();
        let (a, b) = (Path::new("a"), Path::new("b"));
        for path in [a, b] {
            cache.shown.insert(
                path.into(),
                Bounds::new(Point::default(), size(px(1.), px(1.))),
            );
        }
        // The pointer has moved on before the dwell time ran out.
        cache.hover = Some(a.into());
        cache.leave(a, t);
        cache.hover = Some(b.into());
        cache.open(a, t);
        assert!(cache.zooms.is_empty());
        cache.open(b, t);
        assert_eq!(cache.zooms[0].level(t, false), (0., false));
        assert!(cache.settle(t, false));
        let half = t + Duration::from_millis(60);
        let (mid, _) = cache.zooms[0].level(half, false);
        assert!(mid > 0.2 && mid < 1.);
        cache.leave(b, half);
        assert!((cache.zooms[0].level(half, false).0 - mid).abs() < 0.001);
        assert!(cache.settle(half, false));
        assert!(!cache.settle(half + Duration::from_secs(1), false));
        assert!(cache.zooms.is_empty());
        // Reduced motion: full size at once, gone at once.
        cache.hover = Some(b.into());
        cache.open(b, t);
        assert_eq!(cache.zooms[0].level(t, true), (1., true));
        assert!(!cache.settle(t, true));
        cache.leave(b, t);
        cache.settle(t, true);
        assert!(cache.zooms.is_empty());
    }

    #[::core::prelude::v1::test]
    fn cards_never_overlap_with_thumbnails_in_any_direction() {
        let mut root = node("/", true);
        for count in [3, 12, 40, 400] {
            root.page_size = usize::MAX;
            root.children = Some(
                (0..count)
                    .map(|i| {
                        let mut n =
                            node(&format!("{i}.{}", ["png", "txt", "jpg"][i % 3]), i % 7 == 0);
                        if i % 7 == 0 {
                            n.children = Some(
                                (0..5)
                                    .map(|j| node(&format!("{i}-{j}.jpg"), false))
                                    .collect(),
                            );
                        }
                        n
                    })
                    .collect(),
            );
            for direction in [Direction::Left, Direction::Right, Direction::Around] {
                let (cards, _) = direction.preview(&root, px(500.), None, &[], true);
                assert!(cards.iter().any(|c| c.height == CARD_H));
                for (i, a) in cards.iter().enumerate() {
                    for b in &cards[..i] {
                        assert!(
                            (a.x - b.x).abs() * STRIDE >= W - 0.01
                                || (a.y - b.y).abs() >= (a.height + b.height) / 2. + 11.9,
                            "{count}: {:?} and {:?} overlap",
                            a.index,
                            b.index
                        );
                    }
                }
            }
        }
    }
}
