//! The editor stays in the inspector. Only short previews scroll through the list.
use super::*;

impl EditorUi {
    fn visible_phrase(&self) -> Option<usize> {
        if self.e.subs.is_empty() {
            return None;
        }
        let pos = self.player.now_pos();
        self.sub_sel
            .filter(|&i| i < self.e.subs.len())
            .or_else(|| self.e.sub_index_at(pos))
            .or_else(|| self.e.subs.iter().position(|ph| pos < ph.t1))
            .or_else(|| self.e.subs.len().checked_sub(1))
    }

    pub(super) fn choose_phrase(&mut self, i: usize, seek: bool) {
        self.sub_sel = Some(i);
        self.e.layer = Some(Layer::Subs);
        if seek {
            let ph = &self.e.subs[i];
            self.seek_preview(ph.t0 + ((ph.t1 - ph.t0) * 0.5).clamp(0., 0.02));
            self.scroll_tools = true;
        }
    }

    fn add_phrase_button(&mut self, ui: &mut Ui, p: &Pal, width: f32) {
        let label = if width >= w::button_width(ui, "Добавить фразу") {
            "Добавить фразу"
        } else {
            "Добавить"
        };
        let compact = width < w::button_width(ui, label);
        let add = w::button_compact(ui, p, label, Kind::Soft, compact)
            .on_hover_text(crate::t("Добавить фразу в текущей позиции"));
        #[cfg(test)]
        record(ui, "add", &add);
        if add.clicked() {
            self.add_sub_phrase();
            ui.ctx().request_repaint();
        }
    }

    fn phrase_id(&self, index: usize) -> egui::Id {
        egui::Id::unique("caption_text").with((&self.e.path, self.e.subs.len(), index))
    }

    fn phrase_input(&mut self, ui: &mut Ui, p: &Pal, i: usize, inserted: bool) {
        let id = self.phrase_id(i);
        let focus = ui.memory(|m| m.has_focus(id));
        let font = w::f(w::T_HEAD);
        let rows = if ui.clip_rect().height() < 412. { 2 } else { 3 };
        let height = ui.fonts_mut(|f| f.row_height(&font)).ceil() * rows as f32 + 2.;
        let frame = egui::Frame::new()
            .fill(p.field)
            .stroke(Stroke::new(1., if focus { p.accent } else { p.border }))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(8, 5));
        let text = w::input_group(ui, p, frame, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(id.with("scroll"))
                .min_scrolled_height(height)
                .max_height(height)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut self.e.subs[i].text)
                            .id(id)
                            .frame(egui::Frame::NONE)
                            .font(font)
                            .desired_rows(rows)
                            .hint_text(crate::t("Текст фразы"))
                            .desired_width(f32::INFINITY)
                            .min_size(vec2(0., height))
                            .margin(Vec2::ZERO),
                    )
                })
                .inner
        });
        #[cfg(test)]
        {
            record(ui, "text", &text);
            // TextEdit excludes the input's padding and stroke. Compare the
            // visible edges of both controls, independently of the caret.
            let mut field = text.clone();
            field.rect = frame.outer_rect(text.rect);
            record(ui, "phrase_field", &field);
        }
        if inserted {
            // TextEdit surrenders focus on an outside click, including the release
            // on Add. Select the new placeholder only after handling that click.
            let mut state = egui::text_edit::TextEditState::default();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::select_all_str(&self.e.subs[i].text)));
            state.store(ui.ctx(), text.id);
            text.request_focus();
        }
        if inserted || text.gained_focus() || text.changed() || text.clicked() {
            self.choose_phrase(i, false);
        }
    }

    /// Keep a predictable target for the arrow buttons, even across 9 → 10.
    pub(super) fn phrase_editor(&mut self, ui: &mut Ui, p: &Pal, requested: bool) -> bool {
        let Some(i) = self.visible_phrase() else {
            let header = ui.horizontal(|ui| {
                w::title(ui, p, crate::t("Фразы"), w::T_TEXT);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let width = ui.available_width();
                    self.add_phrase_button(ui, p, width);
                });
            });
            if requested {
                header.response.scroll_to_me(Some(egui::Align::TOP));
            }
            if let Some(first) = self.visible_phrase() {
                // The first phrase needs to own the very next keyboard event too.
                self.phrase_input(ui, p, first, true);
                return true;
            }
            w::wrap(ui, p, crate::t("Перетащи файл SRT или VTT на шкалу времени."), w::T_HINT, true);
            self.speaker_controls(ui, p);
            return false;
        };
        let count = self.e.subs.len();
        let marker = ui.scope_id().with("visible_subtitle");
        let reveal = ui.data_mut(|d| {
            let previous = d.get_temp::<(Option<usize>, usize)>(marker);
            let current = (self.sub_sel, count);
            d.insert_temp(marker, current);
            previous != Some(current)
        }) || requested;
        let width = ui.available_width();
        let nav = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let go = |ui: &mut Ui, arrow: &str, hint: &str, enabled: bool| {
                let button = w::button_dim(ui, p, arrow, Kind::Soft, enabled, false).on_hover_text(hint);
                button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, button.enabled(), hint));
                #[cfg(test)]
                record(ui, arrow, &button);
                button.clicked() && enabled
            };
            let full = crate::tf!("Фраза {count} из {count}");
            let measured = ui.painter().layout_no_wrap(full, w::fb(w::T_TEXT), p.text).size().x.ceil() + 2.;
            let limit = (width - 2. * w::CTL_H - 3. * 4. - 36.).max(40.);
            let label = if measured <= limit {
                crate::tf!("Фраза {} из {count}", i + 1)
            } else {
                format!("{} / {count}", i + 1)
            };
            let title_width = measured.min(limit);
            let prev = go(ui, "‹", crate::t("Предыдущая фраза"), i > 0);
            let (r, _) = ui.allocate_exact_size(vec2(title_width, w::CTL_H), Sense::hover());
            ui.painter_at(r).text(r.center(), Align2::CENTER_CENTER, label, w::fb(w::T_TEXT), p.text);
            let next = go(ui, "›", crate::t("Следующая фраза"), i + 1 < count);
            if prev || next {
                self.choose_phrase(if prev { i - 1 } else { i + 1 }, true);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let width = ui.available_width();
                self.add_phrase_button(ui, p, width);
            });
        });
        if reveal {
            ui.scroll_to_rect(nav.response.rect.expand(3.), None);
        }
        let i = self.visible_phrase().unwrap_or(i);
        let inserted = self.e.subs.len() > count;
        if inserted { self.translation.editing_translation = false; }
        if !inserted && self.translation_target(ui, p, i) {
            self.translation_field(ui, p, i);
        } else {
            self.phrase_input(ui, p, i, inserted);
        }
        self.speaker_choice(ui, p, i);
        self.speaker_controls(ui, p);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            if self.subtitle_times(ui, p, i) {
                self.choose_phrase(i, false);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if ui.available_width() >= w::button_width(ui, "К фразе") {
                    crate::t("К фразе")
                } else {
                    "▸"
                };
                let cue = w::button_sized(ui, p, label, Kind::Soft, w::CTL_H)
                    .on_hover_text(crate::t("Перейти к началу фразы"));
                #[cfg(test)]
                record(ui, "cue", &cue);
                if cue.clicked() {
                    self.choose_phrase(i, true);
                }
            });
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let merge = if width >= w::button_width(ui, "Склеить со следующей") + 40. {
                crate::t("Склеить со следующей")
            } else {
                crate::t("Склеить")
            };
            let enabled = i + 1 < self.e.subs.len();
            let join = w::button_dim(ui, p, merge, Kind::Soft, enabled, false)
                .on_hover_text(crate::t("Объединить эту фразу со следующей на шкале времени"))
                .on_disabled_hover_text(crate::t("После этой фразы больше нет субтитров"));
            #[cfg(test)]
            record(ui, "join", &join);
            if join.clicked() && enabled {
                self.commit_step();
                self.e.join_captions(i);
                self.choose_phrase(i, false);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let compact = ui.available_width() < w::button_width(ui, "Удалить");
                let clear = w::button_compact(ui, p, "Удалить", Kind::Ghost, compact)
                    .on_hover_text(crate::t("Удалить только эту фразу"));
                clear.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, clear.enabled(), crate::t("Удалить фразу"))
                });
                #[cfg(test)]
                record(ui, "remove", &clear);
                if clear.clicked() {
                    self.commit_step();
                    self.e.subs.remove(i);
                    if self.e.subs.is_empty() { self.clear_translation(); }
                    self.sub_sel = self.e.subs.len().checked_sub(1).map(|last| last.min(i));
                    self.scroll_tools = true;
                }
            });
        });
        reveal
    }

    pub(super) fn phrase_list(&mut self, ui: &mut Ui, p: &Pal, indices: &[usize], reveal: bool, top: f32) {
        if indices.is_empty() {
            return;
        }
        let selected = self.visible_phrase();
        let playing = self.e.sub_index_at(self.player.now_pos());
        let pitch = w::CTL_H + 3.;
        // Measure from the start of this inspector, not the scroll viewport.
        // Scrolling must not change its contents' height. Keep the next action
        // whole and only offer the resize grip where a third row would fit.
        let used = ui.cursor().top() - top;
        let gap = ui.spacing().item_spacing.y;
        let below = w::CTL_H + 2. * gap + 1. + 10. + 4.;
        let room = ui.clip_rect().height() - used - below;
        let grip = indices.len() > 4 && room >= 3. * pitch + 12. + gap;
        let limit = (room - if grip { 12. + gap } else { 0. }).max(2. * pitch);
        let available = self.sub_list_h.min(limit);
        let rows = ((available / pitch).floor() as usize).max(2).min(indices.len());
        let height = rows as f32 * pitch - 3.;
        let mut pick = None;
        w::glass_group(ui, p, egui::Frame::new().fill(p.card).corner_radius(10).inner_margin(5), |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 3.;
            let mut list = egui::ScrollArea::vertical()
                .id_salt("subrows")
                .animated(false)
                .min_scrolled_height(height)
                .max_height(height)
                .auto_shrink([false, true]);
            if reveal && let Some(n) = indices.iter().position(|&i| Some(i) == selected) {
                let first = n.saturating_sub(rows / 2).min(indices.len() - rows);
                list = list.vertical_scroll_offset(first as f32 * pitch);
            }
            list.show_rows(ui, w::CTL_H, indices.len(), |ui, range| {
                for &i in &indices[range] {
                    let ph = &self.e.subs[i];
                    let on = selected == Some(i);
                    let active = playing == Some(i);
                    let (r, response) =
                        ui.allocate_exact_size(vec2(ui.available_width(), w::CTL_H), Sense::click());
                    if !ui.is_rect_visible(r) {
                        continue;
                    }
                    let hot = response.hovered() || response.has_focus();
                    let fill = if p.glass {
                        p.text.gamma_multiply(if on {
                            0.17
                        } else if hot || active {
                            0.10
                        } else {
                            0.
                        })
                    } else if on {
                        p.sel
                    } else if hot || active {
                        p.soft_hover
                    } else {
                        Color32::TRANSPARENT
                    };
                    ui.painter().rect_filled(r, 7, fill);
                    if on {
                        let mark = Rect::from_center_size(pos2(r.left() + 3., r.center().y), vec2(2., 16.));
                        ui.painter().rect_filled(mark, 1, if p.glass { p.text } else { p.accent });
                    }
                    let start = w::time_label(ph.t0, 2);
                    let time = ui.painter().text(
                        r.left_center() + vec2(9., 0.),
                        Align2::LEFT_CENTER,
                        start.trim_end_matches(" с"),
                        w::f(w::T_HINT),
                        if on { p.text } else { p.muted },
                    );
                    let mut left = (time.right() + 10.).max(r.left() + 54.);
                    if self.e.speaker_colors {
                        let [red,green,blue]=paint::color(self.e.caption_color(ph.speaker));
                        let color=Color32::from_rgb(red,green,blue);
                        ui.painter().circle(pos2(left+4., r.center().y),4.,color,Stroke::new(1.,p.border));
                        left+=16.;
                    }
                    let visible = self.e.visible_caption(ph);
                    let hover=if self.e.speaker_colors {
                        let n=ph.speaker;
                        let name=if n==0 {crate::t("Общий цвет").to_owned()}else{crate::tf!("Голос {n}")};
                        format!("{name} · {visible}")
                    } else { visible.to_string() };
                    let mut job = egui::text::LayoutJob::simple_singleline(
                        self.e.caption_label(ph),
                        w::f(w::T_TEXT),
                        p.text,
                    );
                    job.wrap = egui::text::TextWrapping::truncate_at_width((r.right() - left - 12.).max(1.));
                    let galley = ui.painter().layout_job(job);
                    ui.painter().galley(pos2(left, r.center().y - galley.size().y * 0.5), galley, p.text);
                    #[cfg(test)]
                    if on {
                        record(ui, "selected", &response);
                    }
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            response.enabled(),
                            crate::tf!("Фраза {} · {}", i + 1, hover),
                        )
                    });
                    if response
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .on_hover_text(hover)
                        .clicked()
                    {
                        pick = Some(i);
                    }
                }
            });
        });
        if let Some(i) = pick {
            self.choose_phrase(i, true);
        }
        if grip {
            let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 12.), Sense::drag());
            let hot = resp.hovered() || resp.dragged();
            ui.painter().rect_filled(
                Rect::from_center_size(r.center(), vec2(56., 4.)),
                2,
                if hot { p.accent } else { p.soft_hover },
            );
            if resp.dragged() {
                self.sub_list_h = (self.sub_list_h.min(limit) + resp.drag_delta().y).clamp(pitch * 2., 1200.);
            }
            resp.on_hover_cursor(egui::CursorIcon::ResizeVertical).on_hover_text(crate::t("Изменить высоту списка"));
        }
    }
}

#[cfg(test)]
pub(super) fn record(ui: &Ui, name: &str, response: &egui::Response) {
    let clip = ui.clip_rect();
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("caption_probe").with(name), (response.rect, clip)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, RawInput};

    struct Panel {
        ed: EditorUi,
        pal: Pal,
        size: Vec2,
        time: f64,
    }

    impl Panel {
        fn new(theme: &str, width: f32, height: f32, count: usize) -> Self {
            let mut ed = super::super::censor_ui_tests::editor();
            let pal = w::palette(theme);
            w::apply_style(&ed.ctx, &pal);
            ed.tool = 2;
            ed.e.has_audio = false;
            ed.e.a = 3.;
            ed.player.pos = 5.;
            ed.e.subs = (0..count)
                .map(|i| {
                    let t0 = 3.1 + 3. * i as f64;
                    Phrase { translation: None, speaker: 0, t0, t1: t0 + 1.15, text: format!("Реплика {}", i + 1) }
                })
                .collect();
            ed.sub_sel = (count > 0).then_some(0);
            Self { ed, pal, size: vec2(width, height), time: 0. }
        }

        fn draw(&mut self, events: Vec<Event>) {
            self.time += 0.1;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size + vec2(20., 0.))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let mut output = self.ed.ctx.clone().run_ui(input, |ui| {
                ui.data_mut(|d| d.remove::<(Rect, Rect)>(egui::Id::unique("caption_probe").with("selected")));
                egui::ScrollArea::vertical().id_salt("tools").auto_shrink([false, false]).show(ui, |ui| {
                    ui.set_width(self.size.x);
                    self.ed.tool_subs(ui, &self.pal);
                });
                self.ed.track_history(ui);
            });
            output.textures_delta.clear();
        }

        fn settle(&mut self) {
            for _ in 0..4 {
                self.draw(vec![]);
            }
        }

        fn visible(&self, name: &str) -> Rect {
            let id = egui::Id::unique("caption_probe").with(name);
            let (r, clip) = self.ed.ctx.data(|d| d.get_temp::<(Rect, Rect)>(id)).unwrap_or_else(|| {
                panic!("missing {name} at {:?}, selection {:?}", self.size, self.ed.sub_sel)
            });
            assert!(clip.expand(1.).contains_rect(r), "{name} {r:?} clipped by {clip:?}");
            assert!(r.top() >= -1. && r.bottom() <= self.size.y + 1., "{name} outside panel: {r:?}");
            r
        }

        fn click_and_release(&mut self, name: &str) {
            let pos = self.visible(name).center();
            let button = |pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.draw(vec![Event::PointerMoved(pos), button(true)]);
            self.draw(vec![button(false)]);
        }

        fn click(&mut self, name: &str) {
            self.click_and_release(name);
            self.settle();
        }
    }

    #[test]
    fn caption_translation_keeps_complete_actions_and_equal_gutters_after_changing_mode() {
        use crate::edit::CaptionMode;
        use crate::i18n::{self, Language};
        for lang in [Language::En, Language::Ru] {
            i18n::set(lang);
            for (width, height) in [(260., 388.), (262., 374.), (279., 394.), (304., 508.)] {
                let mut panel = Panel::new("dark", width, height, 3);
                panel.ed.e.has_audio = true;
                panel.ed.e.caption_language = "en".into();
                let mut right: Option<f32> = None;
                for mode in [CaptionMode::Original, CaptionMode::Translated, CaptionMode::Both] {
                    panel.ed.e.caption_mode = mode;
                    panel.settle();
                    let group = panel.visible("selected");
                    let action = w::test_button_rect(&panel.ed.ctx, "Перевести…").unwrap();
                    assert!(action.right() <= width + 1., "{lang:?} {mode:?} {width} {action:?}");
                    assert!(group.right() <= width + 1., "{lang:?} {mode:?} {width} {group:?}");
                    if let Some(prev) = right {
                        assert!((prev - group.right()).abs() <= 1., "{prev} {group:?}");
                    }
                    right = Some(group.right());
                }
            }
        }
    }

    #[test]
    fn caption_translation_never_shows_a_partial_transcription_button() {
        for height in [340., 358., 372., 388., 394., 404., 420., 480.] {
            let mut panel = Panel::new("dark", 260., height, 3);
            panel.ed.e.has_audio = true;
            panel.ed.e.caption_language = "en".into();
            panel.ed.e.caption_mode = crate::edit::CaptionMode::Both;
            panel.settle();
            let id = egui::Id::unique("caption_probe").with("transcribe");
            let (r, clip) = panel.ed.ctx.data(|d| d.get_temp::<(Rect, Rect)>(id)).unwrap();
            assert!(r.top() >= clip.bottom() || clip.expand(1.).contains_rect(r),
                "transcription button {r:?} cut by {clip:?}, panel {height}");
        }
    }

    #[test]
    fn gate31_model_picker_starts_whole_or_below_the_inspector() {
        for (height, colors) in [(394., true), (420., false), (478., true), (510., false)] {
            let mut panel = Panel::new("ny_dark", 280., height, 3);
            panel.ed.e.has_audio = true;
            panel.ed.e.speaker_colors = colors;
            panel.settle();
            panel.visible("transcribe");
            let id = egui::Id::unique("caption_probe").with("model_picker");
            let (r, clip) = panel.ed.ctx.data(|d| d.get_temp::<(Rect, Rect)>(id)).unwrap();
            assert!(r.top() >= clip.bottom() || clip.expand(1.).contains_rect(r),
                "model picker {r:?} cut by {clip:?}, panel {height}, voices {colors}");
        }
    }

    #[test]
    fn gate31_short_inspector_keeps_transcription_action_whole() {
        for height in [374., 384., 404., 412., 445., 510.] {
            let mut panel = Panel::new("ny_dark", 262., height, 12);
            panel.ed.e.has_audio = true;
            panel.ed.e.speaker_colors = true;
            panel.settle();
            panel.visible("selected");
            let action = panel.visible("transcribe");
            assert!(action.bottom() + 2. <= height, "{height}: {action:?}");
        }
    }

    #[test]
    fn gate31_voice_toggle_and_manual_choice_fit_and_support_undo() {
        for theme in ["light", "ny_dark", "glass_light", "dark"] {
            for (width, height) in [(262., 338.), (295., 510.)] {
                let mut panel = Panel::new(theme, width, height, 12);
                panel.ed.e.has_audio = true;
                panel.ed.e.subs[0].speaker = 2;
                panel.settle();
                let text = panel.visible("text");
                let toggle = panel.visible("voice_toggle");
                assert!(text.bottom() < toggle.top());
                assert!(!panel.ed.e.speaker_colors);
                panel.click_and_release("voice_toggle");
                panel.settle();
                assert!(panel.ed.e.speaker_colors);
                let choice = panel.visible("voice_choice");
                let setup = panel.visible("voice_auto");
                assert!(toggle.right() < choice.left());
                assert!((toggle.center().y - choice.center().y).abs() <= 1.);
                assert!(setup.top() > choice.bottom());
                let field = panel.visible("phrase_field");
                assert!((choice.right() - field.right()).abs() <= 1.,
                    "{theme} {width} {height}: choice {choice:?}, field {field:?}");
                assert!(panel.visible("selected").top() > setup.bottom());
                panel.ed.undo_step();
                assert!(!panel.ed.e.speaker_colors);
                assert_eq!(panel.ed.e.subs[0].speaker, 2);
                panel.ed.redo_step();
                assert!(panel.ed.e.speaker_colors && panel.ed.e.subs[0].speaker == 2);
            }
        }
    }

    #[test]
    fn caption_editor_keeps_full_width_and_reveals_both_ends_of_the_list() {
        for theme in ["light", "ny", "ny_dark", "glass_light", "glass_dark", "dark"] {
            for (width, height) in [(262., 338.), (295., 510.)] {
                let mut panel = Panel::new(theme, width, height, 32);
                let mut previous = None;
                for i in [31, 0, 9, 10] {
                    panel.ed.sub_sel = Some(i);
                    panel.ed.scroll_tools = true;
                    panel.settle();
                    let left = panel.visible("‹");
                    let right = panel.visible("›");
                    let add = panel.visible("add");
                    let text = panel.visible("text");
                    let start = panel.visible("start");
                    let end = panel.visible("end");
                    let cue = panel.visible("cue");
                    let join = panel.visible("join");
                    let remove = panel.visible("remove");
                    let selected = panel.visible("selected");
                    assert!(text.width() >= width - 32. && text.height() >= 32., "{theme}: {text:?}");
                    assert!(left.right() < right.left() && right.right() < add.left());
                    assert!(start.right() < end.left() && end.right() < cue.left());
                    assert!(join.right() < remove.left() && remove.bottom() < selected.top());
                    for r in [add, text, cue, remove, selected] {
                        assert!(r.right() <= left.left() + width + 1., "{theme} {width} {r:?}");
                    }
                    if let Some(old) = previous {
                        assert_eq!(text, old, "{theme} {width}");
                    }
                    previous = Some(text);
                }
            }
        }
    }

    #[test]
    fn caption_editor_inserts_then_replaces_only_the_new_placeholder() {
        for count in [0, 2] {
            let mut panel = Panel::new("glass_light", 262., 338., count);
            panel.settle();
            panel.click("add");
            let i = panel.ed.sub_sel.unwrap();
            assert_eq!(panel.ed.e.subs.len(), count + 1);
            let id = panel.ed.phrase_id(i);
            assert!(panel.ed.ctx.memory(|m| m.has_focus(id)), "lost focus after adding to {count} cues");
            let before = panel.visible("remove");
            panel.draw(vec![Event::Text("Привет, монтаж!".into())]);
            assert_eq!(panel.ed.e.subs[i].text, "Привет, монтаж!");
            let long = " — длинная фраза".repeat(90);
            panel.draw(vec![Event::Paste(long.clone())]);
            panel.settle();
            assert_eq!(panel.ed.e.subs[i].text, format!("Привет, монтаж!{long}"));
            assert_eq!(panel.visible("remove"), before);
            if count > 0 {
                assert_eq!(panel.ed.e.subs[0].text, "Реплика 1");
                assert_eq!(panel.ed.e.subs[2].text, "Реплика 2");
            }
        }
    }

    #[test]
    fn caption_editor_accepts_the_first_keystroke_and_releases_focus() {
        for count in [0, 2] {
            let mut panel = Panel::new("ny_dark", 262., 338., count);
            panel.settle();
            panel.click_and_release("add");
            let i = panel.ed.sub_sel.unwrap();
            let id = panel.ed.phrase_id(i);
            let focused = |p: &Panel| p.ed.ctx.memory(|m| m.has_focus(id));
            assert!(focused(&panel), "not focused on release with {count} existing cues");
            panel.draw(vec![Event::Text("Я".into())]);
            assert_eq!(panel.ed.e.subs[i].text, "Я");
            let tab = |pressed| Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            };
            panel.draw(vec![tab(true)]);
            panel.draw(vec![tab(false)]);
            panel.settle();
            assert!(!focused(&panel), "Tab should leave the caption");
            panel.click("text");
            assert!(focused(&panel));
            panel.click("start");
            assert!(!focused(&panel), "time field should release the caption");
            panel.click("add");
            assert_eq!(panel.ed.e.subs.len(), count + 1);
            assert!(!focused(&panel), "existing cue must not be selected for replacement");
            assert_eq!(panel.ed.e.subs[i].text, "Я");
        }
    }

    #[test]
    fn caption_editor_follows_the_visible_cue_unless_the_user_has_selected_one() {
        let mut panel = Panel::new("ny_dark", 262., 338., 2);
        panel.ed.e.subs[0].t1 = 9.;
        panel.ed.sub_sel = None;
        panel.ed.player.pos = 6.5;
        assert_eq!(panel.ed.visible_phrase(), Some(1));
        panel.ed.sub_sel = Some(0);
        assert_eq!(panel.ed.visible_phrase(), Some(0));
        panel.ed.sub_sel = None;
        panel.ed.player.pos = 8.;
        assert_eq!(panel.ed.visible_phrase(), Some(0));
    }

    #[test]
    fn caption_editor_trimmed_size_hint_uses_source_time() {
        let mut panel = Panel::new("light", 295., 510., 1);
        panel.ed.sub_style_open = true;
        panel.ed.e.subs[0].text = "Очень длинная строка для узкого кадра ".repeat(6);
        panel.ed.player.pos = 3.5;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320., 1200.))),
            ..Default::default()
        };
        let mut output = panel.ed.ctx.clone().run_ui(input, |ui| {
            ui.set_width(295.);
            panel.ed.sub_style(ui, &panel.pal);
        });
        output.textures_delta.clear();
        assert!(output.shapes.iter().any(|s| matches!(&s.shape,egui::epaint::Shape::Text(t)
            if t.galley.text().contains("Размер текста уменьшен"))));
    }

    #[test]
    fn caption_undo_restores_the_text_typed_immediately_before_remove_or_join() {
        for action in ["remove", "join"] {
            let mut panel = Panel::new("dark", 300., 480., 2);
            panel.settle();
            panel.click("text");
            let before = panel.ed.e.subs[0].text.clone();
            panel.draw(vec![Event::Text("исправлено".into())]);
            let corrected = panel.ed.e.subs[0].text.clone();
            assert_ne!(before, corrected);
            assert!(panel.ed.ctx.memory(|m| m.has_focus(panel.ed.phrase_id(0))));
            panel.click(action);
            assert_eq!(panel.ed.e.subs.len(), 1);
            panel.ed.undo_step();
            assert_eq!(panel.ed.e.subs.len(), 2);
            assert_eq!(panel.ed.e.subs[0].text, corrected, "{action}");
            panel.ed.undo_step();
            assert_eq!(panel.ed.e.subs[0].text, before, "{action}");
        }
    }

    #[test]
    fn caption_join_preserves_the_tail_of_a_longer_overlapping_phrase() {
        let mut panel = Panel::new("dark", 300., 480., 2);
        panel.ed.e.subs[0].t1 = 9.;
        let second_end = panel.ed.e.subs[1].t1;
        panel.settle();
        panel.click("join");
        assert_eq!(panel.ed.e.subs.len(), 1);
        assert_eq!(panel.ed.e.subs[0].text, "Реплика 1 Реплика 2");
        assert_eq!(panel.ed.e.subs[0].t1, 9.);
        panel.ed.undo_step();
        assert_eq!(panel.ed.e.subs.len(), 2);
        assert_eq!(panel.ed.e.subs[0].t1, 9.);
        assert_eq!(panel.ed.e.subs[1].t1, second_end);
    }

    #[test]
    fn caption_editor_navigates_without_retiming_or_changing_other_phrases() {
        let mut panel = Panel::new("ny_dark", 262., 338., 3);
        let snapshot =
            |ed: &EditorUi| ed.e.subs.iter().map(|ph| (ph.t0, ph.t1, ph.text.clone())).collect::<Vec<_>>();
        let original = snapshot(&panel.ed);
        panel.settle();
        panel.click("›");
        assert_eq!(panel.ed.sub_sel, Some(1));
        panel.click("‹");
        assert_eq!(panel.ed.sub_sel, Some(0));
        assert_eq!(original, snapshot(&panel.ed));
        panel.click("join");
        assert_eq!(panel.ed.e.subs[0].text, "Реплика 1 Реплика 2");
        assert_eq!(panel.ed.e.subs[0].t1, original[1].1);
        panel.click("remove");
        assert_eq!(panel.ed.sub_sel, Some(0));
        assert_eq!(snapshot(&panel.ed), original[2..]);
    }
}
