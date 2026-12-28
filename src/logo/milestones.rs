//! Small, coalesced reactions. These run alongside the mascot's own clock.
//! They never replace a routine, nudge the pointer or suppress a mouse event.
use super::*;
use std::sync::atomic::AtomicU8;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Exports,
    Analysis,
    Highlight,
}

const KINDS: [Kind; 3] = [Kind::Exports, Kind::Analysis, Kind::Highlight];
const DURATION: f32 = 1.86;
static PENDING: AtomicU8 = AtomicU8::new(0);

fn post(kind: Kind) {
    if !CALM.load(Ordering::Relaxed) && !crate::performance::gaming() {
        PENDING.fetch_or(1 << (kind as u8), Ordering::Relaxed);
    }
}

pub(crate) fn exports(succeeded: usize, failed: usize) {
    if succeeded > 0 && failed == 0 {
        post(Kind::Exports);
    }
}

pub(crate) fn analyzed(runtime: Duration) {
    if runtime >= Duration::from_secs(30) {
        post(Kind::Analysis);
    }
}

pub(crate) fn clip(c: &crate::store::Clip) {
    if c.rating() >= 90 && !c.is_slice() && !c.is_full_recording() && !c.edited() {
        post(Kind::Highlight);
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Reaction {
    due: [Option<f64>; 3],
    active: Option<Kind>,
    start: f64,
    elapsed: f32,
    next_highlight: f64,
    expressive: bool,
}

impl Reaction {
    pub(super) fn step(&mut self, now: f64, allowed: bool, occupied: bool, expressive: bool) -> bool {
        let pending = PENDING.swap(0, Ordering::Relaxed);
        self.advance(now, pending, allowed, occupied, expressive)
    }

    fn advance(&mut self, now: f64, pending: u8, allowed: bool, occupied: bool, expressive: bool) -> bool {
        if !allowed || now < self.start {
            *self = Self::default();
            return false;
        }
        for kind in KINDS {
            let at = &mut self.due[kind as usize];
            if at.is_some_and(|t| now - t > 10.) {
                *at = None;
            }
            if pending & (1 << kind as u8) != 0
                && self.active != Some(kind)
                && (kind != Kind::Highlight || now >= self.next_highlight)
            {
                *at = Some(now);
            }
        }
        self.elapsed = (now - self.start) as f32;
        if self.active.is_some() && self.elapsed >= DURATION + 0.3 {
            self.active = None;
        }
        // A screening of the finished video and a paper-plane trick get to
        // finish first. A long idle activity can keep its own props and pose.
        if occupied {
            self.active = None;
            return false;
        }
        if self.active.is_none() {
            if let Some(kind) = KINDS.into_iter().find(|k| self.due[*k as usize].is_some()) {
                self.due[kind as usize] = None;
                self.active = Some(kind);
                self.start = now;
                self.elapsed = 0.;
                self.expressive = expressive;
                if kind == Kind::Highlight {
                    self.next_highlight = now + 15.;
                }
            }
        } else {
            self.expressive &= expressive;
        }
        self.active.is_some()
    }

    pub(super) fn animating_face(&self) -> bool {
        self.expressive && self.active.is_some() && self.elapsed < DURATION
    }

    /// The eyes lead the prop, then release to the live cursor without
    /// resetting the gaze spring or stealing a click.
    pub(super) fn direct_gaze(&self, current: Vec2, target: Vec2) -> Vec2 {
        if !self.animating_face() { return current; }
        let mix = smooth(self.elapsed/0.165)*smooth((DURATION-self.elapsed)/0.31);
        current+(target-current)*mix
    }

    pub(super) fn expression(&self) -> job_scenes::Acting {
        let mut a = job_scenes::Acting::default();
        if !self.expressive {
            return a;
        }
        let Some(kind) = self.active else { return a };
        let t = self.elapsed;
        let g = |a,b,c,d| gesture(t,a,b,c,d);
        match kind {
            Kind::Exports => {
                // Check pen lifts at 450 ms. One grounded nod follows the mark.
                let nod = g(0.47, 0.63, 0.67, 0.90);
                let read = g(0.,0.17,0.44,0.66);
                a.gaze = vec2(0.92*read, -0.57*read + 0.75*nod);
                a.lean = vec2(0.027*read, 0.046*nod);
                a.squash = 0.78*nod;
                a.smile = g(0.50,0.67,1.30,1.65);
            }
            Kind::Analysis => {
                // Follow the sweep. The small lean settles before the glint.
                let seek = g(0.,0.18,0.67,1.02);
                let focus = g(0.21,0.41,0.55,0.71);
                let find = g(0.67,0.80,0.86,1.11);
                a.gaze = vec2((0.89+0.11*focus)*seek, (0.12-0.98*smooth(t/0.67))*seek);
                a.squint = 0.82*focus;
                a.lean = vec2(0.038*seek - 0.051*find, 0.020*focus - 0.034*find);
                a.smile = g(0.76,0.93,1.31,1.64);
            }
            Kind::Highlight => {
                let look = g(0.,0.19,0.48,0.77);
                let breathe = g(0.20,0.34,0.35,0.49);
                let proud = g(0.36,0.64,0.87,1.34);
                a.gaze = vec2(0.80*look,-0.98*look - 0.24*proud);
                a.lean = vec2(-0.027*proud,-0.076*proud);
                a.squash = 0.57*breathe - 0.56*proud;
                a.smile = g(0.45,0.64,1.32,1.63);
            }
        }
        a
    }

    pub(super) fn paint(&self, paint: &Painter, r: Rect, p: &Pal) {
        let Some(kind) = self.active else { return };
        let t = self.elapsed;
        let amount = smooth(t / 0.25) * smooth((DURATION - t) / 0.34);
        if amount <= 0.001 {
            return;
        }
        let size = r.width();
        let k = size / 32. * (0.76 + 0.24 * amount);
        let at = r.center() + vec2(0.76, -0.29 + 0.16 * (1. - amount)) * size;
        let ink = Color32::from_rgb(35, 29, 42).gamma_multiply(amount);
        let paper = Color32::from_rgb(253, 251, 242).gamma_multiply(amount);
        let shade = if p.dark { paper } else { ink };
        let gold = if p.dark {
            Color32::from_rgb(255, 215, 88)
        } else {
            Color32::from_rgb(182, 111, 12)
        };
        let sparkle = |center: egui::Pos2, radius: f32, col: Color32| {
            // Before the lens lights up, coincident triangle points produce
            // NaN normals when egui tessellates their antialiased edges.
            if !radius.is_finite() || radius < 0.01 {
                return;
            }
            let points = [vec2(1., 0.), vec2(0., 1.), vec2(-1., 0.), vec2(0., -1.)];
            for v in points {
                let w = vec2(-v.y, v.x) * radius * 0.26;
                paint.add(Shape::convex_polygon(
                    vec![center + w, center + v * radius, center - w],
                    col,
                    Stroke::NONE,
                ));
            }
        };
        match kind {
            Kind::Highlight => {
                let pulse = 0.58 + 0.45*gesture(t,0.08,0.34,0.39,0.77)
                    + 0.37*gesture(t,0.81,1.04,1.06,1.45);
                let center = at + vec2(-1.6, -1.7 * gesture(t,0.14,0.54,0.77,1.45)) * k;
                sparkle(center, k * 7. * pulse, gold.gamma_multiply(amount));
                sparkle(center + vec2(6., -6.) * k, 2.95 * k * (1.7 - pulse), shade);
                sparkle(center + vec2(-3., 7.) * k, 2.55 * k * pulse, shade);
            }
            Kind::Exports => {
                let center = at + vec2(-0.5, 1.05 * gesture(t,0.13,0.23,0.24,0.38)) * k;
                let back = Rect::from_center_size(center + vec2(1., -1.5) * k, vec2(10., 12.) * k);
                paint.rect_filled(back, 2, shade);
                let front = back.translate(vec2(-2.5, 3.) * k);
                paint.rect_filled(front, 2, paper);
                paint.rect_stroke(front, 2, Stroke::new(k, ink), egui::StrokeKind::Inside);
                let begin = front.center() + vec2(-3., -0.1) * k;
                let middle = front.center() + vec2(-0.8, 2.1) * k;
                let end = front.center() + vec2(3.1, -2.35) * k;
                let pen = Stroke::new(1.6 * k, Color32::from_rgb(14, 111, 63).gamma_multiply(amount));
                paint.line_segment([begin, begin.lerp(middle, smooth((t - 0.18) / 0.12))], pen);
                if t > 0.3 {
                    paint.line_segment([middle, middle.lerp(end, smooth((t - 0.3) / 0.15))], pen);
                }
            }
            Kind::Analysis => {
                let scan = smooth(t / 0.61);
                let arc = 4.*scan*(1.-scan);
                let center = at + vec2(-2.8 + 1.3*scan + 2.26*arc, 5.2 - 8.3*scan) * k;
                let handle = [center + vec2(3., 3.) * k, center + vec2(7.7, 7.7) * k];
                paint.line_segment(handle, Stroke::new(2.8 * k, shade));
                paint.circle_filled(center, 5.3 * k, paper);
                let rim = if p.dark { Color32::from_rgb(157, 132, 235).gamma_multiply(amount) } else { ink };
                paint.circle_stroke(center, 5.3 * k, Stroke::new(1.55 * k, rim));
                sparkle(center, 4.0 * k * smooth((t - 0.66) / 0.16), ink);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coalesces_highlights_and_allows_screening_to_finish() {
        let mut r = Reaction::default();
        assert!(!r.advance(1., 7, true, true, false));
        assert!(r.advance(4., 0, true, false, true));
        assert_eq!(r.active, Some(Kind::Exports));
        assert!(r.advance(6.3, 0, true, false, true));
        assert_eq!(r.active, Some(Kind::Analysis));
        assert!(r.advance(8.6, 0, true, false, true));
        assert_eq!(r.active, Some(Kind::Highlight));
        assert!(!r.advance(11., 4, true, false, true));
        assert_eq!(r.active, None);
    }

    #[test]
    fn quiet_mode_discards_stale_signals_and_a_long_scene_keeps_its_face() {
        let mut r = Reaction::default();
        assert!(r.advance(1., 7, true, false, false));
        assert!(r.advance(1.5, 0, true, false, false));
        assert_eq!(r.expression().smile, 0.);
        assert!(!r.advance(1.6, 7, false, false, true));
        assert!(!r.advance(1.7, 0, true, false, true));
        assert!(!r.advance(5., 7, true, true, false));
        assert!(!r.advance(16., 0, true, false, true));
    }

    #[test]
    fn reaction_looks_at_result_before_smiling_and_releases_gaze() {
        let at = |kind, elapsed| Reaction {
            active: Some(kind), expressive: true, elapsed, ..Default::default()
        };
        let natural = vec2(-0.44,0.82);
        for kind in KINDS {
            let r = at(kind,0.30);
            let a = r.expression();
            assert!(a.gaze.x > 0.7 && a.smile == 0.);
            let late = at(kind,1.06).expression();
            assert!(late.smile > 0.8);
            for t in [0.,DURATION] {
                assert_eq!(at(kind,t).direct_gaze(natural,Vec2::ZERO),natural);
            }
        }
        assert_eq!(at(Kind::Exports,0.45).expression().smile,0.);
        assert!(at(Kind::Exports,0.64).expression().lean.y>0.);
        assert!(at(Kind::Analysis,0.52).expression().squint>0.6);
        assert!(at(Kind::Highlight,0.66).expression().lean.y < -0.06);
    }

    #[test]
    fn moving_over_a_smile_does_not_replace_it_with_a_startle() {
        let start = pos2(450., 64.);
        let mut state = State {
            init: true,
            mode: Mode::Watch,
            frame: 1,
            last_now: 1.,
            anchor: start,
            prev_ptr: Some(start),
            rng: 33,
            ..Default::default()
        };
        let mut input = Inp {
            now: 1.69,
            size: 32.,
            c: pos2(32., 27.),
            ptr: Some(pos2(32., 27.)),
            hovered: true,
            down: false,
            clicked: false,
            focused: true,
            busy: true,
            ppp: 1.,
            seed: 33,
            win: Rect::from_min_size(egui::Pos2::ZERO, vec2(1200., 800.)),
        };
        state.reaction.advance(1., 1, true, false, true);
        state.think(&input, 2, false);
        assert!(state.emo == Emo::None);
        state.reaction.advance(input.now, 0, true, false, true);
        assert!(state.reaction.expression().smile > 0.);
        input.now = 1.80;
        input.clicked = true;
        state.think(&input, 3, false);
        assert_eq!(state.combo, 1);
    }

    #[test]
    fn reaction_stays_between_the_mascot_and_the_next_button() {
        let ctx = egui::Context::default();
        let rect = Rect::from_min_size(pos2(16., 11.), Vec2::splat(32.));
        let p = crate::w::palette("dark");
        for kind in KINDS {
            for frame in 1..55 {
                let r = Reaction {
                    active: Some(kind),
                    elapsed: frame as f32 / 30.,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(Default::default(), |ui| r.paint(ui.painter(), rect, &p));
                out.textures_delta.clear();
                assert!(!out.shapes.is_empty(), "{kind:?}, frame {frame}");
                for shape in &out.shapes {
                    let bounds = shape.shape.visual_bounding_rect();
                    if bounds.is_positive() {
                        assert!(
                            bounds.right() < 66. && bounds.top() >= 0. && bounds.bottom() <= 54.,
                            "{kind:?} {bounds:?}"
                        );
                    }
                }
                for batch in ctx.tessellate(out.shapes, out.pixels_per_point) {
                    if let egui::epaint::Primitive::Mesh(mesh) = batch.primitive {
                        assert!(
                            mesh.vertices.iter().all(|v| v.pos.is_finite()),
                            "{kind:?}, non-finite vertex on frame {frame}"
                        );
                    }
                }
            }
        }
    }
}
