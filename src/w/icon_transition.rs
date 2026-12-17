//! Finite, pointer-triggered icon transitions. State belongs to the hit target ID.
use egui::{Id, Ui};

pub(super) const SWAP_SECONDS: f64 = 0.130;
const GEAR_SECONDS: f64 = 0.420;
pub(super) const EMPHASIS_SECONDS: f64 = 0.160;

#[derive(Clone, Copy, Default)]
struct Phase {
    at: f64,
    value: f32,
    toward_hover: bool,
}

impl Phase {
    fn step(&mut self, now: f64, hovered: bool, seconds: f64) -> f32 {
        let d = ((now - self.at) / seconds).clamp(0.0, 1.0) as f32;
        // Integrate the previous target up to the exact input boundary. A
        // new target never resets the current opacity (quick exit reverses).
        self.value = (self.value + if self.toward_hover { d } else { -d }).clamp(0.0, 1.0);
        self.toward_hover = hovered;
        self.at = now;
        self.value
    }
}

pub(super) fn phase(ui: &Ui, id: Id, allowed: bool, hovered: bool, seconds: f64) -> f32 {
    if !allowed {
        ui.ctx().data_mut(|d| d.remove::<Phase>(id));
        return 0.0;
    }
    let now = ui.input(|i| i.time);
    let value = ui.ctx().data_mut(|d| {
        let Some(mut phase) = d.get_temp::<Phase>(id).or_else(|| {
            hovered.then_some(Phase { at: now, ..Phase::default() })
        }) else { return 0.0 };
        let value = phase.step(now, hovered, seconds);
        if !hovered && value == 0.0 {
            d.remove::<Phase>(id);
        } else {
            d.insert_temp(id, phase);
        }
        value
    });
    let moving = if hovered { value < 1.0 } else { value > 0.0 };
    if moving {
        ui.ctx().request_repaint();
    }
    value
}

/// CSS cubic-bezier(.2,.8,.2,1). Egui's generic ease-out does not use
/// the same time parameter: first solve x(u)==t, then read y(u).
fn gear_position(t: f32) -> f32 {
    if t <= 0.0 { return 0.0; }
    if t >= 1.0 { return 1.0; }
    let cubic = |u: f32, a: f32, b: f32| {
        let n = 1.0 - u;
        3.0*n*n*u*a + 3.0*n*u*u*b + u*u*u
    };
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..16 {
        let mid = 0.5*(lo+hi);
        if cubic(mid,0.2,0.2) < t { lo = mid; } else { hi = mid; }
    }
    cubic(0.5*(lo+hi),0.8,1.0)
}

#[derive(Clone, Copy, Default)]
struct GearTween {
    from: f32,
    hovered: bool,
    at: f64,
}

impl GearTween {
    fn step(&mut self, now: f64, hovered: bool) -> (f32, bool) {
        let previous = f32::from(self.hovered);
        let distance = (previous-self.from).abs();
        let elapsed = (now-self.at).max(0.0);
        let duration = f64::from(distance)*GEAR_SECONDS;
        let finished = elapsed >= duration;
        let value = if finished { previous } else {
            self.from + (previous-self.from)*gear_position((elapsed/duration) as f32)
        };
        if hovered != self.hovered {
            // A rapid exit or re-entry continues from the angle already drawn.
            *self = Self { from: value, hovered, at: now };
            (value, value != f32::from(hovered))
        } else {
            (value, !finished)
        }
    }
}

pub(super) fn gear_turn(ui: &Ui, id: Id, allowed: bool, hovered: bool) -> f32 {
    if !allowed {
        clear_gear(ui, id);
        return 0.0;
    }
    let now = ui.input(|i| i.time);
    let (value, moving) = ui.ctx().data_mut(|d| {
        let Some(mut phase) = d.get_temp::<GearTween>(id).or_else(|| hovered.then_some(GearTween::default())) else {
            return (0.0, false);
        };
        let (value, moving) = phase.step(now, hovered);
        if !moving && !hovered { d.remove::<GearTween>(id); } else { d.insert_temp(id, phase); }
        (value, moving)
    });
    if moving { ui.ctx().request_repaint(); }
    value
}

pub(super) fn clear_gear(ui: &Ui, id: Id) {
    ui.ctx().data_mut(|d| d.remove::<GearTween>(id));
}

pub(super) fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Keep two silhouettes from competing for the full transition. Lower the old
/// ink, blend only at the midpoint, then restore full contrast. Their sum
/// never falls below 70%, and only one glyph is painted outside the handover.
pub(super) fn weights(t: f32) -> (f32, f32) {
    const INK: f32 = 0.70;
    const FROM: f32 = 0.41;
    const TO: f32 = 0.59;
    if t < FROM {
        (1.0 - (1.0 - INK) * ease(t / FROM), 0.0)
    } else if t > TO {
        (0.0, INK + (1.0 - INK) * ease((t - TO) / (1.0 - TO)))
    } else {
        let k = ease((t - FROM) / (TO - FROM));
        (INK * (1.0 - k), INK * k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_gear_easing_is_monotonic_and_matches_the_css_control_points() {
        assert_eq!(gear_position(0.0), 0.0);
        assert_eq!(gear_position(1.0), 1.0);
        for (time, amount) in [(0.25, 0.767284), (0.5, 0.946079), (0.75, 0.991108)] {
            assert!((gear_position(time)-amount).abs() < 0.001, "{time}: {}", gear_position(time));
        }
        let mut previous = 0.0;
        for i in 1..=1000 {
            let at = gear_position(i as f32 / 1000.0);
            assert!(at >= previous);
            previous = at;
        }
    }

    #[test]
    fn gear_twice_enters_and_leaves_without_an_angle_jump_or_idle_activity() {
        let mut motion = GearTween::default();
        assert_eq!(motion.step(1.0, false), (0.0, false));
        assert_eq!(motion.step(2.0, true), (0.0, true));
        let partly = motion.step(2.1, true).0;
        assert!(partly > 0.5 && partly < 1.0);
        assert_eq!(motion.step(2.1, false), (partly, true));
        let reversed = motion.step(2.17, false).0;
        assert!(reversed < partly && reversed > 0.0);
        assert_eq!(motion.step(2.17, true), (reversed, true));
        assert_eq!(motion.step(3.0, true), (1.0, false));
        assert_eq!(motion.step(8.0, true), (1.0, false));
        assert_eq!(motion.step(9.0, false), (1.0, true));
        assert_eq!(motion.step(10.0, false), (0.0, false));
        assert_eq!(motion.step(11.0, true), (0.0, true));
    }

    #[test]
    fn icon_transition_frame_weights_have_narrow_overlap_and_no_blink() {
        assert_eq!(weights(0.0), (1.0, 0.0));
        assert_eq!(weights(1.0), (0.0, 1.0));
        for n in 0..=1000 {
            let at = n as f32 / 1000.0;
            let (old, new) = weights(at);
            assert!((0.699_99..=1.0).contains(&(old + new)));
            if old > 0.0 && new > 0.0 {
                assert!((0.41..0.59).contains(&at) && old + new <= 0.701);
            }
            if n < 1000 {
                let (next_old, next_new) = weights((n + 1) as f32 / 1000.0);
                assert!((old - next_old).abs().max((new - next_new).abs()) < 0.01);
            }
        }
    }

    #[test]
    fn icon_transition_reverses_from_current_frame_and_can_be_reentered() {
        let seconds = 0.130;
        let mut phase = Phase::default();
        assert_eq!(phase.step(0.0, true, seconds), 0.0);
        let before = phase.step(0.065, true, seconds);
        assert!((before - 0.5).abs() < 0.001);
        assert_eq!(phase.step(0.065, false, seconds), before);
        let reversing = phase.step(0.091, false, seconds);
        assert!(reversing < before && reversing > 0.0);
        assert_eq!(phase.step(0.091, true, seconds), reversing);
        assert_eq!(phase.step(0.3, true, seconds), 1.0);
        assert_eq!(phase.step(0.4, false, seconds), 1.0);
        assert_eq!(phase.step(0.6, false, seconds), 0.0);
    }
}
