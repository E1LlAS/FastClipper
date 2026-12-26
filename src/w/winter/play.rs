//! Snowballs stay on this panel. Positions are normalized only horizontally,
//! so changing the window width does not change gravity or a figure's size.
use super::{Bank, Drag, JOIN, MAX, N, STANDARD_R, Snowball};
use egui::{Vec2, vec2};

#[derive(Clone, Copy)]
pub(super) struct Flight {
    pub ball: Snowball,
    pub lift: f32,
    pub velocity: Vec2,
    pub tossed: bool,
}
#[derive(Clone, Copy)]
pub(super) struct Powder {
    pub x: f32,
    pub lift: f32,
    pub velocity: Vec2,
    pub life: f32,
    pub r: f32,
    pub returned: f32,
}
// Weight grows with volume. Ordinary snow has a fixed yield stress.
// A large, repeatedly compressed base can carry two balls of its own
// size. A heavy enough upper tier still crushes a smaller support.
const YIELD: f32 = 2.5;
// Projected area of the swept bank, independent of pointer event rate.
// The broader contact patch on a large ball picks up a deeper layer.
const MAX_SWEEP: f32 = 38_000.;
const SEED_R: f32 = 1.55;
fn rolled_radius(area: f32) -> f32 {
    let fraction = area * area / (area * area + 2800.0_f32.powi(2));
    let packing = 0.255 + 0.60 * fraction;
    (SEED_R * SEED_R + area * packing / std::f32::consts::PI).sqrt()
}

fn weak_layer(radii: &[f32]) -> Option<usize> {
    let mut above = 0.0;
    for (i, &r) in radii.iter().enumerate().rev() {
        let q = r / STANDARD_R;
        if above > YIELD * q * q * q.max(1.) {
            return Some(i);
        }
        above += q * q * q;
    }
    None
}

// The joint cannot swallow a tiny support when a giant lands on it.
pub(super) fn separation(a: f32, b: f32) -> f32 {
    a + b - 2. * (1. - JOIN) * a.min(b)
}

impl Snowball {
    pub(super) fn count(self) -> usize {
        1 + usize::from(self.head > 0.) + usize::from(self.torso > 0.)
    }
    pub(super) fn parts(self) -> [f32; 3] {
        if self.torso > 0. {
            [self.r, self.torso, self.head]
        } else {
            [self.r, self.head, 0.]
        }
    }
    pub(super) fn stack(x: f32, radii: &[f32]) -> Self {
        debug_assert!((1..=3).contains(&radii.len()));
        // Insertion order matters. Don't shrink the head, enlarge the
        // base or sort by size to make an unstable stack look stable.
        Self {
            x,
            r: radii[0],
            torso: if radii.len() == 3 { radii[1] } else { 0. },
            head: if radii.len() > 1 {
                *radii.last().unwrap()
            } else {
                0.
            },
            bob: 1.,
        }
    }
    pub(super) fn reach(self) -> f32 {
        self.r.max(self.torso).max(self.head)
    }
    pub(super) fn height(self) -> f32 {
        if self.head <= 0. {
            return self.r * 2.;
        }
        let gap = if self.torso > 0. {
            separation(self.r, self.torso) + separation(self.torso, self.head)
        } else {
            separation(self.r, self.head)
        };
        self.r + gap + self.head
    }
    pub(super) fn contact(self, incoming: Snowball) -> f32 {
        let top = if self.head > 0. { self.head } else { self.r };
        self.height() - 2. * (1. - JOIN) * top.min(incoming.r)
    }
    fn mass(self) -> f32 {
        self.parts().iter().map(|r| (r / STANDARD_R).powi(3)).sum()
    }
    fn weakness(self) -> Option<usize> {
        if self.head == 0. {
            return None;
        }
        weak_layer(&self.parts()[..self.count()])
    }
}
impl Bank {
    pub(super) fn support(&self, b: Snowball) -> f32 {
        let sink = (b.r * 0.25).clamp(0.65, 4.);
        (self.depth(b.x) - sink).max(0.)
    }
    // Break only the failed tier. Anything supported above it drops under
    // gravity and can in turn break the next support on landing.
    fn fracture(&mut self, i: usize, layers: &[f32], failed: usize, width: f32) {
        self.taps = None;
        let original = self.balls.remove(i);
        let x = original.x;
        let lift = self.support(original);
        let center = layers[0]
            + layers[..=failed]
                .windows(2)
                .map(|pair| separation(pair[0], pair[1]))
                .sum::<f32>();
        let r = layers[failed];
        self.puff(x, lift + center, (10. + 2. * r) as usize);
        if failed > 0 {
            self.balls.push(Snowball::stack(x, &layers[..failed]));
        }
        if failed + 1 == layers.len() {
            return;
        }
        let mut upper = Snowball::stack(x, &layers[failed + 1..]);
        upper.bob = 0.;
        let top_lift = lift + center + separation(r, upper.r) - upper.r;
        if self.air.len() < MAX {
            self.air.push(Flight {
                ball: upper,
                lift: top_lift.max(0.),
                velocity: Vec2::ZERO,
                tossed: false,
            });
        } else {
            self.place(upper, x, width);
        }
    }
    fn crush(&mut self, immediate: bool, width: f32) {
        for i in (0..self.balls.len()).rev() {
            let b = self.balls[i];
            // Let the contact register briefly before the powder bursts.
            if (immediate || b.bob <= 0.62)
                && let Some(failed) = b.weakness()
            {
                self.fracture(i, &b.parts()[..b.count()], failed, width);
            }
        }
    }
    #[cfg(test)]
    pub(super) fn start(&mut self, x: f32, width: f32) {
        self.pick_up(x, self.nearest(x, width, 4.));
    }
    pub(super) fn pick_up(&mut self, x: f32, slot: Option<usize>) {
        self.taps = None;
        self.gathered.fill(0.);
        let ball = if let Some(i) = slot {
            self.balls.remove(i)
        } else {
            Snowball {
                x,
                r: SEED_R,
                ..Default::default()
            }
        };
        self.drag = Some(Drag {
            ball,
            last: x,
            rolling: slot.is_none(),
            origin: ball.x,
            offset: Vec2::ZERO,
            floor: 0.,
            grab_scale: self.scale,
            area: 0.,
        });
    }
    pub(super) fn cancel(&mut self, width: f32) {
        self.taps = None;
        let Some(d) = self.drag.take() else { return };
        // Esc, focus loss or dropping off the strip must not place a
        // new load at the last cursor position or crush another figure.
        if d.rolling {
            for (height, collected) in self.height.iter_mut().zip(&mut self.gathered) {
                *height = (*height + *collected).min(super::MAX_DEPTH);
                *collected = 0.;
            }
        } else {
            self.balls.push(Snowball {
                x: d.ball.within_rail(d.origin, width),
                ..d.ball
            });
        }
    }
    pub(super) fn roll(&mut self, x: f32, width: f32) {
        let Some(d) = &mut self.drag else { return };
        if d.rolling && (d.last - x).abs() * width > 0.1 {
            let dx = width / (N - 1) as f32;
            let a = x.min(d.last) * width;
            let b = x.max(d.last) * width;
            let mut area = 0.;
            for j in 0..N {
                let i = if x >= d.last { j } else { N - 1 - j };
                let h = &mut self.height[i];
                let at = i as f32 * dx;
                let dist = at - at.clamp(a, b);
                let reach = if (x < d.last) == (dist > 0.) {
                    18.
                } else {
                    8. + 0.58 * d.ball.r
                };
                let u = ((dist.abs() - 2.) / reach).clamp(0., 1.);
                let capacity = (MAX_SWEEP - d.area - area).max(0.);
                // A compacted ball collects progressively less at the lip.
                // Keep a soft, irregular edge rather than a vertical cut
                // where a single large pointer event filled the ball.
                let last = (capacity / (135. + *h * 13.0)).clamp(0., 1.);
                // A short movement should collect a short path, even
                // if a deep drift surrounds the initial pointer contact.
                let feather = ((b - a) / 9.).min(1.0);
                if capacity < 0.15 {
                    break;
                }
                let scoop = last * (2. - last) * if dist.abs() < dx * 0.45 { 1. } else { feather };
                let amount = (scoop * *h * (1. - u * u * (3. - 2. * u))).min(capacity / dx);
                if amount <= 0.0 {
                    continue;
                }
                let retained = (1. - amount / *h).max(0.);
                *h -= amount;
                self.gathered[i] += amount;
                self.fresh[i] *= retained;
                self.settling[i] *= retained;
                self.fresh_lip[i] *= retained;
                self.ledge[i] *= 1. - scoop * (1. - u);
                area += amount * dx;
            }
            // Packed snow occupies less space. Sweeping an empty stretch
            // creates no mass and therefore no collectible.
            d.area += area;
            d.ball.r = rolled_radius(d.area);
        }
        d.ball.x = x;
        d.last = x;
    }
    pub(super) fn nearest(&self, x: f32, width: f32, radius: f32) -> Option<usize> {
        self.balls
            .iter()
            .enumerate()
            .map(|(i, b)| (i, (b.x - x).abs() * width, b.reach()))
            .filter(|&(_, dist, r)| dist <= (r + radius) * self.scale)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _, _)| i)
    }
    fn puff(&mut self, x: f32, h: f32, size: usize) {
        for i in 0..size.min(128usize.saturating_sub(self.powder.len())) {
            let angle = ((i as f32) * 2.39996 + self.elapsed * 3.3).sin() * 1.41;
            let u = (i * 13 % 19) as f32 / 19.;
            self.powder.push(Powder {
                x,
                lift: h * (0.6 + 0.4 * u),
                velocity: vec2(angle.sin() * (33. + u * 58.), angle.cos() * (42. + u * 74.)),
                life: 0.31 + u * 0.21,
                returned: 0.,
                r: 0.52 + 1.08 * (1. - u),
            });
        }
    }
    pub(super) fn clear(&mut self, i: usize) {
        self.taps = None;
        let b = self.balls.remove(i);
        self.puff(b.x, self.support(b) + b.height() * 0.43, 18);
    }

    pub(super) fn tap(&mut self, slot: Option<usize>, now: f64, width: f32) {
        let previous = self.taps.take();
        let Some(i) = slot.filter(|&i| self.balls[i].head > 0.) else {
            return;
        };
        let count = previous
            .filter(|tap| tap.index == i && (0.0..=0.38).contains(&(now - tap.last)))
            .map_or(1, |tap| tap.count + 1);
        if count < 3 {
            self.taps = Some(super::Taps {
                index: i,
                count,
                last: now,
            });
            self.balls[i].bob = 1.;
            return;
        }
        let b = self.balls.remove(i);
        let mut center = self.support(b) + b.r;
        let mut previous = b.r;
        for (tier, &r) in b.parts()[..b.count()].iter().enumerate() {
            if tier > 0 {
                center += separation(previous, r);
            }
            self.shatter(b.x, center, r, tier, width);
            previous = r;
        }
    }

    fn shatter(&mut self, x: f32, center: f32, radius: f32, tier: usize, width: f32) {
        // Seed each disk from its centre outwards with a golden-angle
        // spiral. The rim flies outward, the core crumbles almost in place.
        let count = (16 + (radius * 1.65) as usize).min(80);
        let speed = 42. + 10. * radius.sqrt();
        for n in 0..count.min(384usize.saturating_sub(self.powder.len())) {
            let ray = Vec2::angled(n as f32 * 2.399963 + tier as f32 * 1.6 + self.elapsed);
            let u = ((n as f32 + 0.5) / count as f32).sqrt();
            let seed = ((n * 17 + tier * 11) % 29) as f32 / 29.;
            let spread = ray * u;
            let size = (0.60 + radius.sqrt() * 0.44) * (1. - 0.64 * seed);
            self.powder.push(Powder {
                x: x + spread.x * radius * self.scale / width,
                lift: (center + spread.y * radius) * self.scale,
                velocity: vec2(
                    spread.x * speed * (0.65 + 0.6 * seed) + self.wind * 0.35,
                    32. + seed * 54. + spread.y * speed * 0.67,
                ),
                life: 0.65 + 0.35 * seed + center / 380.,
                r: (size * self.scale).max(0.6),
                returned: (0.38 * radius * radius / count as f32).min(16.),
            });
        }
    }
    fn side_hit(&mut self, i: usize, shot: Flight, width: f32) {
        let b = self.balls[i];
        let layers = b.parts();
        let layers = &layers[..b.count()];
        let strike = shot.lift + shot.ball.r - self.support(b);
        let mut level = 0;
        let mut center = b.r;
        for pair in layers.windows(2) {
            let next = center + separation(pair[0], pair[1]);
            if strike <= center + (next - center) * pair[0] / (pair[0] + pair[1]) {
                break;
            }
            level += 1;
            center = next;
        }
        let impulse = shot.ball.mass() * shot.velocity.x.abs() / 305.;
        let q = layers[level] / STANDARD_R;
        let resistance = q.powi(2) * q.max(1.);
        // A tiny projectile can burst on a large snowman without wiping
        // it out. A heavy hit knocks out just the tier it actually struck.
        if impulse > resistance {
            self.fracture(i, layers, level, width);
        } else {
            self.balls[i].bob = 1.;
        }
        self.puff(
            shot.ball.x,
            shot.lift + shot.ball.r,
            (6. + shot.ball.r * 1.1) as usize,
        );
    }
    fn place(&mut self, mut b: Snowball, x: f32, width: f32) {
        if b.r < 2.8 {
            return;
        }
        self.taps = None;
        let pad = b.padding(width);
        b.x = x.clamp(pad, 1. - pad);
        if let Some(i) = self.nearest(b.x, width, b.r.max(6.)) {
            let other = self.balls[i];
            let mut merged = [0.; 6];
            let n = other.count();
            let total = n + b.count();
            merged[..n].copy_from_slice(&other.parts()[..n]);
            merged[n..total].copy_from_slice(&b.parts()[..b.count()]);
            let layers = &merged[..total];
            if total == 4
                && let Some(failed) = weak_layer(layers)
            {
                self.fracture(i, layers, failed, width);
                return;
            }
            if total <= 3 {
                let mut merged = Snowball::stack(other.x, layers);
                merged.x = merged.within_rail(other.x, width);
                self.balls[i] = merged;
                self.puff(other.x, other.height() * 0.58, 6);
                return;
            }
            // A light extra ball rolls off the finished figure. It
            // shouldn't destroy a stable snowman merely for being fourth.
            let step = (other.reach() + b.reach() + 6.) / width.max(1.);
            let direction = if b.x < other.x { -1. } else { 1. };
            let Some(x) = (1..=MAX)
                .flat_map(|k| [direction * k as f32, -direction * k as f32])
                .map(|k| other.x + step * k)
                .find(|at| {
                    (pad..=1. - pad).contains(at)
                        && self.nearest(*at, width, b.reach().max(6.)).is_none()
                })
            else {
                self.puff(b.x, other.height(), 9);
                return;
            };
            b.x = x;
        }
        if self.balls.len() >= MAX {
            self.balls.remove(0);
        }
        b.bob = 1.;
        self.balls.push(b);
    }
    pub(super) fn release(&mut self, x: f32, width: f32) {
        if let Some(d) = self.drag.take() {
            self.place(d.ball, x, width);
        }
    }
    pub(super) fn drop_at(&mut self, x: f32, width: f32, lift: f32, velocity: Vec2, motion: bool) {
        let Some(d) = self.drag else { return };
        if d.ball.r < 2.8 {
            self.drag = None;
            return;
        }
        // Rolling fast on the ledge still places the ball under the hand.
        // To toss it, lift off the ledge, then flick horizontally or upward.
        let aimed = self.nearest(x, width, d.ball.r.max(6.)).is_some();
        let tossed = lift > 3. && !aimed && (velocity.x.abs() > 320. || velocity.y < -160.);
        if !motion || aimed || (!tossed && lift < 1.5) || self.air.len() >= MAX {
            self.release(x, width);
            return;
        }
        self.drag = None;
        let mut ball = d.ball;
        ball.x = ball.within_rail(x, width);
        let speed = if tossed {
            vec2(
                (velocity.x * 0.72).clamp(-760., 760.),
                (-velocity.y * 0.46).clamp(48., 143.),
            )
        } else {
            Vec2::ZERO
        };
        // Lift is measured from the panel. A low sideways flick into a deep
        // bank starts on top of the local bed, never underneath the surface.
        let launch = if tossed {
            lift.max(self.support(ball) + 3.6)
        } else {
            lift
        };
        self.air.push(Flight {
            ball,
            lift: launch.min(42.),
            velocity: speed,
            tossed,
        });
    }
    pub(super) fn physics(&mut self, dt: f32, width: f32) {
        self.crush(false, width);
        self.powder.retain_mut(|f| {
            f.life -= dt;
            f.velocity.y -= 435. * dt;
            f.x += f.velocity.x * dt / width;
            f.lift += f.velocity.y * dt;
            if !(0.0..=1.0).contains(&f.x) || f.life <= 0. {
                return false;
            }
            let j = (f.x * (N - 1) as f32).round() as usize;
            if f.returned > 0. && f.velocity.y < 0. && f.lift <= self.height[j] {
                // Leave a shallow dusting where the broken snowman lands.
                let h = f.returned * (N - 1) as f32 / width;
                self.fresh[j] = (self.fresh[j] + h).min(super::MAX_DEPTH);
                return false;
            }
            f.lift > 0.
        });
        // Substeps also keep a fast ball from crossing a small target
        // without ever occupying the same screen position.
        for _ in 0..2 {
            let step = dt * 0.5;
            for k in (0..self.air.len()).rev() {
                let mut a = self.air[k];
                a.velocity.y -= 845. * step;
                a.lift += a.velocity.y * step;
                a.ball.x += a.velocity.x * step / width;
                let pad = a.ball.padding(width);
                if !(pad..=1. - pad).contains(&a.ball.x) {
                    self.air.swap_remove(k);
                    self.puff(a.ball.x.clamp(pad, 1. - pad), a.lift.max(2.), 12);
                    continue;
                }
                let contact = self.nearest(a.ball.x, width, a.ball.r).filter(|&i| {
                    let base = self.balls[i];
                    self.support(base) + base.contact(a.ball) >= a.lift
                });
                if let Some(i) = contact {
                    self.air.swap_remove(k);
                    if a.tossed && a.velocity.x.abs() > 145. {
                        self.side_hit(i, a, width);
                    } else {
                        self.place(a.ball, self.balls[i].x, width);
                    }
                } else if a.lift <= self.support(a.ball) {
                    if a.tossed && a.velocity.y < -125. && a.ball.head == 0. {
                        a.lift = self.support(a.ball) + 0.1;
                        a.velocity.y *= -0.26;
                        a.velocity.x *= 0.52;
                        self.air[k] = a;
                        self.puff(a.ball.x, 2., 5);
                    } else {
                        self.air.swap_remove(k);
                        self.place(a.ball, a.ball.x, width);
                    }
                } else {
                    self.air[k] = a;
                }
            }
        }
    }
    pub(super) fn rest(&mut self, width: f32) {
        loop {
            self.crush(true, width);
            let Some(a) = self.air.pop() else { break };
            self.place(a.ball, a.ball.x, width);
        }
        self.powder.clear();
        for b in &mut self.balls {
            b.bob = 0.;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const W: f32 = 950.;
    fn stack(b: &mut Bank, r: &[f32]) {
        b.place(Snowball::stack(0.5, r), 0.5, W);
    }
    fn tick(b: &mut Bank, n: usize) {
        for _ in 0..n {
            b.advance(b.last + 1. / 60., W);
        }
    }
    fn started() -> Bank {
        let mut b = Bank::seeded(457);
        b.last = 0.1;
        b
    }
    #[test]
    fn short_sweep_still_makes_small_ball_in_deep_snow() {
        for width in [460., 950., 1536., 2560.] {
            let mut b = started();
            b.height.fill(20.);
            b.start(0.1, width);
            b.roll(0.1 + 5. / width, width);
            let tiny = b.drag.unwrap().ball.r;
            assert!((2.8..6.3).contains(&tiny), "{width}: {tiny}");
            b.roll(0.1 + 130. / width, width);
            assert!(b.drag.unwrap().ball.r > 10.);
            b.cancel(width);
            assert!(b.height.iter().all(|h| (*h - 20.).abs() < 0.001));
        }
    }

    #[test]
    fn mass_based_impact_cancelling_and_ordinary_high_drops() {
        let mut b = started();
        b.height.fill(15.);
        stack(&mut b, &[10., 9., 8.]);
        b.start(0.12, W);
        b.roll(0.5, W);
        b.cancel(W);
        assert!(b.height.iter().all(|h| (*h - 15.).abs() < 0.001));
        assert_eq!(b.balls[0].parts(), [10., 9., 8.]);
        let mut shot = Flight {
            ball: Snowball::stack(0.5, &[3.]),
            lift: 6.,
            velocity: vec2(760., 0.),
            tossed: true,
        };
        b.side_hit(0, shot, W);
        assert_eq!(b.balls[0].parts(), [10., 9., 8.]);
        b.start(0.5, W);
        b.drop_at(0.7, W, 41., Vec2::ZERO, true);
        tick(&mut b, 45);
        assert_eq!(b.balls[0].parts(), [10., 9., 8.]);
        shot.ball = Snowball::stack(0.7, &[10.]);
        b.side_hit(0, shot, W);
        tick(&mut b, 45);
        assert_eq!(b.balls[0].parts(), [9., 8., 0.]);
    }

    #[test]
    fn exact_radii_and_order_survive_settling_pickup_cancel_and_resize() {
        let mut b = started();
        let radii = [8.5, 6.9, 8.7];
        for (i, &r) in radii.iter().enumerate() {
            stack(&mut b, &[r]);
            tick(&mut b, 50);
            assert_eq!(b.balls.len(), 1);
            assert_eq!(&b.balls[0].parts()[..=i], &radii[..=i]);
        }
        b.start(0.5, 1400.);
        b.roll(0.3, 1400.);
        assert_eq!(b.drag.unwrap().ball.parts(), radii);
        b.cancel(1400.);
        assert_eq!(b.balls[0].parts(), radii);
        b.start(0.5, 450.);
        b.drop_at(0.75, 450., 5., Vec2::ZERO, true);
        tick(&mut b, 45);
        assert_eq!(b.balls[0].parts(), radii);
        assert_eq!(b.balls[0].x, 0.75);
    }
    #[test]
    fn assembled_pair_goes_above_single_and_three_standard_balls_fit() {
        let mut b = started();
        stack(&mut b, &[10.2]);
        stack(&mut b, &[7.1, 6.3]);
        tick(&mut b, 60);
        assert_eq!(b.balls[0].parts(), [10.2, 7.1, 6.3]);
        b.balls.clear();
        b.height.fill(18.);
        for _ in 0..3 {
            stack(&mut b, &[STANDARD_R]);
            tick(&mut b, 30);
        }
        let tower = b.balls[0];
        assert_eq!(tower.parts(), [STANDARD_R; 3]);
        assert!(tower.height() < super::super::SPACE - 4.);
    }
    #[test]
    fn increasing_support_increases_the_load_limit_continuously() {
        for r in [3., 4., 5., 6., 6.5] {
            let threshold = (YIELD * STANDARD_R * r * r).cbrt();
            assert!(threshold < STANDARD_R);
            assert_eq!(weak_layer(&[r, threshold - 0.01]), None);
            assert_eq!(weak_layer(&[r, threshold + 0.01]), Some(0));
            assert_eq!(weak_layer(&[r + 0.2, threshold + 0.01]), None);
        }
        assert_eq!(weak_layer(&[6., STANDARD_R]), Some(0));
        assert_eq!(weak_layer(&[7., STANDARD_R]), None);
    }
    #[test]
    fn overloaded_base_breaks_and_top_falls_intact() {
        let mut b = started();
        stack(&mut b, &[4.]);
        stack(&mut b, &[10.]);
        assert_eq!(b.balls[0].parts(), [4., 10., 0.]);
        tick(&mut b, 9);
        assert!(b.balls.is_empty() && !b.powder.is_empty());
        assert_eq!(b.air.len(), 1);
        assert_eq!(b.air[0].ball.r, 10.);
        let first = b.air[0].lift;
        tick(&mut b, 1);
        assert!(b.air[0].lift < first);
        tick(&mut b, 45);
        assert_eq!(b.balls.len(), 1);
        assert_eq!(b.balls[0].parts(), [10., 0., 0.]);
        assert!(b.air.is_empty());
    }
    #[test]
    fn combined_weight_and_load_transfers_after_middle_breaks() {
        let mut b = started();
        stack(&mut b, &[8., 9.5]);
        tick(&mut b, 30);
        assert_eq!(b.balls[0].parts(), [8., 9.5, 0.]);
        stack(&mut b, &[9.5]);
        tick(&mut b, 60);
        assert_eq!(b.balls[0].parts(), [9.5, 9.5, 0.]);
        for (base, expected) in [(9., [9., 10., 0.]), (5., [10., 0., 0.])] {
            let mut b = started();
            stack(&mut b, &[base, 3.8]);
            stack(&mut b, &[10.]);
            tick(&mut b, 60);
            assert_eq!(b.balls.len(), 1);
            assert!(b.air.is_empty());
            assert_eq!(b.balls[0].parts(), expected);
        }
    }
    #[test]
    fn fourth_light_ball_rolls_off_and_heavy_one_crushes_only_weak_layer() {
        let mut b = started();
        stack(&mut b, &[STANDARD_R; 3]);
        stack(&mut b, &[3.]);
        tick(&mut b, 60);
        assert_eq!(b.balls.len(), 2);
        assert_eq!(b.balls[0].parts(), [STANDARD_R; 3]);
        assert_ne!(b.balls[0].x, b.balls[1].x);
        stack(&mut b, &[10.]);
        tick(&mut b, 60);
        assert_eq!(b.balls.len(), 2);
        assert_eq!(
            b.balls.iter().find(|f| f.x == 0.5).unwrap().parts(),
            [STANDARD_R, STANDARD_R, 10.]
        );
    }
    #[test]
    fn strength_is_independent_of_motion_and_frame_rate() {
        for n in [0, 5, 20, 60, 144] {
            let mut b = started();
            stack(&mut b, &[5., 4., 10.]);
            if n == 0 {
                b.rest(W)
            } else {
                for _ in 0..n {
                    b.advance(b.last + 1. / n as f64, W);
                }
            }
            assert_eq!(b.balls.len(), 1);
            assert_eq!(b.balls[0].parts(), [10., 0., 0.]);
            assert!(b.air.is_empty());
        }
    }
}
