//! Положение строки определяет порядок отрисовки. Верхняя строка рисуется последней.
//! Громкость, длительность и время начала от перестановки не меняются.
use super::*;
use edit::VideoTrack as V;

#[derive(Clone,Copy)]
pub(super) struct Row {
    pub kind: Lane,
    pub index: Option<usize>,
    pub rect: Rect,
    track: Option<V>,
}

pub(super) const RULER_HEIGHT: f32 = 46.0;

pub(super) struct PinnedRuler<'a> {
    pub ui: &'a mut Ui,
    pub response: egui::Response,
}

impl EditorUi {
    pub(super) fn remove_track(&mut self, which:V) {
        self.track_drag = None;
        if self.e.track_order.is_empty() { return; }
        self.e.track_order.retain(|t|*t!=which);
        for id in &mut self.e.track_order {
            match (id,which) {
                (V::Banner(i),V::Banner(n)) | (V::Text(i),V::Text(n)) | (V::Blur(i),V::Blur(n)) if *i>n => *i-=1,
                _ => {}
            }
        }
    }

    pub(super) fn video_rows(&self,r:Rect) -> Vec<Row> {
        let stack = self.e.video_tracks();
        let mut rows = vec![];
        let mut y=r.top()+RULER_HEIGHT;
        let mut auto_lane=None;
        let mut add = |kind,index:Option<usize>,track| {
            let auto=kind==Lane::Blur && index.is_some_and(|i|self.e.blurs[i].auto);
            if auto && let Some(rect)=auto_lane {
                rows.push(Row{kind,index,rect,track:None});
                return;
            }
            let height = if kind == Lane::Sub {32.} else {24.};
            let rect = Rect::from_min_max(pos2(r.left()+8.,y),pos2(r.right()-8.,y+height));
            if auto { auto_lane=Some(rect); }
            rows.push(Row { kind, index, rect, track });
            y += height+4.;
        };
        // Не показываем пустые дорожки поверх заполненных, если порядок уже настроен.
        let placeholders = !self.compact_lanes && self.e.track_order.is_empty();
        if placeholders && self.e.banners.is_empty() { add(Lane::Banner,None,None); }
        let mut need_text = placeholders && self.e.texts.is_empty();
        for t in stack {
            if need_text && !matches!(t,V::Banner(_)) {
                add(Lane::Text,None,None);
                need_text=false;
            }
            match t {
                V::Banner(i) => add(Lane::Banner,Some(i),Some(t)),
                V::Text(i) => add(Lane::Text,Some(i),Some(t)),
                V::Blur(i) => add(Lane::Blur,Some(i),Some(t)),
                V::Subs => add(Lane::Sub,None,Some(t)),
            }
        }
        if self.e.music.is_some() { add(Lane::Music,Some(0),None); }
        rows
    }

    pub(super) fn line_h(&self) -> f32 {
        let empty = if !self.compact_lanes && self.e.track_order.is_empty() {
            self.e.banners.is_empty() as usize + self.e.texts.is_empty() as usize
        } else { 0 };
        let collapsed=self.e.blurs.iter().filter(|b|b.auto).count().saturating_sub(1);
        84. + 28. * (self.e.texts.len()+self.e.blurs.len()-collapsed+self.e.banners.len()
            +self.e.music.is_some() as usize + empty + self.has_scene_lane() as usize) as f32
    }

    pub(super) fn timeline_gutter(&self) -> f32 {
        if self.e.texts.is_empty() && self.e.banners.is_empty() && self.e.blurs.is_empty() { 0. } else { 23. }
    }

    pub(super) fn timeline_layout_gutter(&self) -> f32 { 98. }

    pub(super) fn timeline_panel(&mut self,ui:&mut Ui,p:&Pal,width:f32) {
        self.timeline_panel_with_ruler(ui,p,width,None);
    }

    pub(super) fn timeline_panel_with_ruler(&mut self,ui:&mut Ui,p:&Pal,width:f32,pinned:Option<PinnedRuler<'_>>) {
        let sticky=pinned.is_some();
        let movable=self.timeline_gutter()>0.;
        let gutter=if sticky { self.timeline_layout_gutter() } else { self.timeline_gutter() };
        if gutter == 0. {
            self.track_drag = None;
            self.timeline_with_ruler(ui,p,width,pinned);
            return;
        }
        let origin = ui.cursor().min;
        let skipped = if pinned.is_some() { RULER_HEIGHT } else { 0.0 };
        let area = Rect::from_min_size(origin,vec2(width,self.line_h()-skipped));
        let logical_rows = Rect::from_min_max(area.min-vec2(0.,skipped),area.max);
        let rows = self.video_rows(logical_rows);
        ui.scope_builder(egui::UiBuilder::new().id_salt("timeline_body")
            .max_rect(Rect::from_min_max(area.min+vec2(gutter,0.),area.max)), |ui| {
                self.timeline_with_ruler(ui,p,(width-gutter).max(40.),pinned);
            });
        let mut insert = None;
        let mut auto_label_drawn=false;
        for row in &rows {
            if sticky && row.rect.intersects(ui.clip_rect()) {
                // In a horizontally zoomed/panned clip these names remain in the gutter.
                // Auto-censorship has several objects but occupies one physical lane.
                let auto=row.kind==Lane::Blur && row.index.is_some_and(|i|self.e.blurs[i].auto);
                let repeated=auto && auto_label_drawn;
                auto_label_drawn |= auto;
                if !repeated {
                    let n=row.index.map_or(0,|i|i+1);
                    let name = match row.kind {
                        Lane::Text if n>0=>format!("Текст {n}"),
                        Lane::Text=>"Текст".into(),
                        Lane::Banner if n>0=>format!("Медиа {n}"),
                        Lane::Banner=>"Медиа".into(),
                        Lane::Blur if row.index.is_some_and(|i|self.e.blurs[i].auto)=>"18+ авто".into(),
                        Lane::Blur=>format!("Размытие {n}"),
                        Lane::Sub=>"Субтитры".into(),
                        Lane::Music=>"Музыка".into(),
                    };
                    let label = Rect::from_min_max(pos2(origin.x+24.,row.rect.top()),pos2(origin.x+gutter-3.,row.rect.bottom()));
                    ui.painter_at(label).text(label.left_center(),Align2::LEFT_CENTER,&name,w::f(11.),p.text);
                    if ui.rect_contains_pointer(label) { self.timeline_first.lane_hint=Some(name); }
                }
            }
            let Some(t) = row.track.filter(|_|movable) else {continue};
            let rect = Rect::from_center_size(pos2(origin.x+11.,row.rect.center().y),vec2(22.,row.rect.height()));
            let response = ui.interact(rect,ui.scope_id().with(("track_grip",t)),Sense::click_and_drag());
            if response.clicked_by(egui::PointerButton::Primary)
                && !self.track_selection.suspended && !ui.ctx().text_edit_focused()
                && let Some(body)=self.track_selection.body {
                let key=super::track_selection::Track::row(row,&self.e);
                ui.memory_mut(|m|m.request_focus(key.id(body)));
            }
            if response.drag_started_by(egui::PointerButton::Primary) { self.track_drag=Some(t); }
            let on = self.track_drag == Some(t);
            let hot = response.hovered();
            if hot || on { ui.painter().rect_filled(rect,5.,if on {p.accent} else {p.soft_hover}); }
            let color = if on {p.on_accent} else if hot {p.text} else {p.muted};
            if matches!(t,V::Blur(i) if self.e.blurs[i].auto) {
                ui.painter().text(rect.center(),Align2::CENTER_CENTER,"18+",w::fb(10.),color);
            } else {
            for x in [-2.5,2.5] {
                for y in [-5.,0.,5.] { ui.painter().circle_filled(rect.center()+vec2(x,y),1.35,color); }
            }
            }
            let response=response.on_hover_cursor(egui::CursorIcon::Grab);
            if sticky {
                if hot { self.timeline_first.lane_hint=Some("Перетащи дорожку · верхние дорожки рисуются поверх нижних".into()); }
            } else {
                response.on_hover_text("Тяни вверх или вниз. Верхние дорожки видны поверх нижних.");
            }
        }
        if let Some(t) = self.track_drag {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            let (pointer,down) = ui.input(|i|(i.pointer.interact_pos(),i.pointer.primary_down()));
            if let Some(pt) = pointer {
                let mut stack:Vec<_> = rows.iter().filter_map(|r|r.track).collect();
                if let Some(old) = stack.iter().position(|v|*v==t) {
                    let others:Vec<_> = rows.iter().filter(|r| r.track.is_some() && r.track!=Some(t)).collect();
                    let new = others.iter().filter(|r|pt.y>=r.rect.center().y).count();
                    if old != new {
                        let y = if new < old {others[new].rect.top()-2.} else {others[new-1].rect.bottom()+2.};
                        ui.painter().hline(area.x_range(),y,Stroke::new(2.,p.accent));
                        ui.painter().circle_filled(pos2(origin.x+4.,y),3.,p.accent);
                        if !down {
                            stack.remove(old);
                            stack.insert(new,t);
                            let auto:Vec<_>=rows.iter().filter_map(|r|r.index.filter(|&i|r.kind==Lane::Blur && self.e.blurs[i].auto).map(V::Blur)).collect();
                            if let Some(first)=auto.first() && let Some(idx)=stack.iter().position(|v|v==first) {
                                stack.splice(idx..=idx,auto);
                            }
                            insert=Some(stack);
                        }
                    }
                    if down && (pt.y<ui.clip_rect().top()+20. || pt.y>ui.clip_rect().bottom()-20.) {
                        ui.scroll_to_rect(Rect::from_center_size(pt,vec2(2.,48.)),None);
                    }
                }
            }
            if !down { self.track_drag=None; }
            ui.ctx().request_repaint();
        }
        if let Some(stack) = insert { self.e.track_order=stack; }
    }
}

pub(super) fn blur_hint(ui:&mut Ui,p:&Pal) {
    let (r,resp) = ui.allocate_exact_size(vec2(22.,24.),Sense::hover());
    let c = r.center();
    let ink = if resp.hovered() {p.text} else {p.muted};
    ui.painter().circle_stroke(c,8.,Stroke::new(1.3,ink));
    ui.painter().text(c,Align2::CENTER_CENTER,"i",w::fb(12.),ink);
    resp.on_hover_text("Пока идёт баннер, размываются видео и все дорожки ниже него. Сам баннер и дорожки выше остаются чёткими.\n\nЧтобы текст остался чётким, перетащи его дорожку выше баннера за точки слева. После баннера размытие выключится.");
}
