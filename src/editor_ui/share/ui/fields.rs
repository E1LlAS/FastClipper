use super::*;

fn privacy(ui: &mut Ui, p: &Pal, f: &mut PostForm) {
    let Some(user) = &f.account else { return };
    w::label(ui, p, crate::t("Кто увидит"), w::T_HINT, true);
    let controls = &mut f.controls;
    let branded = controls.promo && controls.paid;
    egui::ComboBox::from_id_salt(("publish-access", f.site.index(), &user.id))
        .selected_text(form::visibility(&controls.privacy))
        .width(ui.available_width().clamp(128., 214.))
        .show_combo(ui, |ui| {
            for value in &user.privacy {
                let allowed = !branded || user.choices(true).any(|s| s == value);
                ui.add_enabled_ui(allowed, |ui| {
                    ui.fc_value(&mut controls.privacy, value.clone(), form::visibility(value));
                }).response.on_disabled_hover_text(crate::t(
                    "Для платного партнёрства нужен доступ для всех или друзей",
                ));
            }
        });
}

fn title(ui: &mut Ui, p: &Pal, f: &mut PostForm) {
    w::label(
        ui,
        p,
        if f.site == Platform::YouTube {
            crate::tf!("Название   {} / 100", f.title.chars().count())
        } else {
            crate::t("Название").to_owned()
        },
        w::T_HINT,
        true,
    );
    let field = w::input(ui, p, &mut f.title, "Название клипа", ui.available_width());
    brand::outline(ui, p, &field);
}

pub(super) fn edit(
    ui: &mut Ui,
    p: &Pal,
    f: &mut PostForm,
    draft: bool,
) {
    let yt = f.site == Platform::YouTube;
    let narrow = ui.available_width() < 406.;
    if !narrow && !draft {
        ui.horizontal_top(|ui| {
            let width = ui.available_width() - ui.spacing().item_spacing.x - 157.;
            ui.allocate_ui_with_layout(
                vec2(width, 0.),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_width(width);
                    title(ui, p, f);
                },
            );
            ui.vertical(|ui| {
                ui.set_width(157.);
                privacy(ui, p, f);
            });
        });
    } else {
        title(ui, p, f);
        if !draft {
            privacy(ui, p, f)
        }
    }
    let count = if yt {
        crate::tf!("{} / 5 000 Б", f.text.len())
    } else {
        format!("{} / 2 200", f.tiktok_caption().encode_utf16().count())
    };
    w::label(ui, p, crate::tf!("Описание   {count}"), w::T_HINT, true);
    let lines = 3;
    let text = egui::TextEdit::multiline(&mut f.text)
        .desired_width(f32::INFINITY)
        .desired_rows(lines)
        .hint_text(crate::t("Подпись и хештеги"))
        .font(w::f(w::T_TEXT))
        .text_color(p.text)
        .background_color(p.field)
        .margin(egui::Margin::symmetric(10, 8));
    egui::ScrollArea::vertical()
        .id_salt("caption-lines")
        .max_height(105.)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let field = w::edit_field(ui, p, true, text);
            brand::outline(ui, p, &field);
        });
    if !yt {
        w::wrap(
            ui,
            p,
            crate::t("В TikTok название будет первой строкой подписи. Лимит общий."),
            w::T_HINT,
            true,
        );
    }
    if let Err(message) = f.check_text() {
        ui.colored_label(p.danger, message);
    }
    if draft {
        return;
    }
    if yt {
        let ai_label = "Реалистичный контент изменён или создан ИИ";
        let ai_width = 26.
            + ui.painter()
                .layout_no_wrap(crate::t(ai_label).into(), w::f(w::T_TEXT), p.text)
                .size()
                .x;
        let fits_row = ai_width <= ui.available_width();
        ui.horizontal_wrapped(|ui| {
            w::label(ui, p, crate::t("Видео для детей?"), w::T_TEXT, false);
            egui::ComboBox::from_id_salt("kids")
                .width(134.)
                .selected_text(match f.controls.for_kids {
                    None => crate::t("Выбери"),
                    Some(true) => crate::t("Да"),
                    Some(false) => crate::t("Нет"),
                })
                .show_combo(ui, |ui| {
                    ui.fc_value(&mut f.controls.for_kids, Some(true), crate::t("Да"));
                    ui.fc_value(&mut f.controls.for_kids, Some(false), crate::t("Нет"));
                });
            if fits_row {
                ui.spacing_mut().item_spacing.x = 14.;
                w::check(ui, p, &mut f.controls.artificial, ai_label);
            }
        });
        if !fits_row {
            w::check(ui, p, &mut f.controls.artificial, ai_label);
        }
    } else {
        let Some(user) = &f.account else { return };
        let c = &mut f.controls;
        ui.horizontal_wrapped(|ui| {
            w::label(ui, p, crate::t("Разрешить"), w::T_HINT, true);
            for (i, s) in [
                crate::t("Комментарии"),
                crate::t("Дуэты"),
                crate::t("Сшивание"),
            ]
            .into_iter()
            .enumerate()
            {
                ui.add_enabled(user.allowed[i], |ui: &mut Ui| {
                    w::check(ui, p, &mut c.interactive[i], s)
                })
                .on_disabled_hover_text(crate::t("Запрещено в настройках профиля TikTok"));
            }
        });
        ui.horizontal_wrapped(|ui| {
            w::check(ui, p, &mut c.artificial, "Создано ИИ");
            if w::check(ui, p, &mut c.promo, "Рекламный контент").changed() {
                c.own = false;
                c.paid = false;
                c.accepted = false;
            }
        });
        if c.promo {
            ui.horizontal_wrapped(|ui| {
                w::check(ui, p, &mut c.own, "Свой бренд");
                let possible = user.choices(true).any(|s| c.privacy.is_empty() || c.privacy == s);
                ui.add_enabled_ui(possible, |ui| {
                    w::check(ui, p, &mut c.paid, "Чужой бренд");
                })
                .response
                .on_disabled_hover_text(crate::t(
                    "Для платного партнёрства нужен доступ для всех или друзей",
                ));
            });
            if c.paid {
                w::wrap(
                    ui,
                    p,
                    crate::t("Метка «Платное партнёрство». Доступ для всех или друзей."),
                    w::T_HINT,
                    true,
                );
            } else if c.own {
                w::wrap(
                    ui,
                    p,
                    crate::t("Метка «Рекламный контент»."),
                    w::T_HINT,
                    true,
                );
            } else {
                w::wrap(
                    ui,
                    p,
                    crate::t("Выбери хотя бы один бренд."),
                    w::T_HINT,
                    true,
                );
            }
        }
    }
}

/// Give links the same ink baseline and tap height as w::check, but a
/// separate accessible action. Reading a policy never checks consent.
pub(super) fn inline(ui: &mut Ui, p: &Pal, text: &str, url: Option<&str>, width: f32) {
    let ink = if url.is_some() { p.accent } else { p.text };
    let line = ui
        .painter()
        .layout(text.to_owned(), w::f(w::T_TEXT), ink, width);
    let extent = vec2(line.size().x, w::CTL_H.max(line.size().y + 6.));
    let (r, resp) = ui.allocate_exact_size(
        extent,
        if url.is_some() {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let pos = egui::pos2(r.left(), w::label_top(ui.painter(), &line, r.center().y));
    ui.painter().galley(pos, line, ink);
    if let Some(url) = url {
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Link, true, text));
        let active = resp.hovered() || resp.has_focus();
        let bottom = r.center().y + (extent.y - w::CTL_H) * 0.5 + 9.;
        ui.painter().hline(
            r.x_range(),
            bottom,
            Stroke::new(if active { 1.7 } else { 1. }, ink),
        );
        if resp.has_focus() {
            ui.painter().rect_stroke(
                r.expand(1.),
                4,
                Stroke::new(1., ink),
                egui::StrokeKind::Inside,
            );
        }
        let resp = resp
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(url);
        if resp.clicked() || resp.middle_clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
    }
}

pub(super) fn consent(ui: &mut Ui, p: &Pal, f: &mut PostForm) {
    let c = &mut f.controls;
    let yt = f.site == Platform::YouTube;
    let label = if yt {
        "У меня есть права на ролик. Принимаю"
    } else {
        "У меня есть права на ролик. При публикации принимаю"
    };
    let width = ui.available_width();
    let check_width = 26.
        + ui.painter()
            .layout_no_wrap(crate::t(label).into(), w::f(w::T_TEXT), p.text)
            .size()
            .x;
    let stacked = check_width > width;
    if stacked {
        w::check(ui, p, &mut c.accepted, label);
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4., 0.);
        if !stacked {
            w::check(ui, p, &mut c.accepted, label);
        }
        if yt {
            inline(
                ui,
                p,
                crate::t("условия YouTube"),
                Some("https://www.youtube.com/t/terms"),
                width,
            );
        } else {
            if c.promo && c.paid {
                inline(
                    ui,
                    p,
                    crate::t("правила брендированного контента"),
                    Some("https://www.tiktok.com/legal/page/global/bc-policy/en"),
                    width,
                );
                inline(ui, p, crate::t("и"), None, width);
            }
            inline(
                ui,
                p,
                crate::t("условия использования музыки TikTok"),
                Some("https://www.tiktok.com/legal/page/global/music-usage-confirmation/en"),
                width,
            );
        }
    });
}
