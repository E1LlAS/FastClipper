use super::*;
use std::collections::HashSet;
#[derive(Clone,Copy,PartialEq,Eq,Hash,Debug)]
pub(super) enum Track {Source,Subs,Music,AutoBlur,Text(usize),Banner(usize),Blur(usize),Scenes,EmptyText,EmptyBanner}
#[derive(Clone,Copy,PartialEq,Eq,Hash,Debug)]
pub(super) enum Object {Range(usize),Sub(usize),Music,Text(usize),Banner(usize),Blur(usize),Scene(usize)}
#[derive(Clone,Copy,PartialEq,Eq,Debug)]
pub(super) enum Mode {Toggle,Extend}
#[derive(Default)]
pub(super) struct Selection {objects:HashSet<Object>,anchor:Option<(Track,Object)>,pub(super) many:bool,pub(super) suspended:bool,pub(super) owner:Option<egui::Id>,pub(super) body:Option<egui::Id>,pub(super) gesture:Option<Mode>}
impl Selection {
    pub(super) fn clear(&mut self){self.objects.clear();self.anchor=None;self.many=false;}
    pub(super) fn single(&mut self, hit:Option<(Track,Object)>){self.clear();if let Some((track,object))=hit{self.objects.insert(object);self.anchor=Some((track,object));}}
    pub(super) fn highlight(&self,object:Object)->bool{self.many&&self.objects.contains(&object)}
    pub(super) fn all(&mut self,track:Track,objects:Vec<Object>){self.anchor=self.anchor.filter(|(t,key)|*t==track&&objects.contains(key)).or_else(||objects.first().copied().map(|key|(track,key)));self.many = !objects.is_empty();self.objects=objects.into_iter().collect();}
    pub(super) fn modify(&mut self,mode:Mode,track:Track,object:Object,order:&[Object]){
        let Some(hit)=order.iter().position(|&x|x==object) else{return}; self.many=true;
        match mode {
            Mode::Toggle=>{if !self.objects.remove(&object){self.objects.insert(object);}self.anchor=Some((track,object));}
            Mode::Extend=>{let anchor=self.anchor.filter(|(t,_)|*t==track).and_then(|(_,key)|order.iter().position(|&x|x==key)).unwrap_or(hit);self.objects=order[anchor.min(hit)..=anchor.max(hit)].iter().copied().collect();self.anchor=Some((track,order[anchor]));}
        }
    }
    pub(super) fn outline(&self,paint:&egui::Painter,rect:Rect,p:&Pal,object:Object){if self.highlight(object)&&rect.is_positive()&&rect.intersects(paint.clip_rect()){paint.rect_stroke(rect,4.,Stroke::new(1.75,if matches!(object,Object::Scene(_)){egui::Color32::from_rgb(255,58,66)}else{p.text}),StrokeKind::Inside);}}
    pub(super) fn owns_focus(&self,ui:&Ui)->bool{self.owner.is_some_and(|id|ui.memory(|m|m.focused()==Some(id)))}
}
impl Track {
    fn name(self)->&'static str{match self{Self::Source=>crate::t("Фрагменты клипа"),Self::Subs=>crate::t("Субтитры"),Self::Music=>crate::t("Музыка"),Self::AutoBlur=>crate::t("Авторазмытие 18+"),Self::Text(_)|Self::EmptyText=>crate::t("Надписи"),Self::Banner(_)|Self::EmptyBanner=>crate::t("Медиа"),Self::Blur(_)=>crate::t("Размытие"),Self::Scenes=>crate::t("Сцены")}}
    pub(super) fn row(row:&tracks::Row,e:&Edit)->Self{match(row.kind,row.index){(Lane::Text,Some(i))=>Self::Text(i),(Lane::Text,None)=>Self::EmptyText,(Lane::Banner,Some(i))=>Self::Banner(i),(Lane::Banner,None)=>Self::EmptyBanner,(Lane::Blur,Some(i))if e.blurs[i].auto=>Self::AutoBlur,(Lane::Blur,Some(i))=>Self::Blur(i),(Lane::Blur,None)=>Self::AutoBlur,(Lane::Music,_)=>Self::Music,(Lane::Sub,_)=>Self::Subs}}
    pub(super) fn object(self,i:usize)->Object{match self{Self::Source=>Object::Range(i),Self::Subs=>Object::Sub(i),Self::Music=>Object::Music,Self::AutoBlur|Self::Blur(_)=>Object::Blur(i),Self::Text(_)|Self::EmptyText=>Object::Text(i),Self::Banner(_)|Self::EmptyBanner=>Object::Banner(i),Self::Scenes=>Object::Scene(i)}}
    pub(super) fn objects(self,e:&Edit)->Vec<Object>{
        let mut order:Vec<(f64,usize)>=match self{
            Self::Source=>e.ranges.iter().enumerate().filter(|(_,r)|r.t1.clamp(0.,e.span().max(0.))-r.t0.clamp(0.,e.span().max(0.))>0.01).map(|(i,r)|(r.t0,i)).collect(),
            Self::Subs=>e.subs.iter().enumerate().map(|(i,s)|(s.t0,i)).collect(),Self::Music=>e.music.iter().map(|m|(m.at,0)).collect(),Self::AutoBlur=>e.blurs.iter().enumerate().filter(|(_,b)|b.auto).map(|(i,b)|(b.at,i)).collect(),
            Self::Text(i)if i<e.texts.len()=>vec![(0.,i)],Self::Banner(i)if i<e.banners.len()=>vec![(0.,i)],Self::Blur(i)if i<e.blurs.len()=>vec![(0.,i)],Self::Scenes=>e.scenes.iter().enumerate().map(|(i,s)|(s.at,i)).collect(),_=>vec![]};
        order.sort_by(|(a,i),(b,j)|a.total_cmp(b).then(i.cmp(j)));order.into_iter().map(|(_,i)|self.object(i)).collect()
    }
    pub(super) fn id(self,owner:egui::Id)->egui::Id{owner.with(("track-select",self))}
    pub(super) fn access(self,ui:&Ui,owner:egui::Id,area:Rect)->egui::Response{let row=ui.interact(area,self.id(owner),Sense::focusable_noninteractive());row.widget_info(||egui::WidgetInfo::labeled(egui::Role::Label,row.enabled(),crate::tf!("{} · Ctrl+A: выделить дорожку",self.name())));row}
}
pub(super) fn shortcut(key:egui::Key,event:&egui::Event)->bool{matches!(*event,egui::Event::Key{key:k,pressed:true,modifiers,..}if k==key&&modifiers.command&&!modifiers.alt&&!modifiers.shift)}
pub(super) fn selection_modifier(m:egui::Modifiers)->Option<Mode>{if m.alt{None}else if m.command{Some(Mode::Toggle)}else if m.shift{Some(Mode::Extend)}else{None}}
#[test]
fn shift_uses_visual_order_and_anchor_and_ctrl_keeps_other_tracks(){let a=Object::Sub(4);let b=Object::Sub(0);let c=Object::Sub(3);let order=[a,b,c];let mut s=Selection::default();s.single(Some((Track::Subs,c)));s.modify(Mode::Extend,Track::Subs,a,&order);assert_eq!(s.objects,HashSet::from(order));s.modify(Mode::Extend,Track::Subs,b,&order);assert_eq!(s.objects,HashSet::from([b,c]));s.modify(Mode::Toggle,Track::Music,Object::Music,&[Object::Music]);assert_eq!(s.objects,HashSet::from([b,c,Object::Music]));s.modify(Mode::Toggle,Track::Subs,b,&order);assert_eq!(s.objects,HashSet::from([c,Object::Music]));s.modify(Mode::Extend,Track::Subs,a,&order);assert_eq!(s.objects,HashSet::from([a,b]));s.all(Track::EmptyText,vec![]);assert!(!s.many&&s.objects.is_empty());}

#[cfg(test)]
mod input_tests {
    use super::*;
    use egui::{Event, Key, Modifiers, PointerButton, RawInput};

    struct Harness {
        ed: EditorUi,
        input: String,
        field: Option<egui::Id>,
        origin: Pos2,
    }
    impl Harness {
        fn new() -> Self {
            let ctx=egui::Context::default();
            w::setup_fonts(&ctx);
            let store=Arc::new(std::sync::Mutex::new(store::Store {cfg:Default::default(),clips:vec![]}));
            let mut ed=EditorUi::new(store.clone(),Engine::new(store,crossbeam_channel::unbounded().0),ctx);
            ed.e.dur=12.; ed.e.b=12.; ed.player.pos=0.2; ed.compact_lanes=true;
            // Ordinary app input: subtitle phrases are stored in time order.
            for (a,b) in [(1.,2.5),(4.,5.5),(7.,8.5)] {
                ed.e.subs.push(subs::Phrase{translation: None, speaker: 0, t0:a,t1:b,text:format!("Реплика {a}")});
            }
            for (a,b) in [(2.8,3.8),(9.0,10.4)] {
                ed.e.ranges.push(edit::Range{t0:a,t1:b,cut:false,beep:0.,sound:Default::default()});
            }
            let mut this=Self{ed,input:"Текст для проверки".into(),field:None,origin:Pos2::ZERO};
            this.frame(Modifiers::NONE,vec![]);
            this
        }
        fn frame(&mut self, modifiers:Modifiers,mut events:Vec<Event>) -> usize {
            let p=w::palette("dark");
            events.insert(0,Event::ModifiersChanged(modifiers));
            let input=RawInput{screen_rect:Some(Rect::from_min_size(Pos2::ZERO,vec2(740.,400.))),focused:true,events,..Default::default()};
            let mut output=self.ed.ctx.clone().run_ui(input,|ui|{
                self.ed.hotkeys(ui);
                self.origin=ui.cursor().min;
                self.ed.timeline(ui,&p,700.);
                self.field=Some(ui.text_edit_singleline(&mut self.input).id);
            });
            output.textures_delta.clear();
            output.shapes.iter().filter(|x| matches!(&x.shape,egui::Shape::Rect(rr) if rr.stroke.width==1.75 && (rr.stroke.color==p.text || rr.stroke.color==egui::Color32::from_rgb(255,58,66)))).count()
        }
        fn key(&mut self,key:Key,mods:Modifiers) -> usize {
            self.frame(mods,vec![Event::Key{key,physical_key:None,pressed:true,repeat:false,modifiers:mods}])
        }
        fn point(&self,at:f32,y:f32)->Pos2 {
            self.origin+vec2(8.+684.*at/12.,y)
        }
        fn click(&mut self,at:f32,y:f32,mods:Modifiers) {
            let pt=self.point(at,y);
            let click=|pressed|Event::PointerButton{pos:pt,button:PointerButton::Primary,pressed,modifiers:mods};
            self.frame(mods,vec![Event::PointerMoved(pt)]);
            self.frame(mods,vec![click(true)]);
            self.frame(mods,vec![click(false)]);
            self.frame(Modifiers::NONE,vec![]);
        }
    }

    fn ctrl()->Modifiers {Modifiers {ctrl:true,command:true,..Modifiers::NONE}}

    #[test]
    fn actual_timeline_input_selects_focused_row_and_toggles_exactly_once() {
        let mut h=Harness::new();
        h.click(1.7,62.,Modifiers::NONE);
        assert!(h.ed.track_selection.owner.is_some(),"plain subtitle click must focus a row");
        assert_eq!(h.ed.track_selection.objects,HashSet::from([Object::Sub(0)]));
        let at=h.ed.player.pos;
        h.key(Key::A,ctrl());
        assert_eq!(h.ed.track_selection.objects,HashSet::from([Object::Sub(0),Object::Sub(1),Object::Sub(2)]));
        assert_eq!(h.frame(Modifiers::NONE,vec![]),3,"all three visible selected shapes");
        h.click(4.7,62.,ctrl());
        assert_eq!(h.ed.track_selection.objects,HashSet::from([Object::Sub(0),Object::Sub(2)]));
        h.click(3.2,32.,ctrl());
        assert_eq!(h.ed.track_selection.objects,HashSet::from([Object::Sub(0),Object::Sub(2),Object::Range(0)]));
        h.key(Key::A,ctrl()|Modifiers::SHIFT);
        assert!(h.ed.track_selection.objects.contains(&Object::Sub(0)),"Ctrl+Shift+A must not select a row");
        h.key(Key::A,ctrl());
        assert_eq!(h.ed.track_selection.objects,HashSet::from([Object::Range(0),Object::Range(1)]));
        h.key(Key::Delete,Modifiers::NONE);
        assert_eq!((h.ed.e.ranges.len(),h.ed.e.subs.len()),(2,3),"do not turn legacy Delete into bulk delete");
        assert_eq!(h.ed.player.pos,at,"modified selection should not seek");
        assert_eq!((h.ed.e.a,h.ed.e.b),(0.,12.),"selection should not trim");
    }

    #[test]
    fn actual_timeline_shift_follows_visual_order_and_never_extends_across_rows() {
        let mut h=Harness::new();
        h.click(7.5,62.,Modifiers::NONE);
        h.click(1.7,62.,Modifiers::SHIFT);
        assert_eq!(h.ed.track_selection.objects,HashSet::from([Object::Sub(1),Object::Sub(2),Object::Sub(0)]));
        h.click(4.7,62.,Modifiers::SHIFT);
        assert_eq!(h.ed.track_selection.objects,HashSet::from([Object::Sub(1),Object::Sub(2)]));
        h.click(9.4,32.,Modifiers::SHIFT);
        assert_eq!(h.ed.track_selection.objects,HashSet::from([Object::Range(1)]));
        assert_eq!((h.ed.e.ranges[1].t0,h.ed.e.ranges[1].t1),(9.0,10.4));
    }

    #[test]
    fn actual_timeline_ctrl_a_in_text_selects_text_and_leaves_tracks_unchanged() {
        let mut h=Harness::new();
        h.click(1.7,62.,Modifiers::NONE); h.key(Key::A,ctrl());
        let row=h.ed.track_selection.objects.clone();
        let field=h.field.unwrap();
        h.ed.ctx.memory_mut(|m|m.request_focus(field));
        h.frame(Modifiers::NONE,vec![]);
        h.key(Key::A,ctrl());
        h.frame(Modifiers::NONE,vec![Event::Text("Новый".into())]);
        assert_eq!(h.input,"Новый");
        assert_eq!(h.ed.track_selection.objects,row);
        // Mouse can leave text and focus a different row in the same click.
        h.click(3.2,32.,Modifiers::NONE);
        h.key(Key::A,ctrl());
        assert_eq!(h.ed.track_selection.objects,HashSet::from([Object::Range(0),Object::Range(1)]));
    }
}
