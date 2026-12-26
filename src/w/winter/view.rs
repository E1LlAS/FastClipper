//! The ledge grows downwards inside the central panel. The navigation
//! above it never moves. Model radii, weight and the sweep stay in points.
use super::*;

const HEADROOM: f32 = 4.;
const MIN_WORKSPACE: f32 = 420.;

#[derive(Clone, Copy)]
pub(super) struct Room {
    pub shown: f32,
    pub wanted: f32,
    last: f64,
}

impl Room {
    fn id() -> Id {
        Id::unique("fc_snow_room")
    }

    pub fn load(ui: &Ui) -> Self {
        ui.ctx().data(|d| d.get_temp(Self::id())).unwrap_or(Self {
            shown: SPACE,
            wanted: SPACE,
            last: 0.,
        })
    }

    pub fn save(self, ui: &Ui) {
        ui.ctx().data_mut(|d| d.insert_temp(Self::id(), self));
    }

    pub fn reserve(&mut self, ui: &Ui, animate: bool) -> f32 {
        let now = ui.input(|i| i.time);
        let dt = (now - self.last).clamp(0., 0.06) as f32;
        self.last = now;
        let height = ui.available_height();
        let limit = (height - MIN_WORKSPACE).clamp(SPACE, (height * 0.28).clamp(160., 230.));
        let target = self.wanted.clamp(SPACE, limit);
        let delta = target - self.shown;
        if !animate || delta.abs() < 0.4 {
            self.shown = target;
        } else {
            // Respond promptly to a growing ball. Settle more slowly when a
            // figure is removed so neighbouring controls do not jump.
            let rate = if delta > 0. { 19. } else { 10. };
            self.shown = (self.shown + delta * (1. - (-rate * dt).exp())).min(limit);
            ui.ctx().request_repaint();
        }
        self.shown
    }
}

impl Snowball {
    pub(super) fn padding(self, width: f32) -> f32 {
        ((self.reach() + 8.).max(17.) / width).min(0.5)
    }
    pub(super) fn within_rail(self, x: f32, width: f32) -> f32 {
        let pad = self.padding(width);
        x.clamp(pad, 1. - pad)
    }
    pub(super) fn shown(self, scale: f32) -> Self {
        Self {
            r: self.r * scale,
            torso: self.torso * scale,
            head: self.head * scale,
            ..self
        }
    }

    // The painter and pointer tests share the same joint locations,
    // including the slight settling motion and the head following the mouse.
    pub(super) fn circles(self, foot: Pos2, look: f32) -> [(Pos2, f32); 3] {
        let bounce = (self.bob * std::f32::consts::PI).sin();
        let base = foot - vec2(0., self.r);
        let mut points = [(base, self.r), (base, 0.), (base, 0.)];
        if self.head <= 0. {
            points[0].0.y -= 1.4 * bounce;
        } else {
            let neck = if self.torso > 0. {
                points[1] = (
                    base - vec2(0., play::separation(self.r, self.torso) - 0.58 * bounce),
                    self.torso,
                );
                1
            } else {
                0
            };
            let (chest, size) = points[neck];
            let head = chest
                + vec2(
                    0.56 * look,
                    1.25 * bounce - play::separation(size, self.head),
                );
            points[neck + 1] = (head, self.head);
        }
        points
    }
}

impl Bank {
    pub(super) fn foot(&self, rail: Rect, floor: f32, b: Snowball) -> Pos2 {
        pos2(
            rail.left() + b.x * rail.width(),
            floor - self.support(b) * self.scale,
        )
    }

    pub(super) fn pick(&self, rail: Rect, floor: f32, m: Pos2) -> Option<usize> {
        self.balls.iter().rposition(|&b| {
            let foot = self.foot(rail, floor, b);
            let look = ((m.x - foot.x) / 60.).clamp(-1., 1.);
            b.shown(self.scale)
                .circles(foot, look)
                .iter()
                .any(|&(center, radius)| radius > 0. && center.distance(m) <= radius + 1.5)
        })
    }

    // Keep an extra-wide stack intact while resizing. Recompute the common
    // projection from scratch on every frame, never from a previous drawing.
    pub(super) fn fit(&mut self, rail: Rect, floor: f32, hand: Option<(Snowball, f32)>) -> f32 {
        let mut highest = 0.0_f32;
        let mut widest = 0.0_f32;
        for (ball, lift) in self
            .balls
            .iter()
            .map(|&b| (b, self.support(b)))
            .chain(self.air.iter().map(|f| (f.ball, f.lift)))
            .chain(hand)
        {
            highest = highest.max(ball.height() + lift);
            widest = widest.max(ball.reach() * 2.);
        }
        self.scale = ((floor - rail.top() - HEADROOM + 1.) / highest.max(1.))
            .min((rail.width() - 16.) / widest.max(1.))
            .min(1.);
        (highest + HEADROOM).ceil().max(SPACE)
    }

    pub(super) fn resize(&mut self, width: f32) {
        for b in &mut self.balls {
            b.x = b.within_rail(b.x, width);
        }
        for f in &mut self.air {
            f.ball.x = f.ball.within_rail(f.ball.x, width);
        }
    }
}
