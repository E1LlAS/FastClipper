//! The only source of new snow is an impact. Track projected mass in
//! normalized horizontal bins so resizing does not teleport an existing pile.
use super::{Bank, MAX_DEPTH, N, SKY};

#[derive(Clone, Copy, Default)]
pub(super) struct Flake {
    pub x: f32,
    pub y: f32,
    pub depth: f32,
    pub drift: f32,
    pub phase: f32,
    pub radius: f32,
    pub crystal: bool,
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
    fn new_flake(&mut self, scatter: bool) -> Flake {
        let d = self.draw();
        let crystal = self.draw() < 0.10 && d > 0.54;
        Flake {
            x: self.draw(),
            y: if scatter {
                self.draw()
            } else {
                -self.draw() * 0.13
            },
            depth: d,
            drift: self.draw() * 1.25 + 0.48,
            phase: self.draw() * std::f32::consts::TAU,
            radius: if crystal {
                2.1 + d * 2.15
            } else {
                0.49 + d * d * 1.06
            },
            crystal,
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
            height: [0.; N],
            fresh: [0.; N],
            settling: [0.; N],
            fresh_lip: [0.; N],
            gathered: [0.; N],
            balls: Vec::new(),
            drag: None,
            taps: None,
            scale: 1.,
            sky: SKY,
            last: 0.,
            flakes: vec![],
            seed,
            wind: 0.,
            elapsed: 0.,
            eddy: 0.,
            eddy_timer: 0.,
            drift: 0.,
            gusts: Vec::new(),
            ledge: [0.; N],
            air: vec![],
            powder: vec![],
        }
    }
    fn deposit(&mut self, x: f32, width: f32, depth: f32, weather: &mut Weather) {
        let px = width / (N - 1) as f32;
        // Splats taper with zero slope on either end. Adjacent splats merge
        // continuously; no per-column random jump or fixed upper silhouette.
        let ridge = depth > 0.79 && weather.draw() > 0.47;
        let radius =
            (9. + weather.draw() * 16. + depth * 5. + if ridge { 11. } else { 0. }).max(px * 1.85);
        let at = x * (N - 1) as f32;
        let half = radius / px;
        let mass =
            (0.48 + depth * 1.12) * (0.67 + 0.48 * weather.draw()) * if ridge { 1.75 } else { 1. };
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
        let count = (width / 12.).round().clamp(18., 320.) as usize;
        self.flakes.resize_with(count, || weather.new_flake(true));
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
            self.drift += t * 0.65;
            for b in &mut self.balls {
                b.bob = (b.bob - t * 3.4).max(0.);
            }
            for i in 0..self.flakes.len() {
                let mut f = self.flakes[i];
                let speed = 0.36 + f.depth * 0.58;
                let wave = (self.drift * f.drift + f.phase).sin();
                f.x = (f.x
                    + (self.wind * (0.60 + f.depth * 0.65) + wave * (3. + 7. * f.depth)) * t
                        / width)
                    .rem_euclid(1.);
                f.y += t * speed * (1. + wave * 0.075) * (SKY / self.sky).sqrt();
                // The rail and the falling flakes share one scale. Follow the
                // actual surface as it grows, not an imaginary lower line.
                if (1. - f.y) * self.sky <= self.depth(f.x) + f.radius * 0.38 {
                    self.deposit(f.x, width, f.depth, &mut weather);
                    f = weather.new_flake(false);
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
