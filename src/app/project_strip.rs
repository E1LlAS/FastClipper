//! Project tabs scroll independently of the always-visible navigation buttons.
use crate::w::{self, Kind, Pal};
use egui::{Align, Layout, Sense, Ui, UiBuilder, vec2};

pub(super) const HEIGHT: f32 = 44.;

pub(super) fn show(
    ui: &mut Ui,
    p: &Pal,
    active: usize,
    count: usize,
    mut tab: impl FnMut(&mut Ui, usize, f32) -> bool,
) -> Option<usize> {
    if count < 2 { return None; }
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    let mut nav = ui.new_child(UiBuilder::new().max_rect(row).layout(Layout::right_to_left(Align::Center)));
    nav.spacing_mut().item_spacing.x = 4.;
    let next = w::button(&mut nav, p, "›", Kind::Soft).on_hover_text(crate::t("Следующий клип · Alt+→"));
    let count_text = format!("{} / {count}", active + 1);
    let font = w::fb(w::T_HINT);
    // Reserve all digits so the back button stays still across 9 → 10.
    let widest = "8".repeat(count.to_string().len());
    let width = nav.painter().layout_no_wrap(format!("{widest} / {widest}"), font.clone(), p.text).size().x;
    let label = nav.painter().layout_no_wrap(count_text, font, p.text);
    let (r, resp) = nav.allocate_exact_size(vec2(width.max(label.size().x) + 6., w::CTL_H), Sense::hover());
    nav.painter().galley(r.center() - label.size() * 0.5, label, p.text);
    resp.on_hover_text(crate::tf!("Клип {} из {count} · Alt+← и Alt+→", active + 1));
    let prev = w::button(&mut nav, p, "‹", Kind::Soft).on_hover_text(crate::t("Предыдущий клип · Alt+←"));
    let mut go = if prev.clicked() { Some((active + count - 1) % count) }
        else if next.clicked() { Some((active + 1) % count) } else { None };

    let mut area = row;
    area.max.x = prev.rect.left() - w::GAP_S;
    if area.width() < 110. { return go; }
    let mut tabs = ui.new_child(UiBuilder::new().max_rect(area).layout(Layout::top_down(Align::Min)));
    let slots = (((area.width() + w::GAP_S) / (180. + w::GAP_S)).floor() as usize).clamp(1, count);
    let stride = ((area.width() + w::GAP_S) / slots as f32).floor().min(292.);
    let mut scroll = egui::ScrollArea::horizontal().id_salt("queue_strip").max_height(HEIGHT).animated(false)
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
    // A focus change after returning from the library can move the strip again
    // several frames later. Keep the active page anchored unless the user is
    // explicitly browsing the strip with the wheel, trackpad or a drag.
    let id = tabs.make_persistent_id("browse_projects");
    let state = (active, count, slots, stride.to_bits());
    let over = tabs.rect_contains_pointer(area);
    let scrolling = over && tabs.input(|i| i.is_scrolling() || i.pointer.is_decidedly_dragging());
    let browsing = tabs.data_mut(|d| {
        let browsing = over && (scrolling || d.get_temp(id) == Some(state));
        if browsing { d.insert_temp(id, state); }
        else { d.remove::<(usize, usize, usize, u32)>(id); }
        browsing
    });
    if !browsing {
        let first = (active / slots * slots).min(count - slots);
        scroll = scroll.horizontal_scroll_offset(first as f32 * stride);
    }
    scroll.show(&mut tabs, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = w::GAP_S;
            for i in 0..count {
                if tab(ui, i, stride - w::GAP_S) { go = Some(i); }
            }
        });
    });
    go
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, pos2};

    #[test]
    fn active_project_and_counter_stay_visible_and_arrows_wrap() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let p = w::palette("ny_dark");
        w::apply_style(&ctx, &p);
        let frame = |width: f32, count: usize, active: usize, click: Option<Pos2>| {
            let screen = Rect::from_min_size(Pos2::ZERO, vec2(width, 120.));
            let mut input = RawInput { screen_rect: Some(screen), ..Default::default() };
            if let Some(pos) = click {
                input.events.push(Event::PointerMoved(pos));
                for pressed in [true, false] {
                    input.events.push(Event::PointerButton {
                        pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
                    });
                }
            }
            let mut go = None;
            let mut out = ctx.run_ui(input, |ui| {
                go = show(ui, &p, active, count, |ui, i, width| {
                    let (r, resp) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::click());
                    if count == 6 && i == 0 && active == 4 {
                        // Delayed focus request from an older tab after opening
                        // the fifth draft via the library's pencil.
                        resp.scroll_to_me(Some(Align::Min));
                    }
                    if i == active {
                        assert!(ui.clip_rect().expand(1.).contains_rect(r), "{r:?} / {:?}", ui.clip_rect());
                    }
                    resp.clicked()
                });
            });
            out.textures_delta.clear();
            let label = format!("{} / {count}", active + 1);
            let counter = out.shapes.iter().find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.job.text == label => {
                    let r = t.galley.rect.translate(t.pos.to_vec2());
                    assert!(screen.contains_rect(r) && s.clip_rect.contains_rect(r));
                    Some(r)
                }
                _ => None,
            }).expect("project counter");
            (counter, go)
        };
        for width in [1366., 960., 560., 320.] {
            frame(width, 4, 3, None);
            let (r, _) = frame(width, 15, 0, None);
            let left = pos2(r.left() - 24., r.center().y);
            assert_eq!(frame(width, 15, 0, Some(left)).1, Some(14));
            let (r, _) = frame(width, 15, 14, None);
            let right = pos2(r.right() + 24., r.center().y);
            assert_eq!(frame(width, 15, 14, Some(right)).1, Some(0));
        }
        for active in [0, 5, 4, 4, 4, 4] {
            frame(960., 6, active, None);
        }
    }
}
