//! Paint in timeline order. The playhead is drawn after the drag updates
//! so it follows the pointer while the decoder prepares a new frame.
use super::*;

/// Preblend before picking ink. Comparing with the original tint misses
/// the actual light-theme chip colour, particularly in the selected state.
fn caption_colors(p: &Pal, tint: Color32, selected: bool, hover: bool) -> (Color32, Color32) {
    let strength = if selected { 1. } else if hover { 0.39 } else { 0.23 };
    let fill = w::lerp(p.card.to_opaque(), tint.to_opaque(), strength);
    (fill, w::legible_ink(p.text, fill))
}

#[test]
fn gate31_caption_contrast_in_all_solid_themes_and_speaker_colors() {
    for theme in ["light", "dark", "oled", "ny", "ny_dark"] {
        let p = w::palette(theme);
        let edit = Edit { speaker_colors: true, ..Default::default() };
        for speaker in 0..=subs::speakers::MAX {
            let [r, g, b] = crate::paint::color(edit.caption_color(speaker));
            for tint in [p.ok, Color32::from_rgb(r, g, b)] {
                for (selected, hover) in [(true, false), (false, true), (false, false)] {
                    let (fill, ink) = caption_colors(&p, tint, selected, hover);
                    assert_eq!(fill.a(), 255);
                    assert!(w::contrast_ratio(ink, fill) >= 4.5, "{theme}, {speaker}: {ink:?} / {fill:?}");
                }
            }
        }
    }
}

impl EditorUi {
    pub(super) fn draw_ruler(&mut self, ui: &Ui, p: &Pal, frame: &Frame, pinned: Option<&Ui>) -> Option<f64> {
        let output_x = |v| frame.axis.output_x(v);
        let ruler_painter = &frame.ruler_painter;
        let track = frame.track;
        let x = |v| frame.axis.x(v);
        // метки времени
        let label_space = if frame.axis.from + frame.axis.visible >= 3600.0 {
            72.0
        } else {
            56.0
        };
        let step = [
            0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0,
        ]
        .into_iter()
        .find(|s| frame.axis.pixels / (frame.axis.visible / s) >= label_space)
        .unwrap_or(7200.0);
        let mut t = (frame.axis.from / step - 1e-8).ceil() * step;
        let limits = frame.header.intersect(ruler_painter.clip_rect()).shrink2(vec2(1., 0.));
        let mut next_label_x = limits.left();
        while t <= (frame.axis.from + frame.axis.visible).min(frame.axis.duration) + 1e-6 {
            let xx = output_x(t);
            ruler_painter.line_segment(
                [pos2(xx, frame.ruler + 2.0), pos2(xx, frame.ruler + 6.0)],
                Stroke::new(1.0, p.muted),
            );
            let label = ruler_painter.layout_no_wrap(
                t_fmt(t).trim_end_matches(".0").to_string(),
                w::f(10.5),
                p.muted,
            );
            // Centre the visible digits, including custom fonts with unequal side bearings.
            let ink = label.mesh_bounds;
            let left = (xx - ink.width() * 0.5).max(limits.left()).min(limits.right() - ink.width());
            if left >= next_label_x {
                next_label_x = left + ink.width() + w::GAP_XS;
                let tx = left - ink.left();
                ruler_painter.galley(pos2(tx, frame.ruler - 1.0 - label.size().y), label, p.muted);
            }
            t += step;
        }
        let kept = Rect::from_min_max(pos2(x(self.e.a), track.top()), pos2(x(self.e.b), track.bottom()));
        if p.glass {
            w::glass_interval(ruler_painter, p, track, kept);
        } else {
            ruler_painter.rect_filled(track, CornerRadius::same(6), p.soft);
            ruler_painter.rect_filled(kept, CornerRadius::same(6), p.accent.gamma_multiply(0.85));
        }
        let mut marker_jump = None;
        for (i, &time) in self.e.markers.iter().enumerate() {
            if !time.is_finite() || !(0.0..=frame.axis.source_length).contains(&time) {
                continue;
            }
            let px = x(time);
            if px < frame.axis.left || px > frame.axis.right {
                continue;
            }
            let center = pos2(px, track.top() + 2.);
            let near = ui.input(|inp| inp.pointer.hover_pos().is_some_and(|pt| center.distance(pt) < 7.));
            let marker_ui = pinned.unwrap_or(ui);
            let phase = w::symbol_phase(
                marker_ui,
                frame.ruler_response.id.with(("marker", time.to_bits(), i)),
                near && frame.ruler_response.enabled() && marker_ui.rect_contains_pointer(frame.header),
            );
            // The point indicates an exact frame. Only extend it vertically.
            let tip = 3. + 3.4 * (std::f32::consts::PI * phase).sin().powi(2);
            ruler_painter.add(egui::Shape::convex_polygon(
                vec![
                    center - vec2(4., 4.),
                    center + vec2(4., -4.),
                    center + vec2(0., tip),
                ],
                p.text,
                Stroke::new(0.9, p.bg),
            ));
            if near {
                self.lane_hint = Some(crate::tf!(
                    "Маркер {} · {}   {}",
                    i + 1,
                    t_fmt(time),
                    self.keys.hint(KeyAction::Marker, crate::t("Снять"))
                ));
                if ui.input(|inp| inp.pointer.primary_clicked()) {
                    marker_jump = Some(time)
                }
            }
        }
        for t in sequence::boundaries(&self.e) {
            let at = x(t);
            if at > track.left() && at < track.right() {
                ruler_painter.line_segment(
                    [pos2(at, track.top()), pos2(at, track.bottom())],
                    Stroke::new(2., p.bg),
                );
            }
        }
        marker_jump
    }
    pub(super) fn draw_ranges(&self, ui: &Ui, p: &Pal, frame: &Frame, pinned: Option<&Ui>) {
        let hover_pos = frame.response.hover_pos();
        let ruler_painter = &frame.ruler_painter;
        // Show the exact source interval on hover or keyboard focus. Existing edits and
        // the playhead are painted on top, and the preview never receives pointer input.
        if let Some(range) = self.cut_preview(ui)
            && let Some((x0, x1)) = frame.axis.span(&range)
        {
            let lane = frame.track.shrink2(vec2(0., 2.));
            let preview = ruler_painter.with_clip_rect(lane);
            let interval = Rect::from_min_max(pos2(x0, lane.top()), pos2(x1, lane.bottom()));
            preview.rect_filled(interval, 2., Color32::from_black_alpha(116));
            for x in [x0 + 1., x1 - 1.] {
                preview.vline(x, lane.shrink(1.).y_range(), Stroke::new(1.7, Color32::WHITE));
            }
            if interval.width() >= 16. {
                let center = interval.center();
                preview.hline(center.x - 3.5..=center.x + 3.5, center.y, Stroke::new(1.5, Color32::WHITE));
            }
        }
        for (i, rg) in self.e.ranges.iter().enumerate() {
            let Some((x0, x1)) = frame.axis.span(rg) else {
                continue;
            };
            let gr = Rect::from_min_max(pos2(x0, frame.track.top()), pos2(x1, frame.track.bottom()));
            let on = frame.bars.selected_range == Some(i);
            let hot = frame.hot_range == Some(i);
            if rg.cut {
                ruler_painter.rect_filled(gr, CornerRadius::same(2), w::lerp(p.field, Color32::BLACK, 0.35));
                let viewport = gr.intersect(frame.header);
                let gp = ruler_painter.with_clip_rect(viewport);
                let mut sx =
                    gr.left() - gr.height() + ((viewport.left() - gr.left()) / 7.0).floor().max(0.0) * 7.0;
                while sx < viewport.right() {
                    gp.line_segment(
                        [pos2(sx, gr.bottom()), pos2(sx + gr.height(), gr.top())],
                        Stroke::new(1.0, Color32::from_white_alpha(60)),
                    );
                    sx += 7.0;
                }
            } else if rg.beep > 0.0 {
                let area = Rect::from_min_max(pos2(gr.left(), gr.center().y - 2.0), gr.max);
                ruler_painter.rect_filled(area, CornerRadius::same(2), Color32::from_rgb(255, 184, 80));
                if area.width() > 22.0 && !(on || hot) {
                    let label = if area.width() > 58.0 {
                        crate::t("Сигнал")
                    } else {
                        crate::t("Пик")
                    };
                    ruler_painter.with_clip_rect(area.intersect(frame.header)).text(
                        area.center(),
                        Align2::CENTER_CENTER,
                        label,
                        w::fb(10.0),
                        Color32::BLACK,
                    );
                }
            } else {
                let low = Rect::from_min_max(pos2(gr.left(), gr.bottom() - gr.height() * 0.4), gr.max);
                ruler_painter.rect_filled(low, CornerRadius::same(2), w::lerp(p.accent, Color32::BLACK, 0.6));
                // перечёркнутая линия звука: видно, что здесь тишина
                let c = low.center();
                if low.width() > 14.0 {
                    ruler_painter.line_segment(
                        [pos2(c.x - 5.0, c.y), pos2(c.x + 5.0, c.y)],
                        Stroke::new(1.5, Color32::from_white_alpha(170)),
                    );
                    ruler_painter.line_segment(
                        [pos2(c.x - 4.0, c.y + 3.0), pos2(c.x + 4.0, c.y - 3.0)],
                        Stroke::new(1.5, Color32::from_white_alpha(170)),
                    );
                }
            }
            // края: тонкая черта у всех, заметная ручка у выбранного и под мышью
            if on || hot {
                let mut handles = gr;
                if frame.axis.near_trim(x0) || frame.axis.near_trim(x1) {
                    handles.min.y = frame.track.top() + 8.0;
                }
                grips(
                    ruler_painter,
                    handles,
                    (x0, x1),
                    frame.axis.left,
                    frame.axis.right,
                    p.text,
                );
            } else {
                for ex in [gr.left(), gr.right()] {
                    ruler_painter.line_segment(
                        [pos2(ex, gr.top() + 3.0), pos2(ex, gr.bottom() - 3.0)],
                        Stroke::new(2.0, Color32::from_white_alpha(150)),
                    );
                }
            }
            if on {
                ruler_painter.rect_stroke(
                    gr,
                    CornerRadius::same(2),
                    Stroke::new(1.5, p.text),
                    StrokeKind::Outside,
                );
            }
            self.track_selection
                .outline(ruler_painter, gr, p, track_selection::Object::Range(i));
            // пока тянут край, над куском видно, откуда докуда он и сколько длится; иначе длина внутри куска
            let dragging_edge = matches!(self.line_drag, Some(LineDrag::Range(j, m, _)) if j == i && m != 0);
            if dragging_edge {
                let txt = crate::tf!("{:.1}–{:.1} · {:.1} с", rg.t0, rg.t1, rg.t1 - rg.t0);
                let g = ruler_painter.layout_no_wrap(txt, w::fb(10.5), p.text);
                let pr = Rect::from_center_size(
                    pos2(
                        gr.center().x.clamp(
                            frame.axis.left + g.size().x / 2.0 + 6.0,
                            frame.axis.right - g.size().x / 2.0 - 6.0,
                        ),
                        frame.track.top() - 11.0,
                    ),
                    g.size() + vec2(10.0, 4.0),
                );
                ruler_painter.rect_filled(pr, CornerRadius::same(4), p.field);
                ruler_painter.galley(pr.center() - g.size() / 2.0, g, p.text);
            } else {
                if (on || hot) && gr.width() >= 44.0 {
                    ruler_painter.text(
                        gr.center(),
                        Align2::CENTER_CENTER,
                        crate::tf!("{:.1} с", rg.t1 - rg.t0),
                        w::fb(10.5),
                        p.text,
                    );
                }
                if (on || hot)
                    && (hot || hover_pos.is_some_and(|h| h.distance(frame.remove_center(x0, x1)) < 14.0))
                {
                    let kc = frame.remove_center(x0, x1);
                    let over = hover_pos.is_some_and(|h| h.distance(kc) <= 10.0);
                    ruler_painter.circle_filled(
                        kc,
                        9.0,
                        if over {
                            Color32::from_rgb(0xe5, 0x48, 0x4d)
                        } else {
                            Color32::from_rgb(0x2a, 0x2a, 0x2e)
                        },
                    );
                    // тонкий светлый ободок: на тёмной шкале тёмный кружок без него теряется
                    ruler_painter.circle_stroke(
                        kc,
                        9.0,
                        Stroke::new(1.0, Color32::from_white_alpha(if over { 0 } else { 110 })),
                    );
                    w::icon_hover_for(
                        pinned.unwrap_or(ui),
                        kc,
                        '\u{e4f6}',
                        12.,
                        Color32::WHITE,
                        frame.response.id.with(("remove-range", i)),
                        frame.response.enabled() && over,
                    );
                    if over {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                }
            }
        }
    }
    pub(super) fn timeline_hints(&mut self, ui: &Ui, frame: &Frame) {
        let hover_pos = frame.response.hover_pos();
        let output_x = |v| frame.axis.output_x(v);
        if let Some(h) = hover_pos.filter(|h| !self.has_scene_lane() || h.y < frame.bounds.bottom() - 28.) {
            let mode = frame
                .hot
                .map(|(_, _, m)| m)
                .or_else(|| frame.range_hit(h.x, h.y).map(|(_, m)| m));
            let trim = (!frame.sticky || frame.header.contains(h))
                && !frame.on_head(h)
                && h.y >= frame.track.top()
                && h.y <= frame.track.bottom() + 3.0
                && frame.axis.near_trim(h.x);
            let chat = frame.hot.is_some_and(|(kind, i, _)| frame.bars.is_chat(kind, i));
            let (cursor, help) = if chat {
                (egui::CursorIcon::Grab, crate::t("Перетащи всю группу сообщений"))
            } else if mode == Some(0) {
                (
                    egui::CursorIcon::Grab,
                    crate::t("Тяни за середину, чтобы сдвинуть фрагмент"),
                )
            } else if mode.is_some() {
                (
                    egui::CursorIcon::ResizeHorizontal,
                    crate::t("Тяни край, чтобы изменить длину"),
                )
            } else if trim {
                (egui::CursorIcon::ResizeHorizontal, crate::t("Тяни за ручку обрезки клипа"))
            } else {
                (
                    egui::CursorIcon::ResizeHorizontal,
                    crate::t("Нажми или тяни для перемотки. Ctrl+колесо меняет масштаб."),
                )
            };
            if self.line_drag.is_none() {
                let over_x = frame.hot_range.is_some_and(|i| {
                    frame
                        .axis
                        .span(&self.e.ranges[i])
                        .is_some_and(|(x0, x1)| h.distance(frame.remove_center(x0, x1)) <= 9.0)
                }) && (h.y < frame.header.top() + 11.0
                    || (h.x - output_x(self.timeline_position())).abs() > 7.0);
                let label = frame.hot.and_then(|(kind, i, _)| {
                    let path = match kind {
                        Lane::Text => return Some(self.e.texts.get(i)?.text.clone()),
                        Lane::Sub => return Some(self.e.visible_caption(self.e.subs.get(i)?).into_owned()),
                        Lane::Blur => return Some(crate::tf!("Размытие · область {}", i + 1)),
                        Lane::Banner => &self.e.banners.get(i)?.path,
                        Lane::Music => &self.e.music.as_ref()?.path,
                    };
                    Some(media_label(Path::new(path), true))
                });
                if over_x {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    if frame.sticky {
                        self.lane_hint = Some(crate::t("Убрать отметку и вернуть фрагмент").into());
                    } else {
                        frame
                            .body_response
                            .clone()
                            .on_hover_text(crate::t("Убрать отметку и вернуть фрагмент"));
                    }
                } else {
                    ui.ctx().set_cursor_icon(cursor);
                    if frame.sticky {
                        let action = if mode == Some(0) {
                            crate::t("Перетащи · Alt: без привязки")
                        } else if mode.is_some() || trim {
                            crate::t("Потяни край · Alt: без привязки")
                        } else {
                            crate::t("Щелчок: перемотка · Ctrl+колесо: масштаб")
                        };
                        self.lane_hint = Some(label.map_or_else(
                            || action.into(),
                            |name| format!("{action}  ·  {}", name.replace(['\r', '\n'], " ")),
                        ));
                    } else {
                        let mut hint =
                            label.map_or_else(|| help.to_owned(), |name| format!("{name}\n{help}"));
                        if mode.is_some() || trim {
                            hint.push_str(crate::t("\nКрая притягиваются к другим дорожкам. Для движения без привязки держи Alt до отпускания мыши."));
                        }
                        frame.body_response.clone().on_hover_text(hint);
                    }
                }
            }
        }
    }
    pub(super) fn draw_lanes(&self, p: &Pal, frame: &Frame) {
        self.draw_timeline_audio(p, frame);
        self.draw_text_and_masks(p, frame);
        self.draw_graphics_and_captions(p, frame);
        self.draw_trim_handles(p, frame);
    }
    pub(super) fn draw_timeline_audio(&self, p: &Pal, frame: &Frame) {
        let hovered = |row: Lane, i: usize| frame.hot.is_some_and(|(kind, j, _)| kind == row && i == j);
        let lane_m = frame.row_rect(Lane::Music, Some(0));
        let track_painter = &frame.track_painter;
        // дорожка аудио
        if let Some(m) = &self.e.music {
            if p.glass {
                w::paint_control_surface(track_painter, lane_m, p, 6);
            } else {
                track_painter.rect_filled(lane_m, CornerRadius::same(6), p.soft.gamma_multiply(0.55));
            }
            let (x0, x1) = frame.bars.audio[0];
            let mr = Rect::from_min_max(pos2(x0, lane_m.top() + 3.0), pos2(x1, lane_m.bottom() - 3.0));
            let col = Color32::from_rgb(0x2e, 0xc4, 0xb6);
            let on = frame.bars.selected_audio.is_some();
            if p.glass {
                w::glass_piece(track_painter, p, mr, 5., if on { 1. } else { 0.22 }, Some(col));
            } else {
                track_painter.rect_filled(
                    mr,
                    CornerRadius::same(4),
                    col.gamma_multiply(if on { 0.75 } else { 0.45 }),
                );
                track_painter.rect_filled(
                    Rect::from_min_max(mr.min, pos2(mr.left() + 4.0, mr.bottom())),
                    CornerRadius::same(2),
                    col,
                );
            }
            let name = Path::new(&m.path)
                .file_stem()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default();
            lane_label(track_painter, mr, &name, p.text);
            if on {
                track_painter.rect_stroke(
                    mr,
                    CornerRadius::same(4),
                    Stroke::new(1.5, p.text),
                    StrokeKind::Outside,
                );
            }
            if on || hovered(Lane::Music, 0) {
                grips(
                    track_painter,
                    mr,
                    frame.bars.audio[0],
                    frame.axis.left,
                    frame.axis.right,
                    p.text,
                );
            }
            self.track_selection
                .outline(track_painter, mr, p, track_selection::Object::Music);
        }
    }
    pub(super) fn draw_text_and_masks(&self, p: &Pal, frame: &Frame) {
        let hovered = |row: Lane, i: usize| frame.hot.is_some_and(|(kind, j, _)| kind == row && i == j);
        let track_painter = &frame.track_painter;
        let mut drew_auto = false;
        for row in frame
            .rows
            .iter()
            .filter(|r| r.kind != Lane::Blur || r.index != frame.bars.selected_blur)
            .chain(
                frame
                    .rows
                    .iter()
                    .filter(|r| r.kind == Lane::Blur && r.index == frame.bars.selected_blur),
            )
        {
            let lane = row.rect;
            if row.kind == Lane::Music {
                continue;
            }
            let auto = row.kind == Lane::Blur && row.index.is_some_and(|i| self.e.blurs[i].auto);
            if !auto || !drew_auto {
                if p.glass {
                    w::paint_control_surface(track_painter, lane, p, 6);
                } else {
                    track_painter.rect_filled(lane, 6., p.soft.gamma_multiply(0.55));
                }
            }
            drew_auto |= auto;
            let Some(i) = row.index else {
                let name = match row.kind {
                    Lane::Text => crate::t("надписи"),
                    Lane::Banner => crate::t("медиа"),
                    _ => continue,
                };
                track_painter.text(
                    lane.left_center() + vec2(8., 0.),
                    Align2::LEFT_CENTER,
                    name,
                    w::f(11.),
                    p.muted,
                );
                continue;
            };
            let (ends, sel, col, name) = match row.kind {
                Lane::Text => (
                    frame.bars.texts[i],
                    frame.bars.selected_text,
                    Color32::from_rgb(0x5a, 0xa9, 0xff),
                    self.e.texts[i].text.clone(),
                ),
                Lane::Blur if auto => (
                    frame.bars.blurs[i],
                    frame.bars.selected_blur,
                    if self.e.blurs[i].review {
                        Color32::from_rgb(255, 176, 65)
                    } else {
                        w::mark(p)
                    },
                    "18+".into(),
                ),
                Lane::Blur => (
                    frame.bars.blurs[i],
                    frame.bars.selected_blur,
                    Color32::from_rgb(0xba, 0x88, 0xff),
                    crate::tf!("Размытие {}", i + 1),
                ),
                _ => continue,
            };
            let (x0, x1) = ends;
            if x1 < frame.axis.left || x0 > frame.axis.right {
                continue;
            }
            let rect = Rect::from_min_max(pos2(x0, lane.top() + 3.), pos2(x1, lane.bottom() - 3.));
            let on = sel == Some(i);
            if p.glass {
                w::glass_piece(track_painter, p, rect, 5., if on { 1. } else { 0.22 }, Some(col));
            } else {
                track_painter.rect_filled(
                    rect,
                    4.,
                    if on {
                        w::lerp(p.soft, col, 0.64)
                    } else {
                        col.gamma_multiply(0.32)
                    },
                );
                track_painter.rect_filled(
                    Rect::from_min_max(rect.min, pos2(rect.left() + 4., rect.bottom())),
                    2.,
                    col,
                );
            }
            lane_label(track_painter, rect, &name, p.text);
            if on {
                track_painter.rect_stroke(rect, 4., Stroke::new(1.5, p.text), StrokeKind::Outside);
            }
            if (on || hovered(row.kind, i)) && !frame.bars.is_chat(row.kind, i) {
                grips(
                    track_painter,
                    rect,
                    ends,
                    frame.axis.left,
                    frame.axis.right,
                    p.text,
                );
            }
            self.track_selection.outline(
                track_painter,
                rect,
                p,
                track_selection::Track::row(row, &self.e).object(i),
            );
        }
    }
    pub(super) fn draw_graphics_and_captions(&self, p: &Pal, frame: &Frame) {
        let hovered = |row: Lane, i: usize| frame.hot.is_some_and(|(kind, j, _)| kind == row && i == j);
        let track_painter = &frame.track_painter;
        let lane_s = frame.row_rect(Lane::Sub, None);
        // баннеры
        for (i, bn) in self.e.banners.iter().enumerate() {
            let lane_b = frame.row_rect(Lane::Banner, Some(i));
            let (x0, x1) = frame.bars.banners[i];
            let br = Rect::from_min_max(pos2(x0, lane_b.top() + 3.0), pos2(x1, lane_b.bottom() - 3.0));
            let media = if bn.pause {
                Color32::from_rgb(0xff, 0x7a, 0x59)
            } else {
                Color32::from_rgb(0xf5, 0xc5, 0x42)
            };
            let ink = if p.glass {
                w::glass_piece(
                    track_painter,
                    p,
                    br,
                    5.,
                    if frame.bars.selected_banner == Some(i) {
                        1.
                    } else {
                        0.22
                    },
                    Some(media),
                );
                p.text
            } else {
                track_painter.rect_filled(br, CornerRadius::same(4), media);
                Color32::from_rgb(40, 24, 10)
            };
            let name = media_label(Path::new(&bn.path), false);
            lane_label(track_painter, br, &name, ink);
            if frame.bars.selected_banner == Some(i) {
                track_painter.rect_stroke(
                    br,
                    CornerRadius::same(4),
                    Stroke::new(1.5, p.text),
                    StrokeKind::Outside,
                );
            }
            if frame.bars.selected_banner == Some(i) || hovered(Lane::Banner, i) {
                grips(
                    track_painter,
                    br,
                    frame.bars.banners[i],
                    frame.axis.left,
                    frame.axis.right,
                    p.text,
                );
            }
            self.track_selection
                .outline(track_painter, br, p, track_selection::Object::Banner(i));
        }
        // фразы субтитров: середину тянут, чтобы сдвинуть, края — чтобы растянуть
        let hover = frame.body_response.hover_pos();
        for (i, ph) in self.e.subs.iter().enumerate() {
            let sr = frame.captions.rect(i, lane_s, frame.bars.subtitles[i]);
            let on = frame.bars.selected_sub == Some(i);
            let hot = hover.is_some_and(|h| sr.expand(2.0).contains(h));
            let tint = if self.e.speaker_colors && ph.speaker > 0 {
                let [r, g, b] = crate::paint::color(self.e.caption_color(ph.speaker));
                Color32::from_rgb(r, g, b)
            } else {
                p.ok
            };
            let ink = if p.glass {
                w::glass_piece(
                    track_painter,
                    p,
                    sr,
                    5.,
                    if on {
                        1.
                    } else if hot {
                        0.54
                    } else {
                        0.16
                    },
                    Some(tint),
                );
                p.text
            } else {
                let (fill, ink) = caption_colors(p, tint, on, hot);
                track_painter.rect_filled(sr, CornerRadius::same(5), fill);
                ink
            };
            if track_painter.clip_rect().intersects(sr) {
                lane_label(track_painter, sr, &self.e.caption_label(ph), ink);
            }
            if on {
                track_painter.rect_stroke(
                    sr,
                    CornerRadius::same(5),
                    Stroke::new(1.5, p.text),
                    StrokeKind::Outside,
                );
            }
            if on || hovered(Lane::Sub, i) {
                grips(
                    track_painter,
                    sr,
                    frame.bars.subtitles[i],
                    frame.axis.left,
                    frame.axis.right,
                    ink,
                );
            }
            self.track_selection
                .outline(track_painter, sr, p, track_selection::Object::Sub(i));
        }
    }
    pub(super) fn draw_trim_handles(&self, p: &Pal, frame: &Frame) {
        let x = |v| frame.axis.x(v);
        for t in [frame.axis.trim_start, frame.axis.trim_end] {
            let edge = x(t);
            let overlap = self
                .e
                .ranges
                .iter()
                .filter_map(|rg| frame.axis.span(rg))
                .any(|(a, b)| edge >= a - 10.0 && edge <= b + 10.0);
            let bottom = if overlap {
                frame.track.top() + 8.0
            } else {
                frame.track.bottom() + 3.0
            };
            let grip = Rect::from_min_max(
                pos2(edge - 4.5, frame.track.top() - 3.0),
                pos2(edge + 4.5, bottom),
            );
            frame
                .ruler_painter
                .rect_filled(grip, CornerRadius::same(3), p.text);
            let delta = vec2(0.0, if overlap { 2.5 } else { 5.0 });
            let stroke = Stroke::new(1.3, w::legible_ink(p.card, p.text));
            // The seek line often coincides with the left trim point.
            // Keep both handles readable even when its centre is covered.
            for x in [-2.1, 2.1] {
                let centre = grip.center() + vec2(x, 0.);
                frame
                    .ruler_painter
                    .line_segment([centre - delta, centre + delta], stroke);
            }
        }
    }
    pub(super) fn draw_playhead(&self, ui: &Ui, p: &Pal, frame: &Frame) {
        let header = frame.header;
        let output_x = |v| frame.axis.output_x(v);
        let ruler_painter = &frame.ruler_painter;
        let ruler = frame.ruler;
        // Рисуем указатель уже с новой координатой, пока декодер готовит кадр.
        let pos = self.timeline_position();
        let line_end = if self.has_scene_lane() || self.studio_lane_count() > 0 {
            frame.bounds.bottom() - 4.
        } else {
            frame
                .rows
                .last()
                .map_or(frame.track.bottom(), |row| row.rect.bottom())
        };
        let px = output_x(pos);
        if frame.sticky {
            let paint_line = |painter: &egui::Painter, points| {
                painter.line_segment(points, Stroke::new(4.0, Color32::from_gray(15)));
                painter.line_segment(points, Stroke::new(2.0, Color32::from_rgb(255, 230, 223)));
            };
            paint_line(ruler_painter, [pos2(px, ruler - 2.0), pos2(px, header.bottom())]);
            paint_line(
                &frame.track_painter,
                [pos2(px, frame.body.top()), pos2(px, line_end)],
            );
        } else {
            ruler_painter.line_segment(
                [pos2(px, ruler - 2.0), pos2(px, line_end)],
                Stroke::new(2.0, p.live),
            );
        }
        // Головка ниже меток, зона захвата включает всю линейку.
        let head = Rect::from_min_max(
            pos2(px - 7.0, header.top() + 11.0),
            pos2(px + 7.0, header.top() + 17.0),
        );
        ruler_painter.rect_filled(head, CornerRadius::same(4), p.live);
        ruler_painter.add(egui::Shape::convex_polygon(
            vec![
                pos2(px - 7.0, header.top() + 15.0),
                pos2(px + 7.0, header.top() + 15.0),
                pos2(px, header.top() + 22.0),
            ],
            p.live,
            if frame.sticky {
                Stroke::new(1.0, Color32::from_rgb(255, 230, 223))
            } else {
                Stroke::NONE
            },
        ));
        frame
            .ruler_response
            .widget_info(|| egui::WidgetInfo::slider(frame.ruler_response.enabled(), pos, RULER_KEYS));
        if frame.ruler_focused {
            ruler_painter.rect_stroke(
                frame.ruler_rect.shrink(1.0),
                CornerRadius::same(4),
                Stroke::new(1.5, p.text),
                egui::StrokeKind::Inside,
            );
        }
        if self.scrub.is_some() || frame.ruler_focused {
            if self.scrub.is_some() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            // Точное время рядом с головкой, в том числе при покадровом перемещении.
            let stamp = if frame.ruler_focused {
                w::time_label(pos, 3)
            } else {
                t_fmt(pos)
            };
            let g = ruler_painter.layout_no_wrap(stamp, w::fb(11.0), p.text);
            let side = if px + 12.0 + g.size().x + 10.0 < frame.axis.right {
                1.0
            } else {
                -1.0
            };
            let pr = Rect::from_center_size(
                pos2(px + side * (12.0 + g.size().x / 2.0 + 5.0), header.top() + 9.0),
                g.size() + vec2(10.0, 4.0),
            );
            if (frame.axis.left - 0.5..=frame.axis.right + 0.5).contains(&px) {
                ruler_painter.rect_filled(pr, CornerRadius::same(4), p.field);
                ruler_painter.galley(pr.center() - g.size() / 2.0, g, p.text);
            }
        }
        if frame
            .ruler_response
            .hover_pos()
            .is_some_and(|hover| frame.ruler_rect.contains(hover))
        {
            frame.ruler_response.clone().on_hover_text(RULER_KEYS);
        }
        if let Some(at) = self.line_drag.and_then(|d| self.snap_guide(d)) {
            let at = output_x(at);
            let ink = Color32::from_rgb(90, 233, 227);
            if frame.sticky {
                ruler_painter.line_segment(
                    [pos2(at, ruler + 5.), pos2(at, header.bottom())],
                    Stroke::new(1.5, ink),
                );
                frame.track_painter.line_segment(
                    [pos2(at, frame.body.top()), pos2(at, line_end)],
                    Stroke::new(1.5, ink),
                );
                ruler_painter.circle_filled(pos2(at, ruler + 5.), 3., ink);
                frame
                    .track_painter
                    .circle_filled(pos2(at, line_end - 2.), 3., ink);
            } else {
                ruler_painter.line_segment([pos2(at, ruler + 5.), pos2(at, line_end)], Stroke::new(1.5, ink));
                for y in [ruler + 5., line_end - 2.] {
                    ruler_painter.circle_filled(pos2(at, y), 3., ink);
                }
            }
        }
    }
}
