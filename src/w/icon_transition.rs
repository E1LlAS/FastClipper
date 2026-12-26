//! Finite, pointer-triggered icon transitions. State belongs to the hit target ID.
use egui::{Id, Ui};

pub(super) const GESTURE_SECONDS: f64 = 0.400;
const GEAR_SECONDS: f64 = 0.420;

#[derive(Clone, Copy, Default)]
struct Phase {
    at: f64,
    pass: u64,
    value: f32,
    toward_hover: bool,
}

impl Phase {
    fn step(&mut self, now: f64, hovered: bool, seconds: f64) -> f32 {
        let d = ((now - self.at) / seconds).clamp(0.0, 1.0) as f32;
        // Integrate the previous target up to the exact input boundary. A
        // new target never resets the current pose (quick exit reverses).
        self.value = (self.value + if self.toward_hover { d } else { -d }).clamp(0.0, 1.0);
        self.toward_hover = hovered;
        self.at = now;
        self.value
    }
}

pub(super) fn has_phase(ui: &Ui, id: Id) -> bool {
    ui.ctx().data(|d| d.get_temp::<Phase>(id).is_some())
}

pub(super) fn clear(ui: &Ui, id: Id) {
    ui.ctx().data_mut(|d| d.remove::<Phase>(id));
}

pub(super) fn phase(ui: &Ui, id: Id, allowed: bool, hovered: bool, seconds: f64) -> f32 {
    if !allowed {
        ui.ctx().data_mut(|d| d.remove::<Phase>(id));
        return 0.0;
    }
    let now = ui.input(|i| i.time);
    let pass = ui.ctx().cumulative_pass_nr();
    let value = ui.ctx().data_mut(|d| {
        let Some(mut phase) = d.get_temp::<Phase>(id).or_else(|| {
            hovered.then_some(Phase { at: now, ..Phase::default() })
        }) else { return 0.0 };
        // A reused slot may be returning from another route or a theme
        // whose material owns the hover. Never replay a hidden transition.
        if pass > phase.pass + 1 || now < phase.at {
            phase = Phase { at: now, ..Phase::default() };
        }
        phase.pass = pass;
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
    pass: u64,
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
            *self = Self { from: value, hovered, at: now, ..*self };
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
    let pass = ui.ctx().cumulative_pass_nr();
    let (value, moving) = ui.ctx().data_mut(|d| {
        let Some(mut phase) = d.get_temp::<GearTween>(id).or_else(|| hovered.then_some(GearTween::default())) else {
            return (0.0, false);
        };
        if pass > phase.pass + 1 || now < phase.at {
            phase = GearTween::default();
        }
        phase.pass = pass;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reused_slot_never_inherits_a_hidden_hover_or_turn() {
        let ctx = egui::Context::default();
        let frame = |time: f64, hover: Option<bool>| {
            let mut sample = (0., 0.);
            let raw = egui::RawInput { time: Some(time), focused: true, ..Default::default() };
            ctx.run_ui(raw, |ui| {
                if let Some(over) = hover {
                    sample = (
                        phase(ui, Id::unique("symbol"), true, over, GESTURE_SECONDS),
                        gear_turn(ui, Id::unique("dial"), true, over),
                    );
                }
            }).textures_delta.clear();
            sample
        };
        assert_eq!(frame(0., Some(true)), (0., 0.));
        assert_eq!(frame(0.7, Some(true)), (1., 1.));
        frame(0.8, None);
        assert_eq!(frame(0.9, Some(false)), (0., 0.));
        assert_eq!(frame(1., Some(true)), (0., 0.));
        let (shape, gear) = frame(1.05, Some(true));
        assert!(shape > 0. && gear > 0.);
    }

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
    fn one_gesture_stops_at_rest_and_releases_the_key_on_disable() {
        let ctx = egui::Context::default();
        let id = Id::unique("single_motion");
        let frame = |time: f64, over: bool, enabled: bool| {
            let mut read = (0.,false);
            ctx.run_ui(egui::RawInput{ time:Some(time), ..Default::default() }, |ui| {
                read = (phase(ui,id,enabled,over,GESTURE_SECONDS),has_phase(ui,id));
            }).textures_delta.clear();
            read
        };
        assert_eq!(frame(0.,false,true),(0.,false));
        assert_eq!(frame(0.1,true,true),(0.,true));
        assert_eq!(frame(0.7,true,true),(1.,true));
        assert_eq!(frame(0.8,false,true),(1.,true));
        assert_eq!(frame(1.3,false,true),(0.,false));
        assert_eq!(frame(1.4,true,true),(0.,true));
        assert_eq!(frame(1.6,true,false),(0.,false));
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
