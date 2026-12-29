use super::*;

pub(super) fn warning(ui: &mut Ui, p: &Pal, message: &str) {
    ui.add(
        egui::Label::new(
            egui::RichText::new(message)
                .font(w::f(w::T_TEXT))
                .color(p.danger),
        )
        .wrap(),
    );
}
pub(super) fn short(ui: &mut Ui, p: &Pal, text: &str, width: f32, bold: bool) {
    let font = if bold {
        w::fb(w::T_TEXT)
    } else {
        w::f(w::T_HINT)
    };
    let display = fit_text(ui.painter(), text, font.clone(), width.max(8.), false);
    let response = ui.label(egui::RichText::new(&display).font(font).color(if bold {
        p.text
    } else {
        p.muted
    }));
    if display != text {
        response.on_hover_text(text);
    }
}
pub(super) fn source_name(path: &str) -> String {
    if let Ok(url) = url::Url::parse(path)
        && let Some(host) = url.host_str()
    {
        return host.trim_start_matches("www.").to_owned();
    }
    Path::new(path)
        .file_name()
        .and_then(|v| v.to_str())
        .unwrap_or(crate::t("Видеофайл"))
        .to_owned()
}

impl Covers {
    pub(super) fn card(&mut self, ui: &mut Ui, p: &Pal, t: &Title, width: f32) -> bool {
        let h = (width * 1.5).round();
        let (r, response) = ui.allocate_exact_size(vec2(width, h + 49.), Sense::click());
        if !ui.is_rect_visible(r) {
            return false;
        }
        let poster = Rect::from_min_size(r.min, vec2(width, h));
        self.show(ui, p, t, poster, &response);
        let painter = ui.painter();
        if response.hovered() || response.has_focus() {
            painter.rect_stroke(poster, 10, Stroke::new(2., p.accent), StrokeKind::Inside);
        }
        let title = fit_text(painter, &t.name, w::fb(w::T_HEAD), width - 2., false);
        painter.text(
            pos2(r.left(), poster.bottom() + 7.),
            Align2::LEFT_TOP,
            title,
            w::fb(w::T_HEAD),
            p.text,
        );
        let mut facts = vec![t.kind().to_owned()];
        if !t.year.is_empty() {
            facts.push(t.year.clone());
        }
        if let Some(ep) = t.last.and_then(|n| t.get(n)) {
            if t.series {
                facts.push(ep.number.stamp())
            }
            if ep.position > 0. && ep.duration > 0. {
                if !t.series {
                    facts.push(fmt_len(ep.position));
                }
                let br = Rect::from_min_max(
                    pos2(poster.left() + 8., poster.bottom() - 11.),
                    pos2(poster.right() - 8., poster.bottom() - 7.),
                );
                painter.rect_filled(br, 2, Color32::from_black_alpha(170));
                let progress = br.width() * (ep.position / ep.duration).clamp(0., 1.) as f32;
                painter.rect_filled(
                    Rect::from_min_size(br.min, vec2(progress.max(2.), br.height())),
                    2,
                    p.accent,
                );
            }
        }
        let info = fit_text(painter, &facts.join(" · "), w::f(w::T_HINT), width, false);
        painter.text(
            pos2(r.left(), poster.bottom() + 28.),
            Align2::LEFT_TOP,
            info,
            w::f(w::T_HINT),
            p.muted,
        );
        response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(if t.name != t.original && !t.original.is_empty() {
                format!("{}\n{}", t.name, t.original)
            } else {
                t.name.clone()
            })
            .clicked()
    }

    pub(super) fn info(&mut self, ui: &mut Ui, p: &Pal, t: &Title) {
        ui.horizontal_top(|ui| {
            if !t.poster.is_empty() {
                let (r, owner) = ui.allocate_exact_size(vec2(102., 153.), Sense::hover());
                self.show(ui, p, t, r, &owner);
                ui.add_space(w::GAP_S);
            }
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                w::title(ui, p, &t.name, 21.);
                let mut facts = vec![t.kind()];
                if !t.year.is_empty() {
                    facts.push(&t.year)
                }
                if !t.original.is_empty() && t.name != t.original {
                    facts.push(&t.original)
                }
                if !t.detail.is_empty() {
                    facts.push(&t.detail)
                }
                w::wrap(ui, p, facts.join("   ·   "), w::T_TEXT, true);
                if !t.about.is_empty() {
                    let mut desc = t.about.chars().take(224).collect::<String>();
                    if desc.len() < t.about.len() {
                        if let Some((a, _)) = desc.rsplit_once(' ') {
                            desc = a.to_owned()
                        }
                        desc.push('…');
                    }
                    ui.add_space(2.);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(desc)
                                .font(w::f(w::T_TEXT))
                                .color(p.text),
                        )
                        .wrap(),
                    )
                    .on_hover_text(&t.about);
                }
                ui.add_space(2.);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = w::GAP_L;
                    if let Some(link) = catalog::kinopoisk(t) {
                        ui.hyperlink_to(crate::t("Кинопоиск"), link);
                    }
                    if !t.wiki.is_empty() {
                        ui.hyperlink_to(crate::t("Википедия"), catalog::wikipedia(&t.wiki));
                    }
                });
            });
        });
    }
}
pub(super) fn episode_picker(
    ui: &mut Ui,
    p: &Pal,
    t: &Title,
    current: Number,
    compact: bool,
) -> Option<Number> {
    if !t.series || t.episodes.is_empty() {
        return None;
    }
    let mut n = current;
    let season_label = |s: u16| {
        if s == 0 {
            crate::t("Спецвыпуски").to_owned()
        } else {
            crate::tf!("Сезон {s}")
        }
    };
    egui::ComboBox::from_id_salt(("season", &t.id))
        .width(106.)
        .selected_text(season_label(n.season))
        .show_combo(ui, |ui| {
            for s in t.seasons() {
                if ui
                    .fc_choice(s == n.season, season_label(s))
                    .clicked()
                    && s != n.season
                    && let Some(ep) = t.episodes.iter().find(|e| e.number.season == s)
                {
                    n = ep.number;
                }
            }
        });
    let label = |e: &Episode| {
        if e.name.is_empty() {
            crate::tf!("Серия {}", e.number.episode)
        } else {
            crate::tf!("Серия {} · {}", e.number.episode, e.name)
        }
    };
    let prev = t.next(n, false);
    let next = t.next(n, true);
    if w::button_dim(ui, p, "‹", Kind::Soft, prev.is_some(), true)
        .on_hover_text(crate::t("Предыдущая серия"))
        .clicked()
        && let Some(v) = prev
    {
        n = v;
    }
    egui::ComboBox::from_id_salt(("episode", &t.id, n.season))
        .width(if compact { 100. } else { 225. })
        .truncate()
        .selected_text(if compact {
            crate::tf!("Серия {}", n.episode)
        } else {
            t.get(n)
                .map(label)
                .unwrap_or_else(|| crate::tf!("Серия {}", n.episode))
        })
        .show_combo(ui, |ui| {
            let season = n.season;
            for ep in t.episodes.iter().filter(|e| e.number.season == season) {
                let mut text = label(ep);
                if ep.connected() {
                    text.push_str("  ·  ");
                    text.push_str(if ep.position > 0. {
                        crate::t("продолжить")
                    } else {
                        crate::t("добавлена")
                    });
                }
                let text = fit_text(ui.painter(), &text, w::f(w::T_TEXT), 320., false);
                let row = ui
                    .fc_choice(ep.number == n, text)
                    .on_hover_text(label(ep));
                if row.clicked() {
                    n = ep.number;
                }
            }
        });
    if w::button_dim(ui, p, "›", Kind::Soft, next.is_some(), true)
        .on_hover_text(crate::t("Следующая серия"))
        .clicked()
        && let Some(v) = next
    {
        n = v;
    }
    (n != current).then_some(n)
}

pub(super) fn voice_picker(ui: &mut Ui, ed: &mut EditorUi) {
    if ed.voices.len() < 2 {
        return;
    }
    let mut idx = ed.e.audio_track.unwrap_or(0).min(ed.voices.len() - 1);
    let current = idx;
    let caption = ed.voices[current].label(current);
    egui::ComboBox::from_id_salt("cinema_voice")
        .width(ui.available_width().clamp(116., 210.))
        .truncate()
        .selected_text(&caption)
        .show_combo(ui, |ui| {
            for (i, v) in ed.voices.iter().enumerate() {
                let name = format!("{} · {}", i + 1, v.label(i));
                ui.fc_value(
                    &mut idx,
                    i,
                    fit_text(ui.painter(), &name, w::f(w::T_TEXT), 300., false),
                )
                .on_hover_text(name);
            }
        })
        .response
        .on_hover_text(crate::tf!(
            "Звук в плеере, распознавании речи и экспорте\n{caption}"
        ));
    if idx != current {
        ed.select_voice(idx);
    }
}
