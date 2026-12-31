//! Window-wide snowfall and snow play. All positions, including the cursor
//! and the launch height, use the same coordinates as the visible workspace.
use super::*;
use egui::{Painter, Pos2};
mod clearance;
pub(crate) use clearance::{status_label, status_painter, status_space};
mod composite;
mod fall;
mod figure;
mod impact;
mod input;
mod paint;
mod play;
mod shelves;
pub(crate) use shelves::ledge;
mod view;
const N: usize = 384;
const MAX: usize = 24;
const STANDARD_R: f32 = 10.3;
const MAX_DEPTH: f32 = 24.;
const JOIN: f32 = 0.83;
pub(crate) const GUTTER: f32 = MAX_DEPTH + 8.;
// Reference column for the slowest flakes' velocity and the weather tests.
const SKY: f32 = 54.;
#[cfg(test)]
const SPACE: f32 = SKY + 5.;

#[derive(Clone, Copy, Debug, Default)]
struct Snowball {
    x: f32,
    /// Stable UI support. None is the bottom of the window.
    shelf: Option<Id>,
    r: f32,
    torso: f32,
    head: f32,
    bob: f32,
    // Surface identity follows each physical snowball, bottom to top.
    seeds: [u32; 3],
    squeeze: f32,
}
#[derive(Clone, Copy)]
struct Drag {
    ball: Snowball,
    last: f32,
    source: Option<Snowball>,
    offset: egui::Vec2,
    previous: Pos2,
    origin: Pos2,
    area: f32,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Full,
    Single,
    Stack,
    Split,
    SplitBlocked,
    Removed,
    Crumbled,
    Burst,
}
#[derive(Clone)]
struct Bank {
    next_shape: u32,
    height: [f32; N],
    // Fresh flakes settle into the visible drift over several frames.
    fresh: [f32; N],
    settling: [f32; N],
    fresh_lip: [f32; N],
    gathered: [f32; N],
    absorbed: Vec<Snowball>,
    balls: Vec<Snowball>,
    drag: Option<Drag>,
    press: Option<Pos2>,
    floor_since: Option<f64>,
    last_action: Option<(Action, f64)>,
    span: f32,
    radius_limit: f32,
    last: f64,
    flakes: Vec<fall::Flake>,
    seed: u64,
    wind: f32,
    elapsed: f32,
    eddy: f32,
    eddy_timer: f32,
    wind_point: Option<(Pos2, f64)>,
    shelves: shelves::Shelves,
    gusts: Vec<fall::Gust>,
    ledge: [f32; N],
    air: Vec<play::Flight>,
    powder: Vec<play::Powder>,
}

fn id() -> Id {
    Id::unique("fc_snow_ledge")
}

fn carry_layer() -> egui::LayerId {
    egui::LayerId::new(egui::Order::Middle, id().with("carry"))
}
fn figure_layer() -> egui::LayerId {
    egui::LayerId::new(egui::Order::Middle, id().with("figures"))
}

pub(crate) fn suspend(ctx: &egui::Context) {
    // A drag must not resume when leaving full screen or re-enabling snow.
    ctx.data_mut(|d| {
        d.remove::<Bank>(id());
        d.remove::<shelves::Layout>(id());
        d.remove::<clearance::Footprints>(id().with("bounds"));
        d.remove::<String>(id().with("hint"));
        d.remove::<Option<(Pos2, usize, f32)>>(id().with("figure"));
    });
}

pub(crate) fn page(ui: &mut Ui, now: f64, dark: bool) {
    weather(ui, now, dark, false);
}

/// Fullscreen playback keeps the weather but never handles a snow gesture.
pub(crate) fn sky_only(ui: &mut Ui, now: f64, dark: bool) {
    weather(ui, now, dark, true);
}

fn weather(ui: &mut Ui, now: f64, dark: bool, sky_only: bool) {
    let ctx = ui.ctx();
    let field = ctx.content_rect();
    let floor = field.bottom();
    let width = field.width();
    if width < 100. || field.height() < 80. || !field.is_finite() {
        suspend(ctx);
        return;
    }
    let id = id();
    ctx.plugin_or_default::<composite::SnowOverlay>();
    let mut snow = ctx.data_mut(|d| d.remove_temp::<Bank>(id)).unwrap_or_default();
    let (active, hidden, pointer) = ui.input(|i| (
        i.focused,
        i.viewport().minimized == Some(true) || i.viewport().occluded == Some(true),
        i.pointer.interact_pos(),
    ));
    let active = active && !hidden && !sky_only && ctx.memory(|m| m.top_modal_layer().is_none());
    if !active {
        snow.wind_point = None;
        snow.press = None;
        snow.floor_since = None;
        snow.cancel(width);
    }
    if hidden {
        snow.last = now;
        ctx.data_mut(|d| {
            d.remove::<shelves::Layout>(id);
            d.insert_temp(id, snow);
        });
        return;
    }
    snow.span = field.height();
    snow.radius_limit = view::ball_limit(field);
    snow.resize(width);
    let moving = super::motion(ui);
    if snow.last == 0. && snow.height.iter().all(|h| *h == 0.) {
        snow.dust(width);
    }
    if moving {
        snow.advance(now, width);
    } else {
        snow.rest(width);
        snow.last = now;
    }

    let (hand, hover) = if active {
        snow.pointer(ui, field, pointer, moving)
    } else {
        (None, false)
    };
    if !moving { snow.rest(width); }
    let dragging = snow.drag.is_some();
    let hint = if active { snow.hint_at(field, pointer, hover) } else { "" };
    if dragging || hover {
        ctx.set_cursor_icon(if dragging { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
    }
    // The sky is composited at the end of the page pass. Keep settled and
    // moving figures in front of thumbnails, including after mouse release.
    let p = ctx.layer_painter(ui.layer_id());
    if moving {
        paint::sky(&p, &snow, field, floor, dark);
    }
    if sky_only {
        ctx.data_mut(|d| {
            d.remove::<shelves::Layout>(id);
            d.remove::<clearance::Footprints>(id.with("bounds"));
            d.insert_temp(id, snow);
        });
        if moving { ctx.request_repaint_after(std::time::Duration::from_millis(33)); }
        return;
    }
    let bed = Rect::from_min_max(pos2(field.left() - 16., floor), field.right_bottom() + vec2(16., 5.));
    paint::surface(&p, &snow, bed, field, dark, moving);
    let front = ctx.layer_painter(figure_layer()).with_clip_rect(field);
    let mut footprints = figure::scene(&front, &snow, field, floor, pointer, dark);
    if let Some((ball, foot)) = hand {
        footprints.include(ball, foot);
        figure::carried(&p.with_clip_rect(field), ball, foot, pointer, dark);
    }
    let probe = snow.balls.iter()
        .max_by(|a, b| a.count().cmp(&b.count()).then_with(|| a.r.total_cmp(&b.r)))
        .map(|&b| {
            let foot = snow.foot(field, floor, b);
            let center = snow.visible(b, width).circles(foot, 0.)[0].0;
            (center, b.count(), b.r)
        });
    let busy = dragging || !snow.air.is_empty() || !snow.powder.is_empty()
        || snow.balls.iter().any(|b| b.bob > 0.);
    ctx.data_mut(|d| {
        d.insert_temp(id, shelves::Layout::begin(field, dark, moving));
        d.insert_temp(id.with("bounds"), footprints);
        d.insert_temp(id.with("hint"), hint.to_owned());
        d.insert_temp(id.with("figure"), probe);
        d.insert_temp(id, snow);
    });
    if moving {
        ctx.request_repaint_after(std::time::Duration::from_millis(if busy { 16 } else { 33 }));
    }
}

pub(crate) fn test_figure(ctx: &egui::Context) -> Option<(egui::Pos2, usize, f32)> {
    ctx.data(|d| d.get_temp(Id::unique("fc_snow_ledge").with("figure")))
        .flatten()
}

#[cfg(debug_assertions)]
pub(crate) fn test_stack(ctx: &egui::Context, x: f32, radii: &[f32]) {
    ctx.data_mut(|d| {
        let Some(mut bank) = d.remove_temp::<Bank>(id()) else { return };
        bank.balls.clear();
        bank.air.clear();
        bank.powder.clear();
        bank.last_action = None;
        bank.balls.push(Snowball::from_parts(
            x, radii, &[31_938_187, 793_638_105, 315_238][..radii.len()],
        ));
        d.insert_temp(id(), bank);
    });
}

pub(crate) fn test_settled(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<Bank>(id()))
        .is_some_and(|b| b.drag.is_none() && b.air.is_empty())
}

pub(crate) fn hint(ui: &Ui) -> String {
    ui.ctx()
        .data_mut(|d| d.remove_temp::<String>(Id::unique("fc_snow_ledge").with("hint")))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
