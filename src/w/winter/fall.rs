//! The only source of new snow is an impact. Track projected mass in
//! normalized horizontal bins so resizing does not teleport an existing pile.
use super::{Bank, MAX_DEPTH, N, SKY};
use egui::{Pos2, Rect, vec2};

pub(super) fn scale(width: f32, span: f32) -> f32 {
    (width / 1000.).min(span / 690.).clamp(0.7, 1.58)
}

fn population(width: f32, span: f32) -> usize {
    (2. * (width * span / 5200.).ceil()).clamp(113., 720.) as usize
}

#[derive(Clone, Copy, Default)]
pub(super) struct Flake {
    pub x: f32,
    pub y: f32,
    pub depth: f32,
    pub phase: f32,
    pub vx: f32,
    pub vy: f32,
    pub carry: f32,
    pub spin: f32,
}

impl Flake {
    pub(super) fn radius(self, unit: f32) -> f32 {
        (0.53 + 1.86 * self.depth) * unit
    }

    pub(super) fn speed(self) -> f32 {
        // Points per second. A larger window gets more flakes, not a faster storm.
        24. + 45. * self.depth
    }

    fn release(&mut self) {
        self.vx = 0.;
        self.vy = 0.;
        self.carry = 0.;
    }

    // Keep depth and phase through every landing and catch. Redrawing depth
    // here would gradually replace fast crystals with slow distant specks.
    pub(super) fn return_to_sky(&mut self, span: f32, seed: &mut u64) {
        let mut weather = Weather(*seed);
        self.x = weather.draw();
        self.y = -(7. + 15. * weather.draw()) / span;
        *seed = weather.0;
        self.release();
        self.spin = 0.;
    }
}

// Exponential drag has an exact displacement over a frame. A quick flick
// travels the same distance at 30 and 120 Hz, even after the pointer stops.
struct SnowStep {
    dt: f32,
    wave: f32,
    breeze: f32,
    decay: f32,
    carry: f32,
    travel: f32,
}

impl SnowStep {
    fn new(dt: f32, elapsed: f32) -> Self {
        let decay = (-5.25 * dt).exp();
        Self {
            dt, wave: elapsed, breeze: (0.4 * elapsed).sin() * 6.,
            decay, carry: (-3.4 * dt).exp(), travel: (1. - decay) / 5.25,
        }
    }

    fn fall(&self, f: &mut Flake, width: f32, span: f32) {
        let wave = (self.wave + f.phase).sin() * 13. + self.breeze;
        f.x += (wave * self.dt + f.vx * self.travel) / width;
        f.y += (f.speed() * self.dt + f.vy * self.travel) / span;
        f.vx *= self.decay;
        f.vy *= self.decay;
        f.carry *= self.carry;
        if f.x * width > width + 8. || f.x * width < -8. {
            f.x = if f.x > 1. { -8. / width } else { 1. + 8. / width };
            f.release();
        }
        if f.y * span < -26. {
            f.y = -12. / span;
            f.release();
        }
    }
}
#[derive(Clone, Copy, Default)]
pub(super) struct Gust {
    center: f32,
    radius: f32,
    strength: f32,
    direction: f32,
    age: f32,
    duration: f32,
}
#[derive(Clone, Copy)]
struct Weather(u64);
impl Weather {
    fn draw(&mut self) -> f32 {
        // A private, cheaply repeatable stream for visual effects and tests.
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 40) as f32 * (1. / 16777216.)
    }
    fn new_flake(&mut self) -> Flake {
        Flake {
            depth: self.draw(),
            x: self.draw(),
            y: self.draw(),
            phase: self.draw() * std::f32::consts::TAU,
            ..Default::default()
        }
    }
}

impl Default for Bank {
    fn default() -> Self {
        Self::seeded(rand::random())
    }
}
impl Bank {
    pub(super) fn seeded(seed: u64) -> Self {
        Self {
            next_shape: seed as u32,
            height: [0.; N],
            fresh: [0.; N],
            settling: [0.; N],
            fresh_lip: [0.; N],
            gathered: [0.; N],
            absorbed: Vec::new(),
            balls: Vec::new(),
            drag: None,
            press: None,
            floor_since: None,
            last_action: None,
            span: SKY,
            radius_limit: f32::INFINITY,
            last: 0.,
            flakes: vec![],
            seed,
            wind: 0.,
            elapsed: 0.,
            eddy: 0.,
            eddy_timer: 0.,
            wind_point: None,
            gusts: Vec::new(),
            shelves: Default::default(),
            ledge: [0.; N],
            air: vec![],
            powder: vec![],
        }
    }
    fn deposit(&mut self, x: f32, width: f32, depth: f32, mass_scale: f32, weather: &mut Weather) {
        let px = width / (N - 1) as f32;
        // Splats taper with zero slope on either end. Adjacent splats merge
        // continuously; no per-column random jump or fixed upper silhouette.
        let ridge = depth > 0.79 && weather.draw() > 0.47;
        let radius =
            (9. + weather.draw() * 16. + depth * 5. + if ridge { 11. } else { 0. }).max(px * 1.85);
        let at = x * (N - 1) as f32;
        let half = radius / px;
        let mass = (0.48 + depth * 1.12) * (0.67 + 0.48 * weather.draw())
            * if ridge { 1.75 } else { 1. }
            * mass_scale;
        let lip = if weather.draw() < 0.125 {
            1.15 + weather.draw() * 2.4
        } else {
            0.
        };
        let first = (at - half).floor().max(0.) as usize;
        let last = ((at + half).ceil() as usize).min(N - 1);
        for i in first..=last {
            let d = ((i as f32 - at) / half).clamp(-1., 1.);
            let weight = (1. - d * d).powi(2);
            let packed = self.height[i] + self.settling[i] + self.fresh[i];
            let room = (1. - packed / MAX_DEPTH).max(0.);
            self.fresh[i] += mass * weight * room;
            self.fresh_lip[i] =
                (self.fresh_lip[i] + lip * (1. - d * d * 1.8).max(0.).powi(3)).min(4.5);
        }
    }
    fn settle_flakes(&mut self, dt: f32) {
        // Two successive decays give each impact a rounded onset and
        // tail. Only transfer accumulated mass; bare pixels never grow.
        let rate = 1. - (-dt * 8.5).exp();
        for i in 0..N {
            let from_sky = self.fresh[i] * rate;
            let to_ground = (self.settling[i] * rate).min(dt * 9.0);
            self.fresh[i] -= from_sky;
            self.settling[i] += from_sky - to_ground;
            self.height[i] = (self.height[i] + to_ground).min(MAX_DEPTH);
            let edge = (self.fresh_lip[i] * rate).min(2.6 * dt);
            self.fresh_lip[i] -= edge;
            self.ledge[i] = (self.ledge[i] + edge).min(4.5);
        }
    }
    pub(super) fn depth(&self, x: f32) -> f32 {
        Self::sample(&self.height, x)
    }
    pub(super) fn hem(&self, x: f32) -> f32 {
        Self::sample(&self.ledge, x)
    }
    pub(super) fn sample(column: &[f32; N], x: f32) -> f32 {
        let at = x.clamp(0., 1.) * (N - 1) as f32;
        let i = at.floor() as usize;
        let t = at - i as f32;
        // Cubic B-spline, bounded by the local samples even at the edge
        // of a freshly cleared path.
        let v = |index: usize| column[index.min(N - 1)];
        let t2 = t * t;
        let t3 = t2 * t;
        (v(i.saturating_sub(1)) * (1. - t).powi(3)
            + v(i) * (4. - 6. * t2 + 3. * t3)
            + v(i + 1) * (1. + 3. * t + 3. * t2 - 3. * t3)
            + v(i + 2) * t3)
            / 6.
    }
    // Gusts scour only existing powder. Some of it collects on the leeward
    // side and the rest blows past the edge. No static profile or phase map.
    fn redistribute(&mut self, dt: f32, width: f32, weather: &mut Weather) {
        let px = width / (N - 1) as f32;
        let count = (width / 245.).round().clamp(2., 15.) as usize;
        self.gusts.resize(count, Gust::default());
        let mut shift = [0f32; N];
        for g in &mut self.gusts {
            if g.age >= g.duration {
                let center = weather.draw();
                let direction = if self.wind.abs() > 6. {
                    self.wind.signum()
                } else if weather.draw() > 0.5 {
                    1.
                } else {
                    -1.
                };
                *g = Gust {
                    center,
                    radius: (31. + weather.draw() * 43.).min(width * 0.22),
                    strength: 0.16 + weather.draw() * 0.44,
                    direction,
                    age: -weather.draw() * 1.65,
                    duration: 3.2 + weather.draw() * 4.9,
                };
            }
            g.age += dt;
            if g.age <= 0. {
                continue;
            }
            let phase = (g.age / g.duration).min(1.);
            let center = g.center * width + (phase - 0.5) * g.direction * g.radius * 0.62;
            let rate = (std::f32::consts::PI * phase).sin().max(0.) * g.strength * dt;
            let begin = ((center - g.radius) / px).floor().max(0.) as usize;
            let end = (((center + g.radius) / px).ceil() as usize).min(N - 1);
            let jump = (g.direction * g.radius * 1.15 / px).round() as i32;
            for k in begin..=end {
                let t = (k as f32 * px - center) / g.radius;
                let moment = (1. - t * t).max(0.).powi(2) * rate;
                let lift = self.height[k] * moment;
                shift[k] -= lift;
                self.ledge[k] *= 1. - moment;
                let dest = k as i32 + jump;
                if (0..N as i32).contains(&dest) {
                    shift[dest as usize] += lift * 0.83;
                }
            }
        }
        for (h, m) in self.height.iter_mut().zip(shift) {
            *h = (*h
                + if m > 0. {
                    m * (1. - *h / MAX_DEPTH).max(0.)
                } else {
                    m
                })
            .clamp(0., MAX_DEPTH);
        }
    }
    // On the first frame a light dusting is already available to roll.
    // Only real impacts and broken snowballs replenish a swept patch.
    pub(super) fn dust(&mut self, width: f32) {
        let mut weather = Weather(self.seed);
        for _ in 0..(width / 6.).ceil() as usize {
            let x = weather.draw();
            let depth = weather.draw() * 0.84;
            self.deposit(x, width, depth, (self.span / SKY).sqrt().clamp(1., 2.4), &mut weather);
        }
        for _ in 0..30 { self.settle_flakes(0.05); }
        self.seed = weather.0;
    }

    // Work in points along the entire swept segment. A mouse event can
    // cross the whole window between paints without missing the middle.
    pub(super) fn lift_flakes(&mut self, field: Rect, a: Pos2, b: Pos2, seconds: f32) {
        let length = a.distance(b);
        if length < 0.05 { return; }
        let unit = scale(field.width(), field.height());
        let axis = (b - a) / length;
        let speed = (length / seconds.clamp(0.004, 0.080)).min(1150. * unit);
        let radius = 150.;
        let bounds = Rect::from_two_pos(a, b).expand(radius);
        for f in &mut self.flakes {
            let point = field.min + field.size() * vec2(f.x, f.y);
            if !bounds.contains(point) { continue; }
            let d = point - a;
            let offset = d - axis * d.dot(axis).clamp(0., length);
            let q = 1. - offset.length_sq() / (radius * radius);
            if q <= 0. { continue; }
            let side = offset.y * axis.x - offset.x * axis.y;
            let k = 1. - (-q * q * length / (unit * (42. + 31. * f.depth))).exp();
            let pull = (side * 4.2).clamp(-0.53 * speed, 0.53 * speed);
            let forward = speed * (0.78 + 0.18 * f.depth);
            f.vx += (axis.x * forward + axis.y * pull - f.vx) * k;
            f.vy += (axis.y * forward - axis.x * pull - f.speed() - f.vy) * k;
            f.spin += if side > 0. { 0.52 * k } else { -0.52 * k };
            f.carry = (f.carry + k * (speed / (400. * unit)).min(1.)).min(1.);
        }
    }

    pub(super) fn advance(&mut self, now: f64, width: f32) {
        let mut dt = if self.last == 0. {
            0.
        } else {
            (now - self.last).clamp(0., 0.20) as f32
        };
        self.last = now;
        if width < 80. || !width.is_finite() {
            return;
        }
        let mut weather = Weather(self.seed);
        let unit = scale(width, self.span);
        let count = population(width, self.span);
        self.flakes.resize_with(count, || weather.new_flake());
        // Keep the deposit per unit of rail stable when the population is
        // clamped. The uniform range of fall speeds has a mean of 46.5.
        let flux = count as f32 * 46.5 / (self.span + 14.5);
        let mass = (width / (19. * flux)).clamp(0.25, 4.);
        while dt > 0.00001 {
            let t = dt.min(1. / 60.);
            dt -= t;
            self.elapsed += t;
            self.physics(t, width);
            self.eddy_timer -= t;
            if self.eddy_timer <= 0. {
                self.eddy = (weather.draw() - 0.5) * 39.;
                self.eddy_timer = 1.6 + weather.draw() * 3.8;
            }
            self.wind += (self.eddy - self.wind) * t * 0.8;
            let step = SnowStep::new(t, self.elapsed);
            for b in &mut self.balls {
                b.bob = (b.bob - t * 3.4).max(0.);
            }
            for i in 0..self.flakes.len() {
                let mut f = self.flakes[i];
                let old = f.y * self.span;
                step.fall(&mut f, width, self.span);
                let y = f.y * self.span;
                let inside = (0.0..=1.0).contains(&f.x);
                // Three front lanes pass through the full window. The
                // fourth can settle on a shelf, only while descending.
                let shelf = i % 4 == 0 && inside && y > old
                    && self.shelves.land(f.x * width, old, y, f.depth.powf(1.65));
                if shelf || y > self.span + 4. {
                    f.return_to_sky(self.span, &mut weather.0);
                } else if inside && y > old && self.span - y <= self.depth(f.x) + f.radius(unit) * 0.38 {
                    self.deposit(f.x, width, f.depth.powf(1.65), mass, &mut weather);
                    f.return_to_sky(self.span, &mut weather.0);
                }
                self.flakes[i] = f;
            }
            // Settling and small avalanches prevent a uniformly flat ceiling
            // after a long editing session. An untouched bare bin stays empty.
            self.settle_flakes(t);
            self.redistribute(t, width, &mut weather);
            let old = self.height;
            let loose = width / (N - 1) as f32 * 0.56;
            let slide = |d: f32| d.signum() * (d.abs() - loose).max(0.);
            for i in 0..N {
                let h = old[i];
                self.ledge[i] *= 1. - 0.28 * t;
                let motion =
                    slide(old[i.saturating_sub(1)] - h) + slide(old[(i + 1).min(N - 1)] - h);
                self.height[i] =
                    (h + t * (motion * 4. - h * (0.003 + 0.00052 * h))).clamp(0., MAX_DEPTH);
            }
        }
        self.seed = weather.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::pos2;

    #[test]
    fn study_distribution_and_crystal_share_survive_recycling() {
        assert_eq!(population(540., 360.), 113);
        assert_eq!(population(1360., 820.), 430);
        assert_eq!(population(3840., 2160.), 720);
        assert_eq!(scale(540., 360.), 0.7);
        assert_eq!(scale(1000., 690.), 1.);
        assert_eq!(scale(3840., 2160.), 1.58);
        let mut sky = Bank::seeded(109);
        sky.span = 2160.;
        sky.advance(1., 3840.);
        assert_eq!(sky.flakes.len(), 720);
        let count = |depth| sky.flakes.iter().filter(|f| f.depth >= depth).count();
        assert!((205..=275).contains(&count(2. / 3.)));
        assert!((95..=150).contains(&count(5. / 6.)));
        for depth in [0., 0.5, 1.] {
            for span in [420., 820., 2160.] {
                let mut flake = Flake { x: 0.5, y: 0.25, depth, ..Default::default() };
                for i in 0..60 {
                    SnowStep::new(1. / 60., i as f32 / 60.).fall(&mut flake, 1360., span);
                }
                let distance = (flake.y - 0.25) * span;
                assert!((distance - (24. + 45. * depth)).abs() < 0.01);
            }
        }
        let mut seed = sky.seed;
        for f in &mut sky.flakes {
            let original = (f.depth, f.phase);
            f.vx = 40.;
            f.vy = 120.;
            f.spin = 2.;
            f.carry = 1.;
            f.return_to_sky(sky.span, &mut seed);
            assert_eq!(original, (f.depth, f.phase));
            assert!((7.0..=22.).contains(&(-f.y * sky.span)));
            assert_eq!((f.vx, f.vy, f.spin, f.carry), (0., 0., 0., 0.));
        }
    }

    #[test]
    fn swept_wind_pulls_existing_flakes_inward_then_coasts_at_any_frame_rate() {
        let field = Rect::from_min_size(pos2(7., 17.), vec2(1000., 690.));
        let mut bank = Bank::seeded(7);
        bank.flakes = [0.45, 0.55, 0.05].map(|y| Flake {
            x: 0.5, y, depth: 0.8, ..Default::default()
        }).to_vec();
        let origin = field.center();
        bank.lift_flakes(field, origin - vec2(370., 0.), origin + vec2(370., 0.), 0.04);
        assert_eq!(bank.flakes.len(), 3);
        let upper = bank.flakes[0];
        let lower = bank.flakes[1];
        assert!(upper.vy + upper.speed() > 0. && lower.vy + lower.speed() < 0.);
        assert!(upper.vx > 900. && upper.carry > 0.99);
        assert!(upper.spin < 0. && lower.spin > 0.);
        assert_eq!((bank.flakes[2].vx, bank.flakes[2].carry), (0., 0.));
        assert!(bank.drag.is_none() && bank.balls.is_empty() && bank.powder.is_empty());
        for rate in [24, 60, 144] {
            let mut f = upper;
            let mut still = Flake { x: upper.x, y: upper.y, depth: upper.depth, ..Default::default() };
            for frame in 1..=rate {
                let step = SnowStep::new(1. / rate as f32, frame as f32 / rate as f32);
                step.fall(&mut f, 1000., 690.);
                step.fall(&mut still, 1000., 690.);
            }
            let expected = upper.vx * (1. - (-5.25_f32).exp()) / 5.25;
            assert!(((f.x - still.x) * 1000. - expected).abs() < 0.01);
            assert!((f.carry - upper.carry * (-3.4_f32).exp()).abs() < 0.001);
            assert!((0.0..6.).contains(&f.vx));
        }
    }

    #[test]
    fn lifted_snow_reenters_after_crossing_the_top_or_the_sides() {
        let step = SnowStep::new(1. / 60., 0.);
        for (x, y, vx, vy) in [(0.999, 0.5, 960., 0.), (0., 0.5, -960., 0.), (0.5, -0.035, 0., -960.)] {
            let mut f = Flake { x, y, vx, vy, carry: 1., ..Default::default() };
            step.fall(&mut f, 1000., 690.);
            assert_eq!((f.vx, f.vy, f.carry), (0., 0., 0.));
            if vx == 0. {
                assert!((f.y * 690. + 12.).abs() < 0.001);
            } else {
                assert!((f.x * 1000. - if vx > 0. { -8. } else { 1008. }).abs() < 0.001);
            }
        }
    }
}
