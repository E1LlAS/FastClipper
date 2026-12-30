use super::*;
use crate::bindings::Action;

impl EditorUi {
    pub(super) fn hotkeys(&mut self,ui:&mut Ui){
        if self.board.is_some() || self.timeline_tools.open.is_some() || ui.ctx().text_edit_focused()
            || self.library.open || self.director.choosing || self.director.reporting || self.track_selection.suspended
            || egui::Popup::is_any_open(ui.ctx()) || !ui.memory(|m|m.is_above_modal_layer(ui.layer_id())) || self.export_check.is_some() || self.batch.is_some() { return; }
        let focus=ui.memory(|m|m.focused());
        let blocks_play=focus.is_some_and(|id|self.timeline_tools.keys.contains(&Some(id)) || self.guide.owns_focus(id));
        let actions=ui.input_mut(|input|{
            let mut list=Vec::new();
            input.events.retain(|ev|{
                let Some(action)=self.keys.resolve(ev) else{return true};
                if action==Action::Play && blocks_play {return true}
                if matches!(action,Action::Forward|Action::Back|Action::Forward5|Action::Back5)
                   && focus.is_some() && self.ruler_focus!=focus {return true}
                list.push(action);false
            });
            list
        });
        if self.line_drag.is_none() {
            let zoom=ui.input_mut(|i|{
                use egui::{Key,Modifiers as M};
                if i.consume_key(M::COMMAND,Key::Plus)||i.consume_key(M::COMMAND,Key::Equals){1.5}
                else if i.consume_key(M::COMMAND,Key::Minus){1./1.5}else{1.}
            });
            if zoom!=1.{self.zoom_timeline(zoom,self.timeline_position(),None)}
        }
        for action in actions{
            use Action::*;
            if self.preview_only()&&!matches!(action,Full|Play|Back|Forward|Back5|Forward5){continue}
            match action{
                Play=>self.toggle_play(),
                Back|Forward|Back5|Forward5=> {
                    let step=match action{Back=>-1./crate::player::FPS,Forward=>1./crate::player::FPS,Back5=>-5.,_=>5.};
                    self.step_timeline(step);
                }
                In=>self.mark_trim_here(true),
                Out=>self.mark_trim_here(false),
                Split=>{self.split_at(self.player.now_pos());break}
                Marker=>self.toggle_marker(),
                Remove=>{
                    if self.track_selection.many || (self.track_selection.owns_focus(ui)
                        && ui.input(|i|i.events.iter().any(|e|track_selection::shortcut(egui::Key::A,e)))) {continue}
                    if self.tool==0 && self.e.mode=="split" && self.time_sel.is_none() && self.e.layer.is_none() && !self.tracks_expanded {
                        self.remove_selected_frame()
                    }else{self.delete_selected()}
                }
                Duplicate=>self.duplicate_layer(),
                Undo=>self.undo_step(),
                Redo=>self.redo_step(),
                Save=>{
                    if !self.asset_snapshot_ready() {continue;}
                    if self.clip.as_ref().is_none_or(|c|c.id.is_empty()) {self.say(crate::t("Дождись открытия проекта."));continue}
                    self.commit_step();
                    self.remember_draft(true);
                    if self.draft_retry.is_empty(){self.say(if self.current_draft(){crate::t("Черновик сохранён.")}else{crate::t("Изменений нет.")});}
                    else if let Some(id) = self.clip.as_ref().map(|c|&c.id)
                        && let Some(problem) = self.draft_backoff.get(id) {
                        let intro=if self.drafts.contains_key(id) {
                            crate::t("Черновик не записан. При выходе можно сохранить копию.")
                        } else { crate::t("Старый черновик остался на диске.") };
                        self.say(format!("{intro} {}", problem.reason));
                    } else {
                        self.say(crate::t("Есть несохранённые изменения в другом проекте. При выходе можно сохранить копию."));
                    }
                }
                Export if self.exporting.is_none()=>{self.export();break}
                Queue if self.exporting.is_none()=>{self.enqueue_export();break}
                Full=>self.toggle_cinema(),
                _=>{}
            }
            ui.ctx().request_repaint();
        }
    }

    pub(super) fn step_timeline(&mut self,step:f64){
        if self.player.path.is_empty() || self.line_drag.is_some() || self.track_drag.is_some(){return}
        let dur=self.timeline_length();
        let at=(self.timeline_position()+step).clamp(0.,dur);
        let source=source_time(at,self.e.a,&self.e.pauses()).clamp(0.,self.e.dur.max(0.01));
        self.seek_timeline(at,source,true);self.scrub=None;
        let visible=dur/self.timeline_zoom;
        if at<self.timeline_start || at>self.timeline_start+visible{
            self.timeline_start=(at-visible*0.5).clamp(0.,(dur-visible).max(0.));
        }
    }
    pub(super) fn toggle_marker(&mut self) {
        let t=self.player.now_pos().clamp(0.,self.e.dur.max(0.));
        if !t.is_finite(){return}
        self.commit_step();
        if let Some(i)=self.e.markers.iter().position(|v|(*v-t).abs()<=0.5/crate::player::FPS){
            self.e.markers.remove(i);
            self.say(crate::t("Маркер убран."));
        }else{
            self.e.markers.push(t);
            self.e.markers.sort_by(f64::total_cmp);
            self.say(crate::tf!("Маркер · {}",t_fmt(t)));
        }
    }
    pub(super) fn duplicate_layer(&mut self){
        use crate::edit::studio::keys::Target;
        if self.track_selection.many {self.say(crate::t("Выбери один элемент для копирования."));return}
        self.commit_step();
        let shift=|v:f64| if v>0.90{v-0.045}else{v+0.045};
        let (source,dest,track)=match self.e.layer{
            Some(Layer::Text(i)) if i<self.e.texts.len()=>{
                let mut txt=self.e.texts[i].clone();
                txt.x=shift(txt.x);txt.y=shift(txt.y);
                let j=self.e.texts.len();
                self.e.texts.push(txt);
                self.select_text(j);
                self.e.layer=Some(Layer::Text(j));
                (Target::Label(i),Target::Label(j),VideoTrack::Text(j))
            }
            Some(Layer::Banner(i)) if i<self.e.banners.len()=>{
                let mut b=self.e.banners[i].clone();
                b.x=shift(b.x);b.y=shift(b.y);
                let j=self.e.banners.len();
                self.e.banners.push(b);
                self.e.layer=Some(Layer::Banner(j));
                (Target::Banner(i),Target::Banner(j),VideoTrack::Banner(j))
            }
            Some(Layer::Blur(i)) if i<self.e.blurs.len()=>{
                let mut b=self.e.blurs[i].clone();
                b.auto=false;b.review=false;
                let [x,y,w,h]=b.rect;
                let dx=if x+w+0.035<=1.{0.035}else{-0.035};
                b.rect=[(x+dx).clamp(0.,(1.-w).max(0.)),y,w,h];
                let j=self.e.blurs.len();
                self.e.blurs.push(b);
                self.e.layer=Some(Layer::Blur(j));
                (Target::Blur(i),Target::Blur(j),VideoTrack::Blur(j))
            }
            _=>{
                if let Some(i)=self.sub_sel.filter(|&i|self.tool==2&&i<self.e.subs.len()){
                    let mut ph=self.e.subs[i].clone();
                    let end=self.e.subs.get(i+1).map_or(self.e.span(),|n|n.t0);
                    let dur=ph.t1-ph.t0;
                    ph.t0=ph.t1;ph.t1=(ph.t0+dur).min(end);
                    if ph.t1-ph.t0<0.10{self.say(crate::t("После фразы нет места для копии."));return}
                    self.e.subs.insert(i+1,ph);
                    self.sub_sel=Some(i+1);
                    self.say(crate::t("Фраза продублирована."));
                }else{self.say(crate::t("Выбери надпись, баннер, фразу или размытие. Фрагменты видео копируются в «Монтаже»."));}
                return
            }
        };
        let copied=self.e.studio.tracks.iter().filter(|v|v.target==source)
            .cloned().map(|mut v|{v.target=dest;v}).collect::<Vec<_>>();
        self.e.studio.tracks.extend(copied);
        if !self.e.track_order.is_empty(){self.e.track_order.insert(0,track);}
        self.track_selection.clear();
        self.time_sel=None;
        self.say(crate::t("Копия добавлена."));
    }
}
