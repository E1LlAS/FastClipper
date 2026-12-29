//! Snow belongs to the free lip above the main workspace. No native mouse
//! hooks, no global input capture, no particles over the video or controls.
use super::*;
use egui::{Painter, Pos2};
mod fall;
mod figure;
mod paint;
mod play;
mod view;
use view::Room;
const N: usize = 384;
const MAX: usize = 24;
const STANDARD_R: f32 = 10.3;
const MAX_DEPTH: f32 = 24.;
const JOIN: f32 = 0.83;
// Leave the workspace where it is for ordinary snowmen. Extra headroom
// for large figures is negotiated with the panel in space().
pub(crate) const SPACE: f32 = 59.0;
const SKY: f32 = SPACE - 5.0;

#[derive(Clone, Copy, Debug, Default)]
struct Snowball {
    x: f32,
    r: f32,
    torso: f32,
    head: f32,
    bob: f32,
}
#[derive(Clone, Copy)]
struct Drag {
    ball: Snowball,
    last: f32,
    rolling: bool,
    origin: f32,
    offset: egui::Vec2,
    floor: f32,
    grab_scale: f32,
    area: f32,
}
#[derive(Clone, Copy)]
struct Taps {
    index: usize,
    count: u8,
    last: f64,
}
#[derive(Clone)]
struct Bank {
    height: [f32; N],
    // Fresh flakes settle into the visible drift over several frames.
    fresh: [f32; N],
    settling: [f32; N],
    fresh_lip: [f32; N],
    gathered: [f32; N],
    balls: Vec<Snowball>,
    drag: Option<Drag>,
    taps: Option<Taps>,
    scale: f32,
    sky: f32,
    last: f64,
    flakes: Vec<fall::Flake>,
    seed: u64,
    wind: f32,
    elapsed: f32,
    eddy: f32,
    eddy_timer: f32,
    drift: f32,
    gusts: Vec<fall::Gust>,
    ledge: [f32; N],
    air: Vec<play::Flight>,
    powder: Vec<play::Powder>,
}

pub(crate) fn space(ui: &Ui) -> f32 {
    let mut room = Room::load(ui);
    let shown = room.reserve(ui, super::motion(ui));
    room.save(ui);
    shown
}

pub(crate) fn ledge(ui: &mut Ui, surface: Rect, now: f64, dark: bool) {
    let mut room = Room::load(ui);
    let floor = surface.top();
    let rail = Rect::from_min_max(
        pos2(surface.left() + 4., floor - (room.shown - 1.)),
        pos2(surface.right() - 4., floor + 6.),
    );
    let width = rail.width();
    if width < 100. || !rail.is_finite() {
        return;
    }
    let id = Id::unique("fc_snow_ledge");
    let mut snow = ui
        .ctx()
        .data_mut(|d| d.remove_temp::<Bank>(id))
        .unwrap_or_default();
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let (active, hidden) = ui.input(|i| {
        (
            i.focused,
            i.viewport().minimized == Some(true) || i.viewport().occluded == Some(true),
        )
    });
    if hidden {
        snow.cancel(width);
        snow.last = now;
        ui.ctx().data_mut(|d| d.insert_temp(id, snow));
        return;
    }
    snow.resize(width);
    snow.sky = room.shown - 5.;
    let hit = ui.interact(
        rail,
        ui.scope_id().with("snow_touch"),
        Sense::click_and_drag(),
    );
    let pos = |x: f32| ((x - rail.left()) / width).clamp(0., 1.);
    let at = |x: f32| rail.left() + x * width;
    let moving = super::motion(ui);
    if moving {
        snow.advance(now, width);
        if active && let Some(m) = pointer.filter(|&m| rail.contains(m)) {
            let delta = ui.input(|i| i.pointer.delta());
            let delta = delta * (23.0 / delta.length().max(23.0));
            if delta.length_sq() > 0.01 {
                for f in &mut snow.flakes {
                    let dist = ((at(f.x) - m.x) / 45.).powi(2)
                        + ((floor - (1. - f.y) * snow.sky - m.y) / 22.).powi(2);
                    let weight = (1. - dist).max(0.).powi(2) * f.depth * 0.52;
                    f.x = (f.x + delta.x * weight / width).rem_euclid(1.);
                    f.y = (f.y + delta.y * weight / snow.sky).clamp(-0.2, 1.);
                }
            }
        }
    } else {
        if snow.last == 0. {
            for i in 1..=90 {
                snow.advance(i as f64 / 20., width);
            }
            snow.flakes.clear();
        }
        snow.rest(width);
        snow.last = now;
    }
    let mut hand = None;
    if snow.drag.is_none() {
        snow.fit(rail, floor, None);
    }
    if !active
        || ui.input(|i| i.key_pressed(egui::Key::Escape))
        || (pointer.is_none() && !ui.input(|i| i.pointer.primary_down()))
    {
        snow.cancel(width);
    } else if let Some(mouse) = pointer {
        let primary = egui::PointerButton::Primary;
        if hit.drag_started_by(primary) {
            let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(mouse);
            let x = pos(origin.x);
            let slot = snow.pick(rail, floor, origin);
            if slot.is_some() || origin.y >= floor - snow.depth(x) - 11. {
                let foot = slot.map_or(pos2(origin.x, floor), |i| {
                    snow.foot(rail, floor, snow.balls[i])
                });
                let offset = if slot.is_some() {
                    (foot - origin) / snow.scale
                } else {
                    egui::Vec2::ZERO
                };
                snow.pick_up(x, slot);
                if let Some(d) = &mut snow.drag {
                    d.offset = offset;
                    d.floor = foot.y;
                }
            }
        }
        let was_dragging = snow.drag.is_some();
        if let Some(d) = snow.drag {
            // Expansion moves the floor down under a stationary mouse.
            // Continue a horizontal roll in either the old or the new bed.
            let rolling = d.rolling
                && mouse.y >= floor.min(d.floor) - snow.depth(pos(mouse.x)).max(12.) - 5.
                && mouse.y <= floor.max(d.floor) + 18.;
            if rolling {
                snow.roll(pos(mouse.x), width);
            } else if let Some(d) = &mut snow.drag {
                d.last = pos(mouse.x);
            }
            let mut b = snow.drag.unwrap().ball;
            let x = b.within_rail(pos(mouse.x + d.offset.x * snow.scale), width);
            b.x = x;
            let offset = if d.rolling { b.r } else { d.offset.y };
            let lift = if rolling {
                0.
            } else {
                // A taller preview may zoom the scene out. Measure the drag
                // against its initial projection to avoid amplifying the lift
                // every frame when the mouse leaves through the top edge.
                ((d.floor - mouse.y.max(rail.top())) / d.grab_scale - offset).max(0.)
            };
            let inside = rail.expand2(vec2(8., 13.)).contains(mouse);
            if ui.input(|i| i.pointer.primary_down()) {
                let mut held = lift.max(snow.support(b));
                if inside && let Some(i) = snow.nearest(x, width, b.r.max(6.)) {
                    let base = snow.balls[i];
                    if base.count() + b.count() <= 3 {
                        b.x = b.within_rail(base.x, width);
                        held = snow.support(base) + base.contact(b);
                    }
                }
                hand = Some((b, held));
            } else if inside {
                snow.drop_at(x, width, lift, ui.input(|i| i.pointer.velocity()), moving);
            } else {
                snow.cancel(width);
            }
        }
        // Count completed primary clicks, never the release after a drag.
        // egui's built-in triple click would reject clicks on different
        // tiers. Several complete clicks can also share one input frame.
        if !was_dragging && !hit.drag_stopped_by(primary) && hit.clicked_by(primary) {
            ui.input(|input| {
                for event in &input.events {
                    if let egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        ..
                    } = event
                    {
                        snow.tap(snow.pick(rail, floor, *pos), now, width);
                    }
                }
            });
        } else if ui.input(|i| i.pointer.any_released()) {
            snow.taps = None;
        }
        if !was_dragging
            && hit.secondary_clicked()
            && let Some(i) = snow.pick(rail, floor, mouse)
        {
            snow.clear(i);
        }
        if !moving {
            snow.rest(width);
        }
    }
    let mut wanted = snow.fit(rail, floor, hand);
    // Let fragments fall through the space the snowman occupied before
    // sliding the workspace back up underneath them.
    if snow.powder.iter().any(|f| f.returned > 0.) {
        wanted = wanted.max(room.wanted);
    }
    if room.wanted != wanted {
        room.wanted = wanted;
        room.save(ui);
        ui.ctx().request_repaint();
    }
    let dragging = snow.drag.is_some();
    let hover = hit.hovered();
    let hint = if !hover || dragging {
        ""
    } else if snow.balls.iter().any(|b| b.torso > 0.) {
        crate::t("Перетащи снеговика  ·  Три клика разбивают его  ·  ПКМ убирает")
    } else if snow.balls.iter().any(|b| b.head > 0.) {
        crate::t("Добавь третий снежок для шарфа  ·  Три клика разбивают снеговика")
    } else if snow.balls.is_empty() {
        crate::t("Проведи по снегу с зажатой левой кнопкой, чтобы скатать снежок")
    } else {
        crate::t("Положи второй снежок на первый, чтобы собрать снеговика")
    };
    ui.ctx()
        .data_mut(|d| d.insert_temp(id.with("hint"), hint.to_owned()));
    hit.on_hover_cursor(if dragging {
        egui::CursorIcon::Grabbing
    } else {
        egui::CursorIcon::Grab
    });
    let p = ui.painter().with_clip_rect(ui.ctx().content_rect());
    if moving {
        paint::sky(&p, &snow, rail, floor, dark);
    }
    paint::surface(&p, &snow, surface, rail, dark, moving);
    figure::scene(&p, &snow, rail, floor, pointer, dark);
    let probe = snow
        .balls
        .iter()
        .max_by(|a, b| a.count().cmp(&b.count()).then_with(|| a.r.total_cmp(&b.r)))
        .map(|&b| {
            let foot = snow.foot(rail, floor, b);
            let center = b.shown(snow.scale).circles(foot, 0.)[0].0;
            (center, b.count(), b.r)
        });
    ui.ctx()
        .data_mut(|d| d.insert_temp(id.with("figure"), probe));
    if let Some((b, lift)) = hand {
        let foot = pos2(at(b.x), floor - lift * snow.scale);
        figure::draw(
            &p.with_clip_rect(rail),
            b.shown(snow.scale),
            foot,
            pointer,
            dark,
        );
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }
    let busy = dragging
        || hover
        || !snow.air.is_empty()
        || !snow.powder.is_empty()
        || snow.balls.iter().any(|b| b.bob > 0.);
    ui.ctx().data_mut(|d| d.insert_temp(id, snow));
    if moving {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(if busy { 16 } else { 30 }));
    }
}

pub(crate) fn test_figure(ctx: &egui::Context) -> Option<(egui::Pos2, usize, f32)> {
    ctx.data(|d| d.get_temp(Id::unique("fc_snow_ledge").with("figure")))
        .flatten()
}

pub(crate) fn hint(ui: &Ui) -> String {
    ui.ctx()
        .data_mut(|d| d.remove_temp::<String>(Id::unique("fc_snow_ledge").with("hint")))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
