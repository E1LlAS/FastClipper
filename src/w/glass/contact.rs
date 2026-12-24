//! Local press and release of the optical rim. The widget remains the sole
//! owner of input, hit testing, focus, and activation.
use super::*;

#[derive(Clone, Copy)]
struct Contact {
    relative: Vec2,
    release: Option<f64>,
}

#[derive(Clone, Copy)]
pub(super) struct Pulse {
    relative: Vec2,
    progress: f32,
}

impl Pulse {
    const DURATION: f64 = 0.36;
    pub(super) fn read(ui: &Ui, response: &Response, id: Id, allowed: bool) -> Option<Self> {
        let key = id.with("glass_contact");
        let ctx = ui.ctx();
        let (now, focused) = ui.input(|i| (i.time, i.focused));
        let held = response.is_pointer_button_down_on();
        let activate = response.clicked();
        let old = ctx.data(|d| d.get_temp::<Contact>(key));
        let clear = || {
            if old.is_some() {
                ctx.data_mut(|d| d.remove::<Contact>(key));
            }
            None
        };
        if !allowed || !focused {
            return clear();
        }
        if !held && !activate && old.is_none() {
            return None;
        }
        if !held && !activate && old.is_some_and(|c| c.release.is_none()) {
            return clear();
        }
        let mut contact =
            if let Some(c) = old.filter(|c| c.release.is_none() || (!held && !activate)) {
                c
            } else {
                let r = response.rect;
                let at = response.interact_pointer_pos().unwrap_or(r.center());
                Contact {
                    relative: (r.clamp(at) - r.min) / r.size().max(Vec2::splat(1.)),
                    release: None,
                }
            };
        if activate {
            contact.release = Some(now);
        }
        if held || activate {
            ctx.data_mut(|d| d.insert_temp(key, contact));
        }
        let progress = if let Some(at) = contact.release {
            let t = ((now - at) / Self::DURATION) as f32;
            if !(0.0..1.0).contains(&t) {
                return clear();
            }
            ctx.request_repaint();
            t
        } else {
            -1.
        };
        Some(Self {
            relative: contact.relative,
            progress,
        })
    }

    pub(super) fn wave(self, r: Rect) -> Wave {
        let origin = r.min + self.relative * r.size();
        let reach = (r.max - origin).max(origin - r.min).length();
        let band = (reach * 0.17).clamp(10., 28.);
        let t = self.progress.max(0.);
        Wave {
            origin,
            travel: (1. - (1. - t).powf(1.7)) * (reach + band),
            band,
            fade: (1. - t * t).powi(2),
            held: self.progress < 0.,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Wave {
    origin: Pos2,
    travel: f32,
    band: f32,
    fade: f32,
    held: bool,
}

impl Wave {
    pub(super) fn samples(self, edge: Pos2) -> (f32, f32) {
        let diff = edge - self.origin;
        if self.held {
            let pressed = (-diff.length_sq() / 740.).exp();
            return (-0.42 * pressed, 0.28 * pressed);
        }
        let d = (diff.length() - self.travel) / self.band;
        if !(-5.0..3.0).contains(&d) {
            return (0., 0.);
        }
        let crest = (-d * d).exp() * self.fade;
        let wake = (-((d + 1.1) / 1.6).powi(2)).exp() * self.fade;
        (0.50 * crest - 0.31 * wake, crest)
    }
}

#[test]
fn off_center_wave_reaches_far_shoulder_last_and_settles() {
    let r = Rect::from_min_size(Pos2::ZERO, vec2(165., 32.));
    let at = |t| {
        Pulse {
            relative: vec2(0.08, 0.5),
            progress: t,
        }
        .wave(r)
    };
    let read = |t| [r.left_center(), r.right_center()].map(|pt| at(t).samples(pt));
    assert!(read(-1.)[0].0 < 0. && read(-1.)[1].0.abs() < 0.001);
    assert!(read(0.05)[0].1 > read(0.05)[1].1);
    assert!(read(0.65)[0].1 < read(0.65)[1].1);
    assert_eq!(read(1.), [(0., 0.); 2]);
}
