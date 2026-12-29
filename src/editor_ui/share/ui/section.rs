use super::super::{
    outbox::Phase,
    panel::{Connect, Section, Target},
    schedule::When,
};
use super::*;

fn header(ui: &mut Ui, p: &Pal, s: &mut Section) {
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 40.), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, s.site.target()));
    let hovered = resp.hovered() || resp.has_focus();
    let ink = if hovered { p.text } else { p.muted };
    let text = if !s.expanded && s.targets.iter().any(|t| t.editing_time.is_some()) {
        crate::t("Время не сохранено").to_owned()
    } else if !s.direct {
        crate::t("Нет подключения").to_owned()
    } else if s.targets.is_empty() {
        crate::t("Нет аккаунтов").to_owned()
    } else {
        crate::tf!("Выбрано {} из {}", s.checked(), s.targets.len())
    };
    let center = r.left_center();
    entry::section_mark(ui, s.site, center + vec2(16., 0.), 26.);
    w::icon_label(
        ui.painter(),
        center + vec2(41., 0.),
        Align2::LEFT_CENTER,
        s.site.target(),
        w::fb(16.),
        p.text,
    );
    if r.width() > 317. {
        w::icon_label(
            ui.painter(),
            r.right_center() - vec2(34., 0.),
            Align2::RIGHT_CENTER,
            text,
            w::f(w::T_HINT),
            ink,
        );
    }
    let c = r.right_center() - vec2(12., 0.);
    let dy = 2.3
        - 4.6
            * ui.ctx()
                .animate_bool_with_time(resp.id.with("disclosure"), s.expanded, 0.14);
    ui.painter().add(egui::Shape::line(
        vec![c + vec2(-5., -dy), c + vec2(0., dy), c + vec2(5., -dy)],
        Stroke::new(1.7, ink),
    ));
    if resp
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
    {
        s.expanded = !s.expanded;
        if !s.expanded {
            for target in &mut s.targets {
                target.leave_time();
            }
            s.remove = None;
        }
    }
}
fn delivery(ui: &mut Ui, p: &Pal, outbox: &Outbox, t: &mut Target) {
    let Some(job) = t.job else { return };
    if let Some((phase, percent, _)) = outbox.status(job) {
        let color = match &phase {
            Phase::Failed(_) | Phase::Missed | Phase::Complete(api::Receipt::Uncertain) => p.danger,
            Phase::Complete(_) => p.ok,
            _ => p.muted,
        };
        let status = if matches!(phase, Phase::Sending) && percent < 100 {
            crate::tf!("Загрузка · {percent}%")
        } else {
            phase.label().to_string()
        };
        ui.colored_label(color, status);
        if matches!(phase, Phase::Sending | Phase::Waiting) {
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
    }
}
fn timing(ui: &mut Ui, p: &Pal, t: &mut Target, common: &When) {
    if t.job.is_some() {
        return;
    }
    let Some(when) = t.editing_time.as_mut() else {
        return;
    };
    let now = auth::now() as i64;
    let mut save = false;
    let mut cancel = false;
    let mut reset = false;
    let offset = (ui.available_width()
        - 108.
        - 70.
        - w::button_width(ui, "Готово")
        - w::button_width(ui, "Сейчас")
        - if t.own_time.is_some() {
            w::button_width(ui, "Как у всех") + 8.
        } else {
            0.
        }
        - 24.
        - 42.
        - w::button_width(ui, "Отмена")
        - 8.)
        .max(0.);
    ui.horizontal_wrapped(|ui| {
        if offset > 0. {
            ui.add_space(offset);
        }
        let date = w::input(ui, p, &mut when.date, "ДД.ММ.ГГГГ", 108.);
        let clock = w::input(ui, p, &mut when.clock, "ЧЧ:ММ", 70.);
        brand::outline(ui, p, &date);
        brand::outline(ui, p, &clock);
        if date.has_focus() || date.lost_focus() || clock.has_focus() || clock.lost_focus() {
            save = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        }
        cancel = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let done = w::button_dim(ui, p, "Готово", Kind::Soft, when.due(now).is_ok(), false);
        t.time_actions_visible = ui.clip_rect().contains_rect(done.rect);
        save |= done.clicked();
        if quiet(ui, p, "Сейчас").clicked() {
            when.later = false;
            save = true;
        }
        if t.own_time.is_some() {
            reset = quiet(ui, p, "Как у всех").clicked();
        }
        cancel |= quiet(ui, p, "Отмена").clicked();
    });
    if let Err(message) = when.due(now) {
        ui.colored_label(p.danger, message);
    }
    if reset || cancel {
        if reset {
            t.own_time = None;
            if t.form.account.is_some() {
                t.error = None;
            }
        }
        t.discard_time();
    } else if save {
        // Invalid drafts remain open with the validation message shown above.
        let _ = t.apply_time(common, now);
    }
}

fn account_list(ui: &mut Ui, p: &Pal, s: &mut Section, common: &When, outbox: &Outbox) {
    let mut remove = None;
    let mut time_row = None;
    let mut focus = s.focus;
    let return_to_time = s.return_to_time.take();
    let names = s.display_names();
    for (i, t) in s.targets.iter_mut().enumerate() {
        let row = ui.push_id(("account", &t.label.id.clone()), |ui| {
            let selected = t.checked && focus == Some(i);
            let name = &names[i];
            let width = ui.available_width();
            let label = match t.job.and_then(|id| outbox.status(id)) {
                Some((_, _, Some(ts))) => schedule::short(ts),
                Some((_, _, None)) => crate::t("Сейчас").to_owned(),
                None => t
                    .editing_time
                    .as_ref()
                    .unwrap_or_else(|| t.when(common))
                    .text(),
            };
            let time_width = w::button_width(ui, &label).max(w::button_width(ui, "00.00 · 00:00"));
            ui.horizontal_wrapped(|ui| {
                if t.job.is_none() {
                    let mut checked = t.checked;
                    let response = w::check(ui, p, &mut checked, "")
                        .on_hover_text(crate::tf!("Выбрать {name}"));
                    if response.changed() {
                        t.set_checked(checked, ui.ctx());
                        if checked {
                            focus = Some(i)
                        }
                    }
                }
                let other = if t.job.is_none() {
                    26. + 3. * ui.spacing().item_spacing.x + w::button_width(ui, "…")
                } else {
                    ui.spacing().item_spacing.x
                };
                let room = if width >= other + time_width + 92. {
                    width - time_width - other
                } else {
                    width
                        - if t.job.is_none() {
                            26. + ui.spacing().item_spacing.x
                        } else {
                            0.
                        }
                };
                let (r, resp) = ui.allocate_exact_size(vec2(room.max(55.), 32.), Sense::click());
                let color = if selected {
                    p.on_accent
                } else if resp.hovered() {
                    p.text
                } else {
                    p.muted
                };
                if selected {
                    ui.painter().rect_filled(r, 7, p.sel);
                }
                let mut job = egui::text::LayoutJob::simple_singleline(
                    name.to_owned(),
                    w::fb(w::T_TEXT),
                    color,
                );
                job.wrap = egui::text::TextWrapping::truncate_at_width((r.width() - 14.).max(1.));
                let line = ui.painter().layout_job(job);
                let top = w::label_top(ui.painter(), &line, r.center().y);
                ui.painter()
                    .galley(egui::pos2(r.left() + 7., top), line, color);
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
                if resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(name)
                    .clicked()
                    && t.job.is_none()
                {
                    if !t.checked {
                        t.set_checked(true, ui.ctx())
                    }
                    focus = Some(i)
                }
                if t.job.is_none() {
                    let active = if t.editing_time.is_some() {
                        Kind::Accent
                    } else {
                        Kind::Soft
                    };
                    let time = w::button_exact(ui, p, &label, active, time_width);
                    brand::outline(ui, p, &time);
                    if time
                        .on_hover_text(if t.editing_time.is_some() {
                            crate::t("Закрыть без изменений")
                        } else {
                            crate::t("Поменять время публикации")
                        })
                        .clicked()
                    {
                        t.toggle_time(common);
                        if t.editing_time.is_some() {
                            time_row = Some(i);
                            if t.checked {
                                focus = Some(i);
                            }
                        }
                    }
                    if quiet(ui, p, "…")
                        .on_hover_text(crate::t("Управление аккаунтом"))
                        .clicked()
                    {
                        s.remove = if s.remove == Some(i) { None } else { Some(i) };
                    }
                } else {
                    w::label(ui, p, label, w::T_HINT, true);
                }
            });
            if t.editing_time.is_some() {
                w::wrap(
                    ui,
                    p,
                    crate::tf!("Время для {name} · не сохранено"),
                    w::T_HINT,
                    false,
                );
            }
            timing(ui, p, t, common);
            if t.loading.is_some() {
                ui.spinner();
            }
            if let Some(error) = &t.error {
                ui.colored_label(p.danger, error);
                if t.form.account.is_none() && quiet(ui, p, "Проверить заново").clicked()
                {
                    t.set_checked(true, ui.ctx());
                }
            }
            if s.remove == Some(i) {
                w::wrap(
                    ui,
                    p,
                    crate::tf!(
                        "Отключить {name} на этом компьютере или отозвать доступ на площадке?"
                    ),
                    w::T_TEXT,
                    false,
                );
                if s.site == Platform::YouTube {
                    w::wrap(
                        ui,
                        p,
                        crate::t(
                            "Отзыв доступа может затронуть другие каналы того же аккаунта Google.",
                        ),
                        w::T_HINT,
                        true,
                    );
                }
                ui.horizontal_wrapped(|ui| {
                    if quiet(ui, p, "Назад").clicked() {
                        s.remove = None;
                    }
                    if w::button(ui, p, "Отключить здесь", Kind::Soft).clicked() {
                        remove = Some((i, false));
                    }
                    if w::button(ui, p, "Отозвать доступ", Kind::Danger).clicked() {
                        remove = Some((i, true));
                    }
                });
            }
            delivery(ui, p, outbox, t);
        });
        if return_to_time == Some(i) {
            ui.scroll_to_rect(row.response.rect, Some(egui::Align::Center));
        }
    }
    if let Some(open) = time_row {
        for (i, t) in s.targets.iter_mut().enumerate() {
            if i != open {
                t.leave_time();
            }
        }
    }
    if let Some((i, revoke)) = remove {
        let label = s.targets[i].label.clone();
        if outbox.uses(label.site, &label.id) {
            s.error = Some(
                crate::t("Заверши или отмени публикации для этого аккаунта в очереди.").into(),
            );
        } else if s.disconnecting.is_none() {
            s.disconnecting = Some((
                label.id.clone(),
                panel::task(ui.ctx(), move || accounts::remove(&label, revoke)),
            ));
            s.error = None;
        }
        s.remove = None;
    }
    if focus != s.focus && time_row.is_none() {
        for (i, t) in s.targets.iter_mut().enumerate() {
            if focus != Some(i) {
                t.leave_time();
            }
        }
    }
    s.focus = focus;
    s.select_editor();
}

pub(super) fn draw(
    ui: &mut Ui,
    p: &Pal,
    s: &mut Section,
    media: Option<&Media>,
    common: &When,
    outbox: &Outbox,
    connect: Option<&Connect>,
    requested: &mut Option<Platform>,
) -> Rect {
    let padding = if ui.available_width() > 440. { 15 } else { 10 };
    brand::group(ui, p, s.site, padding, |ui, p| {
        body(ui, p, s, media, common, outbox, connect, requested)
    })
    .response
    .rect
}
fn body(
    ui: &mut Ui,
    p: &Pal,
    s: &mut Section,
    media: Option<&Media>,
    common: &When,
    outbox: &Outbox,
    connect: Option<&Connect>,
    requested: &mut Option<Platform>,
) {
    ui.set_width(ui.available_width());
    header(ui, p, s);
    if !s.expanded {
        return;
    }
    if let Some(message) = &s.error {
        ui.colored_label(p.danger, message);
    }
    if let Some(media) = media
        && let Err(e) = media.supports(s.site, 600)
    {
        ui.colored_label(p.danger, e);
    }
    if !s.direct {
        setup::unconfigured(ui, p, s);
        return;
    }
    if s.disconnecting.is_some() {
        ui.horizontal(|ui| {
            ui.spinner();
            w::label(ui, p, crate::t("Отключаю аккаунт…"), w::T_TEXT, true);
        });
        return;
    }
    let help = crate::t("Галочка выбирает аккаунт. Нажми на его название, чтобы изменить текст.");
    let mut add_in_heading = false;
    if s.targets.len() > 1 && s.targets.iter().any(|t| t.job.is_none()) {
        let text_width = ui
            .painter()
            .layout_no_wrap(help.into(), w::f(w::T_HINT), p.muted)
            .size()
            .x;
        add_in_heading = connect.is_none()
            && text_width + w::button_width(ui, "Добавить аккаунт") + 16. <= ui.available_width();
        if add_in_heading {
            ui.horizontal(|ui| {
                w::label(ui, p, help, w::T_HINT, true);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if quiet(ui, p, "Добавить аккаунт").clicked() {
                        *requested = Some(s.site);
                    }
                });
            });
        } else {
            w::wrap(ui, p, help, w::T_HINT, true);
        }
    }
    account_list(ui, p, s, common, outbox);
    if let Some(c) = connect.filter(|c| c.site == s.site) {
        ui.horizontal_wrapped(|ui| {
            ui.spinner();
            w::label(ui, p, crate::t("Заверши вход в браузере"), w::T_TEXT, true);
            if quiet(ui, p, "Отменить").clicked() {
                c.stop.store(true, Ordering::Release)
            }
        });
    } else if s.targets.is_empty() {
        w::wrap(
            ui,
            p,
            crate::t("Войди через браузер. После подключения отметь аккаунты для этого клипа."),
            w::T_TEXT,
            true,
        );
        setup::terms(ui, p, s);
        ui.add_space(8.);
        let label = crate::tf!("Подключить {}", s.site.name());
        if entry::brand_button(ui, s.site, &label, connect.is_none() && s.setup.accepted).clicked() {
            *requested = Some(s.site)
        }
    } else if !add_in_heading
        && ui
            .add_enabled_ui(connect.is_none(), |ui| quiet(ui, p, "Добавить аккаунт"))
            .inner
            .clicked()
    {
        *requested = Some(s.site)
    }
    #[cfg(fc_publish_dev)]
    if s.targets.is_empty() && connect.is_none() {
        setup::forget(ui, p, s);
    }
    if s.targets.is_empty() {
        w::line(ui, p);
        fields::edit(ui, p, &mut s.template, true);
    }
    if s.private_only {
        w::wrap(
            ui,
            p,
            crate::t("Тестовый доступ TikTok. Нужен закрытый профиль. Клип увидишь только ты."),
            w::T_HINT,
            true,
        );
    }
    if let Some(i) = s.focus {
        let several = s.targets.len() > 1;
        let names = s.display_names();
        let t = &mut s.targets[i];
        if t.form.account.is_some() && t.checked {
            w::line(ui, p);
            ui.push_id(("metadata", t.label.id.clone()), |ui| {
                if several {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(crate::tf!("Настройки для {}", names[i]))
                                .font(w::fb(w::T_TEXT))
                                .color(p.text),
                        )
                        .truncate(),
                    );
                }
                let before = t.form.clone();
                fields::edit(ui, p, &mut t.form, false);
                if t.form != before {
                    t.form.controls.accepted = false;
                    t.error = None;
                }
                fields::consent(ui, p, &mut t.form);
            });
        }
    }
    ui.add_space(2.);
}
