//! Colour presets for the branches of the map.
//!
//! A preset only decides the accent (border, links, ripple) and tint (card
//! fill) of every branch. Text, canvas and chrome colours stay with the light
//! and dark palettes in `reader`, and a colour picked by hand on a label still
//! wins over the preset.
use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum Scheme {
    Rainbow,
    #[default]
    Classic,
    Ocean,
    Sunset,
    Forest,
    Sakura,
}

/// Where a card sits, which is all a preset needs to choose its colours.
#[derive(Clone, Copy, Debug)]
pub struct Spot {
    /// Index among the items of the first level, `None` for the root.
    pub branch: Option<usize>,
    /// How far around the circle (0..1, clockwise from the top) the card is.
    pub turn: f32,
}

type Pair = (u32, u32);
const CLASSIC: [Pair; 5] = [
    (0x649edb, 0x72b7ff),
    (0x50b3a0, 0x52d4ac),
    (0xe79759, 0xffab53),
    (0x9484db, 0xa48aff),
    (0xdc769c, 0xff88ac),
];
const OCEAN: [Pair; 6] = [
    (0x2e86c1, 0x6cb4ee),
    (0x17a2b8, 0x56d3e0),
    (0x3b6fd4, 0x7ea1f5),
    (0x1fa88f, 0x5ad6b8),
    (0x5b8def, 0x8fb2ff),
    (0x2b9ec9, 0x66c7ec),
];
const SUNSET: [Pair; 6] = [
    (0xe4572e, 0xff8a65),
    (0xe9972f, 0xffc470),
    (0xd1495b, 0xf06d86),
    (0xe0a526, 0xffd166),
    (0xb5446e, 0xd96a97),
    (0xf17f42, 0xff9f68),
];
const FOREST: [Pair; 6] = [
    (0x2f855a, 0x5fc08a),
    (0x6b8e23, 0xa3c957),
    (0x4d908e, 0x6fc6c3),
    (0x8a7a3c, 0xc8b25c),
    (0x3f7d4e, 0x66b87a),
    (0x7aa95c, 0xa9d58a),
];
const SAKURA: [Pair; 6] = [
    (0xd1527c, 0xf28cb1),
    (0xb46bd0, 0xd09aea),
    (0xe27d9b, 0xf5a3b9),
    (0x9d7be0, 0xb9a0f2),
    (0xcc6f9e, 0xee94bd),
    (0xe08a9c, 0xf6adb6),
];

/// Colour for hue `h` in degrees. Saturation and lightness are tuned per use.
fn hsl(h: f32, s: f32, l: f32) -> u32 {
    let h = h.rem_euclid(360.) / 60.;
    let c = (1. - (2. * l - 1.).abs()) * s;
    let x = c * (1. - (h % 2. - 1.).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.),
        1 => (x, c, 0.),
        2 => (0., c, x),
        3 => (0., x, c),
        4 => (x, 0., c),
        _ => (c, 0., x),
    };
    let m = l - c / 2.;
    let byte = |v: f32| ((v + m) * 255.).round().clamp(0., 255.) as u32;
    byte(r) << 16 | byte(g) << 8 | byte(b)
}

impl Scheme {
    pub const ALL: [Scheme; 6] = [
        Self::Rainbow,
        Self::Classic,
        Self::Ocean,
        Self::Sunset,
        Self::Forest,
        Self::Sakura,
    ];
    /// Stable English name, for tools that talk to the app.
    pub fn id(self) -> &'static str {
        match self {
            Self::Rainbow => "rainbow",
            Self::Classic => "classic",
            Self::Ocean => "ocean",
            Self::Sunset => "sunset",
            Self::Forest => "forest",
            Self::Sakura => "sakura",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Rainbow => "彩虹",
            Self::Classic => "經典",
            Self::Ocean => "海洋",
            Self::Sunset => "夕陽",
            Self::Forest => "森林",
            Self::Sakura => "櫻花",
        }
    }
    pub fn blurb(self) -> &'static str {
        match self {
            Self::Rainbow => "色相隨圓周轉一圈",
            Self::Classic => "原本的五色柔和配色",
            Self::Ocean => "深淺藍與湖水綠",
            Self::Sunset => "橘紅到金黃的暖色",
            Self::Forest => "苔綠、橄欖與松針",
            Self::Sakura => "粉紅與薰衣草紫",
        }
    }
    fn palette(self) -> &'static [Pair] {
        match self {
            Self::Rainbow | Self::Classic => &CLASSIC,
            Self::Ocean => &OCEAN,
            Self::Sunset => &SUNSET,
            Self::Forest => &FOREST,
            Self::Sakura => &SAKURA,
        }
    }
    /// Accent and tint of a card. The root keeps the interface blue.
    pub fn pick(self, spot: Spot, dark: bool) -> Pair {
        let Some(branch) = spot.branch else {
            return (ACCENT, 0x3986ff);
        };
        if self == Self::Rainbow {
            let hue = spot.turn.rem_euclid(1.) * 360.;
            return if dark {
                (hsl(hue, 0.8, 0.64), hsl(hue, 0.7, 0.3))
            } else {
                (hsl(hue, 0.58, 0.5), hsl(hue, 0.85, 0.74))
            };
        }
        let colors = self.palette();
        let (accent, tint) = colors[branch % colors.len()];
        // Bright tints would wash out the light text of the dark canvas.
        if dark && self != Self::Classic {
            return (accent, blend(tint, 0, 170));
        }
        (accent, tint)
    }
    /// Tint of six branches, to tell presets apart in tests.
    #[cfg(test)]
    pub fn swatches(self, dark: bool) -> [u32; 6] {
        std::array::from_fn(|i| {
            self.pick(
                Spot {
                    branch: Some(i),
                    turn: i as f32 / 6.,
                },
                dark,
            )
            .1
        })
    }
}

/// Colour of the small second line on a card (item count, modified time).
pub fn subtle(dark: bool) -> u32 {
    if dark { 0xdbe6f1 } else { 0x334158 }
}

#[cfg(test)]
pub fn contrast(a: u32, b: u32) -> f32 {
    let luminance = |c: u32| {
        let channel = |v: u32| {
            let v = (v & 255) as f32 / 255.;
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(c >> 16) + 0.7152 * channel(c >> 8) + 0.0722 * channel(c)
    };
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}
/// The colour a translucent `over` colour with `alpha` (0..255) ends up as.
pub fn blend(over: u32, under: u32, alpha: u32) -> u32 {
    let mix = |shift: u32| {
        let (o, u) = ((over >> shift) & 255, (under >> shift) & 255);
        (o * alpha + u * (255 - alpha)) / 255
    };
    mix(16) << 16 | mix(8) << 8 | mix(0)
}

#[::core::prelude::v1::test]
fn there_are_exactly_six_distinct_presets_with_a_rainbow() {
    assert_eq!(Scheme::ALL.len(), 6);
    assert_eq!(Scheme::ALL[0], Scheme::Rainbow);
    for (i, a) in Scheme::ALL.iter().enumerate() {
        for b in &Scheme::ALL[i + 1..] {
            assert_ne!(a.name(), b.name());
            assert_ne!(a.swatches(false), b.swatches(false));
        }
    }
    // The rainbow walks through the whole colour wheel.
    let hues: Vec<_> = (0..12)
        .map(|i| {
            Scheme::Rainbow
                .pick(
                    Spot {
                        branch: Some(i),
                        turn: i as f32 / 12.,
                    },
                    false,
                )
                .1
        })
        .collect();
    let reds = hues.iter().map(|c| c >> 16 & 255).max().unwrap();
    let greens = hues.iter().map(|c| c >> 8 & 255).max().unwrap();
    let blues = hues.iter().map(|c| c & 255).max().unwrap();
    assert!(reds > 200 && greens > 200 && blues > 200);
    let mut sorted = hues.clone();
    sorted.dedup();
    assert_eq!(sorted.len(), 12);
}

#[::core::prelude::v1::test]
fn card_text_stays_readable_on_every_preset_in_both_modes() {
    for dark in [false, true] {
        let pal = reader::palette(dark);
        // Resting tint, then the stronger hover tint of a label.
        let alphas: [u32; 2] = [0x5c, if dark { 0x73 } else { 0x88 }];
        for scheme in Scheme::ALL {
            for branch in 0..12 {
                let spot = Spot {
                    branch: Some(branch),
                    turn: branch as f32 / 12.,
                };
                let (accent, tint) = scheme.pick(spot, dark);
                for alpha in alphas {
                    let fill = blend(tint, pal.canvas_bg, alpha);
                    let ink = contrast(pal.ink, fill);
                    let gray = contrast(subtle(dark), fill);
                    // WCAG AA for both lines of text.
                    assert!(
                        ink >= 4.5 && gray >= 4.5,
                        "{scheme:?} dark={dark} branch {branch}: ink {ink:.1} gray {gray:.1}"
                    );
                }
                // The accent outlines the card, so it must stand out from the canvas.
                assert!(
                    contrast(accent, pal.canvas_bg) >= 1.6,
                    "{scheme:?} dark={dark} branch {branch}"
                );
            }
        }
    }
}

impl Manager {
    /// Settings row with a small preview of every preset.
    pub fn scheme_row(&self, cx: &Context<Self>) -> Div {
        let p = reader::palette(self.dark);
        let dark = self.dark;
        let mut tiles = div().flex().flex_wrap().gap_3().mt_4();
        for scheme in Scheme::ALL {
            let active = self.scheme == scheme;
            tiles = tiles.child(
                div()
                    .id(scheme.name())
                    .w(px(140.))
                    .p_2()
                    .rounded(px(14.))
                    .border_2()
                    .border_color(rgb(if active { ACCENT } else { p.line }))
                    .bg(rgb(p.canvas_bg))
                    .cursor_pointer()
                    .hover(move |s| s.border_color(rgb(if active { ACCENT } else { 0x8798b0 })))
                    .child(preview(scheme, dark, p.canvas_bg, p.line))
                    .child(
                        div()
                            .mt_2()
                            .px_1()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(scheme.name()))
                            .when(active, |d| {
                                d.child(
                                    svg()
                                        .data(icons::CHECK)
                                        .size(px(17.))
                                        .text_color(rgb(if dark { 0x93c5fd } else { ACCENT })),
                                )
                            }),
                    )
                    .child(
                        div()
                            .px_1()
                            .text_size(px(11.))
                            .text_color(rgb(p.gray))
                            .child(scheme.blurb()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.scheme != scheme {
                            match workspace::save_scheme(scheme) {
                                Ok(()) => {
                                    this.scheme = scheme;
                                    this.message.clear();
                                }
                                Err(e) => this.message = format!("無法儲存配色 · {e}"),
                            }
                            cx.notify();
                        }
                    })),
            );
        }
        div()
            .mt_4()
            .p_5()
            .rounded(px(16.))
            .border_1()
            .border_color(rgb(p.line))
            .bg(rgb(p.surface))
            .child(
                div().child("排列配色").child(
                    div()
                        .mt_1()
                        .text_size(px(12.))
                        .text_color(rgb(p.gray))
                        .child("選擇導圖標籤與連線的配色，立即套用。手動指定的標籤顏色優先。"),
                ),
            )
            .child(tiles)
    }
}

/// A miniature circular map in the colours of a preset.
fn preview(scheme: Scheme, dark: bool, background: u32, ring: u32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let center = bounds.center();
            let (rx, ry) = (f32::from(bounds.size.width) * 0.36, 25.);
            window.paint_quad(fill(bounds, rgb(background)).corner_radii(px(9.)));
            let mut guide = PathBuilder::stroke(px(1.));
            for i in 0..=48 {
                let t = i as f32 / 48. * std::f32::consts::TAU;
                let at = center + point(px(rx * t.cos()), px(ry * t.sin()));
                if i == 0 {
                    guide.move_to(at)
                } else {
                    guide.line_to(at)
                }
            }
            if let Ok(path) = guide.build() {
                window.paint_path(path, rgba((ring << 8) | 0xaa));
            }
            let count = 8;
            for i in 0..count {
                let turn = i as f32 / count as f32;
                let t = (turn - 0.25) * std::f32::consts::TAU;
                let at = center + point(px(rx * t.cos()), px(ry * t.sin()));
                let (accent, tint) = scheme.pick(
                    Spot {
                        branch: Some(i),
                        turn,
                    },
                    dark,
                );
                let mut spoke = PathBuilder::stroke(px(1.5));
                spoke.move_to(center);
                spoke.line_to(at);
                if let Ok(path) = spoke.build() {
                    window.paint_path(path, rgba((accent << 8) | 0xaa));
                }
                let chip = Bounds::centered_at(at, size(px(26.), px(13.)));
                window.paint_quad(
                    fill(chip, rgb(blend(tint, background, 0xc0))).corner_radii(px(4.)),
                );
                window.paint_quad(
                    outline(chip, rgb(accent), BorderStyle::Solid).corner_radii(px(4.)),
                );
            }
            let hub = Bounds::centered_at(center, size(px(34.), px(16.)));
            window.paint_quad(fill(hub, rgb(0xb3cffb)).corner_radii(px(5.)));
            window.paint_quad(outline(hub, rgb(ACCENT), BorderStyle::Solid).corner_radii(px(5.)));
        },
    )
    .w_full()
    .h(px(72.))
}
