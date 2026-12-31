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
    for &b in &snow.balls {
        if b.shelf.is_some() { continue; }
        let ball = snow.visible(b, width);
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
                .eq(snow.balls.iter().map(|&b| (b.x, snow.visible(b, rail.width()).r)))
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
        // A little sky caught in the crest separates white snow from the
        // morning panel. Keep it close to the ridge even in a deep drift.
        let shoulder = thickness * crown;
        let (crest_ink, crest_width) = if dark {
            (snowcap, shoulder * 0.32)
        } else {
            let blue = mix(hex(0xaacbdf), hex(0x739bb9), shade * 0.86);
            (mix(sky, blue, 0.44 + relief * 0.56), (unit + 0.84 * relief).min(shoulder * 0.80))
        };
        let rows = [
            (top - unit * 0.75, Color32::TRANSPARENT),
            (top, crest_ink),
            (
                top + crest_width,
                mix(snowcap, sky, shade * 0.25),
            ),
            (top + shoulder, mix(snowcap, sky, shade * 0.66)),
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
            supports: snow.balls.iter().map(|&b| (b.x, snow.visible(b, rail.width()).r)).collect(),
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

// The native atlas uses 36 px cells, thirty angles over a sixth of a turn and
// two line weights. A narrow, analytic coverage ramp preserves the forks
// at 1× without averaging the core into the transparent space between arms.
const POSES: usize = 30;
const PITCH: usize = 64;
const SHEET: usize = PITCH * 8;
const DOT: usize = POSES * 2;

fn tile_center(i: usize) -> Pos2 {
    pos2((i % 8 * PITCH + PITCH / 2) as f32, (i / 8 * PITCH + PITCH / 2) as f32)
}

fn crystal_sheet() -> std::sync::Arc<egui::ColorImage> {
    use std::sync::{Arc, OnceLock};
    static IMAGE: OnceLock<Arc<egui::ColorImage>> = OnceLock::new();
    IMAGE.get_or_init(|| {
        let mut image = egui::ColorImage::filled([SHEET, SHEET], Color32::TRANSPARENT);
        for tile in 0..DOT + 2 {
            let at = tile_center(tile);
            let angle = std::f32::consts::FRAC_PI_3 * (tile % POSES) as f32 / POSES as f32;
            let axes: [egui::Vec2; 6] = std::array::from_fn(|i|
                egui::Vec2::angled(angle + i as f32 * std::f32::consts::FRAC_PI_3));
            let fine = tile >= POSES;
            for y in 0..36 {
                for x in 0..36 {
                    let p = vec2(x as f32 - 17.5, y as f32 - 17.5);
                    let edge = if tile >= DOT {
                        let radius = if tile == DOT { 4. } else { 12. };
                        radius - p.length()
                    } else {
                        // Fold onto the closest of six arms. The absolute
                        // ordinate mirrors each fork about that arm.
                        let u = axes.iter().map(|&v| p.dot(v)).fold(0_f32, f32::max);
                        let v = (p.length_sq() - u * u).max(0.).sqrt();
                        let branch = |root, end, rise| {
                            let a = vec2(u - root, v);
                            let b = vec2(end - root, rise);
                            (a - b * (a.dot(b) / b.length_sq()).clamp(0., 1.)).length_sq()
                        };
                        let mut d = (v * v + (u - 15.).max(0.).powi(2)).min(branch(8., 11.9, 4.));
                        if fine { d = d.min(branch(4., 6.6, 2.8)); }
                        let width = if fine { 3.12 } else { 3.36 };
                        0.5 * width - d.sqrt()
                    };
                    let coverage = if tile >= DOT { 2.5 } else { 1.6 };
                    let alpha = ((edge / coverage + 0.5).clamp(0., 1.) * 255.).round() as u8;
                    image[(at.x as usize + x - 18, at.y as usize + y - 18)] = Color32::from_white_alpha(alpha);
                }
            }
        }
        Arc::new(image)
    }).clone()
}

fn snow_texture(ctx: &egui::Context) -> egui::TextureHandle {
    let key = id().with("crystal-sheet");
    if let Some(texture) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(key)) {
        return texture;
    }
    // A flake is only a few screen pixels wide. Sampling a generated mip
    // level blends the arms into a grey disk. Filter only at the base level.
    let options = egui::TextureOptions::LINEAR;
    let texture = ctx.load_texture("winter-crystals", crystal_sheet(), options);
    ctx.data_mut(|d| d.insert_temp(key, texture.clone()));
    texture
}

fn crystal_pose(f: &fall::Flake, now: f32) -> usize {
    use std::f32::consts::PI;
    let direction = if f.phase < PI { -1. } else { 1. };
    let near = (3. * f.depth - 2.).clamp(0., 1.);
    let phase = f.phase + now * (0.087 + 0.349 * near) * direction + f.spin;
    let frame = (phase * (POSES * 3) as f32 / PI).floor() as i32;
    frame.rem_euclid(POSES as i32) as usize + if f.depth > 0.86 { POSES } else { 0 }
}

// A distant flake is a soft dot. In the transition band, trade the
// dot's area for a small six-armed crystal without a jump in diameter.
fn flake_style(f: &fall::Flake) -> (f32, f32, f32) {
    let near = ((f.speed() - 54.) / 15.).clamp(0., 1.);
    let mix = (2. * near).min(1.);
    let dot_radius = f.speed() / 36. * (1. - mix).sqrt();
    (dot_radius, 3. + 7.5 * near, mix)
}

// This pass is purely decorative. One topmost mesh covers the whole
// viewport, even over foreground menus and tooltips, with no widget hitbox.
#[derive(Clone)]
struct PendingSky {
    pass: u64,
    flakes: Vec<fall::Flake>,
    span: f32,
    elapsed: f32,
    rail: Rect,
    floor: f32,
    dark: bool,
}

pub(super) fn sky(p: &Painter, snow: &Bank, rail: Rect, floor: f32, dark: bool) {
    let sky = PendingSky {
        pass: p.ctx().cumulative_pass_nr(),
        flakes: snow.flakes.clone(),
        span: snow.span,
        elapsed: snow.elapsed,
        rail, floor, dark,
    };
    let key = id().with(("sky", p.ctx().viewport_id()));
    p.ctx().data_mut(|d| d.insert_temp(key, Some(sky)));
}

pub(super) fn finish_sky(ctx: &egui::Context) {
    let key = id().with(("sky", ctx.viewport_id()));
    let Some(snow) = ctx.data_mut(|d| d.remove_temp::<Option<PendingSky>>(key)).flatten() else { return };
    if snow.pass != ctx.cumulative_pass_nr() { return; }
    let (dark, rail, floor) = (snow.dark, snow.rail, snow.floor);
    let unit = 1. / ctx.pixels_per_point().max(0.5);
    let texture = snow_texture(ctx);
    let mut mesh = egui::Mesh::with_texture(texture.id());
    let quads = snow.flakes.len() * 5 / 4;
    mesh.reserve_vertices(quads * 4);
    mesh.reserve_triangles(quads * 2);
    let (ink, dots, crystals) = if dark { (hex(0xf1f8ff), 0.58, 0.89) }
        else { (hex(0x638db0), 0.48, 0.78) };
    for f in &snow.flakes {
        let at = pos2(rail.left() + f.x * rail.width(), floor - (1. - f.y) * snow.span);
        let (r, size, mix) = flake_style(f);
        let extent = if mix > 0. { size * 0.5 } else { r };
        if !rail.expand(extent + unit).contains(at) { continue; }
        let mut sprite = |tile, width, opacity| {
            let tx = if tile == DOT { 16. } else { 36. };
            let uv = Rect::from_center_size(tile_center(tile) / SHEET as f32,
                egui::Vec2::splat(tx / SHEET as f32));
            let quad = Rect::from_center_size(at, egui::Vec2::splat(width));
            mesh.add_rect_with_uv(quad, uv, ink.gamma_multiply(opacity));
        };
        if mix > 0. { sprite(crystal_pose(f, snow.elapsed), size, crystals * mix); }
        if r > 0. {
            if r < 2. * unit { sprite(DOT, 4. * r, dots); }
            else { sprite(DOT + 1, 3. * r, dots); }
        }
    }
    if mesh.vertices.is_empty() { return; }
    let clip = rail.intersect(ctx.content_rect());
    ctx.graphics_mut(|g| {
        // Keep the decorative group distinct from images that protect
        // their own controls when a snowman is dragged across the page.
        g.entry(egui::LayerId::new(egui::Order::TOP, id().with("flakes"))).add(clip, egui::Shape::Vec(vec![egui::Shape::mesh(mesh)]));
    });
}

#[test]
fn study_sheet_has_six_forked_arms_and_two_distinct_profiles() {
    let image = crystal_sheet();
    assert!(std::sync::Arc::ptr_eq(&image, &crystal_sheet()));
    let alpha = |tile: usize, x: i32, y: i32| {
        let c = tile_center(tile);
        image[((c.x as i32 + x) as usize, (c.y as i32 + y) as usize)].a()
    };
    for tile in [0, POSES] {
        for i in 0..6 {
            let tip = egui::Vec2::angled(i as f32 * std::f32::consts::FRAC_PI_3) * 14.;
            assert!(alpha(tile, tip.x.floor() as i32, tip.y.floor() as i32) > 200);
        }
        assert!(alpha(tile, 11, 3) > 220);
        assert_eq!(alpha(tile, 17, 0), 0);
    }
    assert_eq!(alpha(0, 6, 2), 0);
    assert!(alpha(POSES, 6, 2) > 220);
    let mut f = fall::Flake { depth: 2. / 3., phase: 0.1, ..Default::default() };
    assert_eq!(flake_style(&f), (1.5, 3., 0.));
    f.depth = 0.75;
    let (dot, diameter, mix) = flake_style(&f);
    assert!(dot > 1. && dot < 1.2 && diameter == 4.875 && mix == 0.5);
    f.depth = 1.;
    assert_eq!(flake_style(&f), (0., 10.5, 1.));
    f.depth = 0.75;
    assert!(crystal_pose(&f, 1.) > 10);
    f.depth = 0.861;
    assert_eq!(crystal_pose(&f, 0.), POSES + 2);
    f.phase += std::f32::consts::PI;
    assert!(crystal_pose(&f, 0.3) > POSES + 2);
}

#[test]
fn flakes_pass_in_front_of_text_controls_and_footer_in_both_themes() {
    let rail = Rect::from_min_size(Pos2::ZERO, vec2(1000., 690.));
    for dark in [true, false] {
        let ctx = egui::Context::default();
        ctx.plugin_or_default::<super::composite::SnowOverlay>();
        let mut snow = Bank::seeded(109);
        snow.span = rail.height();
        for y in [331., 338., 345., 352., 359.] {
            snow.flakes = [(350., y), (500., y), (500., 654.)].map(|(x, y)|fall::Flake {
                x:x/rail.width(), y:y/rail.height(), depth:0.9, ..Default::default()
            }).to_vec();
            let raw = egui::RawInput { screen_rect: Some(rail), ..Default::default() };
            let mut out = ctx.run_ui(raw, |ui| {
                let p = ui.painter();
                sky(p, &snow, rail, rail.bottom(), dark);
                p.rect_filled(rail.shrink(80.), 6., Color32::DARK_GRAY);
                p.rect_filled(Rect::from_center_size(rail.center(),vec2(180.,32.)), 8., Color32::BLACK);
                p.text(rail.center(), egui::Align2::CENTER_CENTER, "Font / Auto",
                    egui::FontId::proportional(16.), Color32::WHITE);
                for order in [egui::Order::Foreground,egui::Order::Tooltip] {
                    let top=ctx.layer_painter(egui::LayerId::new(order,id().with(order)));
                    top.text(rail.center(),egui::Align2::CENTER_CENTER,"Dialog / Tooltip",
                        egui::FontId::proportional(14.),Color32::WHITE);
                }
                let area=Rect::from_center_size(pos2(500.,654.), vec2(320.,22.));
                super::status_painter(ui,area,Color32::DARK_GRAY).text(area.center(),
                    egui::Align2::CENTER_CENTER,"Video folder / FastClipper",egui::FontId::proportional(14.),Color32::WHITE);
            });
            out.textures_delta.clear();
            let label = out.shapes.iter().rposition(|s| matches!(&s.shape, egui::Shape::Text(_))).unwrap();
            let (index, mesh) = out.shapes.iter().enumerate().find_map(|(i, s)| {
                let egui::Shape::Vec(shapes) = &s.shape else { return None };
                let [egui::Shape::Mesh(mesh)] = shapes.as_slice() else { return None };
                Some((i, mesh))
            }).unwrap();
            assert!(index > label, "a label covers the snow");
            assert_eq!(mesh.vertices.len(), 12);
            assert_eq!(mesh.indices.len(), 18);
            let ink = mesh.vertices[0].color;
            assert!(ink.a() > 0);
            for (verts,(x,y)) in mesh.vertices.chunks_exact(4).zip([(350.,y),(500.,y),(500.,654.)]) {
                let bounds=Rect::from_points(&verts.iter().map(|v| v.pos).collect::<Vec<_>>());
                assert!(bounds.center().distance(pos2(x,y)) < 0.01);
                assert!(verts.iter().all(|v|v.color==ink), "snow dimmed over the text");
            }
            assert_eq!(out.shapes[index].clip_rect, rail);
        }
    }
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
