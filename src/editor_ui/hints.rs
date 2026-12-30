//! A first-use note belongs to its control, even if the inspector is scrolled or resized.
use super::*;

impl EditorUi {
    pub(super) fn first_tip(&mut self, ui: &mut Ui, p: &Pal, key: &'static str, text: &str) {
        let frame = ui.ctx().cumulative_frame_nr();
        let reading = self
            .guide
            .hints
            .get(key)
            .is_some_and(|last| frame <= last + 1);
        if !reading
            && self
                .store
                .lock()
                .unwrap()
                .cfg
                .editor_tips_seen
                .contains(key)
        {
            return;
        }
        let note = egui::Frame::new()
            .fill(p.text.gamma_multiply(0.055))
            .inner_margin(egui::Margin::symmetric(8, 5))
            .corner_radius(8)
            .show(ui, |ui| {
                // Reserve the entire wrapped height first so a zero-height
                // child cannot start at the middle of the dismiss button.
                let width = (ui.available_width() - w::CTL_H - ui.spacing().item_spacing.x).max(64.);
                let galley = ui.painter().layout(text.into(), w::f(w::T_TEXT), p.text, width);
                ui.allocate_ui_with_layout(
                    vec2(ui.available_width(), galley.size().y.max(w::CTL_H)),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.add(egui::Label::new(galley));
                        ui.add_space((ui.available_width() - w::CTL_H).max(0.));
                        w::clear_button(ui, p, crate::t("Скрыть подсказку"))
                    },
                )
                .inner
            });
        self.guide.buttons.push(note.inner.id);
        let close = note.inner.clicked();
        // Merely laying out an off-screen control must not consume its first-use hint.
        let visible = ui.is_visible()
            && ui.is_enabled()
            && ui.clip_rect().contains(note.response.rect.center())
            && ui.memory(|m| m.is_above_modal_layer(ui.layer_id()));
        if !reading && (visible || close) {
            self.guide.changed |= self
                .store
                .lock()
                .unwrap()
                .cfg
                .editor_tips_seen
                .insert(key.into());
        }
        if close {
            self.guide.hints.remove(key);
            ui.ctx().request_repaint();
        } else if visible || reading {
            // Hold the note in place until the section closes, even when it scrolls out of view.
            self.guide.hints.insert(key, frame);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor_ui::responsive_editor_tests::test_editor;
    use egui::{Event as Input, Modifiers, PointerButton, RawInput};

    #[test]
    fn first_tip_centers_wrapped_text_and_anchors_the_close_button() {
        for width in [210., 280., 344., 650.] {
            let mut ed = test_editor();
            let ctx = ed.ctx.clone();
            let p = w::palette("dark");
            let text = crate::t("Оставь только нужные правки и нажми «Запустить». В конце откроется отчёт об изменениях.");
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 240.))),
                ..Default::default()
            };
            let mut result = ctx.run_ui(input, |ui| ed.first_tip(ui, &p, "director", text));
            result.textures_delta.clear();
            let close = w::test_button_rect(&ctx, "Скрыть подсказку").unwrap();
            let label = result.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == text => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()))
                }
                _ => None,
            }).unwrap();
            assert!((close.right() - (width - 8.)).abs() <= 1., "{width}: {close:?}");
            assert!(label.right() < close.left(), "{width}: {label:?} {close:?}");
            assert!((label.center().y - close.center().y).abs() <= 1., "{width}: {label:?} {close:?}");
        }
    }

    #[test]
    fn favorite_tip_waits_for_visibility_then_closes_and_survives_restart() {
        let mut ed = test_editor();
        let ctx = ed.ctx.clone();
        let p = w::palette("light");
        let draw = |ed: &mut EditorUi, offset: f32, events| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(260., 240.))),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                ui.add_space(offset);
                ed.first_tip(
                    ui,
                    &p,
                    "test",
                    crate::t(
                        "Нажми ромб у параметра. Перемести курсор и задай следующее значение.",
                    ),
                );
                assert!(ui.min_rect().width() <= 261.);
            })
            .textures_delta
            .clear();
        };
        draw(&mut ed, 320., vec![]);
        assert!(!ed.take_preferences_changed());
        draw(&mut ed, 0., vec![]);
        assert!(ed.take_preferences_changed());
        draw(&mut ed, 0., vec![]);
        assert!(!ed.take_preferences_changed());
        let at = w::test_button_rect(&ctx, "Скрыть подсказку")
            .unwrap()
            .center();
        for pressed in [true, false] {
            draw(
                &mut ed,
                0.,
                vec![
                    Input::PointerMoved(at),
                    Input::PointerButton {
                        pos: at,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        assert!(!ed.guide.hints.contains_key("test"));
        let cfg = serde_json::to_vec(&ed.store.lock().unwrap().cfg).unwrap();
        let mut reopened = test_editor();
        reopened.store.lock().unwrap().cfg = serde_json::from_slice(&cfg).unwrap();
        draw(&mut reopened, 0., vec![]);
        assert!(reopened.guide.buttons.is_empty() && !reopened.take_preferences_changed());
    }

    #[test]
    fn favorite_tip_stays_until_leaving_the_control_without_reappearing_next_time() {
        let mut ed = test_editor();
        let ctx = ed.ctx.clone();
        let p = w::palette("dark");
        for (expanded, visible) in [(true, true), (true, true), (false, false), (true, false)] {
            ed.guide.buttons.clear();
            ctx.run_ui(egui::RawInput::default(), |ui| {
                if expanded {
                    ed.first_tip(ui, &p, "test", crate::t("Скрыть подсказку"));
                }
            })
            .textures_delta
            .clear();
            assert_eq!(!ed.guide.buttons.is_empty(), visible);
        }
    }
}
