//! Модальные окна. Порядок проверок определяет, какое окно получает ввод.
use super::*;

impl App {
    pub(super) fn modals(&mut self, ui: &mut Ui, p: &Pal) {
        legal::show(ui, p);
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
        if let Some(pick) = self.confirm_uninstall {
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

    fn setup_dialog(&mut self, ui: &mut Ui, p: &Pal, mut dir: String) {
        let mut done = false;
        egui::Modal::new(Id::unique("setup")).backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(22)).show(ui.ctx(), |ui| {
            ui.set_width((ui.ctx().content_rect().width() - 72.).clamp(280., 580.));
            ui.horizontal(|ui| {
                logo(ui, p, 44.0, self.now());
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    w::title(ui, p, crate::t("Добро пожаловать в FastClipper"), w::T_TITLE);
                    w::label(ui, p, crate::t("Здесь можно делать клипы из эфиров, записей и своих видео."), w::T_TEXT, true);
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let en = crate::i18n::english();
                    let switch = if en { "Русский" } else { "English" };
                    if w::button(ui, p, switch, Kind::Soft).clicked() {
                        let language = if en { crate::i18n::Language::Ru } else { crate::i18n::Language::En };
                        self.set_cfg(|cfg| cfg.ui_language = language);
                        crate::i18n::set(language);
                        ui.ctx().request_repaint();
                    }
                });
            });
            ui.add_space(w::GAP_L);
            w::title(ui, p, crate::t("Папка для клипов и записей"), w::T_TEXT);

            {
                let shown = store::root_in(std::path::Path::new(&dir)).to_string_lossy().to_string();
                let mut pick = false;
                w::path_row(ui, p, &shown, |ui| {
                    pick = w::button(ui, p, "Выбрать", Kind::Soft).clicked();
                });
                if pick
                    && let Some(d) = rfd::FileDialog::new().set_directory(&dir).pick_folder() {
                    dir = d.to_string_lossy().to_string();
                    }
            }
            ui.add_space(w::GAP_M);
            ui.separator();
            ui.horizontal_wrapped(|ui|{
                w::title(ui,p,crate::t("Нейросети"),w::T_HEAD);
                if w::button(ui,p,if self.setup_models {"Свернуть"}else{"Управление моделями"},Kind::Soft).clicked(){
                    self.setup_models = !self.setup_models;
                    if self.setup_models { self.desk.advanced=false; }
                }
            });
            if !self.setup_models && self.components.model_progress(ui,p){
                w::wrap(ui,p,crate::t("Установка в фоне · полный комплект около 4,11 ГБ на диске. Монтаж уже доступен."),w::T_HINT,true);
            }else {
                w::wrap(ui,p,crate::t("Для обычного монтажа модели не нужны. Для речи по умолчанию используется TinyASR. Другие модели можно установить отдельно."),w::T_HINT,true);
            }
            if self.setup_models {
                w::modal_scroll((ui.ctx().content_rect().height()-420.).clamp(112.,400.)).id_salt("setup_models").auto_shrink([false,true]).show(ui,|ui|{
                    ui.set_width((ui.available_width()-12.).max(260.));
                    let enabled = self.neural_toggle(ui, p);
                    self.components.model_summary(ui,p,enabled);
                    self.components.models_ui(ui,p,enabled);
                });
            }
            ui.separator();
            ui.horizontal(|ui| {
                if !self.setup_models {
                    w::title(ui, p, crate::t("Тема"), w::T_HEAD);
                }
                let label = if self.setup_models {
                    "Тема, качество и стример"
                } else if self.desk.advanced {
                    "Скрыть параметры"
                } else {
                    "Другие параметры"
                };
                if w::button(ui, p, label, Kind::Soft).clicked() {
                    self.setup_models = false;
                    self.desk.advanced = !self.desk.advanced;
                }
            });
            let mut enter=false;
            let mut bad_nick=false;
            let advanced = self.desk.advanced || self.test_setup_go;
            if !self.setup_models || self.test_setup_go {
            w::modal_scroll((ui.ctx().content_rect().height()-420.).max(110.)).id_salt(("setup_more", advanced))
                .auto_shrink([false,true]).show(ui, |ui| {
            ui.set_width((ui.available_width()-12.).max(260.));
            if let Some(theme) = w::theme_picker(ui, p, &self.theme) {
                self.theme = theme.into();
                self.set_cfg(|c| c.theme = theme.into());
                self.repal(ui.ctx());
            }
            if !advanced { return; }
            ui.add_space(w::GAP_M);
            w::title(ui, p, crate::t("Цвет"), w::T_TEXT);
            if w::accent_ui::locked(&self.theme) {
                w::accent_ui::fixed_controls(ui, &self.pal);
            } else {
            ui.horizontal(|ui| {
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
            w::label(ui, p, crate::t("Чем выше разрешение, тем больше файл. Качество зависит от исходного видео."), w::T_HINT, true);
            let q = [480u32, 720, 1080, 1440];
            let mut qi = q.iter().position(|x| *x == self.cfg(|c| c.quality)).unwrap_or(2);
            if w::seg(ui, p, "setup_qual", &["480", "720", "1080", "2K"], &mut qi) {
                self.set_cfg(|c| c.quality = q[qi]);
            }
            ui.add_space(w::GAP_M);
            w::title(ui, p, crate::t("Первый канал · необязательно"), w::T_TEXT);
            let nick = w::input(ui, p, &mut self.setup_nick, "Ник или ссылка на канал", ui.available_width());
            live_options::choose_site(ui, p, "setup_site", &self.setup_nick, &mut self.setup_site);
            let error = live_options::channel(&self.setup_nick, self.setup_site).err().filter(|_| !self.setup_nick.trim().is_empty());
            bad_nick = error.is_some();
            enter=nick.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if let Some(hint) = error {
                w::label(ui, p, hint, w::T_HINT, false);
            } else if let Ok(login) = live_options::channel(&self.setup_nick,self.setup_site) {
                w::wrap(ui,p,if crate::youtube_live::is(&login) {
                    crate::t("После добавления FastClipper начнёт следить за эфиром.")
                } else {
                    crate::t("После добавления FastClipper начнёт следить за эфиром и скачает лучшие клипы зрителей.")
                },w::T_HINT,true);
            }
            });
            }
            if !advanced && !self.setup_nick.trim().is_empty() {
                // Скрытие блока не сбрасывает ник и не прячет ошибку или фоновую загрузку.
                bad_nick=live_options::channel(&self.setup_nick,self.setup_site).is_err();
                let hint=if bad_nick {crate::t("Открой параметры и проверь канал.")}else{crate::t("Канал выбран. Уточнить или убрать его можно в параметрах.")};
                w::wrap(ui,p,hint,w::T_HINT,true);
            }
            ui.add_space(w::GAP_L);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), w::CTL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // самопроверка с FC_SETUP_NICK вписывает ник и нажимает «Начать» сама
                let auto = std::mem::take(&mut self.test_setup_go);
                let start = ui.add_enabled_ui(!bad_nick, |ui| w::button_sized(ui, p, "Начать", Kind::Accent, 140.0)).inner;
                if (start.clicked() || enter || auto) && !bad_nick { done = true; }
                if self.setup_nick.trim().is_empty() {
                    w::label(ui, p, crate::t("Всё можно изменить в настройках."), w::T_HINT, true);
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

    fn uninstall_dialog(&mut self, ui: &mut Ui, p: &Pal, mut pick: [bool; 3]) {
        let (out, n_clips) = {
            let st = self.store.lock().unwrap();
            (st.cfg.out_dir.clone(), st.clips.len())
        };
        let mut close = false;
        let mut go = false;
        egui::Modal::new(Id::unique("uninstall")).backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(22)).show(ui.ctx(), |ui| {
            ui.set_width(600.0);
            // заголовок с предупреждающим значком: действие необратимое
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(vec2(26.0, 26.0), Sense::hover());
                w::icon(ui, ir.center(), '\u{e4e0}', 24.0, p.danger);
                w::title(ui, p, crate::t("Удалить FastClipper?"), w::T_TITLE);
            });
            w::wrap(ui, p, crate::t("Отметь, что удалить. Вернуть удалённое будет нельзя.").to_string(), w::T_TEXT, true);
            ui.add_space(w::GAP_S);
            let app = store::app_dir().to_string_lossy().to_string();
            let clips_hint = crate::tf!("Записи из списка ({n_clips} шт.) и их собственные файлы. Исходники, общие и неопознанные файлы останутся.");
            // (название, пояснение, путь)
            let rows = [
                (crate::t("Настройки и шаблоны"), crate::t("Библиотека (если не отмечена ниже), черновики, шрифты и личные файлы останутся.").to_string(), app.clone()),
                (crate::t("Проверенные модели распознавания"), crate::t("Удалятся только совпавшие с контрольной суммой модели. Ручные инструменты, кэш и другие файлы останутся.").to_string(), format!("{app}\\models")),
                (crate::t("Клипы из списка"), clips_hint, out.clone()),
            ];
            for (i, (title, hint, path)) in rows.iter().enumerate() {
                // каждая часть — своя карточка: галочка слева, название жирным, путь одной строкой
                let on = pick[i];
                w::glass_group(ui, p, egui::Frame::new().fill(p.field).stroke(Stroke::new(1.0, if on { p.danger.gamma_multiply(0.45) } else { p.border })).corner_radius(10).inner_margin(egui::Margin { left: 12, right: 12, top: 6, bottom: 10 }), |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        w::check(ui, p, &mut pick[i], "");
                        let (tr, tresp) = ui.allocate_exact_size(vec2(ui.available_width(), w::CTL_H), Sense::click());
                        tresp.widget_info(||egui::WidgetInfo::labeled(egui::Role::Button,tresp.enabled(), *title));
                        ui.painter().text(tr.left_center(), Align2::LEFT_CENTER, *title, w::fb(w::T_TEXT), if p.glass && on {p.danger} else {p.text});
                        if tresp.clicked() {
                            pick[i] = !pick[i];
                        }
                        if tresp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.add_space(26.0);
                        ui.vertical(|ui| {
                            if !hint.is_empty() {
                                w::wrap(ui, p, hint.clone(), w::T_HINT, true);
                            }
                            // путь не переносится: середина сворачивается в многоточие, целиком он в подсказке
                            let font = egui::FontId::monospace(12.0);
                            let shown = fit_text(ui.painter(), path, font.clone(), ui.available_width() - 4.0, true);
                            ui.add(egui::Label::new(egui::RichText::new(shown).font(font).color(p.muted)).truncate()).on_hover_text(path.as_str());
                        });
                    });
                });
                ui.add_space(w::GAP_XS);
            }
            ui.add_space(w::GAP_XS);
            ui.horizontal(|ui| {
                let (ir, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
                w::icon(ui, ir.center(), '\u{e2ce}', 15.0, p.muted);
                ui.vertical(|ui| w::wrap(ui, p, crate::t("Сам файл FastClipper.exe программа удалить не может. После удаления откроется папка с ним: удали его сам.").to_string(), w::T_HINT, true));
            });
            ui.add_space(w::GAP_L);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), w::CTL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let any = pick.iter().any(|x| *x);
                if w::button_dim(ui, p, "Удалить выбранное", Kind::Danger, any, false).clicked() && any {
                    go = true;
                }
                if w::button(ui, p, "Отмена", Kind::Soft).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    close = true;
                }
            });
        });
        if go {
            self.uninstall(pick);
        }
        self.confirm_uninstall = if close { None } else { Some(pick) };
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
        egui::Modal::new(Id::unique("del")).backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(20)).show(ui.ctx(), |ui| {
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
            ui.add_space(w::GAP_L);
            ui.allocate_ui_with_layout(vec2(ui.available_width(), w::CTL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::button(ui, p, if drafts { "Сбросить правки" } else { "Удалить" }, Kind::Danger).clicked() {
                    go = true;
                }
                if w::button(ui, p, "Отмена", Kind::Soft).clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    close = true;
                }
            });
        });
        if go {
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
        } else if close {
            self.confirm_delete = None;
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
