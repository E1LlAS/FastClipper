//! Physical key positions keep Russian and English layouts interchangeable.
//! Only overrides are saved. An explicit None disables the action, while an
//! absent key follows the shipped default (including newly introduced actions).
use crate::w::{self, Kind, Pal};
use egui::{Event, Key, Modifiers, Ui};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod reset;

const CTRL:u8=2;
const SHIFT:u8=4;
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq,Eq)]
pub struct Chord { key:String, mask:u8 }
impl Chord {
    fn new(k:Key,mask:u8)->Self { Self{key:k.name().into(),mask} }
    fn text(&self)->String {
        let k=match self.key.as_str(){
            "Space"=>crate::t("Пробел"), "ArrowLeft"|"Left"=>"←", "ArrowRight"|"Right"=>"→",
            "ArrowUp"|"Up"=>"↑", "ArrowDown"|"Down"=>"↓", k=>k
        };
        format!("{}{}{}{}", if self.mask&2!=0{"Ctrl+"}else{""},if self.mask&1!=0{"Alt+"}else{""},if self.mask&4!=0{"Shift+"}else{""},k)
    }
    fn is_global(&self,pair:Option<(u32,u32)>)->bool {
        pair.is_some_and(|(k,m)|self.mask as u32==m && Key::ALL.iter().find(|code|code.name()==self.key)
            .is_some_and(|code|crate::studio_link::shortcuts::vk(*code)==Some(k)))
    }
}
fn modifiers(m:Modifiers)->u8 {m.alt as u8|((m.ctrl||m.command||m.mac_cmd) as u8)<<1|(m.shift as u8)<<2}
fn parts(event:&Event)->Option<(Key,u8,bool)> {
    let Event::Key{key,physical_key,pressed:true,modifiers:m,repeat,..}=event else{return None};
    Some((physical_key.unwrap_or(*key),modifiers(*m),*repeat))
}
macro_rules! commands {
    ($($a:ident, $name:literal,$k:ident,$mask:expr;)*)=>{
        #[derive(Clone, Copy, PartialEq,Eq,Debug)]
        pub(crate) enum Action{$($a,)*}
        impl Action {
            pub const ALL:&'static[Self]=&[$(Action::$a,)*];
            fn id(self)->&'static str{match self{$(Self::$a=>stringify!($a),)*}}
            fn title(self)->&'static str{match self{$(Self::$a=>crate::t($name),)*}}
            fn initial(self)->(Key,u8){match self{$(Self::$a=>(Key::$k,$mask),)*}}
        }
    }
}
commands!{
    Play,"Воспроизведение и пауза",Space,0;
    Back,"Кадр назад",ArrowLeft,0;
    Forward,"Кадр вперёд",ArrowRight,0;
    Back5,"На 5 секунд назад",ArrowLeft,SHIFT;
    Forward5,"На 5 секунд вперёд",ArrowRight,SHIFT;
    In,"Начало фрагмента",I,0;
    Out,"Конец фрагмента",O,0;
    Split,"Разрезать в позиции курсора",S,0;
    Marker,"Поставить или снять маркер",M,0;
    Remove,"Удалить выделенное",Delete,0;
    Duplicate,"Дублировать элемент",D,CTRL;
    Undo,"Отменить действие",Z,CTRL;
    Redo,"Вернуть действие",Y,CTRL;
    Save,"Сохранить проект",S,CTRL;
    Export,"Экспортировать",E,CTRL;
    Queue,"Добавить в очередь",Enter,CTRL;
    Full,"Полноэкранный монтаж",F11,0;
}
#[derive(Clone, Default, PartialEq,Eq,Debug,Serialize,Deserialize)]
#[serde(transparent)]
pub struct Bindings(BTreeMap<String, Option<Chord>>);
fn reserved(k:Key,m:u8)->bool {
    matches!(k, Key::Escape|Key::Tab|Key::Home|Key::End|Key::F6)
            ||(m&2!=0 && matches!(k,Key::C|Key::V|Key::A|Key::X|Key::Minus|Key::Plus|Key::Equals))
            ||(m&1!=0 && matches!(k,Key::F4|Key::ArrowLeft|Key::ArrowRight))
            ||(m==0&&k==Key::Enter)
}

/// A global shortcut is active in every program, including text fields.
pub(crate) fn system_shortcut(k:u32,m:u32)->bool {
    let Some(key)=Key::ALL.iter().copied().find(|&v|crate::studio_link::shortcuts::vk(v)==Some(k))
        else{return true;};
    !(1..=7).contains(&m) || reserved(key,m as u8)
        || (m==4 && matches!(k,48..=57|65..=90))
        || (m==2 && matches!(key,Key::S|Key::W|Key::P|Key::F|Key::O|Key::N|Key::T|Key::L|Key::R|Key::Z|Key::Y))
}
#[test]
fn obs_global_keeps_windows_editing_and_uppercase_letters_free(){
    for (key,mask) in [(0x43,2),(0x56,2),(0x41,2),(0x58,2),(0x5a,2),(0x73,1),(0x59,4),(0x31,4),(0x78,0),(0x78,8)]{
        assert!(system_shortcut(key,mask));
    }
    assert!(!system_shortcut(0x78,3));
    assert!(!system_shortcut(0x78,4));
}

impl Bindings{
    pub fn empty(&self)->bool { self.0.is_empty() }
    fn chord(&self,act:Action)->Option<Chord>{
        if let Some(chord)=self.0.get(act.id()){return chord.clone()}
        let (key,mask)=act.initial();Some(Chord::new(key,mask))
    }
    pub fn hint(&self,act:Action,text:&str)->String{
        self.chord(act).map_or_else(||text.into(),|c|format!("{text}  ·  {}",c.text()))
    }
    pub fn resolve(&self,event:&Event)->Option<Action>{
        let (key,mask,repeat)=parts(event)?;
        self.matching(key,mask).filter(|a|!repeat||matches!(a,Action::Back|Action::Forward|Action::Back5|Action::Forward5))
    }
    fn matching(&self,key:Key,mask:u8)->Option<Action>{
        for &a in Action::ALL{
            let custom=self.0.get(a.id());
            if let Some(c)=custom {
                if c.as_ref().is_some_and(|c|c.mask==mask && c.key==key.name()){return Some(a)}
            } else if a.initial()==(key,mask){return Some(a)}
        }
        // Keep familiar secondary shortcuts until the corresponding command is customised.
        match (key,mask) {
            (Key::B,CTRL) if !self.0.contains_key(Action::Split.id())=>Some(Action::Split),
            (Key::Z,6) if !self.0.contains_key(Action::Redo.id())=>Some(Action::Redo),
            _=>None,
        }
    }
    pub fn global_conflict(&self,k:u32,m:u32)->Option<&'static str>{
        Key::ALL.iter().copied().find(|&key|crate::studio_link::shortcuts::vk(key)==Some(k))
            .and_then(|key|self.matching(key,m as u8)).map(Action::title)
    }
    fn assign(&mut self,a:Action,k:Key,m:u8,global:Option<(u32,u32)>)->Result<(),String>{
        if reserved(k,m){
            return Err(crate::t("Это сочетание занято навигацией, вводом текста или Windows.").into())
        }
        let chord=Chord::new(k,m);
        if chord.is_global(global){return Err(crate::t("Сочетание уже сохраняет повтор OBS. Выбери другое.").into())}
        if let Some(old)=self.matching(k,m).filter(|&b|b!=a){return Err(crate::tf!("Уже назначено для «{}». Сначала отключи эту команду.",old.title()))}
        // Never allow a secondary shortcut to eclipse a user's reassignment.
        if (k,m)==a.initial(){self.0.remove(a.id());}else{self.0.insert(a.id().into(),Some(chord));}
        Ok(())
    }
}
// A literal key and the same key with modifiers must share the same glyph.
// Normal arrow buttons are navigation actions and get a different icon/ink.
fn key_button(ui: &mut Ui, p: &Pal, title: &str, width: f32, listening: bool) -> egui::Response {
    let Some(arrow @ ('←' | '→' | '↑' | '↓')) = title.chars().last() else {
        return w::button_exact(ui, p, title, if listening { Kind::Accent } else { Kind::Soft }, width);
    };
    let (prefix, symbol) = title.split_at(title.len() - arrow.len_utf8());
    let (rect, response) = ui.allocate_exact_size(egui::vec2(width, w::CTL_H), egui::Sense::click());
    w::paint_named_button_frame(ui, p, rect, &response, title, Kind::Soft, true);
    if ui.is_rect_visible(rect) {
        let center = w::painted_rect(ui, p, &response, rect).center();
        let line = ui.painter().layout_no_wrap(prefix.into(), w::fb(w::T_TEXT), p.text);
        let icon_size = 16.;
        let text_width = line.size().x + if prefix.is_empty() { 0. } else { 2. };
        let x = center.x - (text_width + icon_size) * 0.5;
        if !prefix.is_empty() {
            let y = w::label_top(ui.painter(), &line, center.y);
            ui.painter().galley(egui::pos2(x, y), line, p.text);
        }
        let at = egui::pos2(center.x + text_width * 0.5, center.y);
        w::icon(ui, at, w::icon_parts(symbol).0.unwrap_or(arrow), icon_size, p.text);
    }
    response
}

#[derive(Default)]
pub(crate) struct Picker {
    listen: Option<Action>,
    warning: String,
    reset: reset::Reset,
}
impl Picker{
    pub fn cancel(&mut self) {
        self.listen = None;
        self.warning.clear();
        self.reset = reset::Reset::default();
    }
    pub fn render(&mut self,ui:&mut Ui,p:&Pal,b:&mut Bindings,global:Option<(u32,u32)>,obs_tip:Option<String>)->bool {
        let mut obs=false;
        if let Some(act)=self.listen {
            let capture=ui.input_mut(|input|{
                let mut picked=None;
                input.events.retain(|e|{
                    if let Some((k,m,rep))=parts(e) {
                        if !rep && picked.is_none(){picked=Some((k,m));}
                        return false
                    }
                    !matches!(e,Event::Text(_))
                });
                picked
            });
            if let Some((k,m))=capture{
                if k==Key::Escape{self.listen=None;self.warning.clear();}
                else{match b.assign(act,k,m,global){
                    Ok(())=>{self.listen=None;self.warning.clear();}
                    Err(s)=>self.warning=s
                }}
            }
        }
        self.sync_reset(ui, b);
        ui.horizontal_wrapped(|ui|{
            self.reset_button(ui, p, b);
            if w::button(ui,p,"Глобальная клавиша OBS",Kind::Soft).clicked(){obs=true;}
            w::label(ui,p,obs_tip.as_deref().unwrap_or(crate::t("Отключена")),w::T_HINT,true);
        });
        self.reset_details(ui, p, b, global);
        if self.listen.is_none()&&!self.warning.is_empty(){w::wrap(ui,p,&self.warning,w::T_HINT,false);}
        w::wrap(ui,p,crate::t("Остальные сочетания работают только в редакторе. Нажми на клавишу и введи новое сочетание. Esc отменяет ввод."),w::T_HINT,true);
        // All three groups share their column edges. Reserve room for Clear
        // even on unassigned rows and for the listening prompt before capture.
        let gap = w::GAP_L;
        let widest = Action::ALL.iter().map(|act| {
            ui.painter().layout_no_wrap(act.title().into(), w::f(w::T_TEXT), p.text).size().x.ceil()
        }).fold(0., f32::max);
        let key_width = Action::ALL.iter()
            .filter_map(|&act| b.chord(act))
            .map(|chord| w::button_width(ui, &chord.text()))
            .fold(148., f32::max)
            .max(w::button_width(ui, crate::t("Нажми клавиши…")))
            .max(w::button_width(ui, crate::t("Не назначено")));
        let clear_width = w::button_width(ui, "Снять");
        let room = ui.available_width() - key_width - clear_width - gap * 2.;
        let stacked = room < widest;
        let label_width = room.min(w::FORM_LABEL.max(widest));
        for &act in Action::ALL {
            if act==Action::Play || act==Action::In || act==Action::Save {
                ui.add_space(7.);
                w::title(ui,p,match act{Action::Play=>crate::t("Просмотр"),Action::In=>crate::t("Монтаж"),_=>crate::t("Сохранение и вид")},w::T_HEAD);
                ui.separator();
            }
            let listening=self.listen==Some(act);
            let current=b.chord(act);
            if stacked {
                w::wrap(ui, p, act.title(), w::T_TEXT, false);
            }
            ui.horizontal_wrapped(|ui|{
                ui.spacing_mut().item_spacing.x = gap;
                if !stacked {
                    w::form_label(ui, p, act.title(), label_width, false);
                }
                let title=if listening{crate::t("Нажми клавиши…").to_string()}else{current.as_ref().map_or_else(||crate::t("Не назначено").into(),Chord::text)};
                if key_button(ui, p, &title, key_width, listening).clicked(){
                    self.cancel();
                    self.listen=if listening{None}else{Some(act)};
                }
                if current.is_some() && w::button(ui,p,"Снять",Kind::Ghost).on_hover_text(crate::t("Отключить сочетание")).clicked(){
                    self.cancel();
                    b.0.insert(act.id().into(),None);
                }
            });
            if listening && !self.warning.is_empty(){w::wrap(ui,p,&self.warning,w::T_HINT,false);}
        }
        obs
    }
}
#[cfg(test)]mod tests{
    use super::*;
    #[test]
    fn shortcut_buttons_share_columns_across_groups_and_locales() {
        for language in [crate::i18n::Language::En, crate::i18n::Language::Ru] {
            crate::i18n::set(language);
            let ctx = egui::Context::default();
            w::setup_fonts(&ctx);
            let p = w::palette("dark");
            let mut shortcuts = Bindings::default();
            let mut picker = Picker::default();
            for width in [760., 548., 324.] {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 2200.))),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    picker.render(ui, &p, &mut shortcuts, None, None);
                });
                out.textures_delta.clear();
                let clear = w::test_button_rects(&ctx, "Снять");
                assert_eq!(clear.len(), Action::ALL.len());
                for r in &clear {
                    assert!((r.left() - clear[0].left()).abs() < 0.6 && r.right() <= width + 1.);
                }
                let first = w::test_button_rect(&ctx, "I").unwrap();
                for key in ["O", "Ctrl+S", "F11"] {
                    let r = w::test_button_rect(&ctx, key).unwrap();
                    assert!((first.left() - r.left()).abs() < 0.6 && first.width() == r.width());
                }
            }
        }
    }
    #[test]fn no_conflicts_default_and_remaps_persist(){
        let mut b=Bindings::default();
        for &a in Action::ALL{let(k,m)=a.initial();assert_eq!(b.matching(k,m),Some(a));}
        assert!(b.assign(Action::Save,Key::D,CTRL,None).is_err());
        assert!(b.assign(Action::Save,Key::F9,3,Some((120,3))).is_err());
        b.assign(Action::Save,Key::F8,SHIFT,None).unwrap();
        b.0.insert(Action::Split.id().into(),None);
        let b:Bindings=serde_json::from_slice(&serde_json::to_vec(&b).unwrap()).unwrap();
        assert_eq!(b.matching(Key::F8,SHIFT),Some(Action::Save));
        assert_eq!(b.matching(Key::S,CTRL),None);
        assert_eq!(b.matching(Key::B,CTRL),None);
        assert_eq!(b.matching(Key::S,0),None);
    }
    #[test]fn physical_key_has_priority_and_destructive_actions_ignore_repeat(){
        let b=Bindings::default();
        let physical=|k,repeat|Event::Key{key:Key::Q,physical_key:Some(k),pressed:true,repeat,modifiers:Modifiers::NONE};
        assert_eq!(b.resolve(&physical(Key::S,false)),Some(Action::Split));
        assert_eq!(b.resolve(&physical(Key::Delete,true)),None);
        assert_eq!(b.resolve(&physical(Key::ArrowLeft,true)),Some(Action::Back));
    }
}
