use super::*;
use crate::engine::LiveStatus;

fn state_line(row: &Streamer, status: Option<&LiveStatus>) -> String {
    if !row.watch {
        return match status {
            Some(live) if live.live => {
                crate::tf!("В эфире · {} зр.", human(live.viewers))
            }
            _ => crate::t("Автоклипы выкл.").to_owned(),
        };
    }
    match status {
        Some(live) if live.live => {
            let state = match live.chat.filter(|_| live.rec) {
                Some(chat) => chat,
                None if live.rec => crate::t("В эфире"),
                None => crate::t("Подключаюсь"),
            };
            crate::tf!("{state} · {} зр.", human(live.viewers))
        }
        Some(_) => crate::t("Жду эфира").to_owned(),
        None => crate::t("Проверяю…").to_owned(),
    }
}

#[test]
fn live_status_and_auto_clips_are_independent() {
    let mut row = Streamer::default();
    let mut status = LiveStatus::default();
    assert_eq!(state_line(&row, None), crate::t("Автоклипы выкл."));
    status.live = true;
    status.viewers = 125;
    assert_eq!(state_line(&row, Some(&status)), crate::tf!("В эфире · {} зр.", 125));
    row.watch = true;
    assert!(state_line(&row, Some(&status)).contains(crate::t("Подключаюсь")));
    status.rec = true;
    assert_eq!(state_line(&row, Some(&status)), crate::tf!("В эфире · {} зр.", 125));
    status.live = false;
    assert_eq!(state_line(&row, Some(&status)), crate::t("Жду эфира"));
}

fn watch(ui: &mut Ui, p: &Pal, row: &Streamer) -> Option<(String, bool)> {
    let mut on = row.watch;
    let resp = w::toggle_height(ui, p, &mut on, 30.);
    resp.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::Role::CheckBox,
            resp.enabled(),
            on,
            crate::tf!("Автоклипы для канала {}", crate::kick::show(&row.login)),
        )
    });
    let tip = if row.watch {
        crate::t("Выключить автоклипы для этого канала. Готовые клипы останутся в библиотеке.")
    } else {
        crate::t("Включить автоклипы, чтобы автоматически сохранять моменты из эфиров этого канала.")
    };
    resp.on_hover_text(tip).changed().then(|| (row.login.clone(), on))
}

fn more(ui: &mut Ui, p: &Pal) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(29., w::CTL_H), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, resp.enabled(), crate::t("Действия с каналом"))
    });
    let hovered = w::glide(ui, resp.id.with("ink"), f32::from(resp.hovered()), 0.1);
    let paint = ui.painter();
    if resp.has_focus() || hovered > 0. {
        paint.rect_stroke(
            r.shrink(1.),
            8,
            Stroke::new(
                1.2,
                p.muted
                    .gamma_multiply(if resp.has_focus() { 1. } else { 0.4 * hovered }),
            ),
            StrokeKind::Inside,
        );
    }
    let wave = w::symbol_phase(ui, resp.id.with("more"), resp.hovered() || resp.has_focus());
    for (dx, delay) in [(-5., 0.), (0., 0.2), (5., 0.4)] {
        let u = ((wave - delay) / 0.6).clamp(0., 1.);
        let rise = 4. * u * (1. - u);
        paint.circle_filled(r.center() + vec2(dx, -3.2 * rise * rise), 1.55, w::lerp(p.muted, p.text, hovered));
    }
    resp.on_hover_text(crate::t("Добавить на рабочий стол или убрать канал из списка"))
}

fn identity(
    ui: &mut Ui,
    p: &Pal,
    row: &Streamer,
    name: &str,
    detail: &str,
    live: bool,
    width: f32,
    fold: Option<f32>,
) -> egui::Response {
    let mode = if fold.is_some() {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (r, hit) = ui.allocate_exact_size(vec2(width.max(58.), 41.), mode);
    if !ui.is_rect_visible(r) {
        return hit;
    }
    let paint = ui.painter_at(r);
    let text_left = r.left() + 29.;
    let right = r.right() - if fold.is_some() { 15. } else { 0. };
    let font = w::fb(w::T_HEAD);
    let text = fit_text(&paint, name, font.clone(), right - text_left, false);
    let text_bounds = paint.text(
        pos2(text_left, r.center().y - 9.),
        Align2::LEFT_CENTER,
        text,
        font,
        p.text,
    );
    let font = w::f(w::T_HINT);
    let sub = fit_text(&paint, detail, font.clone(), r.right() - text_left, false);
    paint.text(
        pos2(text_left, r.center().y + 10.),
        Align2::LEFT_CENTER,
        sub,
        font,
        p.muted,
    );
    let icon = Rect::from_center_size(r.left_center() + vec2(10., 0.), Vec2::splat(20.));
    let over = hit.hovered() || hit.has_focus();
    w::paint_platform_hover(ui, icon, crate::kick::site(&row.login), hit.id, over);
    if live {
        let marker = icon.right_bottom() - vec2(1., 1.);
        if w::motion(ui) {
            let t = (ui.input(|i| i.time) * 2.4).sin() as f32 * 0.5 + 0.5;
            paint.circle_filled(marker, 5. + 2. * t, p.live.gamma_multiply(0.24 * (1. - t)));
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(66));
        }
        paint.circle_filled(marker, 5., p.card);
        paint.circle_filled(marker, 3.8, p.live);
    }
    if let Some(expand) = fold {
        let at = pos2(
            (text_bounds.right() + 10.).min(r.right() - 6.),
            text_bounds.center().y,
        );
        let (s, c) = (expand * std::f32::consts::FRAC_PI_2).sin_cos();
        let line = Stroke::new(1.6, if hit.hovered() { p.text } else { p.muted });
        let (dir, cross) = (vec2(c, s), vec2(-s, c));
        let t = w::symbol_phase(ui, hit.id.with("fold-caret"), over);
        let lean = t * t * (3. - 2. * t);
        let tip = at + dir * (1.9 + 1.8 * lean);
        for side in [-1., 1.] {
            paint.line_segment([at - dir * (1.9 - 0.65 * lean) + cross * (3.8 + 0.4 * lean) * side, tip], line);
        }
        if hit.has_focus() {
            paint.rect_stroke(r.shrink(0.5), 6, Stroke::new(1., p.text), StrokeKind::Inside);
        }
    }
    hit
}

impl App {
    fn channel_actions(&mut self, ui: &mut Ui, p: &Pal, row: &Streamer) {
        let youtube = crate::youtube_live::is(&row.login);
        let (a, b) = if youtube {
            ("Открыть", "Мои клипы")
        } else {
            ("Клипы зрителей", "Записи")
        };
        ui.horizontal(|ui| {
            let (left, right) = (w::button_width(ui, a), w::button_width(ui, b));
            let room = ui.available_width() - ui.spacing().item_spacing.x;
            let share = ((room + left - right) / 2.).floor();
            let first = w::button_exact(ui, p, a, Kind::Soft, share);
            let second = w::button_exact(ui, p, b, Kind::Soft, room - share);
            if youtube {
                if first.on_hover_text(crate::t("Открыть канал на YouTube")).clicked() {
                    ui.ctx()
                        .open_url(egui::OpenUrl::new_tab(crate::youtube_live::channel_url(
                            &row.login,
                        )));
                }
                if second
                    .on_hover_text(crate::t("Показать клипы этого канала в библиотеке"))
                    .clicked()
                {
                    self.lists[0].search = row.login.clone();
                    self.lists[0].kind = ALL;
                    self.compact_streamers_open = false;
                    self.go_tab(0, self.now());
                }
            } else {
                if first
                    .on_hover_text(crate::t("Выбрать период и скачать лучшие клипы зрителей этого канала"))
                    .clicked()
                {
                    self.compact_streamers_open = false;
                    self.ask_ready(Some(row.login.clone()));
                }
                if second
                    .on_hover_text(crate::t("Показать прошедшие эфиры этого канала"))
                    .clicked()
                {
                    self.vod_login = row.login.clone();
                    self.compact_streamers_open = false;
                    self.go_tab(2, self.now());
                }
            }
        });
    }

    pub(super) fn streamer_cards(&mut self, ui: &mut Ui, p: &Pal) {
        let (mut streamers, folded, shared_live) =
            self.cfg(|c| (c.streamers.clone(), c.folded_cards.clone(), c.shared_live));
        // Filter the view, never the saved profile. A linked Twitch or Kick
        // channel with a hidden owner is displayed as its own card.
        streamers.retain(|s| crate::youtube_live::can_watch(&s.login));
        if streamers.is_empty() {
            let hint = if cfg!(fc_creator) { crate::t("Добавь канал с Twitch или Kick.") }
                else { crate::t("Добавь канал с Twitch, Kick или YouTube.") };
            w::wrap(ui, p, hint, w::T_HINT, true);
            return;
        }
        let status = self.eng.status.lock().unwrap().clone();
        let mut linked = std::collections::HashMap::<String, Vec<Streamer>>::new();
        let roots: HashSet<_> = streamers
            .iter()
            .filter(|s| s.linked_to.is_none())
            .map(|s| s.login.clone())
            .collect();
        streamers.retain(|s| {
            if let Some(key) = s.linked_to.as_ref().filter(|k| roots.contains(*k)) {
                linked.entry(key.clone()).or_default().push(s.clone());
                return false;
            }
            true
        });
        self.sort_cards(&mut streamers, &linked, &status);
        let live = |s: &Streamer| status.get(&s.login).is_some_and(|x| x.live);
        let mut toggle = None;
        let mut remove = None;
        for row in &streamers {
            let fill = if p.side == p.card { p.field } else { p.card };
            let frame = egui::Frame::new()
                .fill(fill)
                .stroke(Stroke::new(1., p.border))
                .corner_radius(12)
                .inner_margin(egui::Margin {
                    left: 10,
                    right: 9,
                    top: 8,
                    bottom: 9,
                });
            let card = ui.push_id(("streamer", &row.login), |ui| {
                w::glass_group(ui, p, frame, |ui| {
                    ui.set_width(ui.available_width());
                    let others = linked.get(&row.login);
                    let closed = folded.contains(&row.login);
                    let expand = w::glide(ui, ui.scope_id().with("fold"), f32::from(!closed), 0.16);
                    let name = if row.name.is_empty() {
                        crate::kick::slug(&row.login)
                    } else {
                        &row.name
                    };
                    let group_live = live(row) || others.is_some_and(|group| group.iter().any(live));
                    let detail = if let Some(group) = others {
                        std::iter::once(row)
                            .chain(group)
                            .map(|s| crate::kick::site(&s.login))
                            .collect::<Vec<_>>()
                            .join(" · ")
                    } else {
                        state_line(row, status.get(&row.login))
                    };
                    ui.spacing_mut().item_spacing.y = 7.;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.;
                        let removing = self
                            .remove_ask
                            .as_ref()
                            .is_some_and(|(login, _)| login == &row.login);
                        let reserve = if removing {
                            w::button_width(ui, "Удалить?") + 4.
                        } else {
                            29. + 4. + w::CTL_H + 4. + 4. + if others.is_none() { 44. } else { 0. }
                        };
                        let width = ui.available_width() - reserve;
                        let hit = identity(ui, p, row, name, &detail, group_live, width, Some(expand))
                            .on_hover_cursor(egui::CursorIcon::PointingHand);
                        let action = if closed {
                            crate::t("Развернуть")
                        } else {
                            crate::t("Свернуть")
                        };
                        hit.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::Role::Button,
                                hit.enabled(),
                                format!("{action} · {name}"),
                            )
                        });
                        hit.context_menu(|ui| {
                            if ui.fc_button(crate::t("На стол FastClipper…")).clicked() {
                                self.pin_channel(&row.login);
                                ui.close();
                            }
                        });
                        if hit
                            .on_hover_text(crate::tf!("{name} · {detail}\n{action} карточку"))
                            .clicked()
                        {
                            self.remove_ask = None;
                            self.set_cfg(|cfg| {
                                if !cfg.folded_cards.remove(&row.login) {
                                    cfg.folded_cards.insert(row.login.clone());
                                }
                            });
                            ui.ctx().request_repaint();
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if removing {
                                if w::button(ui, p, "Удалить?", Kind::Danger)
                                    .on_hover_text(crate::t("Убрать канал из списка. Клипы сохранятся."))
                                    .clicked()
                                {
                                    remove = Some(row.login.clone());
                                }
                                ui.ctx()
                                    .request_repaint_after(std::time::Duration::from_millis(200));
                                return;
                            }
                            let menu = more(ui, p);
                            egui::Popup::menu(&menu)
                                .align(egui::RectAlign::BOTTOM_END)
                                .show(|ui| {
                                    if ui.fc_button(crate::t("На стол FastClipper…")).clicked() {
                                        self.pin_channel(&row.login);
                                        ui.close();
                                    }
                                    let label = if others.is_some() {
                                        crate::t("Убрать площадки…")
                                    } else {
                                        crate::t("Убрать канал…")
                                    };
                                    if ui
                                        .fc_button(label)
                                        .on_hover_text(crate::t("Клипы останутся в библиотеке"))
                                        .clicked()
                                    {
                                        if others.is_some() {
                                            self.remove_group = Some((row.login.clone(), Vec::new()));
                                        } else {
                                            self.remove_ask = Some((row.login.clone(), self.now()));
                                        }
                                        ui.close();
                                    }
                                });
                            let own = !shared_live && row.live.is_some();
                            let hint = if own {
                                crate::t("Площадки и личные настройки эфира")
                            } else {
                                crate::t("Площадки и общие настройки эфира")
                            };
                            if w::button_compact(
                                ui,
                                p,
                                "Настройки",
                                if own { Kind::Accent } else { Kind::Soft },
                                true,
                            )
                            .on_hover_text(hint)
                            .clicked()
                            {
                                self.edit_live(row.clone());
                            }
                            if others.is_none()
                                && let Some(changed) = watch(ui, p, row)
                            {
                                toggle = Some(changed);
                            }
                        });
                    });
                    if expand <= 0. {
                        return;
                    }
                    let lines = 1 + others.map_or(0, Vec::len);
                    let gap = ui.spacing().item_spacing.y;
                    let height = if others.is_some() {
                        lines as f32 * (41. + w::CTL_H + 3. * gap) - gap
                    } else {
                        w::CTL_H
                    };
                    let (area, _) = ui.allocate_exact_size(
                        vec2(ui.available_width(), (height * expand).round()),
                        Sense::hover(),
                    );
                    let mut body = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(area)
                            .layout(egui::Layout::top_down(egui::Align::Min)),
                    );
                    // A fully exposed control may lift beyond the layout slot. Keep
                    // the animated reveal clipped while the channel is opening.
                    let bounds = if p.glass && expand >= 0.999 {
                        area.expand(10.)
                    } else { area };
                    body.set_clip_rect(bounds.intersect(ui.clip_rect()));
                    body.multiply_opacity(expand);
                    for channel in std::iter::once(row).chain(others.into_iter().flatten()) {
                        if others.is_some() {
                            let top = body.next_widget_position();
                            body.painter().line_segment(
                                [top, top + vec2(body.available_width(), 0.)],
                                Stroke::new(1., p.border),
                            );
                            body.add_space(7.);
                            body.horizontal(|ui| {
                                let name = crate::kick::slug(&channel.login);
                                let detail = state_line(channel, status.get(&channel.login));
                                let width = ui.available_width() - 40. - ui.spacing().item_spacing.x;
                                identity(ui, p, channel, name, &detail, live(channel), width, None)
                                    .on_hover_text(format!("{name} · {detail}"));
                                if let Some(changed) = watch(ui, p, channel) {
                                    toggle = Some(changed);
                                }
                            });
                        }
                        self.channel_actions(&mut body, p, channel);
                    }
                })
            });
            if p.festive {
                let key = ui.scope_id().with(("streamer-card", &row.login));
                w::winter::ledge(ui, key, card.inner.response.rect, 12., 4.);
            }
            ui.add_space(2.);
        }
        if let Some((id, on)) = toggle {
            self.set_cfg(|cfg| {
                if let Some(channel) = cfg.streamers.iter_mut().find(|s| s.login == id) {
                    channel.watch = on;
                }
            });
            self.eng.sync_watchers();
        }
        if let Some(id) = remove {
            self.remove_ask = None;
            self.remove_channels(&id, std::slice::from_ref(&id));
        }
    }
}
