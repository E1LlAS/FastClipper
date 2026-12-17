//! An app-owned optical layer for FastClipper. The exact same immutable
//! texture is first drawn as the window background and then sampled through
//! the controls. It contains no desktop, decoded frames, thumbnails, text,
//! widgets or user data. No framebuffer copy, render callback or idle animation.
use super::*;
mod native;
pub(crate) use native::{GlassCombo, GlassUi};
pub(super) use native::configure;
use egui::{Pos2, Shape, TextureHandle, TextureId, epaint::{Mesh, Vertex}};

pub(super) fn palette(dark: bool) -> Pal {
    let (bg,side,card,field,soft,hover,border,text,muted,accent,accent_hover,ink,sel,danger,danger_soft,ok,live,idle,stripe) = if dark {
        (0x111111,0x161616,0x1a1a1a,0x202020,0x333333,0x424242,0x575757,0xf1f1f1,0xbdbdbd,
            0x535353,0x626262,0xffffff,0x444444,0xffa4aa,0x472b30,0x85e2ba,0xff8a94,0x9a9a9a,0x242424)
    } else {
        (0xececec,0xe8e8e8,0xf1f1f1,0xe5e5e5,0xe4e4e4,0xd6d6d6,0x949494,0x141414,0x505050,
            0xb7b7b7,0xa9a9a9,0x141414,0xc8c8c8,0xa02c40,0xffe6ec,0x167448,0xb23143,0x757575,0xe8e8e8)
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
        [Color32::from_gray(12), Color32::from_gray(29)]
    } else {
        [Color32::from_gray(221), Color32::from_gray(245)]
    }
}

/// Subtle neutral density variation, not a coloured wallpaper or spotlight.
/// The shallow seam is part of the same surface on both sides of every lens.
fn room_image(dark: bool) -> egui::ColorImage {
    let [w, h] = SIZE;
    let mut pixels = Vec::with_capacity(w * h);
    let tau = std::f32::consts::TAU;
    for row in 0..h {
        let v = (row as f32 + 0.5) * tau / h as f32;
        for col in 0..w {
            let u = (col as f32 + 0.5) * tau / w as f32;
            let field = 0.54 * u.cos() + 0.23 * (2.0 * v).cos()
                + 0.23 * (u + v + 0.6).sin();
            let seam = 0.5 + 0.5 * (5.4 * (v - 0.18 + 0.16 * u.sin()).cos() - 4.9).tanh();
            let density = if dark { 17. + 5. * field + 6. * seam }
                else { 235. + 9. * field - 5. * seam };
            pixels.push(Color32::from_gray(density.round() as u8));
        }
    }
    egui::ColorImage::new(SIZE, pixels)
}

#[derive(Clone, Copy)]
struct Room {
    texture: TextureId,
    origin: Pos2,
}

impl Room {
    fn new(ctx: &egui::Context, dark: bool) -> Self {
        let key = Id::unique(("fc_glass_neutral_v3", dark));
        let cached = ctx.data(|d| d.get_temp::<TextureHandle>(key));
        let texture = if let Some(handle) = cached {
            handle.id()
        } else {
            // Loading a texture while holding egui memory would deadlock.
            let handle = ctx.load_texture("fc-glass", room_image(dark), egui::TextureOptions::LINEAR_REPEAT);
            let id = handle.id();
            ctx.data_mut(|d| d.insert_temp(key, handle));
            id
        };
        Self { texture, origin: ctx.viewport_rect().min }
    }

    fn uv(self, at: Pos2) -> Pos2 {
        let delta = at - self.origin;
        pos2(delta.x / (2 * SIZE[0]) as f32, delta.y / (2 * SIZE[1]) as f32)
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
        // A quiet reading layer, not a second lens or an outline around the app.
        painter.rect_filled(rect, radius, p.card.gamma_multiply(0.18));
    } else {
        painter.rect_filled(rect, radius, p.card);
        if !p.glass {
            painter.rect_stroke(rect, radius, Stroke::new(1.0, p.border), StrokeKind::Inside);
        }
    }
}

pub(crate) fn paint_control_surface(painter: &egui::Painter, rect: Rect, p: &Pal, radius: u8) {
    if !active(p) { paint_main_surface(painter, rect, p, radius); }
}

pub(crate) fn section_frame(p: &Pal) -> egui::Frame {
    let f = card(p);
    if p.glass {
        // Preserve the stroke's one-point allocation but remove its visible line.
        f.fill(if active(p) { p.card.gamma_multiply(0.16) } else { p.card }).stroke(Stroke::new(1., Color32::TRANSPARENT))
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

    fn depth(self) -> f32 {
        (self.radius * 0.79).min(6.6).min(self.rect.width().min(self.rect.height()) * 0.32)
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
        let remaining = (1. - t).powi(2) * self.strength;
        (remaining > 0.025).then_some(Self { strength: remaining, ..self })
    }
}

impl Light {
    fn for_response(ui: &Ui, resp: &Response) -> Self {
        let allowed = ui_icons::Skin::load(ui.ctx()).hover(ui, true) && resp.enabled();
        if !allowed {
            return Self::default();
        }
        let id = resp.id.with("neutral_lens");
        let hovering = resp.hovered();
        let motion_key = id.with("motion");
        if !hovering {
            ui.ctx().data_mut(|d| d.remove::<Motion>(motion_key));
        }
        let amount = ui.ctx().animate_bool_with_time(id, hovering, 0.12);
        if amount <= 0. {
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
        Self { pointer, pressure: f32::from(resp.is_pointer_button_down_on()), amount, motion }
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

/// Snell-like offset is strongest just inside the edge. The flat face is
/// sampled exactly in place, keeping the centre, labels and focus stable.
fn displaced(at: Pos2, normal: Vec2, bend: f32, depth: f32, pressure: f32) -> Pos2 {
    at - normal * (bend * depth * (1.22 + 0.28 * pressure))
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

fn lens_mesh(room: Room, dark: bool, lens: Lens, light: Light, scale: f32) -> (Mesh, Mesh) {
    let rect = lens.rect;
    let depth = lens.depth();
    let radius = lens.radius.min(0.5 * rect.width().min(rect.height()));
    let edges = contour(rect, radius);
    let mut refraction = Mesh::with_texture(room.texture);
    let mut finish = Mesh::default();
    // Albedo is only on the face; the bevel continues to sample the same
    // surface through the lens. Clear light glass needs a little more density
    // for the refraction shoulder to read against an almost-white window.
    let ash = lens.fill.r() == lens.fill.g() && lens.fill.g() == lens.fill.b();
    let lens = if !dark && ash && lens.fill.r() > 185 {
        let spread = lens.fill.r().saturating_sub(185).min(29);
        let face_gray = lens.fill.r().saturating_sub((13 * u16::from(spread) / 29) as u8);
        Lens { fill: Color32::from_gray(face_gray), ..lens }
    } else { lens };
    let face = tint(lens.fill, lens.face_alpha(dark));
    // Keep the antialiased edge ≈1 physical pixel at every DPI.
    let aa = (0.5 / scale.max(0.5)).min(depth * 0.20);
    let rings = [
        (-aa, 0.), (aa, 0.48), (depth * 0.24, 1.), (depth * 0.57, 0.53), (depth, 0.),
    ];
    let n = STEPS * rings.len() + 1;
    for mesh in [&mut refraction, &mut finish] {
        mesh.vertices.reserve_exact(n);
        mesh.indices.reserve_exact(3 * STEPS * (2*rings.len()-1));
    }
    let ambient = vec2(-0.54, -0.84);
    let specular: [f32; STEPS] = std::array::from_fn(|i| {
        let (at, normal) = edges[i];
        let key = normal.dot(ambient);
        let axis = (at.x - rect.left()) / rect.width();
        let static_lobe = key.max(0.).powi(3) * (1. - 0.8*axis)
            + (-key).max(0.).powi(4) * axis * 0.62;
        let caustic = light.pointer.map_or(0., |pos| {
            let v = (pos-at) / 38.;
            (1. - v.length_sq()).max(0.).powi(2) * light.amount
        });
        (static_lobe + caustic * 0.88).clamp(0., 1.)
    });
    // The brightest highlight is relative to a neutral local surface;
    // there is no white perimeter, coloured rim or outer shadow.
    let base = lerp(if dark { hex(0x151515) } else { hex(0xececec) }, lens.fill, lens.face_alpha(dark));
    let highlight = base.r().saturating_add(if dark { 43 } else { 35 }).min(247);
    let shade = base.r().saturating_sub(if dark { 11 } else { 32 });
    for (j, &(inset, bend)) in rings.iter().enumerate() {
        for (i, &(edge, normal)) in edges.iter().enumerate() {
            let pos = edge - normal * inset;
            let uv = room.uv(displaced(pos, normal, bend, depth, light.pressure));
            let color = if j == 0 { Color32::TRANSPARENT } else { Color32::WHITE };
            refraction.vertices.push(Vertex { pos, uv, color });
            let glint = specular[i];
            let finish_color = match j {
                0 => Color32::TRANSPARENT,
                1 if normal.y > 0.12 => tint(Color32::from_gray(shade), 0.68),
                1 => tint(Color32::from_gray(highlight), 0.40 + 0.39 * glint),
                2 if normal.y > 0.12 => tint(Color32::from_gray(shade), 0.41),
                2 => tint(Color32::from_gray(highlight), 0.10 + 0.24 * glint),
                3 => tint(lens.fill, lens.tint * 0.78),
                _ => face,
            };
            finish.colored_vertex(pos, finish_color);
        }
    }
    let at = rect.center();
    refraction.vertices.push(Vertex { pos: at, uv: room.uv(at), color: Color32::WHITE });
    finish.colored_vertex(at, face);
    connect(&mut refraction, rings.len());
    connect(&mut finish, rings.len());
    (refraction, finish)
}

/// Two soft, differently bent samples of the same grayscale room. A tiny
/// paired reflection makes the dispersion legible where the room itself is
/// almost flat. Neither layer leaves the inner optical shoulder.
fn prism_meshes(room: Room, dark: bool, lens: Lens, light: Light) -> Option<(Mesh, Mesh)> {
    let (Some(pointer), Some(motion)) = (light.pointer, light.motion) else { return None; };
    let r = lens.rect;
    let depth = lens.depth();
    let thickness = (depth * 0.49).clamp(0.9, 2.55);
    let inner = 0.62 + thickness;
    let gain = motion.strength * light.amount * (1. - 0.22 * light.pressure);
    if gain < 0.035 || !r.contains(pointer) { return None; }
    let radius = lens.radius.min(0.5 * r.width().min(r.height()));
    let edges = contour(r, radius);
    let mut refracted = Mesh::with_texture(room.texture);
    let mut reflection = Mesh::default();
    // Movement orders the two reflections across the local footprint. Opal
    // tones (honey and cool pearl), not a change to theme or ambient hues.
    let front = if dark { hex(0xb19c81) } else { hex(0xe1d5bf) };
    let tail = if dark { hex(0x879daf) } else { hex(0xc3d6e2) };
    let reflection_alpha = if dark { 0.22 } else { 0.16 };
    let transmission_alpha = if dark { 0.42 } else { 0.30 };
    let inset = [0.62, 0.62 + thickness * 0.32, 0.62 + thickness * 0.69, inner];
    let optical = [0., 1., 0.72, 0.];
    for i in 0..STEPS {
        let (a, na) = edges[i];
        let (b, nb) = edges[(i + 1) % STEPS];
        let along = b - a;
        let closest = a + along * ((pointer - a).dot(along) / along.length_sq().max(0.01)).clamp(0., 1.);
        if closest.distance(pointer) > 25. { continue; }
        let count = (along.length() / 2.).ceil().clamp(1., 96.) as usize;
        let start = refracted.vertices.len() as u32;
        for x in 0..=count {
            let t = x as f32 / count as f32;
            let edge = a.lerp(b, t);
            let normal = (na * (1. - t) + nb * t).normalized();
            let toward = edge - pointer;
            let tangential = vec2(-normal.y, normal.x);
            let local = toward.dot(tangential);
            let travel = motion.direction.dot(tangential);
            let spread = (toward.dot(normal) / 23.).powi(2);
            let caustic = |offset: f32| (1. - spread - ((local - offset) / 14.).powi(2)).max(0.).powi(2);
            let warm = caustic(6.5 * travel);
            let cool = caustic(-6.5 * travel);
            let order = (warm - cool) * 1.38;
            let amount = (warm.max(cool) * 0.40 + order.abs() * 0.60).min(1.) * gain;
            let color = lerp(tail, front, (0.5 + order * 0.72).clamp(0., 1.));
            // Same room, distinct optical paths on the two sides of the
            // caustic; UVs converge where the two spectral terms cancel.
            let split = (warm - cool) * 2.25 * gain;
            for (d, weight) in inset.into_iter().zip(optical) {
                let pos = edge - normal * d;
                let sample = displaced(pos, normal, 0.88, depth, light.pressure) + normal * split * weight;
                refracted.vertices.push(Vertex { pos, uv: room.uv(sample), color: tint(color, transmission_alpha * amount * weight) });
                reflection.colored_vertex(pos, tint(color, reflection_alpha * amount * weight));
            }
        }
        for j in 0..count as u32 {
            for k in 0..3 {
                let v = start + j * 4 + k;
                for mesh in [&mut refracted, &mut reflection] {
                    mesh.add_triangle(v, v + 4, v + 1);
                    mesh.add_triangle(v + 1, v + 4, v + 5);
                }
            }
        }
    }
    (!refracted.indices.is_empty()).then_some((refracted, reflection))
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
        [self.room.origin.x, self.room.origin.y, l.rect.min.x, l.rect.min.y,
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
    if light.pointer.is_some() || light.pressure != 0. {
        return render_face(key, light);
    }
    type Cache = egui::cache::FrameCache<Shape, MakeStill>;
    painter.ctx().memory_mut(|m| m.caches.cache::<Cache>().get(key).clone())
}

fn render_face(key: Still, light: Light) -> Shape {
    let Still { room, dark, lens, scale } = key;
    let (refracted, finish) = lens_mesh(room, dark, lens, light, scale);
    let mut shapes = vec![Shape::mesh(refracted), Shape::mesh(finish)];
    if let Some((dispersion, reflection)) = prism_meshes(room, dark, lens, light) {
        shapes.push(Shape::mesh(dispersion));
        shapes.push(Shape::mesh(reflection));
    }
    Shape::Vec(shapes)
}

/// Only the face is material. The caller still owns allocation, content,
/// keyboard focus, click semantics and the native fallback for every theme.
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
    if p.glass && resp.has_focus() {
        ui.painter().rect_stroke(rect.shrink(2.),9,Stroke::new(1.5,ink),StrokeKind::Inside);
    }
    ink
}

#[cfg(test)]
mod tests;
