//! Compression under a held stack and the impulse at landing use the same
//! fracture. Losing the support sends each upper tier on its own short arc.
use super::{Action, Bank, Snowball, Vec2, vec2, MAX, play::{Flight, landing_gap}};

pub(super) const GRAVITY: f32 = 845.;

#[derive(Clone, Copy)]
pub(super) struct Landing {
    pub x: f32,
    // Surface identity follows a part even when the air list is reordered.
    sibling: Option<u32>,
}

fn time_to_ground(height: f32, up: f32) -> f32 {
    (up + (up * up + 2. * GRAVITY * height.max(0.)).sqrt()) / GRAVITY
}

fn near_side(x: f32, other: f32, velocity: f32) -> f32 {
    if x == other { -velocity.signum() } else { (x - other).signum() }
}

impl Bank {
    pub(super) fn impact_speed(&self, ball: Snowball) -> f32 {
        // A loose ball is tougher than a tower. A wider base cushions more
        // weight, soft drifts absorb part of the impact, and a top-heavy
        // stack gives way sooner. Ordinary assembly should stay forgiving.
        let base = ball.r.max(1.);
        let load = ((ball.torso / base).powi(3) + (ball.head / base).powi(3)).min(3.);
        let packed = (base.sqrt() - 4.) * 10.;
        let cushion = self.shelves.snow_under(ball).unwrap_or_else(|| self.depth(ball.x)).min(20.) * 2.;
        let material = if ball.head > 0. { 681. - 38. * load } else { 798. };
        (material + packed + cushion).clamp(572., 888.)
    }

    pub(super) fn collapse(&mut self, b: Snowball, lift: f32, incoming: Vec2, width: f32) {
        let shown = self.visible(b, width);
        let hit = -incoming.y;
        let intensity = (hit / self.impact_speed(b)).clamp(0.9, 1.65);
        self.shatter(b.x, lift + shown.r, b.r, 0, width, shown.r / b.r);
        self.last_action = Some((if b.head > 0. { Action::Crumbled } else { Action::Burst }, self.last));
        if b.head <= 0. { return; }
        let circles = shown.circles(egui::pos2(0., -lift), 0.);
        let sign = if incoming.x.abs() > 5. { incoming.x.signum() }
            else if b.seeds[0] & 1 == 0 { 1. } else { -1. };
        let travel = [1, 2].map(|i| (shown.r * 0.95 + circles[i].1 + 8.) * (0.97 + intensity * 0.32));
        let parts = self.loose_parts(b, None, width, sign, travel);
        for (i, (at, rr)) in circles.into_iter().enumerate().take(b.count()).skip(1) {
            let r = b.parts()[i];
            let height = (-at.y - rr).max(0.);
            let Some(mut part) = parts[i - 1] else {
                self.shatter(b.x, height + rr, r, i, width, rr / r);
                continue;
            };
            let target = part.x;
            part.bob = 0.;
            part.x = part.within_rail(b.x, width);
            // Shorten the outward arc at a wall. Reversing it would send
            // both pieces in the same direction, one through the other.
            let bed = self.support(Snowball { x: target, ..part });
            let up = (52. + 19. * i as f32 + rr.sqrt() * 5.) * intensity;
            let duration = time_to_ground(height - bed, up);
            let vx = (target - part.x) * width / duration;
            if self.air.len() < MAX {
                let mut flight = Flight::launch(part, height, vec2(vx, up), false);
                flight.landing = Some(Landing {
                    x: target,
                    sibling: (b.count() == 3).then_some(b.seeds[3 - i]),
                });
                self.air.push(flight);
            } else {
                self.shatter(b.x, height + rr, r, i, width, rr / r);
            }
        }
    }

    // A survivor is a loose rolling ball, not a deliberate stacking gesture.
    // It may pass its sibling during separation. All other tiers still have
    // physical surfaces, including those moved into the arc after launch.
    pub(super) fn advance_survivor(
        &self, k: usize, a: &mut Flight, mut plan: Landing, dt: f32, width: f32,
    ) -> Option<bool> {
        let r = self.visible(a.ball, width).r;
        let (lo, hi) = self.landing_band(a.ball, width)?;
        plan.x = plan.x.clamp(lo, hi);
        // A resize can bring two reservations together. Recheck both
        // destinations, leaving independent shelves at the same x alone.
        let reserved = self.air.iter().enumerate().filter_map(|(i, other)| {
            if i == k { return None; }
            other.landing.map(|p| Snowball { x: p.x, ..other.ball })
        });
        for b in self.balls.iter().copied().chain(reserved) {
            if b.shelf != a.ball.shelf { continue; }
            let gap = landing_gap(r + self.visible(b, width).reach());
            if (plan.x - b.x).abs() * width < gap - 0.001 {
                let side = near_side(a.ball.x, b.x, a.velocity.x);
                let goal = b.x + side * (gap + 7.) / width;
                plan.x = self.free_slot(a.ball, goal, side, width, Some(k))?;
                break;
            }
        }

        // Aim for the free spot using the remaining flight time. Limit the
        // steering force, then roll off the last few points on the ground
        // if a new obstacle arrived too late to make the turn in the air.
        let bed = self.support(Snowball { x: plan.x, ..a.ball });
        let time = time_to_ground(a.lift - bed, a.velocity.y).max(0.042);
        let dx = (plan.x - a.ball.x) * width;
        let target_speed = (dx / time).clamp(-720., 720.);
        a.velocity.x += (target_speed - a.velocity.x).clamp(-2400. * dt, 2400. * dt);
        let start = vec2(a.ball.x * width, a.lift + r);
        let mut travel = vec2(a.velocity.x, a.velocity.y - 0.5 * GRAVITY * dt) * dt;
        if travel.x * dx > 0. && travel.x.abs() >= dx.abs() {
            travel.x = dx;
            a.velocity.x = 0.;
        }
        a.velocity.y -= GRAVITY * dt;
        let fixed = self.balls.iter().filter(|b| b.shelf == a.ball.shelf)
            .map(|&b| (b, self.support(b), true));
        let moving = self.air.iter().enumerate().filter(|(i, _)| *i != k)
            .map(|(_, f)| (f.ball, f.lift, false));
        for (b, lift, fixed) in fixed.chain(moving) {
            if b.head == 0. && plan.sibling == Some(b.seeds[0]) { continue; }
            let shown = self.visible(b, width);
            let gap = (r + shown.reach()) * 1.07 + 7.;
            if (b.x - a.ball.x).abs() * width > gap + travel.x.abs() { continue; }
            let foot = egui::pos2(b.x * width, -lift);
            for (p, size) in shown.circles(foot, 0.).into_iter().take(b.count()) {
                let delta = start - vec2(p.x, -p.y);
                let radius = (size + r) * 1.06 + 0.5;
                if (delta + travel).length_sq() >= radius * radius { continue; }
                let side = near_side(a.ball.x, b.x, a.velocity.x);
                let distance = delta.length();
                let normal = if distance > 0.01 { delta / distance } else { vec2(side, 0.) };
                // Clip just this substep to the tangent. An object newly
                // placed under a fragment cannot teleport it out in one go.
                let allowance = (distance - radius).max(-52. * dt);
                travel -= normal * (travel.dot(normal) + allowance).min(0.);
                a.velocity -= normal * (a.velocity.dot(normal).min(0.) * 1.18);
                if fixed && (plan.x - b.x) * side < 0. && normal.y < 0.85 {
                    let goal = b.x + side * gap / width;
                    plan.x = self.free_slot(a.ball, goal, side, width, Some(k))?;
                    if (plan.x - b.x) * side < 0. {
                        // No ground between the obstacle and the wall.
                        // The only free side is over the crest.
                        let rise = (lift + shown.height() + 8. - a.lift).max(0.);
                        a.velocity.y = a.velocity.y.max((2. * GRAVITY * rise).sqrt());
                    }
                }
            }
        }
        a.ball.x = a.ball.within_rail(a.ball.x + travel.x / width, width);
        // A horizontally moving card steers the destination, never the
        // airborne centre. Until it arrives above that card it is in free fall.
        let ground = if a.ball.shelf.is_some() && !(lo..=hi).contains(&a.ball.x) {
            self.support(Snowball { shelf: None, ..a.ball })
        } else {
            self.support(a.ball)
        };
        a.lift = (a.lift + travel.y).max(ground);
        a.landing = Some(plan);
        if a.lift > ground || a.velocity.y > 0. { return Some(false); }
        a.velocity.y = 0.;
        let reached = (a.ball.x - plan.x).abs() * width <= 0.15;
        if reached { a.ball.x = plan.x; }
        Some(reached)
    }
}
