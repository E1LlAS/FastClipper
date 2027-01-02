//! Keyboard focus, picking a handle, dragging and releasing are separate stages.
//! Only a completed subtitle drag reorders cues and updates selection indices.
use super::*;
impl EditorUi {
    pub(super) fn focus_timeline(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        frame: &Frame,
        pinned: Option<&Ui>,
        input: Pointer,
    ) -> bool {
        let Pointer {
            down,
            pressed,
            pointer,
            origin,
            begin,
        } = input;
        let primary = egui::PointerButton::Primary;
        let output_time = |v| frame.axis.output_time(v);
        let output_x = |v| frame.axis.output_x(v);
        let response = &frame.response;
        let rows = &frame.rows;
        let track = frame.track;
        let tt = |v| frame.axis.time(v);
        let x = |v| frame.axis.x(v);
        let scene_row = Rect::from_min_max(
            pos2(frame.axis.left, frame.bounds.bottom() - 28.),
            pos2(frame.axis.right, frame.bounds.bottom() - 4.),
        );
        let scene_hit = self.has_scene_lane()
            && origin
                .or(pointer)
                .is_some_and(|pp| frame.over_body(pp) && scene_row.contains(pp));
        use track_selection::{Object, Track};
        let actual_scenes = self.has_scene_lane();
        let selectable = response.enabled()
            && self.timeline_tools.open.is_none()
            && ui.memory(|m| m.is_above_modal_layer(response.layer_id))
            && !self.track_selection.suspended
            && !self.library.open
            && self.picking_bg.is_none()
            && ui.input(|i| i.focused);
        let row_shortcut = selectable && !ui.ctx().text_edit_focused();
        let studio_hit = self.studio_lanes(
            ui,
            p,
            frame.bounds,
            x,
            tt,
            output_x,
            output_time,
            begin && selectable && origin.or(pointer).is_some_and(|at| frame.over_body(at)),
            down,
            pointer,
            origin,
        );
        let mut focus_rows = vec![(Track::Source, track)];
        for row in rows {
            let key = Track::row(row, &self.e);
            if !focus_rows.iter().any(|(t, _)| *t == key) {
                focus_rows.push((key, row.rect));
            }
        }
        if actual_scenes {
            focus_rows.push((Track::Scenes, scene_row));
        }
        let primary_press = || {
            ui.input(|i| {
                i.events.iter().rev().find_map(|e| match e {
                    egui::Event::PointerButton {
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers,
                        ..
                    } => Some(*modifiers),
                    _ => None,
                })
            })
        };
        if selectable && pressed && (response.is_pointer_button_down_on() || response.clicked_by(primary)) {
            self.track_selection.gesture = primary_press().and_then(track_selection::selection_modifier);
        }
        let gesture = self.track_selection.gesture;
        let mut focus_target = None;
        if selectable && begin && !studio_hit
            && let Some(pp) = origin.or(pointer).filter(|pos| frame.contains(*pos)) {
            let lane_object = frame.lane(pp).and_then(|(kind, index, _)| {
                rows.iter()
                    .find(|row| row.kind == kind && (kind == Lane::Sub || row.index == Some(index)))
                    .map(|row| {
                        let key = Track::row(row, &self.e);
                        (key, key.object(index))
                    })
            });
            let range_object = frame
                .range_hit(pp.x, pp.y)
                .map(|(i, _)| (Track::Source, Object::Range(i)));
            let scene_object = (actual_scenes && (frame.over_body(pp) && scene_row.contains(pp)))
                .then(|| {
                    let at = tt(pp.x);
                    self.e
                        .scenes
                        .iter()
                        .rposition(|s| s.at <= at)
                        .map(|i| (Track::Scenes, Object::Scene(i)))
                })
                .flatten();
            let hit = range_object.or(lane_object).or(scene_object);
            let target = hit.map(|(key, _)| key).or_else(|| {
                focus_rows
                    .iter()
                    .find(|(key, rect)| {
                        rect.contains(pp)
                            && (!frame.sticky
                                || if *key == Track::Source {
                                    frame.header.contains(pp)
                                } else {
                                    frame.over_body(pp)
                                })
                    })
                    .map(|(key, _)| *key)
            });
            if target.is_some() {
                focus_target = target;
            } else {
                response.request_focus();
            }
            match gesture {
                None => self.track_selection.single(hit),
                Some(mode) if response.clicked_by(primary) => {
                    if let Some((track, obj)) = hit {
                        self.track_selection
                            .modify(mode, track, obj, &track.objects(&self.e));
                    }
                }
                Some(_) => {}
            }
            ui.ctx().request_repaint();
            }
        if actual_scenes {
            if frame.sticky
                && frame
                    .body_response
                    .hover_pos()
                    .is_some_and(|at| scene_row.contains(at))
            {
                self.lane_hint = Some(crate::t("Сцены · щелчок: перейти · перетащи границу: изменить время").into());
            }
            self.scene_lane(
                ui,
                p,
                &frame.body_response,
                scene_row,
                x,
                tt,
                begin && scene_hit && gesture.is_none(),
                down,
                pointer,
                origin,
            );
            for (i, s) in self.e.scenes.iter().enumerate() {
                let right = self.e.scenes.get(i + 1).map_or(self.e.dur, |s| s.at);
                let area =
                    Rect::from_min_max(pos2(x(s.at), scene_row.top()), pos2(x(right), scene_row.bottom()))
                        .intersect(scene_row);
                self.track_selection
                    .outline(&frame.track_painter, area, p, Object::Scene(i));
            }
        } else {
            self.scene_drag = None;
        }
        if selectable {
            self.track_selection.body = Some(response.id);
            self.track_selection.owner = None;
            for (key, area) in focus_rows {
                let row_ui: &Ui = if key == Track::Source {
                    pinned.unwrap_or(&*ui)
                } else {
                    &*ui
                };
                let row = key.access(row_ui, response.id, area);
                if focus_target == Some(key) {
                    row.request_focus();
                }
                if !row.has_focus() {
                    continue;
                }
                self.track_selection.owner = Some(row.id);
                ui.memory_mut(|m| {
                    m.set_focus_lock_filter(
                        row.id,
                        egui::EventFilter {
                            escape: true,
                            ..Default::default()
                        },
                    )
                });
                if row.gained_focus() && !row_ui.clip_rect().contains_rect(area) {
                    row_ui.scroll_to_rect(area, None);
                }
                (if !frame.sticky || key == Track::Source {
                    &frame.ruler_painter
                } else {
                    &frame.track_painter
                })
                .rect_stroke(
                    area.shrink(1.),
                    5.,
                    Stroke::new(1.25, p.text),
                    StrokeKind::Inside,
                );
                if row_shortcut
                    && gesture.is_none()
                    && self.line_drag.is_none()
                    && self.track_drag.is_none()
                    && self.scene_drag.is_none()
                    && ui.input(|i| {
                        i.events
                            .iter()
                            .any(|e| track_selection::shortcut(egui::Key::A, e))
                    })
                {
                    let ordered = key.objects(&self.e);
                    if !ordered.is_empty() {
                        let key_down = ui.input_mut(|i| {
                            let mut hit = false;
                            i.events.retain(|e| {
                                if track_selection::shortcut(egui::Key::A, e) {
                                    hit = true;
                                    false
                                } else {
                                    true
                                }
                            });
                            hit
                        });
                        if key_down {
                            self.track_selection.all(key, ordered);
                            ui.ctx().request_repaint();
                        }
                    }
                }
            }
        }
        if !down {
            self.track_selection.gesture = None;
        }

        begin && gesture.is_none() && !scene_hit && !studio_hit && self.line_drag.is_none()
    }
    pub(super) fn begin_timeline_drag(&mut self, ui: &Ui, frame: &Frame, input: Pointer) -> bool {
        let Pointer { origin, pointer, .. } = input;
        let ca = frame.axis.trim_start;
        let tt = |v| frame.axis.time(v);
        let x = |v| frame.axis.x(v);
        if let Some(pp) = origin.or(pointer).filter(|pos| frame.contains(*pos)) {
            let t = tt(pp.x);
            let on_head = frame.on_head(pp);
            let killed = (0..self.e.ranges.len()).rev().find(|&i| {
                (!frame.sticky || frame.header.contains(pp))
                    && !on_head
                    && frame.axis.span(&self.e.ranges[i]).is_some_and(|(x0, x1)| {
                        pp.distance(frame.remove_center(x0, x1)) <= 9.0
                            && (self.time_sel == Some(TimeSel::Range(i)) || frame.hot_range == Some(i))
                    })
            });
            if let Some(i) = killed {
                if frame.response.clicked() {
                    self.e.ranges.remove(i);
                    self.time_sel = None;
                }
                return false;
            }
            let sel_was = self.time_sel.take();
            let pick = frame.lane(pp);
            self.line_drag = Some(
                if (!frame.sticky || frame.header.contains(pp))
                    && (pp.y < frame.track.top() || (on_head && pp.y < frame.track.top() + 3.0))
                {
                    // На линейке даже у нулевой отметки двигается позиция, а не обрезка.
                    LineDrag::Pos
                } else if (!frame.sticky || frame.header.contains(pp)) && pp.y <= frame.track.bottom() + 3.0 {
                    let hit = frame.range_hit(pp.x, pp.y);
                    let left = (pp.x - x(ca)).abs();
                    let right = (pp.x - x(frame.axis.trim_end)).abs();
                    let prefer_trim = hit.is_none() && frame.axis.near_trim(pp.x);
                    if prefer_trim && left <= right {
                        LineDrag::A(t - ca)
                    } else if prefer_trim {
                        LineDrag::B(t - frame.axis.trim_end)
                    } else if let Some((i, mode)) = hit {
                        self.time_sel = Some(TimeSel::Range(i));
                        let rg = &self.e.ranges[i];
                        LineDrag::Range(i, mode, t - ca - if mode == 2 { rg.t1 } else { rg.t0 })
                    } else {
                        LineDrag::Pos
                    }
                } else if let Some((kind, i, mode)) = pick {
                    self.tracks_sidebar_tab = 0;
                    match kind {
                        Lane::Music => {
                            self.time_sel = Some(TimeSel::Music);
                            let Some(m) = self.e.music.as_ref() else {
                                return false;
                            };
                            let grab = if mode == 2 {
                                (m.at + m.plays()).min(frame.axis.trim_end - ca)
                            } else {
                                m.at
                            };
                            LineDrag::Music(mode, t - ca - grab)
                        }
                        Lane::Sub => {
                            let ph = &self.e.subs[i];
                            self.held_caption_rows = frame.captions.freeze();
                            self.e.layer = Some(Layer::Subs);
                            self.sub_sel = Some(i);
                            self.scroll_tools = true;
                            self.tool = 2;
                            LineDrag::Sub(i, mode, t - if mode == 2 { ph.t1 } else { ph.t0 })
                        }
                        Lane::Text | Lane::Blur => {
                            let layer = if kind == Lane::Text {
                                Layer::Text(i)
                            } else {
                                Layer::Blur(i)
                            };
                            self.select_overlay(layer);
                            let Some(time) = self.timing(layer) else {
                                return false;
                            };
                            let (a, b) = time.bounds((frame.axis.trim_end - ca).max(0.));
                            let grab = if mode == 2 { b } else { a };
                            LineDrag::Overlay(layer, mode, t - ca - grab, time)
                        }
                        Lane::Banner => {
                            let bn = &self.e.banners[i];
                            self.e.layer = Some(Layer::Banner(i));
                            self.tool = 3;
                            let grab = bn.t + self.e.shift(i) + if mode == 2 { bn.d } else { 0.0 };
                            LineDrag::Banner(i, mode, grab, pp.x as f64, frame.axis.seconds_per_px())
                        }
                    }
                } else {
                    LineDrag::Pos
                },
            );
            if let Some(d) = self.line_drag {
                self.magnet = self.drag_marks(d);
            }
            if matches!(
                self.line_drag,
                Some(LineDrag::Pos | LineDrag::A(_) | LineDrag::B(_))
            ) {
                self.time_sel = sel_was;
            }
            ui.ctx().request_repaint();
        }
        true
    }
    pub(super) fn move_timeline_drag(&mut self, ui: &Ui, frame: &Frame, input: Pointer) -> bool {
        let Pointer {
            down,
            origin,
            pointer,
            ..
        } = input;
        let output_time = |v| frame.axis.output_time(v);
        let tt = |v| frame.axis.time(v);
        let released = frame.response.drag_stopped() || !down;
        if let (Some(d), Some(pp)) = (self.line_drag, pointer) {
            let moving = matches!(
                d,
                LineDrag::Sub(_, 0, _)
                    | LineDrag::Range(_, 0, _)
                    | LineDrag::Banner(_, 0, ..)
                    | LineDrag::Overlay(_, 0, ..)
                    | LineDrag::Music(0, _)
            );
            ui.ctx().set_cursor_icon(if moving {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::ResizeHorizontal
            });
            let drag = frame.response.dragged()
                || frame.response.drag_stopped()
                || origin.is_some_and(|o| (o.x - pp.x).abs() >= 1.0);
            if drag || matches!(d, LineDrag::Pos) {
                let (now, alt) = ui.input(|i| (i.time, i.modifiers.alt));
                let shift = self.snap_delta(
                    d,
                    tt(pp.x),
                    pp.x as f64,
                    frame.axis.seconds_per_px(),
                    &frame.axis.pauses,
                    now,
                    alt,
                );
                let exact = self.magnet.engaged();
                let t = tt(pp.x) + shift;
                // На стыке сохраняем точное время второго слоя, даже для границ между сотыми.
                let value = |v: f64| if exact { v } else { (v * 100.).round() / 100. };
                match d {
                    LineDrag::A(off) => {
                        let na = (t - off).min(self.e.b - 1.0).max(0.0);
                        self.move_start(na);
                        self.scrub = Some(inserted_time(na, frame.axis.trim_start, &frame.axis.pauses));
                        self.seek_soft(na, released);
                    }
                    LineDrag::B(off) => {
                        self.e.b = (t - off).max(self.e.a + 1.0).min(self.e.dur.max(self.e.a));
                        self.scrub = Some(inserted_time(self.e.b, frame.axis.trim_start, &frame.axis.pauses));
                        self.seek_soft((self.e.b - 1.0 / 30.0).max(self.e.a), released);
                    }
                    LineDrag::Pos => {
                        let at = output_time(pp.x);
                        self.seek_timeline(at, t, released);
                    }
                    LineDrag::Range(i, mode, off) => {
                        let span = self.e.span();
                        if let Some(rg) = self.e.ranges.get_mut(i) {
                            let (at, len) = drag_interval(
                                rg.t0,
                                rg.t1,
                                mode,
                                value(t - off - frame.axis.trim_start),
                                span,
                                span,
                            );
                            rg.t0 = at;
                            rg.t1 = at + len;
                        }
                    }
                    LineDrag::Music(mode, off) => {
                        let span = self.e.span();
                        if let Some(m) = self.e.music.as_mut() {
                            let cap = if m.repeat || m.dur <= 0.0 {
                                span
                            } else {
                                (m.dur - m.from).max(0.0)
                            };
                            let end = (m.at + m.plays()).min(span);
                            let (at, len) = drag_interval(
                                m.at,
                                end,
                                mode,
                                value(t - off - frame.axis.trim_start),
                                span,
                                cap,
                            );
                            m.at = if mode == 0 && m.length.is_none() {
                                (t - off - frame.axis.trim_start).clamp(0.0, (span - 0.1).max(0.0))
                            } else {
                                at
                            };
                            if mode != 0 {
                                m.length = Some(len);
                            }
                            self.music_audio = None;
                        }
                    }
                    LineDrag::Banner(i, mode, grab, start_px, scale) => {
                        drag_banner(
                            &mut self.e,
                            i,
                            mode,
                            grab + (pp.x as f64 - start_px) * scale + shift,
                            exact,
                        );
                    }
                    LineDrag::Sub(i, mode, off) => self.drag_sub(i, mode, value(t - off)),
                    LineDrag::Overlay(layer, mode, off, initial) => {
                        let at = value(t - off - frame.axis.trim_start);
                        let span = self.e.span().max(0.);
                        let time = if matches!(layer, Layer::Text(i) if frame.bars.is_chat(Lane::Text, i)) {
                            initial.move_chat(at, span)
                        } else {
                            initial.drag(mode, at, span)
                        };
                        self.set_timing(layer, time);
                        if released {
                            self.jump_overlay(layer, mode == 2);
                        }
                    }
                }
                ui.ctx().request_repaint();
            } else if frame.response.clicked() {
                if let LineDrag::Overlay(layer, _, _, _) = d {
                    self.jump_overlay(layer, false);
                }
                if let LineDrag::Banner(i, ..) = d
                    && let Some(bn) = self.e.banners.get(i) {
                    let (at, pause) = (bn.t, bn.pause);
                    self.seek_preview(self.e.a + at);
                    if pause {
                        self.bn_hold = Some(BannerHold {
                            index: i,
                            elapsed: 0.,
                            running_since: None,
                        });
                    }
                    }
                if let LineDrag::Sub(i, _, _) = d
                    && let Some(ph) = self.e.subs.get(i) {
                    self.seek_preview(ph.t0 + 0.02);
                    }
            }
        }
        released
    }
    pub(super) fn finish_timeline_drag(&mut self, ui: &Ui) {
        self.magnet = Default::default();
        if let Some(LineDrag::Sub(index, ..)) = self.line_drag {
            self.held_caption_rows = None;
            let new_index = self.e.subs.get(index).map(|active| {
                self.e
                    .subs
                    .iter()
                    .enumerate()
                    .filter(|(i, other)| other.t0.total_cmp(&active.t0).then(i.cmp(&index)).is_lt())
                    .count()
            });
            self.e.subs.sort_by(|a, b| a.t0.total_cmp(&b.t0));
            if let Some(i) = new_index {
                self.sub_sel = Some(i);
                self.track_selection.single(Some((
                    track_selection::Track::Subs,
                    track_selection::Object::Sub(i),
                )));
            }
        }
        self.scrub = None;
        self.line_drag = None;
        ui.ctx().request_repaint();
    }
}
