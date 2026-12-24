//! An app-owned optical layer for FastClipper. The exact same immutable
//! texture is first drawn as the window background and then sampled through
//! the controls. It contains no desktop, decoded frames, thumbnails, text,
//! widgets or user data. No framebuffer copy, render callback or idle animation.
use super::*;
mod native;
mod material;
mod contact;
use contact::Pulse;
use material::*;
pub(crate) use native::{GlassCombo, GlassUi, number};
pub(super) use native::configure;
use egui::{Pos2, Shape, TextureHandle, TextureId, epaint::{Mesh, Vertex}};

pub(super) fn palette(dark: bool) -> Pal {
    let (bg,side,card,field,soft,hover,border,text,muted,accent,accent_hover,ink,sel,danger,danger_soft,ok,live,idle,stripe) = if dark {
        (0x151515,0x191919,0x222222,0x181818,0x414141,0x525252,0x595959,0xf5f5f5,0xc0c0c0,
            0x515151,0x606060,0xffffff,0x535353,0xffa4aa,0x472b30,0x85e2ba,0xff8a94,0x9a9a9a,0x292929)
    } else {
        (0xe5e5e5,0xe3e3e3,0xfafafa,0xdedede,0xe3e3e3,0xd6d6d6,0xbcbcbc,0x161616,0x515151,
            0xb3b3b3,0xa5a5a5,0x141414,0xbdbdbd,0xa02c40,0xffe6ec,0x167448,0xb23143,0x757575,0xeaeaea)
    };
    Pal {
        glass: true, glass_opaque: false, dark, bg: hex(bg), side: hex(side), card: hex(card), field: hex(field),
        soft: hex(soft), soft_hover: hex(hover), border: hex(border), text: hex(text), muted: hex(muted),
        accent: hex(accent), accent_hover: hex(accent_hover), on_accent: hex(ink), sel: hex(sel),
        danger: hex(danger), danger_soft: hex(danger_soft), ok: hex(ok), live: hex(live), idle: hex(idle),
        stripe: hex(stripe), logo: hex(accent), logo_eyes: Color32::WHITE, helper: crate::logo::HelperStyle::new("", 0),
        scenes: Default::default(), festive: false,
    }
}

const SIZE: [usize; 2] = [576, 384];

/// Conservative per-channel range of every colour in the room texture.
pub(super) fn room_bounds(dark: bool) -> [Color32; 2] {
    if dark {
        [Color32::from_gray(12), Color32::from_gray(33)]
    } else {
        [Color32::from_gray(206), Color32::from_gray(251)]
    }
}

#[derive(Clone, Copy)]
struct Room {
    texture: TextureId,
    origin: Pos2,
    extent: Vec2,
}

impl Room {
    fn new(ctx: &egui::Context, dark: bool) -> Self {
        let key = Id::unique(("fc_glass_studio_v5", dark));
        let cached = ctx.data(|d| d.get_temp::<TextureHandle>(key));
        let texture = if let Some(handle) = cached {
            handle.id()
        } else {
            // Loading a texture while holding egui memory would deadlock.
            let handle = ctx.load_texture("fc-glass", room_image(dark), egui::TextureOptions::LINEAR);
            let id = handle.id();
            ctx.data_mut(|d| d.insert_temp(key, handle));
            id
        };
        Self { texture, origin: ctx.viewport_rect().min, extent: ctx.viewport_rect().size().max(Vec2::splat(1.)) }
    }

    fn uv(self, at: Pos2) -> Pos2 {
        let delta = at - self.origin;
        pos2(delta.x / self.extent.x, delta.y / self.extent.y)
    }
}

pub(super) fn active(p: &Pal) -> bool { p.glass && !p.glass_opaque }

pub(crate) fn paint_glass_backdrop(painter: &egui::Painter, rect: Rect, p: &Pal) {
    if !active(p) || !rect.is_finite() || !rect.is_positive() { return; }
    let room = Room::new(painter.ctx(), p.dark);
    painter.image(room.texture, rect, Rect::from_min_max(room.uv(rect.min), room.uv(rect.max)), Color32::WHITE);
}

pub(crate) fn paint_main_surface(painter: &egui::Painter, rect: Rect, p: &Pal, radius: u8) {
    if active(p) {
        pane(painter,p,rect,radius,0.19);
    } else {
        painter.rect_filled(rect, radius, p.card);
        if !p.glass {
            painter.rect_stroke(rect, radius, Stroke::new(1.0, p.border), StrokeKind::Inside);
        }
    }
}

pub(crate) fn paint_control_surface(painter: &egui::Painter, rect: Rect, p: &Pal, radius: u8) {
    if active(p) {pane(painter,p,rect,radius,0.53);} else { paint_main_surface(painter, rect, p, radius); }
}

/// One layout pass, even when the height of the group is only known after
/// the contents have been drawn. The reserved slot stays behind its children.
pub(crate) fn glass_group<R>(ui:&mut Ui,p:&Pal,frame:egui::Frame,contents:impl FnOnce(&mut Ui)->R)->egui::InnerResponse<R>{
    if !active(p){return frame.show(ui,contents);}
    let slot=ui.painter().add(Shape::Noop);
    let border=Stroke::new(frame.stroke.width,Color32::TRANSPARENT);
    let out=frame.fill(Color32::TRANSPARENT).stroke(border).show(ui,contents);
    let rect=out.response.rect;
    if rect.is_finite() && rect.width().min(rect.height())>=9. && ui.is_rect_visible(rect) {
        let lens=Lens{tint:0.23,..Lens::soft(rect,p,frame.corner_radius.nw as f32)};
        ui.painter().set(slot,face_shapes(ui.painter(),p,lens,Light::default()));
    }
    out
}

pub(super) fn behind_input(ui:&Ui,p:&Pal,resp:&Response,slot:egui::layers::ShapeIdx) {
    if !ui.is_rect_visible(resp.rect){return;}
    let rect=resp.rect;
    let focus=glide(ui,resp.id.with("focus"),f32::from(resp.has_focus()),0.13);
    let lens=Lens{rect,radius:12.,fill:p.field,ink:p.text,tint:0.34+0.38*focus};
    let mut light=Light::for_response(ui,resp);
    light.wave=None;
    ui.painter().set(slot,face_shapes(ui.painter(),p,lens,light));
    if focus>0. {
        ui.painter().rect_stroke(rect,12,Stroke::new(1.3,p.text.gamma_multiply(focus*0.65)),StrokeKind::Inside);
    }
}

fn pane(painter:&egui::Painter,p:&Pal,rect:Rect,radius:u8,strength:f32) {
    if !rect.is_finite() || rect.width().min(rect.height())<9. || !rect.intersects(painter.clip_rect()){return;}
    let lens=Lens{tint:strength,..Lens::soft(rect,p,radius as f32)};
    painter.add(face_shapes(painter,p,lens,Light::default()));
}

pub(crate) fn section_frame(p: &Pal) -> egui::Frame {
    let f = card(p);
    if p.glass {
        // Preserve the stroke's one-point allocation but remove its visible line.
        f.fill(if active(p) { p.card.gamma_multiply(0.18) } else { p.card }).stroke(Stroke::new(1., p.text.gamma_multiply(0.08)))
    } else { f }
}

#[derive(Clone, Copy)]
pub(super) struct Lens {
    pub rect: Rect,
    pub fill: Color32,
    pub ink: Color32,
    pub radius: f32,
    pub tint: f32,
}

impl Lens {
    pub(super) fn soft(rect: Rect, p: &Pal, radius: f32) -> Self {
        Self { rect, fill: p.soft, ink: p.text, radius, tint: 0.44 }
    }

    // Clear buttons transmit the parent surface, including its exact gradient.
    // Keep small indicators and semantic status controls filled.
    fn clear_center(self) -> bool {
        self.fill==Color32::TRANSPARENT ||
            (self.rect.height() >= 24. && self.fill.r() == self.fill.g() && self.fill.g() == self.fill.b())
    }

    fn compact(self) -> bool {
        self.rect.width() <= 46. || self.rect.height() < 24.
    }

    fn depth(self) -> f32 {
        let max=if self.compact() {2.35} else if self.rect.height()<=36. {4.7} else {6.6};
        (self.radius * 0.79).min(max).min(self.rect.width().min(self.rect.height()) * 0.32)
    }

    // The alpha on the clear side of the bevel is constrained by the ink.
    // The entire theme is bounded by these per-channel extrema. This includes
    // custom accents close to WCAG's crossover, not only the eight presets.
    fn face_alpha(self, dark: bool) -> f32 {
        let bounds = room_bounds(dark);
        let valid = |a| bounds.iter().all(|bg| contrast_ratio(self.ink, lerp(*bg, self.fill, a)) >= 4.65);
        if valid(self.tint) { return self.tint; }
        let (mut lo, mut hi) = (self.tint, 1.);
        for _ in 0..5 {
            let mid = (lo + hi) * 0.5;
            if valid(mid) { hi = mid; } else { lo = mid; }
        }
        hi
    }
}

#[derive(Clone, Copy, Default)]
struct Light {
    pointer: Option<Pos2>,
    pressure: f32,
    amount: f32,
    motion: Option<Motion>,
    wave: Option<Pulse>,
}

/// A finite burst driven by an actual pointer displacement. Redraws (including
/// egui's extra layout passes) never prolong a parked or keyboard-only glint.
#[derive(Clone, Copy)]
struct Motion {
    at: f64,
    direction: Vec2,
    strength: f32,
}

impl Motion {
    const DECAY: f64 = 0.115;

    fn sample(delta: Vec2, dt: f32, at: f64) -> Option<Self> {
        let distance = delta.length();
        if !distance.is_finite() || distance < 0.8 { return None; }
        let speed = distance / dt.clamp(1. / 240., 1. / 30.);
        let gain = ((speed - 35.) / 470.).clamp(0., 1.);
        if gain == 0. { return None; }
        Some(Self { at, direction: delta / distance, strength: gain * gain * (3. - 2. * gain) })
    }

    fn at_time(self, at: f64) -> Option<Self> {
        let t = ((at - self.at) / Self::DECAY).clamp(0., 1.) as f32;
        let remaining = (1. - t*t*(3.-2.*t)) * self.strength;
        (remaining > 0.025).then_some(Self { strength: remaining, ..self })
    }
}

impl Light {
    fn for_response(ui: &Ui, resp: &Response) -> Self {
        Self::for_key(ui,resp,resp.id)
    }

    fn for_key(ui:&Ui, resp:&Response, key:Id)->Self {
        let allowed = ui_icons::Skin::load(ui.ctx()).hover(ui, true) && resp.enabled();
        let id = key.with("neutral_lens");
        let wave=Pulse::read(ui,resp,id,allowed);
        if !allowed {
            return Self::default();
        }
        let hovering = resp.hovered();
        let motion_key = id.with("motion");
        if !hovering {
            ui.ctx().data_mut(|d| d.remove::<Motion>(motion_key));
        }
        let amount = ui.ctx().animate_bool_with_time(id, hovering, 0.12);
        if amount <= 0. && wave.is_none() {
            return Self::default();
        }
        let remembered = id.with("pos");
        let pointer = if let Some(pos) = resp.hover_pos().filter(|_| hovering) {
            ui.ctx().data_mut(|d| d.insert_temp(remembered, pos));
            Some(pos)
        } else {
            ui.ctx().data(|d| d.get_temp::<Pos2>(remembered))
        };
        let motion = if hovering && pointer.is_some() {
            let (now, dt, delta) = ui.input(|i| (
                i.time, i.stable_dt,
                if i.pointer.has_pointer() && i.events.iter().any(|e| matches!(e, egui::Event::PointerMoved(_))) {
                    i.pointer.delta()
                } else { Vec2::ZERO },
            ));
            let motion = ui.ctx().data_mut(|data| {
                let remembered = data.get_temp::<Motion>(motion_key);
                if let Some(moved) = Motion::sample(delta, dt, now) {
                    // The pointer travels along the edge; small reversals
                    // naturally blend instead of swapping colours abruptly.
                    let direction = remembered.filter(|m| now - m.at < Motion::DECAY)
                        .map_or(moved.direction, |m| (m.direction * 0.27 + moved.direction * 0.73).normalized());
                    let next = Motion { direction, ..moved };
                    if !remembered.is_some_and(|m| m.at == now) {
                        data.insert_temp(motion_key, next);
                        return Some(next);
                    }
                }
                let active = remembered.and_then(|m| m.at_time(now));
                if active.is_none() { data.remove::<Motion>(motion_key); }
                active
            });
            if motion.is_some() { ui.ctx().request_repaint(); }
            motion
        } else { None };
        Self { pointer, pressure: super::press_depth(ui,resp), amount, motion, wave }
    }
}

// Rounded-rect SDF iso-contours. A few literal samples along each flat edge
// are enough: interpolation of UV (not CPU-side RGB) preserves fine details.
const QUARTER: [(f32, f32); 7] = [
    (0., -1.), (0.258819, -0.965926), (0.5, -0.8660254), (0.70710677, -0.70710677),
    (0.8660254, -0.5), (0.965926, -0.258819), (1., 0.),
];
const EDGE: usize = 3;
const SIDE: usize = QUARTER.len() + EDGE;
const STEPS: usize = 4 * SIDE;

fn contour(rect: Rect, r: f32) -> [(Pos2, Vec2); STEPS] {
    let centers = [pos2(rect.right()-r, rect.top()+r), pos2(rect.right()-r, rect.bottom()-r),
                   pos2(rect.left()+r, rect.bottom()-r), pos2(rect.left()+r, rect.top()+r)];
    std::array::from_fn(|i| {
        let (s, k) = (i / SIDE, i % SIDE);
        let (x, y) = QUARTER[k.min(QUARTER.len()-1)];
        let n = match s { 0 => vec2(x,y), 1 => vec2(-y,x), 2 => vec2(-x,-y), _ => vec2(y,-x) };
        let t = (k + 1).saturating_sub(QUARTER.len()) as f32 / (EDGE + 1) as f32;
        let c = centers[s].lerp(centers[(s+1)%4], t);
        (c + n*r, n)
    })
}

fn connect(mesh: &mut Mesh, rings: usize) {
    let step = STEPS as u32;
    for j in 0..rings-1 {
        for k in 0..STEPS {
            let a = (j*STEPS + k) as u32;
            let b = (j*STEPS + (k+1)%STEPS) as u32;
            mesh.add_triangle(a,b,a + step);
            mesh.add_triangle(b,b + step,a + step);
        }
    }
    let center = mesh.vertices.len() as u32 - 1;
    let start = ((rings-1)*STEPS) as u32;
    for k in 0..step {
        mesh.add_triangle(start + k, start + (k+1)%step, center);
    }
}

fn tint(c: Color32, alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (alpha.clamp(0.,1.)*255.).round() as u8)
}

// Retain settled meshes for exactly as long as a visible control uses
// them. Both meshes are Arc-backed. Moving light bypasses the cache.
#[derive(Clone, Copy)]
struct Still {
    room: Room,
    dark: bool,
    lens: Lens,
    scale: f32,
}

impl std::hash::Hash for Still {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        let l = self.lens;
        self.room.texture.hash(h);
        self.dark.hash(h);
        l.fill.hash(h);
        l.ink.hash(h);
        [self.room.origin.x, self.room.origin.y, self.room.extent.x, self.room.extent.y, l.rect.min.x, l.rect.min.y,
         l.rect.max.x, l.rect.max.y, l.radius, l.tint, self.scale].map(f32::to_bits).hash(h);
    }
}

#[derive(Default)]
struct MakeStill;

impl egui::cache::ComputerMut<Still, Shape> for MakeStill {
    fn compute(&mut self, key: Still) -> Shape {
        render_face(key, Light::default())
    }
}

fn face_shapes(painter: &egui::Painter, p: &Pal, lens: Lens, light: Light) -> Shape {
    let room = Room::new(painter.ctx(), p.dark);
    let key = Still { room, dark:p.dark, lens, scale:painter.pixels_per_point() };
    if light.pointer.is_some() || light.pressure != 0. || light.wave.is_some() {
        return render_face(key, light);
    }
    type Cache = egui::cache::FrameCache<Shape, MakeStill>;
    painter.ctx().memory_mut(|m| m.caches.cache::<Cache>().get(key).clone())
}

/// Only the face is material. The caller still owns allocation, content,
/// keyboard focus, click semantics and the native fallback for every theme.
pub(super) fn rail(ui:&Ui,p:&Pal,lens:Lens,id:Id,resp:&Response) {
    if !ui.is_rect_visible(lens.rect) {return;}
    if !active(p) {
        ui.painter().rect_filled(lens.rect,16,p.soft);
        return;
    }
    // A single light is shared across tab boundaries, including the fade-out.
    let light=Light::for_key(ui,resp,id.with("rail"));
    ui.painter().add(face_shapes(ui.painter(),p,lens,light));
}

pub(super) fn paint(ui: &Ui, p: &Pal, lens: Lens, response: Option<&Response>) -> bool {
    if !active(p) || lens.rect.width().min(lens.rect.height()) < 9. || !lens.rect.is_finite() { return false; }
    if ui.is_rect_visible(lens.rect) {
        let light = response.map_or_else(Light::default, |r| Light::for_response(ui, r));
        ui.painter().add(face_shapes(ui.painter(), p, lens, light));
    }
    true
}

/// The diagram remains part of the ordinary clip-mode control, not the lens.
pub(crate) fn choice_face(ui:&Ui, p:&Pal, resp:&Response, rect:Rect, fill:Color32,
                        foreground:Color32, selection:f32) -> Color32 {
    let ink=if p.glass { legible_ink(foreground,fill) } else { foreground };
    let lens=Lens {rect, fill, ink, radius:11., tint:0.44+0.29*selection};
    if !paint(ui,p,lens,Some(resp)) {
        ui.painter().rect_filled(rect, CornerRadius::same(9), fill);
    }
    super::inset(ui,p,rect,9,super::press_depth(ui,resp));
    if p.glass && selection > 0.01 {
        let painter=ui.painter();

        let c=rect.left_center()+vec2(4.5,0.);
        painter.rect_filled(Rect::from_center_size(c,vec2(2.4,18.*selection)),2,p.text);
    }
    if resp.has_focus() && !resp.hovered() {
        ui.painter().rect_stroke(rect.shrink(2.),9,Stroke::new(1.5,ink),StrokeKind::Inside);
    }
    ink
}

#[cfg(test)]
mod tests;

pub(crate) fn light_action(ui: &Ui, p: &Pal, resp: &Response, radius: f32) -> bool {
    if !active(p) { return false; }
    let h = ui.ctx().animate_bool_with_time(resp.id.with("edge"), resp.hovered(), 0.14);
    let lens = Lens { tint: 0.46 + 0.43*h, ..Lens::soft(resp.rect, p, radius) };
    let drawn = paint(ui, p, lens, Some(resp));
    if drawn && resp.has_focus() && !resp.hovered() {
        ui.painter().rect_stroke(resp.rect.shrink(2.), radius as u8, Stroke::new(1.5,p.text),StrokeKind::Inside);
    }
    drawn
}
