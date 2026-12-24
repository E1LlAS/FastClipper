use super::*;

impl EditorUi {
    pub(super) fn has_scene_lane(&self) -> bool {
        self.e.mode == "split" && self.e.scenes.len() > 1
    }
    fn clear_frame_drag(&mut self) {
        self.grab = None;
        self.foot_drag = None;
        self.div_drag = None;
        self.shape_panel = None;
        self.make_blur();
    }
    pub(super) fn sync_scene(&mut self, at: f64) {
        if self.e.select_scene(at) {
            self.clear_frame_drag();
        }
    }
    pub(super) fn remove_selected_frame(&mut self) {
        if self.e.remove_rect() {
            self.clear_frame_drag();
            self.e.layer = None;
            self.time_sel = None;
        } else {
            self.say("В клипе должна остаться хотя бы одна рамка.");
        }
    }
    fn new_scene(&mut self, at: f64) {
        if self.e.split_scene(at) {
            self.seek_preview(at);
            self.e.layer = None;
            self.time_sel = None;
            self.clear_frame_drag();
        }
    }
    pub(super) fn frame_controls(&mut self, ui: &mut Ui, p: &Pal) {
        let n = self.e.rects.len();
        let short = n >= 3 && ui.available_width() < 410.;
        let names: Vec<_> = self
            .e
            .rects
            .iter()
            .enumerate()
            .map(|(i, f)| {
                if short && f.name != "Игра" {
                    format!("Кам. {}", i + 1)
                } else {
                    f.name.clone()
                }
            })
            .collect();
        let labels: Vec<_> = names.iter().map(String::as_str).collect();
        self.e.active = self.e.active.min(n - 1);
        let remove = n > 1;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            if w::seg_padded(
                ui,
                p,
                ("rects", &labels),
                &labels,
                &mut self.e.active,
                if n == 2 { 11. } else { 5. },
            ) {
                self.e.layer = None;
                self.time_sel = None;
                self.shape_panel = None;
            }
            ui.horizontal(|ui| {
                if n < 4 {
                    let compact =
                        ui.available_width() < w::button_width(ui, "Добавить рамку") + 48.;
                    if w::button_dim(ui, p, "Добавить рамку", Kind::Soft, true, compact).clicked()
                    {
                        self.e.add_rect();
                        self.e.layer = None;
                        self.time_sel = None;
                        self.clear_frame_drag();
                    }
                }
                let tip = if remove {
                    format!("Убрать «{}» · Del", self.e.rects[self.e.active].name)
                } else {
                    "Нужна хотя бы одна рамка".into()
                };
                if w::button_dim(ui, p, "Убрать рамку", Kind::Soft, remove, true)
                    .on_hover_text(tip)
                    .clicked()
                    && remove
                {
                    self.remove_selected_frame();
                }
            });
        });
        let at = self.player.now_pos();
        let enabled = self.e.can_split_scene(at);
        ui.horizontal_wrapped(|ui| {
            if btn_if(ui, p, "Новая сцена", Kind::Soft, enabled)
                .on_hover_text(if enabled {
                    "Скопировать рамки с этой секунды. Предыдущая сцена останется без изменений."
                } else {
                    "Поставь курсор внутри сцены, отступив от края хотя бы на один кадр."
                })
                .clicked()
                && enabled
            {
                self.new_scene(at);
            }
            if self.has_scene_lane() {
                w::label(
                    ui,
                    p,
                    &format!("{} / {}", self.e.scene + 1, self.e.scenes.len()),
                    w::T_HINT,
                    true,
                );
                let selected:Vec<_>=(0..self.e.scenes.len()).filter(|&i|
                    self.track_selection.highlight(track_selection::Object::Scene(i))).collect();
                if let Some(&first)=selected.first() {
                    let last=*selected.last().unwrap();
                    let valid=first<last && last-first+1==selected.len();
                    let keep=if selected.contains(&self.e.scene) {self.e.scene} else {first};
                    let tip=if valid {format!("Сцены {}–{}. Оставить рамки сцены {}",first+1,last+1,keep+1)}
                        else {"Выдели две или больше соседних сцен".into()};
                    if btn_if(ui,p,"Объединить",Kind::Soft,valid).on_hover_text(tip).clicked() && valid {
                        self.commit_step();
                        self.e.merge_selected(first,last,keep);
                        self.sync_scene(at);
                        self.track_selection.clear();
                        self.clear_frame_drag();
                        self.commit_step();
                    }
                } else if self.e.scene>0 && w::button(ui,p,"С предыдущей",Kind::Soft)
                    .on_hover_text("Объединить с предыдущей сценой и оставить её рамки").clicked() {
                    self.e.merge_scene();
                    self.clear_frame_drag();
                }
            } else {
                let label=if enabled {"С этого кадра"}else{"Сдвинь курсор"};
                w::label(ui,p,label,w::T_HINT,true).on_hover_text(if enabled {
                    "Начать новую сцену и изменить рамки с этого кадра."
                }else{"Поставь курсор на дорожке внутри сцены."});
            }
        });
    }

    pub(super) fn scene_lane(
        &mut self,
        ui: &Ui,
        p: &Pal,
        resp: &egui::Response,
        row: Rect,
        x: impl Fn(f64) -> f32,
        time: impl Fn(f32) -> f64,
        begin: bool,
        down: bool,
        pointer: Option<Pos2>,
        origin: Option<Pos2>,
    ) {
        let painter = ui.painter_at(row);
        let scenes = &self.e.scenes;
        let boundary = |px: f32| {
            scenes
                .iter()
                .enumerate()
                .skip(1)
                .map(|(i, s)| (i, (x(s.at) - px).abs()))
                .filter(|(_, d)| *d < 6.)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        };
        let hover = resp.hover_pos().filter(|v| row.contains(*v));
        let hot = hover.and_then(|v| boundary(v.x));
        for (i, s) in scenes.iter().enumerate() {
            let right = scenes.get(i + 1).map_or(self.e.dur, |s| s.at);
            let area = Rect::from_min_max(pos2(x(s.at), row.top()), pos2(x(right), row.bottom()))
                .intersect(row);
            if !area.is_positive() {
                continue;
            }
            let on = i == self.e.scene;
            painter.rect_filled(area, 4., if on { p.accent } else { p.soft });
            lane_label(
                &painter,
                area,
                &format!("Сцена {}", i + 1),
                if on { p.on_accent } else { p.text },
            );
            if i > 0 {
                let xx = x(s.at);
                painter.line_segment(
                    [pos2(xx, row.top()), pos2(xx, row.bottom())],
                    Stroke::new(if hot == Some(i) { 4. } else { 2. }, p.text),
                );
            }
        }
        if hover.is_some() {
            ui.ctx().set_cursor_icon(if hot.is_some() {
                egui::CursorIcon::ResizeHorizontal
            } else {
                egui::CursorIcon::PointingHand
            });
            {
                resp.clone().on_hover_text(
                    "Нажми для перехода. Потяни за границу, чтобы изменить время смены рамок.",
                );
            }
        }
        if begin && self.line_drag.is_none() && self.scene_drag.is_none() {
            if let Some(pos) = origin.or(pointer) {
                let edge = boundary(pos.x);
                self.scene_drag = edge;
                self.set_tool(0, ui.input(|i| i.time));
                if edge.is_none() {
                    self.seek_preview(time(pos.x));
                }
            }
        }
        if let Some(i) = self
            .scene_drag
            .filter(|&i| i > 0 && i < self.e.scenes.len())
        {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            if let Some(pp) = pointer {
                let lo = self.e.scenes[i - 1].at + 1. / 30.;
                let hi = self.e.scenes.get(i + 1).map_or(self.e.dur, |s| s.at) - 1. / 30.;
                if lo <= hi && (resp.dragged() || resp.drag_stopped()) {
                    self.e.scenes[i].at = time(pp.x).clamp(lo, hi);
                }
                self.seek_soft(self.e.scenes[i].at, !down);
            }
        }
        if !down {
            self.scene_drag = None;
        }
    }
}
