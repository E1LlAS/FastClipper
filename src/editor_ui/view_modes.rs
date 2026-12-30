//! Window state is intentionally not part of Edit or the undo stack.
use super::*;

#[derive(Clone, Copy, PartialEq, Default)]
enum Mode { #[default] Normal, Editing, Watching }
#[derive(Default)]
pub(super) struct Screen {
    mode:Mode,
    pub(super) text_focus:Option<egui::Id>,
    previous_fullscreen:bool,
    pub(super) guides:safe_zones::Guides,
    show_single:Option<usize>,
    inspector:Option<f32>, split:Option<f32>, preview:Option<f32>,
    hover_at:f64,
    restore_tracks:Option<(bool,Option<usize>)>,
}
impl Screen{
    pub(super) fn playback(&self)->bool { self.mode==Mode::Watching }
}

impl EditorUi {
    #[cfg(any(test,debug_assertions))]
    pub(crate) fn test_watch_result(&mut self){self.screen_switch(Mode::Watching)}
    pub(crate) fn full_window(&self)->bool {self.screen.mode!=Mode::Normal}
    pub(crate) fn preview_only(&self)->bool {self.screen.playback()}
    pub(super) fn toggle_cinema(&mut self){
        if self.full_window(){self.restore_window()}else{self.screen_switch(Mode::Editing)}
    }
    pub(super) fn restore_window(&mut self) {self.screen_switch(Mode::Normal)}
    fn screen_switch(&mut self,to:Mode){
        if self.screen.mode==to {return}
        if to==Mode::Normal{
            if let Some((tracks,large))=self.screen.restore_tracks.take(){
                self.tracks_expanded=tracks;
                self.large_preview=large;
            }
            if !self.screen.previous_fullscreen{
                self.ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            }
        }else if !self.full_window(){
            self.screen.previous_fullscreen=self.ctx.input(|i|i.viewport().fullscreen.unwrap_or(false));
            self.screen.restore_tracks=Some((self.tracks_expanded,self.large_preview));
            self.large_preview=None;
            if !self.screen.previous_fullscreen {
                // In the off-screen test keep the native window outside the
                // desktop. Run the same full editing and playback layouts.
                if cfg!(debug_assertions) && std::env::var_os("FC_TEST").is_some() && std::env::var_os("FC_TEST_INTERACTION").is_some() {
                    self.ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(vec2(1360.,820.)));
                } else {self.ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));}
            }
        }
        self.screen.mode=to;
        self.screen.hover_at=self.ctx.input(|i|i.time);
        self.out_drag=None; self.foot_drag=None;self.div_drag=None;
        self.ctx.request_repaint();
    }

    pub(super) fn screen_selector(&mut self,ui:&mut Ui,p:&Pal){
        let wide=ui.ctx().content_rect().width()>=1060.;
        let on=self.full_window();
        let text=wide.then(||ui.painter().layout_no_wrap(crate::t("Вид").into(),w::fb(w::T_TEXT),p.text));
        let width=text.as_ref().map_or(48.,|g|g.size().x.ceil()+58.);
        let (slot,response)=ui.allocate_exact_size(vec2(width,w::CTL_H),Sense::click());
        w::paint_named_button_frame(ui,p,slot,&response,"Вид редактора",if on{Kind::Accent}else{Kind::Soft},true);
        let response=response.on_hover_text(self.keys.hint(KeyAction::Full,crate::t("Вид редактора и полноэкранный монтаж")));
        let shortcut=self.keys.hint(KeyAction::Full,crate::t("Монтаж на весь экран"));
        let choices=[
            (Mode::Normal,crate::t("Обычный"),'\u{e5da}'),
            (Mode::Editing,shortcut.as_str(),'\u{e792}'),
            (Mode::Watching,crate::t("Просмотр результата"),'\u{e58c}'),
        ];
        // Long, rebound shortcuts need their own space, including on narrow screens.
        let menu_width=choices.iter().map(|(_,label,_)|ui.painter()
            .layout_no_wrap(label.to_string(),w::fb(w::T_TEXT),p.text).size().x.ceil()+54.)
            .fold(260.,f32::max);
        let popup=egui::Popup::menu(&response).id(response.id.with("screen_modes")).align(egui::RectAlign::BOTTOM_END)
            .width(menu_width+16.).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
        let open=popup.is_open();
        let ink=if on && !p.glass {p.on_accent}else{p.text};
        let slot=w::painted_rect(ui,p,&response,slot);
        let active=response.enabled() && (response.hovered()||response.has_focus());
        let base=slot.left_center()+vec2(if wide{18.}else{15.},0.);
        w::icon_hover_for(ui,base,'\u{e6d6}',18.,ink,response.id,active);
        if let Some(g)=text {
            let at=egui::pos2(slot.center().x+3.-g.mesh_bounds.center().x,w::label_top(ui.painter(),&g,slot.center().y));
            ui.painter().galley_with_override_text_color(at,g,ink);
        }
        let center=slot.right_center()-vec2(if wide{15.}else{12.},0.);
        let t=w::glide(ui,response.id.with("view-chevron"),f32::from(open),0.16);
        let rot=egui::emath::Rot2::from_angle(std::f32::consts::PI*t);
        let points=editor_chevron(ui,&response,4.,2.).map(|v|center+rot*v);
        ui.painter().add(egui::Shape::line(points.to_vec(),Stroke::new(1.5,ink)));
        popup.show(|ui|{
                ui.set_min_width(menu_width);
                w::title(ui,p,crate::t("Вид редактора"),w::T_HEAD);
                for (mode,label,glyph) in choices {
                    let selected=self.screen.mode==mode;
                    let (r,item)=ui.allocate_exact_size(vec2(ui.available_width(),w::CTL_H+3.),Sense::click());
                    item.widget_info(||egui::WidgetInfo::selected(egui::Role::RadioButton,item.enabled(),selected,label));
                    let fg=w::choice_face(ui,p,&item,r,selected);
                    let center=r.left_center()+vec2(20.,0.);
                    w::icon_hover_for(ui,center,glyph,18.,fg,item.id,item.enabled() && (item.hovered()||item.has_focus()));
                    w::icon_label(ui.painter(),center+vec2(16.,0.),egui::Align2::LEFT_CENTER,label,w::fb(w::T_TEXT),fg);
                    if item.clicked(){
                        self.screen_switch(mode);
                        ui.close();
                    }
                }
                ui.separator();
                self.screen.guides.menu(ui,p);
                if self.screen.mode==Mode::Editing && wide && !self.tracks_expanded && self.large_preview.is_none() {
                    ui.separator();
                    w::label(ui,p,crate::t("Окна просмотра"),w::T_HINT,true);
                    let mut view=self.screen.show_single.map_or(0,|i|i+1);
                    if w::seg_fit(ui,p,"screen_monitors",&["Оба","Исходник","Итог"],&mut view) {
                        self.screen.show_single=view.checked_sub(1);
                    }
                    if w::button(ui,p,"Вернуть размеры панелей",Kind::Soft).clicked(){
                        self.screen.inspector=None;self.screen.split=None;self.screen.preview=None;
                    }
                    w::wrap(ui,p,crate::t("Тяни границу между панелями, чтобы изменить их размер."),w::T_HINT,true);
                }
                if self.large_preview.is_none() {
                    ui.separator();
                    let (label,hint) = if self.tracks_expanded {
                        (crate::t("Обычный вид"),crate::t("Вернуться к обычному редактору · Esc"))
                    } else { (crate::t("Развернуть дорожки"),crate::t("Дать шкале больше места для монтажа")) };
                    if w::button(ui,p,label,Kind::Soft).on_hover_text(hint).clicked(){
                        self.set_tracks_expanded(!self.tracks_expanded);ui.close();
                    }
                    if self.tracks_expanded && wide {
                        let label = if self.tracks_sidebar { crate::t("Скрыть панель") } else { crate::t("Показать панель") };
                        if w::button(ui,p,label,Kind::Soft).on_hover_text(crate::t("Панель инструментов и настроек клипа")).clicked(){
                            self.tracks_sidebar = !self.tracks_sidebar;ui.close();
                        }
                    }
                }
            });
    }
    pub(super) fn playback_view(&mut self,ui:&mut Ui,p:&Pal){
        let r=ui.available_rect_before_wrap();
        ui.painter().rect_filled(r,0,Color32::BLACK);
        let (ow,oh)=self.e.out_size();
        let scale=(r.width()/ow.max(1) as f32).min(r.height()/oh.max(1) as f32);
        let video=Rect::from_center_size(r.center(),vec2(ow as f32*scale,oh as f32*scale));
        let resp=ui.allocate_rect(r,Sense::click());
        self.result_view(ui,p,video,&resp);
        let guides=egui::Popup::context_menu(&resp).id(resp.id.with("playback_guides"));
        let guides_open=guides.is_open();
        guides.show(|ui| self.screen.guides.menu(ui,p));
        let (time,moved)=ui.input(|i|(i.time,i.pointer.delta()!=egui::Vec2::ZERO||i.pointer.any_down()));
        if moved {self.screen.hover_at=time}
        let show=!self.watching() || time-self.screen.hover_at<2.1;
        let width=(r.width()-36.).clamp(210.,680.);
        let bar=Rect::from_center_size(r.center_bottom()-vec2(0.,46.),vec2(width,50.));
        if !guides_open && resp.clicked() && !(show && resp.interact_pointer_pos().is_some_and(|p|bar.contains(p))){
            if resp.double_clicked(){self.restore_window();return}
            self.toggle_play();
        }
        if show {
            let mut ctl=ui.new_child(egui::UiBuilder::new().id_salt("full-playback-controls").max_rect(bar.shrink(9.))
                .layout(egui::Layout::left_to_right(egui::Align::Center)));
            w::paint_main_surface(ctl.painter(),bar,p,16);
            // Reserve both labels up front. Switching play/pause or crossing a minute
            // must not move the bar or the point the mouse is scrubbing.
            let gap = ctl.spacing().item_spacing.x;
            let play = w::button_width(&ctl,"Смотреть").max(w::button_width(&ctl,"Пауза"));
            let edit = w::button_width(&ctl,"К монтажу");
            let exit = w::button_width(&ctl,"В окно");
            let length = self.timeline_length();
            let mut pos = self.timeline_position();
            let total = t_fmt(length);
            let clock = format!("{} / {}", t_fmt(pos), total);
            let sample = format!("{total} / {total}");
            let clock_w = ctl.painter().layout_no_wrap(sample,w::f(w::T_TEXT),p.text).size().x.ceil()+8.;
            let mut track = ctl.available_width() - play - exit - 2.*gap;
            let offer_edit = track >= edit + gap + 92.;
            if offer_edit { track -= edit + gap; }
            let show_clock = track >= clock_w + gap + 136.;
            if show_clock { track -= clock_w + gap; }
            if w::button_exact(&mut ctl,p,if self.watching(){"Пауза"}else{"Смотреть"},Kind::Accent,play)
                .on_hover_text(self.keys.hint(KeyAction::Play,crate::t("Пауза или воспроизведение"))).clicked(){self.toggle_play()}
            if track>=48. {
                ctl.spacing_mut().slider_width=track;
                let seek=w::number(&mut ctl,egui::Slider::new(&mut pos,0.0..=length).show_value(false).smart_aim(false));
                if seek.changed() || seek.drag_stopped() {
                    let source=source_time(pos,self.e.a,&self.e.pauses()).clamp(0.,self.e.dur);
                    self.seek_timeline(pos,source,!seek.dragged());
                }
                if !seek.dragged(){self.scrub=None;}
                if show_clock {
                    let (slot,_) = ctl.allocate_exact_size(vec2(clock_w,w::CTL_H),Sense::hover());
                    ctl.painter().text(slot.center(),egui::Align2::CENTER_CENTER,clock,w::f(w::T_TEXT),p.text);
                }
            }
            if offer_edit && w::button_exact(&mut ctl,p,"К монтажу",Kind::Soft,edit).clicked(){self.screen_switch(Mode::Editing);}
            if w::button_exact(&mut ctl,p,"В окно",Kind::Soft,exit).on_hover_text(crate::t("Вернуться в окно · Esc")).clicked(){self.restore_window();}
        }
    }

    pub(super) fn columns(&mut self,ui:&Ui,p:&Pal,body:Rect,wide:bool)->[Rect;3]{
        let [mut left,mut right,mut tools]=studio_columns(body,wide);
        if self.screen.mode!=Mode::Editing||body.width()<820. {return [left,right,tools]}
        let split=body.left()+self.screen.inspector.unwrap_or((tools.left()-body.left())/body.width())*body.width();
        let mut edge=split.clamp(body.left()+492.,body.right()-296.);
        if let Some(x)=handle(ui,p,"tool-grip",Rect::from_center_size(pos2(edge-6.,body.center().y),vec2(9.,body.height())),false){
            edge=(x+6.).clamp(body.left()+492.,body.right()-296.);
            self.screen.inspector=Some((edge-body.left())/body.width());
        }
        tools.min.x=edge;
        right.max.x=edge-12.;
        let area=left.union(right);
        if self.screen.show_single.is_some(){return [area,area,tools]}
        let scale=self.screen.split.unwrap_or(if wide{0.51}else{0.64});
        let mut mid=area.left()+(area.width()*scale).clamp(240.,area.width()-218.);
        if let Some(x)=handle(ui,p,"monitor-grip",Rect::from_center_size(pos2(mid,area.top()+area.height()*0.22),vec2(9.,area.height()*0.43)),false){
            mid=x.clamp(area.left()+240.,area.right()-218.);
            self.screen.split=Some((mid-area.left())/area.width());
        }
        left.max.x=mid-6.;right.min.x=mid+6.;
        [left,right,tools]
    }
    pub(super) fn hidden(&self,index:usize)->bool{
        self.screen.mode==Mode::Editing && self.screen.show_single.is_some_and(|only|only!=index)
    }
    pub(super) fn show_tool_monitor(&mut self, index: usize) {
        if self.hidden(index) { self.screen.show_single = Some(index); }
    }
    pub(super) fn monitor_height(&mut self,ui:&Ui,p:&Pal,area:Rect,y:f32,normal:f32)->f32{
        if self.screen.mode!=Mode::Editing||area.height()<380.{return normal}
        let max=(area.height()-184.-(y-area.top())).max(95.);
        let mut height=self.screen.preview.map_or(normal,|r|area.height()*r).clamp(92.,max);
        if let Some(at)=handle(ui,p,"timeline-grip",Rect::from_center_size(pos2(area.center().x,y+height+3.),vec2(area.width(),6.)),true){
            height=(at-y-3.).clamp(92.,max);
            self.screen.preview=Some(height/area.height());
        }
        height
    }
}
fn handle(ui:&Ui,p:&Pal,name:&'static str,area:Rect,horizontal:bool)->Option<f32>{
    let grip=ui.interact(area,ui.scope_id().with(name),Sense::drag());
    let active=grip.hovered()||grip.dragged();
    let mut bar=Rect::from_center_size(area.center(),if horizontal{vec2(55.,2.)}else{vec2(2.,43.)});
    if active {bar=bar.expand(0.7)}
    ui.painter().rect_filled(bar,2,if active{p.accent}else{p.muted.gamma_multiply(0.54)});
    let drag=grip.on_hover_cursor(if horizontal{egui::CursorIcon::ResizeVertical}else{egui::CursorIcon::ResizeHorizontal});
    drag.interact_pointer_pos().filter(|_|drag.dragged()).map(|pt|if horizontal{pt.y}else{pt.x})
}
