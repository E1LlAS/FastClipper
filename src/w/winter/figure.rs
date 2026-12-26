//! Snowmen are made from the user's own two or three snowballs.
use super::*;

fn sphere(p: &Painter, c: Pos2, r: f32, dark: bool) {
    // Radial lighting biased toward the sky, with a thin soft silhouette.
    let mut m = egui::Mesh::default();
    let unit = 1. / p.ctx().pixels_per_point().max(0.5);
    let glare = hex(0xfffffd);
    let rim = if dark { hex(0x9abdbf) } else { hex(0x759d9d) };
    let levels = [
        (0.0, glare),
        (0.52, glare),
        (0.86, hex(0xe0f0ef)),
        (1.0, rim),
        (1. + unit * 0.68 / r, Color32::TRANSPARENT),
    ];
    let segments = (r * 1.25).ceil().clamp(24., 128.) as usize;
    for j in 0..=segments {
        let v = egui::Vec2::angled(j as f32 * std::f32::consts::TAU / segments as f32);
        let highlight = vec2(-0.19, -0.41);
        for (i, (t, color)) in levels.iter().copied().enumerate() {
            let at = c + (v * t + highlight * (1. - t).max(0.)) * r;
            let b = m.vertices.len() as u32;
            m.colored_vertex(at, color);
            if j > 0 && i > 0 {
                let s = levels.len() as u32;
                m.add_triangle(b - s - 1, b - s, b);
                m.add_triangle(b - s - 1, b, b - 1);
            }
        }
    }
    p.add(egui::Shape::mesh(m));
}

pub(super) fn draw(p: &Painter, b: Snowball, feet: Pos2, target: Option<Pos2>, dark: bool) {
    let (look, tilt) = target.map_or((0., 0.), |m| {
        (
            ((m.x - feet.x) / 60.).clamp(-1., 1.),
            ((m.y - feet.y + b.r) / 92.).clamp(-1., 1.),
        )
    });
    let circles = b.circles(feet, look);
    let c = circles[0].0;
    if b.head <= 0. {
        sphere(p, c, b.r, dark);
        return;
    }
    let bounce = (b.bob * std::f32::consts::PI).sin();
    let stacked = b.torso > 0.;
    let (chest, size) = circles[usize::from(stacked)];
    let head = circles[b.count() - 1].0;
    let trim = (size / 8.).clamp(0.24, 6.);
    let face_scale = (b.head / 7.).clamp(0.2, 8.);
    let arm = trim.min(1.35);
    let twig = if dark { hex(0xc4976b) } else { hex(0x855536) };
    for s in [-1., 1.] {
        let from = chest + vec2(s * 0.6 * size, -arm);
        let end = chest
            + vec2(
                s * (size + 4.6 * arm),
                (-3.8 - s * (1.9 + 1.6 * look) - 1.5 * bounce) * arm,
            );
        let fork = from.lerp(end, 0.65);
        p.line_segment([from, end], Stroke::new(1.2 * trim.sqrt(), twig));
        p.line_segment(
            [fork, fork + vec2(s * 0.8, -2.75) * arm],
            Stroke::new(1.06 * trim.sqrt(), twig),
        );
    }
    sphere(p, c, b.r, dark);
    if stacked {
        sphere(p, chest, b.torso, dark);
    }
    sphere(p, head, b.head, dark);
    let coal = hex(0x1d2c30);
    let face = head + vec2(look * b.head * 0.22, 0.72 * tilt * face_scale);
    for s in [-1., 1.] {
        p.circle_filled(
            face + vec2(s * b.head * 0.4, -b.head * 0.19),
            (b.head * 0.186).max(0.94).min(b.head * 0.28),
            coal,
        );
        p.circle_filled(
            chest + vec2(look * 0.57 * trim, 0.65 * trim + s * size * 0.28),
            0.93 * trim,
            coal,
        );
    }
    let dir = if look < -0.02 { -1. } else { 1. };
    let nose = face + vec2(0., 0.8 * face_scale);
    let carrot = vec![
        nose - vec2(0., 1.04) * face_scale,
        nose + vec2(dir * (1.82 + look.abs() * 1.60), 0.31) * face_scale,
        nose + vec2(0., 0.94) * face_scale,
    ];
    p.add(egui::Shape::convex_polygon(
        carrot,
        hex(0xf07c20),
        Stroke::NONE,
    ));
    if stacked {
        let neck = chest - vec2(0., size * 0.65);
        let scarf = if dark { hex(0xe73d46) } else { hex(0xb62339) };
        let end = neck + vec2(5., 4.7) * trim;
        p.line_segment(
            [neck + vec2(2.6, 0.1) * trim, end],
            Stroke::new(2.25 * trim, scarf),
        );
        p.line_segment(
            [end - vec2(1.45, 0.64) * trim, end + vec2(0.35, -1.7) * trim],
            Stroke::new(trim, hex(0xffcd83)),
        );
        p.add(egui::Shape::line(
            vec![
                neck - vec2(size * 0.76, 0.29 * trim),
                neck + vec2(0., 0.51 * trim),
                neck + vec2(size * 0.76, -0.16 * trim),
            ],
            Stroke::new(2.28 * trim, scarf),
        ));
    }
}

pub(super) fn scene(
    p: &Painter,
    snow: &Bank,
    rail: Rect,
    floor: f32,
    pointer: Option<Pos2>,
    dark: bool,
) {
    let at = |x: f32| rail.left() + x * rail.width();
    let clip = p.clip_rect().intersect(rail.expand2(vec2(0., 0.4)));
    let p = &p.with_clip_rect(clip);
    for (i, &b) in snow.balls.iter().enumerate() {
        let x = at(b.x);
        let depth = snow.depth(b.x);
        let foot = snow.foot(rail, floor, b);
        let h = floor - foot.y;
        let b = b.shown(snow.scale);
        // Keep the bottom embedded in the drift instead of drawing a second
        // figure with a hard cut across the face when the bank grows.
        let sink = (depth * 0.16).min((b.r * 0.17).min(1.45));
        let cutoff = foot.y - sink;
        let half = b.r * 0.96;
        let contact = if dark && h < 0.7 && depth < 0.5 {
            Color32::from_black_alpha(70)
        } else {
            hex(0x587989).gamma_multiply(0.32)
        };
        for j in 0..3 {
            let t = j as f32 * 0.24;
            p.add(egui::Shape::ellipse_filled(
                pos2(x + b.r * 0.08, cutoff - 0.18),
                vec2(half * (1. - t), 0.46 + (1. - t) * 0.82),
                contact.gamma_multiply(0.36 + t * 0.58),
            ));
        }
        let sub = p.with_clip_rect(Rect::from_min_max(clip.min, pos2(clip.right(), cutoff)));
        let target = pointer.filter(|m| m.distance(foot) < 275.).or_else(|| {
            snow.balls
                .iter()
                .enumerate()
                .filter(|(k, f)| *k != i && f.head > 0.)
                .min_by(|(_, a), (_, c)| (a.x - b.x).abs().total_cmp(&(c.x - b.x).abs()))
                .map(|(_, a)| pos2(at(a.x), floor - a.height() * snow.scale))
        });
        draw(&sub, b, foot, target, dark);
        // A placed stack leaves a tiny compressed foot on a bare ledge.
        // Disappear into the bank as flakes collect around the base.
        if b.head > 0. && depth < 2. {
            let weight = (1. - depth * 0.5) * (1. - b.bob);
            let base = if dark { hex(0xd4e5e9) } else { hex(0xa6c1cb) };
            p.add(egui::Shape::ellipse_filled(
                foot + vec2(-0.06 * b.r, -0.22),
                vec2(b.r * 1.03, (b.r * 0.13).min(1.05)),
                base.gamma_multiply(weight * 0.86),
            ));
        }
    }
    for f in &snow.air {
        draw(
            p,
            f.ball.shown(snow.scale),
            pos2(at(f.ball.x), floor - f.lift * snow.scale),
            pointer,
            dark,
        );
    }
    for f in &snow.powder {
        let color = if dark { Color32::WHITE } else { hex(0xfaffff) };
        let scale = if f.returned > 0. { 1. } else { snow.scale };
        let at = pos2(at(f.x), floor - f.lift * scale);
        let fade = (f.life * 4.).min(1.);
        if f.r > 1.6 && f.returned > 0. {
            p.circle_filled(
                at + vec2(0.2, 0.6),
                f.r,
                hex(0x7fa2ae).gamma_multiply(fade * 0.60),
            );
        }
        p.circle_filled(at, (f.r * scale).max(0.55), color.gamma_multiply(fade));
    }
}
