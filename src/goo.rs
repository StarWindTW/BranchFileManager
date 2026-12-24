use super::*;
type Pos = Point<Pixels>;

// A low-pass follower stores the displacement of the liquid behind the pointer.
pub struct Trail {
    pos: Pos,
    velocity: Pos,
    last: Instant,
    pub lag: Pos,
}
impl Trail {
    pub fn new(pos: Pos, now: Instant) -> Self {
        Self {
            pos,
            velocity: Pos::default(),
            last: now,
            lag: Pos::default(),
        }
    }
    pub fn follow(&mut self, target: Pos, now: Instant) -> bool {
        let dt = now.duration_since(self.last).as_secs_f32().min(0.04);
        self.last = now;
        // Critical horizontal damping prevents a second sideways swing. Keep vertical bounce.
        let steps = (dt * 180.).ceil().max(1.) as usize;
        let step = dt / steps as f32;
        self.lag = self.pos - target;
        for _ in 0..steps {
            let distance = self.lag.magnitude() as f32;
            if distance > 80. {
                self.lag = self.lag * (80. / distance);
            }
            self.velocity.x -= (self.lag.x * 1444. + self.velocity.x * 76.) * step;
            self.velocity.y -= (self.lag.y * 484. + self.velocity.y * 25.) * step;
            self.lag += self.velocity * step;
        }
        let distance = self.lag.magnitude() as f32;
        let moving = distance >= 0.35 || self.velocity.magnitude() > 6.;
        if !moving {
            self.lag = Pos::default();
            self.velocity = Pos::default();
        } else if distance > 80. {
            self.lag = self.lag * (80. / distance);
        }
        self.pos = target + self.lag;
        moving
    }
}

#[derive(Clone, Copy)]
struct Lobe {
    center: f32,
    base: f32,
    neck: f32,
    height: f32,
}
#[derive(Clone, Copy, Default)]
pub struct Shape {
    compact: bool,
    offset: Pos,
    stretch: Pos,
    bend: Pos,
    edges: [Option<Lobe>; 4],
}
impl Shape {
    // Share a waist between opposing sides. Its width contracts as the gap opens.
    fn join(&mut self, other: &mut Self, dx: f32, dy: f32) {
        // Compute the common span in canvas coordinates after the body stretches.
        let (x, y) = (f32::from(self.offset.x), f32::from(self.offset.y));
        let (w, h) = self.dimensions();
        let peer_h = if other.compact { SHORT_H } else { H };
        let (side, gap, start, end, anchor, peer) = if dy >= y + h || dy + peer_h <= y {
            let below = dy >= y + h;
            (
                if below { 2 } else { 0 },
                if below { dy - y - h } else { y - dy - peer_h },
                x.max(dx),
                (x + w).min(dx + W),
                if below { x + w } else { x },
                if below { dx } else { dx + W },
            )
        } else {
            let right = dx >= x + w;
            (
                if right { 1 } else { 3 },
                if right { dx - x - w } else { x - dx - W },
                y.max(dy),
                (y + h).min(dy + peer_h),
                if right { y } else { y + h },
                if right { dy + peer_h } else { dy },
            )
        };
        let room = (end - start) * 0.5 - self.radius();
        if !(0.0..48.).contains(&gap) || room < 4. || self.edges[side].is_some() {
            return;
        }
        let strength = (1. - gap / 48.).sqrt() * (1. - self.bend.magnitude() as f32 / 3.).max(0.);
        if strength < 0.03 {
            return;
        }
        let base = room.min(68.) * strength;
        let midpoint = (start + end) * 0.5;
        let lobe = Lobe {
            center: (anchor - midpoint).abs(),
            base,
            neck: base * (0.12 + 0.58 * strength * strength),
            height: gap * 0.5,
        };
        self.edges[side] = Some(lobe);
        other.edges[(side + 2) % 4] = Some(Lobe {
            center: (peer - midpoint).abs(),
            ..lobe
        });
    }
    fn dimensions(&self) -> (f32, f32) {
        (
            W + f32::from(self.stretch.x),
            (if self.compact { SHORT_H } else { H }) + f32::from(self.stretch.y),
        )
    }
    fn radius(&self) -> f32 {
        RADIUS + (self.stretch.magnitude() as f32 * 0.22).min(8.)
    }
    pub fn content_offset(&self) -> Pos {
        self.offset + self.stretch * 0.5 + self.bend * 0.22
    }
    fn stretch_body(&mut self, lag: Pos) {
        let (x, y) = (f32::from(lag.x), f32::from(lag.y));
        self.stretch = point(
            px(x.abs() * 0.24 - y.abs() * 0.045),
            px(y.abs() * 0.075 - x.abs() * 0.02),
        );
        self.offset = point(px(x * 0.09), px(y * 0.035)) - self.stretch * 0.5;
        self.bend = point(px(x * 0.13), px(y * 0.24));
    }
    // The centre leads. Both ends lag along the direction of motion.
    fn warp(&self, x: f32, y: f32) -> Pos {
        let (w, h) = self.dimensions();
        let u = x * 2. / w - 1.;
        let v = y * 2. / h - 1.;
        point(
            px(x) + self.bend.x * (v * v - 0.3),
            px(y) + self.bend.y * u * u,
        )
    }
    fn draw(self, path: &mut PathBuilder, origin: Pos, z: f32, outline: bool) {
        let origin = origin + self.offset * z;
        let (width, height_px) = self.dimensions();
        let radius = self.radius();
        let at = |side: usize, t: f32, h: f32| {
            let (x, y) = match side {
                0 => (t, -h),
                1 => (width + h, t),
                2 => (width - t, height_px + h),
                _ => (-h, height_px - t),
            };
            let warped = self.warp(x, y);
            let blend = self.edges[side].map_or(0., |edge| {
                if edge.height > 0. {
                    h / edge.height
                } else {
                    0.
                }
            });
            origin + (warped + (point(px(x), px(y)) - warped) * blend) * z
        };
        path.move_to(at(0, radius, 0.));
        for side in 0..4 {
            let p = |t, h| at(side, t, h);
            let len = if side % 2 == 0 { width } else { height_px };
            if let Some(Lobe {
                center: c,
                base: b,
                neck: n,
                height: h,
            }) = self.edges[side]
            {
                path.line_to(p(c - b, 0.));

                path.cubic_bezier_to(p(c - n, h), p(c - n, 0.), p(c - n, h * 0.55));
                if outline {
                    path.move_to(p(c + n, h));
                } else {
                    path.line_to(p(c + n, h));
                }
                path.cubic_bezier_to(p(c + b, 0.), p(c + n, h * 0.55), p(c + n, 0.));
            }
            if self.edges[side].is_none() && self.bend != Pos::default() {
                // Convert the warped quadratic edge to a cubic with matching end tangents.
                let a = p(radius, 0.);
                let b = p(len - radius, 0.);
                let mid = p(len * 0.5, 0.);
                let control = mid * 2. - (a + b) * 0.5;
                path.cubic_bezier_to(
                    b,
                    a + (control - a) * (2. / 3.),
                    b + (control - b) * (2. / 3.),
                );
            } else {
                path.line_to(p(len - radius, 0.));
            }
            let k = radius * 0.4477152;
            path.cubic_bezier_to(
                at((side + 1) % 4, radius, 0.),
                p(len - k, 0.),
                at((side + 1) % 4, k, 0.),
            );
        }
        if !outline {
            path.close();
        }
    }
    pub fn layer(
        self,
        pos: Pos,
        z: f32,
        fill: u32,
        line: u32,
        selected: bool,
        lifted: bool,
        background: u32,
    ) -> impl IntoElement {
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                let mut body = PathBuilder::fill();
                let mut rim = PathBuilder::stroke(px(if selected { 2. } else { 1. }));
                let origin = bounds.origin + pos;
                self.draw(&mut body, origin, z, false);
                self.draw(&mut rim, origin, z, true);
                if let Ok(path) = body.build() {
                    let color = if lifted {
                        let mut tint = 0;
                        for shift in [0, 8, 16] {
                            tint |= ((((background >> shift) & 255) * 55
                                + ((fill >> shift) & 255) * 45)
                                / 100)
                                << shift;
                        }
                        (tint << 8) | 255
                    } else {
                        (fill << 8) | 0x5c
                    };
                    window.paint_path(path, rgba(color));
                }
                if let Ok(path) = rim.build() {
                    window.paint_path(path, rgb(line));
                }
            },
        )
        .absolute()
        .size_full()
    }
}
pub fn shapes(
    cards: &[Card],
    id: usize,
    lag: Pos,
    compact: &[bool],
) -> std::collections::HashMap<usize, Shape> {
    let mut shapes = std::collections::HashMap::new();
    let mut active = Shape {
        compact: compact[id],
        ..Default::default()
    };
    active.stretch_body(lag);
    let a = &cards[id];
    for (i, b) in cards.iter().enumerate() {
        if i == id || b.text.is_some() || b.parent != a.parent {
            continue;
        }
        let mut other = Shape {
            compact: compact[i],
            ..Default::default()
        };
        active.join(
            &mut other,
            (b.x - a.x) * STRIDE,
            b.y - a.y + (compact[i] as i32 - compact[id] as i32) as f32 * (H - SHORT_H) * 0.5,
        );
        if other.edges.iter().any(Option::is_some) {
            shapes.insert(i, other);
        }
    }

    shapes.insert(id, active);
    shapes
}

#[::core::prelude::v1::test]
fn neck_tapers_and_separates() {
    let mut previous = f32::MAX;
    for gap in [0., 12., 36., 47.] {
        let mut a = Shape::default();
        let mut b = Shape::default();
        a.join(&mut b, 36., H + gap);
        let top = a.edges[2].unwrap();
        let bottom = b.edges[0].unwrap();
        assert_eq!(W - top.center, 36. + bottom.center);
        assert_eq!(top.height + bottom.height, gap);
        assert!(top.neck < previous);
        previous = top.neck;
    }
    let mut a = Shape::default();
    a.join(&mut Shape::default(), 0., H + 48.);
    assert!(a.edges.iter().all(Option::is_none));
}
#[::core::prelude::v1::test]
fn liquid_trail_retracts_after_pointer_stops() {
    let now = Instant::now();
    let mut trail = Trail::new(Pos::default(), now);
    let dest = point(px(240.), px(0.));
    assert!(trail.follow(dest, now));
    assert_eq!(trail.lag.x, px(-80.));
    for i in 1..50 {
        trail.follow(dest, now + std::time::Duration::from_millis(i * 16));
    }
    assert_eq!(trail.lag, Pos::default());
}

#[::core::prelude::v1::test]
fn whole_body_stretches_and_recovers() {
    let mut a = Shape::default();
    a.stretch_body(point(px(-60.), px(0.)));
    let (w, h) = a.dimensions();
    assert!(w > W && h < H && a.offset.x < px(-12.) && a.offset.x + px(w) > px(W));
    a.stretch_body(point(px(-10.), px(0.)));
    let (w, _) = a.dimensions();
    let mut b = Shape::default();
    a.join(&mut b, 0., H + 10.);
    assert!(
        (f32::from(a.offset.x) + w - a.edges[2].unwrap().center - b.edges[0].unwrap().center).abs()
            < 0.001
    );
    a.stretch_body(Pos::default());
    assert_eq!(a.dimensions(), (W, H));
    assert_eq!(a.content_offset(), Pos::default());
}

#[::core::prelude::v1::test]
fn ends_follow_vertical_reversals() {
    let mut a = Shape::default();
    for sign in [-1., 1.] {
        a.stretch_body(point(px(0.), px(sign * 60.)));
        let (w, h) = a.dimensions();
        for y in [0., h] {
            let left = a.warp(0., y).y;
            assert_eq!(left, a.warp(w, y).y);
            assert!((left - a.warp(w * 0.5, y).y) * sign > px(10.));
        }
    }
}
#[::core::prelude::v1::test]
fn horizontal_bend_scales_with_speed() {
    for sign in [-1., 1.] {
        let mut previous = 0.;
        for speed in [8., 40., 80.] {
            let mut a = Shape::default();
            a.stretch_body(point(px(sign * speed), px(0.)));
            let (w, h) = a.dimensions();
            for x in [0., w] {
                let lag = f32::from(a.warp(x, 0.).x - a.warp(x, h * 0.5).x) * sign;
                assert!(lag > previous);
                assert_eq!(a.warp(x, 0.).x, a.warp(x, h).x);
            }
            previous = f32::from(a.warp(0., 0.).x - a.warp(0., h * 0.5).x).abs();
        }
    }
}

#[::core::prelude::v1::test]
fn horizontal_stop_settles_without_overshoot() {
    for frame_ms in [8, 16, 33] {
        let start = Instant::now();
        let mut trail = Trail::new(Pos::default(), start);
        let target = point(px(80.), px(0.));
        trail.follow(target, start);
        for frame in 1..=50 {
            let previous = trail.lag.x;
            trail.follow(
                target,
                start + std::time::Duration::from_millis(frame * frame_ms),
            );
            assert!(trail.lag.x >= previous && trail.lag.x <= px(0.));
        }
        assert_eq!(trail.lag, Pos::default());
    }
}
