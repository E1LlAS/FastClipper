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

impl Row {
    fn label(self, auto: bool, chat: bool) -> String {
        let n = self.index.map_or(0, |i| i + 1);
        match self.kind {
            Lane::Text if chat => crate::t("Чат").into(),
            Lane::Text if n > 0 => crate::tf!("Текст {n}"),
            Lane::Text => crate::t("Текст").into(),
            Lane::Banner if n > 0 => crate::tf!("Медиа {n}"),
            Lane::Banner => crate::t("Медиа").into(),
            Lane::Blur if auto => crate::t("18+ авто").into(),
            Lane::Blur => crate::tf!("Размытие {n}"),
            Lane::Sub => crate::t("Субтитры").into(),
            Lane::Music => crate::t("Музыка").into(),
        }
    }

    fn icon(self) -> char {
        match self.kind {
            Lane::Text => '\u{e48a}',
            Lane::Banner => '\u{e2ca}',
            Lane::Blur => '\u{e210}',
            Lane::Sub => '\u{e1a4}',
            Lane::Music => '\u{e33c}',
        }
    }
}

pub(super) const RULER_HEIGHT: f32 = 46.0;

fn base_height(subtitles: bool) -> f32 {
    RULER_HEIGHT + 2. + if subtitles {36.} else {0.}
}

/// Keep the same whole-row budget with or without a subtitle lane.
pub(super) fn visible_lane_height(stage: f32, total: f32, subtitles: bool) -> f32 {
    let cap = (stage * 0.32).clamp(84., 196.);
    let base = base_height(subtitles);
    total.min(base + 28. * ((cap - base) / 28.).floor())
}

fn preserve_hidden_track(edit:&Edit, mut stack:Vec<V>)->Vec<V> {
    // The invisible subtitle slot still affects the order when captions return.
    if edit.subs.is_empty() && !stack.contains(&V::Subs)
        && let Some(i)=edit.video_tracks().iter().position(|&t|t==V::Subs) {
        stack.insert(i.min(stack.len()),V::Subs);
    }
    stack
}

#[test]
fn hidden_subtitle_layer_keeps_its_stack_slot_when_visible_tracks_move() {
    let mut edit=Edit::default();
    edit.banners=vec![edit::Banner{
        path:"dummy.png".into(), x:0.5,y:0.5,w:0.25,t:0.,d:1.,max:2.,video:false,pause:false,aspect:1.,
        anim:"Без анимации".into(),out:"Без анимации".into(),vol:0.,sound:false,blur:false,chroma:None,
    };2];
    edit.track_order=vec![V::Banner(1),V::Subs,V::Banner(0)];
    edit.track_order=preserve_hidden_track(&edit,vec![V::Banner(0),V::Banner(1)]);
    edit.subs.push(crate::subs::Phrase{translation: None, speaker: 0, t0:0.,t1:1.,text:"Test".into()});
    assert_eq!(edit.video_tracks(),[V::Banner(0),V::Subs,V::Banner(1)]);
}

#[test]
fn studio_reserves_whole_tracks_at_compact_heights() {
    for h in 320..1000 {
        let value = visible_lane_height(h as f32, 336., true);
        assert!((84.0..=196.0).contains(&value));
        assert_eq!((value-84.) % 28., 0.);
        let no_subs = visible_lane_height(h as f32, 336., false);
        assert_eq!((no_subs-48.) % 28., 0.);
    }
    assert_eq!(visible_lane_height(489., 140., true), 140.);
    assert_eq!(visible_lane_height(552., 84., true), 84.);
    assert_eq!(visible_lane_height(552., 48., false), 48.);
}

pub(super) struct PinnedRuler<'a> {
    pub ui: &'a mut Ui,
    pub response: egui::Response,
}

impl EditorUi {
    pub(super) fn remove_track(&mut self, which:V) {
        self.track_drag = None;
        use crate::edit::studio::keys::Target;
        match which{
            V::Text(i)=>self.e.studio.remove_object(Target::Label(i)),
            V::Banner(i)=>self.e.studio.remove_object(Target::Banner(i)),
            V::Blur(i)=>self.e.studio.remove_object(Target::Blur(i)),
            V::Subs=>{}
        }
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
            let height = if kind == Lane::Sub {32. + self.caption_layout().extra_height()} else {24.};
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
                V::Subs if self.e.subs.is_empty() => {}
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
        base_height(!self.e.subs.is_empty()) + self.caption_layout().extra_height()
            + 28. * (self.e.texts.len()+self.e.blurs.len()-collapsed+self.e.banners.len()
            +self.e.music.is_some() as usize + empty + self.has_scene_lane() as usize + self.studio_lane_count()) as f32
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
        let title = |y: f32, height: f32, name: &str, index: Option<usize>, fixed: Option<char>| {
            let rect = Rect::from_min_size(pos2(origin.x, y), vec2(gutter, height));
            if !ui.is_rect_visible(rect) {
                return false;
            }
            // Fixed lanes take a type icon in the same 22 pt slot that
            // movable lanes reserve for their drag handle.
            if p.glass && let Some(glyph) = fixed {
                w::icon_hover_for(ui, rect.left_center() + vec2(11., 0.), glyph, 16., p.muted,
                    ui.scope_id().with(("lane-type", name, index)), ui.is_enabled() && ui.rect_contains_pointer(rect));
            }
            let label = rect.with_min_x(rect.left() + 24.).with_max_x(rect.right() - 3.);
            w::icon_label(&ui.painter_at(label), label.left_center(), Align2::LEFT_CENTER, name, w::f(11.), p.text);
            ui.rect_contains_pointer(label)
        };
        if sticky {
            self.studio_gutter(ui, p, logical_rows, gutter);
            // At a distant zoom an interval may only fit its number. Keep
            // the lane identifiable even while its first cut is offscreen.
            if p.glass && self.has_scene_lane()
                && title(logical_rows.bottom() - 28., 24., crate::t("Сцены"), None, Some('\u{e8c2}'))
            {
                self.lane_hint = Some(crate::tf!("Сцена {} из {}", self.e.scene + 1, self.e.scenes.len()));
            }
        }
        let mut auto_label_drawn=false;
        for row in &rows {
            // Multiple auto blurs share one lane and its first grip.
            let auto = row.kind == Lane::Blur && row.index.is_some_and(|i| self.e.blurs[i].auto);
            if auto && auto_label_drawn { continue; }
            auto_label_drawn |= auto;
            let center = pos2(origin.x + 11., row.rect.center().y);
            let grip = row.track.filter(|_| movable);
            let chat = matches!(row.track,Some(V::Text(i)) if self.e.texts.get(i).is_some_and(|t|t.chat.is_some()));
            if sticky && row.rect.intersects(ui.clip_rect()) {
                let name = row.label(auto,chat);
                if title(row.rect.top(), row.rect.height(), &name, row.index, grip.is_none().then(|| if chat { '\u{e178}' } else {row.icon()})) {
                    self.lane_hint = Some(name);
                }
            }
            let Some(t) = grip else {continue};
            let rect = Rect::from_center_size(center,vec2(22.,row.rect.height()));
            let response = ui.interact(rect,ui.scope_id().with(("track_grip",t)),Sense::click_and_drag());
            response.widget_info(|| egui::WidgetInfo::labeled(
                egui::Role::Button, response.enabled(), crate::tf!("Выбрать дорожку «{}»", row.label(auto,chat)),
            ));
            if response.clicked()
                && !self.track_selection.suspended && !ui.ctx().text_edit_focused()
                && let Some(body)=self.track_selection.body {
                let key=super::track_selection::Track::row(row,&self.e);
                ui.memory_mut(|m|m.request_focus(key.id(body)));
            }
            if response.drag_started_by(egui::PointerButton::Primary) { self.track_drag=Some(t); }
            let on = self.track_drag == Some(t);
            let hot = response.hovered();
            let dragging = self.track_drag.is_some();
            let lift = !dragging && response.enabled() && (hot || response.has_focus());
            if p.glass {
                let focus = response.has_focus() && !hot;
                let t = w::glass_progress(ui, response.id.with("grip"), hot || on || focus);
                let color = w::lerp(p.muted, p.text, t);
                if auto && !sticky {
                    ui.painter().text(center,Align2::CENTER_CENTER,"18+",w::fb(10.),color);
                } else {
                    let id = if dragging { response.id.with("held") } else { response.id };
                    w::icon_hover_for(ui, center, '\u{eae2}', 17., color, id, lift);
                }
                if focus || on {
                    ui.painter().hline(rect.shrink(5.).x_range(), rect.bottom() - 2., Stroke::new(1.6, p.text));
                }
            } else {
                if hot || on { ui.painter().rect_filled(rect,5.,if on {p.accent} else {p.soft_hover}); }
                let color = if on {p.on_accent} else if hot {p.text} else {p.muted};
                if auto {
                    ui.painter().text(center,Align2::CENTER_CENTER,"18+",w::fb(10.),color);
                } else {
                    // Retain the larger dots of the flat grip. Pick up each pair in order.
                    let t = w::symbol_phase(ui, response.id.with("grip-pairs"), lift);
                    for row in [0., 1., 2.] {
                        let f = ((t - 0.18 * row) / 0.64).clamp(0., 1.);
                        let pull = if dragging { 0. } else { f * f * (3. - 2. * f) };
                        let y = (row - 1.) * 5. - 1.8 * (std::f32::consts::PI * pull).sin().powi(2);
                        let width = 2.5 + 0.55 * pull;
                        for x in [-width, width] {
                            ui.painter().circle_filled(center + vec2(x, y), 1.35, color);
                        }
                    }
                }
            }
            let response=response.on_hover_cursor(egui::CursorIcon::Grab);
            if sticky {
                if hot { self.lane_hint=Some(crate::t("Перетащи дорожку · верхние дорожки рисуются поверх нижних").into()); }
            } else {
                response.on_hover_text(crate::t("Тяни вверх или вниз. Верхние дорожки видны поверх нижних."));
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
                        if p.glass {
                            let tip = pos2(origin.x + 11., y);
                            ui.painter().add(egui::Shape::convex_polygon(
                                vec![tip - vec2(7., 4.), tip, tip + vec2(-7., 4.)], p.text, Stroke::NONE,
                            ));
                            ui.painter().hline(tip.x..=area.right(), y, Stroke::new(1.6, p.text));
                        } else {
                            ui.painter().hline(area.x_range(),y,Stroke::new(2.,p.accent));
                            ui.painter().circle_filled(pos2(origin.x+4.,y),3.,p.accent);
                        }
                        if !down {
                            stack.remove(old);
                            stack.insert(new,t);
                            let auto:Vec<_>=rows.iter().filter_map(|r|r.index.filter(|&i|r.kind==Lane::Blur && self.e.blurs[i].auto).map(V::Blur)).collect();
                            if let Some(first)=auto.first() && let Some(idx)=stack.iter().position(|v|v==first) {
                                stack.splice(idx..=idx,auto);
                            }
                            insert=Some(preserve_hidden_track(&self.e,stack));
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
    let (r,resp) = ui.allocate_exact_size(vec2(22.,24.),Sense::focusable_noninteractive());
    let ink = if resp.hovered() || resp.has_focus() {p.text} else {p.muted};
    w::icon_hover_for(ui, r.center(), '\u{e2ce}', 19., ink, resp.id,
        resp.enabled() && (resp.hovered() || resp.has_focus()));
    let text = crate::t("Пока идёт баннер, размываются видео и все дорожки ниже него. Сам баннер и дорожки выше остаются чёткими.\n\nЧтобы текст остался чётким, перетащи его дорожку выше баннера за точки слева. После баннера размытие выключится.");
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, resp.enabled(), crate::t("Размытие под баннером")));
    if resp.has_focus() && !resp.hovered() {
        resp.show_tooltip_text(text);
    } else {
        resp.on_hover_text(text);
    }
}
