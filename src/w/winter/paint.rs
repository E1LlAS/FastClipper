//! A single feathered cross section following the rounded top of the surface.
//! No clipped rectangles or hard horizontal borders between adjacent samples.
use super::*;

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}
pub(super) fn edge(surface: Rect, x: f32) -> (f32, f32) {
    let d = (x - surface.left()).min(surface.right() - x);
    let offset = (16. - d).clamp(0., 16.);
    // The panel has a 16 pt corner radius and a one-point inside stroke.
    let top = surface.top() + 16. - (256. - offset * offset).sqrt();
    (top, smooth((d - 4.) / 19.))
}

// The bank stores the full swept cross section. Only the exposed powder
// rounds over at an undercut. Keep this separate from the mass a ball picks
// up, and never spread the visible cap into a freshly cleared stretch.
fn crest(snow: &Bank, width: f32) -> [f32; N] {
    let dx = width / (N - 1) as f32;
    let span = |distance: f32| (distance / dx).round().max(1.) as usize;
    let near = span(7.);
    let far = span(15.);
    let local =
        |bank: &[f32; N], i: usize, k: usize| bank[i.saturating_sub(k)] + bank[(i + k).min(N - 1)];
    let mut rolled = snow.height;
    for (i, h) in rolled.iter_mut().enumerate() {
        // A fresh lip also breaks up the skyline on mature, compacted banks.
        // It fades with that impact, without independent noise or motion.
        let ridge = (*h - 0.5 * local(&snow.height, i, far)).clamp(-2., 2.);
        *h += smooth((*h - 6.) / 10.) * (snow.ledge[i].min(3.) - 0.72 + ridge * 0.36);
    }
    let mut support = rolled;
    support[0] = 0.;
    support[N - 1] = 0.;
    // Exposed edges settle towards the ledge. The lip can be steeper
    // where it has packed up. Shallow tips run out into the ground.
    let slope = |i: usize, prev: f32| {
        0.30 + 0.011 * prev + 0.009 * rolled[i] + 0.10 * snow.ledge[i].min(2.5)
    };
    for i in 1..N {
        let prev = support[i - 1];
        support[i] = support[i].min(prev + dx * slope(i, prev));
    }
    for i in (0..N - 1).rev() {
        let prev = support[i + 1];
        support[i] = support[i].min(prev + dx * (slope(i, prev) + 0.06));
    }
    // Round the shoulder over a fixed physical distance at all window sizes.
    for (i, h) in rolled.iter_mut().enumerate() {
        let shoulder =
            support[i] * 0.24 + local(&support, i, near) * 0.23 + local(&support, i, far) * 0.15;
        *h = h.min(shoulder + 0.55).min(MAX_DEPTH);
    }
    // Keep the contact point under a standing figure at its physical height.
    for ball in &snow.balls {
        let radius = ball.r * 1.8;
        let x = ball.x * width;
        let lo = ((x - radius) / dx).floor().max(0.) as usize;
        let hi = (((x + radius) / dx).ceil() as usize).min(N - 1);
        for i in lo..=hi {
            let cover = smooth((radius - (i as f32 * dx - x).abs()) / ball.r);
            rolled[i] += (snow.height[i] - rolled[i]) * cover;
        }
    }
    rolled
}

#[cfg(test)]
#[test]
fn fresh_cuts_round_inwards_and_leave_the_track_bare() {
    for width in [460., 950., 1536., 2560.] {
        let mut b = Bank::seeded(71);
        b.height.fill(20.);
        b.ledge.fill(1.);
        let edge = N / 2;
        b.height[edge..].fill(0.);
        let profile = crest(&b, width);
        assert!(profile[edge..].iter().all(|h| *h == 0.));
        assert!(profile[edge - 1] < 9.);
        assert!(profile[N / 4] > 18.);
        assert!(profile[N / 4..edge].windows(2).all(|a| a[0] + 0.01 >= a[1]));
    }
}

/// A paused bank can be expensive at 4K. Reuse its exact geometry until
/// a scoop, snowball, theme, scale or window change invalidates the profile.
#[derive(Clone)]
struct RestingBank {
    supports: Vec<(f32, f32)>,
    height: [f32; N],
    ledge: [f32; N],
    body: Rect,
    rail: Rect,
    dark: bool,
    scale: f32,
    mesh: std::sync::Arc<egui::Mesh>,
}
impl RestingBank {
    fn matches(&self, snow: &Bank, body: Rect, rail: Rect, dark: bool, scale: f32) -> bool {
        self.dark == dark
            && self.body == body
            && self.rail == rail
            && self.scale == scale
            && self.height == snow.height
            && self.ledge == snow.ledge
            && self
                .supports
                .iter()
                .copied()
                .eq(snow.balls.iter().map(|b| (b.x, b.r)))
    }
}

pub(super) fn surface(p: &Painter, snow: &Bank, body: Rect, rail: Rect, dark: bool, moving: bool) {
    if !snow.height.iter().any(|&v| v > 0.01) {
        return;
    }
    let scale = p.ctx().pixels_per_point();
    let id = egui::Id::unique("static_snow_surface");
    if !moving
        && let Some(cache) = p
            .ctx()
            .data(|d| d.get_temp::<std::sync::Arc<RestingBank>>(id))
        && cache.matches(snow, body, rail, dark, scale)
    {
        p.add(egui::Shape::mesh(cache.mesh.clone()));
        return;
    }
    let mut m = egui::Mesh::default();
    let unit = 1. / scale.max(0.5);
    let width = rail.width();
    let profile = crest(snow, width);
    let depth = |t| Bank::sample(&profile, t);
    let n = (width / 1.48).ceil().clamp(80., 2900.) as usize;
    const ROWS: u32 = 10;
    m.reserve_vertices((n + 1) * ROWS as usize);
    m.reserve_triangles(n * 18);
    let snowcap = hex(0xfffefb);
    let sky = if dark { hex(0xc9dce6) } else { hex(0xc0d5e0) };
    let shadow = if dark { hex(0x7796a7) } else { hex(0x81a0ae) };
    let mix = |x: Color32, y: Color32, t: f32| {
        let t = t.clamp(0., 1.);
        let c = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t + 0.5) as u8;
        Color32::from_rgb(c(x.r(), y.r()), c(x.g(), y.g()), c(x.b(), y.b()))
    };
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let x = rail.left() + t * width;
        let (y, corner) = edge(body, x);
        let h = depth(t) * corner;
        // Reduce the *height* near the corners. A transparent curtain here
        // would show a dark diagonal artefact through the ends of the bank.
        let opacity = smooth(h / 0.85);
        let top = y - h;
        let relief = smooth(h / 6.);
        let left = depth(t - 7. / width);
        let right = depth(t + 7. / width);
        let slope = ((left - right) / 8.2).clamp(-1., 1.) * relief;
        let trough = ((left + right - 2. * h) * 0.25).clamp(-1., 1.) * relief * corner;
        let lip = snow.hem(t).min(4.5) * relief * corner;
        let lip_shadow = smooth(lip / 3.45);
        let ledge = (0.32 + h * 0.037 + lip * 0.865).min(4.85) * opacity;
        let hem = y + ledge;
        let thickness = hem - top;
        // One upper-left light. A rising bank exposes white powder while
        // the lee side rolls into a soft hollow. The underside is visible
        // only where fresh snow has curled over the panel.
        let shade = (0.35 + slope * 0.48 + trough * 0.25).clamp(0., 1.);
        let crown = (0.58 - slope * 0.21 - trough * 0.13 - lip_shadow * 0.13).clamp(0.24, 0.82);
        let foot = mix(sky, shadow, 0.09 + 0.44 * lip_shadow + 0.17 * shade);
        let underside = mix(
            mix(snowcap, sky, 0.34 + shade * 0.54),
            foot,
            0.14 + lip_shadow * 0.84,
        );
        let cast = (if dark { 22. } else { 14. }) + lip_shadow * 58.;
        let occlusion = unit * (0.53 + lip_shadow * 1.12);
        let rows = [
            (top - unit * 0.75, Color32::TRANSPARENT),
            (top, snowcap),
            (
                top + thickness * crown * 0.32,
                mix(snowcap, sky, shade * 0.25),
            ),
            (top + thickness * crown, mix(snowcap, sky, shade * 0.66)),
            (
                top + thickness * (crown + (1. - crown) * 0.53),
                mix(snowcap, sky, 0.14 + shade * 0.81),
            ),
            (
                top + thickness * (crown + (1. - crown) * 0.84),
                mix(snowcap, sky, 0.27 + shade * 0.59 + lip_shadow * 0.12),
            ),
            (hem, underside),
            (hem + unit * 0.62, Color32::from_black_alpha(cast as u8)),
            (
                hem + unit * 0.62 + occlusion * 0.6,
                Color32::from_black_alpha((cast * 0.38) as u8),
            ),
            (hem + unit * 0.92 + occlusion, Color32::TRANSPARENT),
        ];
        for (row, (yy, color)) in rows.into_iter().enumerate() {
            m.colored_vertex(pos2(x, yy), color.gamma_multiply(opacity));
            if i > 0 && row > 0 {
                let b = i as u32 * ROWS + row as u32;
                m.add_triangle(b - ROWS - 1, b - ROWS, b);
                m.add_triangle(b - ROWS - 1, b, b - 1);
            }
        }
    }
    let mesh = std::sync::Arc::new(m);
    if !moving {
        let bank = RestingBank {
            supports: snow.balls.iter().map(|b| (b.x, b.r)).collect(),
            height: snow.height,
            ledge: snow.ledge,
            body,
            rail,
            dark,
            scale,
            mesh: mesh.clone(),
        };
        p.ctx()
            .data_mut(|d| d.insert_temp(id, std::sync::Arc::new(bank)));
    }
    p.add(egui::Shape::mesh(mesh));
}

// A small round flake uses an antialiased radial fan. Even sub-pixel far
// flakes retain a soft edge at 100% Windows scale.
fn dot(m: &mut egui::Mesh, center: Pos2, r: f32, c: Color32, unit: f32) {
    let start = m.vertices.len() as u32;
    m.colored_vertex(center, c);
    for i in 0..=12 {
        let v = egui::Vec2::angled(std::f32::consts::TAU * i as f32 / 12.);
        m.colored_vertex(center + v * (r - unit * 0.37).max(0.10), c);
        m.colored_vertex(center + v * (r + unit * 0.64), Color32::TRANSPARENT);
        if i > 0 {
            let end = m.vertices.len() as u32 - 1;
            m.add_triangle(start, end - 3, end - 1);
            m.add_triangle(end - 3, end - 2, end);
            m.add_triangle(end - 3, end, end - 1);
        }
    }
}
pub(super) fn sky(p: &Painter, snow: &Bank, rail: Rect, floor: f32, dark: bool) {
    let unit = 1. / p.ctx().pixels_per_point().max(0.5);
    let mut m = egui::Mesh::default();
    m.reserve_vertices(snow.flakes.len() * if dark { 27 } else { 54 });
    m.reserve_triangles(snow.flakes.len() * if dark { 36 } else { 72 });
    let crystal = |at: Pos2, r: f32, angle: f32, color: Color32| {
        let w = (unit * 0.86).max(0.78);
        for k in 0..6 {
            let arm = egui::Vec2::angled(angle + k as f32 * std::f32::consts::FRAC_PI_3);
            let end = at + arm * r;
            p.line_segment([at, end], Stroke::new(w, color));
            if r > 3.64 && unit < 1.17 {
                let root = at + arm * (r * 0.55);
                let across = arm.rot90() * r * 0.225;
                for side in [-1., 1.] {
                    p.line_segment(
                        [root, root + arm * (0.194 * r) + across * side],
                        Stroke::new(0.72 * w, color),
                    );
                }
            }
        }
    };
    for f in &snow.flakes {
        let h = (1. - f.y) * snow.sky;
        if !(0.0..=snow.sky).contains(&h) {
            continue;
        }
        let at = pos2(rail.left() + f.x * rail.width(), floor - h);
        let fade = smooth(f.y * 5.2);
        let a = fade
            * if dark {
                0.30 + 0.65 * f.depth
            } else {
                0.57 + 0.42 * f.depth
            };
        let r = f.radius * if dark { 1. } else { 1.18 };
        let snowflake = Color32::WHITE.gamma_multiply(a);
        if f.crystal {
            let angle = snow.elapsed * (0.25 + 0.28 * f.depth) + f.phase;
            if !dark {
                crystal(
                    at + vec2(0.28, 0.68),
                    r,
                    angle,
                    hex(0x567e87).gamma_multiply(a * 0.35),
                );
            }
            crystal(at, r, angle, snowflake);
        } else {
            if !dark {
                dot(
                    &mut m,
                    at + vec2(0.15, 0.54),
                    r + 0.25,
                    hex(0x577a82).gamma_multiply(a * (0.12 + f.depth * 0.14)),
                    unit * 1.14,
                );
            }
            dot(&mut m, at, r, snowflake, unit * (1.4 - f.depth * 0.44));
        }
    }
    p.add(egui::Shape::mesh(m));
}

#[test]
fn resting_surface_never_masks_a_scoop_or_reuses_the_wrong_viewport() {
    let mut snow = Bank::default();
    snow.height[12] = 4.;
    let rail = Rect::from_min_size(pos2(0., 0.), egui::vec2(1310., 50.));
    let body = rail.translate(egui::vec2(0., 50.));
    snow.balls.push(super::Snowball {
        x: 0.4,
        r: 5.,
        ..Default::default()
    });
    let cache = RestingBank {
        supports: vec![(0.4, 5.)],
        height: snow.height,
        ledge: snow.ledge,
        body,
        rail,
        dark: true,
        scale: 1.,
        mesh: Default::default(),
    };
    snow.balls[0].x = 0.5;
    assert!(!cache.matches(&snow, body, rail, true, 1.));
    snow.balls[0].x = 0.4;
    snow.balls[0].r = 6.;
    assert!(!cache.matches(&snow, body, rail, true, 1.));
    snow.balls[0].r = 5.;
    assert!(cache.matches(&snow, body, rail, true, 1.));
    assert!(!cache.matches(&snow, body, rail, true, 1.25));
    assert!(!cache.matches(&snow, body, rail, false, 1.));
    assert!(!cache.matches(&snow, body, rail.expand(1.), true, 1.));
    snow.ledge[8] = 0.5;
    assert!(!cache.matches(&snow, body, rail, true, 1.));
    snow.ledge[8] = 0.;
    snow.height[12] = 0.;
    assert!(!cache.matches(&snow, body, rail, true, 1.));
}
