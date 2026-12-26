//! Damped response from the reference lab. Sample once per layout pass;
//! hit testing remains on the original control regardless of its visual spring.
use super::*;

#[derive(Clone, Copy, Default)]
struct Spring {
    x: f32,
    v: f32,
}
impl Spring {
    fn at(x: f32) -> Self {
        Self { x, v: 0. }
    }
    fn step(&mut self, to: f32, dt: f32, frequency: f32, z: f32) -> bool {
        let d = self.x - to;
        let v = self.v;
        if z == 1. {
            let m = (-frequency * dt).exp();
            let k = v + frequency * d;
            self.x = to + (d + k * dt) * m;
            self.v = (v - frequency * k * dt) * m;
        } else {
            let c = z * frequency;
            let w = frequency * (1. - z * z).sqrt();
            let m = (-c * dt).exp();
            let (si, co) = (w * dt).sin_cos();
            self.x = to + m * (d * co + (v + d * c) / w * si);
            self.v = m * (v * co - (c * v + frequency * frequency * d) / w * si);
        }
        let settled = (self.x - to).abs() < 0.00025 && self.v.abs() < 0.005;
        if settled {
            *self = Self::at(to);
        }
        !settled
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Grip {
    Pointer,
    Keyboard(egui::Key),
}

#[derive(Clone, Copy, Default)]
struct Touch {
    last: f64,
    pass: u64,
    hover: Spring,
    rise: Spring,
    press: Spring,
    x: Spring,
    y: Spring,
    trailing_x: Spring,
    trailing_y: Spring,
    contact: Vec2,
    release: Option<f64>,
    grip: Option<Grip>,
    centered: bool,
    target: Vec2,
}

#[derive(Clone, Copy)]
pub(super) struct Optical {
    pub motion: [f32; 4],
    pub pointer: [f32; 4],
    pub flow: [f32; 4],
}
impl Default for Optical {
    fn default() -> Self {
        Self {
            motion: [0., 0., -1., 0.],
            pointer: [0.; 4],
            flow: [0.; 4],
        }
    }
}

impl Touch {
    fn read(ui: &Ui, resp: &Response) -> Option<Self> {
        let ctx = ui.ctx();
        let key = resp.id.with("liquid-contact");
        let prev = ctx.data(|d| d.get_temp::<Self>(key));
        // egui drops potential_click_id as soon as the mouse travels beyond
        // its click threshold. Keep the *optical* grip for that same press
        // without requesting a drag, consuming input or inventing a click.
        let carry = prev.is_some_and(|s| {
            s.grip == Some(Grip::Pointer) && ctx.cumulative_pass_nr() <= s.pass + 1
        }) && ui.input(|i| {
            i.focused && i.pointer.primary_down()
                && !i.pointer.button_pressed(egui::PointerButton::Primary)
        });
        let captured = resp.is_pointer_button_down_on() || carry;
        if prev.is_none() && !resp.hovered() && !captured && !resp.clicked() {
            return None;
        }
        // A static set of editor icons freezes glyphs only. Contact belongs
        // to the underlying control, including its keyboard activation.
        if !resp.enabled() || !super::super::motion(ui) || ui_icons::Skin::load(ctx).calm {
            if prev.is_some() {
                ctx.data_mut(|d| d.remove::<Self>(key));
            }
            return None;
        }
        let pass = ctx.cumulative_pass_nr();
        if prev.is_some_and(|s| s.pass == pass) {
            return prev;
        }
        // Use the unanimated, clipped egui hit box. In particular a captured
        // pointer outside that box must not produce a successful release.
        let pos = if carry {
            ui.input(|i| i.pointer.latest_pos()).map(|p| {
                ctx.layer_transform_from_global(resp.layer_id).map_or(p, |tr| tr * p)
            })
        } else {
            resp.interact_pointer_pos().or_else(|| resp.hover_pos())
        };
        let inside = pos.is_some_and(|at| resp.interact_rect.contains(at));
        let mouse_click = resp.clicked_by(egui::PointerButton::Primary);
        let drag_end = resp.drag_stopped_by(egui::PointerButton::Primary);
        let synthetic = resp.clicked() && !mouse_click;
        let focused = resp.has_focus();
        let now = ui.input(|i| i.time);
        let r = resp.rect;
        let current = pos
            .map(|p| {
                ((p - r.center()) / (r.size().max(Vec2::splat(1.)) * 0.5))
                    .clamp(Vec2::splat(-1.), Vec2::splat(1.))
            })
            .unwrap_or(Vec2::ZERO);
        let init = || Self {
            target: current,
            x: Spring::at(current.x),
            y: Spring::at(current.y),
            trailing_x: Spring::at(current.x),
            trailing_y: Spring::at(current.y),
            last: now - 1. / 90.,
            ..Self::default()
        };
        let mut s = prev.unwrap_or_else(init);
        if pass > s.pass + 1 {
            s = init();
        }
        let dt = (now - s.last).clamp(0., 0.06) as f32;
        s.pass = pass;
        s.last = now;
        // egui fires its own activation on key-down. Observe only, without
        // consuming the key or synthesizing a second activation on key-up.
        let (grip, confirmed, centered) = ui.input(|i| {
            if i.key_pressed(egui::Key::Escape) {
                return (None, false, false);
            }
            if let Some(Grip::Keyboard(k)) = s.grip {
                if !focused {
                    return (None, false, false);
                }
                return (
                    i.key_down(k).then_some(Grip::Keyboard(k)),
                    i.key_released(k),
                    true,
                );
            }
            if synthetic {
                let key = [egui::Key::Enter, egui::Key::Space]
                    .into_iter()
                    .find(|&k| i.key_pressed(k));
                if let Some(k) = key {
                    return (
                        (focused && i.key_down(k)).then_some(Grip::Keyboard(k)),
                        focused && i.key_released(k),
                        true,
                    );
                }
                // Accessibility actions can activate without any key event.
                return (None, true, true);
            }
            let down = captured && inside && i.pointer.primary_down();
            (
                down.then_some(Grip::Pointer),
                inside && (mouse_click || drag_end),
                false,
            )
        });
        let held = grip.is_some();
        let hovered = (resp.hovered() && inside) || matches!(grip, Some(Grip::Keyboard(_)));
        if centered {
            s.target = Vec2::ZERO;
            s.x = Spring::default();
            s.y = Spring::default();
            s.trailing_x = Spring::default();
            s.trailing_y = Spring::default();
        } else if hovered || held {
            s.target = current;
        }
        if held && grip != s.grip {
            s.contact = if centered { Vec2::ZERO } else { current };
            s.centered = centered;
            s.release = None;
            s.press.v = s.press.v.max(4.2);
        }
        if confirmed {
            if s.grip.is_none() || centered {
                s.contact = if centered { Vec2::ZERO } else { current };
            }
            s.centered = centered;
            s.release = Some(now);
            // A complete tap may fit between two frames.
            s.press.x = s.press.x.max(0.31);
            s.press.v = s.press.v.min(-1.7);
        }
        s.grip = grip;
        if s.release.is_some_and(|at| now - at >= 0.79) {
            s.release = None;
        }
        let over = f32::from(hovered || held);
        let mut more = s.hover.step(over, dt, if hovered { 39. } else { 28. }, 1.);
        more |= s.rise.step(
            over,
            dt,
            if hovered { 25.5 } else { 23. },
            if hovered { 0.735 } else { 0.9 },
        );
        more |= s.press.step(
            f32::from(held),
            dt,
            if held { 43. } else { 25. },
            if held { 1. } else { 0.7 },
        );
        more |= s.x.step(s.target.x, dt, 103., 1.);
        more |= s.y.step(s.target.y, dt, 103., 1.);
        more |= s.trailing_x.step(s.x.x, dt, 18., 1.);
        more |= s.trailing_y.step(s.y.x, dt, 18., 1.);
        if more || s.release.is_some() {
            ctx.request_repaint();
        } else if !held && !hovered {
            ctx.data_mut(|d| d.remove::<Self>(key));
            return None;
        }
        ctx.data_mut(|d| d.insert_temp(key, s));
        Some(s)
    }
    fn lift(self) -> f32 {
        self.rise.x * (1. - 0.88 * self.press.x.clamp(0., 1.))
    }
    fn pose(self, r: Rect) -> Rect {
        let sphere = (r.width() - r.height()).abs() < 2.;
        let u = r.height() / 68.;
        let pulse = self
            .release
            .map(|at| ((self.last - at) / 0.59).clamp(0., 1.) as f32)
            .unwrap_or(1.);
        let flash = (std::f32::consts::PI * pulse.powf(0.62)).sin() * (1. - pulse);
        let lift = self.lift();
        let press = self.press.x;
        let x =
            u * (lift * if sphere { 1.85 } else { 3.34 } * self.x.x + 1.4 * press * self.contact.x);
        let y = u * (lift * (-3.12 + 1.62 * self.y.x) + 1.68 * press);
        let delta = if sphere {
            Vec2::splat(r.height() * 0.5 * (0.115 * lift - 0.037 * press + 0.010 * flash))
        } else {
            vec2(
                (r.width() * 0.0405).min(2.) * lift - r.width().min(112.) * 0.0185 * press
                    + 0.42 * flash,
                r.height() * 0.5 * (0.103 * lift - 0.064 * press + 0.012 * flash),
            )
        };
        r.expand2(delta).translate(vec2(x, y))
    }
}
pub(in crate::w) fn button_rect(ui: &Ui, p: &Pal, resp: &Response, r: Rect) -> Rect {
    if !active(p) || !ui.is_rect_visible(r) {
        return r;
    }
    Touch::read(ui, resp).map_or(r, |s| s.pose(r))
}
impl Optical {
    pub(super) fn read(ui: &Ui, resp: &Response, r: Rect) -> Self {
        let Some(s) = Touch::read(ui, resp) else {
            return Self::default();
        };
        // Inverse transform the contact, including slider thumbs and moving tabs.
        let local = |v: Vec2| {
            ((resp.rect.center() + v * resp.rect.size() * 0.5 - r.center())
                / (r.size().max(Vec2::splat(1.)) * 0.5))
                .clamp(Vec2::splat(-1.03), Vec2::splat(1.03))
        };
        let keyboard = matches!(s.grip, Some(Grip::Keyboard(_)));
        let cursor = if keyboard {
            Vec2::ZERO
        } else {
            local(vec2(s.x.x, s.y.x))
        };
        let lag = if keyboard {
            Vec2::ZERO
        } else {
            local(vec2(s.trailing_x.x, s.trailing_y.x))
        };
        let contact = if s.centered {
            Vec2::ZERO
        } else {
            local(s.contact)
        };
        let age = s
            .release
            .map(|at| ((s.last - at) / 0.79).clamp(0., 1.) as f32)
            .unwrap_or(-1.);
        Self {
            motion: [s.hover.x.clamp(0., 1.), s.press.x, age, 0.],
            pointer: [cursor.x, cursor.y, contact.x, contact.y],
            flow: [lag.x, lag.y, s.lift(), 0.],
        }
    }
}

/// Independent spring for semantic state (selection, progress and keyboard focus).
/// Off-screen/recreated controls start at their destination. There is no global tick.
pub(super) fn travel(ui: &Ui, id: Id, goal: f32, omega: f32, z: f32) -> f32 {
    let key = id.with("glass-semantic-spring");
    let time = ui.input(|i| i.time);
    let pass = ui.ctx().cumulative_pass_nr();
    let enabled = super::super::motion(ui);
    let (value, more) = ui.ctx().data_mut(|d| {
        let state = d.get_temp_mut_or_insert_with::<(Spring, u64, f64)>(key, || {
            (Spring::at(goal), pass, time)
        });
        if !enabled || pass > state.1 + 1 {
            *state = (Spring::at(goal), pass, time);
            return (goal, false);
        }
        let dt = (time - state.2).clamp(0., 0.068) as f32;
        let active = state.0.step(goal, dt, omega, z);
        state.1 = pass;
        state.2 = time;
        (state.0.x, active)
    });
    if more {
        ui.ctx().request_repaint();
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Context, Event, Key, Modifiers, PointerButton, RawInput};

    fn key(key: Key, pressed: bool) -> Event {
        Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        }
    }

    fn mouse(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        }
    }

    fn frame(
        ctx: &Context,
        time: f64,
        events: Vec<Event>,
        focus: Option<bool>,
    ) -> (Rect, Optical, bool) {
        let input = RawInput {
            time: Some(time),
            focused: true,
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400., 160.))),
            events,
            ..Default::default()
        };
        let mut sample = None;
        ctx.run_ui(input, |ui| {
            let (r, resp) = ui.allocate_exact_size(vec2(120., 32.), Sense::click());
            match focus {
                Some(true) => resp.request_focus(),
                Some(false) => resp.surrender_focus(),
                None => {}
            }
            let pose = button_rect(ui, &palette(true), &resp, r);
            let optic = Optical::read(ui, &resp, pose);
            let second = Optical::read(ui, &resp, pose);
            assert_eq!(optic.motion, second.motion);
            assert_eq!(optic.pointer, second.pointer);
            sample = Some((r, optic, resp.clicked()));
        })
        .textures_delta
        .clear();
        sample.unwrap()
    }

    #[test]
    fn optical_drag_tracks_the_pointer_and_releases_without_moving_the_hit_box() {
        let ctx = Context::default();
        let (hit, _, _) = frame(&ctx, 0., vec![], None);
        let left = hit.center() - vec2(37., 0.);
        let right = hit.center() + vec2(37., 0.);
        frame(&ctx, 0.02, vec![Event::PointerMoved(left)], None);
        let (r, start, _) = frame(&ctx, 0.08, vec![mouse(left, true)], None);
        assert_eq!(r, hit);
        assert!(start.pointer[2] < -0.4);
        let (r, moving, fired) = frame(&ctx, 0.12, vec![Event::PointerMoved(right)], None);
        assert_eq!(r, hit);
        assert!(!fired);
        assert!(moving.pointer[0] > 0.25 && moving.pointer[2] < -0.4,
            "pointer {:?}, motion {:?}", moving.pointer, moving.motion);
        assert!(moving.flow[0] < moving.pointer[0]);
        assert!(moving.motion[1] > 0.5);
        // The visible rim should catch up even when the mouse stops for
        // longer than egui's long-press timeout. Do not lose the anchor.
        for i in 1..=35 {
            let (r, held, fired) = frame(&ctx, 0.12 + i as f64 / 25., Vec::new(), None);
            assert_eq!(r, hit);
            assert!(!fired);
            assert!(held.pointer[0] > 0.25 && held.pointer[2] < -0.4);
            assert!(held.motion[1] > 0.5);
            if i > 24 {
                assert!((held.flow[0] - held.pointer[0]).abs() < 0.001);
            }
        }
        let (_, back, fired) = frame(&ctx, 1.56, vec![Event::PointerMoved(left)], None);
        assert!(!fired);
        assert!(back.pointer[0] < -0.25 && back.flow[0] > back.pointer[0]);
        let away = pos2(365., 140.);
        frame(&ctx, 1.58, vec![Event::PointerMoved(away)], None);
        let (_, _, clicked) = frame(&ctx, 1.60, vec![mouse(away, false)], None);
        assert!(!clicked);
        for i in 1..=35 {
            frame(&ctx, 1.60 + i as f64 / 25., Vec::new(), None);
        }
        let (r, rest, _) = frame(&ctx, 3.09, Vec::new(), None);
        assert_eq!(r, hit);
        assert_eq!(rest.motion, Optical::default().motion);
        assert_eq!(rest.flow, Optical::default().flow);
        assert!(!ctx.has_requested_repaint());
    }

    #[test]
    fn static_editor_icons_leave_control_feedback_and_reduced_motion_intact() {
        let ctx = Context::default();
        let sample = |time: f64, events: Vec<Event>, animate: bool| {
            let mut result = (Pos2::ZERO, Optical::default());
            let input = RawInput {
                time: Some(time),
                focused: true,
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                ui.style_mut().animation_time = if animate { 0.18 } else { 0. };
                crate::w::static_editor_icons(ui, |ui| {
                    let (r, resp) = ui.allocate_exact_size(vec2(90., 32.), Sense::click());
                    assert!(!ui_icons::Skin::load(ui.ctx()).hover(ui, true));
                    result = (r.center(), Optical::read(ui, &resp, r));
                });
            })
            .textures_delta
            .clear();
            result
        };
        let at = sample(0., vec![], true).0;
        sample(0.01, vec![Event::PointerMoved(at)], true);
        sample(0.02, vec![mouse(at, true)], true);
        assert!(sample(0.09, vec![], true).1.motion[1] > 0.5);
        assert_eq!(
            sample(0.12, vec![mouse(at, false)], false).1.motion,
            Optical::default().motion
        );
    }

    #[test]
    fn pointer_leaving_or_releasing_outside_never_confirms() {
        for move_first in [false, true] {
            let ctx = Context::default();
            let (r, _, _) = frame(&ctx, 0., vec![], None);
            let at = r.center() + vec2(25., 0.);
            let away = r.right_center() + vec2(32., 0.);
            frame(&ctx, 0.01, vec![Event::PointerMoved(at)], None);
            frame(&ctx, 0.02, vec![mouse(at, true)], None);
            let (_, down, _) = frame(&ctx, 0.09, vec![], None);
            assert!(down.motion[1] > 0.5);
            if move_first {
                let (_, out, _) = frame(&ctx, 0.12, vec![Event::PointerMoved(away)], None);
                assert_eq!(out.motion[2], -1.);
            }
            let (_, up, _) = frame(&ctx, 0.15, vec![mouse(away, false)], None);
            assert_eq!(up.motion[2], -1.);
            let (_, after, _) = frame(&ctx, 0.21, vec![], None);
            assert_eq!(after.motion[2], -1.);
        }
    }

    #[test]
    fn enter_and_space_hold_the_visual_center_and_release_once() {
        for k in [Key::Enter, Key::Space] {
            let ctx = Context::default();
            let (r, _, _) = frame(&ctx, 0., vec![], Some(true));
            let at = r.center() + vec2(45., -8.);
            frame(&ctx, 0.01, vec![Event::PointerMoved(at)], None);
            let (_, start, clicked) = frame(&ctx, 0.02, vec![key(k, true)], None);
            assert!(clicked);
            assert_eq!(start.motion[2], -1.);
            let (_, hold, _) = frame(&ctx, 0.12, vec![], None);
            assert_eq!(hold.pointer, [0.; 4]);
            assert!(hold.motion[1] > 0.5);
            assert_eq!(hold.motion[2], -1.);
            let (_, up, clicked) = frame(&ctx, 0.17, vec![key(k, false)], None);
            assert!(!clicked);
            assert_eq!(&up.pointer[2..], &[0.; 2]);
            assert_eq!(up.motion[2], 0.);
            let (_, after, _) = frame(&ctx, 0.23, vec![], None);
            assert!(after.motion[2] > 0.);
        }
    }

    #[test]
    fn losing_keyboard_focus_cancels_the_pending_wave() {
        let ctx = Context::default();
        frame(&ctx, 0., vec![], Some(true));
        frame(&ctx, 0.03, vec![key(Key::Space, true)], None);
        let (_, lost, _) = frame(&ctx, 0.10, vec![], Some(false));
        assert_eq!(lost.motion[2], -1.);
        let (_, end, clicked) = frame(&ctx, 0.15, vec![key(Key::Space, false)], None);
        assert!(!clicked);
        assert_eq!(end.motion[2], -1.);
    }

    #[test]
    fn a_tap_between_frames_still_confirms_at_the_actual_contact() {
        let ctx = Context::default();
        let (r, _, _) = frame(&ctx, 0., vec![], None);
        let at = r.center() - vec2(32., 0.);
        frame(&ctx, 0.01, vec![Event::PointerMoved(at)], None);
        let (_, tap, clicked) = frame(&ctx, 0.03, vec![mouse(at, true), mouse(at, false)], None);
        assert!(clicked);
        assert!(tap.motion[1] > 0.);
        assert_eq!(tap.motion[2], 0.);
        assert!(tap.pointer[2] < -0.4);
    }
}
