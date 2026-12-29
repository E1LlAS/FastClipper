//! Common projection for the painter, collision tests and pointer targets.
use super::*;

pub(super) const HEADROOM: f32 = 4.;

// Keep the little forks legible at 1×. The rail and the stroke share the
// same dimensions, including the round cap beyond the tip of each twig.
pub(super) fn twig(size: f32, pixel: f32) -> (f32, f32) {
    let extra = 1.7 * ((23. - size) / 12.).clamp(0., 1.);
    let reach = (size * 0.405).clamp(2.2, 22.) + extra;
    (reach, (0.126 * reach + 0.31).max(0.90 * pixel))
}

pub(super) fn arms_extent(size: f32) -> f32 {
    let (reach, width) = twig(size, 2.);
    size + reach + width * 0.41 + 1.5
}

pub(super) fn ball_limit(bounds: Rect) -> f32 {
    // Keep at least 38% of the shorter usable side clear even at maximum
    // radius. Resizing changes the projection, never the existing snow mass.
    (0.31 * (bounds.width() - 16.).min(bounds.height() - HEADROOM)).max(1.)
}

impl Snowball {
    pub(super) fn padding(self, width: f32) -> f32 {
        let mut margin = (self.reach() * 1.07 + 8.).max(17.);
        if self.head > 0. {
            let chest = if self.torso > 0. { self.torso.min(self.r * 0.88) } else { self.r };
            margin = margin.max(arms_extent(chest)).max(self.r * 1.095 + 2.);
        }
        (margin / width).min(0.5)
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

    pub(super) fn base_height(self) -> f32 {
        self.r * (1. - 0.065 * self.squeeze)
    }

    // Measure attention from the nearest patch of snow, and direction from
    // the head. Even a very tall snowman can see a pointer next to its eyes.
    pub(super) fn gaze(self, feet: Pos2, target: Option<Pos2>) -> (Vec2, f32) {
        let Some(mouse) = target.filter(|_| self.head > 0.) else { return (Vec2::ZERO, 0.) };
        let parts = self.circles(feet, 0.);
        let delta = mouse - parts[self.count() - 1].0;
        let gap = parts[..self.count()].iter().fold(f32::INFINITY, |d, &(at, r)| {
            d.min(at.distance(mouse) - r)
        });
        let t = ((275. - gap) / 140.).clamp(0., 1.);
        let direction = vec2(
            (delta.x / self.head.max(60.)).clamp(-1., 1.),
            (delta.y / (self.head * 1.25).max(92.)).clamp(-1., 1.),
        );
        (direction, t * t * (3. - 2. * t))
    }

    // The painter and pointer tests share the same joint locations,
    // including the slight settling motion and the head following the mouse.
    pub(super) fn circles(self, foot: Pos2, look: f32) -> [(Pos2, f32); 3] {
        let bounce = (self.bob * std::f32::consts::PI).sin();
        let length = 1. - 0.17 * self.squeeze;
        let base = foot - vec2(0., self.base_height());
        let mut points = [(base, self.r), (base, 0.), (base, 0.)];
        if self.head <= 0. {
            points[0].0.y -= 1.4 * bounce;
        } else {
            let neck = if self.torso > 0. {
                points[1] = (
                    base - vec2(0., play::separation(self.r, self.torso) * length - 0.58 * bounce),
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
                    1.25 * bounce - play::separation(size, self.head) * length,
                );
            points[neck + 1] = (head, self.head);
        }
        points
    }
}

impl Bank {
    pub(super) fn resting_gaze(&self, index: usize, rail: Rect, floor: f32, pointer: Option<Pos2>) -> Vec2 {
        let model = self.balls[index];
        if model.head <= 0. { return Vec2::ZERO; }
        let b = self.visible(model, rail.width());
        let foot = self.foot(rail, floor, model);
        let (look, weight) = b.gaze(foot, pointer);
        if weight >= 1. { return look; }
        let peer = self.balls.iter().enumerate()
            .filter(|(k, f)| *k != index && f.head > 0.)
            .min_by(|(_, a), (_, c)| (a.x - b.x).abs().total_cmp(&(c.x - b.x).abs()))
            .map(|(_, &a)| {
                let at = self.foot(rail, floor, a);
                self.visible(a, rail.width()).circles(at, 0.)[a.count() - 1].0
            });
        let idle = b.gaze(foot, peer).0;
        idle + (look - idle) * weight
    }

    pub(super) fn foot(&self, rail: Rect, floor: f32, b: Snowball) -> Pos2 {
        let visible = self.visible(b, rail.width());
        pos2(
            rail.left() + b.x * rail.width(),
            (floor - self.support(b)).max(rail.top() + HEADROOM + visible.height()),
        )
    }

    // A snowman must show every tier, even on a deep bank. Each stack
    // fits independently so its neighbours never twitch when it is lifted.
    pub(super) fn visible(&self, mut b: Snowball, width: f32) -> Snowball {
        // Pack the upper tiers at the joints. The original, uncompressed
        // radii are still used by weight and restored on separation.
        b.torso = b.torso.min(b.r * 0.88);
        let shoulders = if b.torso > 0. { b.torso } else { b.r };
        b.head = b.head.min(shoulders * 0.86);
        let span = (width - 16.) / (2. * b.reach()).max(1.);
        let height = if b.head > 0. {
            (self.span - HEADROOM - self.support(b)).max(1.) / b.height().max(1.)
        } else {
            1.
        };
        let limit = self.radius_limit / b.reach().max(1.);
        b.shown(span.min(height).min(limit).min(1.))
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
