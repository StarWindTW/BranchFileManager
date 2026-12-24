//! A water ripple on one card: soft rings spread out from its centre and
//! fade. It is plain, non-interactive divs, so it never takes a click, and it
//! only asks for frames while it plays.
use super::*;

/// How long the whole ripple lasts.
pub const SECONDS: f32 = 2.5;
/// With reduced motion a single still ring stays this long, without frames.
pub const STILL_SECONDS: f32 = 1.5;
const RINGS: usize = 3;
const DELAY: f32 = 0.38;
const LIFE: f32 = 1.55;

/// One ring at one moment: how far out it is (0..1) and how visible (0..1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ring {
    pub spread: f32,
    pub alpha: f32,
}

/// The rings alive `t` seconds after the ripple started.
pub fn rings(t: f32) -> Vec<Ring> {
    (0..RINGS)
        .filter_map(|i| {
            let u = (t - i as f32 * DELAY) / LIFE;
            if !(0. ..1.).contains(&u) {
                return None;
            }
            let spread = 1. - (1. - u).powi(3);
            let fade_in = (u / 0.08).min(1.);
            let alpha = fade_in * (1. - u).powf(1.6) * (1. - i as f32 * 0.18);
            Some(Ring { spread, alpha })
        })
        .collect()
}

pub fn over(t: f32, reduce_motion: bool) -> bool {
    t >= if reduce_motion {
        STILL_SECONDS
    } else {
        SECONDS
    }
}

fn argb(rgb: u32, alpha: f32) -> Rgba {
    rgba(rgb << 8 | (alpha.clamp(0., 1.) * 255.).round() as u32)
}

/// The ripple centred on a card whose top-left is `at` and size `card`
/// (both already scaled by the zoom).
pub fn view(
    at: Point<Pixels>,
    card: Size<Pixels>,
    zoom: f32,
    accent: u32,
    tint: u32,
    elapsed: f32,
    reduce_motion: bool,
) -> impl IntoElement {
    let centre = at + point(card.width / 2., card.height / 2.);
    let inner = f32::from(card.height) / 2.;
    let outer = (W / 2. + 120.) * zoom;
    let circle = |radius: f32, line: Pixels, color: Rgba| {
        let r = px(radius.max(1.));
        div()
            .absolute()
            .left(centre.x - r)
            .top(centre.y - r)
            .size(r * 2.)
            .rounded_full()
            .border(line)
            .border_color(color)
    };
    let mut layer = div().absolute().size_full();
    if reduce_motion {
        // One steady ring just outside the card.
        let fade = 1. - ((elapsed - 1.1) / 0.4).clamp(0., 1.);
        let gap = 5. * zoom;
        layer = layer.child(
            div()
                .absolute()
                .left(at.x - px(gap))
                .top(at.y - px(gap))
                .w(card.width + px(gap * 2.))
                .h(card.height + px(gap * 2.))
                .rounded(px(RADIUS * zoom + gap))
                .border(px(3.))
                .border_color(argb(accent, 0.9 * fade)),
        );
        return layer;
    }
    if elapsed < 0.7 {
        // A soft glow where the drop lands.
        let glow = 1. - elapsed / 0.7;
        let r = inner * (1.1 + 0.9 * (1. - glow));
        layer = layer.child(circle(r, px(0.), argb(tint, 0.0)).bg(argb(tint, 0.34 * glow * glow)));
    }
    for ring in rings(elapsed) {
        let radius = inner + (outer - inner) * ring.spread;
        // A wide faint band under a thin bright line reads as soft water.
        layer = layer
            .child(circle(
                radius,
                px(9. * zoom.max(0.6)),
                argb(tint, 0.2 * ring.alpha),
            ))
            .child(circle(radius, px(2.5), argb(accent, 0.9 * ring.alpha)));
    }
    layer
}

#[::core::prelude::v1::test]
fn rings_spread_out_and_fade_one_after_another() {
    assert!(rings(-1.).is_empty());
    let first = rings(0.4);
    assert_eq!(first.len(), 2);
    assert!(first[0].spread > first[1].spread);
    let (early, late) = (rings(0.2)[0], rings(1.2)[0]);
    assert!(late.spread > early.spread);
    assert!(late.alpha < rings(0.3)[0].alpha);
    for t in (0..260).map(|i| i as f32 / 100.) {
        for r in rings(t) {
            assert!(
                (0. ..=1.).contains(&r.spread) && (0. ..=1.).contains(&r.alpha),
                "{t} {r:?}"
            );
        }
    }
    assert!(rings(SECONDS).is_empty(), "everything has faded by the end");
    assert!(DELAY * (RINGS - 1) as f32 + LIFE <= SECONDS);
}

#[::core::prelude::v1::test]
fn reduced_motion_ends_sooner_and_without_frames() {
    assert!(!over(1.4, true) && over(1.6, true));
    assert!(!over(1.6, false) && over(2.6, false));
}
