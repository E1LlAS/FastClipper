//! Liquid Glass — one window-space image, one optical program. The main
//! workspace has a quiet exposure; only controls have a refracting edge.
use super::*;
use egui::{Pos2, Shape, TextureId};
mod controls;
mod gpu;
pub(crate) use controls::{glass_card_mark, glass_nav, glass_progress};
pub(super) use controls::{action, checkbox, focus, segments, switch};
mod motion;
mod native;
#[cfg(test)]
mod tests;
mod wall;

pub(crate) use gpu::shutdown_glass;
use motion::Optical;
pub(super) use motion::button_rect;
pub(super) use native::configure;
pub(crate) use native::paint_overlay_surfaces;
pub(crate) use native::{GlassCombo, GlassUi, number, range_slider};
pub(super) use wall::preview;
pub(crate) use wall::{Wall, wall_picker};
pub(super) fn palette(dark: bool) -> Pal {
    let neutral = |night, day| Color32::from_gray(if dark { night } else { day });
    let accent = neutral(66, 196);
    let text = neutral(255, 10);
    Pal {
        dark,
        glass: true,
        glass_wall: Wall::DefaultWall,
        glass_tint: None,
        glass_motion: GlassMotion::default(),
        bg: neutral(18, 236),
        side: neutral(24, 240),
        card: neutral(31, 248),
        field: neutral(16, 230),
        soft: neutral(48, 221),
        soft_hover: neutral(71, 201),
        border: neutral(70, 199),
        text,
        muted: neutral(225, 45),
        accent,
        accent_hover: neutral(83, 174),
        on_accent: text,
        sel: neutral(73, 185),
        stripe: neutral(38, 241),
        danger: if dark { hex(0xffb5ba) } else { hex(0x85192b) },
        danger_soft: if dark { hex(0x432328) } else { hex(0xfde5e7) },
        ok: if dark { hex(0x89e2be) } else { hex(0x0d6141) },
        live: if dark { hex(0xff9fa9) } else { hex(0xa0263e) },
        idle: neutral(171, 96),
        logo: accent,
        logo_eyes: text,
        helper: crate::logo::HelperStyle { body: accent, eyes: text },
        scenes: Default::default(),
        festive: false,
    }
}

pub(super) fn style(v: &mut egui::Visuals, p: &Pal) {
    // egui dims the whole disabled subtree. Keep explanatory actions legible
    // above the brightest allowed patch of wallpaper.
    v.disabled_alpha = 0.68;
    v.window_corner_radius = CornerRadius::same(18);
    v.window_stroke = Stroke::NONE;
    v.window_shadow = egui::epaint::Shadow {
        offset: [0, 7],
        blur: 24,
        spread: 0,
        color: Color32::from_black_alpha(if p.dark { 68 } else { 32 }),
    };
    v.popup_shadow = egui::epaint::Shadow {
        offset: [0, 5],
        blur: 17,
        spread: 0,
        color: Color32::from_black_alpha(if p.dark { 63 } else { 35 }),
    };
    v.selection.bg_fill = lerp(p.card, p.text, 0.22);
    v.selection.stroke = Stroke::new(1.3, p.text);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = CornerRadius::same(11);
        w.bg_stroke = Stroke::NONE;
        w.expansion = 0.;
    }
    v.widgets.noninteractive.bg_stroke = Stroke::new(1., p.text.gamma_multiply(0.10));
    v.widgets.open.bg_fill = p.sel;
    v.widgets.open.weak_bg_fill = p.sel;
}

pub(super) fn room_bounds(dark: bool) -> [Color32; 2] {
    if dark {
        [Color32::BLACK, Color32::from_gray(92)]
    } else {
        [Color32::from_gray(163), Color32::WHITE]
    }
}

#[derive(Clone, Copy)]
struct Room {
    texture: TextureId,
    origin: Pos2,
    extent: Vec2,
    pixels: Vec2,
}
impl Room {
    fn uv(self, at: Pos2) -> Pos2 {
        let q = (at - self.origin) / self.extent;
        pos2(q.x, q.y)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum GlassMotion {
    Shift,
    #[default]
    Lens,
    Inertia,
}

impl GlassMotion {
    const KEYS: [&str; 3] = ["shift", "lens", "inertia"];

    pub(super) fn from_key(key: &str) -> Self {
        match key {
            "shift" => Self::Shift,
            "inertia" => Self::Inertia,
            _ => Self::Lens,
        }
    }
}

pub(crate) fn glass_motion_picker(ui: &mut Ui, p: &Pal, key: &mut String) -> bool {
    let mut index = GlassMotion::from_key(key) as usize;
    let labels = [crate::t("Сдвиг"), crate::t("Линза + инерция"), crate::t("Инерция")];
    ui.horizontal_wrapped(|ui| {
        form_label(ui, p, "Движение стекла", 140., false);
        if seg_fit(ui, p, "glass-motion", &labels, &mut index) {
            *key = GlassMotion::KEYS[index].into();
            return true;
        }
        false
    }).inner
}

pub(super) fn active(p: &Pal) -> bool {
    p.glass
}

#[derive(Clone, Copy)]
pub(super) enum Face {
    Wall,
    Surface(f32),
    Notice,
    Field(f32),
    Button,
    Primary,
    Choice(f32),
    Switch(f32),
    Check(f32),
    Thumb,
    Mascot,
    Disabled,
}

impl Face {
    fn shape(
        self,
        painter: &egui::Painter,
        p: &Pal,
        rect: Rect,
        radius: f32,
        optics: Optical,
    ) -> Shape {
        self.in_room(painter, p, rect, radius, optics, None)
    }

    fn in_room(
        self,
        painter: &egui::Painter,
        p: &Pal,
        rect: Rect,
        radius: f32,
        mut optics: Optical,
        preview: Option<Room>,
    ) -> Shape {
        if !active(p) {
            let fill = match self {
                Self::Wall => p.bg,
                Self::Surface(_) | Self::Notice => p.card,
                Self::Field(_) => p.field,
                Self::Switch(t) => lerp(p.soft, p.sel, t),
                Self::Check(t) => lerp(p.soft, p.sel, t),
                Self::Mascot => p.logo,
                Self::Thumb => lerp(p.card, p.text, 0.34),
                Self::Primary => p.accent,
                Self::Choice(t) => lerp(p.soft, p.sel, t),
                Self::Disabled => p.stripe,
                Self::Button => p.soft,
            };
            return Shape::rect_filled(rect, radius.round() as u8, fill);
        }
        let room = preview.unwrap_or_else(|| Room::new(painter.ctx(), p));
        let (low, high) = p.glass_wall.tones(p.dark);
        let sphere = if (rect.width() - rect.height()).abs() < 2. {
            5
        } else {
            2
        };
        // kind, contrast inside the control, contact shadow, opacity.
        let (kind, contrast, shadow, alpha) = match self {
            Self::Wall => (-1, 0., 0., 1.),
            Self::Surface(strength) => (-2, strength, 0., 1.),
            Self::Notice => (9, 0., if p.dark { 0.38 } else { 0.24 }, 1.),
            Self::Field(t) => (0, t * 0.05, 0., 0.88),
            Self::Button => (sphere, 0., if p.dark {0.26} else {0.12}, 1.),
            Self::Primary => (sphere, 0.95, if p.dark {0.29} else {0.14}, 1.),
            Self::Choice(t) => (7, t, 0., 1.),
            Self::Switch(t) => (4, 0.158 * t, 0.09, 1.),
            Self::Check(t) => (5, 0.024 + 0.19 * t, 0.08, 1.),
            Self::Thumb => (6, 0.22, if p.dark {0.27} else {0.17}, 1.),
            Self::Mascot => (8, 0., 0.22, 1.),
            Self::Disabled => (0, 0., 0., 0.38),
        };
        // Pack a per-draw mode into the spare component. Switching it
        // does not invalidate the wallpaper, GL program or contact springs.
        optics.flow[3] = p.glass_motion as u8 as f32;
        optics.motion[3] = match self {
            Self::Primary => 0.24,
            Self::Choice(t) => t * 0.44,
            _ => 0.,
        };
        let grade = [low, f32::from(!p.dark), alpha * painter.opacity(), high];
        let fallback = match self {
            Self::Wall => p.bg,
            Self::Surface(_) | Self::Notice => p.card,
            Self::Field(_) => p.field,
            Self::Mascot => p.logo,
            Self::Primary | Self::Choice(1.) => p.sel,
            Self::Thumb => lerp(p.card, p.text, 0.34),
            _ => p.soft,
        };
        gpu::Pass {
            room,
            rect,
            radius: radius.min(rect.width().min(rect.height()) * 0.5),
            optics,
            kind,
            grade,
            tint: p.glass_tint.map_or([0.; 4], |t| t.to_array().map(|v| v as f32 / 255.)),
            selected: contrast,
            shadow,
        }
        .shape(fallback)
    }
    fn control(self, ui: &Ui, p: &Pal, r: Rect, resp: Option<&Response>) -> Shape {
        let optics = resp.map_or_else(Optical::default, |x| Optical::read(ui, x, r));
        let radius = match self {
            Self::Check(_) => r.height() * 0.5,
            Self::Field(_) => 10.,
            Self::Choice(_) if r.height() > 40. => 12.,
            _ => r.height() * 0.5,
        };
        self.shape(ui.painter(), p, r, radius, optics)
    }
}
fn visible(painter: &egui::Painter, r: Rect) -> bool {
    r.is_finite() && r.width().min(r.height()) >= 4. && r.intersects(painter.clip_rect())
}
/// Fastik shares the active wallpaper and its crop with the nearby controls.
/// His silhouette, poses, eyes and props are still drawn by the mascot.
pub(crate) fn paint_glass_mascot(
    painter: &egui::Painter, p: &Pal, rect: Rect, radius: f32,
) -> bool {
    if !active(p) { return false; }
    if rect.is_positive() && rect.is_finite() && rect.intersects(painter.clip_rect()) {
        painter.add(Face::Mascot.shape(painter,p,rect,radius,Optical::default()));
    }
    true
}

pub(super) fn paint_sample_mascot(
    painter: &egui::Painter, p: &Pal, rect: Rect, radius: f32, area: Rect,
) -> bool {
    if !active(p) { return false; }
    let room = Room::cover(area, &p.glass_wall.small(painter.ctx(), p.dark));
    painter.add(Face::Mascot.in_room(painter, p, rect, radius, Optical::default(), Some(room)));
    true
}

pub(crate) fn paint_glass_backdrop(painter: &egui::Painter, r: Rect, p: &Pal) {
    if active(p) && visible(painter, r) {
        painter.add(Face::Wall.shape(painter, p, r, 0., Optical::default()));
    }
}
pub(crate) fn paint_main_surface(painter: &egui::Painter, r: Rect, p: &Pal, radius: u8) {
    if !visible(painter, r) {
        return;
    }
    if active(p) {
        painter.add(Face::Surface(0.42).shape(painter, p, r, radius as f32, Optical::default()));
    } else {
        painter.rect_filled(r, radius, p.card);
        if !p.glass {
            painter.rect_stroke(r, radius, Stroke::new(1., p.border), StrokeKind::Inside);
        }
    }
}
pub(crate) fn paint_control_surface(painter: &egui::Painter, r: Rect, p: &Pal, radius: u8) {
    if !active(p) {
        paint_main_surface(painter, r, p, radius);
        return;
    }
    if visible(painter, r) {
        painter.add(Face::Surface(0.14).shape(painter, p, r, radius as f32, Optical::default()));
    }
}

/// The selected time interval belongs to the canvas. Restrict its optics to
/// visible pixels even with an hours-long source at frame-level zoom.
pub(crate) fn glass_interval(painter:&egui::Painter, p:&Pal, rail:Rect, kept:Rect) {
    if !visible(painter,rail) { return; }
    painter.add(Face::Field(0.).shape(painter,p,rail,6.,Optical::default()));
    let cut=rail.intersect(kept);
    if cut.width() <= 0.5 || !cut.is_positive() { return; }
    let radius = (cut.height().min(cut.width()) * 0.5).min(5.);
    if cut.width() > 5. {
        painter.add(Face::Choice(1.).shape(painter,p,cut,radius,Optical::default()));
    }
    // The glass texture alone can be almost the same as the rail on a
    // flat patch of wallpaper. Keep the end handles and markers on top.
    let fill = p.text.gamma_multiply(if p.dark { 0.37 } else { 0.32 });
    let line = p.text.gamma_multiply(0.82);
    painter.rect(cut, radius, fill, Stroke::new(cut.width().min(1.25), line), StrokeKind::Inside);
}

/// Shared small glass plate for media segments and folder flaps. Clip
/// before allocating callbacks: long timelines may have thousands of marks.
pub(crate) fn glass_piece(
    paint: &egui::Painter, p: &Pal, area: Rect, radius: f32, emphasis: f32, tint: Option<Color32>,
) {
    let r = area.intersect(paint.clip_rect());
    if !r.is_positive() || !r.is_finite() { return; }
    let level = emphasis.clamp(0., 1.);
    let radius = radius.min(r.width().min(r.height()) * 0.5);
    if r.width() > 5. && r.height() > 5. {
        paint.add(Face::Choice(level).shape(paint, p, r, radius, Optical::default()));
    } else {
        paint.rect_filled(r, radius, p.text.gamma_multiply(0.17 + 0.18 * level));
    }
    if let Some(color) = tint {
        let color = if p.dark {color} else {lerp(color, p.text, 0.18)};
        paint.rect_filled(r, radius, color.gamma_multiply(0.13 + 0.10 * level));
    }
}

/// Keep the pan hit area fixed at the full control height. The thin rail
/// and its grabber share the editor's optics and the playhead stays on top.
pub(crate) fn glass_pan(ui: &Ui, p: &Pal, pan: &Response, rail: Rect, thumb: Option<Rect>) {
    if !ui.is_rect_visible(rail) { return; }
    let paint = ui.painter();
    paint.add(Face::Field(0.).shape(paint, p, rail, 5., Optical::default()));
    let Some(hit) = thumb else {return};
    let optics = Optical::read(ui, pan, hit);
    let touch = (optics.motion[0] + optics.motion[1]).clamp(0., 1.);
    let r = hit.expand2(vec2(0., 0.75 * touch));
    paint.add(Face::Choice(0.74 + 0.26 * touch).shape(paint, p, r, 7., optics));
    let ink = p.text.gamma_multiply(0.66 + 0.24 * touch);
    for dx in [-1.6, 1.6] {
        let c = r.center() + vec2(dx, 0.);
        paint.line_segment([c - vec2(0., 2.6), c + vec2(0., 2.6)], Stroke::new(1.2, ink));
    }
}

pub(crate) fn glass_group<R>(
    ui: &mut Ui,
    p: &Pal,
    frame: egui::Frame,
    contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    framed(ui, p, frame, Face::Surface(0.28), contents)
}

pub(super) fn notification<R>(
    ui: &mut Ui,
    p: &Pal,
    frame: egui::Frame,
    contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    framed(ui, p, frame, Face::Notice, contents)
}

fn framed<R>(
    ui: &mut Ui,
    p: &Pal,
    frame: egui::Frame,
    face: Face,
    contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    if !active(p) {
        return frame.show(ui, contents);
    }
    let slot = ui.painter().add(Shape::Noop);
    let border = Stroke::new(frame.stroke.width, Color32::TRANSPARENT);
    // Keep the frame geometry for layout and input. Only the optical pass
    // should own the shadow, rim and fill of a floating notification.
    let mut glass_frame = frame.fill(Color32::TRANSPARENT).stroke(border);
    if matches!(face, Face::Notice) {
        glass_frame = glass_frame.shadow(egui::Shadow::NONE);
    }
    let out = glass_frame.show(ui, contents);
    let rect = out.response.rect;
    if visible(ui.painter(), rect) {
        ui.painter().set(
            slot,
            face.shape(
                ui.painter(),
                p,
                rect,
                frame.corner_radius.nw as f32,
                if matches!(face, Face::Notice) {
                    Optical::read(ui, &out.response, rect)
                } else {
                    Optical::default()
                },
            ),
        );
    }
    out
}

/// Keep the optically active area fixed around a scrolling edit, including
/// its margins. The focus id and caret remain those of the native TextEdit.
pub(crate) fn input_group(
    ui: &mut Ui,
    p: &Pal,
    frame: egui::Frame,
    contents: impl FnOnce(&mut Ui) -> Response,
) -> Response {
    let slot = active(p).then(|| ui.painter().add(Shape::Noop));
    let border = Stroke::new(frame.stroke.width, Color32::TRANSPARENT);
    let frame = if slot.is_some() { frame.fill(Color32::TRANSPARENT) } else { frame };
    let out = frame.stroke(border).show(ui, contents);
    if let Some(slot) = slot {
        let mut surface = out.inner.clone();
        surface.rect = out.response.rect;
        behind_input(ui, p, &surface, slot);
    }
    super::field_edge(ui, p, &out.inner, out.response.rect);
    out.inner
}

pub(super) fn behind_input(ui: &Ui, p: &Pal, resp: &Response, slot: egui::layers::ShapeIdx) {
    let r = resp.rect;
    if !visible(ui.painter(), r) {
        return;
    }
    let on = motion::travel(
        ui,
        resp.id.with("caret-line"),
        f32::from(resp.has_focus()),
        29.,
        0.92,
    )
    .clamp(0., 1.);
    let surface = if resp.enabled() {
        Face::Field(on)
    } else {
        Face::Disabled
    };
    ui.painter()
        .set(slot, surface.control(ui, p, r, Some(resp)));
    if on > 0.005 {
        let start = pos2(r.left() + 11., r.bottom() - 2.);
        let width = (r.width() - 22.).max(0.) * on;
        ui.painter().line_segment(
            [start, start + vec2(width, 0.)],
            Stroke::new(1.4, p.text.gamma_multiply(0.7 * on)),
        );
    }
}
pub(crate) fn section_frame(p: &Pal) -> egui::Frame {
    let frame = card(p);
    if active(p) {
        frame
            .fill(p.text.gamma_multiply(0.034))
            .stroke(Stroke::new(frame.stroke.width, Color32::TRANSPARENT))
    } else {
        frame
    }
}

pub(super) fn paint(ui: &Ui, p: &Pal, r: Rect, face: Face, resp: Option<&Response>) -> bool {
    if !p.glass || !r.is_finite() || r.width().min(r.height()) < 6. {
        return false;
    }
    if ui.is_rect_visible(r) {
        ui.painter().add(face.control(ui, p, r, resp));
    }
    true
}
fn selected_mark(surface: &egui::Painter, p: &Pal, bounds: Rect) {
    let mark = Rect::from_center_size(
        pos2(bounds.center().x, bounds.bottom() - 2.),
        vec2((bounds.width() * 0.32).min(26.), 2.),
    );
    surface.rect_filled(mark, 1., p.text);
}

pub(crate) fn choice_face(ui: &Ui, p: &Pal, resp: &Response, r: Rect, on: bool) -> Color32 {
    if p.glass {
        let t =
            motion::travel(ui, resp.id.with("picked-mode"), f32::from(on), 28., 0.87).clamp(0., 1.);
        let optic = Optical::read(ui, resp, r);
        let hit = r.shrink(1.1 * optic.motion[1]);
        ui.painter()
            .add(Face::Choice(t).shape(ui.painter(), p, hit, 14., optic));
        if on { selected_mark(ui.painter(), p, hit); }
        focus(ui, p, resp, hit);
        p.text
    } else {
        let h = ui
            .ctx()
            .animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.12);
        let s = ui.ctx().animate_bool_with_time(resp.id.with("s"), on, 0.13);
        let base = lerp(p.soft, p.soft_hover, h);
        let fill = lerp(base, p.accent, s);
        let ink = lerp(p.text, p.on_accent, s);
        ui.painter().rect_filled(r, 9, fill);
        super::inset(ui, p, r, 9, super::press_depth(ui, resp));
        if resp.has_focus() && !resp.hovered() {
            ui.painter()
                .rect_stroke(r.shrink(2.), 9, Stroke::new(1.5, ink), StrokeKind::Inside);
        }
        ink
    }
}
pub(crate) fn light_action(ui: &Ui, p: &Pal, resp: &Response, radius: f32) -> bool {
    if !p.glass {
        return false;
    }
    if !ui.is_rect_visible(resp.rect) {
        return true;
    }
    let r = button_rect(ui, p, resp, resp.rect);
    let face = if resp.enabled() {
        Face::Button
    } else {
        Face::Disabled
    };
    ui.painter()
        .add(face.shape(ui.painter(), p, r, radius, Optical::read(ui, resp, r)));
    focus(ui, p, resp, r);
    true
}
