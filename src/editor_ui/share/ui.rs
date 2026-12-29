use super::*;
use super::{outbox::Outbox, panel::Dialog};
mod brand;
mod fields;
mod section;
mod setup;

impl Dialog {
    fn review(&mut self, ui: &mut Ui, p: &Pal) {
        let Some(media) = self.media.as_ref() else {
            return;
        };
        w::title(ui, p, crate::t("Проверь публикации"), w::T_HEAD);
        let now = auth::now() as i64;
        let mut valid = 0;
        let mut edit = None;
        for site in Platform::DISPLAY_ORDER {
            let s = &self.sections[site.index()];
            for (i, (t, name)) in s
                .targets
                .iter()
                .zip(s.display_names())
                .enumerate()
                .filter(|(_, (t, _))| t.checked && t.job.is_none())
            {
                w::line(ui, p);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(25., w::CTL_H), Sense::hover());
                    entry::brand_mark(ui, s.site, r.center(), 25.);
                    let room = (ui.available_width()
                        - ui.spacing().item_spacing.x
                        - w::button_width(ui, "Изменить"))
                    .max(40.);
                    let (r, resp) = ui.allocate_exact_size(vec2(room, w::CTL_H), Sense::hover());
                    let mut job = egui::text::LayoutJob::simple_singleline(
                        format!("{} · {}", s.site.name(), name),
                        w::fb(w::T_TEXT),
                        p.text,
                    );
                    job.wrap = egui::text::TextWrapping::truncate_at_width(room);
                    let line = ui.painter().layout_job(job);
                    let y = w::label_top(ui.painter(), &line, r.center().y);
                    ui.painter().galley(egui::pos2(r.left(), y), line, p.text);
                    resp.on_hover_text(&name);
                    if quiet(ui, p, "Изменить").clicked() {
                        edit = Some((s.site, i));
                    }
                });
                match t.check(media, &self.common, now) {
                    Ok(time) => {
                        valid += 1;
                        let at = time
                            .map(schedule::formatted)
                            .unwrap_or_else(|| crate::t("Сейчас").into());
                        let code = t.form.controls.privacy.as_str();
                        ui.horizontal_wrapped(|ui| {
                            w::label(ui, p, at, w::T_TEXT, false);
                            if matches!(code, "SELF_ONLY" | "private") {
                                egui::Frame::new()
                                    .fill(p.soft_hover)
                                    .corner_radius(6)
                                    .inner_margin(egui::Margin::symmetric(8, 3))
                                    .show(ui, |ui| {
                                        w::title(ui, p, form::visibility(code), w::T_TEXT);
                                    });
                            } else {
                                w::label(ui, p, form::visibility(code), w::T_TEXT, true);
                            }
                        });
                        if s.site == Platform::YouTube {
                            w::wrap(ui, p, &t.form.title, w::T_TEXT, false);
                            w::wrap(ui, p, &t.form.text, w::T_HINT, true);
                        } else {
                            w::wrap(ui, p, t.form.tiktok_caption(), w::T_TEXT, false);
                        }
                    }
                    Err(message) => {
                        ui.colored_label(p.danger, crate::tf!("Пропущу этот аккаунт. {message}"));
                    }
                }
            }
        }
        w::line(ui, p);
        if self.sections.iter().any(|s| s.checked() > 1) {
            w::wrap(
                ui,
                p,
                crate::t(
                    "Частые повторы одного видео на разных каналах могут попасть под ограничения площадки.",
                ),
                w::T_HINT,
                true,
            );
        }
        if self.sections.iter().any(|s| {
            s.targets
                .iter()
                .any(|t| t.checked && t.when(&self.common).later)
        }) {
            w::wrap(
                ui,
                p,
                crate::t(
                    "До времени отправки оставь FastClipper запущенным. Если компьютер будет выключен, клип останется в очереди.",
                ),
                w::T_HINT,
                true,
            );
        }
        if self.sections[Platform::TikTok.index()].checked() > 0 {
            w::wrap(
                ui,
                p,
                crate::t("После загрузки TikTok может обрабатывать видео несколько минут."),
                w::T_HINT,
                true,
            );
        }
        if valid > 0 {
            w::check(ui, p, &mut self.accepted, "Аккаунты и время проверены");
        }
        if let Some((site, i)) = edit {
            let section = &mut self.sections[site.index()];
            section.expanded = true;
            section.focus = Some(i);
            self.return_to = Some(site);
            self.accepted = false;
            self.confirming = false;
        }
    }
    fn right(&mut self, ui: &mut Ui, p: &Pal, outbox: &Outbox) {
        if self.confirming {
            self.review(ui, p);
            return;
        }
        if self
            .sections
            .iter()
            .any(|s| s.direct && s.targets.iter().any(|t| t.job.is_none()))
        {
            ui.push_id("post-time", |ui| {
                let before = self.common.clone();
                self.common.controls(ui, p, true);
                if self.common != before {
                    for target in self.sections.iter_mut().flat_map(|s| &mut s.targets) {
                        if target.own_time.is_none() && target.form.account.is_some() {
                            target.error = None;
                        }
                    }
                }
            });
            ui.add_space(5.);
        }
        for site in Platform::DISPLAY_ORDER {
            let s = &mut self.sections[site.index()];
            ui.push_id(s.site, |ui| {
                let region = section::draw(
                    ui,
                    p,
                    s,
                    self.media.as_ref(),
                    &self.common,
                    outbox,
                    self.connect.as_ref(),
                    &mut self.connect_requested,
                );
                if self.return_to == Some(s.site) {
                    self.return_to = None;
                    ui.scroll_to_rect(region, Some(egui::Align::Min));
                }
            });
            ui.add_space(4.);
        }
        if let Some(message) = &self.problem
            && (self.media.is_some() || self.export.is_some())
        {
            ui.colored_label(p.danger, message);
        }
        if let Some(message) = &self.notice {
            w::wrap(ui, p, message, w::T_HINT, true);
        }
        if self.sent > 0 {
            w::wrap(
                ui,
                p,
                crate::t(
                    "Статус и время отправки можно посмотреть в разделе «Очередь → Публикации».",
                ),
                w::T_HINT,
                false,
            );
        }
    }
    fn has_accounts(&self) -> bool {
        self.sections.iter().any(|s| !s.targets.is_empty())
    }
    fn site_links(&mut self, ui: &mut Ui, p: &Pal) {
        let compact = ui.available_width() < 207.;
        for site in Platform::DISPLAY_ORDER {
            let s = &mut self.sections[site.index()];
            if s.targets.is_empty() {continue;}
            let count = s.checked();
            let text = if compact {
                count.to_string()
            } else {
                format!("{}  {}", s.site.name(), count)
            };
            let line = ui.painter().layout_no_wrap(text, w::fb(w::T_HINT), p.text);
            let (r, resp) =
                ui.allocate_exact_size(vec2(line.size().x.ceil() + 40., w::CTL_H), Sense::click());
            let hint = crate::tf!("Перейти к настройкам {}", s.site.name());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &hint));
            let ink = if resp.hovered() || resp.has_focus() {
                p.soft_hover
            } else {
                p.soft
            };
            ui.painter().rect_filled(r, 8, ink);
            if resp.has_focus() {
                ui.painter()
                    .rect_stroke(r, 8, Stroke::new(1.3, p.text), egui::StrokeKind::Inside);
            }
            entry::brand_mark(ui, s.site, r.left_center() + vec2(16., 0.), 18.);
            let top = w::label_top(ui.painter(), &line, r.center().y);
            ui.painter()
                .galley(egui::pos2(r.left() + 31., top), line, p.text);
            if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(hint)
                .clicked()
            {
                s.expanded = true;
                self.return_to = Some(s.site);
            }
        }
    }

    fn footer(&mut self, ui: &mut Ui, p: &Pal, outbox: &mut Outbox) {
        let n = self.count();
        if self.pending_changes() {
            w::wrap(ui,p,crate::t("Примени изменения экспорта, чтобы обновить видео."),w::T_HINT,false);
            return;
        }
        if n == 0 {
            if self.media.is_some() && self.has_accounts() {
                ui.horizontal(|ui| self.site_links(ui, p));
            }
            return;
        }
        let now = auth::now() as i64;
        let destinations = self
            .sections
            .iter()
            .flat_map(|s| s.targets.iter())
            .filter(|t| t.checked && t.job.is_none());
        let Some(media) = &self.media else { return };
        let valid = destinations
            .clone()
            .filter(|t| t.check(media, &self.common, now).is_ok())
            .count();
        let delayed = destinations
            .clone()
            .filter(|t| matches!(t.check(media, &self.common, now), Ok(Some(_))))
            .count();
        let pending = Platform::DISPLAY_ORDER.into_iter().find_map(|site| {
            let s = &self.sections[site.index()];
            s.targets
                .iter()
                .position(|t| t.checked && t.job.is_none() && t.editing_time.is_some())
                .map(|i| (s.site, i, s.expanded && s.targets[i].time_actions_visible))
        });
        let editing = pending.is_some();
        let one_site = self
            .sections
            .iter()
            .find(|s| s.checked() == n)
            .map(|s| s.site);
        let enabled = self.preview.ready()
            && !self.busy()
            && !editing
            && (!self.confirming || (valid > 0 && self.accepted));
        let summary = if self.confirming && valid < n {
            crate::tf!("К отправке {}   ·   Пропускаем {}", valid, n - valid)
        } else if self.confirming {
            crate::tf!("Сейчас {}   ·   Позже {delayed}", valid - delayed)
        } else if let Some((site, i, true)) = pending {
            let target = &self.sections[site.index()].targets[i];
            if target
                .editing_time
                .as_ref()
                .is_some_and(|time| time.due(now).is_err())
            {
                crate::tf!("{} · Проверь дату и время", site.name())
            } else {
                crate::tf!("{} · Нажми «Готово», чтобы сохранить время", site.name())
            }
        } else if let Some((site, _, false)) = pending {
            crate::tf!("{} · Время не сохранено", site.name())
        } else {
            String::new()
        };
        let button = if !self.confirming {
            crate::t("Проверить")
        } else if delayed > 0 && delayed == valid {
            crate::t("Запланировать")
        } else if delayed > 0 && ui.available_width() >= 530. {
            crate::t("Отправить и запланировать")
        } else if delayed > 0 {
            crate::t("Подтвердить")
        } else {
            crate::t("Опубликовать")
        };
        let mut next = false;
        let width = ui.available_width();
        let min = if self.confirming { 430. } else { 372. };
        if width < min {
            if summary.is_empty() {
                ui.horizontal(|ui| self.site_links(ui, p));
            } else {
                w::label(ui, p, &summary, w::T_HINT, true);
            }
        }
        ui.allocate_ui_with_layout(
            vec2(width, w::CTL_H + 4.),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                next = if let Some((site, i, false)) = pending {
                    if w::button(ui, p, "К правке", Kind::Soft).clicked() {
                        let section = &mut self.sections[site.index()];
                        section.expanded = true;
                        section.focus = Some(i);
                        section.return_to_time = Some(i);
                        ui.ctx().request_repaint();
                    }
                    false
                } else if editing {
                    false
                } else if let Some(site) = one_site {
                    entry::brand_button(ui, site, button, enabled).clicked()
                } else {
                    ui.add_enabled_ui(enabled, |ui| w::button(ui, p, button, Kind::Accent))
                        .inner
                        .clicked()
                };
                if self.confirming && quiet(ui, p, "Назад").clicked() {
                    self.confirming = false;
                    self.accepted = false;
                }
                if width >= min {
                    let room = ui.available_width();
                    ui.allocate_ui_with_layout(
                        vec2(room, w::CTL_H),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            if summary.is_empty() {
                                self.site_links(ui, p);
                            } else {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(summary)
                                            .font(w::fb(w::T_TEXT))
                                            .color(p.text),
                                    )
                                    .truncate(),
                                );
                            }
                            if !self.confirming
                                && !editing
                                && n > valid
                                && ui.available_width() > 112.
                            {
                                w::label(
                                    ui,
                                    p,
                                    crate::tf!("Заполни поля · {}", n - valid),
                                    w::T_HINT,
                                    true,
                                );
                            }
                        },
                    );
                }
            },
        );
        if next && enabled {
            if self.confirming {
                self.send(ui.ctx(), outbox);
            } else {
                self.preview.player.stop();
                self.confirming = true;
                self.accepted = false;
            }
        }
    }
    pub fn show(&mut self, ctx: &egui::Context, p: &Pal, outbox: &mut Outbox) {
        self.tick(ctx);
        let area = ctx.content_rect();
        let width = (area.width() - 86.).clamp(236., 1050.);
        let available = (area.height() - 126.).clamp(160., 704.);
        let split = width >= 688. && available >= 360.;
        let left = (width * 0.302)
            .clamp(211., 320.)
            .min(((available - 164.) * 0.5625).max(214.));
        let response = egui::Modal::new(egui::Id::unique("publish-clip"))
            .backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(18))
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing = vec2(8., 7.);
                ui.spacing_mut().scroll.fade.strength = 0.;
                ui.horizontal(|ui| {
                    w::title(ui, p, crate::t("Поделиться клипом"), w::T_TITLE);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if quiet(ui, p, "Закрыть").clicked() {
                            self.closed = true;
                        }
                    });
                });
                if split {
                    ui.spacing_mut().item_spacing.x = 18.;
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.;
                        ui.allocate_ui_with_layout(
                            vec2(left, available),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(left);
                                w::modal_scroll(available)
                                    .id_salt("share-preview")
                                    .auto_shrink([false, true])
                                    .show(ui, |ui| self.left(ui, p, available));
                            },
                        );
                        ui.add_space(10.);
                        let right = ui.available_width();
                        ui.allocate_ui_with_layout(
                            vec2(right, available),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_width(right);
                                ui.spacing_mut().scroll.floating = false;
                                ui.spacing_mut().scroll.bar_width = 5.;
                                let h = available
                                    - if self.count() == 0 {
                                        if self.pending_changes() || (self.media.is_some() && self.has_accounts()) { 41. } else { 0. }
                                    } else if right < 430. {
                                        78.
                                    } else {
                                        52.
                                    };
                                w::modal_scroll(h)
                                    .scroll_bar_visibility(
                                        egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                                    )
                                    .id_salt(("publish-sites", self.confirming))
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| self.right(ui, p, outbox));
                                self.footer(ui, p, outbox);
                            },
                        );
                    });
                } else {
                    ui.spacing_mut().scroll.floating = false;
                    ui.spacing_mut().scroll.bar_width = 5.;
                    let h = (available
                        - if self.count() == 0 {
                            if self.pending_changes() || (self.media.is_some() && self.has_accounts()) { 41. } else { 0. }
                        } else if width < 430. {
                            78.
                        } else {
                            52.
                        })
                    .max(90.);
                    w::modal_scroll(h)
                        .scroll_bar_visibility(
                            egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                        )
                        .id_salt(("publish-stack", self.confirming))
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            self.left(ui, p, available.clamp(290., 460.));
                            self.right(ui, p, outbox);
                        });
                    self.footer(ui, p, outbox);
                }
            });
        if response.should_close() {
            if self.confirming {
                self.confirming = false;
                self.accepted = false;
            } else {
                self.closed = true;
            }
        }
        if !self.closed {
            self.start_connect(ctx)
        }
    }
}
