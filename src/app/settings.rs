//! Settings pages. Keep the saved and test-facing page numbers stable.
//! Every panel works on the same draft. Apply it once after the frame.
use super::*;
mod capture;
mod live;
mod appearance;
mod models;

use crate::store::Config;

/// Fade overflowing settings to their actual card color. The last two
/// physical pixels cover tiny arcs from controls just beyond the viewport.
fn settings_edge(ui: &Ui, fill: egui::Color32, mut rect: egui::Rect, size: f32, remaining: f32, top: bool) {
    let height = size.min(rect.height() * 0.5).min(remaining);
    if height <= 0. || !rect.is_positive() {
        return;
    }
    rect.max.x -= ui.spacing().scroll.bar_width;
    let end = (2. / ui.ctx().pixels_per_point()).min(height);
    let mut rim = rect;
    let direction = if top {
        rim.max.y = rect.min.y + end;
        rect.max.y = rect.min.y + height;
        rect.min.y = rim.max.y;
        egui::Direction::TopDown
    } else {
        rim.min.y = rect.max.y - end;
        rect.min.y = rect.max.y - height;
        rect.max.y = rim.min.y;
        egui::Direction::BottomUp
    };
    ui.painter().rect_filled(rim, 0, fill);
    if rect.is_positive() {
        ui.painter().add(egui::Shape::gradient_rect(
            rect, direction, [fill, egui::Color32::TRANSPARENT],
        ));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
enum Page {
    Saving,
    Live,
    Appearance,
    Program,
    Models,
    Performance,
    Storage,
    Obs,
    Keys,
}

const PAGES_BY_ID: [Page; PAGES.len()] = [
    Page::Saving,
    Page::Live,
    Page::Appearance,
    Page::Program,
    Page::Models,
    Page::Performance,
    Page::Storage,
    Page::Obs,
    Page::Keys,
];

// Navigation order is independent of page IDs used by settings links,
// keyboard binding capture and scroll memory. Both layouts use the same list.
const NAV: [Page; PAGES.len()] = [
    Page::Saving, Page::Appearance, Page::Keys,
    Page::Live, Page::Obs,
    Page::Models, Page::Performance, Page::Storage,
    Page::Program,
];

fn starts_group(page: Page) -> bool {
    matches!(page, Page::Live | Page::Models | Page::Program)
}

// Keep the app/update page at the bottom, with the same hit area as its
// neighbours. In short windows reduce white space before shrinking the rows.
fn rail_sizes(available: f32, gap: f32) -> (f32, f32) {
    let rows = NAV.len() as f32;
    let free = available - gap * (rows - 1.) - 2.;
    let extra = ((free - rows * 30.) / 3.).clamp(0., 12.);
    let row = ((free - 3. * extra) / rows).clamp(24., 42.).floor();
    (row, extra)
}

// These fields belong to independent workflows. An in-flight edit of a setting
// must not overwrite newly arrived channel, desktop or sign-in data.
fn merge_settings(live: &mut Config, mut draft: Config) {
    std::mem::swap(&mut draft.streamers, &mut live.streamers);
    std::mem::swap(&mut draft.desktop, &mut live.desktop);
    if draft.token != live.token || draft.token_client != live.token_client ||
        draft.token_user_id != live.token_user_id {
        draft.twitch_clips = live.twitch_clips;
    }
    std::mem::swap(&mut draft.token_refresh, &mut live.token_refresh);
    std::mem::swap(&mut draft.token_user_id, &mut live.token_user_id);
    std::mem::swap(&mut draft.token, &mut live.token);
    std::mem::swap(&mut draft.token_login, &mut live.token_login);
    std::mem::swap(&mut draft.token_client, &mut live.token_client);
    std::mem::swap(&mut draft.twitch_storage, &mut live.twitch_storage);
    *live = draft;
}
impl App {
    pub(super) fn tab_settings(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        let bounds = ui.available_rect_before_wrap();
        let sidebar = bounds.width() >= 860. && bounds.height() >= 380.;
        let mut pg = if self.page != 0 {
            PAGES.len()
        } else {
            self.desk.settings
        };
        let mut changed = false;
        if sidebar {
            let rail = Rect::from_min_max(bounds.min, pos2(bounds.left() + 196., bounds.bottom()));
            let mut nav = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(rail)
                    .id_salt("settings-nav")
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            // Align with the first section heading after the pane's two top gaps.
            nav.add_space(w::GAP_XS + w::GAP_S - (w::T_TITLE - w::T_HEAD) * 0.5);
            w::title(&mut nav, p, crate::t("Настройки"), w::T_TITLE);
            nav.add_space(w::GAP_S);
            let gap = nav.spacing().item_spacing.y;
            let (row, extra) = rail_sizes(rail.bottom() - nav.cursor().min.y, gap);
            for page in NAV {
                let i = page as usize;
                let label = PAGES[i];
                if starts_group(page) {
                    if page == Page::Program {
                        let space = (rail.bottom() - row - nav.cursor().min.y - 1.).max(0.);
                        nav.add_space(space);
                    } else {
                        nav.add_space(extra);
                    }
                    let y = nav.cursor().min.y - (gap + extra) * 0.5;
                    if gap + extra >= 7. {
                        nav.painter().hline(rail.left()+12. ..=rail.right()-26., y,
                            Stroke::new(1., p.text.gamma_multiply(0.12)));
                    }
                }
                let (r, resp) = nav.allocate_exact_size(vec2(rail.width() - 14., row), Sense::click());
                let selected = pg == i;
                let paint = nav.painter();
                if p.glass {
                    let (at, ink) = w::glass_nav(&nav, p, r, &resp, selected);
                    let baseline = pos2(r.left() + 22., at.y);
                    if let Some(icon) = w::icon_for(label) {
                        w::icon_hover_for(
                            &nav,
                            baseline,
                            icon,
                            17.5,
                            ink,
                            resp.id,
                            resp.hovered() || resp.has_focus(),
                        );
                    }
                    w::icon_label(
                        paint,
                        baseline + vec2(19. + at.x - r.center().x, 0.),
                        Align2::LEFT_CENTER,
                        crate::t(label),
                        w::fb(w::T_TEXT),
                        ink,
                    );
                } else {
                    let ink = if selected || resp.hovered() {
                        p.text
                    } else {
                        p.muted
                    };
                    if selected || resp.hovered() {
                        let fill = if selected {
                            w::lerp(p.card, p.accent, 0.13)
                        } else {
                            p.soft
                        };
                        paint.rect_filled(r, 10, fill);
                    }
                    if selected {
                        paint.rect_filled(
                            Rect::from_center_size(r.left_center() + vec2(2., 0.), vec2(3., 18.)),
                            2,
                            p.accent,
                        );
                    }
                    if let Some(icon) = w::icon_for(label) {
                        w::icon_hover_for(
                            &nav,
                            r.left_center() + vec2(23., 0.),
                            icon,
                            17.,
                            ink,
                            resp.id,
                            resp.hovered() || resp.has_focus(),
                        );
                    }
                    w::icon_label(
                        paint,
                        r.left_center() + vec2(42., 0.),
                        Align2::LEFT_CENTER,
                        crate::t(label),
                        w::fb(w::T_TEXT),
                        ink,
                    );
                    if resp.has_focus() && !resp.hovered() {
                        paint.rect_stroke(r, 10, Stroke::new(1.5, p.text), StrokeKind::Inside);
                    }
                }
                resp.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::RadioButton, resp.enabled(), selected, crate::t(label))
                });
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !selected {
                    pg = i;
                    changed = true;
                }
            }
            if !p.glass {
                nav.painter().line_segment(
                    [rail.right_top(), rail.right_bottom()],
                    Stroke::new(1., p.text.gamma_multiply(0.10)),
                );
            }
        } else {
            ui.horizontal(|ui| {
                w::title(ui, p, crate::t("Настройки"), w::T_HEAD);
                egui::ComboBox::from_id_salt("pages")
                    .width(208.)
                    .selected_text(crate::t(PAGES.get(pg).copied().unwrap_or("Журнал работы")))
                    .show_combo(ui, |ui| {
                        for page in NAV {
                            let i = page as usize;
                            let label = PAGES[i];
                            if starts_group(page) { ui.separator(); }
                            if ui.fc_value(&mut pg, i, crate::t(label)).changed() {
                                changed = true;
                            }
                        }
                    });
            });
        }
        if changed {
            self.desk.settings = pg;
            self.page = 0;
            self.page_t0 = now;
        }
        let mut body = ui.available_rect_before_wrap();
        if sidebar {
            body.min.x += 216.;
        }
        let mut pane = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(body)
                .id_salt("settings-body")
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        let ui = &mut pane;
        if self.page == PAGE_LOG {
            // У журнала отдельная строка действий. В минимальном окне вместе
            // с навигацией эти кнопки занимали больше ширины всей карточки.
            ui.horizontal(|ui| {
                w::title(ui, p, crate::t("Журнал работы"), w::T_HEAD);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if w::button(ui, p, "Скопировать журнал", Kind::Soft).on_hover_text(crate::t("В журнале могут быть названия клипов и каналов. Для техподдержки используй «Скопировать диагностику».")).clicked() {
                        ui.ctx().copy_text(self.logs.join("\n"));
                        self.say_ok(crate::t("Журнал скопирован. Перед отправкой проверь названия клипов и каналов.").to_string());
                    }
                    if w::button(ui, p, "Проверить сеть", Kind::Soft).on_hover_text(crate::t("Проверяет связь с серверами, с которых программа качает клипы, эфир, модель речи и фоновые видео. Результат появится в журнале примерно через полминуты")).clicked() {
                        self.eng.log(crate::t("Проверяю сеть, это займёт до минуты…"));
                        self.eng.start(|e| {
                            for line in crate::diagnostics::network_report().lines() {
                                e.emit(Event::Log(line.to_string()));
                            }
                        });
                    }
                });
            });
        }
        ui.add_space(w::GAP_XS);
        let k = ((now - self.page_t0) / TRANS).clamp(0.0, 1.0) as f32;
        let e = w::ease_out(k);

        let rect = ui.available_rect_before_wrap();
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .id_salt(("page", self.page))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        if !crate::logo::CALM.load(std::sync::atomic::Ordering::Relaxed) {
            child.multiply_opacity(0.84 + 0.16 * e);
        }
        match self.page {
            0 => self.page_settings(&mut child, p),
            _ => self.page_log(&mut child, p),
        }
        ui.allocate_rect(rect, Sense::hover());
        if k < 1.0 {
            ui.ctx().request_repaint();
        }
    }

    fn page_settings(&mut self, ui: &mut Ui, p: &Pal) {
        let mut area = egui::ScrollArea::vertical()
            .id_salt(("settings", self.desk.settings))
            .auto_shrink([false, false]);
        if let Some(y) = self.test_scroll.take() {
            area = area.vertical_scroll_offset(y);
        }
        let fade = ui.spacing().scroll.fade;
        ui.spacing_mut().scroll.fade.strength = 0.;
        let viewport = area.show(ui, |ui| {
            ui.spacing_mut().scroll.fade = fade;
            ui.set_width((ui.available_width() - 8.0).clamp(280., 1060.));

            let before = self.cfg(Clone::clone);
            let mut cfg = before.clone();
            let mut disconnect_twitch = false;
            let active = self.storage_jobs_active() || self.storage_panel.active();
            match PAGES_BY_ID.get(self.desk.settings).copied().unwrap_or(Page::Keys) {
                Page::Saving => {
                    self.settings_clip_defaults(ui, p, &mut cfg);
                    self.settings_acceleration(ui, p, &mut cfg);
                    self.settings_save_folders(ui, p, &mut cfg);
                    self.settings_search(ui, p, &mut cfg, active);
                }
                Page::Live => {
                    disconnect_twitch = self.settings_account(ui, p, &mut cfg);
                    self.settings_live_clips(ui, p, &mut cfg);
                }
                Page::Appearance => {
                    self.settings_appearance(ui, p, &mut cfg);
                    self.settings_font(ui, p, &mut cfg);
                    self.settings_mascot(ui, p, &mut cfg);
                }
                Page::Program => {
                    self.settings_dependencies(ui, p);
                    self.settings_updates(ui, p, &mut cfg);
                    self.program_actions(ui, p);
                }
                Page::Models => {
                    self.settings_models(ui, p, &mut cfg, active);
                }
                Page::Performance => {
                    section(ui, p, crate::t("Производительность"), |ui| {
                        crate::performance::panel(ui, p, &mut cfg)
                    });
                    section(ui, p, crate::t("Игровой режим"), |ui| {
                        crate::performance::game_panel(ui, p, &mut cfg.performance)
                    });
                }
                Page::Storage => {
                    self.settings_storage(ui, p, &mut cfg, active);
                }
                Page::Obs => {
                    self.settings_obs(ui, p, &mut cfg);
                }
                Page::Keys => {
                    self.settings_hotkeys(ui, p, &mut cfg);
                }
            }
            if cfg != before {
                self.commit_settings(cfg);
            }
            if disconnect_twitch {
                self.disconnect_account();
            }
        });
        ui.spacing_mut().scroll.fade = fade;
        if !p.glass && fade.strength > 0. {
            let rect = viewport.inner_rect;
            let y = viewport.state.clamped_offset().y;
            let below = viewport.content_size.y - rect.height() - y;
            settings_edge(ui, p.card, rect, fade.size, y, true);
            settings_edge(ui, p.card, rect, fade.size, below, false);
        }
    }

    fn commit_settings(&mut self, cfg: Config) {
        let mut s = self.store.lock().unwrap();

        if crate::review::enabled(&s.cfg) && !crate::review::enabled(&cfg) {
            self.eng.reviews.cancel();
        }
        if s.cfg.neural_enabled && !cfg.neural_enabled {
            self.model_check.cancel();
        }
        crate::performance::apply(&cfg.performance);
        crate::i18n::set(cfg.ui_language);
        store::set_neural(cfg.neural_enabled, cfg.neural_cpu);
        crate::ff::GPU_ON.store(cfg.gpu_encode, std::sync::atomic::Ordering::Relaxed);
        merge_settings(&mut s.cfg, cfg);
        drop(s);
        self.preferences.request();
    }
    fn page_log(&mut self, ui: &mut Ui, p: &Pal) {
        ui.horizontal_wrapped(|ui| {
            if w::button(ui, p, "Скопировать диагностику", Kind::Soft)
                .on_hover_text(
                    crate::t("Последние 180 записей, включая прошлые запуски. Без названий клипов, путей и ссылок."),
                )
                .clicked()
            {
                match crate::diagnostics::recent() {
                    Ok(text) if !text.is_empty() => {
                        ui.ctx().copy_text(text);
                        self.say_ok(crate::t("Диагностика скопирована").to_string());
                    }
                    _ => self.say_err(crate::t("Не удалось прочитать файл диагностики")),
                }
            }
            let hint = if crate::diagnostics::failed() {
                crate::t("Часть диагностики не записалась. Проверь свободное место и доступ к папке.")
            } else {
                crate::t("Этапы сохранения клипа остаются в журнале после перезапуска.")
            };
            w::label(ui, p, hint, w::T_TEXT, true);
        });
        w::glass_group(
            ui,
            p,
            egui::Frame::new()
                .fill(p.field)
                .corner_radius(12)
                .inner_margin(10),
            |ui| {
                ui.set_min_size(ui.available_size());
                egui::ScrollArea::vertical().id_salt("log").stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
                if self.logs.is_empty() {
                    w::label(ui, p, crate::t("Здесь появятся сообщения о работе: что найдено, что сохранено, что не получилось."), w::T_TEXT, true);
                }
                for l in &self.logs {
                    ui.add(egui::Label::new(egui::RichText::new(l).monospace().color(p.text)).wrap());
                }
            });
            },
        );
    }

    fn program_actions(&mut self, ui: &mut Ui, p: &Pal) {
        ui.add_space(w::GAP_S);
        ui.horizontal_wrapped(|ui| {
            if w::button(ui, p, "Журнал работы", Kind::Soft)
                .on_hover_text(crate::t("События, сохранённые файлы и сообщения об ошибках."))
                .clicked()
            {
                self.page = PAGE_LOG;
                self.page_t0 = self.now();
            }
            legal::button(ui, p);
        });
        ui.add_space(w::GAP_S);
        // удаление программы: в самом низу, чтобы не нажать случайно
        section(ui, p, crate::t("Удаление программы"), |ui| {
            ui.horizontal_wrapped(|ui| {
                if w::button(ui, p, "Удалить FastClipper", Kind::Danger).clicked() {
                    self.confirm_uninstall = Some(uninstall::Dialog::default());
                }
                w::wrap(ui, p, crate::t("Удали настройки, модели или клипы по отдельности. Изначально ничего не выбрано."), w::T_HINT, true);
            });
        });
        ui.add_space(w::GAP_S);
    }

    fn settings_dependencies(&mut self, ui: &mut Ui, p: &Pal) {
        section(ui, p, crate::t("Инструменты и модели"), |ui| {
            self.video_tools_settings(ui, p);
            self.show_component_tools(ui, p);
        })
    }

    fn settings_updates(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut Config) {
        section(ui, p, crate::t("Обновления"), |ui| {
            ui.horizontal_wrapped(|ui| {
                w::form_label(ui, p, &crate::tf!("Версия {}", crate::update::VERSION), 140.0, false);
                if self.update.is_none() && ui.available_width() >= 540.0 {
                    w::label(ui, p, crate::t("Проверяем обновления при запуске."), w::T_HINT, true);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.update_action(ui, p, 0.0);
                });
            });
            ui.add_space(w::GAP_S);
            w::check(ui, p, &mut cfg.direct_update, "Обновляться прямо из программы, без браузера").on_hover_text(crate::t("Программа сама скачает новую версию с GitHub, сверит контрольную сумму и поставит на место старой. Антивирус может принять такую замену за подозрительную и удалить программу, поэтому по умолчанию выключено"));
        })
    }

    fn settings_storage(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut Config, active: bool) {
        section(ui, p, crate::t("Хранилище"), |ui| {
            self.storage_panel
                .show(ui, p, &mut cfg.storage_limits, active, |ui, locked| {
                    self.components.model_updates(ui, p, locked);
                });
        })
    }

    fn settings_hotkeys(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut Config) {
        section(ui, p, crate::t("Горячие клавиши"), |ui| {
            if self.key_picker.render(
                ui,
                p,
                &mut cfg.shortcuts,
                self.studio_link.global(),
                self.studio_link.global_text(),
            ) {
                self.desk.settings = 7;
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn navigation_maps_visible_sections_to_the_right_page_and_back() {
        let mut ids = std::collections::HashSet::new();
        for page in NAV {
            let id = page as usize;
            assert!(ids.insert(id));
            assert_eq!(PAGES_BY_ID[id], page);
        }
        assert_eq!(ids.len(), PAGES.len());
        assert_eq!(NAV.last(), Some(&Page::Program));
        assert_eq!(PAGES[Page::Program as usize], "Программа");
        assert_eq!(PAGES[Page::Keys as usize], "Горячие клавиши");
        assert_eq!(SettingsAnchor::Speech.page(), Page::Models as usize);
        assert_eq!(SettingsAnchor::Review.page(), Page::Models as usize);
        assert_eq!(SettingsAnchor::VideoTools.page(), Page::Program as usize);
        assert_eq!(SettingsAnchor::Gpu.page(), Page::Saving as usize);
    }

    #[test]
    fn settings_rail_fits_short_windows_without_shrinking_the_last_action() {
        for h in [312., 330., 380., 430., 600., 1024.] {
            for gap in [4., 6., 8., 10.] {
                let (row, extra) = rail_sizes(h, gap);
                assert!(row >= 24.);
                assert!(9. * row + 8. * gap + 3. * extra <= h);
            }
        }
    }

    #[test]
    fn desktop_oauth_old_settings_cannot_restore_an_account_or_enable_remote_clips() {
        let mut current = Config {
            token: "first".into(), token_client: "client".into(), token_user_id: "1".into(),
            token_refresh: "old".into(), twitch_clips: true, ..Default::default()
        };
        let mut draft = current.clone();
        draft.theme = "light".into();
        current.token = "second".into();
        current.token_user_id = "2".into();
        current.token_refresh = "new".into();
        current.twitch_clips = false;
        merge_settings(&mut current, draft);
        assert_eq!(current.theme, "light");
        assert_eq!(current.token, "second");
        assert_eq!(current.token_user_id, "2");
        assert_eq!(current.token_refresh, "new");
        assert!(!current.twitch_clips);
        let mut choice = current.clone();
        choice.twitch_clips = true;
        merge_settings(&mut current, choice);
        assert!(current.twitch_clips);
    }

    #[test]
    fn changing_appearance_keeps_updates_from_other_tabs() {
        let mut config = Config::default();
        let mut draft = config.clone();
        draft.theme = "light".into();
        config.streamers.push(Streamer {
            login: "channel".into(),
            ..Default::default()
        });
        config.token_login = "new-account".into();
        merge_settings(&mut config, draft);
        assert_eq!(config.theme, "light");
        assert_eq!(config.streamers[0].login, "channel");
        assert_eq!(config.token_login, "new-account");
    }
}
