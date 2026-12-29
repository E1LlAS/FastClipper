//! A mesh's vertex opacity also reveals every occluded part of a snowman.
//! Keep normal drawing on the GPU. Only where a figure covers a control,
//! flatten its coloured triangles and mask the overlapping pixels.
use super::*;
use egui::{ColorImage, Mesh, Shape, epaint::Vertex, layers::ShapeIdx};

#[derive(Default)]
pub(super) struct SnowOverlay;

impl egui::Plugin for SnowOverlay {
    fn debug_name(&self) -> &'static str { "Snow overlay" }

    fn on_end_pass(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx();
        let cards = shelves::finish(ctx);
        paint::finish_sky(ctx);
        let root = ui.layer_id();
        let layer = carry_layer();
        let mut figures = Vec::new();
        ctx.graphics(|g| {
            let (Some(over), Some(page)) = (g.get(layer), g.get(root)) else { return };
            for (index, item) in over.all_entries().enumerate() {
                let Shape::Mesh(mesh) = &item.shape else { continue };
                let bounds = mesh.calc_bounds().intersect(item.clip_rect);
                if !bounds.is_positive() { continue; }
                let mut masks = Vec::new();
                for entry in page.all_entries() {
                    if !entry.clip_rect.intersects(bounds) { continue; }
                    // A panel or a large card is a continuous backdrop.
                    // Protect the actual labels, small buttons and images.
                    let rect = match &entry.shape {
                        Shape::Text(text) if text.opacity_factor > 0. => text.visual_bounding_rect(),
                        Shape::Rect(r) if r.fill.a() > 0 && (14.0..=50.).contains(&r.rect.height()) => r.rect,
                        _ => continue,
                    }.intersect(entry.clip_rect);
                    if cards.iter().any(|r| r.contains(rect.center())) { continue; }
                    if rect.intersect(bounds).is_positive() { masks.push(rect); }
                }
                if !masks.is_empty() {
                    figures.push((ShapeIdx(index), mesh.clone(), masks));
                }
            }
        });
        // A resting figure stays in front of the page. Reveal just the
        // actionable control as it acquires pointer or keyboard focus.
        // Do not rasterise the whole bank every frame while idle.
        if ctx.graphics(|g| g.get(figure_layer()).is_some()) {
            let focus = ctx.memory(|m| m.focused());
            let mut ids = ctx.interaction_snapshot(|s| s.contains_pointer.iter().copied().collect::<Vec<_>>());
            if let Some(key) = focus && !ids.contains(&key) { ids.push(key); }
            let controls = ids.into_iter().filter_map(|key| ctx.read_response(key))
                .filter(|r| r.sense.interactive() && r.enabled() && r.layer_id == root
                    && (10.0..=64.).contains(&r.interact_rect.height()))
                .map(|r| r.interact_rect.expand(1.)).collect::<Vec<_>>();
            if !controls.is_empty() {
                let mut resting = Vec::new();
                ctx.graphics(|g| {
                    let Some(front) = g.get(figure_layer()) else { return };
                    for (index, item) in front.all_entries().enumerate() {
                        let Shape::Mesh(mesh) = &item.shape else { continue };
                        let bounds = mesh.calc_bounds().intersect(item.clip_rect);
                        if !bounds.is_positive() || !controls.iter().any(|r| r.intersects(bounds)) { continue; }
                        resting.push((ShapeIdx(index), mesh.clone(), controls.clone()));
                    }
                });
                apply_masks(ctx, figure_layer(), resting);
            }
        }
        apply_masks(ctx, layer, figures);
    }
}

fn apply_masks(ctx: &egui::Context, layer: egui::LayerId,
               figures: Vec<(ShapeIdx, std::sync::Arc<Mesh>, Vec<Rect>)>) {
    for (index, mesh, masks) in figures {
        let (mut image, rect) = flatten(&mesh, ctx.pixels_per_point());
        if !mask_controls(&mut image, rect, &masks) { continue; }
        let texture = ctx.load_texture_cached("snow", id().with((layer, index.0)),
            image, egui::TextureOptions::LINEAR);
        let uv = Rect::from_min_max(Pos2::ZERO, pos2(1., 1.));
        let shape = Shape::image(texture.id(), rect, uv, Color32::WHITE);
        ctx.graphics_mut(|g| {
            g.entry(layer).mutate_shape(index, |s| s.shape = shape);
        });
    }
}

// Feather inside the control. Use the union, so a label on a button never
// cuts through the snow twice. A transparent corner of the bounding box
// does not justify replacing the original mesh with a texture.
fn mask_controls(image: &mut ColorImage, bounds: Rect, controls: &[Rect]) -> bool {
    let [w, h] = image.size;
    let scale = w as f32 / bounds.width();
    let mut mask = vec![255_u8; w * h];
    let mut touched = false;
    for rect in controls {
        let min = (rect.min - bounds.min) * scale;
        let max = (rect.max - bounds.min) * scale;
        for y in min.y.floor() as usize..(max.y.ceil() as usize).min(h) {
            let py = y as f32 + 0.5;
            let dy = (py - min.y).min(max.y - py);
            for x in min.x.floor() as usize..(max.x.ceil() as usize).min(w) {
                let i = y * w + x;
                if image.pixels[i].a() == 0 { continue; }
                let px = x as f32 + 0.5;
                let edge = (px - min.x).min(max.x - px).min(dy);
                if edge <= 0. { continue; }
                let depth = (edge / (1.35 * scale)).min(1.);
                mask[i] = mask[i].min((255. - 205. * depth) as u8);
                touched = true;
            }
        }
    }
    if touched {
        for (pixel, alpha) in image.pixels.iter_mut().zip(mask) {
            if alpha != 255 { *pixel = pixel.gamma_multiply_u8(alpha); }
        }
    }
    touched
}

fn edge(a: Vertex, b: Vertex, y: f32) -> (f32, Color32) {
    let t = (y - a.pos.y) / (b.pos.y - a.pos.y);
    (a.pos.x + (b.pos.x - a.pos.x) * t, a.color.lerp_to_gamma(b.color, t))
}

// Half-open scanlines sample pixel centres. Adjacent triangles share the
// same edge in the same direction, so a seam never blends twice.
fn flatten(mesh: &Mesh, ppp: f32) -> (ColorImage, Rect) {
    let bounds = mesh.calc_bounds();
    let size = bounds.size();
    let scale = ppp.min(720. / size.x.max(size.y)).min((160_000. / bounds.area()).sqrt());
    let origin = (bounds.min * scale).floor() - vec2(1., 1.);
    let dims = (bounds.max * scale).ceil() - origin + vec2(1., 1.);
    let (w, h) = (dims.x as usize, dims.y as usize);
    let mut image = ColorImage::filled([w, h], Color32::TRANSPARENT);
    let at = |i: u32| {
        let mut v = mesh.vertices[i as usize];
        v.pos = v.pos * scale - origin.to_vec2();
        v
    };
    let start = |x: f32| (x - 0.5).ceil() as usize;
    for tri in mesh.indices.chunks_exact(3) {
        let mut vertices = [at(tri[0]), at(tri[1]), at(tri[2])];
        vertices.sort_unstable_by(|a, b| a.pos.y.total_cmp(&b.pos.y));
        let [a, b, c] = vertices;
        for (top, bottom) in [(a, b), (b, c)] {
            for y in start(top.pos.y)..start(bottom.pos.y).min(h) {
                let sy = y as f32 + 0.5;
                let mut left = edge(a, c, sy);
                let mut right = edge(top, bottom, sy);
                if left.0 > right.0 { std::mem::swap(&mut left, &mut right); }
                let x0 = start(left.0);
                let x1 = start(right.0).min(w);
                if x0 >= x1 { continue; }
                let span = &mut image.pixels[y * w + x0..y * w + x1];
                if left.1 == right.1 && left.1.a() == 255 {
                    span.fill(left.1);
                    continue;
                }
                let step = (right.0 - left.0).recip();
                for (i, dst) in span.iter_mut().enumerate() {
                    let t = ((x0 + i) as f32 + 0.5 - left.0) * step;
                    let src = left.1.lerp_to_gamma(right.1, t);
                    *dst = if src.a() == 255 { src } else { dst.blend(src) };
                }
            }
        }
    }
    (image, Rect::from_min_size(origin / scale, dims / scale))
}

#[test]
fn moving_figure_is_drawn_once_and_faded_only_near_controls() {
    let ctx = egui::Context::default();
    ctx.plugin_or_default::<SnowOverlay>();
    for (x, overlaps) in [(360., false), (258., false), (200., true)] {
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let p = ui.painter();
            let at = pos2(x, 180.);
            p.rect_filled(Rect::from_center_size(at, vec2(56., 24.)), 3, Color32::BLUE);
            figure::carried(p, Snowball::stack(0.5, &[22., 15., 11.]), pos2(200., 200.), None, true);
        });
        // Headless pass: acknowledge new and evicted texture data before
        // checking shapes, including if an assertion subsequently fails.
        out.textures_delta.clear();
        let meshes = out.shapes.iter().filter_map(|s| {
            if let Shape::Mesh(m) = &s.shape { Some(m) } else { None }
        }).collect::<Vec<_>>();
        assert_eq!(meshes.len(), 1);
        assert_eq!(meshes[0].texture_id != egui::TextureId::default(), overlaps);
        if overlaps {
            assert_eq!(meshes[0].vertices.len(), 4);
            assert!(meshes[0].vertices.iter().all(|v| v.color == Color32::WHITE));
        }
    }
}

#[test]
fn only_covered_pixels_fade_even_when_text_and_button_overlap() {
    let bounds = Rect::from_min_size(pos2(500., 320.), vec2(100., 110.));
    let button = Rect::from_min_size(pos2(536., 380.), vec2(48., 24.));
    let text = button.shrink(5.);
    for scale in [1, 2] {
        let mut image = ColorImage::filled([100 * scale, 110 * scale], Color32::WHITE);
        image[(35 * scale, 35 * scale)] = Color32::RED;
        assert!(mask_controls(&mut image, bounds, &[button, text]));
        assert_eq!(image[(35 * scale, 35 * scale)], Color32::RED);
        assert_eq!(image[(34 * scale, 77 * scale)], Color32::WHITE);
        assert_eq!(image[(46 * scale, 71 * scale)].a(), 50);
        let mut blank = ColorImage::filled(image.size, Color32::TRANSPARENT);
        assert!(!mask_controls(&mut blank, bounds, &[button]));
    }
}

#[test]
fn flatten_keeps_hidden_layers_hidden_and_shared_edges_clean() {
    let mut mesh = Mesh::default();
    let rect = Rect::from_min_size(Pos2::ZERO, vec2(24., 24.));
    mesh.add_colored_rect(rect, Color32::BLACK);
    mesh.add_colored_rect(rect.shrink(2.), Color32::WHITE);
    let wash = Color32::RED.gamma_multiply(0.3);
    mesh.add_colored_rect(rect.shrink(2.), wash);
    let (image, bounds) = flatten(&mesh, 1.);
    assert_eq!(bounds, rect.expand(1.));
    for y in 0..26 {
        for x in 0..26 {
            let d = x.min(25 - x).min(y.min(25 - y));
            let expected = match d {
                0 => Color32::TRANSPARENT,
                1 | 2 => Color32::BLACK,
                _ => Color32::WHITE.blend(wash),
            };
            assert_eq!(image[(x, y)], expected);
        }
    }
}

#[test]
fn resting_snow_reveals_only_an_active_control() {
    let ctx = egui::Context::default();
    ctx.plugin_or_default::<SnowOverlay>();
    let at = pos2(200., 180.);
    for (pos, focus, reveal) in [(pos2(45., 80.), false, false), (at, false, true),
                                (pos2(45., 80.), false, false), (pos2(45., 80.), true, true)] {
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::PointerMoved(pos));
        let mut out = ctx.run_ui(input, |ui| {
            let rect = Rect::from_center_size(at, vec2(56., 24.));
            let resp = ui.interact(rect, ui.scope_id().with("test-menu"), egui::Sense::click());
            if focus { resp.request_focus(); }
            ui.painter().rect_filled(rect, 3, Color32::BLUE);
            let mut mesh = Mesh::default();
            mesh.add_colored_rect(rect.expand(14.), Color32::WHITE);
            ui.ctx().layer_painter(figure_layer()).add(Shape::mesh(mesh));
        });
        out.textures_delta.clear();
        let texture = out.shapes.iter().find_map(|s| match &s.shape {
            Shape::Mesh(m) => Some(m.texture_id), _ => None,
        }).unwrap();
        assert_eq!(texture != egui::TextureId::default(), reveal, "{pos:?} focus={focus}");
    }
}
