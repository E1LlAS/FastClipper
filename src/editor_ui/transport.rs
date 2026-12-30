//! Навигация по времени, выбор границ и панель действий плеера.
use super::*;
mod cut;

const TOOL_GAP: f32 = 5.;
const ZOOM_SPACE: f32 = 2. * w::CTL_H + 16.;

fn labelled_actions(ui: &Ui) -> f32 {
    ["Разделить", "Вставить видео", "Звук", "Ещё"].iter()
        .map(|s| w::button_width(ui, s) + TOOL_GAP).sum()
}

fn play_width(ui: &Ui) -> f32 {
    w::button_width(ui, "Смотреть").max(w::button_width(ui, "Пауза")).max(110.)
}

fn trim_width(ui: &Ui) -> f32 {
    w::button_width(ui, "Начало здесь") + w::button_width(ui, "Конец здесь") + 2. * TOOL_GAP
}

impl EditorUi {
    // Sharing a line is an optimisation only when the translated commands fit.
    // Include the longest clock, Cut/Restore, zoom and the scroll-area gutter.
    pub(super) fn single_transport_row(&self, ui: &Ui, p: &Pal, width: f32) -> bool {
        if self.timeline_zoom > 1.001 || self.audition_active() {
            return false;
        }
        let row = play_width(ui) + Self::transport_clock_width(ui, p, self.timeline_length())
            + 2. * TOOL_GAP + trim_width(ui) + cut::full_width(ui, self.e.span())
            + labelled_actions(ui) + ZOOM_SPACE;
        width >= row + ui.spacing().scroll.bar_width + ui.spacing().scroll.bar_inner_margin + TOOL_GAP
    }

    pub(super) fn output_length_changed(&self) -> bool {
        let total = self.e.out_dur();
        (self.e.span() - total).abs() >= 0.05 || (self.e.dur - total).abs() >= 0.05
    }

    pub(super) fn time_summary_height(&self, ui: &Ui, p: &Pal) -> f32 {
        let extend = self.clip.as_ref().is_some_and(crate::extend::available);
        let moment = self.clip.as_ref().and_then(Clip::moment_label).is_some();
        let changed = self.output_length_changed();
        if !extend && !moment && !changed {
            return 0.;
        }
        let line = ui
            .painter()
            .layout_no_wrap("0:00".into(), w::f(w::T_HINT), p.muted)
            .size()
            .y
            .ceil();
        let h = if moment && changed && ui.available_width() < 460. {
            line * 2. + 3.
        } else {
            line + 2.
        };
        if extend { h.max(w::CTL_H) } else { h }
    }

    pub(super) fn source_cell(&mut self, ui: &mut Ui, p: &Pal, width: f32, height: f32) {
        let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click_and_drag());
        self.source_view(ui, p, rect, &response);
    }

    pub(super) fn timeline_pan(&mut self, ui: &mut Ui, p: &Pal, width: f32, overview: bool) {
        let zoomed = self.timeline_zoom > 1.001;
        if zoomed || overview {
            let duration = self.timeline_length();
            let limit = duration * (1.0 - 1.0 / self.timeline_zoom);
            ui.horizontal(|ui| {
                let bar_w =
                    (width - w::button_width(ui, "Вся шкала") - ui.spacing().item_spacing.x - 4.0).max(60.0);
                let (bar, pan) = ui.allocate_exact_size(vec2(bar_w, w::CTL_H), Sense::click_and_drag());
                let handle = (bar_w as f64 / self.timeline_zoom).max(24.0).min(bar_w as f64) as f32;
                let travel = (bar_w - handle).max(1.0);
                let center = |t: f64| bar.left() + handle / 2.0 + travel * (t / limit.max(0.001)) as f32;
                if zoomed && (pan.is_pointer_button_down_on() || pan.clicked()) {
                    if let Some(pos) = pan.interact_pointer_pos() {
                        let start = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
                        let id = pan.id.with("pan_grab");
                        let offset = ui.ctx().data_mut(|data| {
                            if data.get_temp::<f32>(id).is_none() {
                                let distance = start.x - center(self.timeline_start);
                                data.insert_temp(
                                    id,
                                    if distance.abs() < handle / 2.0 {
                                        distance
                                    } else {
                                        0.0
                                    },
                                );
                            }
                            data.get_temp::<f32>(id).unwrap_or_default()
                        });
                        self.timeline_start = ((pos.x - offset - bar.left() - handle / 2.0) / travel)
                            .clamp(0.0, 1.0) as f64
                            * limit;
                    }
                } else {
                    ui.ctx().data_mut(|d| d.remove::<f32>(pan.id.with("pan_grab")));
                }
                if !zoomed && pan.clicked()
                    && let Some(point) = pan.interact_pointer_pos() {
                    let time = ((point.x - bar.left()) / bar_w).clamp(0.0, 1.0) as f64 * duration;
                    let mut source = time;
                    for (at, hold) in self.e.pauses() {
                        let start = self.e.a + at;
                        if source <= start + hold {
                            source = source.min(start);
                            break;
                        }
                        source -= hold;
                    }
                    self.seek_preview(source.clamp(0.0, self.e.dur));
                    }
                let rail = Rect::from_center_size(bar.center(), vec2(bar_w, 10.0));
                let thumb = zoomed.then(|| {
                    Rect::from_center_size(
                        pos2(center(self.timeline_start), bar.center().y),
                        vec2(handle, 14.0),
                    )
                });
                if p.glass {
                    w::glass_pan(ui, p, &pan, rail, thumb);
                } else {
                    ui.painter().rect_filled(rail, CornerRadius::same(5), p.soft);
                    if let Some(thumb) = thumb {
                        let fill = if pan.hovered() || pan.dragged() {
                            p.accent
                        } else {
                            p.muted
                        };
                        ui.painter().rect_filled(thumb, 6.0, fill);
                    }
                }
                if overview {
                    let playhead = (self.timeline_position() / duration).clamp(0.0, 1.0) as f32;
                    let x = bar.left() + bar_w * playhead;
                    ui.painter().line_segment(
                        [pos2(x, bar.center().y - 7.0), pos2(x, bar.center().y + 7.0)],
                        Stroke::new(2.0, p.live),
                    );
                }
                let cursor = if !zoomed {
                    egui::CursorIcon::PointingHand
                } else if pan.dragged() {
                    egui::CursorIcon::Grabbing
                } else {
                    egui::CursorIcon::Grab
                };
                let hint = if zoomed {
                    crate::t("Тяни, чтобы прокрутить шкалу. Ctrl+колесо меняет масштаб.")
                } else {
                    crate::t("Вся запись. Кликни, чтобы перейти к этому месту.")
                };
                pan.on_hover_cursor(cursor).on_hover_text(hint);
                if w::button_dim(ui, p, "Вся шкала", Kind::Soft, zoomed, false).clicked() && zoomed {
                    self.timeline_zoom = 1.0;
                    self.timeline_start = 0.0;
                }
            });
        }
    }

    pub(super) fn mark_trim_here(&mut self, start: bool) {
        let at = self.player.now_pos();
        if start {
            self.move_start(at.min(self.e.b - 1.0).max(0.0));
        } else {
            self.e.b = at.max(self.e.a + 1.0).min(self.e.dur.max(self.e.a));
        }
    }

    pub(super) fn video_transport(&mut self, ui: &mut Ui, p: &Pal, width: f32) {
        self.video_transport_row(ui, p, width, false);
    }

    pub(super) fn video_transport_row(&mut self, ui: &mut Ui, p: &Pal, width: f32, combined_actions: bool) {
        let active = self.timeline_tools.open;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = TOOL_GAP;
            // Button helpers pick the icon from the original action, then translate.
            let play = if self.watching() { "Пауза" } else { "Смотреть" };
            let button = if width < 430. {
                w::button_compact(ui, p, play, Kind::Accent, true)
            } else {
                w::button_exact(ui, p, play, Kind::Accent, play_width(ui))
            };
            if button
                .on_hover_text(self.keys.hint(KeyAction::Play, crate::t("Смотреть или приостановить")))
                .clicked()
            {
                self.toggle_play();
            }
            Self::transport_clock(ui, p, self.timeline_position(), self.timeline_length()).on_hover_text(
                crate::tf!(
                    "Текущее положение и вся шкала\nОтрезок {} – {} · На выходе {}",
                    clock_time(self.e.a, self.e.b),
                    clock_time(self.e.b, self.e.b),
                    clock_time(self.e.out_dur(), self.e.out_dur())
                ),
            );
            let space = ui.available_width() - ZOOM_SPACE;
            let short = space < trim_width(ui);
            let (start, end) = if short { ("Начало", "Конец") } else { ("Начало здесь", "Конец здесь") };
            let icon_trim = short && space < w::button_width(ui, start) + w::button_width(ui, end) + 2. * TOOL_GAP;
            if w::button_compact(ui, p, if icon_trim { "Начало здесь" } else { start }, Kind::Soft, icon_trim)
                .on_hover_text(crate::t("Клип начнётся здесь. Со шкалы: F6 → Shift + Home"))
                .clicked()
            {
                self.mark_trim_here(true);
            }
            if w::button_compact(ui, p, if icon_trim { "Конец здесь" } else { end }, Kind::Soft, icon_trim)
                .on_hover_text(crate::t("Клип закончится здесь. Со шкалы: F6 → Shift + End"))
                .clicked()
            {
                self.mark_trim_here(false);
            }
            if combined_actions {
                let budget = ui.available_width() - ZOOM_SPACE;
                ui.scope(|ui| self.video_action_buttons_compact(ui, p, active, budget));
            }
            if ui.available_width() >= 72.0 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if w::button(ui, p, "+", Kind::Soft)
                        .on_hover_text(crate::t("Приблизить шкалу у красной линии · Ctrl +"))
                        .clicked()
                    {
                        self.zoom_timeline(1.5, self.timeline_position(), None);
                    }
                    let can_zoom_out = self.timeline_zoom > 1.001;
                    if w::button_dim(ui, p, "−", Kind::Soft, can_zoom_out, false)
                        .on_hover_text(crate::t("Отдалить шкалу · Ctrl −"))
                        .clicked()
                        && can_zoom_out
                    {
                        self.zoom_timeline(1.0 / 1.5, self.timeline_position(), None);
                    }
                    if self.timeline_zoom > 1.001 {
                        let time = self.timeline_position();
                        let room = self.timeline_length() / self.timeline_zoom;
                        if ui.available_width() >= w::button_width(ui, "К курсору")
                            && (time < self.timeline_start || time > self.timeline_start + room)
                            && w::button(ui, p, "К курсору", Kind::Soft)
                                .on_hover_text(if time < self.timeline_start {
                                    crate::t("Курсор левее видимой шкалы")
                                } else {
                                    crate::t("Курсор правее видимой шкалы")
                                })
                                .clicked()
                        {
                            self.timeline_start =
                                (time - room / 2.0).clamp(0.0, (self.timeline_length() - room).max(0.0));
                        }
                    }
                });
            }
        });
        if combined_actions {
            self.video_action_modal(ui, p, active);
        }
    }

    pub(super) fn transport_clock_width(ui: &Ui, p: &Pal, total: f64) -> f32 {
        let end = clock_time(total, total);
        // Reserve a stable slot so crossing 1:00 or 10:00 never shifts the controls.
        let sample = format!("{end} / {end}").replace(|c: char| c.is_ascii_digit(), "8");
        ui.painter()
            .layout_no_wrap(sample, w::fb(w::T_HINT), p.text)
            .size()
            .x
            .ceil()
            + 8.
    }

    pub(super) fn transport_clock(ui: &mut Ui, p: &Pal, position: f64, total: f64) -> egui::Response {
        let label = format!("{} / {}", clock_time(position, total), clock_time(total, total));
        let width = Self::transport_clock_width(ui, p, total);
        let (r, response) = ui.allocate_exact_size(vec2(width, w::CTL_H), Sense::hover());
        w::icon_label(
            ui.painter(),
            r.center(),
            Align2::CENTER_CENTER,
            &label,
            w::fb(w::T_HINT),
            p.text,
        );
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, response.enabled(), &label));
        response
    }

    fn range_here(&self, at: f64, cut: bool) -> Option<usize> {
        let rel = at - self.e.a;
        match self.time_sel {
            Some(TimeSel::Range(i)) if self.e.ranges.get(i).is_some_and(|r| r.cut == cut) => Some(i),
            _ => self
                .e
                .ranges
                .iter()
                .position(|r| r.cut == cut && rel >= r.t0 && rel < r.t1),
        }
    }

    pub(super) fn cut_preview(&self, ui: &Ui) -> Option<edit::Range> {
        let button = ui.ctx().read_response(self.timeline_tools.keys[0]?)?;
        if self.timeline_tools.open.is_some() || !button.enabled() || !(button.hovered() || button.has_focus()) {
            return None;
        }
        let at = self.player.now_pos();
        self.range_here(at, true).is_none().then(|| self.range_at(at, true))
    }

    pub(super) fn audition_active(&self) -> bool {
        self.audio_ab
            .as_ref()
            .is_some_and(|audio| matches!(audio.pos(), crate::audio::Pos::Waiting | crate::audio::Pos::At(_)))
    }

    pub(super) fn video_actions(&mut self, ui: &mut Ui, p: &Pal, width: f32, summary_h: f32) {
        let active = self.timeline_tools.open;
        ui.horizontal_wrapped(|ui| self.video_action_buttons(ui, p, active));
        self.video_action_modal(ui, p, active);
        if summary_h > 0.0 {
            self.time_summary(ui, p, width, summary_h);
        }
    }

    fn video_action_buttons(&mut self, ui: &mut Ui, p: &Pal, active: Option<TimelineGroup>) {
        self.video_action_buttons_compact(ui, p, active, ui.available_width());
    }

    fn video_action_buttons_compact(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        active: Option<TimelineGroup>,
        budget: f32,
    ) {
        use TimelineGroup::{Audio, More};
        let focus_actions = active.is_none()
            && !ui.ctx().text_edit_focused()
            && ui.memory(|m| m.is_above_modal_layer(ui.layer_id()))
            && ui
                .input_mut(|input| input.focused && input.consume_key(egui::Modifiers::SHIFT, egui::Key::F6));
        let mut open = None;
        ui.spacing_mut().item_spacing.x = TOOL_GAP;
        let at = self.player.now_pos();
        let cut = self.range_here(at, true);
        let pending = self.range_at(at, true);
        let can_stop = self.audition_active() && active != Some(Audio);
        // Reserve compact targets first. Keep the duration even when no other label fits.
        let compact = w::CTL_H + 4.;
        let room = budget - (4. + f32::from(can_stop)) * (compact + ui.spacing().item_spacing.x);
        let with_labels = budget - labelled_actions(ui)
            - if can_stop { w::button_width(ui, "Стоп звука") + TOOL_GAP } else { 0. };
        let action = cut::Button::new(ui, self.e.span(), &pending, cut.is_some(), room, with_labels);
        let mut extra = room - action.width;
        let mut shorten = |label: &str| {
            let cost = w::button_width(ui, label) - compact;
            if cost > extra {
                true
            } else {
                extra -= cost;
                false
            }
        };
        let short_stop = can_stop && shorten("Стоп звука");
        let short_split = shorten("Разделить");
        let short_audio = shorten("Звук");
        let short_more = shorten("Ещё");
        let short_insert = shorten("Вставить видео");
        let enabled = self.can_split_at(at);
        let split = w::button_dim(ui, p, "Разделить", Kind::Soft, enabled, short_split)
            .on_hover_text(self.keys.hint(KeyAction::Split, crate::t("Разделить в точке курсора")))
            .on_disabled_hover_text(crate::t("Поставь курсор внутри фрагмента."));
        self.timeline_tools.keys[4] = Some(split.id);
        if split.clicked() && enabled {
            self.split_at(at);
        }
        let add = w::button_compact(ui, p, "Вставить видео", Kind::Soft, short_insert)
            .on_hover_text(crate::t("Вставить одно или несколько видео в точке курсора"));
        self.timeline_tools.keys[5] = Some(add.id);
        if add.clicked() {
            self.insert_at(at);
        }
        let cut_button = action.show(ui, p).on_hover_text(if cut.is_some() {
            crate::t("Вернуть вырезанный кусок в клип").to_owned()
        } else {
            let start = w::time_label(self.e.a + pending.t0, 3);
            let end = w::time_label(self.e.a + pending.t1, 3);
            crate::tf!("Вырезать видео и звук · {start} – {end}\nГраницы можно изменить на шкале. Фокус на панели действий — Shift+F6.")
        });
        if focus_actions {
            cut_button.request_focus();
        }
        self.timeline_tools.keys[0] = Some(cut_button.id);
        if cut_button.clicked() {
            if let Some(i) = cut {
                self.e.ranges.remove(i);
                self.time_sel = None;
            } else {
                self.add_range(pending);
            }
        }

        let result = self.pause_review.is_some() || !self.duplicate_matches.is_empty();
        let running = self.pause_scan.is_some() || self.duplicate_scan.is_some() || self.trim_job.is_some();
        for (i, group, label, tip) in [
            (
                1,
                Audio,
                "Звук",
                crate::t("Громкость клипа, музыка, заглушение, сигналы и улучшение звука"),
            ),
            (
                2,
                More,
                "Ещё",
                if result {
                    crate::t("Есть результаты поиска. Открой, чтобы проверить.")
                } else if running {
                    crate::t("Идёт анализ. Открой, чтобы посмотреть или остановить.")
                } else {
                    crate::t("Скорость, целые фразы, поиск пауз, источники и похожие клипы")
                },
            ),
        ] {
            let response = if group == More && short_more {
                w::compact_action(ui, p, label, "\u{e1fe}", compact).on_hover_text(crate::t("Ещё"))
            } else {
                w::button_compact(ui, p, label, Kind::Soft, group == Audio && short_audio)
            }.on_hover_text(tip);
            if group == Audio {
                self.register_sound(response.rect.intersect(ui.clip_rect()));
            }
            self.timeline_tools.keys[i] = Some(response.id);
            if self.timeline_tools.restore == Some(group) {
                self.timeline_tools.restore = None;
                response.request_focus();
            }
            if group == More && (result || running) {
                let face = w::painted_rect(ui, p, &response, response.rect);
                let inset = if p.glass { 8.5 } else { 7. };
                let at = face.right_top() + vec2(-inset, inset);
                if p.glass && !result {
                    ui.painter().circle_stroke(at, 2.15, Stroke::new(1.35, p.text));
                } else {
                    ui.painter()
                        .circle_filled(at, 2.5, if result { p.ok } else { p.accent });
                }
                let status = if result {
                    crate::t("Ещё: есть результаты поиска")
                } else {
                    crate::t("Ещё: идёт анализ")
                };
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), status)
                });
            }
            if response.clicked() {
                open = Some(group);
            }
        }
        self.timeline_tools.keys[3] = None;
        if can_stop {
            let stop = ui
                .add_enabled_ui(can_stop, |ui| {
                    w::button_dim(ui, p, "Стоп звука", Kind::Soft, can_stop, short_stop)
                })
                .inner;
            let stop = stop.on_hover_text(crate::t("Стоп звука · остановить сравнение исходного и улучшенного звука"));
            self.timeline_tools.keys[3] = can_stop.then_some(stop.id);
            if can_stop && stop.clicked() {
                self.audio_ab = None;
            }
        }
        if let Some(group) = open {
            self.timeline_tools.open = Some(group);
        }
    }

    fn video_action_modal(&mut self, ui: &mut Ui, p: &Pal, active: Option<TimelineGroup>) {
        use TimelineGroup::{Audio, More};
        if let Some(group) = self.timeline_tools.open {
            let first = active != Some(group);
            let old_sel = self.time_sel;
            let old_page = self.narrow_page;
            let old_sidebar = self.tracks_sidebar_tab;
            let bounds = ui.ctx().content_rect();
            let panel_width = (bounds.width() - 56.0).clamp(160.0, 440.0);
            let title = match group {
                Audio => crate::t("Звук"),
                More => crate::t("Ещё: монтаж и поиск"),
            };
            let response = egui::Modal::new(egui::Id::unique(("timeline_tools", group as u8)))
                .backdrop_color(w::backdrop(p))
                .frame(w::card(p).inner_margin(w::GAP_L as i8))
                .show(ui.ctx(), |ui| {
                    ui.set_width(panel_width);
                    ui.horizontal(|ui| {
                        let room = (ui.available_width() - w::button_width(ui, "Закрыть")
                            - ui.spacing().item_spacing.x).max(0.);
                        ui.allocate_ui(vec2(room, w::CTL_H), |ui| {
                            let heading = egui::RichText::new(title).font(w::fb(w::T_HEAD)).color(p.text);
                            ui.add(egui::Label::new(heading).truncate()).on_hover_text(title);
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let close =
                                w::button(ui, p, "Закрыть", Kind::Soft).on_hover_text(crate::t("Закрыть · Esc"));
                            if first {
                                close.request_focus();
                            }
                            // The activation key belongs to the opener on the first frame.
                            if !first && close.clicked() {
                                ui.close();
                            }
                        });
                    });
                    ui.separator();
                    w::modal_scroll((bounds.height() - 110.0).max(64.0)).show(ui, |ui| match group {
                        Audio => self.timeline_audio_controls(ui, p, panel_width),
                        More => self.timeline_more_controls(ui, p, panel_width),
                    });
                });
            let navigation = self.narrow_page != old_page
                || self.tracks_sidebar_tab != old_sidebar
                || (self.time_sel != old_sel && self.time_sel.is_some());
            if response.should_close() || navigation || self.timeline_tools.open != Some(group) {
                self.timeline_tools.open = None;
                self.timeline_tools.restore = (!navigation).then_some(group);
                ui.ctx().request_repaint();
            }
        }
    }

    fn timeline_audio_controls(&mut self, ui: &mut Ui, p: &Pal, width: f32) {
        self.register_sound_modal(ui);
        let tight = width < 275.0;
        ui.horizontal_wrapped(|ui| {
            let at = self.player.now_pos();
            let cur_mute = self.range_here(at, false);
            if let Some(i) = cur_mute {
                if w::button_compact(ui, p, "Вернуть звук", Kind::Soft, tight).on_hover_text(crate::t("Вернуть звук клипа на этом куске")).clicked() {
                    self.e.ranges.remove(i);
                    self.time_sel = None;
                }
            } else {
                if w::button_compact(ui, p, "Убрать звук", Kind::Soft, tight).on_hover_text(crate::t("Оставить картинку и заглушить звук на выбранном участке")).clicked() {
                    self.add_range(self.range_at(at, false));
                }
                if self.e.has_audio {
                    let add = w::button_compact(ui, p, "Запикать", Kind::Soft, tight)
                        .on_hover_text(crate::tf!("Заменить слово сигналом «{}». Правой кнопкой можно выбрать другой звук. Для поиска по всему клипу открой «Субтитры».", self.beep_sound.label()));
                    if add.clicked() { self.add_beep(); }
                    add.context_menu(|ui| {
                        w::label(ui, p, crate::t("Запикать слово"), w::T_HINT, true);
                        for &sound in censor::SOUNDS {
                            if ui.fc_choice(sound == self.beep_sound, sound.label()).clicked() {
                                self.beep_sound = sound;
                                self.add_beep();
                                ui.close();
                            }
                        }
                    });
                }
            }
            if self.e.music.is_none() {
                let resp = if tight {
                    w::button_exact(ui,p,"Аудио",Kind::Soft,58.)
                } else { w::button(ui,p,"Добавить аудио",Kind::Soft) };
                if resp.on_hover_text(crate::t("Добавить аудио с компьютера")).clicked() {
                    self.pick_music();
                }
            } else if w::button(ui, p, if width < 400.0 { "Аудио" } else { "Настроить аудио" }, Kind::Soft).on_hover_text(crate::t("Настройки аудио под клипом")).clicked() {
                self.time_sel=Some(TimeSel::Music);
                self.narrow_page=1;
                self.tracks_sidebar_tab=0;
                self.timeline_tools.open=None;
                ui.close();
            }
        });
        w::label(ui, p, crate::t("Громкость клипа"), w::T_TEXT, true);
        ui.horizontal(|ui| {
            let reset = (self.e.volume - 1.0).abs() > 0.01;
            // Keep the thumb under the pointer when the reset action becomes available.
            let gap = ui.spacing().item_spacing.x;
            let full = w::button_width(ui, "Сбросить");
            let compact = ui.available_width() < full + gap + 156.;
            let reset_w = if compact { w::CTL_H + 4. } else { full };
            let mut v = (self.e.volume * 100.0).round();
            let changed = ui
                .scope(|ui| {
                    tools::fit_value_slider(ui, reset_w + gap);
                    ui.visuals_mut().widgets.inactive.bg_fill = w::audio_slider_rail(p);
                    crate::w::number(
                        ui,
                        egui::Slider::new(&mut v, 0.0..=200.0)
                            .suffix("%")
                            .step_by(5.0)
                            .max_decimals(0),
                    )
                    .changed()
                })
                .inner;
            if changed {
                self.e.volume = v / 100.0;
                self.player.set_volume(self.e.volume);
            }
            if w::button_dim(ui, p, "Сбросить", Kind::Soft, reset, compact)
                .on_hover_text(crate::t("Вернуть громкость 100%"))
                .clicked() && reset
            {
                self.e.volume = 1.0;
                self.player.set_volume(1.0);
            }
        });
        self.enhance_audio_controls(ui, p);
        self.studio_voice(ui, p);
    }

    fn timeline_more_controls(&mut self, ui: &mut Ui, p: &Pal, width: f32) {
        if w::button(ui, p, "Монтаж", Kind::Soft)
            .on_hover_text(crate::t("Вставка видео, обрезка и порядок фрагментов"))
            .clicked()
        {
            self.start_board();
        }
        ui.horizontal(|ui| {
            let (_, speed) = speed_row(ui, p, self.e.speed, width);
            if (self.e.speed - speed).abs() > 0.001 {
                self.set_preview_speed(speed);
            }
        });
        self.speech_trim_control(ui, p, false);
        self.pause_controls(ui, p);
        self.duplicate_review_ui(ui, p);
        if w::button(ui, p, "Открыть источники видео", Kind::Soft).clicked() {
            crate::app::request_video_sources(ui.ctx());
            ui.close();
        }
    }
}
