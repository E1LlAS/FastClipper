use super::*;

#[derive(Clone, Copy)]
pub(super) struct Grab {
    scale: f32,
    corner: Option<Pos2>,
    scene: usize,
    slot: Option<usize>,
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
    let visible=((hi-lo)*0.5).min(limit*0.2);
    let clamp = |delta: f32| delta.clamp(visible-hi,limit-visible-lo);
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

fn grip(d: Rect, area: Rect, pos: Pos2) -> Option<Pos2> {
    let visible=d.intersect(area);
    if let Some(c)=corner_at(visible,pos) {
        return Some(corners(d)[corners(visible).iter().position(|v| *v==c)?]);
    }
    if (pos.y-visible.top()).abs()<7. { Some(d.center_top()) }
    else if (pos.y-visible.bottom()).abs()<7. { Some(d.center_bottom()) }
    else if (pos.x-visible.left()).abs()<7. {Some(d.left_center())}
    else if (pos.x-visible.right()).abs()<7. {Some(d.right_center())}
    else { None }
}

fn resized(d: Rect, c: Pos2, delta: Vec2, area: Rect, scale: &mut f32) -> Rect {
    let anchor = d.center() + (d.center() - c);
    let diagonal = c - anchor;
    let ratio = 1. + delta.dot(diagonal) / diagonal.length_sq();
    let max = (3. * area.width() / d.width())
        .min(3. * area.height() / d.height()).min(16. / *scale);
    let min = (24. / d.width().min(d.height())).max(0.05 / *scale).min(1.).min(max);
    let factor = ratio.clamp(min, max);
    *scale *= factor;
    Rect::from_center_size(anchor + (d.center()-anchor)*factor, d.size()*factor)
}

impl EditorUi {
    pub(super) fn placement_area(&self, mut area: Rect) -> Rect {
        if self.e.has_sdvg() {
            let (a,b)=self.e.sdvg_box(area.height());
            if self.e.sdvg_top { area.min.y+=b; } else { area.max.y=area.top()+a; }
        }
        area
    }
    pub(super) fn placement_grab(&self, i: usize, d: Rect, area: Rect, pos: Pos2, ctrl: bool) -> Option<Grab> {
        if ctrl || self.tool != 0 || (self.e.placement_slot().is_none() && i>=self.e.rects.len()) {
            return None;
        }
        Some(Grab {
            scale: self.e.placement(i).map_or(1., |v| v[2]),
            slot:self.e.placement_slot(),
            corner: grip(d, area, pos),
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
        if self.e.scene != grab.scene || grab.slot!=self.e.placement_slot() {
            return;
        }
        let area = self.placement_area(r);
        if !area.is_positive() || !d.is_positive() {
            return;
        }
        let mut scale = grab.scale;
        let wanted = if let Some(c) = grab.corner {
            resized(d,c,delta,area,&mut scale)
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
        self.e.set_placement(i,Some([center.x / area.width(), center.y / area.height(), scale]));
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
        if self.tool != 0 || self.watching() {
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
        let d = d.intersect(self.placement_area(r));
        let painter = ui.painter_at(r);
        for y in [d.top()+3.,d.bottom()-3.] {
            painter.rect_filled(Rect::from_center_size(pos2(d.center().x,y),vec2(22.,4.)),2.,p.accent);
        }
        for x in [d.left()+3.,d.right()-3.] {
            painter.rect_filled(Rect::from_center_size(pos2(x,d.center().y),vec2(4.,22.)),2.,p.accent);
        }
        if (pos.x-d.left()).abs()<7. || (pos.x-d.right()).abs()<7. {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        frame_stroke(&painter, d, p.accent, 1.);
        for corner in corners(d.shrink(3.)) {
            painter.rect_filled(Rect::from_center_size(corner, vec2(6., 6.)), 1., p.accent);
        }
        if (pos.y-d.top()).abs()<7. || (pos.y-d.bottom()).abs()<7. {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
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
fn vertical_grip_keeps_the_other_edge_fixed() {
    let area=Rect::from_min_size(Pos2::ZERO,vec2(180.,320.));
    let d=Rect::from_min_size(pos2(0.,60.),vec2(180.,100.));
    let mut scale=1.;
    let out=resized(d,grip(d,area,pos2(90.,62.)).unwrap(),vec2(12.,-60.),area,&mut scale);
    assert_eq!(out.bottom(),160.);
    assert_eq!(out.top(),0.);
    assert_eq!(out.width(),288.);
    assert_eq!(align(-54.,234.,180.,std::iter::empty(),false).0,0.);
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
    assert_eq!(align(-2., 80., 200., std::iter::empty(), false), (0., None));
    assert_eq!(align(-2., 80., 200., std::iter::empty(), true), (2., Some(0.)));
    assert_eq!(align(-110.,-10.,200.,std::iter::empty(),false),(50.,None));
}
