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

/// One monochrome wash across the whole viewport. Small ordered noise
/// prevents the shallow gradient from breaking into visible bands.
fn room_image(dark: bool) -> egui::ColorImage {
    let [w,h]=SIZE;
    let mut pixels=Vec::with_capacity(w*h);
    for row in 0..h {
        for col in 0..w {
            let t=0.36*col as f32/w as f32+0.64*row as f32/h as f32;
            let dither=((col*17+row*23+col*row*3)%61) as f32/61.;
            let value=if dark {32.-18.*t} else {239.-32.*t};
            pixels.push(Color32::from_gray((value+dither) as u8));
        }
    }
    egui::ColorImage::new(SIZE, pixels)
}

#[derive(Clone, Copy)]
struct Room {
    texture: TextureId,
    origin: Pos2,
    extent: Vec2,
}

impl Room {
    fn new(ctx: &egui::Context, dark: bool) -> Self {
        let key = Id::unique(("fc_glass_neutral_v3", dark));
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
        // A quiet reading layer, not a second lens or an outline around the app.
        painter.rect_filled(rect, radius, p.card.gamma_multiply(if p.dark {0.55} else {0.24}));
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
        f.fill(if active(p) { p.card.gamma_multiply(0.47) } else { p.card }).stroke(Stroke::new(1., Color32::TRANSPARENT))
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
        self.rect.height() >= 24. && self.fill.r() == self.fill.g() && self.fill.g() == self.fill.b()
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
        if !allowed {
            return Self::default();
        }
        let id = key.with("neutral_lens");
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
    let depth = lens.depth().min(5.2);
    let radius = lens.radius.min(0.5 * rect.width().min(rect.height()));
    let edges = contour(rect, radius);
    let mut refraction = Mesh::with_texture(room.texture);
    let mut finish = Mesh::default();
    let clear = lens.clear_center();
    let face = if clear { Color32::TRANSPARENT } else { tint(lens.fill, lens.face_alpha(dark)) };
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
    let base = lerp(if dark { hex(0x151515) } else { hex(0xececec) }, lens.fill, lens.face_alpha(dark));
    let shade=lerp(base, Color32::BLACK, if dark {0.40} else {0.16});
    // A narrow reflection on the lip, then a darker internal return.
    // The moving dispersion is composited separately, never around the entire rim.
    let reflection=Color32::from_gray(if dark {226} else {252});
    for (j, &(inset, bend)) in rings.iter().enumerate() {
        for (i, &(edge, normal)) in edges.iter().enumerate() {
            let pos = edge - normal * inset;
            let uv = room.uv(displaced(pos, normal, bend, depth, light.pressure));
            let color = Color32::from_white_alpha(if clear { [0,154,110,0,0][j] } else { [0,154,182,117,64][j] });
            refraction.vertices.push(Vertex { pos, uv, color });
            let glint = specular[i];
            let finish_color = match j {
                0 => Color32::TRANSPARENT,
                1 if clear && !dark => {
                    let strength = lens.tint.powi(3);
                    let shadow = 0.06 + 0.25*strength + normal.y.max(0.)*0.12;
                    tint(Color32::BLACK, shadow * (1. - glint*0.65))
                }
                2 if clear && !dark => tint(Color32::WHITE,0.22+0.44*(-normal.y).max(0.)+0.33*glint),
                1 if clear => {
                    let opacity = 0.06 + 0.27*lens.tint.powi(3) + glint*0.49;
                    tint(if dark {reflection} else {Color32::BLACK}, opacity)
                }
                2 if clear => tint(if dark {Color32::BLACK} else {reflection},0.18+glint*0.26),
                3 if clear => Color32::TRANSPARENT,
                1 => {
                    let fresnel=0.07+0.12*(-normal.y).max(0.)+glint*0.55;
                    tint(lerp(shade,reflection,fresnel),0.94)
                }
                2 => {
                    let polar=if dark {0.06+0.19*glint} else {0.24+0.61*glint};
                    tint(lerp(shade,reflection,polar),0.83)
                }
                3 => {
                    let lift=(-normal.y).max(0.)*(0.032+0.048*glint);
                    tint(lerp(lens.fill,reflection,lift),lens.tint*(0.89-0.09*normal.y))
                }
                _ => face,
            };
            finish.colored_vertex(pos, finish_color);
        }
    }
    let at = rect.center();
    refraction.vertices.push(Vertex { pos: at, uv: room.uv(at), color: if clear {Color32::TRANSPARENT} else {Color32::WHITE} });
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
    let reflection_alpha = if dark { 0.58 } else { 0.49 };
    let transmission_alpha = 0.40;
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
            let pearl=Color32::from_gray(if dark {186} else {200});
            let fringe=Color32::from_gray(if order>0. {245} else if dark {69} else {103});
            let color=lerp(pearl,fringe,order.abs().min(1.)*0.78);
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
    if light.pointer.is_some() || light.pressure != 0. {
        return render_face(key, light);
    }
    type Cache = egui::cache::FrameCache<Shape, MakeStill>;
    painter.ctx().memory_mut(|m| m.caches.cache::<Cache>().get(key).clone())
}

fn render_face(key: Still, light: Light) -> Shape {
    let Still { room, dark, lens, scale } = key;
    let (refracted, finish) = lens_mesh(room, dark, lens, light, scale);
    let mut shapes=Vec::with_capacity(5);
    if !dark && lens.clear_center() {
        // Fade only outside the perimeter. The centre stays open to the room.
        let mut edge = Mesh::default();
        let spread = if lens.rect.height() < 30. { 2.4 } else { 4.5 };
        let outline = contour(lens.rect, lens.radius.min(lens.rect.height()*0.5).min(lens.rect.width()*0.5));
        for (i,(at,n)) in outline.into_iter().enumerate() {
            let opacity = (0.035 + 0.115*n.y.max(0.)) * (0.6 + lens.tint*0.65);
            edge.colored_vertex(at, tint(Color32::BLACK, opacity));
            edge.colored_vertex(at+n*spread, Color32::TRANSPARENT);
            let a = 2*i as u32;
            let b = 2*((i+1)%STEPS) as u32;
            edge.add_triangle(a,b,a+1);
            edge.add_triangle(b,b+1,a+1);
        }
        shapes.push(Shape::mesh(edge));
    }
    if lens.rect.height()>=24. && !lens.clear_center() {
        let shadow=egui::Shadow{offset:[0,2],blur:6,spread:0,
            color:Color32::from_black_alpha(if dark {54} else {22})};
        shapes.push(Shape::Rect(shadow.as_shape(lens.rect.shrink(0.65),lens.radius as u8)));
    }
    shapes.push(Shape::mesh(refracted));
    shapes.push(Shape::mesh(finish));
    if let Some((dispersion, reflection)) = prism_meshes(room, dark, lens, light) {
        shapes.push(Shape::mesh(dispersion));
        shapes.push(Shape::mesh(reflection));
    }
    Shape::Vec(shapes)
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
    if p.glass && resp.has_focus() {
        ui.painter().rect_stroke(rect.shrink(2.),9,Stroke::new(1.5,ink),StrokeKind::Inside);
    }
    ink
}

#[cfg(test)]
mod tests;

pub(crate) fn light_action(ui: &Ui, p: &Pal, resp: &Response, radius: f32) -> bool {
    if p.dark || !active(p) { return false; }
    let h = ui.ctx().animate_bool_with_time(resp.id.with("edge"), resp.hovered(), 0.14);
    let lens = Lens { tint: 0.46 + 0.43*h, ..Lens::soft(resp.rect, p, radius) };
    let drawn = paint(ui, p, lens, Some(resp));
    if drawn && resp.has_focus() {
        ui.painter().rect_stroke(resp.rect.shrink(2.), radius as u8, Stroke::new(1.5,p.text),StrokeKind::Inside);
    }
    drawn
}
