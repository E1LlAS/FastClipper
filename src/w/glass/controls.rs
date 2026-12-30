//! Interaction policy for Liquid Glass. egui owns the hit boxes, semantics and
//! keyboard navigation. Drawing, timing and focus treatment live here only.
use super::motion::travel;
use super::*;

pub(in crate::w) fn focus(ui: &Ui, p: &Pal, resp: &Response, r: Rect) {
    if !resp.has_focus() || resp.hovered() || !resp.enabled() {
        return;
    }
    let frame = r.expand(1.);
    ui.painter().rect_stroke(frame, (0.5 * frame.height()).min(18.) as u8,
        Stroke::new(1.45, p.text), StrokeKind::Inside);
}

// Fixed targets with a lifting optical centre. Disabled and destructive
// inline actions never get a coloured face.
pub(in crate::w) fn action(
    ui: &Ui,
    p: &Pal,
    r: Rect,
    resp: &Response,
    text: &str,
    kind: Kind,
    enabled: bool,
    custom: Option<char>,
    state: Option<(Id, bool)>,
) {
    let face = if !enabled {
        Face::Disabled
    } else if kind == Kind::Accent {
        Face::Primary
    } else {
        Face::Button
    };
    let close = matches!(text, "×" | "✕");
    // Compact actions reserve horizontal hit padding but use the sphere,
    // centred on the unchanged egui target.
    let r = if r.width() <= r.height() + 4.1 && r.height() <= r.width() + 4.1 {
        Rect::from_center_size(r.center(), Vec2::splat(r.width().min(r.height())))
    } else { r };
    let r = if enabled {
        button_rect(ui, p, resp, r)
    } else {
        r
    };
    let optics = if enabled {
        Optical::read(ui, resp, r)
    } else {
        Optical::default()
    };
    let press = optics.motion[1];
    let hover = optics.motion[0];
    let lift = optics.flow[2];
    let primary = enabled && kind == Kind::Accent && !close;
    let ink = if !enabled {
        // add_enabled_ui already applies disabled_alpha. Only manually
        // disabled controls in a live Ui still need their own dimming.
        if ui.is_enabled() { lerp(p.card, p.text, 0.68) } else { p.text }
    } else if primary {
        p.bg
    } else if kind == Kind::Danger {
        p.danger
    } else if close || kind == Kind::Ghost {
        let deletes = text.starts_with("Удалить") || text.starts_with("Убрать") ||
            text.starts_with("Очистить") || text.starts_with("Стереть");
        lerp(p.muted, if deletes {p.danger} else {p.text}, hover)
    } else {
        p.text
    };
    if !close && kind != Kind::Ghost {
        ui.painter()
            .add(face.shape(ui.painter(), p, r, r.height() * 0.5, optics));
        if primary {
            // Invert the main action over the moving lens. Leave the outer
            // highlight exposed and follow the optical centre during a press.
            let core = r.shrink(1.25);
            let opacity = (0.66 + 0.08 * hover - 0.04 * press).clamp(0.62, 0.76);
            ui.painter().rect(core, core.height() * 0.5, p.text.gamma_multiply(opacity),
                Stroke::new(1., p.text.gamma_multiply(0.88)), StrokeKind::Inside);
        }
    }
    let size = 1. + lift * 0.044 - press * 0.032;
    let centre = r.center();
    if close {
        paint_ui_icon(ui, centre, '\u{e4f6}', 17. * size, ink, state);
    } else if let Some(ch) = match text {
        "‹" => Some('\u{e138}'),
        "›" => Some('\u{e13a}'),
        _ => text
            .chars()
            .next()
            .filter(|ch| ch.len_utf8() == text.len() && ('\u{e000}'..='\u{f8ff}').contains(ch)),
    } {
        paint_ui_icon(ui, centre, ch, 17. * size, ink, state);
    } else if !text.is_empty() {
        let mut font = fb(T_TEXT);
        // Keep small text pixel-stable, including at fractional Windows DPI.
        if r.width() > 72. {
            font.size += ((size - 1.) * T_TEXT * 2.).round() * 0.5;
        }
        paint_content_with_glyph(ui, centre, text, font, ink, ink, state, custom);
    }
    focus(ui, p, resp, r);
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

pub(in crate::w) fn segments(
    ui: &Ui,
    p: &Pal,
    r: Rect,
    id: Id,
    items: &[&str],
    cur: usize,
    hits: &[(Rect, Response)],
) {
    let selected = hits.get(cur);
    let key = id.with(("optical-selection", items.len(), r.width().round() as i32));
    let local = |slot: Rect| (slot.center().x - r.left(), slot.width());
    let destination = selected.map(|(slot, _)| local(*slot));
    let (to, width) = ui.ctx().data_mut(|d| {
        let old = d.get_temp_mut_or_insert_with::<(f32, f32)>(key, || local(hits[0].0));
        if let Some(goal) = destination {
            *old = goal;
        }
        *old
    });
    let opacity = travel(ui, key.with(0), f32::from(selected.is_some()), 35., 1.).clamp(0., 1.);
    let x = travel(ui, key.with(1), to, 32., 0.87);
    let w = travel(ui, key.with(2), width, 29., 0.85);
    let lag = travel(ui, key.with(3), to, 23., 0.91);
    // A very small temporary elongation follows actual travel distance.
    // Both ends stay inside the row, including a fast change of direction.
    let extend = ((x - lag).abs() * 0.23).min(9.);
    let half = ((w + extend) * 0.5).clamp(1., ((r.width() - 4.) * 0.5).max(1.));
    let cx = x.clamp(half + 2., (r.width() - half - 2.).max(half + 2.));
    let selected_rect = Rect::from_center_size(
        pos2(r.left() + cx, r.center().y),
        vec2(2. * half, r.height() - 4.2 - extend * 0.09),
    );
    // A single, travelling lens. Unselected tabs stay on the original scene.
    if opacity > 0.005 {
        let optics = selected
            .map(|(_, resp)| Optical::read(ui, resp, selected_rect))
            .unwrap_or_default();
        let press = optics.motion[1];
        let mut surface = ui.painter().clone();
        surface.multiply_opacity(opacity);
        let pill = selected_rect.shrink(0.7 * press);
        surface.add(Face::Choice(1.).shape(&surface, p, pill, pill.height() * 0.5, optics));
        // A glass lens can all but disappear on a matching wallpaper. Anchor
        // the cue to the moving lens so it never lights a second selection.
        selected_mark(&surface, p, pill);
    }
    for (i, (hit, resp)) in hits.iter().enumerate() {
        let selected = i == cur;
        let light = Optical::read(ui, resp, *hit);
        let hover = light.motion[0];
        let press = light.motion[1];
        let on = travel(
            ui,
            key.with(("selected", i)),
            f32::from(selected),
            28.,
            0.98,
        );
        let tint = (on + hover - 0.18 * press).clamp(0., 1.);
        let ink = if resp.enabled() {
            lerp(p.muted, p.text, tint)
        } else {
            lerp(p.card, p.text, 0.55)
        };
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::RadioButton, resp.enabled(), selected, crate::t(items[i]))
        });
        let centered = hit.center() + vec2(0., 0.6 * press - 0.68 * light.flow[2]);
        paint_content_with_icon(ui, centered, items[i], fb(T_TEXT), ink, ink, Some((resp.id, resp.hovered())));
        if resp.has_focus() && !resp.hovered() && resp.enabled() {
            let frame = hit.shrink(1.4);
            ui.painter().rect_stroke(frame, (frame.height()*0.5) as u8,
                Stroke::new(1.2,p.text),egui::StrokeKind::Inside);
        }
    }
}

// Continuous polyline with a single moving head and round ends.
fn tick(paint: &egui::Painter, c: Pos2, r: f32, ink: Color32, t: f32) {
    let t = t.clamp(0., 1.);
    if t < 0.005 {
        return;
    }
    let a = c + vec2(-0.88, -0.01) * r;
    let b = c + vec2(-0.22, 0.57) * r;
    let d = c + vec2(0.91, -0.62) * r;
    let l = a.distance(b);
    let n = (l + b.distance(d)) * t;
    let stroke = Stroke::new((r * 0.405).max(1.4), ink);
    let mut pts = vec![a];
    if n <= l {
        pts.push(a + (b - a) * n / l);
    } else {
        pts.push(b);
        pts.push(b + (d - b) * (n - l) / b.distance(d));
    }
    paint.circle_filled(a, stroke.width * 0.5, ink);
    paint.circle_filled(*pts.last().unwrap(), stroke.width * 0.5, ink);
    paint.add(Shape::line(pts, stroke));
}

pub(in crate::w) fn switch(ui: &Ui, p: &Pal, r: Rect, resp: &Response, on: bool) {
    if !ui.is_rect_visible(r) {
        return;
    }
    let painter = ui.painter();
    let t = travel(ui, resp.id.with("displacement"), f32::from(on), 30., 0.72);
    let mix = t.clamp(0., 1.);
    let optic = Optical::read(ui, resp, r);
    let pressed = optic.motion[1];
    let rail = r.shrink2(vec2(0., 0.5));
    painter.add(Face::Switch(mix).shape(painter, p, rail, rail.height() / 2., optic));
    let motion = (t - mix).abs() * 10.;
    let c = pos2(r.left() + 11.5 + (r.width() - 23.) * t, r.center().y);
    let size = 17.4 + 1.1 * optic.flow[2] - pressed * 1.35;
    let cap = Rect::from_center_size(c, vec2(size + motion, size));
    painter.add(Face::Thumb.shape(
        painter,
        p,
        cap,
        cap.height() * 0.5,
        Optical::read(ui, resp, cap),
    ));
    tick(painter, c, 4.35, p.text, ((t - 0.35) / 0.67).clamp(0., 1.));
    if mix < 0.8 {
        painter.circle_stroke(
            c,
            2.44,
            Stroke::new(1.35, p.text.gamma_multiply(1. - mix / 0.8)),
        );
    }
    focus(ui, p, resp, r.expand2(vec2(0., 5.)));
}

pub(in crate::w) fn checkbox(ui: &Ui, p: &Pal, r: Rect, resp: &Response, on: bool) {
    if !ui.is_rect_visible(r) {
        return;
    }
    let t = travel(ui, resp.id.with("tick"), f32::from(on), 33., 0.79);
    let optic = Optical::read(ui, resp, r);
    let radius = 9.35 + 0.57 * optic.flow[2] - 0.64 * optic.motion[1] + (t - 1.).max(0.) * 4.;
    let ring = Rect::from_center_size(r.center(), Vec2::splat(radius * 2.));
    ui.painter()
        .add(Face::Check(t.clamp(0., 1.)).shape(ui.painter(), p, ring, radius, optic));
    tick(
        ui.painter(),
        ring.center(),
        5. * t.clamp(0.85, 1.05),
        p.text,
        t,
    );
    focus(ui, p, resp, r.expand(4.));
}

/// The same damped response drives the paper pocket, selection and hover.
pub(crate) fn glass_progress(ui: &Ui, id: Id, on: bool) -> f32 {
    travel(ui, id, f32::from(on), 33., 0.84).clamp(0., 1.)
}

/// One visual affordance inside the card's original click target. Keep the
/// image visible around the lens and give it a fine contrasting silhouette.
pub(crate) fn glass_card_mark(
    ui: &Ui,
    p: &Pal,
    resp: &Response,
    slot: Rect,
    picked: f32,
    visibility: f32,
) {
    if visibility < 0.005 || !ui.is_rect_visible(slot) {
        return;
    }
    let mut paint = ui.painter_at(slot);
    paint.multiply_opacity(visibility);
    let optic = Optical::read(ui, resp, slot);
    let radius = 8.6 + 1.65 * visibility + 0.4 * optic.flow[2] - 0.65 * optic.motion[1];
    let lens = Rect::from_center_size(slot.center(), Vec2::splat(radius * 2.));
    paint.add(Face::Check(picked).shape(&paint, p, lens, radius, optic));
    paint.circle_stroke(
        lens.center(),
        radius + 0.25,
        Stroke::new(1.15, p.text.gamma_multiply(0.82)),
    );
    tick(&paint, lens.center(), 5.65, p.text, picked);
}

/// Used for the settings list and the editor's vertical tool strip. Inactive
/// rows stay quiet. A selected item retains the lens when its neighbour lifts.
pub(crate) fn glass_nav(
    ui: &Ui,
    p: &Pal,
    r: Rect,
    resp: &Response,
    selected: bool,
) -> (Pos2, Color32) {
    if !ui.is_rect_visible(r) {
        return (r.center(), p.muted);
    }
    let sel = travel(
        ui,
        resp.id.with("nav-choice"),
        f32::from(selected),
        29.,
        0.86,
    );
    let v = Optical::read(ui, resp, r);
    let emphasis = (sel + v.motion[0] * 0.55).clamp(0., 1.);
    let hover = v.flow[2];
    let ink = lerp(p.muted, p.text, emphasis);
    let tall = r.height() > 46.;
    let panel = r.shrink2(vec2(0.8, 1.1) + Vec2::splat(v.motion[1] * 1.3));
    if emphasis > 0.003 {
        let mut painter = ui.painter().clone();
        painter.multiply_opacity(emphasis);
        painter.add(Face::Choice(sel.clamp(0., 1.)).shape(
            &painter,
            p,
            panel,
            if tall { 17. } else { panel.height() * 0.5 },
            v,
        ));
    }
    focus(ui, p, resp, panel);
    (
        panel.center()
            + vec2(
                if tall { 0. } else { hover * 1.2 },
                0.74 * v.motion[1] - 0.67 * hover,
            ),
        ink,
    )
}
