use super::{Bindings, Key, Kind, Modifiers, Pal, Picker, Ui, w};

/// A pending confirmation refers to exactly the shortcuts that were reviewed.
/// A completed reset can be undone up to the next edit or leaving this page.
#[derive(Default)]
pub(super) enum Reset {
    #[default]
    Idle,
    Confirm(Bindings),
    Undo(Bindings),
}

// Use the same optical centre as the key rows and adjacent action captions.
// On a very narrow panel a question can still wrap across multiple lines.
fn reset_caption(ui: &mut Ui, p: &Pal, text: &str, detail: bool) {
    let (size, ink) = if detail { (w::T_HINT, p.muted) } else { (w::T_TEXT, p.text) };
    let line = ui.painter().layout_no_wrap(text.into(), w::f(size), ink);
    if line.size().x > ui.max_rect().width() {
        w::wrap(ui, p, text, size, detail);
        return;
    }
    let size = egui::vec2(line.size().x, w::CTL_H.max(line.size().y));
    let (area, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), text));
    let y = w::label_top(ui.painter(), &line, area.center().y);
    ui.painter().galley(egui::pos2(area.left(), y), line, ink);
}

impl Picker {
    /// Dedicated offline screenshots. Both assignments live only in the
    /// isolated fixture and use the same validation as the editor.
    #[cfg(debug_assertions)]
    pub(crate) fn demo_reset(&mut self, current: &mut Bindings, phase: u8) {
        if std::env::var_os("FC_TEST_LOCALE").is_none() { return; }
        match phase {
            1 if current.empty() => {
                let _ = current.assign(super::Action::Save, Key::F8, super::SHIFT, None);
                let _ = current.assign(super::Action::Split, Key::F9, super::SHIFT, None);
                self.reset = Reset::Confirm(current.clone());
            }
            2 if matches!(self.reset, Reset::Confirm(_)) => self.apply_reset(current, None),
            _ => self.cancel(),
        }
    }

    pub(super) fn sync_reset(&mut self, ui: &Ui, current: &Bindings) {
        let dismiss = match &self.reset {
            Reset::Idle => false,
            Reset::Confirm(before) => {
                before != current
                    || ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
            }
            Reset::Undo(_) => !current.empty(),
        };
        if dismiss {
            self.cancel();
        }
    }

    pub(super) fn reset_button(&mut self, ui: &mut Ui, p: &Pal, current: &Bindings) {
        let enabled = !current.empty() && matches!(self.reset, Reset::Idle);
        if w::button_dim(ui, p, "Сбросить все…", Kind::Soft, enabled, false)
            .on_hover_text(crate::t("Сбросить все сочетания редактора"))
            .clicked()
        {
            self.cancel();
            self.reset = Reset::Confirm(current.clone());
        }
    }

    fn apply_reset(&mut self, current: &mut Bindings, global: Option<(u32, u32)>) {
        let next = match &self.reset {
            Reset::Confirm(before) if before == current => Bindings::default(),
            Reset::Undo(before) if current.empty() => before.clone(),
            _ => return,
        };
        // The global shortcut can change between opening the prompt and acting.
        if let Some(c) = global.and_then(|(k, m)| next.global_conflict(k, m)) {
            self.warning = crate::tf!("Глобальная клавиша OBS занята командой «{c}». Измени её в настройках OBS.");
            return;
        }
        let previous = std::mem::replace(current, next);
        self.reset = if previous.empty() { Reset::Idle } else { Reset::Undo(previous) };
        self.warning.clear();
    }

    pub(super) fn reset_details(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        current: &mut Bindings,
        global: Option<(u32, u32)>,
    ) {
        match self.reset {
            Reset::Idle => return,
            Reset::Confirm(_) => {
                ui.horizontal_wrapped(|ui| {
                    reset_caption(ui, p, crate::t("Сбросить все сочетания редактора?"), false);
                    reset_caption(ui, p, &crate::tf!("Изменено назначений — {}", current.0.len()), true);
                    if w::button(ui, p, "Отмена", Kind::Soft).clicked() {
                        self.cancel();
                    } else if w::button(ui, p, "Сбросить все", Kind::Danger).clicked() {
                        self.apply_reset(current, global);
                    }
                });
            }
            Reset::Undo(_) => {
                ui.horizontal_wrapped(|ui| {
                    reset_caption(ui, p, crate::t("Сочетания редактора сброшены."), false);
                    if w::button(ui, p, "Отменить сброс", Kind::Soft).clicked() {
                        self.apply_reset(current, global);
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bindings::{Action, SHIFT};
    use egui::{Context, Event, PointerButton, Pos2, RawInput, Rect, vec2};

    fn custom() -> Bindings {
        let mut b = Bindings::default();
        b.assign(Action::Save, Key::F8, SHIFT, None).unwrap();
        b.assign(Action::Split, Key::F9, SHIFT, None).unwrap();
        b
    }

    #[test]
    fn confirm_reset_rechecks_obs_on_apply_and_undo_and_never_overwrites_a_new_edit() {
        let mut b = custom();
        let original = b.clone();
        let mut picker = Picker {
            reset: Reset::Confirm(original.clone()),
            ..Default::default()
        };
        picker.apply_reset(&mut b, Some((0x53, 2))); // Ctrl+S is about to become active.
        assert_eq!(b, original);
        assert!(!picker.warning.is_empty());
        picker.apply_reset(&mut b, None);
        assert!(b.empty());
        picker.apply_reset(&mut b, Some((0x77, 4))); // Shift+F8 in the saved map.
        assert!(b.empty());
        assert!(!picker.warning.is_empty());
        b.assign(Action::Save, Key::F10, SHIFT, None).unwrap();
        picker.apply_reset(&mut b, None);
        assert_eq!(b.matching(Key::F10, SHIFT), Some(Action::Save));
        picker.cancel();
        assert!(matches!(picker.reset, Reset::Idle));
    }

    #[test]
    fn reset_opens_a_prompt_escape_preserves_both_bindings_and_undo_restores_them() {
        for language in [crate::i18n::Language::Ru, crate::i18n::Language::En] {
            crate::i18n::set(language);
            let ctx = Context::default();
            w::setup_fonts(&ctx);
            let p = w::palette("dark");
            let mut picker = Picker::default();
            let mut bindings = custom();
            let before = bindings.clone();
            let mut show = |events: Vec<Event>| {
                let raw = RawInput {
                    focused: true,
                    events,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(760., 870.))),
                    ..Default::default()
                };
                ctx.run_ui(raw, |ui| {
                    picker.render(ui, &p, &mut bindings, None, None);
                }).textures_delta.clear();
                bindings.clone()
            };
            let click = |label: &str, show: &mut dyn FnMut(Vec<Event>) -> Bindings| {
                show(vec![]);
                let r = w::test_button_rect(&ctx, label).expect(label);
                let pos = r.center();
                for pressed in [true, false] {
                    show(vec![Event::PointerMoved(pos), Event::PointerButton {
                        pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE,
                    }]);
                }
                show(vec![])
            };
            assert_eq!(click("Сбросить все…", &mut show), before);
            let open = w::test_button_rect(&ctx, "Сбросить все…").unwrap();
            let confirm = w::test_button_rect(&ctx, "Сбросить все").unwrap();
            assert!(!open.intersects(confirm));
            let escape = Event::Key {
                key: Key::Escape, physical_key: None, pressed: true, repeat: false,
                modifiers: Modifiers::NONE,
            };
            assert_eq!(show(vec![escape]), before);
            show(vec![]);
            assert!(w::test_button_rect(&ctx, "Сбросить все").is_none());
            assert_eq!(click("Сбросить все…", &mut show), before);
            assert_eq!(click("Отмена", &mut show), before);
            assert_eq!(click("Сбросить все…", &mut show), before);
            assert!(click("Сбросить все", &mut show).empty());
            assert_eq!(click("Отменить сброс", &mut show), before);
        }
        crate::i18n::set(crate::i18n::Language::Ru);
    }
}
