//! Use one silhouette throughout the pull. The left paw leads the right edge.
use super::*;

const BLUE: Color32 = Color32::from_rgb(44, 76, 151);
const SKY: Color32 = Color32::from_rgb(118, 190, 255);

struct Cover {
    half: f32,
    top: f32,
    lag: f32,
    bottom: f32,
    cuff: f32,
}

impl Cover {
    fn at(t: f32, spread: f32) -> Self {
        let tuck = Routine::tuck(t);
        let bottom = 0.535;
        Self {
            half: lerp(0.31, 0.517, spread),
            top: lerp(0.512, 0.45 - 0.20 * tuck + 0.015 * (t * 2.35).sin(), spread),
            lag: 0.2 * (tuck - Routine::tuck(t - 0.12)).max(0.) * spread,
            bottom,
            cuff: 0.052 * (0.34 + 0.66 * spread),
        }
    }

    fn edge(&self, x: f32) -> f32 {
        self.top + self.lag * (0.5 + x / (2. * self.half))
    }

    fn fabric(&self, point: impl Fn(f32, f32) -> Pos2) -> Vec<Pos2> {
        // Rounded lower corners. The top seam is hidden inside the cuff.
        let mut points = Vec::with_capacity(16);
        let radius = 0.083_f32.min((self.bottom - self.top - self.lag) * 0.8);
        for side in [1., -1.] {
            if side > 0. {
                points.push(point(self.half, self.edge(self.half)));
            }
            for i in 0..=6 {
                let t =
                    (i as f32 / 6. + if side < 0. { 1. } else { 0. }) * std::f32::consts::FRAC_PI_2;
                let (dy, dx) = t.sin_cos();
                points.push(point(
                    side * (self.half - radius) + radius * dx,
                    self.bottom - radius + radius * dy,
                ));
            }
        }
        points.push(point(-self.half, self.edge(-self.half)));
        points
    }

    fn rim(&self, point: impl Fn(f32, f32) -> Pos2) -> Vec<Pos2> {
        // Exact semicircles at both ends, including the horizontal resting pose.
        // Unlike a rounded rectangle this path never snaps to physical pixels.
        let mut points = Vec::with_capacity(22);
        let radius = self.cuff;
        let x = self.half + 0.012 - radius;
        let tilt = self.lag.atan2(2. * self.half);
        for side in [1., -1.] {
            for i in 0..=10 {
                let t = (i as f32 / 10. - side * 0.5) * std::f32::consts::PI + tilt;
                let (dy, dx) = t.sin_cos();
                points.push(point(
                    side * x + radius * dx,
                    self.edge(side * x) + radius * dy,
                ));
            }
        }
        points
    }
}

impl Routine {
    pub(super) fn blanket(&self, paint: &Painter, r: Rect, s: f32, pal: &Pal) {
        let entry = smooth((self.t - 0.06) / 0.34);
        let departure = self.departure.map_or(0., |d| smooth(d.elapsed / RELEASE));
        let spread = entry * (1. - departure);
        if spread <= 0.001 {
            return;
        }
        let mut painter = paint.clone();
        painter.multiply_opacity(smooth(entry / 0.46));
        let p = &painter;
        let pt = |x, y| r.center() + vec2(x, y) * s;
        let t = self.action_time();
        let tuck = Self::tuck(t);
        let cover = Cover::at(t, spread);
        let bottom = cover.bottom;

        // Let the helper disappear *inside* the fold. The hidden part extends
        // behind the opaque fabric, so no horizontal cut is visible at the side.
        let peek = if self.prefs.helper && self.prefs.tuck {
            smooth((self.t - 0.285) / 0.24) * smooth((2. - t) / 0.36) * spread
        } else {
            0.
        };
        let x = (-0.344 + 0.018 * tuck) * ((cover.half - 0.16) / 0.35).min(1.);
        if peek > 0.001 {
            let y = cover.edge(x) + 0.148
                - 0.241 * peek
                - 0.012 * Self::beat(t, 1.18, 1.33, 1.62) * peek;
            let mut clip = p.clip_rect();
            clip.max.y = clip.max.y.min(pt(x, cover.edge(x) + cover.cuff * 0.36).y);
            helper_gaze(
                &p.with_clip_rect(clip),
                pt(x, y),
                0.274 * s,
                vec2(tuck, -0.48),
                Self::beat(t, 1.36, 1.44, 1.56),
                pal,
            );
        }
        p.add(Shape::convex_polygon(cover.fabric(pt), BLUE, Stroke::NONE));
        let pattern = smooth((bottom - cover.top - cover.lag - 0.075) / 0.112);
        if pattern > 0.001 {
            let stripe = SKY.gamma_multiply(0.53 * pattern);
            for i in -2..=2 {
                let x = i as f32 * cover.half * 0.375;
                p.line_segment(
                    [pt(x, cover.edge(x)), pt(x, bottom - 0.017)],
                    Stroke::new(s * 0.036, stripe),
                );
            }
            for f in [0.39, 0.70] {
                let row = |x| pt(x, lerp(cover.edge(x), bottom, f));
                let width = cover.half - 0.029;
                p.line_segment([row(-width), row(width)], Stroke::new(s * 0.03, stripe));
            }
        }
        p.add(Shape::convex_polygon(cover.rim(pt), SKY, Stroke::NONE));
        if peek > 0.29 {
            let hold = smooth((peek - 0.29) / 0.37);
            let mut hands = p.clone();
            hands.multiply_opacity(hold);
            let p = &hands;
            for d in [-0.093, 0.093] {
                let hand = Rect::from_center_size(
                    pt(x + d, cover.edge(x + d)),
                    vec2(0.078, 0.096) * (s * (0.7 + 0.3 * hold)),
                );
                let radius = (s * 0.028).round().max(2.) as u8;
                if !super::super::glass_hand(p, pal, hand, radius, false) {
                    moving_rect(p, hand, radius, pal.helper.body);
                }
            }
        }
    }
}

#[test]
fn blanket_contours_remain_rounded_while_pulling_and_waking() {
    // At 120 Hz, cover the pull, the settled breathing and a wake-up
    // interrupted at each stage. Both contours must remain convex for egui.
    for wake in [0.2, 0.6, 0.95, 1.25, 1.6, 2.4, 4.] {
        let mut last: Option<Vec<Pos2>> = None;
        for i in 0..=540 {
            let time = i as f32 / 120.;
            let spread = smooth((time - 0.06) / 0.34) * (1. - smooth((time - wake) / RELEASE));
            if spread < 0.001 {
                continue;
            }
            let cover = Cover::at(time.min(wake) - 0.46, spread);
            let rim = cover.rim(pos2);
            let cloth = cover.fabric(pos2);
            assert_eq!(rim.len(), 22);
            assert_eq!(cloth.len(), 16);
            for points in [&rim, &cloth] {
                for j in 0..points.len() {
                    let before = points[(j + points.len() - 1) % points.len()];
                    let step = (points[j] - before).normalized();
                    let next = (points[(j + 1) % points.len()] - points[j]).normalized();
                    assert!(step.x * next.y - step.y * next.x >= -0.001);
                    if points.len() == 22 || (1..15).contains(&j) {
                        assert!(
                            step.dot(next) > 0.93,
                            "sharp corner at {time} s, vertex {j}"
                        );
                    }
                }
            }
            if let Some(previous) = last {
                for (a, b) in previous.iter().zip(&rim) {
                    assert!(a.distance(*b) < 0.025, "cuff skipped at {time} s");
                }
            }
            last = Some(rim);
        }
    }
}
