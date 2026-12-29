//! Theme, font, and mascot controls.
use super::*;

impl App {
    fn color_row(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut Config, title: &str, target: usize) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            w::form_label(ui, p, title, 141.0, false);
            let cur = cfg.color(target).clone();
            let mut pick: Option<String> = None;
            // первый кружок – «как задумано темой»: у лого в праздничной теме это его родной цвет, иначе цвет акцента
            // тема берётся та, что сейчас на экране: кружки должны совпадать с тем, что видит человек
            let base = w::palette_with(&self.theme, &w::accent_ui::effective_hex(&self.theme, cfg), "");
            // первый кружок ряда – цвет по умолчанию: у акцента это цвет темы, у лого – его родной цвет
            // (в праздничной теме) или цвет акцента. Дальше все готовые цвета, кроме совпавшего с первым:
            // два одинаковых кружка путали.
            let (base_col, base_tip) = if target == 2 {
                (crate::logo::HELPER_YELLOW, crate::t("Родной жёлтый"))
            } else if target == 1 {
                (
                    base.logo,
                    if base.festive {
                        crate::t("Как в теме")
                    } else {
                        crate::t("Как акцент")
                    },
                )
            } else {
                (w::palette(&self.theme).accent, crate::t("Цвет темы"))
            };
            let base_hex = w::to_hex(base_col);
            let mut preset = cur.is_empty() || cur == base_hex;
            if w::swatch(ui, p, base_col, preset, base_tip).clicked() {
                pick = Some(String::new());
            }
            for (name, v) in w::ACCENTS.iter() {
                let hx = format!("{v:06x}");
                if hx == base_hex {
                    continue;
                }
                preset |= cur == hx;
                if w::swatch(ui, p, w::parse_hex(&hx).unwrap(), cur == hx, name).clicked() {
                    pick = Some(hx);
                }
            }
            let custom = if preset { None } else { w::parse_hex(&cur) };
            if w::palette_swatch(ui, p, custom).clicked() {
                self.palette_open = Some(target);
            }
            if let Some(v) = pick {
                cfg.set_color(target, v);
                self.pal = w::configured(&self.theme, cfg);
                w::apply_style(ui.ctx(), &self.pal);
            }
        });
    }

    pub(super) fn settings_appearance(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut Config) {
        section(ui, p, crate::t("Оформление"), |ui| {
            ui.horizontal_wrapped(|ui| {
                w::form_label(ui, p, "Язык интерфейса", 140., false);
                let mut selected = usize::from(cfg.ui_language == crate::i18n::Language::En);
                if w::seg(ui, p, "interface-language", &["Русский", "English"], &mut selected) {
                    cfg.ui_language = if selected == 1 { crate::i18n::Language::En } else { crate::i18n::Language::Ru };
                    ui.ctx().request_repaint();
                }
            });
            ui.vertical(|ui| {
                if let Some(theme) = w::theme_picker(ui, p, &self.theme) {
                    self.theme = theme.into();
                    cfg.theme = self.theme.clone();
                    self.pal = w::configured(&self.theme, cfg);
                    w::apply_style(ui.ctx(), &self.pal);
                }
            });
            if self.theme.starts_with("ny") {
                w::check(ui,p,&mut cfg.winter_snow,"Интерактивный снег").on_hover_text(crate::t("Зажми левую кнопку и прокати снежок. Поставь шары друг на друга, чтобы собрать снеговика. Три быстрых клика его разбивают."));
                w::label(
                    ui,
                    p,
                    if cfg.logo_calm {
                        crate::t("В спокойном режиме снег выключен.")
                    } else {
                        crate::t("Проведи по снегу с зажатой левой кнопкой. Чем больше нижний снежок, тем больший вес он выдержит.")
                    },
                    w::T_HINT,
                    true,
                );
            }
            if matches!(self.theme.as_str(), "glass_light" | "glass_dark") {
                ui.horizontal_wrapped(|ui| {
                    w::form_label(ui, p, "Вид стекла", 140., false);
                    let mut dark = usize::from(self.theme == "glass_dark");
                    if w::seg(ui, p, "glass_tone", &["Светлый", "Тёмный"], &mut dark) {
                        self.theme = (if dark == 0 { "glass_light" } else { "glass_dark" }).into();
                        cfg.theme = self.theme.clone();
                        self.pal = w::configured(&self.theme, cfg);
                        w::apply_style(ui.ctx(), &self.pal);
                    }
                });
                let wall_changed = w::wall_picker(ui, p, &mut cfg.glass_wallpaper);
                let motion_changed = w::glass_motion_picker(ui, p, &mut cfg.glass_motion);
                if wall_changed || motion_changed {
                    // Native controls keep a copy of the palette in the egui context.
                    self.pal = w::configured(&self.theme, cfg);
                    w::sync_glass_controls(ui.ctx(), &self.pal);
                    ui.ctx().request_repaint();
                }
            }
            if w::accent_ui::settings(ui, p, &self.theme, cfg) {
                self.pal = w::configured(&self.theme, cfg);
                w::apply_style(ui.ctx(), &self.pal);
            }
        })
    }

    pub(super) fn settings_font(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut Config) {
        section(ui, p, crate::t("Шрифт"), |ui| {
            w::ui_fonts::settings(ui, p, cfg);
        })
    }

    pub(super) fn settings_mascot(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut Config) {
        section(ui, p, crate::t("Фастик"), |ui| {
            crate::logo::preview(ui, p);
            if !p.glass {
                self.color_row(ui, p, cfg, crate::t("Цвет Фастика"), 1);
            }
            let row = |ui: &mut Ui, title: &str| {
                ui.spacing_mut().item_spacing.x = 2.;
                w::form_label(ui, p, title, 141., false);
                ui.spacing_mut().item_spacing.x = 16.;
            };
            ui.horizontal_wrapped(|ui| {
                    row(ui, crate::t("Поведение"));
                    w::check(ui, p, &mut cfg.logo_calm, "Спокойный режим")
                        .on_hover_text(crate::t("Отключить автоматические сценки, полёты, сдвиг курсора, снег и реакции значков на наведение"));
                    ui.add_enabled_ui(!cfg.logo_calm, |ui| {
                        w::check(ui,p,&mut cfg.logo_nudge,"Самолётик двигает курсор")
                            .on_hover_text(crate::t("Если курсор долго стоит на месте, самолётик может сдвинуть его на несколько пикселей."));
                    });
                });
            if cfg.logo_calm {
                w::label(
                    ui,
                    p,
                    crate::t("Автоматические сценки на паузе. Предпросмотр доступен."),
                    w::T_HINT,
                    true,
                );
            }
            ui.horizontal_wrapped(|ui| {
                row(ui, crate::t("В свободное время"));
                let s = &mut cfg.scenes;
                w::check(ui, p, &mut s.phone, "Телефон");
                w::check(ui, p, &mut s.movie, "Кино");
                w::check(ui, p, &mut s.book, "Книга");
                w::check(ui, p, &mut s.tea, "Чай");
                w::check(ui, p, &mut s.ball, "Мяч");
            });
            ui.horizontal_wrapped(|ui| {
                row(ui, crate::t("Во время работы"));
                w::check(ui, p, &mut cfg.scenes.code, "Кодить при обработке");
                w::check(ui, p, &mut cfg.scenes.clap, "Хлопушка при новом клипе");
            });
            if cfg.scenes.phone || cfg.scenes.movie {
                ui.horizontal_wrapped(|ui| {
                    row(ui, crate::t("Телефон и кино"));
                    let mut duration = usize::from(cfg.scenes.short);
                    if w::seg(ui, p, "scene_duration", &["Надолго", "Коротко"], &mut duration) {
                        cfg.scenes.short = duration == 1;
                    }
                    w::label(
                        ui,
                        p,
                        if cfg.scenes.short {
                            crate::t("18–21 с")
                        } else {
                            crate::t("Телефон до 5 мин, кино до 10 мин")
                        },
                        w::T_HINT,
                        true,
                    );
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                row(ui, crate::t("Помощник"));
                w::toggle(ui, p, &mut cfg.scenes.helper).on_hover_text(crate::t("Показывать помощника в сценках"));
            });
            if cfg.scenes.helper {
                if !p.glass {
                    self.color_row(ui, p, cfg, crate::t("Цвет помощника"), 2);
                }
                ui.horizontal(|ui| {
                    row(ui, crate::t("Глаза помощника"));
                    if w::seg(
                        ui,
                        p,
                        "helper_eyes",
                        &["Авто", "Чёрные", "Белые"],
                        &mut cfg.helper_eyes,
                    ) {
                        self.pal = w::configured(&self.theme, cfg);
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    row(ui, crate::t("Занятия"));
                    let s = &mut cfg.scenes;
                    if s.phone {
                        w::check(ui, p, &mut s.share, "Смотреть вместе");
                    }
                    w::check(ui, p, &mut s.tuck, "Укрывать одеялом");
                    w::check(ui, p, &mut s.peek, "Выглядывать");
                    w::check(ui, p, &mut s.sweep, "Подметать");
                });
            }
            w::label(ui, p, crate::t("Вместе с помощником"), w::T_HEAD, false);
            if !cfg.scenes.helper {
                w::label(
                    ui,
                    p,
                    crate::t("Включи помощника, чтобы показать совместные сценки."),
                    w::T_HINT,
                    true,
                );
            }
            crate::logo::job_scenes::settings(ui, p, &mut cfg.scenes, &crate::logo::job_scenes::TOGETHER);
            self.pal.scenes = cfg.scenes;
            crate::logo::NUDGE_ON.store(cfg.logo_nudge && !cfg.logo_calm, std::sync::atomic::Ordering::Relaxed);
            crate::logo::CALM.store(cfg.logo_calm, std::sync::atomic::Ordering::Relaxed);
        })
    }
}
