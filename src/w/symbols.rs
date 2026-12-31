//! Small, articulated symbols. Geometry stays in a 24-unit design square.
//! The caller owns input, time and the fixed layout slot. No new hit targets.
use egui::{Color32, Painter, Pos2, Shape, Stroke, emath::Rot2, vec2};

mod actions;
mod editor;
mod navigation;
mod utilities;

type Pt = (f32, f32);

#[inline]
fn ease(t: f32) -> f32 {
    let v = t.clamp(0., 1.);
    v * v * (3. - 2. * v)
}
#[inline]
fn part(t: f32, start: f32, end: f32) -> f32 {
    ease((t - start) / (end - start))
}
#[inline]
fn pulse(t: f32) -> f32 {
    ease(1. - (2. * t - 1.).abs())
}
#[inline]
fn turn((x, y): Pt, (cx, cy): Pt, degrees: f32) -> Pt {
    let (sn, cs) = degrees.to_radians().sin_cos();
    (
        cx + (x - cx) * cs - (y - cy) * sn,
        cy + (x - cx) * sn + (y - cy) * cs,
    )
}

#[derive(Clone, Copy)]
struct Pen<'a> {
    painter: &'a Painter,
    center: Pos2,
    scale: f32,
    rotation: Rot2,
    stroke: Stroke,
}

impl Pen<'_> {
    #[inline]
    fn xy(&self, (x, y): Pt) -> Pos2 {
        self.center + self.rotation * (vec2(x - 12., y - 12.) * self.scale)
    }
    fn shift(&self, x: f32, y: f32) -> Self {
        Self {
            center: self.xy((12. + x, 12. + y)),
            ..*self
        }
    }
    fn turn(&self, pivot: Pt, degrees: f32) -> Self {
        let around = self.xy(pivot);
        let r = Rot2::from_angle(degrees.to_radians());
        Self {
            center: around + r * (self.center - around),
            rotation: r * self.rotation,
            ..*self
        }
    }
    fn fade(&self, opacity: f32) -> Self {
        Self {
            stroke: Stroke::new(
                self.stroke.width,
                self.stroke.color.gamma_multiply(opacity.clamp(0., 1.)),
            ),
            ..*self
        }
    }
    fn weight(&self, factor: f32) -> Self {
        Self {
            stroke: Stroke::new(self.stroke.width * factor, self.stroke.color),
            ..*self
        }
    }
    // Give open strokes caps in design space. Egui joins closed shapes
    // itself. Narrow divider lines and fades keep the original ink coverage.
    fn caps(&self, a: Pt, b: Pt) {
        if self.stroke.width < 0.78 || self.stroke.color.a() < 128 {
            return;
        }
        let r = self.stroke.width * 0.50;
        for end in [a, b] {
            self.painter
                .circle_filled(self.xy(end), r, self.stroke.color);
        }
    }
    // Corners are rounded in the 24-unit drawing, before the DPI transform.
    // A short segment may give up at most 46% to either neighbour.
    fn contour(&self, points: &[Pt], closed: bool, trim: f32) -> Vec<Pos2> {
        let n = points.len();
        let divisions = if self.scale > 1.16 { 5 } else { 3 };
        let mut line = Vec::with_capacity(n * (divisions + 1));
        for (i, &here) in points.iter().enumerate() {
            let at = self.xy(here);
            if trim <= 0. || !closed && (i == 0 || i + 1 == n) {
                line.push(at);
                continue;
            }
            let a = self.xy(points[(i + n - 1) % n]) - at;
            let b = self.xy(points[(i + 1) % n]) - at;
            let (la, lb) = (a.length(), b.length());
            let cut = (trim * self.scale).min(0.46 * la.min(lb));
            if cut < 0.09 || a.dot(b) < -0.991 * la * lb {
                if line.last() != Some(&at) {
                    line.push(at);
                }
                continue;
            }
            let start = a * (cut / la);
            let end = b * (cut / lb);
            for j in 0..=divisions {
                let t = j as f32 / divisions as f32;
                line.push(at + start * ((1. - t) * (1. - t)) + end * (t * t));
            }
        }
        line
    }
    fn line(&self, a: Pt, b: Pt) {
        if self.stroke.is_empty() || a == b {
            return;
        }
        self.caps(a, b);
        self.painter
            .line_segment([self.xy(a), self.xy(b)], self.stroke);
    }
    fn path(&self, points: &[Pt]) {
        self.soft(points, 0.82);
    }
    fn soft(&self, points: &[Pt], trim: f32) {
        if self.stroke.is_empty() || points.len() < 2 {
            return;
        }
        self.caps(points[0], points[points.len() - 1]);
        self.painter
            .add(Shape::line(self.contour(points, false, trim), self.stroke));
    }
    fn looped(&self, points: &[Pt]) {
        self.outline(points, 1.32);
    }
    fn outline(&self, points: &[Pt], trim: f32) {
        if self.stroke.is_empty() || points.len() < 3 {
            return;
        }
        self.painter.add(Shape::closed_line(
            self.contour(points, true, trim),
            self.stroke,
        ));
    }
    // Only convex contours may be passed to egui's triangle fan.
    fn solid(&self, points: &[Pt], trim: f32) {
        if self.stroke.color.a() == 0 || points.len() < 3 {
            return;
        }
        self.painter.add(Shape::convex_polygon(
            self.contour(points, true, trim),
            self.stroke.color,
            Stroke::NONE,
        ));
    }
    fn polygon(&self, points: &[Pt]) {
        self.solid(points, 0.58);
    }
    fn circle(&self, center: Pt, radius: f32) {
        if !self.stroke.is_empty() && radius > 0. {
            self.painter
                .circle_stroke(self.xy(center), radius * self.scale, self.stroke);
        }
    }
    fn dot(&self, center: Pt, radius: f32) {
        if self.stroke.color.a() != 0 && radius > 0. {
            self.painter
                .circle_filled(self.xy(center), radius * self.scale, self.stroke.color);
        }
    }
    fn rect(&self, x: f32, y: f32, w: f32, h: f32, radius: f32) {
        self.panel(x, y, w, h, radius, 0.);
    }
    // Independent horizontal and vertical radii keep narrow capsules smooth.
    fn panel(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, fill: f32) {
        if self.stroke.is_empty() || w <= 0. || h <= 0. {
            return;
        }
        let side = w.min(h);
        let r = if radius > 0. {
            radius.max((0.245 * side).min(3.55))
        } else {
            0.
        };
        let r = r.min(side * 0.5);
        if r < 0.01 {
            self.outline(&[(x, y), (x + w, y), (x + w, y + h), (x, y + h)], 0.);
            return;
        }
        // Four chords per quadrant, meeting the straight sections tangentially.
        let mut line = Vec::with_capacity(20);
        for (a, b, dx, dy) in [
            (x + w - r, y + r, 0., -r),
            (x + w - r, y + h - r, r, 0.),
            (x + r, y + h - r, 0., r),
            (x + r, y + r, -r, 0.),
        ] {
            for (cs, sn) in [
                (1., 0.),
                (0.9238795, 0.3826834),
                (0.70710677, 0.70710677),
                (0.3826834, 0.9238795),
                (0., 1.),
            ] {
                let p = self.xy((a + dx * cs - dy * sn, b + dx * sn + dy * cs));
                if line
                    .last()
                    .is_none_or(|q: &Pos2| q.distance_sq(p) > 0.00001)
                {
                    line.push(p);
                }
            }
        }
        if line[0].distance_sq(*line.last().unwrap()) < 0.00001 {
            line.pop();
        }
        let tint = self.fade(fill).stroke.color;
        if tint.a() > 0 {
            self.painter
                .add(Shape::convex_polygon(line.clone(), tint, Stroke::NONE));
        }
        self.painter.add(Shape::closed_line(line, self.stroke));
    }
    // All transport arrows use the same three curved corners.
    fn play(&self, back: f32, tip: f32, y: f32, h: f32, fill: f32) {
        let face = [(back, y - h), (tip, y), (back, y + h)];
        let trim = (h * 0.31).clamp(0.68, 2.52);
        if fill > 0. {
            self.fade(fill).solid(&face, trim);
        }
        self.outline(&face, trim);
    }

    fn arc(&self, (x, y): Pt, r: f32, start: f32, end: f32) {
        let span = end - start;
        if r <= 0. || self.stroke.is_empty() || span.abs() < 0.01 {
            return;
        }
        if span.abs() >= 359.999 {
            self.circle((x, y), r);
            return;
        }
        let start_pt = turn((x + r, y), (x, y), start);
        self.caps(start_pt, turn((x + r, y), (x, y), end));
        let n = (span.abs() * (r * self.scale).sqrt() / 44.)
            .ceil()
            .clamp(2., 96.) as usize;
        let points = (0..=n)
            .map(|i| {
                let (sn, cs) = (start + span * (i as f32 / n as f32))
                    .to_radians()
                    .sin_cos();
                self.xy((x + r * cs, y + r * sn))
            })
            .collect();
        self.painter.add(Shape::line(points, self.stroke));
    }
    fn cubic(&self, a: Pt, b: Pt, c: Pt, d: Pt) {
        if self.stroke.is_empty() {
            return;
        }
        self.caps(a, d);
        // Fixed subdivision avoids adaptive flattening artefacts at small sizes.
        let n = (8. * self.scale.sqrt()).ceil().clamp(6., 24.) as usize;
        let points = (0..=n)
            .map(|i| {
                let t = i as f32 / n as f32;
                let u = 1. - t;
                let scalar = |a: f32, b: f32, c: f32, d: f32| {
                    u * u * u * a + 3. * u * t * (u * b + t * c) + t * t * t * d
                };
                self.xy((scalar(a.0, b.0, c.0, d.0), scalar(a.1, b.1, c.1, d.1)))
            })
            .collect();
        self.painter.add(Shape::line(points, self.stroke));
    }
}

// Small symbols sit next to semibold labels. Optical sizing keeps a thin
// divider and a structural stroke distinct even on a 1x display.
fn stroke_at(size: f32, ink: Color32) -> Stroke {
    let width = 1.86 + 0.27 * ((24. - size) / 8.).clamp(0., 1.);
    Stroke::new((width * size / 24.).max(1.05), ink)
}

/// An independent pinion with six machined teeth. Both the bore and the
/// outside profile rotate about the same point without a raster texture.
pub(super) fn cog(painter: &Painter, at: Pos2, size: f32, ink: Color32, progress: f32) {
    let g = Pen {
        painter,
        center: at,
        scale: size / 24.,
        rotation: Rot2::from_angle(std::f32::consts::PI * progress.clamp(0., 1.)),
        stroke: stroke_at(size, ink),
    };
    let mut rim = [(0., 0.); 48];
    for (i, tooth) in rim.chunks_exact_mut(8).enumerate() {
        let angle = -90. + 60. * i as f32;
        for (pt, (delta, radius)) in tooth.iter_mut().zip([
            (-19., 7.52),
            (-14.25, 7.94),
            (-11., 9.61),
            (-6., 10.05),
            (6., 10.05),
            (11., 9.61),
            (14.25, 7.94),
            (19., 7.52),
        ]) {
            *pt = turn((12. + radius, 12.), (12., 12.), angle + delta);
        }
    }
    g.outline(&rim, 0.);
    g.circle((12., 12.), 3.38);
}

/// Single strokes react immediately. Hinges need room both to open and to
/// settle; signals and sequences need time for the second element to follow.
/// This changes only the drawn symbol. The ID, pointer region and layout
/// remain owned by the control, including its original label animation.
pub(super) fn duration(base: char) -> f64 {
    match base as u32 {
        0xe270 => 0.42,
        // Transport, step and disclosure controls.
        0xe136 | 0xe138 | 0xe13a | 0xe13c | 0xe182 | 0xe184 | 0xe4f6 | 0xe39e | 0xe3d0 | 0xe46c | 0xe5a4
        | 0xe5a6 => 0.26,
        // A small compression, then a short overshoot.
        0xe32a | 0xe3d4 | 0xe03e | 0xe058 | 0xe06c | 0xe08e | 0xe062 | 0xe064 | 0xe09e | 0xe0a6
        | 0xe1d6 | 0xe50a => 0.29,
        // Sprockets, workspace, plug and queue.
        0xe792 | 0xe560 | 0xe5da | 0xe946 | 0xeb56 | 0xe6ac => 0.33,
        // Cutting or striking with a distinct pivot.
        0xeae0 | 0xe8c2 | 0xe4a6 | 0xe248 | 0xe196 | 0xe8c0 => 0.36,
        // Stateful folders use the same timing as the contents in their flap.
        0xe24a | 0xe25a | 0xe256 | 0xe25e | 0xe260 => 0.4,
        // A visible sequence of beats, pulses, or moving fingers.
        0xe74e | 0xe2d8 | 0xe0f2 | 0xe6c8 | 0xe1fe | 0xe802 | 0xeb50 | 0xe2f2 | 0xeadc | 0xe19a
        | 0xe3b4 | 0xec54 => 0.43,
        _ => 0.35,
    }
}

pub(super) fn paint(
    painter: &Painter,
    at: Pos2,
    size: f32,
    ink: Color32,
    base: char,
    t: f32,
) -> bool {
    let Ok(code) = u16::try_from(base as u32) else {
        return false;
    };
    if code == 0xe270 {
        cog(painter, at, size, ink, t);
        return true;
    }
    let t = t.clamp(0., 1.);
    // The label, hit region and centre stay fixed while the symbol opens
    // slightly. Folder bounds and the three-dot control are layout references.
    let open = if matches!(code, 0xe24a | 0xe1fe | 0xe4fc | 0xe5ce) {
        1.
    } else {
        0.964 + 0.036 * part(t, 0., 0.58) - 0.008 * part(t, 0.6, 1.)
    };
    let scale = size / 24. * open;
    // Fixed optical corrections in design units. Never recalculate bounds mid-gesture.
    let bearing = match code {
        0xe560 | 0xe58c => vec2(0., -0.75),
        0xe8c2 => vec2(0.33, 0.2),
        0xe5ce => vec2(0., -0.12),
        0xe398 => vec2(0.4, -0.4),
        0xe946 => vec2(0.575, -0.575),
        0xe062 | 0xe456 => vec2(-0.375, 0.),
        0xe064 => vec2(0.375, 0.),
        0xe08a | 0xe08c | 0xe48e => vec2(0., 0.725),
        0xe48c => vec2(0., -0.725),
        0xe196 => vec2(0., 0.31),
        0xe4e0 => vec2(0., -0.39),
        0xe2d6 | 0xec54 => vec2(-0.35, 0.375),
        0xeadc | 0xe6ee => vec2(0.325, 0.325),
        0xebe0 => vec2(-0.35, -1.425),
        _ => egui::Vec2::ZERO,
    };

    let pen = Pen {
        painter,
        center: at + bearing * scale,
        scale,
        rotation: Rot2::IDENTITY,
        stroke: stroke_at(size, ink),
    };
    navigation::draw(&pen, code, t)
        || actions::draw(&pen, code, t)
        || editor::draw(&pen, code, t)
        || utilities::draw(&pen, code, t)
}

// The help button uses two passes so the question can move independently.
fn help_pen(painter: &Painter, center: Pos2, size: f32, ink: Color32) -> Pen<'_> {
    Pen {
        painter,
        center,
        scale: size / 24.,
        rotation: Rot2::IDENTITY,
        stroke: stroke_at(size, ink),
    }
}

pub(super) fn help_outline(painter: &Painter, at: Pos2, size: f32, ink: Color32) {
    let g = help_pen(painter, at, size, ink);
    g.soft(
        &[
            (6.85, 17.92),
            (2.29, 17.92),
            (2.29, 3.04),
            (21.71, 3.04),
            (21.71, 17.92),
            (12.48, 17.92),
        ],
        4.49,
    );
    g.soft(&[(6.85, 17.92), (6.85, 21.58), (12.48, 17.92)], 1.04);
}

pub(super) fn help_mark(painter: &Painter, at: Pos2, size: f32, ink: Color32, phase: f32) {
    let lift = pulse(phase);
    let mark = help_pen(painter, at, size, ink)
        .turn((12., 14.7), -15. * lift)
        .weight(0.91);
    mark.cubic((9.42, 8.52), (9.83, 5.75), (14.6, 5.97), (14.6, 8.54));
    mark.cubic(
        (14.6, 8.54),
        (14.6, 10.43),
        (12., 10.12),
        (12., 11.87 - 0.47 * lift),
    );
    mark.dot((12., 14.71), 1.18 + 0.15 * lift);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    // Include reserve glyphs too. The machined gear has its own profile
    // and angle tests as well as this shared layout test.
    const CODES: &[u16] = &[
        0xeae0, 0xe792, 0xe560, 0xe8c2, 0xe3b4, 0xe19a, 0xe6ac, 0xe248, 0xe0f2, 0xe6c8, 0xe74e,
        0xe5da, 0xe628, 0xe29e, 0xe2d8, 0xe4da, 0xe4d6, 0xe4fc, 0xe5ce, 0xe398, 0xe946, 0xeb56,
        0xe270, 0xe1fe, 0xeb50, 0xe1d4, 0xe48a, 0xe1a4, 0xe2ca, 0xe5a2, 0xe432, 0xe210, 0xe8c0,
        0xe6d6, 0xe58c, 0xe0f6, 0xe462, 0xe466, 0xe50a, 0xe1d6, 0xe44a, 0xe456, 0xe802, 0xe326,
        0xe33c, 0xe39e, 0xe3d0, 0xe46c, 0xe5a4, 0xe5a6, 0xe6ee, 0xe038, 0xe03e, 0xe058, 0xe062,
        0xe064, 0xe06c, 0xe08a, 0xe08c, 0xe08e, 0xe094, 0xe09e, 0xe0a6, 0xe136, 0xe138, 0xe13a,
        0xe13c, 0xe182, 0xe184, 0xe196, 0xe1ca, 0xe20c, 0xe220, 0xe224, 0xe2e2, 0xe2e6, 0xe30c, 0xe32a,
        0xe3d4, 0xe4a6, 0xe4f6, 0xe5de, 0xeae2, 0xe000, 0xe0ea, 0xe178, 0xe23a, 0xe23c, 0xe242,
        0xe24a, 0xe256, 0xe25a, 0xe25e, 0xe260, 0xe2ce, 0xe2d6, 0xe2f2, 0xe34e, 0xe43a, 0xe48c,
        0xe48e, 0xe4e0, 0xe4e2, 0xe4e6, 0xe4f8, 0xe4fa, 0xeadc, 0xebe0, 0xec54,
    ];

    #[test]
    fn each_symbol_has_one_finite_motion_and_stays_within_its_slot() {
        let ctx = egui::Context::default();
        let mut seen = BTreeSet::new();
        let mut failures = Vec::new();
        let at = egui::pos2(32., 32.);
        for &code in CODES {
            assert!(seen.insert(code), "duplicate {code:x}");
            let ch = char::from_u32(code as u32).unwrap();
            let mut first = None;
            let mut moved = 0;
            let mut bounds = egui::Rect::NOTHING;
            for step in 0..=20 {
                let t = step as f32 / 20.;
                let mut out = ctx.run_ui(Default::default(), |ui| {
                    assert!(
                        paint(ui.painter(), at, 24., Color32::WHITE, ch, t),
                        "unmapped {code:x}"
                    );
                });
                out.textures_delta.clear();
                assert!(!out.shapes.is_empty(), "{code:x} at {step}");
                let mut frame = egui::Rect::NOTHING;
                for item in &out.shapes {
                    assert!(
                        !matches!(item.shape, Shape::Text(_)),
                        "unexpected text {code:x}"
                    );
                    let b = item.shape.visual_bounding_rect();
                    assert!(b.is_finite(), "{code:x} at {step}");
                    frame = frame.union(b);
                }
                assert!(
                    frame.width().max(frame.height()) >= 5.,
                    "invisible {code:x} at {t}"
                );
                if step == 0 {
                    assert!(
                        (frame.center().y - at.y).abs() <= 0.3,
                        "vertical bearing {code:x} at {:?}",
                        frame.center()
                    );
                }
                bounds = bounds.union(frame);
                let pose = out.shapes.into_iter().map(|s| s.shape).collect::<Vec<_>>();
                match &first {
                    Some(first) => moved += usize::from(first != &pose),
                    None => first = Some(pose),
                }
            }
            if moved < 6 || !egui::Rect::from_center_size(at, vec2(24., 24.)).contains_rect(bounds)
            {
                failures.push(format!(
                    "{code:x} ({moved} frames) {:?}",
                    bounds.translate(vec2(-20., -20.))
                ));
            }
        }
        assert_eq!(seen.len(), 109);
        assert!(failures.is_empty(), "{}", failures.join(", "));
    }

    #[test]
    fn gestures_fit_their_slots_at_five_toolbar_sizes() {
        let ctx = egui::Context::default();
        let at = egui::pos2(32., 32.);
        for &code in CODES {
            let base = char::from_u32(code as u32).unwrap();
            assert!((0.24..=0.45).contains(&duration(base)), "{code:x}");
            for size in [14., 16., 17., 20., 32.] {
                let slot = egui::Rect::from_center_size(at, vec2(size, size));
                let mut baseline = None;
                let mut poses = 0;
                for t in [0., 0.22, 0.35, 0.5, 0.72, 0.9, 1.] {
                    let mut out = ctx.run_ui(Default::default(), |ui| {
                        assert!(paint(ui.painter(), at, size, Color32::WHITE, base, t));
                    });
                    out.textures_delta.clear();
                    let mut bounds = egui::Rect::NOTHING;
                    let geometry: Vec<_> = out
                        .shapes
                        .into_iter()
                        .map(|s| {
                            bounds = bounds.union(s.shape.visual_bounding_rect());
                            s.shape
                        })
                        .collect();
                    assert!(
                        slot.contains_rect(bounds),
                        "{code:x} size {size} at {t}: {bounds:?}"
                    );
                    if let Some(first) = &baseline {
                        poses += usize::from(*first != geometry);
                    } else {
                        baseline = Some(geometry);
                    }
                }
                assert!(poses >= 3, "missing gesture {code:x} size {size}");
            }
        }
        assert!(stroke_at(16., Color32::WHITE).width >= 1.4);
    }

    #[test]
    fn the_24_unit_transform_does_not_move_its_own_pivot() {
        let pivot = (6., 7.);
        for angle in [0., 20., 90., 180., -360., 153.] {
            assert_eq!(turn(pivot, pivot, angle), pivot);
        }
        assert_eq!(pulse(0.), 0.);
        assert_eq!(pulse(0.5), 1.);
        assert_eq!(pulse(1.), 0.);
    }
    #[test]
    fn help_bubble_stays_fixed_and_contains_the_moving_question() {
        let ctx = egui::Context::default();
        let at = egui::pos2(32., 32.);
        for size in [14., 17., 24., 32.] {
            let mut frame = ctx.run_ui(Default::default(), |ui| {
                help_outline(ui.painter(), at, size, Color32::WHITE);
            });
            frame.textures_delta.clear();
            let outer = frame
                .shapes
                .iter()
                .map(|s| s.shape.visual_bounding_rect())
                .fold(egui::Rect::NOTHING, egui::Rect::union);
            assert!(egui::Rect::from_center_size(at, vec2(size, size)).contains_rect(outer));
            let mut first = None;
            let mut moved = false;
            for step in 0..=20 {
                let mut frame = ctx.run_ui(Default::default(), |ui| {
                    help_mark(ui.painter(), at, size, Color32::WHITE, step as f32 / 20.);
                });
                frame.textures_delta.clear();
                let inner = frame
                    .shapes
                    .iter()
                    .map(|s| s.shape.visual_bounding_rect())
                    .fold(egui::Rect::NOTHING, egui::Rect::union);
                assert!(inner.is_positive() && outer.shrink(0.1 * size).contains_rect(inner));
                moved |= *first.get_or_insert(inner) != inner;
            }
            assert!(moved);
        }
    }
}
