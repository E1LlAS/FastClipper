//! Live capture, Twitch account and local OBS controls.
use super::*;

#[derive(Debug, PartialEq, Eq)]
enum AccountAction {
    SignIn,
    Cancel,
    Disconnect,
}

fn twitch_account_panel(
    ui: &mut Ui, p: &Pal, cfg: &mut Config, signing_in: bool, needs_login: bool, status: (&str, bool),
) -> Option<AccountAction> {
    let connected = !cfg.token.is_empty();
    let available = cfg.twitch_connect_available();
    let notice = cfg.twitch_storage_notice();
    let local_hint = crate::t("Для сохранения клипов на компьютере подключать Twitch не нужно.");
    let mut action = None;
    section(ui, p, crate::t("Аккаунт Twitch"), |ui| {
        let mut hint_inline = false;
        if connected {
            let login = cfg.token_login.trim().trim_start_matches('@');
            let name = if login.is_empty() {
                crate::t("Аккаунт подключён").to_owned()
            } else {
                format!("@{login}")
            };
            ui.horizontal(|ui| {
                w::platform_icon(ui, login);
                ui.add(egui::Label::new(egui::RichText::new(name).font(w::fb(w::T_TEXT)).color(p.text)).wrap());
            });
        }

        if signing_in {
            ui.horizontal(|ui| {
                if w::button(ui, p, "Отмена", Kind::Soft).clicked() {
                    action = Some(AccountAction::Cancel);
                }
                w::wrap(ui, p, crate::t("Заверши вход в браузере."), w::T_TEXT, false);
            });
            if connected {
                w::wrap(ui, p, crate::t("Пока подключён прежний аккаунт."), w::T_HINT, true);
            }
        } else {
            if !available {
                w::wrap(ui, p, crate::t("Вход в Twitch недоступен в этом профиле Windows."), w::T_TEXT, false);
            } else if let Some(message) = notice {
                w::wrap(ui, p, message, w::T_HINT, true);
            }
            if !status.0.is_empty() {
                let ink = if status.1 { p.ok } else { p.danger };
                ui.add(egui::Label::new(egui::RichText::new(status.0).font(w::f(w::T_HINT)).color(ink)).wrap());
            }
            if available || connected {
                ui.horizontal_wrapped(|ui| {
                    if available {
                        let label = if needs_login || notice.is_some() {
                            "Войти снова"
                        } else if connected {
                            "Сменить аккаунт"
                        } else if !status.0.is_empty() && !status.1 {
                            "Повторить"
                        } else {
                            "Войти через Twitch"
                        };
                        let kind = if connected && !needs_login { Kind::Soft } else { Kind::Accent };
                        if w::button(ui, p, label, kind)
                            .on_hover_text(crate::t("Twitch откроется в браузере и попросит разрешение создавать клипы."))
                            .clicked()
                        {
                            action = Some(AccountAction::SignIn);
                        }
                        if !connected {
                            let hint = ui.painter().layout_no_wrap(local_hint.into(), w::f(w::T_HINT), p.muted);
                            if hint.size().x.ceil() <= ui.available_size_before_wrap().x {
                                ui.add(egui::Label::new(hint));
                                hint_inline = true;
                            }
                        }
                    }
                    if connected && w::button(ui, p, "Отключить", Kind::Soft).clicked() {
                        action = Some(AccountAction::Disconnect);
                    }
                });
            }
        }

        if connected {
            let label = crate::t("Создавать клип на Twitch с моего аккаунта");
            ui.horizontal(|ui| {
                w::toggle(ui, p, &mut cfg.twitch_clips).on_hover_text(label);
                w::wrap(ui, p, label, w::T_TEXT, false);
            });
        } else if !hint_inline {
            w::wrap(ui, p, local_hint, w::T_HINT, true);
        }
    });
    action
}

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
        let action = twitch_account_panel(
            ui, p, cfg, self.twitch_signing_in(), self.twitch_needs_login(),
            (&self.token_state.0, self.token_state.1),
        );
        match action {
            Some(AccountAction::SignIn) => self.start_twitch_login(ui.ctx()),
            Some(AccountAction::Cancel) => self.cancel_twitch_login(),
            Some(AccountAction::Disconnect) => return true,
            None => {}
        }
        false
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

#[cfg(all(test, windows))]
mod twitch_account_tests {
    use super::*;

    fn account_text(app: &mut App, ctx: &egui::Context, cfg: &mut Config, width: f32, theme: &str) -> Vec<String> {
        let p = w::palette(theme);
        w::apply_style(ctx, &p);
        let mut frame = ctx.run_ui(Default::default(), |ui| {
            ui.set_width(width);
            assert!(!app.settings_account(ui, &p, cfg));
        });
        frame.textures_delta.clear();
        frame.shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.job.text.clone()),
            _ => None,
        }).collect()
    }

    #[test]
    fn twitch_account_offers_one_sign_in_and_keeps_local_clips_optional() {
        isolated_app(|mut app, ctx| {
            let mut cfg = Config::default();
            app.token_state = Default::default();
            for (width, theme) in [(820., "dark"), (280., "glass_light")] {
                let labels = account_text(&mut app, &ctx, &mut cfg, width, theme);
                assert_eq!(labels.iter().filter(|s| *s == crate::t("Войти через Twitch")).count(), 1, "{labels:?}");
                assert!(labels.iter().any(|s| s == crate::t("Для сохранения клипов на компьютере подключать Twitch не нужно.")));
                let visible = labels.join(" ").to_lowercase();
                for forbidden in ["токен", "token", "clips:edit", "вставить", "пароль", "password"] {
                    assert!(!visible.contains(forbidden), "{visible}");
                }
                assert!(!labels.iter().any(|s| s == crate::t("Создавать клип на Twitch с моего аккаунта")));
            }
        });
    }

    #[test]
    fn twitch_account_shows_connected_login_switch_disconnect_and_separate_clip_choice() {
        isolated_app(|mut app, ctx| {
            let mut cfg = Config {
                token: "synthetic".into(), token_login: "studio_test".into(),
                twitch_clips: false, ..Default::default()
            };
            app.token_state = Default::default();
            for (width, theme) in [(820., "dark"), (280., "glass_light")] {
                let labels = account_text(&mut app, &ctx, &mut cfg, width, theme);
                assert!(labels.iter().any(|s| s.contains("studio_test")), "{labels:?}");
                for expected in ["Сменить аккаунт", "Отключить", "Создавать клип на Twitch с моего аккаунта"] {
                    assert!(labels.iter().any(|s| s == crate::t(expected)), "missing {expected} in {labels:?}");
                }
                assert!(!labels.iter().any(|s| s.contains("synthetic")));
                assert!(!cfg.twitch_clips);
            }
        });
    }

    #[test]
    fn twitch_account_local_hint_uses_one_row_when_it_fits_and_wraps_below_on_narrow_cards() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        for (width, theme) in [(820., "dark"), (280., "glass_light")] {
            let p = w::palette(theme);
            w::apply_style(&ctx, &p);
            let mut cfg = Config::default();
            let mut frame = ctx.run_ui(Default::default(), |ui| {
                ui.set_width(width);
                assert_eq!(twitch_account_panel(ui, &p, &mut cfg, false, false, ("", false)), None);
                assert!(ui.min_rect().width() <= width + 1.);
            });
            frame.textures_delta.clear();
            let login = w::test_button_rect(&ctx, "Войти через Twitch").expect("login button");
            let text = crate::t("Для сохранения клипов на компьютере подключать Twitch не нужно.");
            let hint = frame.shapes.iter().find_map(|s| {
                let egui::Shape::Text(t) = &s.shape else { return None };
                (t.galley.text() == text).then(|| t.visual_bounding_rect())
            }).expect("local clips hint");
            if width > 800. {
                assert!(hint.left() > login.right() && (login.top()..=login.bottom()).contains(&hint.center().y));
            } else {
                assert!(hint.top() >= login.bottom());
            }
        }
    }

    #[test]
    fn twitch_account_expired_session_offers_sign_in_again_without_disconnecting() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let p = w::palette("glass_dark");
        w::apply_style(&ctx, &p);
        let mut cfg = Config {
            token: "synthetic".into(), token_login: "studio_test".into(),
            twitch_clips: true, ..Default::default()
        };
        let before = cfg.clone();
        ctx.run_ui(Default::default(), |ui| {
            ui.set_width(280.);
            assert_eq!(twitch_account_panel(ui, &p, &mut cfg, false, true, ("", false)), None);
        }).textures_delta.clear();
        assert!(w::test_button_rect(&ctx, "Войти снова").is_some());
        assert!(w::test_button_rect(&ctx, "Отключить").is_some());
        assert!(w::test_button_rect(&ctx, "Сменить аккаунт").is_none());
        assert!(cfg == before);
    }

    #[test]
    fn twitch_account_waiting_allows_cancel_without_replacing_the_connected_account() {
        for (width, theme) in [(280., "glass_light"), (820., "dark")] {
            for switching in [false, true] {
                let ctx = egui::Context::default();
                w::setup_fonts(&ctx);
                let p = w::palette(theme);
                w::apply_style(&ctx, &p);
                let mut cfg = Config::default();
                if switching {
                    cfg.token = "synthetic".into();
                    cfg.token_login = "studio_test".into();
                }
                let before = cfg.clone();
                let mut draw = |events| {
                    let mut action = None;
                    let input = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(width, 420.))),
                        focused: true, events, ..Default::default()
                    };
                    let mut frame = ctx.run_ui(input, |ui| {
                        action = twitch_account_panel(ui, &p, &mut cfg, true, false, ("", false));
                    });
                    frame.textures_delta.clear();
                    let visible = |part: &str| frame.shapes.iter().any(|s| {
                        matches!(&s.shape, egui::Shape::Text(t) if t.galley.text().contains(part))
                    });
                    assert!(visible(crate::t("Заверши вход в браузере.")));
                    assert_eq!(visible("studio_test"), switching);
                    assert!(!visible(crate::t("Сменить аккаунт")) && !visible(crate::t("Отключить")));
                    action
                };
                assert_eq!(draw(vec![]), None);
                let cancel = w::test_button_rect(&ctx, "Отмена").expect("visible cancel");
                assert!(cancel.width() >= w::CTL_H && cancel.height() >= w::CTL_H - 1.);
                let pos = cancel.center();
                assert_eq!(draw(vec![egui::Event::PointerMoved(pos)]), None);
                for pressed in [true, false] {
                    let action = draw(vec![egui::Event::PointerButton {
                        pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default(),
                    }]);
                    assert_eq!(action, (!pressed).then_some(AccountAction::Cancel));
                }
                assert!(cfg == before);
            }
        }
    }

    #[test]
    fn twitch_account_failed_login_offers_retry_without_manual_entry() {
        isolated_app(|mut app, ctx| {
            let mut cfg = Config::default();
            app.token_state = ("Sign-in failed".into(), false);
            let labels = account_text(&mut app, &ctx, &mut cfg, 340., "light");
            assert!(labels.iter().any(|s| s == "Sign-in failed"), "{labels:?}");
            assert!(labels.iter().any(|s| s == crate::t("Повторить")), "{labels:?}");
        });
    }
}
