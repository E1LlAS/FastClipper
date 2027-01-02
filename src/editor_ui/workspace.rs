//! Компоновка редактора и переключение между рабочими режимами.
use super::*;

impl EditorUi {
    pub fn show(&mut self, ui: &mut Ui, p: &Pal, source_dialog: bool) {
        // egui removes text focus at the beginning of the Escape frame.
        // Consume that key once so it cannot also close the surrounding view.
        if self
            .screen
            .text_focus
            .take()
            .is_some_and(|id| ui.memory(|m| m.had_focus_last_frame(id)))
            && !egui::Popup::is_any_open(ui.ctx())
        {
            ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        }
        self.show_inner(ui, p, source_dialog);
        if ui.ctx().text_edit_focused() {
            self.screen.text_focus = ui.memory(|m| m.focused());
        }
    }

    fn show_inner(&mut self, ui: &mut Ui, p: &Pal, source_dialog: bool) {
        if let Some(error) = self.player.play_error.take() {
            self.say(error);
        }
        if !self.audition_active() {
            self.audio_ab = None;
        }
        if self.audio_ab.is_some() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(100));
        }
        if self.timeline_tools.open.is_none()
            && self.picking_bg.is_some()
            && (self.picking_bg != self.sel_banner()
                || self.tool != 3
                || self.watching()
                || ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
                || ui.input(|input| input.pointer.secondary_clicked()))
        {
            self.picking_bg = None;
        }
        self.ctx = ui.ctx().clone();
        let now = ui.input(|i| i.time);
        if now - self.assets_at > 3.0 {
            self.assets_at = now;
            self.refresh_assets();
        }
        self.poll_cam();
        self.poll_camera_motion();
        self.poll_speech_trim();
        self.poll_speakers();
        self.chat.separate_source = false;
        self.chat.poll();
        self.poll_pause_search();
        self.poll_duplicate_review();
        self.poll_auto_blur();
        self.poll_studio();
        self.poll_director();
        self.poll_asset_previews();
        if self.board.is_some() {
            if source_dialog && let Some(board) = &mut self.board {
                board.suspend();
            }
            ui.add_enabled_ui(!source_dialog, |ui| self.show_board(ui, p));
            return;
        }
        self.pull_frame();
        self.sync_scene(self.player.now_pos());
        if self.player.pending_frame() {
            self.ctx
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
        if self.player.playing {
            ui.ctx().request_repaint();
        }
        if self.e.path.is_empty() {
            ui.add_space(40.0);
            ui.vertical_centered(|ui| {
                w::title(
                    ui,
                    p,
                    crate::t("Открой клип двойным нажатием в «Клипах» или «Видео»"),
                    w::T_TITLE,
                );
                ui.add_space(6.0);
                w::label(ui, p, crate::t("Или дважды кликни по клипу в списке."), w::T_TEXT, true);
            });
            return;
        }
        self.watch_fonts(now);
        self.track_selection.suspended =
            self.library.open || source_dialog || self.batch.is_some() || self.export_check.is_some();
        if self.full_window()
            && self.large_preview.is_none()
            && !self.track_selection.suspended
            && !ui.ctx().text_edit_focused()
            && !egui::Popup::is_any_open(ui.ctx())
            && self.timeline_tools.open.is_none()
            && !self.director.choosing
            && !self.director.reporting
            && ui.memory(|m| m.is_above_modal_layer(ui.layer_id()))
            && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
        {
            self.restore_window();
        }
        if !self.track_selection.suspended {
            if self.timeline_tools.open.is_none()
                && !egui::Popup::is_any_open(ui.ctx())
                && !ui.ctx().text_edit_focused()
                && self.track_selection.owns_focus(ui)
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                self.track_selection.clear();
                self.time_sel = None;
                self.e.layer = None;
                self.sub_sel = None;
                ui.ctx().request_repaint();
            }
            if self.timeline_tools.open.is_none()
                && !egui::Popup::is_any_open(ui.ctx())
                && ((self.tracks_expanded) || self.large_preview.is_some())
                && !ui.ctx().egui_wants_keyboard_input()
                && ui.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                if self.large_preview.is_some() {
                    self.preview_mode(None);
                } else {
                    self.set_tracks_expanded(false);
                }
            }
            if !self.director.choosing && !self.director.reporting {
                self.hotkeys(ui);
            }
        }
        if self.board.is_some() {
            self.show_board(ui, p);
            return;
        }
        if self.preview_only() {
            self.playback_view(ui, p);
            self.track_history(ui);
            if self.draft_at.elapsed().as_millis() >= 900 {
                self.remember_draft(false);
            }
            return;
        }
        let narrow = ui.available_width() < EDITOR_REFLOW_WIDTH;
        if !self.editor_header(ui, p, narrow) {
            return;
        }
        if self.director.running() {
            ui.horizontal(|ui| {
                self.director_controls(ui, p, true);
                self.director_status(ui, p);
            });
        } else if !self.director.report.is_empty() {
            ui.horizontal(|ui| {
                if w::button(ui, p, "Отчёт", Kind::Soft).clicked() {
                    self.director.reporting = true;
                }
                self.director_status(ui, p);
            });
        } else {
            self.director_status(ui, p);
        }
        let full = ui.available_rect_before_wrap();
        self.compact_lanes = full.height() < 650.;

        if let Some(view) = self.large_preview {
            self.large_editor(ui, p, full, view);
        } else if full.width() < EDITOR_TABBED_WIDTH {
            self.narrow_layout(ui, p, now, full);
        } else if narrow || self.tracks_expanded {
            self.expanded_tracks(ui, p, now, full, narrow);
        } else {
            self.compact_layout(ui, p, now, full);
        }
        if let Some(text) = self.lane_hint.take() {
            egui::Tooltip::always_open(
                ui.ctx().clone(),
                ui.layer_id(),
                ui.scope_id().with("lane_help"),
                egui::PopupAnchor::Pointer,
            )
            .show(|ui| {
                ui.label(text);
            });
        }
        ui.allocate_rect(full, Sense::hover());
        self.director_dialog(ui, p);
        let selecting = self.library.open && !self.library.busy();
        self.library.show(ui.ctx(), p);
        if selecting && self.library.busy() {
            self.bn_library = Some(self.banner_settings());
        }
        self.track_history(ui);
        if self.draft_at.elapsed().as_millis() >= 900 {
            self.remember_draft(false);
        }
    }

    fn compact_layout(&mut self, ui: &mut Ui, p: &Pal, now: f64, full: Rect) {
        let mut frame = ui.new_child(
            egui::UiBuilder::new()
                .scope_id(ui.scope_id().with("classic_editor"))
                .max_rect(full)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        frame.set_clip_rect(full.intersect(ui.clip_rect()));
        let vertical = full.width() >= 1010. && full.height() >= 395.;
        let show_director = !vertical
            && frame.available_width() >= w::seg_width(&frame, TOOLS) + 160.
            && self.exporting.is_none()
            && !self.director.running();
        let mut body = full;
        if vertical {
            let width = if full.width() > 1260. { 92. } else { 82. };
            let bounds = Rect::from_min_size(full.min, vec2(width, full.height()));
            let mut rail = frame.new_child(
                egui::UiBuilder::new()
                    .max_rect(bounds)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            rail.spacing_mut().item_spacing.y = 3.;
            let h = ((full.height() + 3.) / TOOLS.len() as f32 - 3.).min(70.).floor();
            if !p.glass {
                let key = rail.scope_id().with("tool_indicator");
                let index = TOOL_ORDER.iter().position(|&i|i==self.tool).unwrap_or(0) as f32;
                let head = w::glide(&rail, key.with("head"), index, 0.135);
                let tail = w::glide(&rail, key.with("tail"), index, 0.205);
                let visible = w::glide(&rail, key.with("visible"), f32::from(!self.output_options), 0.12);
                let mid = (head + tail) * 0.5;
                let y = bounds.top() + h * 0.5 + mid * (h + 3.);
                let stretch = ((head - tail).abs() * (h + 3.)).min(24.);
                let panel = Rect::from_center_size(pos2(bounds.center().x - 3., y), vec2(width - 6., h));
                rail.painter()
                    .rect_filled(panel, 10, p.sel.gamma_multiply(visible));
                rail.painter().rect_filled(
                    Rect::from_center_size(pos2(bounds.left() + 1.5, y), vec2(3., 22. + stretch)),
                    2,
                    p.accent.gamma_multiply(visible),
                );
            }
            for i in TOOL_ORDER {
                let label = TOOLS[i];
                let (r, resp) = rail.allocate_exact_size(vec2(width - 6., h), egui::Sense::click());
                let active = self.tool == i && !self.output_options;
                let glyph = w::icon_for(label).unwrap_or('\u{e3b4}');
                let tooltip = crate::t(label);
                let caption = if i == 4 { crate::t("Фон") } else { tooltip };
                resp.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::RadioButton, resp.enabled(), active, tooltip)
                });
                if p.glass {
                    let (at, color) = w::glass_nav(&rail, p, r, &resp, active);
                    w::icon_hover_for(
                        &rail,
                        at - vec2(0., 8.5),
                        glyph,
                        21.,
                        color,
                        resp.id,
                        resp.enabled() && (resp.hovered() || resp.has_focus()),
                    );
                    w::icon_label(
                        rail.painter(),
                        at + vec2(0., 12.5),
                        egui::Align2::CENTER_CENTER,
                        caption,
                        w::fb(12.),
                        color,
                    );
                } else {
                    let k = w::glide(
                        &rail,
                        resp.id.with("tool"),
                        f32::from(resp.hovered() || resp.has_focus()),
                        0.12,
                    );
                    let paint = rail.painter();
                    let down = w::press_depth(&rail, &resp);
                    if !active && k > 0. {
                        paint.rect_filled(r.shrink(down), 10, p.soft_hover.gamma_multiply(k * 0.67));
                    }
                    let color = if active || k > 0. { p.text } else { p.muted };
                    w::icon_hover_for(
                        &rail,
                        r.center() - vec2(0., 9.),
                        glyph,
                        21. + 1.8 * k - 2.5 * down,
                        color,
                        resp.id,
                        resp.enabled() && (resp.hovered() || resp.has_focus()),
                    );
                    w::icon_label(
                        paint,
                        r.center() + vec2(0., 13.),
                        egui::Align2::CENTER_CENTER,
                        caption,
                        w::fb(12.),
                        color,
                    );
                }
                if resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(tooltip)
                    .clicked()
                {
                    self.set_tool(i, now);
                }
            }
            if !p.glass {
                rail.painter().line_segment(
                    [bounds.right_top(), bounds.right_bottom()],
                    egui::Stroke::new(1., p.border),
                );
            }
            body.min.x += width + 12.;
        } else {
            if show_director {
                frame.horizontal(|ui| {
                    self.classic_tool_strip(ui, p, now);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        self.director_controls(ui, p, false)
                    });
                });
            } else {
                self.classic_tool_strip(&mut frame, p, now);
            }
            frame.add_space(5.);
            body = frame.available_rect_before_wrap().intersect(full);
        }
        let (ow, oh) = self.e.out_size();
        let [source, result, tools] = self.columns(&frame, p, body, ow >= oh);
        let draw_child = |frame: &mut Ui, name: &str, area: Rect| {
            let mut child = frame.new_child(
                egui::UiBuilder::new()
                    .scope_id(frame.scope_id().with(name))
                    .max_rect(area)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            child.set_clip_rect(area.intersect(frame.clip_rect()));
            child
        };
        let stage = source.union(result);
        let width = stage.width();
        let summary = self.time_summary_height(&frame, p);
        let gap = if stage.height() < 480. { 4. } else { 6. };
        let track_h = tracks::visible_lane_height(stage.height(), self.line_h(), !self.e.subs.is_empty());
        let combined = self.single_transport_row(&frame, p, width);
        let rows = if combined { 1. } else { 2. };
        let budget = track_h
            + rows * w::CTL_H
            + summary
            + gap * 7.
            + if self.timeline_zoom > 1.001 { w::CTL_H } else { 0. };
        let monitor = (stage.height() - budget - w::CTL_H).max(78.);
        let chat_column = self.editing_chat() && !self.hidden(0) && !self.hidden(1);
        let mut input = draw_child(&mut frame, "source", source);
        let mut output = draw_child(&mut frame, "result", result);
        for (ui, title, index) in [
            (&mut input, if chat_column {crate::t("Сообщения")} else {crate::t("Исходник")}, 0usize),
            (&mut output, crate::t("Что получится"), 1usize),
        ] {
            if self.hidden(index) {
                continue;
            }
            ui.spacing_mut().item_spacing.y = gap;
            ui.horizontal(|ui| {
                w::title(ui, p, title, w::T_HEAD);
                if index == 0 && chat_column {
                    self.chat.source_header(ui, p);
                    return;
                }
                if index == 0
                    && !show_director
                    && !self.output_options
                    && self.exporting.is_none()
                    && !self.director.running()
                {
                    self.director_controls(ui, p, false);
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if expand_monitor(ui, p, index == 0).clicked() {
                        self.preview_mode(Some(index));
                    }
                });
            });
        }
        let y = input
            .next_widget_position()
            .y
            .max(output.next_widget_position().y);
        input.add_space((y - input.next_widget_position().y).max(0.));
        output.add_space((y - output.next_widget_position().y).max(0.));
        let monitor = self.monitor_height(&frame, p, stage, y, monitor);
        if chat_column {
            self.chat.separate_source = true;
            self.chat_source(&mut input, p, monitor);
        } else if !self.hidden(0) {
            self.source_cell(&mut input, p, source.width(), monitor);
        }
        if !self.hidden(1) {
            self.result_cell(&mut output, p, result.width(), monitor, true);
        }
        let top = y + monitor + gap;
        let lanes = Rect::from_min_max(pos2(stage.left(), top), stage.max);
        let mut timeline = draw_child(&mut frame, "timeline", lanes);
        // Keep the ruler and zoom controls flush with the output monitor.
        // Egui reserves a gutter only while the whole timeline scrolls.
        timeline.spacing_mut().scroll.floating = false;
        let old_sel = self.time_sel;
        egui::ScrollArea::vertical()
            .id_salt("edvid")
            .auto_shrink([false, false])
            .show(&mut timeline, |ui| {
                ui.spacing_mut().item_spacing.y = gap;
                self.studio_tracks(ui, p, track_h, gap, summary, combined);
            });
        if old_sel != self.time_sel && self.time_sel.is_some() {
            self.output_options = false;
        }
        let mut tool = draw_child(&mut frame, "tool", tools);
        // Align the inspector card with both monitors, even at short heights.
        let panel_gap = tool.spacing().item_spacing.y;
        tool.spacing_mut().item_spacing.y = gap;
        let mut page = usize::from(self.output_options);
        if w::seg_fit(
            &mut tool,
            p,
            "inspector_section",
            &["Параметры", "Описание и экспорт"],
            &mut page,
        ) {
            self.output_options = page == 1;
        }
        tool.spacing_mut().item_spacing.y = panel_gap;
        tool.add_space((y - tool.next_widget_position().y).max(0.));
        let section = if self.output_options {
            TOOLS.len()
        } else {
            self.tool
        };
        let phase = w::glide(
            &tool,
            tool.scope_id().with("inspector_motion"),
            section as f32,
            0.175,
        );
        let fade = (phase - section as f32).abs().min(1.);
        tool.multiply_opacity(1. - 0.16 * fade);
        frame_ui::scroll_hint(&mut tool);
        egui::ScrollArea::vertical()
            .id_salt(("edtool", self.tool, self.time_sel.is_some(), self.output_options))
            .auto_shrink([false, false])
            .show(&mut tool, |ui| {
                w::glass_group(ui, p, w::panel(p), |ui| {
                    ui.set_width(ui.available_width());
                    if self.output_options {
                        self.output_controls_inner(ui, p, !show_director);
                    } else {
                        self.editor_tool(ui, p);
                    }
                })
            });
    }

    fn studio_tracks(&mut self, ui: &mut Ui, p: &Pal, track_h: f32, gap: f32, summary: f32, combined: bool) {
        let width = ui.available_width();
        if self.line_h() <= track_h {
            self.timeline_panel(ui, p, width);
        } else {
            // Reserve the header outside the scroll area so both ruler and
            // trim handles stay in the same place with a large track stack.
            let lane_width = (width - 12.).max(40.);
            let area = Rect::from_min_size(ui.cursor().min, vec2(lane_width, tracks::RULER_HEIGHT));
            let x = (area.left() + self.timeline_layout_gutter()).min(area.right() - 24.);
            let header = Rect::from_min_max(pos2(x, area.top()), area.max);
            let mut ruler = ui.new_child(
                egui::UiBuilder::new()
                    .scope_id(ui.scope_id().with("classic_pinned_ruler"))
                    .max_rect(header),
            );
            ruler.set_clip_rect(header.intersect(ui.clip_rect()));
            let (_, response) = ruler.allocate_exact_size(header.size(), Sense::click_and_drag());
            ui.painter_at(area).text(
                pos2(area.left() + 4., area.top() + 4.),
                Align2::LEFT_TOP,
                crate::t("Дорожки"),
                w::f(11.),
                p.text,
            );
            ui.advance_cursor_after_rect(area);
            egui::ScrollArea::vertical()
                .id_salt("classic_lanes")
                // Egui reserves 64 px by default even if max_height is smaller.
                // Keep the ruler and transport outside the scrolling lanes.
                .min_scrolled_height(25.)
                .max_height((track_h - tracks::RULER_HEIGHT - gap).max(25.))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    self.timeline_panel_with_ruler(
                        ui,
                        p,
                        lane_width,
                        Some(tracks::PinnedRuler {
                            ui: &mut ruler,
                            response,
                        }),
                    );
                });
        }
        self.timeline_pan(ui, p, width, false);
        self.video_transport_row(ui, p, width, combined);
        if !combined {
            self.video_actions(ui, p, width, summary);
        } else if summary > 0. {
            self.time_summary(ui, p, width, summary);
        }
    }

    pub(super) fn editor_header(&mut self, ui: &mut Ui, p: &Pal, narrow: bool) -> bool {
        // A queued job and a direct export share the same status slot. Inserting
        // another row here can flip the tool rail and hide timeline tracks.
        let active_job = self.exporting.clone().or_else(|| {
            self.clip
                .as_ref()
                .and_then(|c| self.eng.exports.progress_for(&c.id))
        });
        self.header_with_status(ui, p, narrow, active_job.as_deref(), crate::ff::editor_gpu_notice())
    }

    fn header_with_status(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        narrow: bool,
        active_job: Option<&crate::export_progress::Progress>,
        gpu_notice: Option<String>,
    ) -> bool {
        let title = self
            .clip
            .as_ref()
            .map(|clip| {
                if clip.login.trim().is_empty() {
                    clip.title.clone()
                } else {
                    format!("{} · {}", clip.login, clip.title)
                }
            })
            .unwrap_or_default();
        if self.queue.len() > 1
            && !self.library.open
            && !ui.ctx().egui_wants_keyboard_input()
            && let Some(pos) = self.queue_pos()
        {
            let n = self.queue.len();
            let to = ui.input(|i| {
                if i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft) {
                    Some((pos + n - 1) % n)
                } else if i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight) {
                    Some((pos + 1) % n)
                } else {
                    None
                }
            });
            if let Some(to) = to {
                self.queue_go(to);
                return false;
            }
        }
        let other = self.exporting.is_some() && self.clip.as_ref().is_some_and(|clip| clip.id != self.export_id);
        let mut in_title = false;
        let review = self.review_position;
        let mut resume = false;
        let title_row = |ui: &mut Ui| {
            if let Some((at, total)) = review {
                let text = crate::tf!("К отбору · {at}/{total}");
                let label = if w::button_width(ui, &text) <= ui.available_width() {
                    text.as_str()
                } else {
                    "К отбору"
                };
                let back = w::button(ui, p, label, Kind::Soft);
                #[cfg(debug_assertions)]
                crate::selftest::usability::track(ui.ctx(), "ux-chat-back-review", back.rect);
                resume = back.on_hover_text(crate::t("Сохранить черновик и продолжить с этого клипа"))
                    .clicked();
                if ui.available_width() < 36. {
                    return;
                }
            }
            let caption = |ui: &mut Ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(title.as_str())
                            .font(w::fb(w::T_HEAD))
                            .color(p.text),
                    )
                    .truncate(),
                )
                .on_hover_text(&title);
            };
            if gpu_notice.is_none()
                && let Some(job) = active_job
                && ui.available_width() >= 230.
            {
                // Hardware encoding normally has no hint row. Use the existing
                // title area and leave the export and navigation actions intact.
                let space = ui.available_width();
                if space >= 520. {
                    ui.allocate_ui_with_layout(
                        vec2((space - 390.).min(space * 0.4), w::T_HEAD),
                        egui::Layout::left_to_right(egui::Align::Center),
                        caption,
                    );
                }
                Self::export_status(ui, p, job.snapshot(), other, &title);
                in_title = true;
            } else {
                caption(ui);
            }
        };
        if narrow {
            // Use the existing title row, keeping the tool and export rows intact.
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 26.), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.favorite_menu(ui, p, true);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), title_row);
            });
            ui.horizontal_wrapped(|ui| self.editor_header_actions(ui, p, true));
        } else {
            ui.allocate_ui_with_layout(
                vec2(ui.available_width(), w::CTL_H),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    self.editor_header_actions(ui, p, narrow);
                    ui.add_space(w::GAP_S);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), title_row);
                },
            );
        }
        if resume {
            self.want_review = true;
            return false;
        }
        if let Some(job) = active_job {
            if !in_title {
                ui.horizontal(|ui| Self::export_status(ui, p, job.snapshot(), other, &title));
            }
        } else if let Some(problem) = &self.export_error
            && self.clip.as_ref().is_some_and(|c| c.id == problem.clip_id)
        {
            let color = if problem.registration_failed {
                p.text
            } else {
                p.danger
            };
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!("{}: {}", problem.title(), problem.detail))
                        .font(w::f(w::T_HINT))
                        .color(color),
                )
                .wrap(),
            );
            ui.horizontal_wrapped(|ui| {
                let (copy, queued) = w::clipboard_button(
                    ui,
                    p,
                    crate::t("Скопировать диагностику"),
                    true,
                    false,
                    || crate::diagnostics::recent().ok(),
                );
                if queued {
                    self.say(crate::t("Диагностика скопирована."));
                } else if copy.clicked() {
                    self.say(crate::t("Не удалось прочитать файл диагностики."));
                }
                if w::button(ui, p, "Скрыть ошибку", Kind::Soft).clicked() {
                    self.export_error = None;
                }
            });
        }
        if active_job.is_none()
            && let Some(notice) = gpu_notice
        {
            ui.horizontal(|ui| {
                let link = crate::t("Настройки ускорения");
                let link_font = egui::TextStyle::Body.resolve(ui.style());
                let link_w = ui.painter().layout_no_wrap(link.into(), link_font, p.text).size().x.ceil();
                let room = (ui.available_width() - link_w - ui.spacing().item_spacing.x - 4.).max(0.);
                if room > 35. {
                    let width = ui.painter().layout_no_wrap(notice.clone(), w::f(w::T_HINT), p.muted).size().x.ceil();
                    ui.allocate_ui_with_layout(
                        vec2(width.min(room), ui.spacing().interact_size.y),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.add(
                                egui::Label::new(egui::RichText::new(&notice).font(w::f(w::T_HINT)).color(p.muted))
                                    .truncate(),
                            )
                            .on_hover_text(&notice);
                        },
                    );
                }
                if ui
                    .link(link)
                    .on_hover_text(crate::t("Показать настройки видеокарты и совместимого FFmpeg"))
                    .clicked()
                {
                    crate::app::request_gpu_settings(ui.ctx());
                }
            });
        }
        ui.add_space(w::GAP_XS);
        true
    }

    pub(super) fn exported_file(&self) -> Option<&str> {
        let clip = self.clip.as_ref()?;
        if let Some(problem) = self.export_error.as_ref().filter(|e| e.clip_id == clip.id) {
            return problem.pending_output.as_deref();
        }
        self.last_saved.as_deref().or_else(|| {
            clip.edited()
                .then(|| clip.files.first().map(String::as_str))
                .flatten()
        })
    }

    fn editor_header_actions(&mut self, ui: &mut Ui, p: &Pal, narrow: bool) {
        self.screen_selector(ui, p);
        if let Some(job) = &self.exporting {
            let state = job.snapshot();
            if state.stopping || state.stage == crate::export_progress::Stage::Publish {
                w::label(
                    ui,
                    p,
                    if state.stopping {
                        crate::t("Останавливаю…")
                    } else {
                        crate::t("Завершаю…")
                    },
                    w::T_HINT,
                    true,
                );
            } else if w::button(ui, p, "Остановить экспорт", Kind::Danger)
                .on_hover_text(crate::t("Исходное видео и правки останутся."))
                .clicked()
            {
                job.cancel();
            }
        } else {
            let folder = self.store.lock().unwrap().cfg.edited_root();
            let label = crate::tf!(
                "Экспорт {}",
                self.e.output.format.extension().to_ascii_uppercase()
            );
            let picker = |ui: &mut Ui, current: &mut store::ExportFormat| {
                let (slot, arrow) = ui.allocate_exact_size(vec2(w::CTL_H, w::CTL_H), egui::Sense::click());
                w::paint_named_button_frame(ui, p, slot, &arrow, "Формат файла", Kind::Soft, true);
                let arrow = arrow.on_hover_text(crate::t("Формат файла"));
                crate::selftest::track_format_picker(ui.ctx(), arrow.rect.center());
                let popup = egui::Popup::menu(&arrow)
                    .id(egui::Id::unique("export_container_picker"))
                    .align(egui::RectAlign::BOTTOM_END)
                    .gap(5.)
                    .width(156.)
                    .frame(
                        egui::Frame::popup(ui.style())
                            .fill(p.card)
                            .inner_margin(6)
                            .corner_radius(12),
                    );
                let c = w::painted_rect(ui, p, &arrow, slot).center();
                let points = if p.glass {
                    let t = w::glass_progress(ui, arrow.id.with("format-chevron"), popup.is_open());
                    let turn = egui::emath::Rot2::from_angle(std::f32::consts::PI * t);
                    editor_chevron(ui, &arrow, 4.6, 2.3).map(|v| c + turn * v)
                } else {
                    let y = 2.5 - 5. * w::glide(ui, arrow.id.with("menu"), f32::from(popup.is_open()), 0.13);
                    editor_chevron(ui, &arrow, 5., y).map(|v| c + v)
                };
                ui.painter()
                    .add(egui::Shape::line(points.to_vec(), egui::Stroke::new(1.7, p.text)));
                popup.show(|ui| {
                    ui.set_width(144.);
                    ui.spacing_mut().item_spacing.y = 2.;
                    for format in store::ExportFormat::ALL {
                        let label = format.extension().to_ascii_uppercase();
                        let selected = *current == format;
                        let (r, response) = ui.allocate_exact_size(vec2(144., 34.), egui::Sense::click());
                        response.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::Role::RadioButton,
                                response.enabled(),
                                selected,
                                &label,
                            )
                        });
                        let hover = response.hovered() || response.has_focus();
                        let (center, ink) = if p.glass {
                            w::glass_nav(ui, p, r, &response, selected)
                        } else {
                            if selected || hover {
                                ui.painter()
                                    .rect_filled(r, 7, if hover { p.soft_hover } else { p.sel });
                            }
                            (r.center(), p.text)
                        };
                        let row = r.translate(center - r.center());
                        w::icon_label(
                            ui.painter(),
                            row.left_center() + vec2(12., 0.),
                            egui::Align2::LEFT_CENTER,
                            &label,
                            w::fb(w::T_TEXT),
                            ink,
                        );
                        if selected {
                            // This check reports the current format. It never previews a click.
                            w::icon_hover_for(
                                ui,
                                row.right_center() - vec2(18., 0.),
                                '\u{e182}',
                                17.,
                                p.text,
                                response.id,
                                false,
                            );
                        }
                        if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            *current = format;
                            ui.close();
                        }
                    }
                });
            };
            if !narrow {
                picker(ui, &mut self.e.output.format);
            }
            if w::button(ui, p, &label, Kind::Accent)
                .on_hover_text(crate::tf!(
                    "{}\n{}\nПапка экспорта · {}",
                    self.keys.hint(KeyAction::Export, crate::t("Настроить экспорт")),
                    self.keys.hint(KeyAction::Queue, crate::t("В очередь")),
                    folder.display()
                ))
                .clicked()
            {
                self.export();
            }
            if narrow {
                picker(ui, &mut self.e.output.format);
            }
            if self.exporting.is_none()
                && let Some(file) = self.available_export()
                && w::button(ui, p, "В папке", Kind::Soft)
                    .on_hover_text(crate::tf!("Показать готовый клип в Проводнике\n{file}"))
                    .clicked()
            {
                if Path::new(&file).is_file() {
                    crate::app::reveal(&file);
                } else {
                    self.say(crate::t("Файл не найден. Возможно, его переместили или удалили."));
                }
            }
        }
        match Self::history_buttons(
            ui,
            p,
            &self.keys,
            !self.undo.is_empty() || self.dirty,
            !self.redo.is_empty(),
        ) {
            Some(KeyAction::Undo) => self.undo_step(),
            Some(KeyAction::Redo) => self.redo_step(),
            _ => {}
        }
        if !narrow {
            self.favorite_menu(ui, p, false);
        }
    }

    pub(super) fn history_buttons(
        ui: &mut Ui,
        p: &Pal,
        keys: &crate::bindings::Bindings,
        undo: bool,
        redo: bool,
    ) -> Option<KeyAction> {
        let width = 2. * (w::CTL_H + 4.) + ui.spacing().item_spacing.x;
        ui.allocate_ui_with_layout(
            vec2(width, w::CTL_H),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                let back = w::button_dim(ui, p, "Отменить", Kind::Soft, undo, true)
                    .on_hover_text(keys.hint(KeyAction::Undo, crate::t("Отменить последнее действие")));
                let forward = w::button_dim(ui, p, "Вернуть", Kind::Soft, redo, true)
                    .on_hover_text(keys.hint(KeyAction::Redo, crate::t("Вернуть отменённое действие")));
                if back.clicked() && undo {
                    Some(KeyAction::Undo)
                } else if forward.clicked() && redo {
                    Some(KeyAction::Redo)
                } else {
                    None
                }
            },
        )
        .inner
    }

    fn narrow_layout(&mut self, ui: &mut Ui, p: &Pal, now: f64, full: Rect) {
        let mut frame = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("narrow_editor")
                .max_rect(full)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        frame.set_clip_rect(full.intersect(ui.clip_rect()));
        w::seg_padded(
            &mut frame,
            p,
            "narrow_pages",
            &["Монтаж", "Инструменты", "Результат"],
            &mut self.narrow_page,
            7.,
        );
        frame.add_space(w::GAP_XS);
        let page = self.narrow_page;
        if page == 0 {
            // At high zoom the timeline fills the scroll area. Playback and trim
            // buttons must remain reachable without scrolling past its tracks.
            let width = frame.available_width();
            self.video_transport(&mut frame, p, width);
            frame.add_space(w::GAP_XS);
        }
        let selection = self.time_sel;
        let width = frame.available_width();
        let pan_h = if self.timeline_zoom > 1.001 { w::CTL_H } else { 0.0 };
        let action_h = if width < 270.0 && self.audition_active() {
            w::CTL_H * 2.0
        } else {
            w::CTL_H
        };
        // At very high zoom or with many lanes, keep both action rows above
        // the scroll area instead of making them follow the entire track stack.
        let pinned = page == 0 && frame.available_height() < self.line_h() + pan_h + action_h + 18.0;
        if pinned {
            self.video_actions(&mut frame, p, width, 0.0);
            frame.add_space(w::GAP_XS);
        }
        let height = frame.available_height();
        frame_ui::scroll_hint(&mut frame);
        egui::ScrollArea::vertical()
            .id_salt(("narrow_editor_page", page))
            .auto_shrink([false, false])
            .show(&mut frame, |ui| {
                let width = ui.available_width();
                match page {
                    0 => {
                        if pinned || height < self.line_h() + 150.0 {
                            // The fixed transport and early ruler keep editing reachable
                            // before the source preview in a short viewport.
                            self.timeline_panel(ui, p, width);
                            self.timeline_pan(ui, p, width, false);
                            let summary_h = self.time_summary_height(ui, p);
                            if pinned {
                                if summary_h > 0. {
                                    self.time_summary(ui, p, width, summary_h);
                                }
                            } else {
                                self.video_actions(ui, p, width, summary_h);
                            }
                            let preview_h = (height * 0.45).clamp(72., 150.);
                            self.source_cell(ui, p, width, preview_h);
                        } else {
                            self.video_col(ui, p, width, height, false);
                        }
                        // Picking a range or music handle starts on press. Keep the timeline
                        // alive through release and only open its inspector for a click.
                        if self.time_sel.is_some()
                            && self.line_drag.is_none()
                            && (self.time_sel != selection || self.timeline_tools.clicked_item)
                        {
                            self.narrow_page = 1;
                        }
                    }
                    1 => {
                        // Frame editing may need both input handles and the final composition.
                        let mut view = self
                            .narrow_tool_view
                            .filter(|(tool, _)| *tool == self.tool)
                            .map_or(usize::from(self.tool != 0), |(_, view)| view);
                        if w::seg_padded(
                            ui,
                            p,
                            "narrow_tool_preview",
                            &["Исходный кадр", "Итоговый кадр"],
                            &mut view,
                            7.,
                        ) {
                            self.narrow_tool_view = Some((self.tool, view));
                            self.preview_mode(None);
                        }
                        let fit = (height * 0.37).clamp(105., 230.);
                        if view == 0 {
                            self.source_cell(ui, p, width, fit);
                        } else {
                            self.result_cell(ui, p, width, fit, true);
                        }
                        self.tool_panel(ui, p, now);
                    }
                    _ => {
                        w::title(ui, p, crate::t("Что получится"), w::T_HEAD);
                        self.result_cell(ui, p, width, (height * 0.56).clamp(140., 370.), true);
                        self.output_controls(ui, p);
                    }
                }
            });
    }

    fn classic_tool_strip(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        let mut selected = if self.output_options {TOOLS.len()} else {
            TOOL_ORDER.iter().position(|&id| id == self.tool).unwrap_or(0)
        };
        w::editor_tools_hover(ui, |ui| {
            let padding = (12. + (ui.available_width() - w::seg_width(ui, TOOLS)) / (2 * TOOLS.len()) as f32)
                .clamp(4., 12.);
            // The segmented control translates labels after selecting their icons.
            let mut labels = TOOL_ORDER.map(|i|TOOLS[i]);
            if ui.available_width() < w::seg_width(ui, &labels) - 16. * TOOLS.len() as f32 {
                for label in &mut labels {
                    if *label == "Фоновое видео" { *label = "Фон"; }
                }
            }
            let changed = w::seg_stationary(ui, p, "tools", &labels, &mut selected, padding);
            if changed && selected < TOOLS.len() {
                self.set_tool(TOOL_ORDER[selected], now);
            }
        });
    }

    pub(super) fn set_tracks_expanded(&mut self, expanded: bool) {
        self.tracks_expanded = expanded;
        self.blur_drag = None;
        if expanded && self.tool == BLUR_TOOL {
            self.tracks_preview = 1;
        }
        self.grab = None;
        self.out_drag = None;
        self.div_drag = None;
        self.scene_drag = None;
        self.foot_drag = None;
        self.line_drag = None;
        self.scrub = None;
        if expanded && self.tracks_preview == 0 {
            self.banner_previews.clear();
        }
    }

    fn editor_tool(&mut self, ui: &mut Ui, p: &Pal) {
        self.register_tool(ui);
        if self.time_sel.is_some() {
            self.tool_time(ui, p);
            return;
        }
        self.reveal_favorite(ui, Favorite::Panel(self.tool));
        match self.tool {
            0 => self.tool_rects(ui, p),
            1 => self.tool_texts(ui, p),
            2 => self.tool_subs(ui, p),
            3 => self.tool_banner(ui, p),
            4 => self.tool_sdvg(ui, p),
            BLUR_TOOL => self.tool_blurs(ui, p),
            CHAT_TOOL => self.tool_chat(ui, p),
            _ => self.tool_look(ui, p),
        }
    }

    pub(super) fn preview_mode(&mut self, view: Option<usize>) {
        self.large_preview = view;
        self.grab = None;
        self.out_drag = None;
        self.div_drag = None;
        self.scene_drag = None;
        self.foot_drag = None;
        self.blur_drag = None;
        self.scrub = None;
        self.line_drag = None;
        self.ctx.request_repaint();
    }

    fn enlarge_button(&mut self, ui: &mut Ui, p: &Pal, view: usize) {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if w::button(ui, p, "Увеличить превью", Kind::Soft)
                .on_hover_text(crate::t("Открыть большой кадр с инструментами справа. Esc вернёт к дорожкам."))
                .clicked()
            {
                self.preview_mode(Some(view));
            }
        });
    }

    fn tool_panel(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        w::glass_group(ui, p, w::panel(p), |ui| {
            ui.set_width(ui.available_width());
            if self.time_sel.is_none() {
                // In short panels the extra header padding used to create
                // a full-height scrollbar for just a few pixels of content.
                let gap = ui.spacing().item_spacing.y;
                let short = ui.clip_rect().height() < 475.;
                if short {
                    ui.spacing_mut().item_spacing.y = w::GAP_XS;
                }
                ui.horizontal(|ui| {
                    w::form_label(ui, p, "Инструмент", TOOL_LABEL, true);
                    egui::ComboBox::from_id_salt("expanded_tool")
                        .selected_text(crate::t(TOOLS[self.tool]))
                        .width(ui.available_width())
                        .truncate()
                        .show_combo(ui, |ui| {
                            for index in TOOL_ORDER {
                                let label = TOOLS[index];
                                if ui.fc_choice(self.tool == index, crate::t(label)).clicked() {
                                    self.set_tool(index, now);
                                    if index == BLUR_TOOL {
                                        self.tracks_preview = 1;
                                    }
                                    if self.large_preview.is_some() {
                                        self.preview_mode(Some(usize::from(index != 0)));
                                    }
                                }
                            }
                        });
                });
                ui.spacing_mut().item_spacing.y = gap;
                if !short {
                    ui.add_space(w::GAP_XS);
                }
            }
            self.editor_tool(ui, p);
        });
    }

    /// Превью меняет размер без смены клипа, масштаба дорожек и позиции просмотра.
    fn large_editor(&mut self, ui: &mut Ui, p: &Pal, full: Rect, mut view: usize) {
        let spacious = full.width() >= EDITOR_REFLOW_WIDTH;
        let w = if spacious {
            (full.width() * 0.34).clamp(320., 390.)
        } else {
            0.
        };
        let side = Rect::from_min_max(pos2(full.right() - w, full.top()), full.max);
        let main = if spacious {
            Rect::from_min_max(full.min, pos2(side.left() - 12., full.bottom()))
        } else {
            full
        };
        let layout = egui::Layout::top_down(egui::Align::Min);
        let mut screen = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("big_preview")
                .max_rect(main)
                .layout(layout),
        );
        screen.set_clip_rect(main.intersect(ui.clip_rect()));
        screen.horizontal(|ui| {
            let items = ["Исходник", "Результат"];
            let segments = w::seg_width(ui, &items);
            let room = ui.available_width() - ui.spacing().item_spacing.x;
            let back = w::button_width(ui, "К дорожкам");
            let compact = room < segments - 24. + back;
            let reserve = if compact { w::CTL_H + 4. } else { back };
            let padding = (12. + (room - reserve - segments) * 0.25).clamp(4., 12.);
            if w::seg_padded(ui, p, "big_view", &items, &mut view, padding) {
                self.preview_mode(Some(view));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::button_compact(ui, p, "К дорожкам", Kind::Soft, compact)
                    .on_hover_text(crate::t("Вернуться в редактор · Esc"))
                    .clicked()
                {
                    self.preview_mode(None);
                }
            });
        });
        let height = (screen.available_height() - w::CTL_H - screen.spacing().item_spacing.y).max(80.);
        if view == 0 {
            self.source_cell(&mut screen, p, main.width(), height);
        } else {
            self.result_cell(&mut screen, p, main.width(), height, true);
        }
        screen.horizontal(|ui| {
            let play = if self.watching() { "Пауза" } else { "Смотреть" };
            let length = self.timeline_length();
            let clock_width = Self::transport_clock_width(ui, p, length);
            let play_width = w::button_width(ui, "Смотреть").max(w::button_width(ui, "Пауза")).max(110.);
            let gap = ui.spacing().item_spacing.x;
            let button = if ui.available_width() < play_width + clock_width + 2. * gap + 84. {
                w::button_compact(ui, p, play, Kind::Accent, true)
            } else {
                w::button_exact(ui, p, play, Kind::Accent, play_width)
            };
            if button.on_hover_text(self.keys.hint(KeyAction::Play, crate::t("Смотреть или приостановить"))).clicked()
            {
                self.toggle_play();
            }
            let mut pos = self.timeline_position();
            ui.spacing_mut().slider_width = (ui.available_width() - clock_width - gap).max(36.);
            let seek = crate::w::number(
                ui,
                egui::Slider::new(&mut pos, 0.0..=length)
                    .show_value(false)
                    .smart_aim(false),
            );
            if seek.changed() || seek.drag_stopped() {
                let t = source_time(pos, self.e.a, &self.e.pauses()).clamp(0., self.e.dur);
                self.seek_timeline(pos, t, !seek.dragged());
            }
            if !seek.dragged() {
                self.scrub = None;
            }
            Self::transport_clock(ui, p, pos, length);
        });
        if !spacious {
            return;
        }
        let mut tools = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("big_tools")
                .max_rect(side)
                .layout(layout),
        );
        tools.set_clip_rect(side.intersect(ui.clip_rect()));
        frame_ui::scroll_hint(&mut tools);
        egui::ScrollArea::vertical()
            .id_salt(("big_tool", self.tool, self.time_sel.is_some()))
            .auto_shrink([false, false])
            .show(&mut tools, |ui| {
                self.tool_panel(ui, p, ui.input(|i| i.time));
            });
    }

    pub(super) fn seek_timeline(&mut self, at: f64, source: f64, released: bool) {
        self.scrub = Some(at);
        self.seek_soft(source, released);
        if !released {
            return;
        }
        // При отпускании внутри паузы оставляем на экране выбранный кадр баннера.
        for (i, bn) in self.e.banners.iter().enumerate() {
            if !bn.pause || bn.t >= self.e.span() || self.e.cut_inside(bn.t) {
                continue;
            }
            let elapsed = at - self.e.a - bn.t - self.e.shift(i);
            if (0.0..bn.d).contains(&elapsed) {
                self.bn_hold = Some(BannerHold {
                    index: i,
                    elapsed,
                    running_since: None,
                });
                break;
            }
            if (elapsed - bn.d).abs() < 1e-6 {
                self.last_hold_end = Some(source);
            }
        }
    }

    fn expanded_tracks(&mut self, ui: &mut Ui, p: &Pal, now: f64, full: Rect, reflow: bool) {
        let layout = egui::Layout::top_down(egui::Align::Min);
        let mut frame = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("expanded_tracks")
                .max_rect(full)
                .layout(layout),
        );
        frame.set_clip_rect(full.intersect(ui.clip_rect()));
        let body = frame.available_rect_before_wrap();
        let side_w = (body.width() * 0.33).clamp(340.0, 390.0);
        let show_tools = reflow || self.tracks_sidebar;
        let main_right = if show_tools {
            body.right() - side_w - w::GAP_M
        } else {
            body.right()
        };
        let main = Rect::from_min_max(body.min, pos2(main_right, body.bottom()));
        let mut editor = frame.new_child(
            egui::UiBuilder::new()
                .id_salt("expanded_tracks_body")
                .max_rect(main)
                .layout(layout),
        );
        editor.set_clip_rect(main.intersect(frame.clip_rect()));
        egui::ScrollArea::vertical()
            .id_salt("expanded_tracks_scroll")
            .auto_shrink([false, false])
            .show(&mut editor, |ui| {
                let width = ui.available_width();
                if main.height() < 560.0 {
                    ui.spacing_mut().item_spacing.y = 4.0;
                }
                let summary_h = self.time_summary_height(ui, p);
                let room = main.height() - self.line_h() - summary_h;
                let max_preview = (main.height() * 0.72).max(130.0);
                let preview_h = if let Some(ratio) = self.tracks_preview_ratio {
                    (main.height() * ratio).clamp(90.0, max_preview)
                } else {
                    let rows = 2.;
                    let zoom_row = if self.timeline_zoom > 1.001 { w::CTL_H } else { 0. };
                    (main.height() * 0.46)
                        .min(room - rows * w::CTL_H - 64. - zoom_row)
                        .max(130.0)
                };
                ui.horizontal(|ui| {
                    if w::seg(
                        ui,
                        p,
                        "expanded_tracks_preview",
                        &["Исходник", "Результат"],
                        &mut self.tracks_preview,
                    ) {
                        self.preview_mode(None);
                        self.banner_previews.clear();
                    }
                    self.enlarge_button(ui, p, self.tracks_preview);
                });
                if self.tracks_preview == 0 {
                    self.source_cell(ui, p, width, preview_h);
                } else {
                    self.result_cell(ui, p, width, preview_h, true);
                }
                let (grip, resize) = ui.allocate_exact_size(vec2(width, 10.0), Sense::drag());
                ui.painter().rect_filled(
                    Rect::from_center_size(grip.center(), vec2(38.0, 3.0)),
                    1.5,
                    if resize.hovered() || resize.dragged() {
                        p.accent
                    } else {
                        p.border
                    },
                );
                if resize.dragged() {
                    let height = (preview_h + resize.drag_delta().y).clamp(90.0, max_preview);
                    self.tracks_preview_ratio = Some(height / main.height().max(1.0));
                }
                resize
                    .on_hover_and_drag_cursor(egui::CursorIcon::ResizeVertical)
                    .on_hover_text(crate::t("Изменить высоту просмотра"));
                let selection = self.time_sel;
                self.timeline_panel(ui, p, width);
                self.timeline_pan(ui, p, width, self.timeline_zoom > 1.001);
                self.video_transport(ui, p, width);
                self.video_actions(ui, p, width, summary_h);
                if self.time_sel.is_some() && self.time_sel != selection {
                    self.tracks_sidebar_tab = 0;
                }
            });
        if show_tools {
            let side = Rect::from_min_max(pos2(main_right + w::GAP_M, body.top()), body.max);
            let mut tools = frame.new_child(
                egui::UiBuilder::new()
                    .id_salt("expanded_tracks_sidebar")
                    .max_rect(side)
                    .layout(layout),
            );
            tools.set_clip_rect(side.intersect(frame.clip_rect()));
            let panel_gap = tools.spacing().item_spacing.y;
            if main.height() < 560.0 {
                tools.spacing_mut().item_spacing.y = w::GAP_XS;
            }
            let switched = w::seg(
                &mut tools,
                p,
                "expanded_sidebar_tabs",
                &["Инструменты", "Клип"],
                &mut self.tracks_sidebar_tab,
            );
            tools.spacing_mut().item_spacing.y = panel_gap;
            if switched && self.tracks_sidebar_tab == 1 {
                self.tracks_preview = 1;
            }
            frame_ui::scroll_hint(&mut tools);
            egui::ScrollArea::vertical()
                .id_salt((
                    "expanded_sidebar_scroll",
                    self.tracks_sidebar_tab,
                    self.tool,
                    self.time_sel.is_some(),
                ))
                .auto_shrink([false, false])
                .show(&mut tools, |ui| {
                    if self.tracks_sidebar_tab == 0 {
                        self.tool_panel(ui, p, now);
                    } else {
                        self.output_controls(ui, p);
                    }
                });
        }
    }

    /// Колонка ролика: исходник с рамками, шкала времени, просмотр и громкость.
    fn video_col(&mut self, ui: &mut Ui, p: &Pal, width: f32, height: f32, with_transport: bool) {
        // Сначала резервируем шкалу, транспорт, компактные действия и время.
        // Если высоты мало, уменьшаем отступы, а затем оставляем доступную прокрутку.
        let summary_h = self.time_summary_height(ui, p);
        let zoom = self.timeline_zoom > 1.001;
        let rows = (1
            + usize::from(zoom)
            + usize::from(with_transport)
            + usize::from(width < 270.0 && self.audition_active())) as f32;
        let available = height - self.line_h() - rows * w::CTL_H - summary_h - 2.0;
        let gap = ((available - 100.0) / (rows + 2.0)).clamp(3.0, 8.0).floor();
        ui.spacing_mut().item_spacing.y = gap;
        let vh = (width * 9.0 / 16.0)
            .min(available - (rows + 2.0) * gap)
            .max(104.0);
        self.source_cell(ui, p, width, vh);
        self.timeline_panel(ui, p, width);
        self.timeline_pan(ui, p, width, false);
        if with_transport {
            self.video_transport(ui, p, width);
        }
        self.video_actions(ui, p, width, summary_h);
    }
}

#[cfg(test)]
mod export_header_tests {
    use super::*;
    use crate::editor_ui::responsive_editor_tests::test_editor;
    use crate::export_progress::Progress;

    #[test]
    fn export_progress_keeps_the_editor_at_the_same_height() {
        let mut editor = test_editor();
        editor.export_id = editor.clip.as_ref().unwrap().id.clone();
        let ctx = editor.ctx.clone();
        let p = w::palette("dark");
        w::apply_style(&ctx, &p);
        let preparing = Arc::new(Progress::default());
        let job = Arc::new(Progress::default());
        job.frames(175, 600);
        for width in [978., 1036., 1296.] {
            for notice in [None, Some("CPU")] {
                let mut baseline = None;
                for (active, direct, measured) in [
                    (false, false, false),
                    (true, false, false),
                    (true, true, false),
                    (true, false, true),
                    (true, true, true),
                    (false, false, false),
                ] {
                    let current = if measured { &job } else { &preparing };
                    editor.exporting = direct.then(|| Arc::clone(current));
                    let input = egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 480.))),
                        ..Default::default()
                    };
                    let mut y = 0.;
                    let mut out = ctx.run_ui(input, |ui| {
                        editor.header_with_status(ui, &p, false, active.then_some(current.as_ref()), notice.map(str::to_owned));
                        y = ui.available_rect_before_wrap().top();
                    });
                    out.textures_delta.clear();
                    let expected: f32 = *baseline.get_or_insert(y);
                    assert!((y - expected).abs() <= 1., "width {width}, notice {notice:?}, active {active}, direct {direct}: {y} vs {expected}");
                    let visible = |text: &str| out.shapes.iter().any(|s| {
                        matches!(&s.shape, egui::epaint::Shape::Text(t) if t.galley.text().contains(text))
                    });
                    assert_eq!(visible("29%"), measured);
                    if active && !measured {
                        assert!(visible(crate::export_progress::Stage::Prepare.title()));
                        assert!(!visible("0%") && !visible(crate::t("Уточняю время по скорости обработки…")));
                    }
                    assert_eq!(visible("CPU"), notice.is_some() && !active);
                }
            }
        }
    }
}
