use super::*;
// Neutral studio lighting. Cache one field per polarity and sample it in window coordinates.
pub(super) fn room_image(dark: bool) -> egui::ColorImage {
    let [w, h] = SIZE;
    let [low, high] = room_bounds(dark).map(|c| c.r() as f32);
    let mut image = egui::ColorImage::filled(SIZE, Color32::TRANSPARENT);
    let mut seed = 413u32;
    for (i, pixel) in image.pixels.iter_mut().enumerate() {
        let u = (i % w) as f32 / w as f32;
        let v = (i / w) as f32 / h as f32;
        // Two large softbox reflections on graphite / porcelain. A narrow
        // change of gradient supplies a feature for the lens to bend. All
        // lighting lives in window space; there is no per-widget glow.
        let axis = u * 0.86 + v * 0.48 - 0.09 * v * v;
        let ribbon = |x: f32, w: f32| (-((axis - x) / w).powi(2)).exp();
        let floor = 0.55 - 0.36 * v - 0.08 * u;
        let light = (floor + 0.36 * ribbon(0.18, 0.25) - 0.14 * ribbon(0.56, 0.19)
            + 0.29 * ribbon(0.91, 0.18)
            + 0.08 * ribbon(0.79, 0.034))
        .clamp(0.02, 0.98);
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let dither = (seed >> 24) as f32 / 256.;
        *pixel = Color32::from_gray((low + (high - low) * light + dither).clamp(low, high) as u8);
    }
    image
}

// A rounded section of optical glass, IOR 1.46. Trace transmitted rays
// through the shoulder. The inner boundary is exactly tangent to the plane.
pub(super) fn lens_mesh(
    room: Room,
    dark: bool,
    lens: Lens,
    light: Light,
    scale: f32,
) -> (Mesh, Mesh) {
    let rect = lens.rect;
    let radius = lens.radius.min(rect.width().min(rect.height()) * 0.5);
    let width = lens.depth().min(radius * 0.92).max(0.01);
    let outline = contour(rect, radius);
    let aa = (0.48 / scale.max(0.5)).min(width * 0.21);
    let mut rays = Mesh::with_texture(room.texture);
    let mut coat = Mesh::default();
    let core = if lens.clear_center() {
        Color32::TRANSPARENT
    } else {
        tint(lens.fill, lens.face_alpha(dark))
    };
    let plate = lens.tint <= 0.25 || rect.height() > 84.;
    let clear = lens.clear_center();
    let emphasis = ((lens.tint - 0.18) / 0.76).clamp(0., 1.);
    let focus = ((lens.tint - 0.48) / 0.4).clamp(0., 1.);
    let depth = (width * if plate { 3.85 } else { 2.04 }).max(7.5);
    let wave = light.wave.map(|w| w.wave(rect));
    let profile = [-aa, aa, width * 0.24, width * 0.58, width];
    let capacity = STEPS * profile.len() + 1;
    for mesh in [&mut rays, &mut coat] {
        mesh.vertices.reserve_exact(capacity);
        mesh.indices.reserve_exact(STEPS * 27);
    }
    // Compute the optical response once per normal, not once per ring.
    let samples = outline.map(|(edge, n)| {
        let normalized = (edge - rect.center()) / rect.size();
        let axis = normalized.x * 0.82 + normalized.y * 0.18;
        let local = light
            .pointer
            .map_or(0., |p| light.amount / (1. + edge.distance_sq(p) / 620.));
        let (bend, crest) = wave.map_or((0., 0.), |w| w.samples(edge));
        let key = (-n.y * 0.86 - n.x * 0.51).max(0.).powi(3) * (0.58 - axis);
        let bounce = (n.y * 0.79 + n.x * 0.61).max(0.).powi(4) * (0.60 + axis);
        let reflection = (key + 0.80 * bounce).min(1.0);
        let glint = (reflection + 0.70 * local + 0.92 * crest).min(1.20);
        let thickness = depth * (1. + 0.35 * local - 0.12 * light.pressure + bend);
        (edge, n, glint, thickness, reflection)
    });
    for (k, inset) in profile.into_iter().enumerate() {
        let slope = (1. - inset / width).clamp(0., 1.);
        let incidence = slope.asin();
        let exit_angle = (slope / 1.46).asin();
        let travel = (incidence - exit_angle).tan();
        let fresnel = 0.035 + 0.965 * (1. - incidence.cos()).powi(5);
        for (edge, n, glint, thickness, reflection) in samples {
            let at = edge - n * inset;
            let transmitted = at - n * travel * thickness;
            // At grazing incidence the reflected field lies outside the lens.
            let uv = room.uv(if k == 1 {
                at + n * thickness * (2.15 + 1.6 * reflection)
            } else {
                transmitted
            });
            let transmission = if k == 0 {
                0.
            } else if k == 1 {
                0.75
            } else {
                slope * (1. - fresnel) * 0.90
            };
            rays.vertices.push(Vertex {
                pos: at,
                uv,
                color: tint(Color32::WHITE, transmission),
            });
            let strength = if plate { 0.35 } else { 0.50 + 0.50 * emphasis };
            let glint = glint * strength;
            // A single asymmetric highlight, a narrow return and a clear face.
            // Selection changes the shoulder, never the centre of a button.
            let finish = match k {
                0 => Color32::TRANSPARENT,
                1 if lens.compact() && dark => tint(Color32::WHITE, 0.14+0.14*emphasis+0.50*glint),
                1 if lens.compact() => tint(Color32::BLACK, 0.18+0.18*emphasis-0.18*glint),
                1 if dark => tint(Color32::WHITE, 0.032 + 0.089 * emphasis + 0.65 * glint),
                1 => tint(Color32::BLACK, 0.095 + 0.16 * emphasis - 0.15 * glint),
                2 if lens.compact() && dark => tint(Color32::WHITE,0.07+0.18*glint),
                2 if dark => tint(Color32::WHITE, 0.008 + 0.024 * focus + 0.17 * glint),
                2 => tint(Color32::WHITE, 0.11 + 0.16 * emphasis + 0.63 * glint),
                3 if clear && lens.compact() => Color32::TRANSPARENT,
                3 if clear && dark => tint(
                    Color32::BLACK,
                    (0.055 + 0.14 * focus + 0.1 * light.pressure) * (1. - 0.50 * glint),
                ),
                3 if clear => tint(
                    Color32::BLACK,
                    (0.025 + 0.05 * focus + 0.04 * light.pressure) * (1. - 0.72 * glint),
                ),
                3 => tint(lens.fill, 0.54 * lens.tint),
                _ => core,
            };
            coat.colored_vertex(at, finish);
        }
    }
    let pos = rect.center();
    rays.vertices.push(Vertex {
        pos,
        uv: room.uv(pos),
        color: Color32::TRANSPARENT,
    });
    coat.colored_vertex(pos, core);
    connect(&mut rays, profile.len());
    connect(&mut coat, profile.len());
    (rays, coat)
}

// Sample only the short arc under the pointer. Spectral lobes travel in
// opposite directions along its tangent and vanish as motion decays.
pub(super) fn prism_meshes(
    room: Room,
    dark: bool,
    lens: Lens,
    light: Light,
) -> Option<(Mesh, Mesh)> {
    let p = light.pointer?;
    let motion = light.motion?;
    let power = light.amount * motion.strength * (1. - 0.3 * light.pressure);
    let r = lens.rect;
    if power < 0.015 || !r.contains(p) || r.width().min(r.height()) < 5. {
        return None;
    }
    let radius = lens.radius.min(r.width().min(r.height()) * 0.5);
    let depth = (radius * 0.72).min(3.2);
    if depth <= 0.7 {
        return None;
    }
    let perimeter = contour(r, radius);
    let mut ray = Mesh::with_texture(room.texture);
    let mut shine = Mesh::default();
    let warm = if dark { hex(0xffc694) } else { hex(0xc26c35) };
    let cool = if dark { hex(0x9bdcff) } else { hex(0x5173bf) };
    for j in 0..STEPS {
        let (a, na) = perimeter[j];
        let (b, nb) = perimeter[(j + 1) % STEPS];
        let len = a.distance(b);
        if len < 0.01 {
            continue;
        }
        let tangent = (b - a) / len;
        let center = (p - a).dot(tangent);
        let lo = (center - 24.).max(0.);
        let hi = (center + 24.).min(len);
        if hi <= lo || (a + tangent * center.clamp(0., len)).distance_sq(p) > 625. {
            continue;
        }
        let steps = ((hi - lo) / 1.4).ceil() as usize;
        for i in 0..=steps {
            let s = lo + (hi - lo) * i as f32 / steps as f32;
            let n = (na + (nb - na) * (s / len)).normalized();
            let edge = a + tangent * s;
            let sign = motion.direction.dot(tangent) + 0.4 * motion.direction.dot(n);
            let wave = ((s - center) * 0.19 * sign).clamp(-1., 1.);
            let hue = lerp(
                if wave < 0. { cool } else { warm },
                Color32::WHITE,
                0.74 * (1. - wave.abs()),
            );
            let start = ray.vertices.len() as u32;
            for (inset, gain) in [(0.56, 0.), (0.58 + depth * 0.15, 1.), (depth, 0.)] {
                let pos = edge - n * inset;
                let weight = (1. - pos.distance_sq(p) / 576.).max(0.).powi(2) * gain * power;
                let uv = room.uv(pos - n * depth + tangent * (sign * 4.2 + wave * 1.6));
                ray.vertices.push(Vertex {
                    pos,
                    uv,
                    color: tint(Color32::WHITE, weight * 0.66),
                });
                shine.colored_vertex(pos, tint(hue, weight * 0.88));
            }
            if i > 0 {
                for mesh in [&mut ray, &mut shine] {
                    for v in [start, start + 1] {
                        mesh.add_triangle(v - 3, v, v + 1);
                        mesh.add_triangle(v - 3, v + 1, v - 2);
                    }
                }
            }
        }
    }
    (!ray.indices.is_empty()).then_some((ray, shine))
}

/// The optical edge casts a short directional contact shadow. The inner
/// contour is hollow, so overlapping panes cannot accumulate a tinted fill.
fn contact_shadow(lens: Lens, dark: bool, pressure: f32) -> Mesh {
    let r = lens.rect;
    let radius = lens.radius.min(r.width().min(r.height()) * 0.5);
    let extent = if r.height() > 84. { 4.7 } else { 3.0 };
    let spread = extent * (1. - pressure * 0.52);
    let strength = (if dark { 0.32 } else { 0.095 }) * (0.50 + 0.50 * lens.tint);
    let edge = contour(r, radius);
    let mut m = Mesh::default();
    m.vertices.reserve_exact(STEPS * 3);
    m.indices.reserve_exact(STEPS * 12);
    for (j, (dist, gain)) in [(0., 1.), (0.39, 0.32), (1., 0.)].into_iter().enumerate() {
        for (e, n) in edge {
            m.colored_vertex(
                e + (n + vec2(0., 0.46)) * spread * dist,
                tint(Color32::BLACK, strength * gain * (0.67 + 0.33 * n.y)),
            );
        }
        if j == 0 {
            continue;
        }
        for k in 0..STEPS {
            let a = ((j - 1) * STEPS + k) as u32;
            let b = ((j - 1) * STEPS + (k + 1) % STEPS) as u32;
            m.add_triangle(a, b, a + STEPS as u32);
            m.add_triangle(b, b + STEPS as u32, a + STEPS as u32);
        }
    }
    m
}

pub(super) fn render_face(key: Still, light: Light) -> Shape {
    let Still {
        room,
        dark,
        lens,
        scale,
    } = key;
    let (rays, skin) = lens_mesh(room, dark, lens, light, scale);
    let mut stack = Vec::with_capacity(5);
    if !lens.compact() {stack.push(Shape::mesh(contact_shadow(lens, dark, light.pressure)));}
    stack.extend([Shape::mesh(rays), Shape::mesh(skin)]);
    if let Some((r, s)) = prism_meshes(room, dark, lens, light) {
        stack.extend([Shape::mesh(r), Shape::mesh(s)]);
    }
    Shape::Vec(stack)
}
