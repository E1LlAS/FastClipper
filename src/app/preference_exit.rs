//! Wait for pending settings without blocking the native event loop. A
//! failure needs an explicit choice for just this revision of the settings.
use super::*;
use store::PreferenceState;

#[derive(Default)]
pub(super) struct PreferenceExit {
    failure: Option<(u64, String)>,
    discard: Option<u64>,
}

impl PreferenceExit {
    fn ready(&mut self, state: PreferenceState) -> bool {
        match state {
            PreferenceState::Clean => {
                *self = Self::default();
                true
            }
            PreferenceState::Pending => {
                *self = Self::default();
                false
            }
            PreferenceState::Failed(ticket, _) if self.discard == Some(ticket) => true,
            PreferenceState::Failed(ticket, reason) => {
                self.failure = Some((ticket, reason));
                self.discard = None;
                false
            }
        }
    }
}

impl App {
    pub(crate) fn allow_preferences_exit(&mut self, ctx: &egui::Context) -> bool {
        if self.preference_exit.ready(self.preferences.state()) {
            return true;
        }
        if self.preference_exit.failure.is_none() {
            self.draining_auxiliary = true;
            ctx.request_repaint_after(std::time::Duration::from_millis(45));
        }
        false
    }

    pub(crate) fn save_at_exit(&self) {
        let keep_settings = !matches!(self.preferences.state(),PreferenceState::Failed(n,_) if self.preference_exit.discard==Some(n));
        self.store.lock().unwrap().save_at_exit(keep_settings);
    }

    pub(super) fn preference_error_dialog(&mut self, ctx: &egui::Context, p: &Pal) {
        let Some((ticket, reason)) = &self.preference_exit.failure else {
            return;
        };
        let ticket = *ticket;
        let mut retry = false;
        let mut cancel = false;
        let mut discard = false;
        let modal = egui::Modal::new(Id::unique("save_before_quit"))
            .backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(20))
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 72.).clamp(240., 520.));
                w::title(ui, p, crate::t("Настройки не сохранились"), w::T_HEAD);
                w::wrap(ui, p, reason, w::T_TEXT, false);
                w::wrap(
                    ui,
                    p,
                    crate::t("Если выйти сейчас, последние изменения настроек будут потеряны."),
                    w::T_HINT,
                    true,
                );
                ui.add_space(8.);
                ui.horizontal_wrapped(|ui| {
                    retry = w::button(ui, p, "Повторить запись", Kind::Accent).clicked();
                    cancel = w::button(ui, p, "Остаться", Kind::Soft).clicked();
                    discard = w::button(ui, p, "Выйти без сохранения", Kind::Ghost).clicked();
                });
            });
        if retry || discard || cancel || modal.should_close() {
            self.preference_exit = PreferenceExit::default();
            if retry || discard {
                if retry {
                    self.preferences.request();
                } else {
                    self.preference_exit.discard = Some(ticket);
                }
                self.draining_auxiliary = true;
                ctx.request_repaint();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closing_after_settings_failure_requires_a_choice_per_revision() {
        let mut guard = PreferenceExit::default();
        assert!(!guard.ready(PreferenceState::Pending));
        assert!(guard.failure.is_none());
        assert!(!guard.ready(PreferenceState::Failed(10, "disk".into())));
        assert!(guard.failure.is_some());
        guard.failure = None;
        guard.discard = Some(10);
        assert!(guard.ready(PreferenceState::Failed(10, "disk".into())));
        assert!(!guard.ready(PreferenceState::Failed(11, "other".into())));
        assert_eq!(guard.discard, None);
        assert!(guard.ready(PreferenceState::Clean));
        assert!(guard.failure.is_none());
    }
}
