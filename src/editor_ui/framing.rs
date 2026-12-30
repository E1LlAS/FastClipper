//! Portrait framing is local to the selected shot. Only the aspect picker
//! changes the output canvas for the whole clip.
use super::*;

impl EditorUi {
    pub(super) fn framing_controls(&mut self, ui: &mut Ui, p: &Pal) {
        let formats = ["9:16", "16:9", crate::t("По рамке")];
        let mut format = match self.e.mode.as_str() { "wide" => 1, "frame" => 2, _ => 0 };
        ui.horizontal_wrapped(|ui| {
            let title = ui.painter().layout_no_wrap(crate::t("Вид клипа").into(), w::fb(w::T_TEXT), p.muted);
            if title.size().x + w::seg_width(ui,&formats) - 18. + w::CTL_H + 4. + 2. * ui.spacing().item_spacing.x <= ui.available_width() {
                ui.label(egui::RichText::new(crate::t("Вид клипа")).font(w::fb(w::T_TEXT)).color(p.muted))
                    .on_hover_text(crate::t("Формат всего клипа. В 9:16 вид и положение кадра можно менять по сценам."));
            }
            if w::seg_stationary(ui, p, "canvas_aspect", &formats, &mut format, 9.) {
                self.commit_step();
                match format {
                    1 => self.e.set_framing("wide"),
                    2 => self.e.set_framing("frame"),
                    _ => self.e.restore_portrait(),
                }
                self.sync_scene(self.player.now_pos());
                self.clear_frame_drag();
                self.commit_step();
                if !self.e.blurs.is_empty() { self.say(crate::t("Проверь положение размытия после смены формата.")); }
            }
            if w::button_dim(ui,p,"Сбросить",Kind::Soft,true,true)
                .on_hover_text(crate::t("Вернуть начальную геометрию текущего вида. Остальные сцены сохранят свои рамки.")).clicked() {
                self.commit_step();
                self.e.reset_framing();
                self.clear_frame_drag();
                self.commit_step();
            }
        });
        if self.e.portrait_canvas() {
            let available = ui.available_width();
            let columns = if available >= 228. {2} else {1};
            let cw = ((available - 8.*(columns-1) as f32)/columns as f32).floor();
            for row in MODES.chunks(columns) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.;
                    for &(name, key) in row {
                        let on = self.e.mode == key;
                        if mode_button(ui,p,name,key,on,cw).on_hover_text(edit::hint(key)).clicked() && !on {
                            self.commit_step();
                            self.e.set_framing(key);
                            self.clear_frame_drag();
                            self.commit_step();
                        }
                    }
                });
            }
            self.scene_controls(ui,p);
        }

        if self.e.mode == "split" {
            if self.e.rects.is_empty() { self.e.default_rects(); }
            self.frame_controls(ui,p);
            ui.horizontal_wrapped(|ui| {
                let active = self.e.rects.get(self.e.active).filter(|r| r.name.starts_with("Камера"))
                    .or_else(|| self.e.rects.iter().find(|r| r.name.starts_with("Камера"))).map(|r| r.rect);
                if let Some(camera) = active && w::button(ui,p,"Лицо крупно",Kind::Soft)
                    .on_hover_text(crate::t("Заполнить кадр выбранной камерой. Рамку можно уточнить на исходнике.")).clicked() {
                    self.commit_step();
                    self.e.set_framing("crop");
                    self.e.crop = Some(self.e.portrait_crop(camera));
                    self.e.set_placement(0,None);
                    self.e.shape = FrameShape::Rect;
                    self.clear_frame_drag();
                    self.commit_step();
                }
                if self.e.mode=="split" && self.e.rects.len()>1 {
                    let centered = self.e.center_stack && !self.e.manual_layout();
                    if w::button(ui,p,"По центру",if centered { Kind::Accent } else { Kind::Soft })
                        .on_hover_text(crate::t("Центрировать рамки только в этой сцене и сбросить их масштаб. Повторное нажатие отключает выравнивание.")).clicked() {
                        self.commit_step();
                        self.e.localize_framing();
                        self.e.center_stack = !centered;
                        for frame in &mut self.e.rects {frame.placement=None;}
                        self.commit_step();
                    }
                }
            });
        }
        if self.e.has_edge_background() {
            let mut blur = self.e.edges.blurred();
            if w::check(ui,p,&mut blur,"Размывать края")
                .on_hover_text(crate::t("Если выключить, вокруг кадра останутся чёрные поля. Размер и положение видео сохранятся."))
                .changed() {
                self.commit_step();
                self.e.set_blurred_edges(blur);
                self.make_blur();
                self.commit_step();
            }
        }
        let id = ui.scope_id().with("framing_extras");
        let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        if self.guide.reveal_camera() {
            open = true;
            ui.data_mut(|d| d.insert_temp(id, true));
        }
        let busy = self.cam_job.is_some() || self.motion_job.is_some();
        let state = if busy {crate::t("Идёт анализ")} else if !self.e.studio.follows.is_empty() || !self.e.studio.cutouts.is_empty() {crate::t("В клипе")} else {""};
        if frame_ui::section(ui,p,crate::t("Камера и эффекты"),state,open || busy)
            .on_hover_text(crate::t("Поиск вебки, ключевые кадры, автокадрирование и удаление фона")).clicked() {
            open = !open;
            ui.data_mut(|d| d.insert_temp(id,open));
        }
        if open || busy { self.camera_tools(ui,p); }
    }

    fn camera_tools(&mut self, ui: &mut Ui, p: &Pal) {
        ui.horizontal_wrapped(|ui| {
            let eligible = self.e.size.0 > self.e.size.1 && self.cam_job.is_none();
            if btn_if(ui, p, crate::t("Найти вебку и игру"), Kind::Soft, eligible)
                .on_hover_text(crate::t("Заново определить рамки в горизонтальном исходнике")).clicked() && eligible
            {
                self.start_cam(&self.e.path.clone(), true);
            }
            ui.add_enabled(self.cam_job.is_none(), |ui: &mut Ui| {
                w::check(ui,p,&mut self.cam_each_frame,"Покадрово")
            }).on_hover_text(crate::t("По кнопке проверит каждый кадр от начала до конца выделенного отрезка и заменит сцены рамок. Можно отменить через Ctrl+Z."));
            if let Some(percent)=self.cam_job.as_ref().and_then(|j|j.progress.as_ref()).map(|m|m.load(Ordering::Relaxed)) {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
                if w::button(ui,p,&crate::tf!("Остановить · {percent}%"),Kind::Soft).clicked(){
                    self.cam_job=None;
                    self.say(crate::t("Поиск остановлен. Рамки не изменились."));
                }
            }
        });
        if self.e.mode=="split" || self.motion_job.is_some() { self.camera_motion_controls(ui,p); }
        self.camera_studio(ui,p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> EditorUi {
        let ctx=egui::Context::default();
        w::setup_fonts(&ctx);
        let store=Arc::new(std::sync::Mutex::new(store::Store { cfg: Default::default(), clips: vec![] }));
        let mut ed=EditorUi::new(store.clone(),Engine::new(store,crossbeam_channel::unbounded().0),ctx);
        ed.e.dur=10.;
        ed.e.b=10.;
        ed.e.size=(1920,1080);
        ed
    }

    #[test]
    fn late_single_camera_result_cannot_overwrite_a_different_shot() {
        let mut ed=editor();
        ed.e.set_framing("split");
        assert!(ed.e.split_scene(1.));
        let (tx,rx)=std::sync::mpsc::channel();
        let key=stamp(&ed.e);
        ed.cam_job=Some(CamJob{
            progress:None, path:ed.e.path.clone(), file:None, result:rx,
            requested:Some((key.clone(),ed.e.scene)),active:Arc::new(AtomicBool::new(true)),
        });
        ed.sync_scene(0.5);
        assert_eq!(key,stamp(&ed.e));
        tx.send(CamAnswer::Single(crate::camfind::Layout::Full)).unwrap();
        ed.poll_cam();
        assert_eq!(ed.e.mode,"split");
        assert_eq!(key,stamp(&ed.e));
    }

    #[test]
    fn selecting_a_shot_is_not_an_edit_and_mode_changes_are_undoable() {
        let mut ed=editor();
        ed.e.set_framing("split");
        assert!(ed.e.split_scene(1.));
        ed.hist_base=ed.e.clone();
        ed.hist_stamp=stamp(&ed.e);
        ed.e.set_framing("fit");
        ed.commit_step();
        assert_eq!(ed.undo.len(),1);
        let fingerprint=draft_stamp(&ed.e,&ed.desc);
        for at in [0.,1.5,0.2,3.] {
            ed.sync_scene(at);
            ed.commit_step();
            assert_eq!(ed.undo.len(),1);
            assert_eq!(draft_stamp(&ed.e,&ed.desc),fingerprint);
        }
        ed.undo_step();
        ed.sync_scene(3.);
        assert_eq!(ed.e.mode,"split");
        ed.redo_step();
        ed.sync_scene(3.);
        assert_eq!(ed.e.mode,"fit");
        ed.sync_scene(0.1);
        assert_eq!(ed.e.mode,"split");
    }

    #[test]
    fn border_toggle_is_undoable_and_scrubbing_does_not_change_the_draft() {
        let mut ed = editor();
        ed.e.set_framing("fit");
        assert!(ed.e.split_scene(2.));
        ed.hist_base = ed.e.clone();
        ed.hist_stamp = stamp(&ed.e);
        let before = ed.hist_stamp.clone();
        let visual = analysis_scope::visual_layout_key(&ed.e);
        ed.e.set_blurred_edges(false);
        ed.commit_step();
        assert!(!ed.need_blur());
        let next = stamp(&ed.e);
        let next_visual = analysis_scope::visual_layout_key(&ed.e);
        assert_ne!(before, next);
        assert_ne!(visual, next_visual);
        ed.sync_scene(0.1);
        assert!(ed.need_blur());
        assert_eq!(next, stamp(&ed.e));
        assert_eq!(next_visual, analysis_scope::visual_layout_key(&ed.e));
        ed.undo_step();
        ed.sync_scene(3.);
        assert!(ed.need_blur());
        ed.redo_step();
        ed.sync_scene(3.);
        assert!(!ed.need_blur());
    }

    #[test]
    fn inspector_exposes_the_camera_group_without_showing_unused_actions() {
        let mut ed=editor();
        let ctx=ed.ctx.clone();
        ed.e.set_framing("fit");
        for (width,theme) in [(240.,"dark"),(292.,"glass_dark"),(352.,"light")] {
            let p=w::palette(theme);
            w::apply_style(&ctx,&p);
            let screen=Rect::from_min_size(Pos2::ZERO,vec2(width,600.));
            let mut out=ctx.run_ui(egui::RawInput {screen_rect:Some(screen),..Default::default()},|ui|ed.tool_rects(ui,&p));
            out.textures_delta.clear();
            let labels=out.shapes.iter().filter_map(|s|match &s.shape {
                egui::Shape::Text(t)=>Some((t.galley.job.text.as_str(), t.galley.rect.translate(t.pos.to_vec2()))),
                _=>None,
            }).collect::<Vec<_>>();
            for name in ["Новая сцена","Камера и эффекты","Форма рамки","Вырезать область","Размывать края","Вписать целиком"] {
                assert!(labels.iter().any(|(label,r)|*label==name && screen.expand(1.).contains_rect(*r)),"{theme} {name} {labels:?}");
            }
            assert!(labels.iter().all(|(label,_)| !matches!(*label,"Найти вебку и игру"|"Покадрово"|"Автокадрирование"|"Удалить фон")));
        }
    }
}
