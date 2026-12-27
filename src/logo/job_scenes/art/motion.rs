use super::*;

const INK: Color32 = Color32::from_rgb(35, 32, 49);
const WIND: Color32 = Color32::from_rgb(166, 230, 249);

fn shape_contains(body: Silhouette, point: Pos2) -> bool {
    if !body.0.contains(point) {
        return false;
    }
    let (left, right) = rounded_span(body, point.y);
    (left..=right).contains(&point.x)
}

fn row_outside(palm: Silhouette, body: Option<Silhouette>, y: f32) -> [(f32, f32); 2] {
    let (l, r) = rounded_span(palm, y);
    let Some(body) = body else { return [(l, r), (r, r)] };
    let (a, b) = rounded_span(body, y);
    [(l, a.clamp(l, r)), (b.clamp(l, r), r)]
}

fn palm_contour(body: Color32, preferred: Color32) -> Color32 {
    let luma = |c: Color32| {
        let c = egui::Rgba::from(c);
        0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b()
    };
    let (a, b) = (luma(body), luma(preferred));
    if (a.max(b) + 0.05) / (a.min(b) + 0.05) >= 3. {
        preferred
    } else if a > 0.179 {
        INK
    } else {
        Color32::WHITE
    }
}

/// Joint scene kept unchanged. Working poses use the small gripping palm below.
pub(super) fn palm(painter: &Painter, body: Silhouette, p: &Pal, c: Pos2, size: f32) {
    palm_shape(painter,body,p,c,Vec2::splat(size),(size * 0.28).round().max(1.) as u8);
}

fn phone_palm(painter: &Painter, body: Silhouette, p: &Pal, c: Pos2, size: f32, visibility: f32) {
    let dim = vec2(0.145, 0.177) * size * visibility;
    let radius = (size * visibility * 0.051).round().max(1.) as u8;
    palm_shape(painter,body,p,c,dim,radius);
}

/// The detached phone-scene block, cut out wherever its fill would obscure
/// the real rounded body. Only the overlapping perimeter gets an outline.
fn palm_shape(painter: &Painter, body: Silhouette, p: &Pal, c: Pos2, dim: Vec2, radius: u8) {
    if dim.x < 1. { return; }
    let size = dim.x;
    let fill = mix(p.logo, Color32::WHITE, 0.18);
    let rect = Rect::from_center_size(c, dim);
    if crate::w::paint_glass_mascot(painter, p, rect, radius as f32) { return; }
    let palm = (rect, radius);
    if hand_overlap(palm, body, 0.).is_empty() {
        painter.rect_filled(rect, radius, fill);
        return;
    }

    let mut mesh = egui::epaint::Mesh::default();
    let ranges = [rect.top(), body.0.top().clamp(rect.top(), rect.bottom()),
        body.0.bottom().clamp(rect.top(), rect.bottom()), rect.bottom()];
    for ys in ranges.windows(2).filter(|ys| ys[1] > ys[0]) {
        let over = body.0.y_range().contains((ys[0] + ys[1]) * 0.5).then_some(body);
        let steps = ((ys[1] - ys[0]) * 1.6).ceil().clamp(2., 32.) as usize;
        let mut y0 = ys[0];
        let mut rows0 = row_outside(palm, over, y0);
        for i in 1..=steps {
            let y1 = lerp(ys[0], ys[1], i as f32 / steps as f32);
            let rows1 = row_outside(palm, over, y1);
            for ((l0, r0), (l1, r1)) in rows0.into_iter().zip(rows1) {
                if r0 <= l0 && r1 <= l1 {
                    continue;
                }
                let index = mesh.vertices.len() as u32;
                for at in [pos2(l0, y0), pos2(r0, y0), pos2(l1, y1), pos2(r1, y1)] {
                    mesh.colored_vertex(at, fill);
                }
                mesh.add_triangle(index, index + 1, index + 2);
                mesh.add_triangle(index + 1, index + 3, index + 2);
            }
            y0 = y1;
            rows0 = rows1;
        }
    }
    if !mesh.is_empty() {
        painter.add(Shape::mesh(mesh));
    }

    // Only the part of the palm perimeter on the body becomes a visible
    // outline. An outside-only palm has no dark cuff, arm or extra geometry.
    let rr = (radius as f32).min(rect.width().min(rect.height()) * 0.5);
    let mut path = Vec::with_capacity(25);
    for (q, (x, y)) in [(-1., -1.), (1., -1.), (1., 1.), (-1., 1.)].into_iter().enumerate() {
        let origin = c + vec2(x * (rect.width() * 0.5 - rr), y * (rect.height() * 0.5 - rr));
        for n in 0..=5 {
            let angle = std::f32::consts::PI + (q as f32 + n as f32 / 5.) * std::f32::consts::FRAC_PI_2;
            path.push(origin + vec2(angle.cos(), angle.sin()) * rr);
        }
    }
    path.push(path[0]);
    let stroke = Stroke::new((size * 0.13).clamp(0.9, 2.), palm_contour(p.logo, p.logo_eyes));
    let mut run = Vec::new();
    for segment in path.windows(2) {
        let [a, b] = [segment[0], segment[1]];
        let pieces = (a.distance(b) * 2.).ceil().max(1.) as usize;
        for i in 0..pieces {
            let from = a.lerp(b, i as f32 / pieces as f32);
            let to = a.lerp(b, (i + 1) as f32 / pieces as f32);
            if shape_contains(body, from.lerp(to, 0.5)) {
                if run.is_empty() { run.push(from); }
                run.push(to);
            } else if !run.is_empty() {
                painter.add(Shape::line(std::mem::take(&mut run), stroke));
            }
        }
    }
    if !run.is_empty() {
        painter.add(Shape::line(run, stroke));
    }
}

pub(super) fn acting(_:Scene, _:f32) -> Option<Acting> {None}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phone_profile_is_rounded_rectangle_and_body_removes_only_overlapping_fill() {
        let palm=(Rect::from_min_max(pos2(0.,0.),pos2(10.,10.)),2);
        let body=(Rect::from_min_max(pos2(-8.,-2.),pos2(6.,12.)),3);
        assert!(shape_contains(body,pos2(2.,5.)));
        assert!(!shape_contains(body,pos2(8.,5.)));
        assert_eq!(row_outside(palm,Some(body),5.),[(0.,0.),(6.,10.)]);
        assert_eq!(row_outside(palm,Some(body),10.)[1].0,6.-(3.-8_f32.sqrt()));
        assert_eq!(row_outside(palm,None,5.),[(0.,10.),(10.,10.)]);
        assert_eq!(palm_contour(Color32::from_rgb(240,241,245),Color32::WHITE),INK);
    }

}
