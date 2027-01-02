//! Display only. None of the player views edit a clip or request archived chat.
use super::ChatLine;
use crate::w::{self, Kind, Pal};
use egui::{Align2, Color32, Rect, Sense, Ui, pos2, vec2};

// Keep different authors distinguishable on both light and dark surfaces.
fn author_color(ink: Color32, background: Color32) -> Color32 {
    let edge = w::legible_ink(ink, background);
    if edge == ink {
        return ink;
    }
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..6 {
        let mix = (lo + hi) * 0.5;
        if w::contrast_ratio(w::lerp(ink, edge, mix), background) >= 4.5 {
            hi = mix;
        } else {
            lo = mix;
        }
    }
    w::lerp(ink, edge, hi)
}

pub(crate) fn message_job(p: &Pal, line: &ChatLine, background: Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let ink = line
        .color
        .map(|[r, g, b]| Color32::from_rgb(r, g, b))
        .unwrap_or_else(|| w::link_ink(p));
    let ink = author_color(ink, background);
    job.append(
        &format!("{}  ", line.author),
        0.,
        egui::TextFormat {
            font_id: w::fb(12.5),
            color: ink,
            ..Default::default()
        },
    );
    job.append(
        &line.text,
        0.,
        egui::TextFormat {
            font_id: w::f(12.5),
            color: p.text,
            ..Default::default()
        },
    );
    job
}

// Keep the action visible even when the tooltip also needs the full message.
pub(crate) fn message_hint(
    response: egui::Response,
    action: &str,
    detail: &str,
    elided: bool,
) -> egui::Response {
    response.on_hover_ui(|ui| {
        ui.label(action);
        if elided {
            ui.label(detail);
        }
    })
}

// During a press, keep the line that was under the pointer in place until
// mouse-up. A busy chat may add several rows between those two frames.
// A hover alone must never suspend playback or following.
pub(crate) fn pressing_chat(ui: &Ui, rect: Rect) -> bool {
    let (active, released) = ui.input(|input| {
        let pointer = &input.pointer;
        let release = pointer.primary_released();
        let pressed_here = (pointer.primary_down() || release)
            && pointer
                .press_origin()
                .or_else(|| pointer.interact_pos())
                .is_some_and(|pos| rect.contains(pos));
        (pressed_here, release)
    });
    if active && released {
        ui.ctx().request_repaint();
    }
    active
}

struct PointerSeek {
    pos: egui::Pos2,
    until: f64,
    at: f64,
}

/// A deliberately small playback-only view shared by the DVR and quick review.
/// Freeze a snapshot while reading up, so moving the DVR window cannot shift
/// the line under the pointer. Neither the editor nor the video is paused.
#[derive(Default)]
pub(crate) struct Reader {
    pub(crate) open: bool,
    rows: Vec<ChatLine>,
    snapshot_at: Option<f64>,
    paused_source: Option<(u64, f64)>,
    last_at: Option<f64>,
    manual: bool,
    jump: bool,
    // Must survive reset() while the decoder is seeking to the new frame.
    pointer_seek: Option<PointerSeek>,
}

impl Reader {
    pub(crate) const LIMIT: usize = 96;

    #[cfg(test)]
    pub(crate) fn test_rows(&self) -> &[ChatLine] {
        &self.rows
    }

    #[cfg(debug_assertions)]
    pub(crate) fn test_summary(&self) -> String {
        format!(
            "chat_open={} read_up={} count={} last={:?}",
            self.open,
            self.manual,
            self.rows.len(),
            self.rows.last().map(|line| line.at)
        )
    }

    pub(crate) fn reset(&mut self) {
        self.rows.clear();
        self.manual = false;
        self.snapshot_at = None;
        self.paused_source = None;
        self.last_at = None;
        self.jump = true;
    }

    pub(crate) fn paused_live_source(&mut self, revision: u64, from: f64) {
        // A delayed batch can add lines before a stationary cursor. Invalidate
        // the cached time only: a held click or manual scroll keeps its rows.
        if self.paused_source.replace((revision, from)) != Some((revision, from)) {
            self.snapshot_at = None;
        }
    }

    pub(crate) fn button(&mut self, ui: &mut Ui, p: &Pal) {
        let kind = if self.open { Kind::Accent } else { Kind::Soft };
        let response = w::button(ui, p, "Чат", kind);
        #[cfg(debug_assertions)]
        crate::selftest::usability::track(ui.ctx(), "ux-watch-chat", response.rect);
        if response
            .on_hover_text(if self.open {
                crate::t("Скрыть чат")
            } else {
                crate::t("Читать чат по ходу видео")
            })
            .clicked()
        {
            self.open = !self.open;
            self.reset();
            ui.ctx().request_repaint();
        }
    }

    fn update(&mut self, at: Option<f64>, load: impl FnOnce(f64) -> Vec<ChatLine>) {
        let Some(at) = at.filter(|t| t.is_finite() && *t >= 0.) else {
            self.reset();
            return;
        };
        // Always invalidate on a backwards seek, even if it is less than
        // a frame. A stale snapshot might otherwise reveal a later reaction.
        if self.last_at.is_some_and(|prev| at < prev || at > prev + 1.) {
            self.reset();
        }
        let settled = self.last_at == Some(at);
        self.last_at = Some(at);
        if self.manual
            || self
                .snapshot_at
                .is_some_and(|last| at == last || (!settled && at - last < 0.125))
        {
            return;
        }
        self.snapshot_at = Some(at);
        self.rows = load(at);
    }

    pub(crate) fn show(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        at: Option<f64>,
        from: f64,
        load: impl FnOnce(f64) -> Vec<ChatLine>,
        stamp: impl Fn(f64) -> String,
    ) -> Option<f64> {
        let (panel, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        let held = pressing_chat(ui, panel);
        // A seek moves the list under the pointer. Keep a double-click on
        // the intended reaction, but allow another row immediately on move.
        if let Some(seek) = &self.pointer_seek {
            let distance = ui.ctx().options(|o| o.input_options.max_click_dist);
            if ui.input(|i| {
                i.time >= seek.until
                    || i.pointer
                        .interact_pos()
                        .is_none_or(|pos| pos.distance(seek.pos) >= distance)
                    || i.events
                        .iter()
                        .any(|e| matches!(e, egui::Event::MouseWheel { .. }))
            }) {
                self.pointer_seek = None;
            }
        }
        // The last rendered rows can lag the cursor by a refresh interval.
        // Leave those exact rows intact, including on the mouse-up frame.
        let freeze = held
            && matches!((self.last_at, at), (Some(old), Some(now)) if (old..=old+1.).contains(&now));
        if !freeze {
            self.update(at, load);
        }
        ui.painter().rect_filled(panel, 9, p.soft);
        let inside = panel.shrink(8.);
        let mut pane = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inside)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        pane.set_clip_rect(inside.intersect(ui.clip_rect()));
        if self.rows.is_empty() {
            let text = if at.is_some() {
                crate::t("До этого момента сообщений нет")
            } else {
                crate::t("Жду кадр…")
            };
            let g = pane.painter().layout(
                text.to_owned(),
                w::f(w::T_TEXT),
                p.muted,
                (inside.width() - 12.).max(1.),
            );
            pane.painter()
                .galley(inside.center() - g.size() * 0.5, g, p.muted);
            return None;
        }
        // The transcript has its own inset fill. The default scroll fade
        // samples the outer window and paints a visible band over this fill.
        pane.spacing_mut().scroll.fade.strength = 0.;
        pane.spacing_mut().scroll.floating = false;
        pane.spacing_mut().item_spacing.y = 2.;
        let space = (inside.height() - if self.manual { w::CTL_H + 6. } else { 0. }).max(24.);
        let mut clicked = None;
        let mut list = egui::ScrollArea::vertical()
            .id_salt("watch_messages")
            .max_height(space)
            .min_scrolled_height(24.)
            .auto_shrink([false, false])
            .animated(false)
            .stick_to_bottom(true);
        if std::mem::take(&mut self.jump) {
            list = list.vertical_scroll_offset(1e6);
        }
        let out = list.show(&mut pane, |ui| {
            let time_width = self
                .rows
                .last()
                .map(|line| {
                    ui.painter()
                        .layout_no_wrap(stamp(line.at), w::f(w::T_HINT), p.muted)
                        .size()
                        .x
                        .ceil()
                        + 12.
                })
                .unwrap_or(48.)
                .max(46.);
            let wrap = (ui.available_width() - time_width - 6.).max(22.);
            for (i, line) in self.rows.iter().enumerate() {
                let text = |bg| {
                    let mut job = message_job(p, line, bg);
                    job.wrap.max_width = wrap;
                    job.wrap.max_rows = ((space - 10.) / 14.).floor().clamp(1., 12.) as usize;
                    job
                };
                let g = ui.painter().layout_job(text(p.soft));
                let height = (g.size().y.ceil() + 10.).max(30.);
                let (r, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
                if !ui.is_rect_visible(r)
                    || (!self.manual
                        && r.top() < ui.clip_rect().top() - 4.
                        && i + 1 != self.rows.len())
                {
                    continue;
                }
                let valid = line.at >= from;
                let sense = if valid {
                    Sense::click()
                } else {
                    Sense::hover()
                };
                let hit = ui.interact(
                    r,
                    ui.scope_id().with(("message-time", line.at.to_bits(), i)),
                    sense,
                );
                let active = self.pointer_seek.as_ref().map_or_else(
                    || hit.hovered() || hit.has_focus(),
                    |seek| seek.at == line.at,
                );
                let (g, background) = if valid && active {
                    ui.painter().rect_filled(r, 6, p.soft_hover);
                    (ui.painter().layout_job(text(p.soft_hover)), p.soft_hover)
                } else {
                    (g, p.soft)
                };
                let top = (r.center().y - g.size().y * 0.5).round();
                let color = if valid {
                    w::legible_ink(w::link_ink(p), background)
                } else {
                    p.muted
                };
                let stamp_rect = ui.painter().text(
                    pos2(r.left() + time_width - 7., top + 1.),
                    Align2::RIGHT_TOP,
                    stamp(line.at),
                    w::f(w::T_HINT),
                    color,
                );
                if valid && active && (hit.hovered() || hit.has_focus()) {
                    ui.painter().line_segment(
                        [stamp_rect.left_bottom(), stamp_rect.right_bottom()],
                        egui::Stroke::new(1., color),
                    );
                }
                let cut = g.elided;
                ui.painter()
                    .galley(pos2(r.left() + time_width, top), g, p.text);
                let detail = format!("{} · {}", line.author, line.text);
                hit.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, valid, &detail));
                if valid {
                    #[cfg(debug_assertions)]
                    if i + 3 == self.rows.len() {
                        crate::selftest::usability::track(ui.ctx(), "ux-watch-reaction", hit.rect);
                    }
                    let hit = hit.on_hover_cursor(egui::CursorIcon::PointingHand);
                    let hit = if active {
                        message_hint(hit, crate::t("Перейти к этому моменту видео"), &detail, cut)
                    } else {
                        hit
                    };
                    if hit.clicked() {
                        let mouse = hit.clicked_by(egui::PointerButton::Primary);
                        if mouse && self.pointer_seek.is_some() {
                            continue;
                        }
                        if mouse && let Some(pos) = hit.interact_pointer_pos() {
                            let delay =
                                ui.ctx().options(|o| o.input_options.max_double_click_delay);
                            self.pointer_seek = Some(PointerSeek {
                                pos,
                                until: ui.input(|i| i.time) + delay,
                                at: line.at,
                            });
                            ui.ctx()
                                .request_repaint_after(std::time::Duration::from_secs_f64(delay));
                        }
                        clicked = Some(line.at);
                    }
                } else {
                    hit.on_hover_text(crate::t("Эта часть эфира уже вышла из буфера."));
                }
            }
        });
        let remaining =
            (out.content_size.y - out.inner_rect.height() - out.state.clamped_offset().y).max(0.);
        if self.manual {
            pane.add_space(4.);
            let button =
                w::button_exact(&mut pane, p, "К текущему кадру", Kind::Soft, inside.width());
            if button
                .on_hover_text(crate::t(
                    "Вернуться к текущей секунде и включить автопрокрутку.",
                ))
                .clicked()
                || remaining < 0.75
            {
                self.reset();
                ui.ctx().request_repaint();
            }
        } else if remaining > 1. {
            self.manual = true;
            ui.ctx().request_repaint();
        }
        if clicked.is_some() {
            self.reset();
        }
        clicked
    }
}

/// Allocate once, so a long name or the appearance of the scrollbar never
/// pushes the play controls or the choices below the bottom of the window.
pub(crate) fn columns(ui: &mut Ui, height: f32, chat_width: f32) -> (Ui, Ui) {
    let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let left = Rect::from_min_max(all.min, all.max - vec2(chat_width + 10., 0.));
    let right = Rect::from_min_max(all.right_top() - vec2(chat_width, 0.), all.max);
    let mut child = |r: Rect| {
        let mut pane = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(r)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        pane.set_clip_rect(ui.clip_rect().intersect(r.expand(1.)));
        pane
    };
    (child(left), child(right))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(at: f64) -> Vec<ChatLine> {
        (0..=at as usize)
            .map(|i| ChatLine::new(i as f64, "Чат", &format!("Реакция {i}"), None).unwrap())
            .collect()
    }

    #[test]
    fn player_chat_preserves_different_author_colors_and_readability() {
        let colors = [
            Color32::from_rgb(50, 210, 150),
            Color32::from_rgb(255, 170, 45),
            Color32::from_rgb(80, 175, 245),
        ];
        for (theme, _) in w::themes() {
            let pal = w::palette(theme);
            for background in [pal.soft, pal.soft_hover, pal.card, pal.sel] {
                let [a, b, c] = colors.map(|ink| author_color(ink, background));
                assert!(a != b && b != c && c != a, "{theme} {background:?}");
                for ink in [a, b, c] {
                    assert!(w::contrast_ratio(ink, background) >= 4.5, "{theme}");
                    assert_eq!(author_color(ink, background), ink);
                }
            }
        }
    }

    #[test]
    fn player_chat_refreshes_after_a_seek_and_cannot_reuse_old_entries() {
        let mut reader = Reader {
            open: true,
            ..Default::default()
        };
        reader.update(Some(15.), sample);
        assert_eq!(reader.rows.len(), 16);
        reader.manual = true;
        reader.update(Some(15.7), |_| {
            panic!("manual reading needs a stable snapshot")
        });
        reader.update(Some(16.1), |_| {
            panic!("manual reading needs a stable snapshot")
        });
        assert_eq!(reader.rows.last().unwrap().at, 15.);
        reader.update(Some(14.98), sample);
        assert!(!reader.manual);
        assert_eq!(reader.rows.last().unwrap().at, 14.);
        reader.manual = true;
        reader.update(Some(40.), sample);
        assert!(!reader.manual);
        assert_eq!(reader.rows.last().unwrap().at, 40.);
        reader.update(None, |_| panic!("no frame"));
        assert!(reader.rows.is_empty() && reader.open);
        reader.update(Some(0.), sample);
        assert_eq!(reader.rows.len(), 1);
    }

    #[test]
    fn paused_live_updates_keep_manual_reading_and_reuse_unchanged_rows() {
        let mut reader = Reader::default();
        reader.paused_live_source(1, 0.);
        reader.update(Some(15.), sample);
        reader.paused_live_source(1, 0.);
        reader.update(Some(15.), |_| panic!("unchanged chat was reloaded"));
        reader.manual = true;
        reader.paused_live_source(2, 0.);
        reader.update(Some(15.), |_| panic!("late messages moved manual reading"));
        assert!(reader.manual);
        assert_eq!(reader.rows.len(), 16);
        reader.reset();
        reader.update(Some(15.), |_| sample(14.));
        assert_eq!(reader.rows.len(), 15);
    }

    #[test]
    fn audit_chat_double_click_does_not_jump_to_a_different_row_after_rewind() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let pal = w::palette("dark");
        w::apply_style(&ctx, &pal);
        let mut view = Reader {
            open: true,
            ..Default::default()
        };
        let mut step = |time: f64, cursor: f64, y: f32, click: Option<bool>| {
            let pos = pos2(520., y);
            let mut events = vec![egui::Event::PointerMoved(pos)];
            if let Some(pressed) = click {
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                });
            }
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(724., 304.))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut to = None;
            let mut out = ctx.run_ui(input, |ui| {
                let (_, mut chat) = columns(ui, 268., 260.);
                to = view.show(
                    &mut chat,
                    &pal,
                    Some(cursor),
                    0.,
                    sample,
                    crate::clip_player::stamp,
                );
            });
            out.textures_delta.clear();
            to
        };
        for t in [1., 1.05, 1.10] {
            step(t, 20., 175., None);
        }
        step(1.15, 20., 175., Some(true));
        let to = step(1.19, 20., 175., Some(false)).unwrap();
        assert!(to < 20.);
        for t in [1.21, 1.24, 1.27] {
            step(t, to, 175., None);
        }
        step(1.31, to, 175., Some(true));
        let repeated = step(1.36, to, 175., Some(false));
        assert!(
            repeated.is_none_or(|target| target == to),
            "{to} → {repeated:?}"
        );
        step(1.38, to, 140., None);
        step(1.40, to, 140., Some(true));
        assert!(step(1.43, to, 140., Some(false)).is_some_and(|target| target < to));
        step(1.47, to, 175., None);
        step(1.52, to, 175., None);
        step(2., to, 175., None);
        step(2.05, to, 175., Some(true));
        assert!(step(2.1, to, 175., Some(false)).is_some_and(|target| target < to));
    }

    #[test]
    fn player_chat_click_keeps_the_same_target_when_a_new_message_arrives() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let pal = w::palette("dark");
        w::apply_style(&ctx, &pal);
        let mut reader = Reader {
            open: true,
            ..Default::default()
        };
        let mut frame = 0;
        let mut render = |reader: &mut Reader, sec: f64, press: Option<bool>| {
            frame += 1;
            let pos = pos2(520., 245.);
            let mut events = vec![egui::Event::PointerMoved(pos)];
            if let Some(pressed) = press {
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                });
            }
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(724., 304.))),
                time: Some(frame as f64 * 0.06),
                events,
                ..Default::default()
            };
            let mut to = None;
            let mut result = ctx.run_ui(input, |ui| {
                let (_, mut chat) = columns(ui, 268., 260.);
                to = reader.show(
                    &mut chat,
                    &pal,
                    Some(sec),
                    0.,
                    sample,
                    crate::clip_player::stamp,
                );
            });
            result.textures_delta.clear();
            to
        };
        for time in [20.7, 20.96, 21.02] {
            assert_eq!(render(&mut reader, time, None), None);
        }
        assert_eq!(reader.rows.last().unwrap().at, 20.);
        assert_eq!(render(&mut reader, 21.04, Some(true)), None);
        assert_eq!(reader.rows.last().unwrap().at, 20.);
        assert_eq!(render(&mut reader, 21.17, Some(false)), Some(20.));
        assert_eq!(render(&mut reader, 21.3, None), None);
        assert_eq!(reader.rows.last().unwrap().at, 21.);
        assert!(!reader.manual);
    }

    #[test]
    fn player_chat_scroll_is_local_and_user_can_return_to_playback() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let pal = w::palette("dark");
        w::apply_style(&ctx, &pal);
        let mut view = Reader {
            open: true,
            ..Default::default()
        };
        let mut frame = 0;
        let mut render = |view: &mut Reader, sec: f64, wheel: f32, inside: bool| {
            frame += 1;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(724., 304.))),
                time: Some(frame as f64 * 0.2),
                events: vec![egui::Event::PointerMoved(pos2(
                    if inside { 522. } else { 82. },
                    120.,
                ))],
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                ui.input_mut(|input| input.smooth_scroll_delta = vec2(0., wheel));
                let (video, mut chat) = columns(ui, 268., 260.);
                assert!(video.max_rect().right() <= chat.max_rect().left() - 9.);
                let bounds = chat.max_rect();
                assert!(
                    view.show(
                        &mut chat,
                        &pal,
                        Some(sec),
                        0.,
                        sample,
                        crate::clip_player::stamp
                    )
                    .is_none()
                );
                assert!(chat.min_rect().right() <= bounds.right() + 1.);
                assert!(chat.min_rect().bottom() <= bounds.bottom() + 1.);
            });
            out.textures_delta.clear();
        };
        render(&mut view, 20., 0., true);
        render(&mut view, 20., 0., true);
        assert!(!view.manual);
        render(&mut view, 20.3, 36., false);
        assert!(!view.manual);
        render(&mut view, 20.5, 72., true);
        assert!(view.manual);
        render(&mut view, 21., 0., true);
        assert!(view.manual);
        assert_eq!(view.rows.len(), 21);
        render(&mut view, 21.5, -800., true);
        render(&mut view, 22., 0., true);
        assert!(!view.manual);
        assert_eq!(view.rows.len(), 23);
    }
}
