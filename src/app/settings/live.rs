//! Live capture, Twitch account and local OBS controls.
use super::*;

impl App {
    pub(super) fn settings_live_clips(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut Config) {
        section(ui, p, crate::t("Клипы во время эфира"), |ui| {
            w::check(
                ui,
                p,
                &mut cfg.shared_live,
                "Общие настройки эфира для всех стримеров",
            );
            w::wrap(
                ui,
                p,
                if cfg.shared_live {
                    crate::t("У всех стримеров одни настройки. Сними галочку, чтобы вернуть личные настройки.")
                } else {
                    crate::t("Эти параметры действуют по умолчанию. Изменить их для одного стримера можно при добавлении или через шестерёнку на его карточке.")
                },
                w::T_HINT,
                true,
            );
            ui.add_space(w::GAP_S);
            live_options::controls(ui, p, &mut cfg.live);
        })
    }

    pub(super) fn settings_account(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut Config) -> bool {
        let mut disconnect_twitch = false;
        section(ui, p, crate::t("Аккаунт Twitch"), |ui| {
            if cfg.token.is_empty() && cfg.twitch_connect_available() {
                w::label(
                    ui,
                    p,
                    crate::t("Для сохранения клипов на компьютере подключать Twitch не нужно."),
                    w::T_HINT,
                    true,
                );
                ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        for line in [
                            crate::t("Если подключить аккаунт, момент из эфира сразу становится клипом и на Twitch. Для этого нужен токен:"),
                            crate::t("1.  Нажми «Где взять токен»: откроется сайт, где его выдают."),
                            crate::t("2.  Выбери там Custom Scope Token, включи только clips:edit и нажми Generate Token."),
                            crate::t("3.  Войди в свой Twitch и скопируй строку Access Token."),
                            crate::t("4.  Вернись сюда, нажми «Вставить», потом «Подключить»."),
                        ] {
                            w::wrap(ui, p, line, w::T_TEXT, false);
                        }
                    });
                ui.horizontal(|ui| {
                    if w::button(ui, p, "Где взять токен", Kind::Soft)
                        .on_hover_text(TOKEN_SITE)
                        .clicked()
                    {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(TOKEN_SITE));
                    }
                    w::wrap(
                        ui,
                        p,
                        crate::t("Токен даёт право только создавать клипы. Пароль от аккаунта программе не нужен."),
                        w::T_HINT,
                        true,
                    );
                });
                {
                    let (mut paste, mut on) = (false, false);
                    w::secret_row(
                        ui,
                        p,
                        &mut self.token_input,
                        "вставь токен с правом clips:edit",
                        |ui| {
                            on = ui
                                .add_enabled_ui(!self.token_checking, |ui| {
                                    w::button(ui, p, "Подключить", Kind::Accent)
                                })
                                .inner
                                .clicked();
                            paste = w::button(ui, p, "Вставить", Kind::Soft)
                                .on_hover_text(crate::t("Вставить токен из буфера обмена"))
                                .clicked();
                        },
                    );
                    if paste {
                        match arboard::Clipboard::new().and_then(|mut c| c.get_text()) {
                            Ok(t) => self.token_input = t.trim().to_string(),
                            Err(_) => self.token_state = (crate::t("В буфере обмена нет текста.").into(), false),
                        }
                    }
                    if on {
                        let raw = self.token_input.trim().to_string();
                        if raw.is_empty() {
                            self.token_state = (crate::t("Вставь токен в поле выше.").into(), false);
                        } else {
                            self.token_checking = true;
                            self.token_state = (crate::t("Проверяю токен…").into(), false);
                            let tx = self.eng.tx.clone();
                            std::thread::spawn(move || {
                                let _ = tx.send(Event::Token(twitch::validate_token(&raw)));
                            });
                        }
                    }
                }
            } else if !cfg.token.is_empty() && w::button(ui, p, "Отключить Twitch", Kind::Soft).clicked()
            {
                disconnect_twitch = true;
            }
            if !self.token_state.0.is_empty() {
                ui.label(
                    egui::RichText::new(&self.token_state.0)
                        .font(w::f(w::T_HINT))
                        .color(if self.token_state.1 { p.ok } else { p.muted }),
                );
            }
            if !cfg.token.is_empty() {
                ui.horizontal(|ui| {
                    w::form_label(ui, p, "Создавать клип на Twitch с моего аккаунта", 300.0, false);
                    w::toggle(ui, p, &mut cfg.twitch_clips);
                });
            }
        });
        disconnect_twitch
    }

    pub(super) fn settings_obs(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut Config) {
        section(ui, p, "OBS Studio", |ui| {
            w::wrap(
                ui, p,
                crate::t("Если играешь или стримишь с этого ПК, подключи OBS и включи буфер повтора. Кнопка сверху сохранит последние секунды игры в «Клипы», даже без эфира. Для нарезки чужих стримов OBS не нужен."),
                w::T_TEXT, false,
            );
            if w::check(
                ui,
                p,
                &mut cfg.show_obs_button,
                "Показывать кнопку повтора после подключения OBS",
            )
            .changed()
            {
                if !cfg.show_obs_button {
                    self.obs_quick.close();
                }
                if matches!(
                    self.toast.as_ref().and_then(|t| t.action.as_ref()),
                    Some(ToastAction::RestoreObsButton)
                ) {
                    self.toast = None;
                }
                ui.ctx().request_repaint();
            }
            w::line(ui, p);
            self.studio_link.controls(ui, p, &self.eng);
        })
    }
}
