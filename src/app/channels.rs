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

#[test]
fn channel_identity_aligns_live_and_offline_ink_at_each_scale() {
    use egui::epaint::Shape;
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let p = w::palette("dark");
    let row = Streamer { login: "studio_fixture".into(), watch: true, ..Default::default() };
    for scale in [1., 1.25, 1.5, 2.] {
        ctx.set_pixels_per_point(scale);
        for (width, viewers) in [(125., Some(0)), (190., Some(125)), (125., None)] {
            let mut slot = Rect::NOTHING;
            let detail = crate::t("Жду эфира");
            let mut out = ctx.run_ui(Default::default(), |ui| {
                let (hit, _) = identity(ui, &p, &row, "Studio Fixture", detail, viewers.is_some(), viewers, width, Some(1.));
                slot = hit.rect;
            });
            out.textures_delta.clear();
            let mut title = None;
            let mut status = None;
            let mut triangle = None;
            let mut dot = None;
            let expected = match viewers {
                Some(0) => crate::t("В эфире").to_owned(),
                Some(n) => crate::tf!("В эфире · {}", human(n)),
                None => detail.to_owned(),
            };
            for item in &out.shapes {
                let bounds = item.shape.visual_bounding_rect();
                match &item.shape {
                    Shape::Text(line) if line.galley.text().starts_with("Studio") => {
                        title = Some(line.galley.mesh_bounds.translate(line.pos.to_vec2()));
                    }
                    Shape::Text(line) if line.galley.text() == expected => {
                        status = Some(line.galley.mesh_bounds.translate(line.pos.to_vec2()));
                    }
                    Shape::Path(_) if bounds.left() > slot.left() + 26. && bounds.top() > slot.center().y => {
                        triangle = Some(bounds);
                    }
                    Shape::Circle(circle) if circle.fill == p.live => dot = Some(circle.center),
                    _ => {}
                }
            }
            let title = title.expect("visible streamer name");
            let status = status.expect("visible channel status");
            assert!(slot.expand(0.5).contains_rect(title.union(status)));
            let middle = (title.center().y + status.center().y) * 0.5;
            assert!((middle - slot.center().y).abs() <= 0.8, "{scale} {title:?} {status:?}");
            if viewers.is_some() {
                let dot = dot.expect("online marker");
                assert!(dot.y < slot.center().y - 5. && dot.x < title.left() - 6.);
                let triangle = triangle.expect("live player action");
                assert!((triangle.center().y - status.center().y).abs() <= 0.8, "{scale} {triangle:?} {status:?}");
                assert!(triangle.right() < status.left());
                if viewers == Some(0) {
                    assert!((triangle.union(status).center().x - title.center().x).abs() <= 1.5);
                }
            } else {
                assert!(dot.is_none() && triangle.is_none());
            }
        }
    }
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

// Keep the visible letters on the same axis as the transport icon, even
// when the regular and bold typefaces have different ascenders.
fn channel_line(
    paint: &egui::Painter, at: egui::Pos2, label: Arc<egui::Galley>, color: Color32,
) -> Rect {
    let ink = if label.mesh_bounds.is_finite() && label.mesh_bounds.is_positive() {
        label.mesh_bounds
    } else {
        label.rect
    };
    let origin = at - ink.left_center().to_vec2();
    paint.galley(origin, label, color);
    ink.translate(origin.to_vec2())
}

fn identity(
    ui: &mut Ui,
    p: &Pal,
    row: &Streamer,
    name: &str,
    detail: &str,
    live: bool,
    viewers: Option<u64>,
    width: f32,
    fold: Option<f32>,
) -> (egui::Response,bool) {
    let mode = if fold.is_some() {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (id, r) = ui.allocate_space(vec2(width.max(58.), 41.));
    let hit = ui.interact(r, id, mode);
    if !ui.is_rect_visible(r) {
        return (hit,false);
    }
    let paint = ui.painter_at(r);
    let text_left = r.left() + 29.;
    let right = r.right() - if fold.is_some() { 15. } else { 0. };
    let font = w::fb(w::T_HEAD);
    let text = fit_text(&paint, name, font.clone(), right - text_left, false);
    let status_y = r.center().y + 9.;
    let text_bounds = channel_line(
        &paint,
        pos2(text_left, r.center().y - 9.),
        paint.layout_no_wrap(text, font, p.text),
        p.text,
    );
    let mut open=false;
    if let Some(viewers)=viewers {
        let line = r.with_min_y(status_y - 11.).with_max_y(status_y + 11.).with_min_x(text_left - 2.);
        #[cfg(debug_assertions)]
        crate::selftest::usability::track(ui.ctx(),"ux-live-status",line);
        let play=ui.interact(line,id.with("watch-live"),Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let color=if play.hovered() || play.has_focus(){p.text}else{w::link_ink(p)};
        if play.hovered() {paint.rect_filled(line.shrink2(vec2(0.,2.)),5,p.soft_hover);}
        let font = w::fb(w::T_HINT);
        let available = r.right() - text_left;
        let label = (viewers > 0)
            .then(|| paint.layout_no_wrap(crate::tf!("В эфире · {}", human(viewers)), font.clone(), color))
            .filter(|g| g.mesh_bounds.width() + 14. <= available)
            .unwrap_or_else(|| paint.layout_no_wrap(crate::t("В эфире").to_owned(), font, color));
        let fits = label.mesh_bounds.width() + 14. <= available;
        let group = if fits { 14. + label.mesh_bounds.width() } else { 12. };
        let start = text_left + ((text_bounds.width().min(available) - group) * 0.5).max(0.);
        w::icon(ui, pos2(start + 5., status_y), w::icon_for("Смотреть").unwrap_or_default(), 12., color);
        if fits {
            channel_line(&paint, pos2(start + 14., status_y), label, color);
        }
        if play.has_focus(){paint.rect_stroke(line,5,Stroke::new(1.,p.accent),StrokeKind::Inside);}
        play.widget_info(||egui::WidgetInfo::labeled(egui::Role::Button,play.enabled(),crate::tf!("Смотреть эфир · {name}")));
        open=play.on_hover_text(crate::tf!("Смотреть эфир · {name}\n{detail}")).clicked();
    }else{
        let font = w::f(w::T_HINT);
        let sub = fit_text(&paint, detail, font.clone(), r.right() - text_left, false);
        channel_line(&paint, pos2(text_left, status_y), paint.layout_no_wrap(sub, font, p.muted), p.muted);
    }
    let icon = Rect::from_center_size(r.left_center() + vec2(10., 0.), Vec2::splat(20.));
    let over = hit.hovered() || hit.has_focus();
    w::paint_platform_hover(ui, icon, crate::kick::site(&row.login), hit.id, over);
    if live {
        let marker = icon.right_top() + vec2(-1., 2.);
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
    (hit,open)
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
        let mut open_live = None;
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
                        let viewers=status.get(&row.login).filter(|s|s.live && others.is_none()).map(|s|s.viewers);
                        let (hit,play)=identity(ui,p,row,name,&detail,group_live,viewers,width,Some(expand));
                        if play { open_live=Some(row.login.clone()); }
                        let hit=hit.on_hover_cursor(egui::CursorIcon::PointingHand);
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
                    let active = |s:&Streamer| status.get(&s.login).is_some_and(|s|s.live && s.rec);
                    let quick_rows=std::iter::once(row).chain(others.into_iter().flatten()).filter(|s|active(s)).count();
                    let height = if others.is_some() {
                        lines as f32 * (41. + w::CTL_H + 3. * gap) - gap
                    } else {
                        w::CTL_H
                    } + (w::CTL_H + gap)*quick_rows as f32;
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
                                let viewers=status.get(&channel.login).filter(|s|s.live).map(|s|s.viewers);
                                let (hit,play)=identity(ui,p,channel,name,&detail,live(channel),viewers,width,None);
                                if play { open_live=Some(channel.login.clone()); }
                                hit.on_hover_text(format!("{name} · {detail}"));
                                if let Some(changed) = watch(ui, p, channel) {
                                    toggle = Some(changed);
                                }
                            });
                        }
                        if active(channel) { self.quick_replay(&mut body,p,&channel.login); }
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
        if let Some(login)=open_live {
            self.compact_streamers_open=false;
            self.open_live_player(&login);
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
