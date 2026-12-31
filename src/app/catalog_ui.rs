//! Shared controls for the clip library and the recording browser.
use super::*;

const DISPLAY: [&str; 2] = ["Карточки", "Список"];

fn layout_toggle(ui: &mut Ui, p: &Pal, id: usize, rows: &mut bool, compact: bool) {
    if compact {
        let name = DISPLAY[usize::from(!*rows)];
        if w::button_compact(ui, p, name, Kind::Soft, true)
            .on_hover_text(if *rows {
                crate::t("Показать карточки")
            } else {
                crate::t("Показать список")
            })
            .clicked()
        {
            *rows = !*rows;
        }
    } else {
        let mut mode = usize::from(*rows);
        if w::seg(ui, p, ("display", id), &DISPLAY, &mut mode) {
            *rows = mode == 1;
        }
    }
}

// Only take an explicit paste into the library. Text edits, popups and modal
// dialogs retain both their focus and their original input. Never touch the
// clipboard on hover, and never fetch anything until the user confirms.
use super::link_input::source_url;

fn pasted_url<T>(ui: &Ui, parse: impl Fn(&str) -> Option<T>) -> Option<(String, T)> {
    let ctx = ui.ctx();
    if !ui.is_enabled()
        || ctx.egui_wants_keyboard_input()
        || egui::Popup::is_any_open(ctx)
        || ctx.memory(|m| m.top_modal_layer().is_some())
    {
        return None;
    }
    ctx.input_mut(|input| {
        let (index, link, key) = input.events.iter().enumerate().find_map(|(i, event)| {
            if let egui::Event::Paste(text) = event
                && source_url(text)
            {
                let text = text.trim();
                Some((i, text.to_owned(), parse(text)?))
            } else {
                None
            }
        })?;
        input.events.remove(index);
        Some((link, key))
    })
}

// A stable text field keeps its caret when clearing becomes available, when
// the number of clips changes, and when the window crosses a breakpoint.
/// The transparent lead reserves the exact original hint width. The magnifier
/// never takes space from typed text, changes focus or intercepts the pointer.
pub(super) fn search_field(
    ui: &mut Ui, p: &Pal, text: &mut String, hint: &str, width: f32, id: Option<Id>,
) -> egui::Response {
    let style = egui::TextFormat { font_id: w::f(w::T_TEXT), color: p.muted, ..Default::default() };
    let mut label = egui::text::LayoutJob::default();
    label.append("\u{e30c}", 0., egui::TextFormat { color: Color32::TRANSPARENT, ..style.clone() });
    label.append(hint, 0., style);
    let input = egui::TextEdit::singleline(text)
        .hint_text(label)
        .desired_width(width.max(40.))
        .font(w::f(w::T_TEXT));
    let input = if let Some(id) = id { input.id(id) } else { input };
    let response = w::singleline_field(ui, p, true, input);
    if text.is_empty() {
        let advance = ui.painter().layout_no_wrap("\u{e30c}".into(), w::f(w::T_TEXT), p.muted).size().x;
        w::icon_hover_for(ui, response.rect.left_center() + vec2(10. + advance * 0.5, 0.),
            '\u{e30c}', w::T_TEXT, p.muted, response.id, response.hovered() || response.has_focus());
    }
    response
}

fn search(ui: &mut Ui, p: &Pal, mode: usize, text: &mut String) {
    let gap = ui.spacing().item_spacing.x;
    // Keep the search and its clear button inside the same width, including
    // the frame when the first character is entered.
    let clear = !text.is_empty();
    let reserve = if clear {
        gap + w::button_width(ui, "✕")
    } else {
        0.
    };
    let width = (ui.available_width() - reserve).min(305.);
    let hint = if width < 196. {
        crate::t("  Поиск")
    } else if mode == VIDEO_LIST {
        crate::t("  Название клипа")
    } else {
        crate::t("  Стример или название")
    };
    let response = search_field(ui, p, text, hint, width, Some(Id::unique(("library_search", mode))));
    if clear && w::clear_button(ui, p, "Очистить поиск").clicked() {
        text.clear();
        response.request_focus();
    }
}

fn category_labels(counts: &[usize; 4]) -> [String; 4] {
    std::array::from_fn(|i| format!("{}  {}", crate::t(KINDS[i]), counts[i]))
}

fn category_widths(ui: &Ui, p: &Pal, labels: &[String; 4], font: &egui::FontId, padding: f32) -> [f32; 4] {
    labels.each_ref().map(|name| {
        ui.painter().layout_no_wrap(name.clone(), font.clone(), p.text).size().x.ceil() + padding
    })
}

fn category_tabs(ui: &mut Ui, p: &Pal, mode: usize, counts: &[usize; 4], current: &mut usize, room: f32) {
    let full = category_labels(counts);
    let id = ui.make_persistent_id(("library_category", mode));
    if p.glass {
        let names = full.each_ref().map(String::as_str);
        if room >= w::seg_width(ui, &names) {
            w::seg_stationary(ui, p, id, &names, current, 12.);
            return;
        }
    }
    // Preserve all three stages and All. Only drop secondary counts when
    // even a separate row cannot fit them. The draft count goes last.
    let mut font = w::fb(w::T_TEXT);
    let mut labels = full.clone();
    let mut widths = category_widths(ui, p, &labels, &font, 20.);
    for pass in 0..4 {
        if widths.iter().sum::<f32>() <= room { break; }
        if pass == 1 || pass == 2 {
            for i in 0..4 {
                if i != DRAFT || pass == 2 { labels[i] = crate::t(KINDS[i]).to_owned(); }
            }
        }
        if pass == 3 { font = w::fb(w::T_HINT); }
        widths = category_widths(ui, p, &labels, &font, if pass == 3 { 7. } else { 12. });
    }
    // Let the first label and its underline start on the same axis as
    // the heading and first cover. Keep the hit areas contiguous.
    let first_width = ui.painter().layout_no_wrap(labels[0].clone(), font.clone(), p.text).size().x.ceil();
    let margin = ((widths[0] - first_width) / 2.).max(0.);
    widths[0] -= margin;
    let total: f32 = widths.iter().sum();
    let (area, _) = ui.allocate_exact_size(vec2(total, w::CTL_H), Sense::hover());
    let mut x = area.left();
    let mut marker = area;
    for (i, &width) in widths.iter().enumerate() {
        let slot = Rect::from_min_size(pos2(x, area.top()), vec2(width, area.height()));
        let resp = ui
            .interact(slot, id.with(i), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        if resp.clicked() {
            *current = i;
        }
        let on = i == *current;
        let label_rect = Rect::from_min_max(pos2(slot.left() + if i == 0 { 0. } else { margin }, slot.top()),
            pos2(slot.right() - margin, slot.bottom()));
        if on { marker = label_rect; }
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::RadioButton, resp.enabled(), on, full[i].as_str())
        });
        let hover = w::glide(ui, resp.id.with("ink"), f32::from(on || resp.hovered()), 0.11);
        let ink = w::lerp(p.muted, p.text, hover);
        ui.painter().text(
            label_rect.center() - vec2(0., 1.),
            Align2::CENTER_CENTER,
            &labels[i],
            font.clone(),
            ink,
        );
        if resp.has_focus() && !resp.hovered() {
            ui.painter()
                .rect_stroke(slot.shrink(1.), 7, Stroke::new(1.5, p.text), StrokeKind::Inside);
        }
        if labels[i] != full[i] { resp.on_hover_text(&full[i]); }
        x += width;
    }
    let left = w::glide(ui, id.with("x"), marker.left() - area.left(), 0.15);
    let width = w::glide(ui, id.with("width"), marker.width(), 0.15);
    let bar = Rect::from_min_size(area.left_bottom() + vec2(left, -2.5), vec2(width, 2.5));
    let ink = w::accent_glyph_ink(p, p.text, p.card, false);
    ui.painter().rect_filled(bar, 2, ink);
}

impl App {
    #[cfg(debug_assertions)]
    pub(crate) fn test_library_state(&self) -> String {
        format!(
            "selected={} clip_link={} recordings={} recording_link={}",
            self.lists[0].sel.len(),
            self.clip_target.is_some(),
            self.vods.len(),
            video::vod_id(&self.vod_url).is_some()
        )
    }

    #[cfg(debug_assertions)]
    pub(crate) fn test_library_filter(&mut self, rows: bool, search: &str) {
        let list = &mut self.lists[0];
        list.rows = rows;
        list.search = search.into();
        list.sel.clear();
        list.anchor = None;
    }

    pub(super) fn clip_paste(&mut self, ui: &Ui) {
        if let Some((link, key)) = pasted_url(ui, link_input::target) {
            self.clip_link = link;
            self.clip_target = Some(key);
            self.focus_clip_link = true;
        }
    }

    pub(super) fn library_header(&mut self, ui: &mut Ui, p: &Pal, mode: usize, gallery: bool) -> bool {
        let paused = self.lists[mode].paused_review.as_ref().map(|r| (r.position(), r.finished()));
        let can_review = paused.is_some() || self.lists[mode].can_review;
        let mut start = false;
        let mut reset = false;
        let mut review = |ui: &mut Ui| {
            if let Some(((at, total), complete)) = paused {
                let (label, tip) = if complete {
                    ("Итоги отбора", crate::t("Посмотреть итог и применить выбор.").to_owned())
                } else {
                    ("Продолжить отбор", crate::tf!("Вернуться к клипу {at} из {total}. Предыдущие решения сохранены."))
                };
                let resume = w::button(ui, p, label, Kind::Soft).on_hover_text(tip).clicked();
                let discard = w::button_compact(ui, p, "Сбросить отбор", Kind::Soft, true);
                egui::Popup::menu(&discard).align(egui::RectAlign::BOTTOM_END).show(|ui| {
                    ui.set_width(230.);
                    w::title(ui, p, crate::t("Сбросить отбор?"), w::T_HEAD);
                    w::wrap(ui, p, crate::t("Клипы и черновики останутся."), w::T_TEXT, false);
                    ui.horizontal_wrapped(|ui| {
                        if w::button(ui, p, "Отмена", Kind::Soft).clicked() {
                            ui.close();
                        }
                        if w::button(ui, p, "Сбросить", Kind::Danger).clicked() {
                            reset = true;
                            ui.close();
                        }
                    });
                });
                resume
            } else {
                w::button(ui, p, "Отбор", Kind::Soft)
                    .on_hover_text(crate::t("Посмотреть клипы по порядку и выбрать лучшие. Пропущенные останутся в библиотеке."))
                    .clicked()
            }
        };
        let library = mode == 0;
        let key = Id::unique("show_clip_import_url");
        let mut show_link =
            self.focus_clip_link || ui.ctx().data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
        if gallery {
            ui.horizontal(|ui| {
                w::title(
                    ui,
                    p,
                    if library {
                        crate::t("Мои клипы")
                    } else {
                        crate::t("Видеотека")
                    },
                    22.,
                );
                if can_review { start = review(ui); }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if library {
                        let gap = ui.spacing().item_spacing.x;
                        let link = if show_link { "Свернуть" } else { "По ссылке" };
                        let room = ui.available_width() - w::button_width(ui, link)
                            - w::button_width(ui, "Добавить клип") - 2. * gap;
                        let narrow = room < w::button_width(ui, "Ещё");
                        let import = if show_link { Kind::Soft } else { Kind::Accent };
                        if w::button_compact(ui, p, "Добавить клип", import, narrow)
                            .on_hover_text(crate::t("Импортировать одно или несколько видео с компьютера"))
                            .clicked()
                            && let Some(paths) = rfd::FileDialog::new()
                                .add_filter(crate::t("Видео"), crate::cinema::import::EXTENSIONS)
                                .pick_files()
                        {
                            self.import_clip_files(ui,paths);
                        }
                        if w::button(
                            ui,
                            p,
                            if show_link {
                                "Свернуть"
                            } else {
                                "По ссылке"
                            },
                            Kind::Soft,
                        )
                        .on_hover_text(if show_link {
                            crate::t("Скрыть поле ссылки")
                        } else {
                            crate::t("Вставить ссылку на видео, клип, запись или канал  ·  Ctrl+V")
                        })
                        .clicked()
                        {
                            show_link = !show_link;
                            self.focus_clip_link = show_link;
                        }
                        let collect = self.cfg(|c| {
                            c.streamers
                                .iter()
                                .filter(|s| !crate::youtube_live::is(&s.login))
                                .count()
                        });
                        let viewer_clips = collect > 1
                            || (collect > 0 && streamers_use_overlay(ui.ctx().content_rect().width()));
                        let full = w::button_width(ui, "Метки чата") + if viewer_clips {
                            w::button_width(ui, "Клипы зрителей") + gap
                        } else { 0. };
                        if ui.available_width() < full {
                            let more = w::button(ui,p,"Ещё",Kind::Soft);
                            egui::Popup::menu(&more).align(egui::RectAlign::BOTTOM_END).show(|ui|{
                                ui.set_width(194.);
                                if viewer_clips && w::menu_icon_label(ui,p,false,"Клипы зрителей").clicked() {
                                    self.ask_ready(None);
                                    ui.close();
                                }
                                if w::menu_icon_label(ui,p,false,"Метки чата").clicked() {
                                    self.activity.open_marks(&self.eng);
                                    ui.close();
                                }
                            });
                            return;
                        }
                        if viewer_clips {
                            if w::button(ui, p, "Клипы зрителей", Kind::Soft)
                                .on_hover_text(crate::t("Выбрать каналы и период, за который скачать клипы зрителей"))
                                .clicked()
                            {
                                self.ask_ready(None);
                            }
                        }
                        self.activity.marks_button(ui, p, &self.eng);
                    } else {
                        self.video.source.picker(ui);
                    }
                });
            });
        } else if can_review {
            ui.horizontal_wrapped(|ui| {
                start=review(ui);
                if !library {self.video.source.picker(ui);}
            });
        } else if !library {
            self.video.source.picker(ui);
        }
        if reset {
            self.lists[mode].paused_review = None;
            start = false;
            ui.ctx().request_repaint();
        }
        if library {
            self.recent_projects(ui, p);
            if show_link || !gallery {
                let ready = self.clip_target.is_some();
                ui.push_id("clip_import_panel", |ui| self.clip_link_field(ui, p, true));
                if ready && self.clip_link.is_empty() {
                    show_link = false;
                }
            }
            ui.ctx().data_mut(|d| d.insert_temp(key, show_link));
        }
        let counts = self.library_counts(mode);
        let gap = ui.spacing().item_spacing.x;
        let width = ui.available_width();
        let labels = category_labels(&counts);
        let narrow = category_widths(ui, p, &labels, &w::fb(w::T_TEXT), 12.).iter().sum::<f32>();
        let icon = w::CTL_H + 4.;
        let short_tools = icon + w::button_width(ui, "ИИ") + 2. * gap;
        let best = w::button_width(ui, "По оценке");
        let review = w::button_width(ui, "Оценить с ИИ");
        let tools = best + review + 2. * gap;
        // A shorter search hint and tighter stage tabs can keep real action
        // names on screen, even with a channel panel beside the library.
        let minimum = narrow + 118. + 2. * gap;
        let compact_view = width < minimum + tools + w::seg_width(ui, &DISPLAY);
        let split = width < minimum + if gallery { icon + short_tools } else { 0. };
        let budget = width - icon - if split { 118. + gap } else { minimum };
        let short_review = budget < tools;
        let short_best = budget < short_tools + best - icon;
        let tool_width = if !short_review { tools } else if !short_best {
            short_tools + best - icon
        } else { short_tools };
        if split {
            ui.horizontal(|ui| category_tabs(ui, p, mode, &counts, &mut self.lists[mode].kind, width));
        }
        ui.horizontal(|ui| {
            let right = if gallery {
                let display = if compact_view { icon } else { w::seg_width(ui, &DISPLAY) };
                let right = ui.available_rect_before_wrap().right();
                let mut row = ui.new_child(
                    egui::UiBuilder::new()
                        .id_salt(("catalog_tools", mode))
                        .max_rect(Rect::from_min_size(
                            pos2(right - display - tool_width, ui.cursor().top()),
                            vec2(display + tool_width, w::CTL_H),
                        ))
                        .layout(egui::Layout::right_to_left(egui::Align::Center)),
                );
                layout_toggle(&mut row, p, mode, &mut self.lists[mode].rows, compact_view);
                self.review_menu(&mut row, p, mode, short_review);
                self.score_order(&mut row, p, mode, short_best);
                row.min_rect().left() - gap
            } else {
                ui.available_rect_before_wrap().right()
            };
            let width = right - ui.cursor().left();
            ui.allocate_ui_with_layout(
                vec2(width, w::CTL_H),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    if !split {
                        category_tabs(ui, p, mode, &counts, &mut self.lists[mode].kind, width - 118. - gap);
                    }
                    search(ui, p, mode, &mut self.lists[mode].search);
                },
            );
        });
        ui.add_space(w::GAP_XS);
        start
    }
}

#[derive(Clone, Copy)]
pub(super) enum Empty {
    Clips,
    Recording,
    Search,
    Draft,
    Ready,
    Loading,
    Unavailable,
    History,
}

// Original vector artwork lives at the app's logical scale. No textures or
// idle repaint loop. The cut in the waveform lines up with the scissors.
fn illustration(ui: &Ui, p: &Pal, area: Rect, kind: Empty) {
    let c = area.center();
    if matches!(kind, Empty::Loading) && w::motion(ui) {
        egui::Spinner::new().size(28.).color(p.muted).paint_at(
            ui,
            area.shrink2(vec2((area.width() - 28.) * 0.5, (area.height() - 28.) * 0.5)),
        );
        return;
    }
    let paint = ui.painter_at(area);
    let wave = matches!(kind, Empty::Recording | Empty::Clips);
    if !wave {
        let icon = match kind {
            Empty::Search => '\u{e30c}',
            Empty::Draft => '\u{e3b4}',
            Empty::Ready => '\u{e182}',
            Empty::Unavailable => '\u{e094}',
            Empty::History => '\u{e19a}',
            _ => '\u{e792}',
        };
        w::icon(ui, c, icon, 40., p.muted);
        return;
    }
    // This illustration has no hit target. Only react inside its visible area.
    let ink_area = Rect::from_center_size(c, if p.glass { vec2(72., 58.) } else { vec2(112., 72.) });
    let hovered = ui.rect_contains_pointer(ink_area) && !ui.ctx().egui_is_using_pointer();
    let t = w::symbol_phase(ui, ui.scope_id().with(("empty-library", kind as u8)), hovered);
    let pulse = 4. * t * (1. - t);
    if p.glass {
        // A little film frame and a timeline, both on the same baseline
        // as the recording browser's empty state.
        let frame = Rect::from_center_size(c - vec2(0., 4.), vec2(72., 44.));
        paint.rect_filled(frame, 7, cards::neutral(p, 0.095));
        let center = frame.center();
        if matches!(kind, Empty::Recording) {
            for (i, h) in [5., 10., 17., 8., 21., 13., 7.].into_iter().enumerate() {
                let at = center + vec2(5. * (i as f32 - 3.), 0.);
                let rise = (1. - (t * 10. - i as f32 - 2.).abs() * 0.5).max(0.);
                paint.rect_filled(Rect::from_center_size(at, vec2(2.5, h + 8. * rise)), 1, p.text);
            }
        } else {
            let center = center + vec2(5. * pulse, 0.);
            paint.add(egui::Shape::convex_polygon(
                vec![center + vec2(-5., -9.), center + vec2(10., 0.), center + vec2(-5., 9.)],
                p.text, Stroke::NONE,
            ));
        }
        let rail = frame.left_bottom() + vec2(0., 7.);
        paint.rect_filled(Rect::from_min_size(rail, vec2(frame.width(), 2.)), 1, cards::neutral(p, 0.19));
        paint.rect_filled(Rect::from_min_size(rail, vec2(29., 2.)), 1, p.text);
        return;
    }
    let ink = w::accent_glyph_ink(p, p.text, p.card, false);
    let sc = if matches!(kind, Empty::Recording) { 0. } else { 1. };
    let dy = 6. * sc;
    let a = c - vec2(0., dy);
    // Ten bars on each side of the cut, with matching distances and fade.
    let heights: [f32; 20] = [
        2., 4., 7., 4., 11., 18., 9., 5., 8., 13., 7., 4., 10., 19., 13., 8., 5., 8., 4., 2.,
    ];
    for (i, half) in heights.iter().copied().enumerate() {
        let x = i as f32 - 9.5;
        let at = a + vec2(x * 5. + x.signum() * 3.5, 0.);
        let col = if i < 10 { ink } else { p.muted };
        let opacity = 0.9 - 0.65 * (x.abs() / 9.5).powf(1.7);
        paint.rect_filled(
            Rect::from_center_size(at, vec2(3.2, 2. * half)),
            2,
            col.gamma_multiply(opacity),
        );
    }
    let scan = if sc == 0. { 25. * pulse * pulse } else { 0. };
    let blade = a + vec2(scan, -21.);
    if sc > 0. {
        for j in 0..6 {
            let from = blade + vec2(0., j as f32 * 6.);
            paint.line_segment([from, from + vec2(0., 2.)], Stroke::new(1.4, p.muted));
        }
        let pivot = a + vec2(0., 24.);
        for side in [-1., 1.] {
            let turn = egui::emath::Rot2::from_angle(side * 0.26 * pulse * pulse);
            let handle = pivot + turn * vec2(side * 7., 8.);
            paint.circle_stroke(handle, 4.2, Stroke::new(2., ink));
            paint.line_segment(
                [pivot + turn * vec2(side * 4.5, 5.), pivot - turn * vec2(side * 8., 9.)],
                Stroke::new(2., ink),
            );
        }
    } else {
        paint.line_segment(
            [blade + vec2(0., 1.), blade + vec2(0., 42.)],
            Stroke::new(1.5, ink),
        );
        paint.circle_filled(blade, 3.2, ink);
        let bottom = a + vec2(0., 27.);
        paint.line_segment(
            [bottom - vec2(56., 0.), bottom + vec2(56., 0.)],
            Stroke::new(1.5, p.idle.gamma_multiply(0.35)),
        );
        let head = bottom + vec2(scan, 0.);
        paint.line_segment([bottom - vec2(56., 0.), head], Stroke::new(1.6, ink));
        paint.circle_filled(head, 3., ink);
    }
}

pub(super) fn blank(
    ui: &mut Ui, p: &Pal, kind: Empty, title: &str, description: &str,
    actions_height: f32, actions: impl FnOnce(&mut Ui),
) {
    let area = ui.available_rect_before_wrap();
    let width = (area.width() - 12.).clamp(1., 550.);
    // Measure both translated lines with the same width as the panel. Keep
    // the whole group centred when a hint wraps or a secondary action appears.
    let line_height = |s: &str, font| ui.painter().layout(s.into(), font, p.text, width).size().y;
    let mut height = line_height(title, w::fb(w::T_TITLE));
    if actions_height > 0. {
        height += 14. + actions_height;
    }
    let hint = if description.is_empty() { 0. } else { 6. + line_height(description, w::f(w::T_TEXT)) };
    let detail = hint > 0. && height + hint <= area.height();
    if detail {
        height += hint;
    }
    let art = match kind {
        Empty::Clips | Empty::Recording => 68.,
        Empty::Loading => 32.,
        _ => 40.,
    };
    let show_art = height + art + 24. <= area.height();
    if show_art {
        height += art + 12.;
    }
    let top = area.top() + ((area.height() - height) * 0.5).max(0.);
    let bounds = Rect::from_min_size(
        pos2(area.center().x - width / 2., top),
        vec2(width, area.bottom() - top),
    );
    let mut panel = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(bounds)
            .layout(egui::Layout::top_down(egui::Align::Center)),
    );
    panel.set_clip_rect(area.intersect(ui.clip_rect()));
    panel.spacing_mut().item_spacing.y = 6.;
    if show_art {
        let (r, _) = panel.allocate_exact_size(vec2(width.min(164.), art), Sense::hover());
        illustration(&panel, p, r, kind);
        panel.add_space(6.);
    }
    w::title(&mut panel, p, title, w::T_TITLE);
    if detail {
        panel.add(
            egui::Label::new(
                egui::RichText::new(description)
                    .font(w::f(w::T_TEXT))
                    .color(p.muted),
            )
            .wrap()
            .halign(egui::Align::Center),
        );
    }
    if actions_height > 0. {
        panel.add_space(w::GAP_S);
    }
    actions(&mut panel);
}

impl App {
    fn library_counts(&self, mode: usize) -> [usize; 4] {
        let mut counts = [0usize; 4];
        {
            let store = self.store.lock().unwrap();
            for c in library_clips(&store.clips, self.editor.recording_drafts())
                .filter(|c| self.in_library(c, mode))
            {
                counts[self.clip_kind(c)] += 1;
                counts[ALL] += 1;
            }
        }
        counts
    }

    pub(super) fn empty_library(&mut self, ui: &mut Ui, p: &Pal, mode: usize) {
        let kind = self.lists[mode].kind;
        if mode == 1 {
            blank(ui, p, Empty::Clips, crate::t("Клипов из эфира пока нет"), "", 0., |_| {});
        } else if !self.lists[mode].search.trim().is_empty() {
            blank(
                ui,
                p,
                Empty::Search,
                crate::t("Нет совпадений"),
                crate::t("Попробуй другое название или ник."),
                w::CTL_H,
                |ui| {
                    if w::button(ui, p, "Очистить поиск", Kind::Soft).clicked() {
                        self.lists[mode].search.clear();
                    }
                },
            );
        } else if kind != ALL && self.library_counts(mode)[ALL] > 0 {
            let (symbol, title, description) = match kind {
                DRAFT => (Empty::Draft, crate::t("Черновиков пока нет"), crate::t("Когда начнёшь монтаж, черновик сохранится здесь.")),
                EDITED => (Empty::Ready, crate::t("Готовых клипов пока нет"), crate::t("Нажми «Экспорт» в редакторе, чтобы сохранить результат.")),
                _ => (Empty::Clips, crate::t("Исходных клипов пока нет"), crate::t("Открой «Все», чтобы увидеть черновики и готовые клипы.")),
            };
            blank(ui, p, symbol, title, description, w::CTL_H, |ui| {
                if w::button(ui, p, "Показать все", Kind::Soft).clicked() {
                    self.lists[mode].kind = ALL;
                }
            });
        } else if matches!(kind, DRAFT | EDITED) {
            let (symbol, title, description) = if kind == DRAFT {
                (
                    Empty::Draft,
                    crate::t("Черновиков пока нет"),
                    crate::t("Когда начнёшь монтаж, черновик сохранится здесь."),
                )
            } else {
                (
                    Empty::Ready,
                    crate::t("Готовых клипов пока нет"),
                    crate::t("Нажми «Экспорт» в редакторе, чтобы добавить результат."),
                )
            };
            blank(ui, p, symbol, title, description, w::CTL_H, |ui| {
                if w::button(ui, p, "Исходные", Kind::Soft)
                    .on_hover_text(crate::t("Перейти к исходным клипам"))
                    .clicked()
                {
                    self.lists[mode].kind = ORIGINAL;
                }
            });
        } else if mode == VIDEO_LIST {
            blank(
                ui,
                p,
                Empty::Clips,
                crate::t("Клипов пока нет"),
                crate::t("Выбери другой источник или открой новое видео."),
                0.,
                |_| {},
            );
        } else {
            let title = if kind == ALL {
                crate::t("Клипов пока нет")
            } else {
                crate::t("Исходных клипов пока нет")
            };
            blank(
                ui,
                p,
                Empty::Clips,
                title,
                crate::t("Перетащи видео сюда или вставь ссылку на клип через Ctrl+V."),
                w::CTL_H,
                |ui| {
                    let source = w::button(ui, p, "Разобрать запись стрима", Kind::Soft)
                        .on_hover_text(crate::t("Найти моменты в прошедшем эфире Twitch или Kick"));
                    if p.festive {
                        w::winter::ledge(ui, ui.scope_id().with(("empty-library", mode)), source.rect, 10., 4.);
                    }
                    if source.clicked() {
                        self.go_tab(2, self.now());
                    }
                },
            );
        }
    }
}

impl App {
    fn channel_picker(&mut self, ui: &mut Ui, p: &Pal, logins: &[String], width: f32) {
        w::platform_icon(ui, &self.vod_login);
        let width = width.clamp(115., 196.);
        let name = crate::kick::show(&self.vod_login);
        let shown = fit_text(ui.painter(), &name, w::f(w::T_TEXT), width - 36., false);
        egui::ComboBox::from_id_salt("vodwho")
            .selected_text(shown)
            .width(width)
            .show_combo(ui, |ui| {
                for login in logins {
                    ui.fc_value(&mut self.vod_login, login.clone(), crate::kick::show(login));
                }
            })
            .response
            .on_hover_text(crate::tf!("Записи канала {name}"));
        let refresh = w::button_dim(ui, p, "Обновить", Kind::Soft, self.vod_job.is_none(), true)
            .on_hover_text(crate::t("Обновить список записей выбранного стримера"));
        if refresh.clicked() {
            self.load_vods();
        }
    }

    fn recordings_header(&mut self, ui: &mut Ui, p: &Pal, logins: &[String]) -> bool {
        let key = Id::unique("show_recording_import_url");
        let mut focus = false;
        let mut show = ui.ctx().data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
        if let Some((link, target)) = pasted_url(ui, link_input::target) {
            self.vod_url = link;
            self.vod_target = Some(target);
            focus = true;
            show = true;
        }
        let width = ui.available_width();
        let tools = w::button_width(ui, "Метки чата") + w::button_width(ui, "По ссылке");
        let title = ui
            .painter()
            .layout_no_wrap(crate::t("Записи эфиров").into(), w::fb(22.), p.text)
            .size()
            .x;
        // At the minimum Windows size a shorter name field leaves space for
        // the display icon. Keep the second row for the full-width search.
        let picker_width = (width - title - tools - 175.).min(196.);
        let inline = !logins.is_empty() && picker_width >= 128.;
        let room = width - title - tools - if inline { picker_width + 134. } else { 40. };
        let compact = room < w::seg_width(ui, &DISPLAY);
        ui.horizontal(|ui| {
            w::title(ui, p, crate::t("Записи эфиров"), 22.);
            if inline {
                ui.add_space(6.);
                self.channel_picker(ui, p, logins, picker_width);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !logins.is_empty() {
                    layout_toggle(ui, p, 3, &mut self.vod_rows, compact);
                }
                if w::button(
                    ui,
                    p,
                    if show {
                        "Свернуть"
                    } else {
                        "По ссылке"
                    },
                    Kind::Soft,
                )
                .on_hover_text(if show {
                    crate::t("Скрыть поле ссылки на запись")
                } else {
                    crate::t(link_input::LINK_HINT)
                })
                .clicked()
                {
                    show = !show;
                    focus = show;
                }
                self.activity.marks_button(ui, p, &self.eng);
            });
        });
        if !inline && !logins.is_empty() {
            ui.horizontal(|ui| self.channel_picker(ui, p, logins, 196.));
        }
        if show {
            let mut go = false;
            let label = self.vod_target.as_ref().map_or("Открыть", link_input::Target::label);
            let response = ui
                .push_id("vod_import_panel", |ui| {
                    let placeholder = link_input::link_placeholder(ui, label);
                    w::input_row(
                        ui,
                        p,
                        &mut self.vod_url,
                        placeholder,
                        |ui| {
                            go = ui.add_enabled_ui(self.vod_target.is_some(), |ui| {
                                w::button(ui, p, label, Kind::Accent)
                            }).inner
                                .clicked();
                        },
                    )
                })
                .inner;
            if focus {
                response.request_focus();
            }
            if response.changed() {
                self.vod_target = link_input::target(&self.vod_url).or_else(|| {
                    // This field also accepts the bare ID of a recording.
                    video::vod_id(&self.vod_url).map(link_input::Target::Recording)
                });
                ui.ctx().request_repaint();
            }
            if !self.vod_url.trim().is_empty() && self.vod_target.is_none() {
                ui.label(egui::RichText::new(crate::t("Не распознал ссылку. Проверь адрес видео, клипа, записи или канала."))
                    .font(w::f(w::T_HINT)).color(p.danger));
            }
            if go || (response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))) {
                match self.vod_target.clone() {
                    Some(target) => {
                        if self.submit_target(ui.ctx(), target, false) {
                            self.vod_url.clear();
                            self.vod_target = None;
                            show = false;
                        }
                    }
                    None => {
                        response.request_focus();
                    }
                }
            }
        }
        ui.ctx().data_mut(|d| d.insert_temp(key, show));
        ui.push_id("speech_index_search", |ui| {
            self.activity.bar(ui, p, &self.eng, &self.vods)
        });
        ui.add_space(w::GAP_XS);
        show
    }

    fn recordings_blank(&mut self, ui: &mut Ui, p: &Pal) {
        let activity = self.activity.download_title();
        let current = self.transfer.as_ref().filter(|_| self.busy).map(|(title,_)|title);
        if let Some(title) = current.or(activity.as_ref()) {
            if !self.activity.open {
                blank(ui, p, Empty::Loading, title,
                    crate::t("Можно перейти в другую вкладку. Загрузка продолжится."), 0., |_| {});
            }
            return;
        }
        let (kind, title, description) = if self.vod_login.is_empty() {
            (
                Empty::Recording,
                crate::t("Выбери запись эфира"),
                crate::t("Добавь стримера или вставь ссылку на запись Twitch или Kick через Ctrl+V."),
            )
        } else if self.vod_job.is_some() {
            (Empty::Loading, crate::t("Загружаю записи…"), "")
        } else if self.vods_failed {
            (
                Empty::Unavailable,
                crate::t("Не удалось загрузить записи"),
                crate::t("Проверь подключение или выбери другой канал."),
            )
        } else {
            (
                Empty::Recording,
                crate::t("У канала нет доступных записей"),
                crate::t("Выбери другого стримера или вставь ссылку на запись через Ctrl+V."),
            )
        };
        let ready = self.vod_job.is_none();
        let button = ready && (self.vod_login.is_empty() || self.vods_failed);
        let link = ready && !cfg!(fc_creator);
        let mut actions_height = if button { w::CTL_H } else { 0. };
        if link {
            let text = crate::t("Найти запись на YouTube");
            actions_height += ui.painter().layout_no_wrap(text.into(), w::f(w::T_TEXT), p.text).size().y
                + if button { 6. } else { 0. };
        }
        blank(ui, p, kind, title, description, actions_height, |ui| {
            if self.vod_job.is_some() {
                return;
            }
            if self.vod_login.is_empty() {
                let add_streamer = w::button(ui, p, "Добавить стримера", Kind::Soft)
                    .on_hover_text(crate::t("Ввести ник или ссылку на канал"));
                if p.festive {
                    w::winter::ledge(ui, ui.scope_id().with("empty-recordings"), add_streamer.rect, 10., 4.);
                }
                if add_streamer.clicked() {
                    self.desk.focus = true;
                    if streamers_use_overlay(ui.ctx().content_rect().width()) {
                        self.compact_streamers_open = true;
                    }
                    ui.ctx().request_repaint();
                }
            } else if self.vods_failed && w::button(ui, p, "Повторить", Kind::Soft).clicked() {
                self.load_vods();
            }
            if link
                && ui
                    .link(crate::t("Найти запись на YouTube"))
                    .on_hover_text(crate::t("Открыть поиск по названию во вкладке «Видео»"))
                    .clicked()
            {
                self.go_tab(VIDEO_TAB, self.now());
            }
        });
    }

    pub(super) fn tab_vods(&mut self, ui: &mut Ui, p: &Pal) {
        let logins = self.cfg(|c| {
            c.streamers
                .iter()
                .filter(|s| !crate::youtube_live::is(&s.login))
                .map(|s| s.login.clone())
                .collect::<Vec<_>>()
        });
        if !logins.contains(&self.vod_login) {
            self.vod_login = logins.first().cloned().unwrap_or_default();
            if self.vod_login.is_empty() {
                self.vods_for.clear();
                self.vod_job = None;
                self.vods_failed = false;
                self.vods.clear();
                self.vod_sel = None;
                self.vod_covers = Default::default();
            }
        }
        let entering_link = self.recordings_header(ui, p, &logins);
        if !self.vod_login.is_empty() && self.vods_for != self.vod_login {
            self.load_vods();
        }
        if self.vods.is_empty() {
            self.recordings_blank(ui, p);
            return;
        }
        let reserved = if self.vod_sel.is_some() {
            w::CTL_H + w::GAP_S
        } else {
            0.
        };
        let height = ui.available_height() - reserved;
        let activated = if !self.vod_rows {
            self.recordings_grid(ui, p, height)
        } else {
            let rows = self
                .vods
                .iter()
                .map(|v| {
                    vec![
                        date_label(&v.date),
                        recording_title(&v.title).to_owned(),
                        v.game.clone(),
                        fmt_len(v.length as f64),
                    ]
                })
                .collect::<Vec<_>>();
            let ids = self.vods.iter().map(|v| v.id.clone()).collect::<Vec<_>>();
            // Leave room for the title and duration on a narrow panel. The
            // game column can already reveal its full text on hover.
            let game = (ui.available_width() - 355.).clamp(72., 170.);
            let cols = [(crate::t("Дата"), 100.), (crate::t("Название"), 0.), (crate::t("Игра"), game), (crate::t("Длина"), 80.)];
            simple_table(ui, p, "vods", &cols, &rows, &ids, &mut self.vod_sel, height, "")
        };
        if let Some(id) = self
            .vod_sel
            .clone()
            .filter(|id| self.vods.iter().any(|v| v.id == *id))
        {
            if activated {
                self.start_vod(id);
                return;
            }
            if reserved == 0. {
                ui.ctx().request_repaint();
                return;
            }
            ui.horizontal(|ui| {
                let analyze = if entering_link { Kind::Soft } else { Kind::Accent };
                if w::button(ui, p, "Разобрать запись…", analyze)
                    .on_hover_text(crate::t("Разобрать выделенную запись стримера"))
                    .clicked()
                {
                    self.start_vod(id.clone());
                }
                if let Some(v) = self.vods.iter().find(|v| v.id == id) {
                    if w::button(ui, p, "Тепловая карта", Kind::Soft)
                        .on_hover_text(crate::t("Посмотреть активность чата и громкость звука. Для первого анализа нужна звуковая дорожка.")).clicked()
                    {
                        self.activity.open_vod(&self.eng, v);
                    }
                    let title = recording_title(&v.title);
                    ui.add(egui::Label::new(egui::RichText::new(title).font(w::f(w::T_TEXT)).color(p.muted)).truncate())
                        .on_hover_text(title);
                }
            });
        }
    }
}

pub(super) fn recording_title(raw: &str) -> &str {
    match raw.trim() {
        "" => crate::t("Запись эфира"),
        title => title,
    }
}

pub(super) fn date_label(raw: &str) -> String {
    let date = raw.chars().take(10).collect::<String>();
    if let [y, m, d] = date.split('-').collect::<Vec<_>>().as_slice()
        && y.len() == 4
        && m.len() == 2
        && d.len() == 2
        && [y, m, d].iter().all(|v| v.bytes().all(|b| b.is_ascii_digit()))
    {
        return format!("{d}.{m}.{y}");
    }
    date
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn universal_paste_belongs_to_a_focused_search_input() {
        let ctx=egui::Context::default();
        w::setup_fonts(&ctx);
        let p=w::palette("dark");
        w::apply_style(&ctx,&p);
        let address="https://youtube.com/shorts/DemoTest_01";
        let mut query=String::new();
        let id=Id::unique("focus-search-before-paste");
        for events in [vec![],vec![egui::Event::Paste(address.into())]] {
            ctx.run_ui(egui::RawInput {focused:true,events,..Default::default()},|ui|{
                assert!(pasted_url(ui,link_input::target).is_none());
                search_field(ui,&p,&mut query,"",270.,Some(id)).request_focus();
            }).textures_delta.clear();
        }
        assert_eq!(query,address);
    }

    #[test]
    fn library_paste_claims_only_recognized_links_once() {
        let ctx=egui::Context::default();
        let events=vec![egui::Event::Paste("unrelated".into()),egui::Event::Paste("kick.com/artist".into())];
        let mut routes=Vec::new();
        ctx.run_ui(egui::RawInput {focused:true,events,..Default::default()},|ui|{
            if let Some((_,link))=pasted_url(ui,link_input::target){
                routes.push(link);
                assert!(pasted_url(ui,link_input::target).is_none());
                assert!(ui.input(|i|i.events.iter().any(|e|matches!(e,egui::Event::Paste(s) if s=="unrelated"))));
            }
        }).textures_delta.clear();
        assert_eq!(routes,[link_input::Target::Channel("artist@kick".into())]);
    }

    #[test]
    fn library_stages_are_always_visible_even_with_large_counts() {
        for language in [crate::i18n::Language::Ru,crate::i18n::Language::En] {
            crate::i18n::set(language);
            for theme in ["dark","ny_dark","glass_light"] {
                let ctx=egui::Context::default();
                let p=w::palette(theme);
                w::setup_fonts(&ctx);
                w::apply_style(&ctx,&p);
                for width in [340.,400.,510.,620.,760.] {
                    let mut current=DRAFT;
                    let screen=Rect::from_min_size(egui::Pos2::ZERO,vec2(width,74.));
                    let mut out=ctx.run_ui(egui::RawInput {screen_rect:Some(screen),..Default::default()},|ui|{
                        ui.horizontal(|ui|category_tabs(ui,&p,0,&[10001,997,312,11310],&mut current,width));
                        assert!(ui.min_rect().width()<=width+1.,"{language:?} {theme} {width}");
                    });
                    out.textures_delta.clear();
                    let mut visible=[false;4];
                    for row in &out.shapes {
                        if let egui::Shape::Text(t)=&row.shape {
                            let text=&t.galley.job.text;
                            if let Some(i)=KINDS.iter().position(|name|text.starts_with(crate::t(name))) {
                                visible[i]=screen.intersect(row.clip_rect).expand(1.).contains_rect(t.visual_bounding_rect());
                            }
                        }
                    }
                    assert_eq!(visible,[true;4],"{language:?} {theme} {width}");
                }
            }
        }
    }
    #[test]
    fn supported_link_paste_needs_a_real_source_host() {
        for url in [
            "https://clips.twitch.tv/LiveSample",
            "twitch.tv/videos/123456",
            "kick.com/m/videos/123456",
        ] {
            assert!(source_url(url), "{url}");
        }
        for text in [
            "clip",
            "random-secret",
            "https://twitch.tv.evil.test/",
            "https://notkick.com/",
            "https://twitch.tv@example.com/",
            "https://example.com/twitch.tv/videos/123456",
            "file:///test",
            "две ссылки",
        ] {
            assert!(!source_url(text), "{text}");
        }
    }

    #[test]
    fn unnamed_recordings_keep_a_label_in_every_view() {
        assert_eq!(recording_title("  "), crate::t("Запись эфира"));
        assert_eq!(recording_title("  Final lap  "), "Final lap");
    }

    #[test]
    fn recording_dates_remain_readable_when_partial_or_non_ascii() {
        assert_eq!(date_label("2025-03-19T04:02:12Z"), "19.03.2025");
        assert_eq!(date_label("запись"), "запись");
        assert_eq!(date_label("июнь-02-01"), "июнь-02-01");
    }
}
