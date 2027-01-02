use super::*;

/// A compact sample of the actual treatments. Captions are always outside the
/// sample, so the active theme's text contrast is preserved at every DPI.
fn styles(ui: &mut Ui, p: &Pal, style: &mut ChatStyle) {
    let labels = [
        ("Классика", ChatStyle::Classic),
        ("Облако", ChatStyle::Bubble),
        ("Крупно", ChatStyle::Big),
    ];
    let compact = ui.clip_rect().height() < 470.;
    let gap = 6.;
    let width = ((ui.available_width() - 2. * gap) / 3.).floor().max(42.);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        for (caption, mode) in labels {
            let name = crate::t(caption);
            let (r, resp) = ui
                .allocate_exact_size(vec2(width, if compact { 60. } else { 70. }), Sense::click());
            #[cfg(debug_assertions)]
            crate::selftest::usability::track(
                ui.ctx(),
                match mode {
                    ChatStyle::Classic => "ux-chat-classic",
                    ChatStyle::Bubble => "ux-chat-bubble",
                    ChatStyle::Big => "ux-chat-big",
                },
                r,
            );
            if resp.clicked() {
                *style = mode;
            }
            let active = *style == mode;
            resp.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::RadioButton, resp.enabled(), active, name)
            });
            let ink = if active {
                p.accent
            } else if resp.has_focus() || resp.hovered() {
                p.muted
            } else {
                p.border
            };
            let sample = Rect::from_min_max(r.min, r.max - vec2(0., 21.));
            let painter = ui.painter_at(sample);
            let c = sample.center();
            painter.rect_filled(sample, 8, Color32::from_rgb(44, 40, 67));
            let inner = sample.shrink(5.);
            let nick = Color32::from_rgb(191, 160, 255);
            let title = crate::t("Клип!");
            let line = if width >= 69. { title } else { "GG" };
            match mode {
                ChatStyle::Classic => {
                    // Match the single-line name + body used by Classic.
                    let inline = Rect::from_center_size(c, vec2(inner.width(), 23.));
                    painter.rect_filled(inline, 5, Color32::from_rgb(20, 21, 30));
                    let name = if inline.width() < 57. { "Al" } else { "Alex" };
                    let msg = if inline.width() < 70. { "GG" } else { title };
                    let author = painter.layout_no_wrap(name.into(), w::fb(10.), nick);
                    let body = painter.layout_no_wrap(msg.into(), w::f(10.), Color32::WHITE);
                    let left = c.x - (author.size().x + body.size().x + 3.) * 0.5;
                    painter.galley(
                        pos2(left + author.size().x + 3., c.y - body.size().y * 0.5),
                        body,
                        Color32::WHITE,
                    );
                    painter.galley(pos2(left, c.y - author.size().y * 0.5), author, nick);
                }
                ChatStyle::Bubble => {
                    let bubble =
                        Rect::from_center_size(c, vec2((inner.width() - 5.).min(60.), 34.));
                    painter.rect_filled(
                        bubble,
                        CornerRadius {
                            nw: 8,
                            ne: 8,
                            sw: 2,
                            se: 8,
                        },
                        Color32::from_rgb(250, 250, 255),
                    );
                    painter.text(
                        c - vec2(0., 7.),
                        Align2::CENTER_CENTER,
                        "Alex",
                        w::fb(10.),
                        Color32::from_rgb(100, 66, 171),
                    );
                    painter.text(
                        c + vec2(0., 6.),
                        Align2::CENTER_CENTER,
                        line,
                        w::fb(11.),
                        Color32::from_rgb(23, 25, 35),
                    );
                }
                ChatStyle::Big => {
                    painter.text(
                        c - vec2(0., 9.),
                        Align2::CENTER_CENTER,
                        "Alex",
                        w::fb(11.),
                        nick,
                    );
                    for d in [vec2(-1., 0.), vec2(1., 0.), vec2(0., -1.), vec2(0., 1.5)] {
                        painter.text(
                            c + vec2(0., 7.) + d,
                            Align2::CENTER_CENTER,
                            line,
                            w::fb(17.),
                            Color32::BLACK,
                        );
                    }
                    painter.text(
                        c + vec2(0., 7.),
                        Align2::CENTER_CENTER,
                        line,
                        w::fb(17.),
                        Color32::WHITE,
                    );
                }
            }
            painter.rect_stroke(
                sample,
                8,
                Stroke::new(if active { 2. } else { 1. }, ink),
                StrokeKind::Inside,
            );
            let color = if active { w::link_ink(p) } else { p.text };
            ui.painter_at(r).text(
                pos2(r.center().x, r.bottom() - 9.),
                Align2::CENTER_CENTER,
                name,
                w::fb(12.),
                color,
            );
            resp.on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(name);
        }
    });
}

impl EditorUi {
    pub(in crate::editor_ui) fn tool_chat(&mut self, ui: &mut Ui, p: &Pal) {
        if ui.clip_rect().height() < 470. {
            ui.spacing_mut().item_spacing.y = if self.chat.separate_source { 3. } else { 4. };
        }
        if !self.chat.separate_source {
            let height = if self.chat.mode == 1 { 225. } else { 252. };
            self.chat_source(ui, p, height);
            ui.add_space(4.);
        }
        let groups: Vec<_> = self
            .e
            .texts
            .iter()
            .enumerate()
            .filter(|(_, t)| t.chat.is_some())
            .map(|(i, _)| i)
            .collect();
        if self.chat_layer().is_none()
            && !self.chat.new_group
            && let Some(i) = self.nearest_chat_layer()
        {
            self.select_text(i);
        }
        if groups.len() > 1 || !groups.is_empty() && self.chat.new_group {
            let current = self.chat_layer();
            let label = |i: usize| {
                crate::tf!(
                    "Группа {} · {}",
                    groups.iter().position(|&n| n == i).unwrap_or(0) + 1,
                    t_fmt(self.e.a + self.e.texts[i].at)
                )
            };
            let mut selected = current;
            egui::ComboBox::from_id_salt("chat_group")
                .selected_text(current.map_or_else(|| crate::t("Новая группа").to_owned(), label))
                .width(ui.available_width())
                .truncate()
                .show_combo(ui, |ui| {
                    for &i in &groups {
                        ui.fc_value(&mut selected, Some(i), label(i));
                    }
                });
            if selected != current
                && let Some(i) = selected
            {
                self.chat.new_group = false;
                self.select_text(i);
                self.jump_overlay(Layer::Text(i), false);
            }
        }
        let layer = self.chat_layer();
        let size = layer
            .map(|i| self.e.texts[i].size)
            .unwrap_or(self.chat.font_size);
        let mut size = if size > 0. { size } else { 56. };
        let group = layer
            .and_then(|i| self.e.texts.get(i)?.chat.as_ref())
            .unwrap_or(&self.chat.settings);
        let count = group.entries.len();
        let (mut style, mut limit, mut seconds, mut sequence) = (
            group.style,
            group.limit.clamp(1, 4) - 1,
            group.seconds,
            group.sequence,
        );

        ui.horizontal(|ui| {
            let title = if count == 0 {
                crate::t("Сообщения в кадре").to_owned()
            } else {
                crate::tf!("Выбрано · {}", count)
            };
            w::title(ui, p, title, w::T_TEXT);
            if count != 0 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if w::setup_link(ui, p, "Новая группа")
                        .on_hover_text(crate::t("Добавить сообщения на отдельную дорожку"))
                        .clicked()
                    {
                        self.e.layer = None;
                        self.chat.new_group = true;
                        self.chat.finish_edit();
                    }
                });
            }
        });
        if layer != self.chat_layer() {
            return;
        }
        if let Some(i) = layer {
            let before = count;
            self.selected_rows(ui, p, i);
            if self.chat_layer() != Some(i)
                || self.e.texts[i]
                    .chat
                    .as_ref()
                    .is_none_or(|g| g.entries.len() != before)
            {
                return;
            }
        } else {
            let hint = if self.chat.mode == 1 {
                crate::t("Введи ник и текст. Выбери кадр на шкале и нажми «Добавить в кадр».")
            } else {
                crate::t("Отметь нужные сообщения. Нажми на время, чтобы перейти к кадру.")
            };
            w::label(ui, p, hint, w::T_HINT, true);
        }
        ui.add_space(2.);
        styles(ui, p, &mut style);
        let label = if ui.available_width() >= 265. {
            84.
        } else {
            69.
        };
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Размер", label, true);
            tools::fit_value_slider(ui, 0.);
            w::number(
                ui,
                egui::Slider::new(&mut size, 28.0..=96.0).max_decimals(0),
            );
        });
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Показ", label, true);
            tools::fit_value_slider(ui, 0.);
            w::number(
                ui,
                egui::Slider::new(&mut seconds, 0.5..=15.)
                    .step_by(0.5)
                    .max_decimals(1)
                    .suffix(crate::t(" с")),
            )
            .on_hover_text(crate::t(
                "Сколько времени остаётся в кадре каждое сообщение",
            ));
        });
        if count > 1 {
            ui.horizontal(|ui| {
                w::form_label(ui, p, "На экране", label, true);
                w::seg_padded(ui, p, "chat_maximum", &["1", "2", "3", "4"], &mut limit, 9.);
            });
            let mut order = usize::from(sequence);
            if w::seg_fit(
                ui,
                p,
                "chat_order",
                &["По времени", "Каждые 1,5 с"],
                &mut order,
            ) {
                sequence = order == 1;
            }
        }
        let changed = if let Some(i) = layer {
            let t = &mut self.e.texts[i];
            t.size = size;
            let Some(g) = t.chat.as_mut() else { return };
            let duration_changed = g.seconds != seconds || g.sequence != sequence;
            g.style = style;
            g.limit = limit + 1;
            g.seconds = seconds;
            g.sequence = sequence;
            duration_changed
        } else {
            false
        };
        self.chat.settings = ChatGroup {
            style,
            limit: limit + 1,
            seconds,
            sequence,
            ..Default::default()
        };
        self.chat.font_size = size;
        if let Some(i) = layer {
            if changed {
                self.update_chat_layer(i);
            }
            let mut time = self.e.texts[i].at + self.e.a;
            let mut reposition = false;
            ui.horizontal(|ui| {
                w::form_label(ui, p, "Начало", label, true);
                let wide = (ui.available_width()
                    - w::button_width(ui, "Здесь")
                    - ui.spacing().item_spacing.x)
                    .clamp(72., 128.);
                let drag = ui.add_sized(
                    vec2(wide, w::CTL_H),
                    w::time_field(&mut time, 2).speed(0.01),
                );
                reposition = drag.changed();
                let compact = ui.available_width() < w::button_width(ui, "Здесь");
                if w::button_compact(ui, p, "Здесь", Kind::Soft, compact)
                    .on_hover_text(crate::t("Начать с текущего кадра"))
                    .clicked()
                {
                    time = self.player.now_pos();
                    reposition = true;
                }
            });
            if reposition && time.is_finite() {
                self.e.texts[i].at =
                    (time - self.e.a).clamp(0., (self.e.span() - 1. / 30.).max(0.));
                self.update_chat_layer(i);
                self.jump_overlay(Layer::Text(i), false);
            }
            self.chat_hint(ui, p, i);
        }
    }

    fn chat_hint(&mut self, ui: &mut Ui, p: &Pal, index: usize) {
        let t = &self.e.texts[index];
        let Some(g) = &t.chat else {
            return;
        };
        let now = self.player.now_pos() - self.e.a;
        let span = self.e.span();
        let (timeline, encoded, mut out) = self.e.chat_schedule(g, t.at);
        let mut nearest = None;
        let mut hidden = false;
        for i in 0..g.entries.len().min(MAX_LINES) {
            let at = g.at(t.at, i);
            if at >= span {
                out = true;
                continue;
            }
            let start = at.max(0.);
            let seek = self.e.cut_at(start).unwrap_or(start);
            if encoded & (1 << i) == 0 {
                hidden = true;
                continue;
            }
            if nearest.is_none_or(|n: f64| (n - now).abs() > (seek - now).abs()) {
                nearest = Some(seek);
            }
        }
        if out {
            w::label(
                ui,
                p,
                crate::t("Не все сообщения помещаются до конца клипа. Передвинь группу раньше."),
                w::T_HINT,
                true,
            );
        } else if hidden {
            let hint = if g.sequence || !self.e.cuts().is_empty() {
                "Часть сообщений не видна. Проверь время и вырезанные фрагменты."
            } else {
                "Часть сообщений перекрывается. Выбери «По очереди», чтобы разнести их по времени."
            };
            w::label(ui, p, crate::t(hint), w::T_HINT, true);
        }
        if timeline.mask(self.e.mapped_time(now)).unwrap_or_default() & encoded == 0 {
            if let Some(at) = nearest {
                let jump = crate::tf!("К сообщениям · {}", t_fmt(self.e.a + at));
                let button = w::setup_link(ui, p, &jump);
                #[cfg(debug_assertions)]
                crate::selftest::usability::track(ui.ctx(), "ux-chat-return", button.rect);
                if button.clicked() {
                    self.show_chat_at(self.e.a + at);
                }
            }
        } else if !out && !hidden {
            w::label(ui, p, crate::t("Перетащи группу на видео"), w::T_HINT, true);
        }
    }

    fn selected_rows(&mut self, ui: &mut Ui, p: &Pal, index: usize) {
        let t = &self.e.texts[index];
        let Some(g) = &t.chat else {
            return;
        };
        let rows = match ui.clip_rect().height() {
            h if h < 408. || (!self.chat.separate_source && h < 450.) => 2,
            h if h < 515. => 3,
            _ => 4,
        };
        let height = 34. * rows as f32 - 3.;
        let focus = self.chat.focus_row.take().filter(|(i, _)| *i == index);
        let mut jump = None;
        let mut remove = None;
        let mut edit = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 3.;
            ui.spacing_mut().scroll.floating = false;
            let list = egui::ScrollArea::vertical()
                .animated(false)
                .id_salt(("picked_chat", index, rows))
                .auto_shrink([false, true])
                .min_scrolled_height(31.)
                .max_height(height);
            list.show(ui, |ui| {
                for (j, entry) in g.entries.iter().take(MAX_LINES).enumerate() {
                    let line = &entry.line;
                    let at = self.e.a + g.at(t.at, j);
                    let (r, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 31.), Sense::hover());
                    if focus.is_some_and(|(_, item)| item == j) {
                        ui.scroll_to_rect(r, Some(egui::Align::Max));
                    }
                    let del = Rect::from_min_size(r.right_top() - vec2(28., 0.), vec2(28., 31.));
                    let pen = del.translate(vec2(-28., 0.));
                    let main = Rect::from_min_max(
                        r.min,
                        if line.manual {
                            pen.left_bottom()
                        } else {
                            del.left_bottom()
                        },
                    );
                    let resp = ui
                        .interact(
                            main,
                            ui.scope_id().with(("selected_line", j)),
                            Sense::click(),
                        )
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    let fill = if resp.hovered() || resp.has_focus() {
                        p.soft_hover
                    } else {
                        p.soft
                    };
                    ui.painter().rect_filled(r, 7, fill);
                    let time = t_fmt(at);
                    let galley = ui
                        .painter()
                        .layout_no_wrap(time.clone(), w::f(11.5), p.muted);
                    let left = main.left() + 8.;
                    let x = left + galley.size().x + 7.;
                    ui.painter().galley(
                        pos2(left, main.center().y - galley.size().y * 0.5),
                        galley,
                        p.muted,
                    );
                    source::draw_line(
                        ui,
                        p,
                        Rect::from_min_max(pos2(x, main.top()), main.max),
                        line,
                        fill,
                    );
                    let text = format!("{time} · {}  {}", line.author, line.text);
                    resp.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::Button, resp.enabled(), &text)
                    });
                    if resp.on_hover_text(text).clicked() {
                        jump = Some(at);
                    }
                    if line.manual && action(ui, p, pen, j, "Изменить сообщение", '\u{e3b4}')
                    {
                        edit = Some((j, line.clone()));
                        jump = Some(at);
                    }
                    if action(ui, p, del, j, "Убрать из кадра", '\u{e4f6}') {
                        remove = Some(j);
                    }
                }
            });
        });
        if let Some((j, line)) = edit {
            self.chat.begin_edit(index, j, line);
        }
        if let Some(at) = jump {
            self.show_chat_at(at);
        }
        if let Some(j) = remove {
            self.remove_chat_line(j);
        }
    }
}

fn action(ui: &mut Ui, p: &Pal, r: Rect, index: usize, name: &str, glyph: char) -> bool {
    let response = ui
        .interact(r, ui.scope_id().with((name, index)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    #[cfg(debug_assertions)]
    if index == 3 {
        let key = if name == "Изменить сообщение" {
            "ux-chat-pencil"
        } else {
            "ux-chat-remove"
        };
        crate::selftest::usability::track(ui.ctx(), key, r);
    }
    let hint = crate::t(name);
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), hint));
    let active = response.hovered() || response.has_focus();
    if active {
        ui.painter().rect_filled(r.shrink(2.), 6, p.soft_hover);
    }
    w::icon(
        ui,
        r.center(),
        glyph,
        15.,
        if active { p.text } else { p.muted },
    );
    response.on_hover_text(hint).clicked()
}
