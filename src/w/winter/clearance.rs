//! Reserve a continuous run of the status row. Measure only figures which
//! actually cross that row; surrounding whitespace remains interactive.
use super::*;

#[derive(Clone, Default)]
pub(super) struct Footprints(Vec<Rect>);

impl Footprints {
    pub(super) fn include(&mut self, b: Snowball, feet: Pos2) {
        for (i, (center, r)) in b.circles(feet, 0.).into_iter().take(b.count()).enumerate() {
            let arms = b.head > 0. && i + 2 == b.count();
            let mut half = r * 1.095 + 1.;
            if arms { half = half.max(view::arms_extent(r)); }
            self.0.push(Rect::from_center_size(center, vec2(half, r + 1.) * 2.));
        }
    }

    fn gap(&self, row: Rect, desired: f32) -> Rect {
        let mut spans: Vec<_> = self.0.iter().map(|r| r.expand2(vec2(12., 3.)))
            .filter(|r| r.intersects(row)).collect();
        spans.sort_by(|a, b| a.left().total_cmp(&b.left()));
        let mut free = row;
        let mut best = Rect::NOTHING;
        for r in spans {
            if free.left() < r.left() {
                let mut gap = free;
                gap.max.x = r.left();
                if gap.width() >= desired { return gap; }
                if gap.width() > best.width() { best = gap; }
            }
            free.min.x = free.left().max(r.right());
        }
        if free.width() > best.width() { free } else { best }
    }
}

pub(crate) fn status_space(ui: &Ui, row: Rect, desired: f32) -> Rect {
    let footprints = ui.ctx().data_mut(|d| d.remove_temp::<Footprints>(id().with("bounds"))).unwrap_or_default();
    let space = footprints.gap(row, desired);
    if space.width() < 150. {
        // Only possible with multiple oversized snowballs across the footer.
        // Leave the native status readable and retain its original position.
        row
    } else { space }
}

// The weather covers the whole window. Mask just the measured text, above
// a carried figure as well as falling flakes, even on a fully occupied rail.
pub(crate) fn status_label(ui: &mut Ui, label: egui::Label, background: Color32) {
    ui.scope_builder(egui::UiBuilder::new().layer_id(carry_layer()), |ui| {
        let plate = ui.painter().add(egui::Shape::Noop);
        let rect = ui.add(label).rect.expand2(vec2(3., 1.));
        ui.painter().set(plate, egui::Shape::rect_filled(rect, 3, background));
    });
}

/// Keep the download numbers and rail readable even under a dragged figure.
pub(crate) fn status_painter(ui: &Ui, area: Rect, background: Color32) -> egui::Painter {
    let paint = ui.ctx().layer_painter(carry_layer()).with_clip_rect(ui.clip_rect());
    paint.rect_filled(area.expand(2.), 4, background);
    paint
}

#[test]
fn footer_finds_space_even_when_a_snowman_straddles_the_text() {
    let row = Rect::from_min_size(pos2(18., 763.), vec2(1324., 22.));
    let mut figures = Footprints::default();
    figures.include(Snowball::stack(0.27, &[22., 16., 11.]), pos2(367., 819.));
    let free = figures.gap(row, 438.);
    assert!(free.left() > 395. && free.width() > 500.);
    figures.include(Snowball::stack(0.7, &[67.]), pos2(968., 819.));
    let free = figures.gap(row, 438.);
    assert!(free.left() > 395. && free.right() < 900. && free.width() >= 438.);
    let high = Rect::from_min_size(pos2(18., 100.), row.size());
    assert_eq!(figures.gap(high, 438.), high);
}
