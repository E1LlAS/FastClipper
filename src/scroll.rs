//! Автопрокрутка средней кнопкой мыши. Область выбирается при нажатии.
use egui::{Color32, Context, CursorIcon, Event, Key, PointerButton, Pos2, RawInput, Stroke, vec2};

pub struct AutoScroll {
    origin: Pos2,
    pointer: Pos2,
}

pub fn capture(active: &mut Option<AutoScroll>, raw: &mut RawInput) {
    let mut events = Vec::with_capacity(raw.events.len());
    for ev in raw.events.drain(..) {
        match ev {
            Event::PointerButton { button: PointerButton::Middle, pressed, pos, .. } => {
                *active = pressed.then_some(AutoScroll { origin: pos, pointer: pos });
                events.push(Event::PointerMoved(pos));
            }
            Event::PointerMoved(pos) if active.is_some() => {
                // Пока мышь движется, список под самой точкой нажатия остаётся целью.
                if let Some(scroll) = active { scroll.pointer = pos; }
            }
            Event::PointerGone | Event::WindowFocused(false) => {
                *active = None;
                events.push(ev);
            }
            Event::Key { key: Key::Escape, pressed: true, .. } if active.is_some() => {
                if let Some(scroll) = active.take() { events.push(Event::PointerMoved(scroll.pointer)); }
            }
            Event::PointerButton { pos, .. } if active.is_some() => {
                *active = None;
                events.push(Event::PointerMoved(pos));
                events.push(ev);
            }
            _ => events.push(ev),
        }
    }
    raw.events = events;
}

impl AutoScroll {
    fn velocity(&self) -> f32 {
        let y = self.pointer.y - self.origin.y;
        let distance = (y.abs() - 6.0).max(0.0);
        -y.signum() * (distance * 5.0 + distance * distance * 0.035).min(2600.0)
    }

    pub fn apply(&self, ctx: &Context) {
        let velocity = self.velocity();
        if velocity != 0.0 {
            ctx.input_mut(|input| {
                input.smooth_scroll_delta.y += velocity * input.stable_dt.clamp(0.001, 0.05);
            });
            ctx.request_repaint_after(std::time::Duration::from_millis(12));
        }
    }

    pub fn draw(&self, ctx: &Context) {
        ctx.set_cursor_icon(CursorIcon::AllScroll);
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("middle_scroll")));
        let center = self.origin;
        painter.circle(center, 13.0, Color32::from_black_alpha(185), Stroke::new(1.0, Color32::from_gray(200)));
        painter.circle_filled(center, 1.6, Color32::WHITE);
        for dir in [-1.0, 1.0] {
            let color = if dir * self.velocity() < 0.0 { Color32::WHITE } else { Color32::from_gray(165) };
            for side in [-1.0, 1.0] {
                painter.line_segment([center + vec2(side * 4.0, dir * 4.5), center + vec2(0.0, dir * 8.5)], Stroke::new(1.5, color));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Rect, pos2};

    #[test]
    fn hold_scrolls_the_original_list_without_dragging_or_clicking() {
        let ctx = Context::default();
        let mut active = None;
        let mut frame = |events| {
            let mut input = RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(340.0, 300.0))), events, ..Default::default() };
            capture(&mut active, &mut input);
            let mut offset = 0.0;
            ctx.run_ui(input, |ui| {
                if let Some(scroll) = &active { scroll.apply(ui.ctx()); }
                let list = egui::ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
                    let resp = ui.allocate_response(vec2(220.0, 3000.0), egui::Sense::click_and_drag());
                    assert!(!resp.clicked() && !resp.dragged());
                });
                offset = list.state.clamped_offset().y;
            }).textures_delta.clear();
            offset
        };
        let button = |pressed, y| Event::PointerButton { button: PointerButton::Middle, pressed, pos: pos2(50.0, y), modifiers: Default::default() };
        frame(vec![]);
        frame(vec![button(true, 80.0)]);
        assert_eq!(frame(vec![Event::PointerMoved(pos2(50.0, 84.0))]), 0.0);
        let moved = frame(vec![Event::PointerMoved(pos2(50.0, 200.0))]);
        let held = frame(vec![]);
        assert!(held > moved && moved > 0.0);
        let up = frame(vec![Event::PointerMoved(pos2(50.0, 25.0))]);
        assert!(up < held);
        let stopped = frame(vec![button(false, 25.0)]);
        assert_eq!(frame(vec![]), stopped);
        frame(vec![button(true, 60.0)]);
        frame(vec![Event::PointerMoved(pos2(50.0, 130.0))]);
        let lost = frame(vec![Event::WindowFocused(false)]);
        assert_eq!(frame(vec![]), lost);
    }
}
