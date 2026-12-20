use super::*;

#[derive(Clone, Copy)]
pub(super) struct Grab {
    scale: f32,
    corner: Option<Pos2>,
    scene: usize,
}

fn corners(d: Rect) -> [Pos2; 4] {
    [
        d.left_top(),
        d.left_bottom(),
        d.right_top(),
        d.right_bottom(),
    ]
}
pub(super) fn corner_at(d: Rect, pos: Pos2) -> Option<Pos2> {
    corners(d).into_iter().find(|p| p.distance(pos) < 8.)
}

// Compare in screen points so the magnet feels the same in enlarged previews.
// Use total displacement from mouse-down, never the last snapped position.
fn align(
    lo: f32,
    hi: f32,
    limit: f32,
    others: impl Iterator<Item = (f32, f32)>,
    enabled: bool,
) -> (f32, Option<f32>) {
    let clamp = |delta: f32| delta.max(-lo).min(limit - hi);
    if !enabled {
        return (clamp(0.), None);
    }
    let mut best = 6.01;
    let mut result = (clamp(0.), None);
    let mut test = |edge: f32, target: f32| {
        let d = target - edge;
        if d.abs() < best && (clamp(d) - d).abs() < 0.01 {
            best = d.abs();
            result = (d, Some(target));
        }
    };
    for (a, b) in others {
        test(lo, b);
        test(hi, a);
        test(lo, a);
        test(hi, b);
    }
    test(lo, 0.);
    test(hi, limit);
    test((lo + hi) * 0.5, limit * 0.5);
    result
}

impl EditorUi {
    pub(super) fn placement_grab(&self, i: usize, d: Rect, pos: Pos2, ctrl: bool) -> Option<Grab> {
        if ctrl || self.e.mode != "split" || self.tool != 0 || self.e.rects.len() < 2 {
            return None;
        }
        Some(Grab {
            scale: self.e.rects.get(i)?.placement.map_or(1., |v| v[2]),
            corner: corner_at(d, pos),
            scene: self.e.scene,
        })
    }

    pub(super) fn place_frame(
        &mut self,
        ui: &Ui,
        p: &Pal,
        r: Rect,
        i: usize,
        d: Rect,
        delta: Vec2,
        grab: Grab,
    ) {
        if self.e.scene != grab.scene || i >= self.e.rects.len() || self.e.mode != "split" {
            return;
        }
        let mut area = r;
        if self.e.has_sdvg() {
            let (a, b) = self.e.sdvg_box(r.height());
            if self.e.sdvg_top {
                area.min.y += b
            } else {
                area.max.y = r.top() + a
            }
        }
        if !area.is_positive() || !d.is_positive() {
            return;
        }
        let mut scale = grab.scale;
        let wanted = if let Some(c) = grab.corner {
            let anchor = d.center() + (d.center() - c);
            let diagonal = c - anchor;
            let ratio = 1. + delta.dot(diagonal) / diagonal.length_sq();
            let max = (area.width() / d.width())
                .min(area.height() / d.height())
                .min(16. / scale);
            let min = (24. / d.width().min(d.height()))
                .max(0.05 / scale)
                .min(1.)
                .min(max);
            let factor = ratio.clamp(min, max);
            scale *= factor;
            Rect::from_two_pos(anchor, anchor + diagonal * factor)
        } else {
            d.translate(delta)
        };
        let local = wanted.translate(-area.min.to_vec2());
        let others: Vec<_> = self
            .e
            .regions(r.width(), r.height())
            .into_iter()
            .filter_map(|(b, s)| matches!(s, Src::Frame(_)).then_some(b))
            .enumerate()
            .filter(|(k, _)| *k != i)
            .map(|(_, b)| b)
            .collect();
        let offset = area.top() - r.top();
        let snap = !ui.input(|s| s.modifiers.alt);
        let (dx, x) = align(
            local.left(),
            local.right(),
            area.width(),
            others.iter().map(|b| (b[0], b[2])),
            snap,
        );
        let (dy, y) = align(
            local.top(),
            local.bottom(),
            area.height(),
            others.iter().map(|b| (b[1] - offset, b[3] - offset)),
            snap,
        );
        let center = local.center() + vec2(dx, dy);
        self.e.rects[i].placement =
            Some([center.x / area.width(), center.y / area.height(), scale]);
        self.e.save_scene();
        let painter = ui.painter_at(area);
        let line = Stroke::new(1.5, p.accent);
        if let Some(x) = x {
            painter.vline(area.left() + x, area.y_range(), line);
        }
        if let Some(y) = y {
            painter.hline(area.x_range(), area.top() + y, line);
        }
        ui.ctx().request_repaint();
    }

    pub(super) fn placement_handles(&self, ui: &Ui, p: &Pal, r: Rect, resp: &egui::Response) {
        if self.e.mode != "split" || self.tool != 0 || self.e.rects.len() < 2 || self.watching() {
            return;
        }
        let Some(pos) = resp.hover_pos() else { return };
        let Some((_, b, _)) =
            self.e
                .footage_at(r.width(), r.height(), pos.x - r.left(), pos.y - r.top())
        else {
            return;
        };
        let d = Rect::from_min_max(r.min + vec2(b[0], b[1]), r.min + vec2(b[2], b[3]));
        let painter = ui.painter_at(r);
        frame_stroke(&painter, d, p.accent, 1.);
        for corner in corners(d.shrink(3.)) {
            painter.rect_filled(Rect::from_center_size(corner, vec2(6., 6.)), 1., p.accent);
        }
        if let Some(c) = corner_at(d, pos) {
            ui.ctx()
                .set_cursor_icon(if c == d.left_top() || c == d.right_bottom() {
                    egui::CursorIcon::ResizeNwSe
                } else {
                    egui::CursorIcon::ResizeNeSw
                });
        }
    }
}

#[test]
fn snap_edges_center_release_and_alt() {
    assert_eq!(
        align(12., 97., 200., [(100., 180.)].into_iter(), true),
        (3., Some(100.))
    );
    assert_eq!(
        align(12., 97., 200., [(100., 180.)].into_iter(), false),
        (0., None)
    );
    assert_eq!(
        align(12., 92., 200., [(100., 180.)].into_iter(), true),
        (0., None)
    );
    assert_eq!(
        align(54., 154., 200., std::iter::empty(), true),
        (-4., Some(100.))
    );
    assert_eq!(align(-2., 80., 200., std::iter::empty(), false), (2., None));
}
