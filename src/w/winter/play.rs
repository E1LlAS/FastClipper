//! Snowballs stay on this panel. Positions are normalized only horizontally,
//! so changing the window width does not change gravity or a figure's size.
use super::{Bank, Drag, JOIN, MAX, N, STANDARD_R, Snowball, impact::GRAVITY};
use egui::{Vec2, vec2};

#[derive(Clone, Copy)]
pub(super) struct Flight {
    pub ball: Snowball,
    pub lift: f32,
    pub velocity: Vec2,
    pub tossed: bool,
    pub landing: Option<super::impact::Landing>,
    apex: f32,
}

impl Flight {
    pub(super) fn launch(ball: Snowball, lift: f32, velocity: Vec2, tossed: bool) -> Self {
        // The parabola's apex is invariant until the next bounce. A release
        // with downward speed may have its mathematical apex in the past.
        let apex = lift + velocity.y * velocity.y / (2. * GRAVITY);
        Self { ball, lift, velocity, tossed, landing: None, apex }
    }

    fn touch_down(&mut self, previous_lift: f32, surface: f32) {
        // A sideways hit can already be below the top of a tower. Keep its
        // actual strike height instead of lifting it onto the top tier.
        if previous_lift >= surface && self.velocity.y <= 0. {
            self.lift = surface;
            self.velocity.y = -(2. * GRAVITY * (self.apex - surface).max(0.)).sqrt();
        }
    }
}
#[derive(Clone, Copy)]
pub(super) struct Powder {
    pub x: f32,
    pub lift: f32,
    pub velocity: Vec2,
    pub life: f32,
    pub r: f32,
    pub returned: f32,
    // Solid fragments keep their broken outline throughout the arc.
    // None is a diffuse puff of fine snow.
    pub shape: Option<u32>,
}
// Weight grows with volume. Ordinary snow has a fixed yield stress.
// A large, repeatedly compressed base can carry two balls of its own
// size. A heavy enough upper tier still crushes a smaller support.
const YIELD: f32 = 2.5;
// Projected area of the swept bank, independent of pointer event rate.
// The broader contact patch on a large ball picks up a deeper layer.
pub(super) const SEED_R: f32 = 1.55;

// Keep the full handmade silhouette clear, including the small collision
// cushion on tiny balls. The extra 7 pt preferred spacing is optional.
pub(super) fn landing_gap(sum: f32) -> f32 {
    (sum * 1.07).max(sum * 1.06 + 0.65)
}

pub(super) fn packed_area(area: f32) -> f32 {
    let fraction = area * area / (area * area + 2800.0_f32.powi(2));
    area * (0.255 + 0.60 * fraction)
}

pub(super) fn sweep_capacity(start: f32, limit: f32) -> f32 {
    // Invert the monotonic packing curve before touching the bank. This
    // keeps the uncollected edge intact, even on a single very long drag.
    let room = (limit * limit - start * start).max(0.) * std::f32::consts::PI;
    if room == 0. { return 0.; }
    let mut lower = room / 0.855;
    let mut upper = room / 0.255;
    for _ in 0..24 {
        let mid = 0.5 * (lower + upper);
        if packed_area(mid) <= room {
            lower = mid;
        } else {
            upper = mid;
        }
    }
    lower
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
    #[cfg(test)]
    pub(super) fn stack(x: f32, radii: &[f32]) -> Self {
        let seeds: [u32; 3] = std::array::from_fn(|i| x.to_bits().wrapping_add(i as u32));
        Self::from_parts(x, radii, &seeds[..radii.len()])
    }
    pub(super) fn from_parts(x: f32, radii: &[f32], shapes: &[u32]) -> Self {
        debug_assert!((1..=3).contains(&radii.len()));
        debug_assert_eq!(radii.len(), shapes.len());
        let mut seeds = [0; 3];
        seeds[..shapes.len()].copy_from_slice(shapes);
        // Insertion order matters. Don't shrink the head, enlarge the
        // base or sort by size to make an unstable stack look stable.
        Self {
            x,
            shelf: None,
            r: radii[0],
            torso: if radii.len() == 3 { radii[1] } else { 0. },
            head: if radii.len() > 1 {
                *radii.last().unwrap()
            } else {
                0.
            },
            bob: 1.,
            seeds,
            squeeze: 0.,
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
        if let Some(lift)=self.shelves.support(b,self.span) { return lift; }
        let sink = (b.r * 0.25).clamp(0.65, 4.);
        (self.depth(b.x) - sink).max(0.)
    }
    // Break only the failed tier. Anything supported above it drops under
    // gravity and can in turn break the next support on landing.
    fn fracture(&mut self, i: usize, layers: &[f32], seeds: &[u32], failed: usize, width: f32) {
        let original = self.balls.remove(i);
        let x = original.x;
        let lift = self.support(original);
        let center = layers[0]
            + layers[..=failed]
                .windows(2)
                .map(|pair| separation(pair[0], pair[1]))
                .sum::<f32>();
        let r = layers[failed];
        let scale = self.visible(original, width).r / original.r;
        self.shatter(x, lift + center * scale, r, failed, width, scale);
        if failed > 0 {
            self.balls.push(Snowball { shelf: original.shelf,
                ..Snowball::from_parts(x, &layers[..failed], &seeds[..failed]) });
        }
        if failed + 1 == layers.len() {
            return;
        }
        let mut upper = Snowball::from_parts(x, &layers[failed + 1..], &seeds[failed + 1..layers.len()]);
        upper.bob = 0.;
        let top_lift = lift + center + separation(r, upper.r) - upper.r;
        if self.air.len() < MAX {
            self.air.push(Flight::launch(upper, top_lift.max(0.), Vec2::ZERO, false));
        } else {
            upper.shelf = original.shelf;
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
                self.fracture(i, &b.parts()[..b.count()], &b.seeds, failed, width);
            }
        }
    }
    #[cfg(test)]
    pub(super) fn start(&mut self, x: f32, width: f32) {
        self.pick_up(x, self.nearest_on(None, x, width, 4.), width);
    }
    fn room_for_new_ball(&self, shelf: Option<egui::Id>, x: f32, width: f32) -> bool {
        // Reserve ground for balls already in flight. Splitting a stack may
        // temporarily exceed this budget, but it never creates new snow.
        if self.balls.len() + self.air.len() >= MAX { return false; }
        if self.balls.iter().any(|b| b.shelf == shelf && b.count() < 3) { return true; }
        // A narrow window can fill up with completed towers before MAX.
        // Use the smallest playable ball and the same snap distance as place.
        let probe = Snowball { shelf, r: 2.8, ..Default::default() };
        self.free_slot(probe, x, 1., width, None)
            .is_some_and(|at| self.nearest_on(shelf, at, width, 6.).is_none())
    }

    #[cfg(test)]
    pub(super) fn pick_up(&mut self, x: f32, slot: Option<usize>, width: f32) {
        self.pick_up_on(None, x, slot, width);
    }

    pub(super) fn pick_up_on(&mut self, shelf: Option<egui::Id>, x: f32, slot: Option<usize>, width: f32) {
        if slot.is_none() && !self.room_for_new_ball(shelf, x, width) {
            // Reject this press before collecting a flake or disturbing the
            // drift. A later landing must not restart this same press.
            self.press = None;
            self.last_action = Some((super::Action::Full, self.last));
            return;
        }
        self.gathered.fill(0.);
        self.shelves.undo(false);
        self.absorbed.clear();
        self.last_action = None;
        let ball = if let Some(i) = slot {
            self.balls.remove(i)
        } else {
            self.next_shape = self.next_shape.wrapping_add(0x9e37_79b9);
            Snowball {
                shelf,
                x,
                r: SEED_R,
                seeds: [self.next_shape, 0, 0],
                ..Default::default()
            }
        };
        self.drag = Some(Drag {
            ball,
            last: ball.x,
            source: slot.map(|_| ball),
            offset: Vec2::ZERO,
            previous: egui::Pos2::ZERO,
            origin: egui::Pos2::ZERO,
            area: 0.,
        });
    }
    pub(super) fn cancel(&mut self, width: f32) {
        let Some(d) = self.drag.take() else { return };
        self.shelves.undo(true);
        for mut b in self.absorbed.drain(..).chain(d.source) {
            b.x = b.within_rail(b.x, width);
            if let Some(lift) = self.shelves.lost_lift(b, self.span) {
                b.shelf = None;
                self.air.push(Flight::launch(b, lift, Vec2::ZERO, false));
            } else {
                self.balls.push(b);
            }
        }
        // Esc, focus loss or dropping outside the window must not place a
        // new load at the last cursor position or crush another figure.
        if d.area > 0. {
            for (height, collected) in self.height.iter_mut().zip(&mut self.gathered) {
                *height = (*height + *collected).min(super::MAX_DEPTH);
                *collected = 0.;
            }
        }
    }
    pub(super) fn roll(&mut self, x: f32, width: f32) {
        let limit = self.radius_limit.min(width * 0.31);
        let Some(d) = &mut self.drag else { return };
        if d.ball.head <= 0. && (d.last - x).abs() * width > 0.1 {
            let start = d.source.map_or(SEED_R, |b| b.r);
            let remaining = sweep_capacity(start, limit) - d.area;
            if let Some(key) = d.ball.shelf {
                let area = self.shelves.scoop(key, d.last*width, x*width, d.ball.r, remaining);
                d.area += area;
                if area > 0. {
                    d.ball.r = (start * start + packed_area(d.area) / std::f32::consts::PI).sqrt().min(limit);
                }
                d.ball.x = x;
                d.last = x;
                return;
            }
            let dx = width / (N - 1) as f32;
            let a = x.min(d.last) * width;
            let b = x.max(d.last) * width;
            let mut area = 0.;
            for j in 0..N {
                if area >= remaining { break; }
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
                // A short movement should collect a short path, even
                // if a deep drift surrounds the initial pointer contact.
                let feather = ((b - a) / 9.).min(1.0);
                let scoop = if dist.abs() < dx * 0.45 { 1. } else { feather };
                let amount = (scoop * *h * (1. - u * u * (3. - 2. * u))).min((remaining - area) / dx);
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
            if area > 0. {
                d.area += area;
                d.ball.r = (start * start + packed_area(d.area) / std::f32::consts::PI).sqrt().min(limit);
            }
        }
        d.ball.x = x;
        d.last = x;
    }
    fn nearest_on(&self, shelf: Option<egui::Id>, x: f32, width: f32, radius: f32) -> Option<usize> {
        self.balls
            .iter()
            .enumerate()
            .filter(|(_,b)| b.shelf == shelf)
            .map(|(i, &b)| (i, (b.x - x).abs() * width, self.visible(b, width).reach()))
            .filter(|&(_, dist, r)| dist <= r + radius)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _, _)| i)
    }
    pub(super) fn stack_target(&self, b: Snowball, width: f32, lift: f32) -> Option<usize> {
        self.balls.iter().copied().enumerate().filter_map(|(i,other)| {
            let side = (other.x-b.x).abs()*width;
            let shown = self.visible(other,width);
            if side > shown.reach()+b.r.max(6.) { return None; }
            let base = self.support(other);
            if other.shelf.is_some() && lift + 3. < base { return None; }
            if lift > base + shown.contact(self.visible(b,width)) + 12. { return None; }
            Some((i,side))
        }).min_by(|a,b| a.1.total_cmp(&b.1)).map(|pair|pair.0)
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
                shape: None,
            });
        }
    }
    /// Hit test the same projected circles as the painter, including the
    /// head's gaze. A near miss can still target a tiny head, but an actual
    /// hit always takes priority over a neighbouring ball's extra padding.
    pub(super) fn pick_tier(&self, rail: egui::Rect, floor: f32, mouse: egui::Pos2) -> Option<(usize, usize)> {
        let mut best = None;
        let mut score = f32::INFINITY;
        for (i, &b) in self.balls.iter().enumerate().rev() {
            let foot = self.foot(rail, floor, b);
            let look = self.resting_gaze(i, rail, floor, Some(mouse)).x;
            let circles = self.visible(b, rail.width()).circles(foot, look);
            for tier in (0..b.count()).rev() {
                let (center, r) = circles[tier];
                let d = center.distance(mouse);
                if d > (r * 1.07 + 1.5).max(6.) { continue; }
                let r = super::figure::edge_radius(r, mouse - center, b.seeds[tier]);
                if d > (r + 1.5).max(6.) { continue; }
                let rank = if d <= r { d / r.max(1.) } else { 1. + d - r };
                if rank < score {
                    score = rank;
                    best = Some((i, tier));
                }
            }
        }
        best
    }

    // Every free interval starts or ends at a rail or a neighbour's edge.
    // Include reserved landing sites so simultaneous arcs cannot claim one gap.
    fn occupied(&self, shelf: Option<egui::Id>, width: f32, moving: Option<usize>,
        base: Option<usize>) -> Vec<(f32, f32)> {
        // Keep the original index until after filtering by support. A row
        // of figures on a lower card must neither block nor shift this one.
        let fixed = self.balls.iter().copied().enumerate().filter_map(|(i, mut b)| {
            if b.shelf != shelf { return None; }
            if base == Some(i) { b.torso = 0.; b.head = 0.; }
            Some(b)
        });
        fixed.chain(self.air.iter().enumerate().filter_map(|(i, f)| {
            if moving == Some(i) || f.ball.shelf != shelf { return None; }
            f.landing.map(|plan| Snowball { x: plan.x, ..f.ball })
        })).map(|b| (b.x, self.visible(b, width).reach())).collect()
    }

    pub(super) fn landing_band(&self, ball: Snowball, width: f32) -> Option<(f32, f32)> {
        let pad = ball.padding(width);
        if ball.shelf.is_none() { return Some((pad, 1. - pad)); }
        let (left, right) = self.shelves.band(ball.shelf)?;
        let radius = self.visible(ball, width).reach() * 1.07 / width;
        let lo = pad.max(left + radius);
        let hi = (1. - pad).min(right - radius);
        (lo <= hi).then_some((lo, hi))
    }

    fn slots(&self, ball: Snowball, side: f32, width: f32, occupied: &[(f32, f32)], extra: f32) -> Vec<f32> {
        let Some((lo, hi)) = self.landing_band(ball, width) else { return Vec::new() };
        let x = ball.x.clamp(lo, hi);
        let r = self.visible(ball, width).reach();
        let gap = |other| (landing_gap(r + other) + extra) / width;
        let mut sites = Vec::with_capacity(3 + 2 * occupied.len());
        sites.extend([x, lo, hi]);
        for &(at, size) in occupied {
            let d = gap(size);
            sites.extend([at + side * d, at - side * d]);
        }
        sites.retain(|&at| (lo..=hi).contains(&at) &&
            occupied.iter().all(|&(other, size)| (at - other).abs() + 0.001 / width >= gap(size)));
        let rank = |at: f32| (at - x).abs() * width + if (at - x) * side < 0. { 0.5 } else { 0. };
        sites.sort_unstable_by(|&a, &b| rank(a).total_cmp(&rank(b)));
        sites
    }

    pub(super) fn free_slot(&self, ball: Snowball, x: f32, side: f32, width: f32, moving: Option<usize>) -> Option<f32> {
        let occupied = self.occupied(ball.shelf, width, moving, None);
        [7., 0.].into_iter().find_map(|extra| {
            self.slots(Snowball { x, ..ball }, side, width, &occupied, extra).first().copied()
        })
    }

    // Try both upper pieces together before committing either. A preferred
    // centre may divide the only usable gap in two, so also try its ends.
    // If even a tight fit fails, pressure can still save one piece. A click
    // requires every piece to fit and rejects that partial result.
    pub(super) fn loose_parts(&self, b: Snowball, base: Option<usize>, width: f32, sign: f32,
        travel: [f32; 2]) -> [Option<Snowball>; 2] {
        let mut occupied = self.occupied(b.shelf, width, None, base);
        let piece = |i: usize, side: f32| {
            let mut p = Snowball::from_parts(b.x, &[b.parts()[i]], &[b.seeds[i]]);
            p.shelf = b.shelf;
            p.x = p.within_rail(b.x, width) + side * travel[i - 1] / width;
            p
        };
        let first = piece(1, -sign);
        let second = (b.count() == 3).then(|| piece(2, sign));
        let r = self.visible(first, width).r;
        let mut partial = [None, None];
        for extra in [7., 0.] {
            for x in self.slots(first, -sign, width, &occupied, extra) {
                let one = Some(Snowball { x, ..first });
                let Some(other) = second else { return [one, None] };
                if partial[0].is_none() { partial[0] = one; }
                occupied.push((x, r));
                let next = self.slots(other, sign, width, &occupied, extra);
                occupied.pop();
                if let Some(&x) = next.first() {
                    return [one, Some(Snowball { x, ..other })];
                }
            }
        }
        if partial[0].is_none() && let Some(other) = second
            && let Some(&x) = self.slots(other, sign, width, &occupied, 0.).first() {
            partial[1] = Some(Snowball { x, ..other });
        }
        partial
    }

    fn settle(&mut self, a: Flight, width: f32) {
        if a.landing.is_some() {
            // The arc already ended on valid ground. Never search for a
            // different centre here: that would teleport the last frame.
            self.balls.push(Snowball { bob: 1., ..a.ball });
        } else {
            self.place(a.ball, a.ball.x, width);
        }
    }

    pub(super) fn split(&mut self, i: usize, width: f32) {
        let Some(&b) = self.balls.get(i).filter(|b| b.head > 0.) else { return };
        let parts = self.loose_parts(b, Some(i), width, 1., [0., 0.]);
        if parts.iter().flatten().count() != b.count() - 1 {
            self.last_action = Some((super::Action::SplitBlocked, self.last));
            return;
        }
        self.last_action = Some((super::Action::Split, self.last));
        // Bypass place(): its normal job is to merge neighbouring balls.
        // Separating an existing stack must not consume a slot or eject
        // another figure when the bank is already full.
        self.balls[i] = Snowball { shelf: b.shelf, ..Snowball::from_parts(b.x, &[b.r], &b.seeds[..1]) };
        self.balls.extend(parts.into_iter().flatten());
    }

    pub(super) fn remove_tier(&mut self, i: usize, tier: usize, width: f32) {
        let Some(&b) = self.balls.get(i).filter(|b| tier < b.count()) else { return };
        self.last_action = Some((super::Action::Removed, self.last));
        // Reuse the physical support failure so all upper tiers fall as
        // one unit, keeping the radii and order of all surviving parts.
        self.fracture(i, &b.parts()[..b.count()], &b.seeds, tier, width);
    }
    pub(super) fn shatter(&mut self, x: f32, center: f32, radius: f32, tier: usize, width: f32, scale: f32) {
        let count = (16 + (radius * 1.65) as usize).min(80)
            .min(384usize.saturating_sub(self.powder.len()));
        if count == 0 { return; }
        let r = radius * scale;
        // A separate stream keeps impacts independent from the weather.
        let mut state = self.seed as u32 ^ self.elapsed.to_bits() ^ x.to_bits() ^ tier as u32;
        let mut random = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 * (1. / 16_777_216.)
        };
        let flip = if random() < 0.5 { -1. } else { 1. };
        // Large pieces break away along unequal faults. Most of the grit
        // follows those pieces or stays low against the crushed foot.
        let sites = [(-0.16, 0.31), (0.44, 0.25), (-0.56, 0.71), (0.17, 0.94),
            (-0.74, 0.14), (0.75, 0.58), (-0.21, 1.24)].map(|(x, y)| {
                vec2((x + 0.28 * (random() - 0.5)) * flip, y + 0.17 * (random() - 0.5))
            });
        let chunks = (2 + (r.sqrt() * 0.53) as usize).min(sites.len()).min(count);
        let speed = 38. + 13. * r.sqrt();
        for n in 0..count {
            let site = sites[n % chunks];
            let mist = n >= chunks && n >= count - count / 8;
            let large = n < chunks;
            let (mut delta, size) = if large {
                (site, (0.11 + 0.12 * random()) * r.min(122.) + 0.8)
            } else if mist {
                // Fine snow stays in a shallow plume around the contact
                // patch. It has no reason to follow the airborne chunks.
                let at = vec2((random() - 0.5) * 1.66, 0.05 + 0.14 * random().powi(2));
                (at, 1.6 + (0.12 + 0.15 * random()) * r)
            } else {
                let offset = if random() < 0.37 {
                    vec2((random() + random() - 1.) * 0.94, 0.05 + random().powi(2) * 0.29)
                } else {
                    site + vec2(random() - 0.5, random() - 0.5) * 0.63
                };
                (offset, 0.63 + (0.045 + 0.42 * random().powi(2)) * r.sqrt())
            };
            delta.y = delta.y.max(0.055);
            let spray = (0.48 + 0.72 * random()) * if mist { 0.52 } else { 1. };
            let up = if mist { 6. + 21. * random() }
                else if large { 16. + 40. * random() } else { 20. + 95. * random() };
            let shape = (!mist).then(|| (random() * 16_777_216.) as u32);
            self.powder.push(Powder {
                x: x + delta.x * r / width,
                lift: center + (delta.y - 1.) * r,
                velocity: vec2(delta.x * speed * spray + self.wind * 0.28, up),
                life: if mist { 0.20 + 0.13 * random() } else { 0.76 + 0.32 * random() + center / 380. },
                r: size,
                shape,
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
            self.fracture(i, layers, &b.seeds, level, width);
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
        let pad = b.padding(width);
        b.x = x.clamp(pad, 1. - pad);
        if let Some(i) = self.nearest_on(b.shelf, b.x, width, b.r.max(6.)) {
            let other = self.balls[i];
            let mut merged = [0.; 6];
            let n = other.count();
            let total = n + b.count();
            merged[..n].copy_from_slice(&other.parts()[..n]);
            merged[n..total].copy_from_slice(&b.parts()[..b.count()]);
            let mut seeds = [0; 6];
            seeds[..n].copy_from_slice(&other.seeds[..n]);
            seeds[n..total].copy_from_slice(&b.seeds[..b.count()]);
            let layers = &merged[..total];
            if total == 4
                && let Some(failed) = weak_layer(layers)
            {
                self.fracture(i, layers, &seeds[..total], failed, width);
                return;
            }
            if total <= 3 {
                let mut merged = Snowball::from_parts(other.x, layers, &seeds[..total]);
                merged.shelf = other.shelf;
                merged.x = merged.within_rail(other.x, width);
                self.balls[i] = merged;
                self.last_action = Some((super::Action::Stack, self.last));
                self.puff(other.x, self.support(other) + other.height() * 0.58, 6);
                return;
            }
            // A light extra ball rolls off the finished figure. It
            // shouldn't destroy a stable snowman merely for being fourth.
            let direction = if b.x < other.x { -1. } else { 1. };
            // Search actual gap boundaries, not a fixed sequence of steps
            // that can miss a narrow opening in a crowded row.
            let Some(at) = self.free_slot(b, other.x, direction, width, None) else {
                self.shatter(b.x, self.support(b) + b.r, b.r, 0, width, self.visible(b, width).r / b.r);
                return;
            };
            b.x = at;
        }
        // Space for new snow was checked at pick-up. Every existing figure,
        // including a returning flight or a split tier, keeps its identity.
        b.bob = 1.;
        self.balls.push(b);
        self.last_action = Some((if b.head > 0. {super::Action::Stack} else {super::Action::Single}, self.last));
    }
    pub(super) fn release(&mut self, x: f32, width: f32) {
        if let Some(d) = self.drag.take() {
            self.place(d.ball, x, width);
        }
    }
    pub(super) fn drop_at(&mut self, x: f32, width: f32, lift: f32, velocity: Vec2, motion: bool) {
        let Some(d) = self.drag else { return };
        self.absorbed.clear();
        if d.ball.r < 2.8 {
            self.drag = None;
            return;
        }
        // Rolling fast on the ledge still places the ball under the hand.
        // To toss it, lift off the ledge, then flick horizontally or upward.
        let aimed = self.nearest_on(d.ball.shelf, x, width, d.ball.r.max(6.)).is_some_and(|i| {
            let base = self.balls[i];
            lift <= self.support(base) + self.visible(base, width).contact(self.visible(d.ball, width)) + 12.
        });
        let bed = self.shelves.support(Snowball { x, ..d.ball }, self.span).unwrap_or(0.);
        let tossed = lift - bed > 3. && !aimed && (velocity.x.abs() > 320. || velocity.y < -160.);
        if !motion || aimed || (!tossed && lift - bed < 1.5) || self.air.len() >= MAX {
            if !motion && lift - bed > 1.5 && !aimed && let Some(d)=&mut self.drag {
                d.ball.x = d.ball.within_rail(x, width);
                d.ball.shelf=self.shelves.crossing(d.ball,self.span,lift,0.);
            }
            self.release(x, width);
            return;
        }
        self.drag = None;
        let mut ball = d.ball;
        ball.shelf = None;
        ball.x = ball.within_rail(x, width);
        let speed = if velocity.y > 180. {
            vec2((velocity.x * 0.58).clamp(-680., 680.), (-velocity.y * 0.61).max(-990.))
        } else if tossed {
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
        let ceiling = (self.span - super::view::HEADROOM - self.visible(ball, width).height()).max(0.);
        self.air.push(Flight::launch(ball, launch.min(ceiling), speed, tossed));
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
                if let Some(plan) = a.landing {
                    match self.advance_survivor(k, &mut a, plan, step, width) {
                        Some(false) => self.air[k] = a,
                        Some(true) => {
                            self.air.swap_remove(k);
                            self.settle(a, width);
                        }
                        None => {
                            self.air.swap_remove(k);
                            let r = self.visible(a.ball, width).r;
                            self.shatter(a.ball.x, a.lift + r, a.ball.r, 0, width, r / a.ball.r);
                        }
                    }
                    continue;
                }
                let prev_lift = a.lift;
                a.lift += (a.velocity.y - 0.5 * GRAVITY * step) * step;
                a.velocity.y -= GRAVITY * step;
                a.ball.x += a.velocity.x * step / width;
                let pad = a.ball.padding(width);
                if !(pad..=1. - pad).contains(&a.ball.x) {
                    self.air.swap_remove(k);
                    self.puff(a.ball.x.clamp(pad, 1. - pad), a.lift.max(2.), 12);
                    continue;
                }
                a.ball.shelf = self.shelves.crossing(a.ball, self.span, prev_lift, a.lift);
                let contact = self.stack_target(a.ball,width,a.lift).and_then(|i| {
                    let base = self.balls[i];
                    let level = self.support(base) + self.visible(base, width).contact(self.visible(a.ball, width));
                    (level >= a.lift).then_some((i, level))
                });
                if let Some((i, level)) = contact {
                    a.ball.shelf = self.balls[i].shelf;
                    self.air.swap_remove(k);
                    a.touch_down(prev_lift, level);
                    if -a.velocity.y >= self.impact_speed(a.ball) {
                        self.collapse(a.ball, a.lift.max(0.), a.velocity, width);
                        self.balls[i].bob = 1.;
                    } else if a.tossed && a.velocity.x.abs() > 145. {
                        self.side_hit(i, a, width);
                    } else {
                        self.place(a.ball, self.balls[i].x, width);
                    }
                } else if a.lift <= self.support(a.ball) {
                    let bed = self.support(a.ball);
                    a.touch_down(prev_lift, bed);
                    if -a.velocity.y >= self.impact_speed(a.ball) {
                        self.air.swap_remove(k);
                        self.collapse(a.ball, bed, a.velocity, width);
                    } else if a.tossed && a.velocity.y < -125. && a.ball.head == 0. {
                        let bounce = vec2(a.velocity.x * 0.52, -a.velocity.y * 0.26);
                        a.ball.shelf=None;
                        self.air[k] = Flight::launch(a.ball, bed + 0.1, bounce, true);
                        self.puff(a.ball.x, bed+2., 5);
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
            let Some(mut a) = self.air.pop() else { break };
            // With animation disabled the intermediate frames are omitted.
            if let Some(plan) = a.landing {
                let Some(at) = self.free_slot(a.ball, plan.x, a.velocity.x.signum(), width, None)
                    else { continue };
                a.ball.x = at;
            } else {
                a.ball.shelf = self.shelves.crossing(a.ball, self.span, a.lift, 0.);
            }
            self.settle(a, width);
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
    fn split_preserves_each_ball_and_can_be_reversed_at_either_edge() {
        for x in [0.028, 0.5, 0.972] {
            for radii in [&[12., 8.][..], &[12., 8., 4.][..]] {
                let mut b = started();
                let original = Snowball::stack(x, radii);
                b.balls.push(original);
                b.split(0, W);
                assert_eq!(b.balls.len(), radii.len());
                assert!(b.powder.is_empty() && b.air.is_empty());
                for (i, &ball) in b.balls.iter().enumerate() {
                    assert_eq!(ball.parts(), [radii[i], 0., 0.]);
                    for other in &b.balls[..i] {
                        assert!((ball.x - other.x).abs() * W > ball.r + other.r);
                    }
                }
                for _ in 1..radii.len() {
                    b.start(b.balls[1].x, W);
                    b.release(x, W);
                }
                assert_eq!(b.balls.len(), 1);
                assert_eq!(b.balls[0].parts(), original.parts());
            }
        }
    }

    #[test]
    fn removing_one_tier_settles_only_its_survivors_and_leaves_neighbours_alone() {
        for tier in 0..3 {
            let mut b = started();
            let mut radii = vec![12., 8., 4.];
            stack(&mut b, &radii);
            b.balls.push(Snowball::stack(0.82, &[11., 6.]));
            b.remove_tier(0, tier, W);
            assert_eq!(b.air.len(), usize::from(tier < 2));
            radii.remove(tier);
            tick(&mut b, 60);
            assert_eq!(b.balls.len(), 2);
            assert!(b.air.is_empty());
            let remaining = b.balls.iter().find(|f| f.x == 0.5).unwrap();
            assert_eq!(remaining.parts(), [radii[0], radii[1], 0.]);
            assert!(b.balls.iter().any(|f| f.x == 0.82 && f.parts() == [11., 6., 0.]));
        }
        let mut b = started();
        stack(&mut b, &[6.]);
        b.remove_tier(0, 0, W);
        assert!(b.balls.is_empty() && b.air.is_empty());
    }

    #[test]
    fn tiny_head_has_a_hit_target_without_stealing_a_click_on_the_body() {
        let mut b = started();
        let floor = super::super::SPACE;
        let rail = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(W, floor));
        b.height.fill(20.);
        stack(&mut b, &[28., 12., 3.]);
        let f = b.balls[0];
        let circles = b.visible(f, W).circles(b.foot(rail, floor, f), 0.);
        for (i, (center, _)) in circles.into_iter().enumerate() {
            assert_eq!(b.pick_tier(rail, floor, center), Some((0, i)));
        }
        let edge = circles[2].0 - vec2(0., 4.);
        assert!(rail.contains(edge));
        assert_eq!(b.pick_tier(rail, floor, edge), Some((0, 2)));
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
        let mut shot = Flight::launch(Snowball::stack(0.5, &[3.]), 6., vec2(760., 0.), true);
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
