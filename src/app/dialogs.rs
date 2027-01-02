//! Модальные окна. Порядок проверок определяет, какое окно получает ввод.
use super::*;

fn deletion_warning(ids: &[String], reset_only: bool, has_draft: impl Fn(&str) -> bool) -> Option<String> {
    if reset_only {
        return None;
    }
    let count = ids.iter().filter(|id| has_draft(id.as_str())).count();
    (count > 0).then(|| crate::tf!("Черновики с монтажом ({count}) тоже удалятся. Отменить удаление нельзя."))
}

#[test]
fn clip_deletion_warns_about_only_the_selected_drafts() {
    let ids = ["clip", "draft-1", "draft-2"].map(String::from);
    let has_draft = |id: &str| id.starts_with("draft-");
    assert!(deletion_warning(&ids, true, has_draft).is_none());
    assert!(deletion_warning(&ids[..1], false, has_draft).is_none());
    assert!(deletion_warning(&ids[1..2], false, has_draft).unwrap().contains("(1)"));
    assert!(deletion_warning(&ids, false, has_draft).unwrap().contains("(2)"));
}

impl App {
    pub(super) fn modals(&mut self, ui: &mut Ui, p: &Pal) {
        legal::show(ui, p);
        if self.speech_install.is_some() {
            self.show_speech_install(ui, p);
            return;
        }
        if self.speech_setup {
            self.speech_setup_dialog(ui, p);
            return;
        }
        if self.remove_group.is_some() {
            self.remove_dialog(ui, p);
            return;
        }
        if !self.live_dialogs.is_empty() {
            self.live_dialog(ui, p);
            return;
        }
        if self.restore.is_some() {
            self.restore_window(ui, p);
            return;
        }
        if self.draft_open_choice.is_some() {
            self.draft_source_window(ui, p);
            return;
        }
        if self.video_tools_dialog(ui, p) {
            return;
        }
        if let Some(target) = self.palette_open {
            self.palette_dialog(ui, p, target);
            return;
        }
        if let Some(dir) = self.setup_dir.clone() {
            self.setup_dialog(ui, p, dir);
            return;
        }
        if let Some(pick) = self.confirm_uninstall.take() {
            self.uninstall_dialog(ui, p, pick);
            return;
        }
        self.ready_window(ui, p);
        if let Some(mut dlg) = self.compilation_dlg.take() {
            if dlg.show(ui.ctx(), p, &self.eng) {
                self.compilation_dlg = Some(dlg);
            }
            return;
        }
        if let Some(mut dlg) = self.extend_dlg.take() {
            if dlg.show(ui.ctx(), p, &self.eng) {
                self.extend_dlg = Some(dlg);
            }
            return;
        }
        if let Some(mut dlg) = self.transcript_dlg.take() {
            if dlg.show(ui.ctx(), p, &self.eng) {
                self.transcript_dlg = Some(dlg);
            }
            return;
        }
        if self.activity.show(ui, p, &self.eng) {
            return;
        }
        self.recording_window(ui, p);
        if let Some((ids, drafts)) = self.confirm_delete.clone() {
            self.delete_dialog(ui, p, ids, drafts);
        }
        if self.chat_pick.is_some() {
            self.chat_area_dialog(ui, p);
        }
    }

    fn neural_toggle(&mut self, ui: &mut Ui, p: &Pal) -> bool {
        let mut enabled = self.cfg(|c| c.neural_enabled);
        ui.horizontal(|ui| {
            if w::toggle(ui, p, &mut enabled).changed() {
                self.set_cfg(|c| c.neural_enabled = enabled);
                store::set_neural(enabled, self.cfg(|c| c.neural_cpu));
            }
            w::label(ui, p, crate::t("Использовать нейросети"), w::T_TEXT, false);
        });
        enabled
    }

    fn speech_setup_dialog(&mut self, ui: &mut Ui, p: &Pal) {
        let size = ui.ctx().content_rect().size();
        let dialog = egui::Modal::new(Id::unique("speech-setup"))
            .backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(20))
            .show(ui.ctx(), |ui| {
                ui.set_width((size.x - 64.).clamp(240., 510.));
                w::title(ui, p, crate::t("Модели речи"), w::T_HEAD);
                let enabled = self.neural_toggle(ui, p);
                w::modal_scroll((size.y - 180.).clamp(96., 360.))
                    .auto_shrink([false, true])
                    .show(ui, |ui| self.components.speech_models_ui(ui, p, enabled));
                ui.add_space(w::GAP_S);
                w::button(ui, p, "Закрыть", Kind::Soft).clicked()
            });
        if dialog.inner || dialog.should_close() {
            self.speech_setup = false;
        }
    }

    fn palette_dialog(&mut self, ui: &mut Ui, p: &Pal, mut target: usize) {
        let fixed = w::accent_ui::locked(&self.theme);
        if fixed && target == 0 {
            self.palette_open = None;
            return;
        }
        let mut close = false;
        let resp = egui::Modal::new(Id::unique("palette"))
            .backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(22))
            .show(ui.ctx(), |ui| {
                ui.set_width(760.0);
                w::title(ui, p, crate::t("Свои цвета"), w::T_TITLE);
                ui.add_space(w::GAP_S);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(380.0);
                        if fixed {
                            let mut mascot = usize::from(target == 2);
                            w::seg(ui, p, "palette_mascot", &["Фастик", "Помощник"], &mut mascot);
                            target = mascot + 1;
                        } else {
                            w::seg(
                                ui,
                                p,
                                "palette_target",
                                &["Акцент", "Фастик", "Помощник"],
                                &mut target,
                            );
                        }
                        ui.add_space(8.0);
                        let cur = self.cfg(|c| c.color(target).clone());
                        let mut c = w::parse_hex(&cur).unwrap_or(match target {
                            1 => p.logo,
                            2 => p.helper.body,
                            _ => p.accent,
                        });
                        let mut pick: Option<String> = None;
                        if w::color_picker(ui, p, &mut c, 380.0, 250.0) {
                            pick = Some(w::to_hex(c));
                        }
                        ui.add_space(w::GAP_XS);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            let now_hex = w::to_hex(c);
                            for (name, v) in w::ACCENTS.iter() {
                                let hx = format!("{v:06x}");
                                if w::swatch(ui, p, w::parse_hex(&hx).unwrap(), now_hex == hx, name).clicked()
                                {
                                    pick = Some(hx);
                                }
                            }
                        });
                        // пока тянут ползунок, цвет меняется каждый кадр: на диск пишем один раз, при закрытии окна
                        if let Some(v) = pick.filter(|v| *v != cur) {
                            {
                                let mut st = self.store.lock().unwrap();
                                st.cfg.set_color(target, v);
                            }
                            self.repal(ui.ctx());
                        }
                    });
                    ui.add_space(20.0);
                    ui.vertical(|ui| {
                        ui.add_space(w::CTL_H + w::GAP_S + ui.spacing().item_spacing.y - 22.0);
                        w::label(ui, p, crate::t("Как это будет выглядеть"), w::T_HINT, true);
                        if target == 2 {
                            crate::logo::helper_preview(ui, &self.pal, 64.);
                        } else {
                            w::theme_preview(ui, &self.pal);
                        }
                        ui.add_space(10.0);
                        w::wrap(
                            ui,
                            p,
                            crate::t("Цвет меняется сразу. Для Фастика и помощника можно выбрать разные цвета.")
                                .to_string(),
                            w::T_HINT,
                            true,
                        );
                    });
                });
                ui.add_space(w::GAP_L);
                ui.horizontal(|ui| {
                    if w::button(ui, p, "Вернуть родные цвета", Kind::Soft).clicked() {
                        self.set_cfg(|c| {
                            if !fixed {
                                c.set_color(0, String::new());
                            }
                            c.logo_color = String::new();
                            c.helper_color.clear();
                            c.helper_eyes = 0;
                        });
                        self.repal(ui.ctx());
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if w::button_sized(ui, p, "Готово", Kind::Accent, 120.0).clicked() {
                            close = true;
                        }
                    });
                });
            });
        self.palette_open = if close || resp.should_close() {
            None
        } else {
            Some(target)
        };
        if self.palette_open.is_none() {
            self.preferences.request();
        }
    }

    fn setup_advanced(&mut self, ui: &mut Ui, p: &Pal) -> (bool, bool) {
        w::title(ui, p, crate::t("Цвет"), w::T_TEXT);
        if w::accent_ui::locked(&self.theme) {
            w::accent_ui::fixed_controls(ui, &self.pal);
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let cur = self.cfg(|c| c.accent.clone());
                let theme_col = w::palette(&self.theme).accent;
                let theme_hex = w::to_hex(theme_col);
                if w::swatch(ui, p, theme_col, cur.is_empty() || cur == theme_hex, "Цвет темы").clicked() {
                    self.set_cfg(|c| c.set_color(0, String::new()));
                    self.repal(ui.ctx());
                }
                for (name, v) in w::ACCENTS.iter() {
                    let hx = format!("{v:06x}");
                    if hx == theme_hex {
                        continue;
                    }
                    if w::swatch(ui, p, w::parse_hex(&hx).unwrap(), cur == hx, name).clicked() {
                        self.set_cfg(|c| c.set_color(0, hx));
                        self.repal(ui.ctx());
                    }
                }
                // любой свой цвет: то же окно палитры, что в настройках. Пока оно открыто, это окно ждёт
                // (self.setup_dir не трогается), после «Готово» оно возвращается с выбранным цветом
                ui.add_space(10.0);
                if w::button(ui, p, "Палитра", Kind::Soft).on_hover_text(crate::t("Любой цвет: большая палитра и окно, где сразу видно результат")).clicked() {
                    self.palette_open = Some(0);
                }
            });
        }
        ui.add_space(w::GAP_M);
        w::title(ui, p, crate::t("Качество видео"), w::T_TEXT);
        w::wrap(ui, p, crate::t("Чем выше разрешение, тем больше файл. Качество зависит от исходного видео."), w::T_HINT, true);
        let q = [480u32, 720, 1080, 1440];
        let mut qi = q.iter().position(|x| *x == self.cfg(|c| c.quality)).unwrap_or(2);
        if w::seg_fit(ui, p, "setup_qual", &["480", "720", "1080", "2K"], &mut qi) {
            self.set_cfg(|c| c.quality = q[qi]);
        }
        ui.add_space(w::GAP_M);
        w::title(ui, p, crate::t("Первый канал · необязательно"), w::T_TEXT);
        let nick = w::input(ui, p, &mut self.setup_nick, "Ник или ссылка на канал", ui.available_width());
        if ui.ctx().data_mut(|d| d.remove_temp::<bool>(Id::unique("setup_focus_channel"))).unwrap_or(false) {
            nick.request_focus();
            nick.scroll_to_me(Some(egui::Align::Center));
        }
        live_options::choose_site(ui, p, "setup_site", &self.setup_nick, &mut self.setup_site);
        let error = live_options::channel(&self.setup_nick, self.setup_site).err().filter(|_| !self.setup_nick.trim().is_empty());
        let bad_nick = error.is_some();
        let enter = nick.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if let Some(hint) = error {
            w::wrap(ui, p, hint, w::T_HINT, false);
        } else if let Ok(login) = live_options::channel(&self.setup_nick,self.setup_site) {
            w::wrap(ui,p,if crate::youtube_live::is(&login) {
                crate::t("FastClipper будет автоматически сохранять моменты из эфиров канала.")
            } else {
                crate::t("FastClipper будет сохранять моменты из эфиров и скачает лучшие клипы зрителей.")
            },w::T_HINT,true);
        }
        (enter, bad_nick)
    }

    fn setup_content(&mut self, ui: &mut Ui, p: &Pal, dir: &mut String) -> (bool, bool) {
        let header = |ui: &mut Ui, title: Option<&str>, button: &str| {
            ui.horizontal(|ui| {
                if let Some(title) = title {
                    w::title(ui, p, crate::t(title), w::T_HEAD);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if matches!(button, "Свернуть" | "Развернуть") {
                        let width = w::button_width(ui, "Свернуть").max(w::button_width(ui, "Развернуть"));
                        if width > ui.available_width() {
                            return w::button_compact(ui, p, button, Kind::Soft, true).clicked();
                        }
                        w::button_sized(ui, p, button, Kind::Soft, width).clicked()
                    } else {
                        w::button(ui, p, button, Kind::Soft).clicked()
                    }
                }).inner
            }).inner
        };

        w::title(ui, p, crate::t("Папка для клипов и записей"), w::T_HEAD);
        let shown = store::root_in(std::path::Path::new(dir.as_str())).to_string_lossy().to_string();
        let pick = ui.allocate_ui_with_layout(
            vec2(ui.available_width(), w::CTL_H),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                let pick = w::button(ui, p, "Выбрать", Kind::Soft).clicked();
                let width = ui.available_width();
                let mut short = fit_text(ui.painter(), &shown, w::f(w::T_TEXT), width - 22., true);
                w::input_ex(ui, p, &mut short, "", width, false, false).on_disabled_hover_text(shown);
                pick
            },
        ).inner;
        if pick && let Some(d) = rfd::FileDialog::new().set_directory(dir.as_str()).pick_folder() {
            *dir = d.to_string_lossy().to_string();
        }
        ui.add_space(w::GAP_S);
        ui.separator();
        let toggle = if self.desk.advanced { "Свернуть" } else { "Развернуть" };
        if header(ui, Some("Дополнительные настройки"), toggle) {
            self.desk.advanced = !self.desk.advanced;
            self.setup_models = false;
        }
        if self.desk.advanced || self.test_setup_go {
            w::title(ui, p, crate::t("Тема"), w::T_HEAD);
            if let Some(theme) = w::theme_picker(ui, p, &self.theme) {
                self.theme = theme.into();
                self.set_cfg(|c| c.theme = theme.into());
                self.repal(ui.ctx());
            }
            ui.add_space(w::GAP_XS);
            let channel = self.setup_advanced(ui, p);
            ui.separator();
            let manage = if self.setup_models { "Свернуть" } else { "Управление моделями" };
            if header(ui, Some("Нейросети"), manage) {
                self.setup_models = !self.setup_models;
            }
            if self.setup_models {
                let enabled = self.neural_toggle(ui, p);
                self.components.model_summary(ui, p, enabled);
                self.components.models_ui(ui, p, enabled);
            } else if !self.components.model_progress(ui, p) {
                w::wrap(ui, p, crate::t("Для обычного монтажа модели не нужны. Для речи по умолчанию используется TinyASR. Другие модели можно установить отдельно."), w::T_HINT, true);
            }
            return channel;
        }
        if self.components.model_progress(ui, p) {
            w::wrap(ui, p, crate::t("Модели устанавливаются в фоне. Можно продолжить настройку."), w::T_HINT, true);
        }
        let mut bad_nick = false;
        if !self.setup_nick.trim().is_empty() {
            // Скрытие блока не сбрасывает ник и не прячет ошибку или фоновую загрузку.
            bad_nick=live_options::channel(&self.setup_nick,self.setup_site).is_err();
            if !bad_nick {
                w::wrap(ui,p,crate::t("Канал выбран. Уточнить или убрать его можно в параметрах."),w::T_HINT,true);
            }
        }
        (false, bad_nick)
    }

    fn setup_dialog(&mut self, ui: &mut Ui, p: &Pal, mut dir: String) {
        let mut done = false;
        egui::Modal::new(Id::unique("setup")).backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(22)).show(ui.ctx(), |ui| {
            ui.set_width((ui.ctx().content_rect().width() - 72.).clamp(280., 580.));
            let en = crate::i18n::english();
            let switch = if en { "Русский" } else { "English" };
            let heading = ui.horizontal(|ui| {
                logo(ui, p, 44., self.now());
                let room = (ui.available_width() - ui.spacing().item_spacing.x - w::button_width(ui, switch)).max(60.);
                ui.vertical(|ui| {
                    ui.set_width(room);
                    ui.spacing_mut().item_spacing.y = 1.;
                    let title = crate::t("Добро пожаловать в FastClipper");
                    let subtitle = crate::t("Здесь можно делать клипы из эфиров, записей и своих видео.");
                    let text_height = ui.painter().layout(title.into(), w::fb(w::T_TITLE), p.text, room).size().y
                        + 1. + ui.painter().layout(subtitle.into(), w::f(w::T_TEXT), p.muted, room).size().y;
                    ui.add_space(((44. - text_height) * 0.5).max(0.));
                    w::title(ui, p, title, w::T_TITLE);
                    w::wrap(ui, p, subtitle, w::T_TEXT, true);
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if w::button(ui, p, switch, Kind::Soft).clicked() {
                        let language = if en { crate::i18n::Language::Ru } else { crate::i18n::Language::En };
                        self.set_cfg(|cfg| cfg.ui_language = language);
                        crate::i18n::set(language);
                        ui.ctx().request_repaint();
                    }
                });
            });
            // Keep the title and Start button visible, with one continuous scroll
            // region for the form even on a small display or at high DPI.
            let height = ui.ctx().content_rect().height();
            let compact = height < 740.;
            let gap = if compact { w::GAP_S } else { w::GAP_L };
            let fixed = 72. + heading.response.rect.height() + w::CTL_H + 2. * (gap + ui.spacing().item_spacing.y);
            ui.add_space(gap);
            let (enter, bad_nick) = w::modal_scroll((height - fixed).max(82.))
                .id_salt(("setup_body", self.setup_models, self.desk.advanced))
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    // Keep the channel input with its label on a 680 pt window.
                    // Only tighten gaps within groups, preserving section spacing.
                    if compact && self.desk.advanced {
                        ui.spacing_mut().item_spacing.y = w::GAP_XS;
                    }
                    let input = self.setup_content(ui, p, &mut dir);
                    self.components.setup_info(ui, p, self.desk.advanced);
                    input
                })
                .inner;
            ui.add_space(gap);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), w::CTL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // самопроверка с FC_SETUP_NICK вписывает ник и нажимает «Начать» сама
                let auto = std::mem::take(&mut self.test_setup_go);
                if bad_nick && !self.components.downloading() {
                    // This stays visible even when the channel section is collapsed or scrolled away.
                    if w::button(ui, p, "Проверить канал", Kind::Soft).clicked() {
                        self.setup_models = false;
                        self.desk.advanced = true;
                        ui.ctx().data_mut(|d| d.insert_temp(Id::unique("setup_focus_channel"), true));
                        ui.ctx().request_repaint();
                    }
                } else {
                    done = (auto || self.components.setup_actions(ui, p, enter)) && !bad_nick;
                }
            });
        });
        if done {
            let root = store::root_in(std::path::Path::new(&dir));
            if std::fs::create_dir_all(&root).is_err() {
                self.say_err(crate::t("Не удалось создать папку. Выбери другое место для сохранения."));
                self.setup_dir = Some(dir);
            } else {
                store::mark_own(&root);
                let r = root.to_string_lossy().to_string();
                self.set_cfg(|c| {
                    c.out_dir = r;
                    c.edited_dir = String::new();
                    c.setup_done = true;
                });
                // остальные папки заводятся в фоне, окно не ждёт
                std::thread::spawn(move || {
                    for c in store::MEDIA_DIRS.iter().chain(store::CATEGORIES) {
                        let _ = std::fs::create_dir_all(root.join(c));
                    }
                });
                self.setup_dir = None;
                self.say(crate::tf!("Папка для видео — {}", self.cfg(|c| c.out_dir.clone())));
                // ник из приветственного окна: добавляем стримера тем же путём, что и поле слева,
                // а когда он появится в списке, сразу собираем клипы его зрителей (см. collect_after в events)
                if let Ok(login) = live_options::channel(&self.setup_nick, self.setup_site) {
                    self.setup_nick.clear();
                    self.collect_after = (!crate::youtube_live::is(&login)).then(|| login.clone());
                    self.add_streamer(login);
                }
            }
        } else {
            self.setup_dir = Some(dir);
        }
    }

    /// Consume successful removals per ID, including completed retries.
    /// A failed sibling cannot keep stale desktop links, and a clip still
    /// present in the catalog retains all its shortcuts.
    pub(super) fn clear_removed_shortcuts(&mut self) {
        let mut removed = self.editor.take_removed_drafts();
        if removed.is_empty() {return;}
        for clip in &self.store.lock().unwrap().clips {
            removed.remove(&clip.id);
        }
        if removed.is_empty() {return;}
        self.set_cfg(|cfg| cfg.desktop.remove_videos(&removed));
        for list in &mut self.lists {
            list.sel.retain(|id| !removed.contains(id));
        }
    }

    fn delete_dialog(&mut self, ui: &mut Ui, p: &Pal, ids: Vec<String>, drafts: bool) {
        let n = ids.len();
        let mut standalone = std::collections::HashSet::new();
        if drafts {
            let targets: std::collections::HashSet<_> = ids.iter().collect();
            standalone.extend(
                self.editor
                    .recording_drafts()
                    .filter(|c| targets.contains(&c.id))
                    .map(|c| c.id.clone()),
            );
            // A clip still present in the catalog keeps its existing shortcuts.
            for clip in &self.store.lock().unwrap().clips {
                standalone.remove(&clip.id);
            }
        }
        let mut close = false;
        let mut go = false;
        let dialog = egui::Modal::new(Id::unique("del")).backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(20)).show(ui.ctx(), |ui| {
            ui.set_width(380.0);
            w::title(ui, p, if drafts { crate::t("Сбросить правки?") } else if n == 1 { crate::t("Удалить клип?") } else { crate::t("Удалить клипы?") }, w::T_TITLE);
            ui.add_space(4.0);
            w::wrap(ui, p, if drafts {
                if n == 1 && !standalone.is_empty() {
                    crate::t("Проект и его ярлыки исчезнут. Исходные файлы останутся на диске.").to_owned()
                } else if !standalone.is_empty() {
                    crate::tf!("Выбрано клипов — {n}. Самостоятельные проекты ({}) и их ярлыки исчезнут. Исходные файлы останутся на диске.", standalone.len())
                }
                else if n == 1 { crate::t("Клип вернётся в прежний список. Исходный файл останется на диске.").to_string() }
                else { crate::tf!("Клипы ({n}) вернутся в прежние списки. Исходные файлы останутся на диске.") }
             } else {
                crate::tf!("Записи ({n} шт.) исчезнут из библиотеки. С диска удалятся только файлы, созданные FastClipper и не используемые другими проектами. Исходники и файлы без подтверждённого происхождения останутся.")
            }, w::T_TEXT, false);
            if let Some(message) = deletion_warning(&ids, drafts, |id| self.editor.has_draft(id)) {
                ui.add_space(w::GAP_S);
                ui.add(egui::Label::new(egui::RichText::new(message).font(w::fb(w::T_TEXT)).color(p.danger)).wrap());
            }
            ui.add_space(w::GAP_L);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), w::CTL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::button(ui, p, if drafts { "Сбросить правки" } else { "Удалить" }, Kind::Danger).clicked() {
                    go = true;
                }
                if w::button(ui, p, "Отмена", Kind::Soft).clicked() {
                    close = true;
                }
            });
        });
        if close || dialog.should_close() {
            self.confirm_delete = None;
        } else if go {
            self.confirm_delete = None;
            if drafts {
                let gone = ids.into_iter().collect();
                let cleared = self.editor.forget_clips(&gone);
                self.clear_removed_shortcuts();
                if cleared {
                    self.say_ok(crate::t("Правки сброшены. Файлы клипов сохранены."));
                } else {
                    self.say_err(crate::t("Часть черновиков не удалось удалить с диска."));
                }
            } else {
                self.do_delete(ids);
            }
        }
    }

    fn chat_area_dialog(&mut self, ui: &mut Ui, p: &Pal) {
        let mut done = None;
        egui::Modal::new(Id::unique("chat"))
            .backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(18))
            .show(ui.ctx(), |ui| {
                let Some((tex, rect, drag)) = self.chat_pick.as_mut() else {
                    return;
                };
                w::title(
                    ui,
                    p,
                    crate::t("Выдели мышью область, где идёт чат, и нажми «Сохранить»."),
                    w::T_HEAD,
                );
                let sz = tex.size_vec2();
                let k = (860.0 / sz.x).min(480.0 / sz.y);
                let (r, resp) = ui.allocate_exact_size(sz * k, Sense::drag());
                ui.painter().image(
                    tex.id(),
                    r,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Color32::WHITE,
                );
                if let Some(pp) = resp.interact_pointer_pos() {
                    let fx = ((pp.x - r.left()) / r.width()).clamp(0.0, 1.0);
                    let fy = ((pp.y - r.top()) / r.height()).clamp(0.0, 1.0);
                    if resp.drag_started() {
                        *drag = Some(pos2(fx, fy));
                    }
                    if let Some(a) = *drag {
                        *rect = [a.x.min(fx), a.y.min(fy), a.x.max(fx), a.y.max(fy)];
                    }
                }
                if resp.drag_stopped() {
                    *drag = None;
                }
                let sel = Rect::from_min_max(
                    pos2(r.left() + rect[0] * r.width(), r.top() + rect[1] * r.height()),
                    pos2(r.left() + rect[2] * r.width(), r.top() + rect[3] * r.height()),
                );
                ui.painter().rect_stroke(
                    sel,
                    CornerRadius::same(2),
                    Stroke::new(2.5, p.accent),
                    StrokeKind::Outside,
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if w::button(ui, p, "Сохранить", Kind::Accent).clicked() {
                        done = Some(Some(*rect));
                    }
                    if w::button(ui, p, "Отмена", Kind::Soft).clicked() {
                        done = Some(None);
                    }
                });
            });
        if let Some(r) = done {
            self.chat_pick = None;
            if let Some(r) = r {
                if r[2] - r[0] > 0.03 && r[3] - r[1] > 0.05 {
                    self.set_cfg(|c| {
                        c.yt_chat_rect = Some(r);
                        c.yt_chat = true;
                    });
                    self.say_ok(crate::t("Область чата сохранена. Переключатель «На записи виден чат» включён."));
                } else {
                    self.say_err(crate::t("Область слишком маленькая, выдели чат целиком."));
                }
            }
        }
    }
}
