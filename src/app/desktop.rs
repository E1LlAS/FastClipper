use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
enum Item {
    Folder(u64),
    Channel(String),
    Video(String),
}
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
struct Folder {
    id: u64,
    parent: u64,
    name: String,
    pins: Vec<Item>,
}
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub(crate) struct Desktop {
    slots: Vec<(u64, Item, usize)>,
    current: u64,
    root: Vec<Item>,
    folders: Vec<Folder>,
}
impl Desktop {
    pub fn empty(&self) -> bool {
        self.folders.is_empty() && self.root.is_empty()
    }
    fn folder(&self, id: u64) -> Option<&Folder> {
        self.folders.iter().find(|f| f.id == id && id != 0)
    }
    fn pins(&self, id: u64) -> &[Item] {
        self.folder(id).map_or(&self.root, |f| &f.pins)
    }
    fn pins_mut(&mut self, id: u64) -> &mut Vec<Item> {
        if id == 0 {
            return &mut self.root;
        }
        &mut self.folders.iter_mut().find(|f| f.id == id).unwrap().pins
    }
    fn path(&self, mut id: u64) -> Vec<u64> {
        let mut v = vec![];
        while let Some(f) = self.folder(id) {
            if v.contains(&id) {
                break;
            }
            v.push(id);
            id = f.parent;
        }
        v.push(0);
        v.reverse();
        v
    }
    fn title(&self, id: u64) -> &str {
        self.folder(id).map_or("Рабочий стол", |f| f.name.as_str())
    }
    fn breadcrumb(&self, id: u64) -> String {
        self.path(id)
            .into_iter()
            .map(|k| self.title(k))
            .collect::<Vec<_>>()
            .join("  /  ")
    }
    fn duplicate(&self, parent: u64, name: &str, except: u64) -> bool {
        self.folders.iter().any(|f| {
            f.parent == parent && f.id != except && f.name.to_lowercase() == name.to_lowercase()
        })
    }
    fn name(&mut self, id: Option<u64>, text: &str) -> Result<(), &'static str> {
        let name = text.trim();
        if name.is_empty() || name.chars().count() > 60 {
            return Err("Введи название от 1 до 60 символов");
        }
        let parent = id
            .and_then(|k| self.folder(k))
            .map_or(self.current, |f| f.parent);
        if self.duplicate(parent, name, id.unwrap_or(0)) {
            return Err("Такая папка уже есть");
        }
        if let Some(id) = id {
            if let Some(f) = self.folders.iter_mut().find(|f| f.id == id) {
                f.name = name.into()
            }
        } else {
            let id = loop {
                let k = rand::random::<u64>();
                if k != 0 && self.folder(k).is_none() {
                    break k;
                }
            };
            self.folders.push(Folder {
                id,
                parent,
                name: name.into(),
                pins: vec![],
            });
        }
        Ok(())
    }
    fn place(&mut self, items: &[Item], target: u64, moving: bool) -> Result<(), &'static str> {
        if target != 0 && self.folder(target).is_none() {
            return Err("Папка не найдена");
        }
        for item in items {
            if let Item::Folder(k) = item {
                let Some(f) = self.folder(*k) else {
                    return Err("Папка не найдена");
                };
                if self.path(target).contains(k) {
                    return Err("Нельзя переместить папку внутрь себя");
                }
                if self.duplicate(target, &f.name, *k) {
                    return Err("Внутри уже есть папка с таким именем");
                }
            }
        }
        if moving && target != self.current {
            self.slots
                .retain(|(f, i, _)| *f != self.current || !items.contains(i));
        }
        for item in items {
            if let Item::Folder(k) = item {
                self.folders.iter_mut().find(|f| f.id == *k).unwrap().parent = target;
            } else {
                if moving && self.current != target {
                    let from = self.current;
                    self.pins_mut(from).retain(|v| v != item);
                }
                let list = self.pins_mut(target);
                if !list.contains(item) {
                    list.push(item.clone());
                }
            }
        }
        Ok(())
    }
    fn arrange(&mut self, items: &[Item], drag: Option<(&Item, usize)>) -> Vec<(Item, usize)> {
        let at = self.current;
        let mut used = HashSet::new();
        let mut result = vec![];
        let keys: HashSet<_> = items.iter().collect();
        let mut placed = HashSet::new();
        self.slots.retain(|(f, i, _)| *f != at || keys.contains(i));
        for (f, item, n) in &self.slots {
            if *f == at && *n < items.len() + 512 && used.insert(*n) && placed.insert(item.clone())
            {
                result.push((item.clone(), *n))
            }
        }
        let mut next = 0;
        for i in items {
            if !placed.insert(i.clone()) {
                continue;
            }
            while used.contains(&next) {
                next += 1
            }
            result.push((i.clone(), next));
            next += 1;
        }
        if let Some((i, dst)) = drag {
            if let Some(src) = result.iter().find(|(k, _)| k == i).map(|(_, n)| *n) {
                for (_, slot) in &mut result {
                    if *slot == dst {
                        *slot = src
                    } else if *slot == src {
                        *slot = dst
                    }
                }
            }
        }
        self.slots.retain(|(f, _, _)| *f != at);
        self.slots
            .extend(result.iter().map(|(i, n)| (at, i.clone(), *n)));
        result
    }
    fn remove(&mut self, item: &Item) {
        if let Item::Folder(k) = item {
            let Some(parent) = self.folder(*k).map(|f| f.parent) else {
                return;
            };
            let mut children = std::collections::HashMap::<u64, Vec<u64>>::new();
            for f in &self.folders {
                children.entry(f.parent).or_default().push(f.id);
            }
            let mut removed = HashSet::new();
            let mut pending = vec![*k];
            while let Some(id) = pending.pop() {
                if id != 0 && removed.insert(id) {
                    pending.extend(children.remove(&id).unwrap_or_default());
                }
            }
            if removed.contains(&self.current) {
                self.current = if removed.contains(&parent) { 0 } else { parent };
            }
            self.folders.retain(|f| !removed.contains(&f.id));
            self.slots.retain(|(at, i, _)| {
                !removed.contains(at) && !matches!(i, Item::Folder(id) if removed.contains(id))
            });
        } else {
            let at = self.current;
            self.slots.retain(|(f, i, _)| *f != at || i != item);
            self.pins_mut(at).retain(|i| i != item)
        }
    }
    pub(super) fn remove_videos(&mut self, ids: &HashSet<String>) {
        let keep = |item: &Item| !matches!(item,Item::Video(key) if ids.contains(key));
        self.root.retain(keep);
        for f in &mut self.folders {
            f.pins.retain(keep);
        }
        self.slots.retain(|(_, item, _)| keep(item));
    }
    pub(super) fn replace_channel(&mut self, old: &str, next: Option<&str>) {
        for list in
            std::iter::once(&mut self.root).chain(self.folders.iter_mut().map(|f| &mut f.pins))
        {
            let mut seen = HashSet::new();
            list.retain_mut(|i| {
                if let Item::Channel(k) = i {
                    if k == old {
                        if let Some(new) = next {
                            *k = new.to_owned()
                        } else {
                            return false;
                        }
                    }
                }
                seen.insert(i.clone())
            })
        }
    }
}
enum Dialog {
    Name(Option<u64>, String, bool),
    Add(usize, String, Vec<Item>),
    To(Vec<Item>, bool),
    Delete(u64),
}
#[derive(Default, PartialEq, Eq)]
enum StartStep {
    #[default]
    Choose,
    Streamer,
    Clip,
}
#[derive(Default)]
pub(super) struct State {
    step: StartStep,
    pub(super) tidy: bool,
    selection: Vec<String>,
    pub(super) start: bool,
    pub(super) advanced: bool,
    pub(super) focus: bool,
    pub(super) settings: usize,
    pub(super) pick: bool,
    dialog: Option<Dialog>,
    error: String,
}
impl State {
    fn show(&mut self, d: Dialog) {
        self.dialog = Some(d);
        self.error.clear()
    }
    fn send(&mut self, items: Vec<Item>) {
        self.show(Dialog::To(items, false))
    }
}
fn folder_icon(ui: &Ui, r: Rect, filled: bool) {
    let paint = ui.painter();
    let ink = Color32::from_rgb(112, 54, 213);
    paint.rect_filled(
        r.shrink2(vec2(2., 0.)).with_max_x(r.center().x - 4.),
        7,
        ink,
    );
    paint.rect_filled(r.shrink2(vec2(2., 0.)).with_min_y(r.top() + 7.), 7, ink);
    if filled {
        paint.rect_filled(
            r.shrink2(vec2(7., 0.)).with_min_y(r.top() + 12.),
            4,
            Color32::from_rgb(213, 189, 255),
        );
    }
    paint.rect_filled(
        r.with_min_y(r.top() + 16.),
        8,
        Color32::from_rgb(174, 123, 255),
    );
    paint.rect_filled(
        r.with_min_y(r.top() + 18.),
        8,
        Color32::from_rgb(143, 76, 250),
    );
}
fn clip_name(c: &Clip) -> String {
    if !c.title.trim().is_empty() {
        c.title.clone()
    } else if !c.login.is_empty() {
        crate::kick::slug(&c.login).into()
    } else {
        "Клип".into()
    }
}
fn nick(s: &Streamer) -> &str {
    if s.name.is_empty() {
        crate::kick::slug(&s.login)
    } else {
        &s.name
    }
}
fn truncate(ui: &Ui, t: &str, width: f32) -> String {
    fit_text(ui.painter(), t, w::f(w::T_TEXT), width, false)
}
impl App {
    pub(super) fn pin_videos(&mut self, clips: &[Clip]) {
        self.desk
            .send(clips.iter().map(|c| Item::Video(c.id.clone())).collect());
    }
    pub(super) fn pin_channel(&mut self, key: &str) {
        self.desk.send(vec![Item::Channel(key.into())]);
    }
    fn save_desktop(&self, d: Desktop) {
        self.set_cfg(move |c| c.desktop = d);
    }
    pub(super) fn desktop_dialog(&mut self, ui: &mut Ui, p: &Pal) {
        let Some(mut dialog) = self.desk.dialog.take() else {
            return;
        };
        let mut d = self.cfg(|c| c.desktop.clone());
        let mut done = false;
        let mut cancel = false;
        let mut added = None;
        let result=egui::Modal::new(Id::unique("desktop_modal")).backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(20)).show(ui.ctx(),|ui|{
            ui.set_width(410.);
            match &mut dialog{
                Dialog::Name(id,text,focus)=>{
                    w::title(ui,p,if id.is_some(){"Переименовать папку"}else{"Новая папка"},w::T_TITLE);
                    let input=w::input(ui,p,text,"Название",ui.available_width());
                    if *focus{input.request_focus();*focus=false;}
                    if input.changed(){self.desk.error.clear()}
                    ui.horizontal(|ui|{
                        if w::button(ui,p,if id.is_some(){"Сохранить"}else{"Создать"},Kind::Accent).clicked()||ui.input(|i|i.key_pressed(Key::Enter)){
                            match d.name(*id,text){Ok(())=>done=true,Err(msg)=>self.desk.error=msg.into()}
                        }
                        cancel|=w::button(ui,p,"Отмена",Kind::Soft).clicked();
                    });
                }
                Dialog::Delete(k)=>{
                    w::title(ui,p,"Удалить папку?",w::T_TITLE);
                    w::wrap(ui,p,format!("«{}» и все вложенные папки вместе с ярлыками исчезнут с рабочего стола. Клипы останутся в библиотеке, слежение продолжится.",d.title(*k)),w::T_TEXT,false);
                    ui.horizontal(|ui|{
                        cancel|=w::button(ui,p,"Отмена",Kind::Soft).clicked();
                        if w::button(ui,p,"Удалить папку",Kind::Danger).clicked(){d.remove(&Item::Folder(*k));done=true;}
                    });
                }
                Dialog::To(items,moving)=>{
                    w::title(ui,p,if *moving{"Переместить"}else{"Добавить на рабочий стол"},w::T_TITLE);
                    let mut targets=vec![0];
                    targets.extend(d.folders.iter().map(|f|f.id));
                    let mut dest=None;
                    egui::ScrollArea::vertical().max_height(280.).show(ui,|ui|{
                        for k in targets{
                            if *moving && (k==d.current||items.iter().any(|i|matches!(i,Item::Folder(id) if d.path(k).contains(id)))){continue}
                            let path=d.breadcrumb(k);
                            let name=fit_text(ui.painter(),&path,w::f(w::T_TEXT),365.,true);
                            if w::button_sized(ui,p,&name,Kind::Soft,410.).on_hover_text(path).clicked(){dest=Some(k);}
                        }
                    });
                    if let Some(k)=dest{match d.place(items,k,*moving){
                        Ok(())=>{added=Some(k);done=true},Err(msg)=>self.desk.error=msg.into()
                    }}
                    cancel|=w::button(ui,p,"Отмена",Kind::Soft).clicked();
                }
                Dialog::Add(kind,query,selected)=>{
                    w::title(ui,p,truncate(ui,d.title(d.current),360.),w::T_TITLE);
                    if w::seg(ui,p,"desk_source",&["Стримеры","Клипы"],kind){query.clear()}
                    w::input(ui,p,query,"Поиск",410.);
                    let q=query.trim().to_lowercase();
                    let existing=d.pins(d.current);
                    let store=self.store.lock().unwrap();
                    let mut rows=Vec::new();
                    let mut badges=std::collections::HashMap::new();
                    if *kind==0{
                        for s in store.cfg.streamers.iter().filter(|s|s.linked_to.is_none()){
                            let linked=store.cfg.streamers.iter().filter(|r|r.login==s.login||r.linked_to.as_ref()==Some(&s.login)).collect::<Vec<_>>();
                            let mut label=nick(s).to_string();
                            if !label.to_lowercase().contains(&q){
                                let Some(r)=linked.iter().find(|r|format!("{} {}",crate::kick::site(&r.login),crate::kick::slug(&r.login)).to_lowercase().contains(&q))else{continue};
                                label=format!("{label} · {} {}",crate::kick::site(&r.login),crate::kick::slug(&r.login));
                            }
                            badges.insert(s.login.clone(),linked.iter().map(|r|crate::kick::site(&r.login)).collect::<Vec<_>>());
                            rows.push((Item::Channel(s.login.clone()),label));
                        }
                    }else{
                        for c in store.clips.iter().chain(self.editor.recording_drafts()){
                            rows.push((Item::Video(c.id.clone()),format!("{} · {}  {}  {}",clip_name(c),crate::kick::slug(&c.login),fmt_len(c.duration.round()),c.created)));
                        }
                    }
                    drop(store);
                    rows.retain(|(i,name)|!existing.contains(i)&&name.to_lowercase().contains(&q));
                    if rows.is_empty(){w::label(ui,p,if q.is_empty(){"Больше нечего добавить"}else{"Ничего не найдено"},w::T_HINT,true);}
                    if rows.is_empty() && q.is_empty() && w::button(ui,p,if *kind==0{"Добавить стримера"}else{"К клипам"},Kind::Soft).clicked(){
                        self.desk.start=*kind==0;
                        self.desk.focus=*kind==0;
                        self.go_tab(0,self.now());
                        cancel=true;
                    }
                    egui::ScrollArea::vertical().id_salt(("pin",*kind,query.as_str())).max_height(285.).show_rows(ui,w::CTL_H,rows.len(),|ui,range|{
                        for i in range{
                            let (key,title)=&rows[i];
                            let mut on=selected.contains(key);
                            let changed=ui.horizontal(|ui|{
                                let changed=w::check(ui,p,&mut on,&truncate(ui,title,if *kind==0{270.}else{360.})).on_hover_text(title).changed();
                                if let Item::Channel(k)=key && let Some(sites)=badges.get(k){
                                    for site in sites{
                                        let (r,_)=ui.allocate_exact_size(vec2(20.,20.),Sense::hover());
                                        w::paint_platform(ui,r,site);
                                    }
                                }
                                changed
                            }).inner;
                            if changed{
                                if on{selected.push(key.clone())}else{selected.retain(|v|v!=key)}
                            }
                        }
                    });
                    ui.horizontal(|ui|{
                        if w::button_dim(ui,p,&format!("Добавить ({})",selected.len()),Kind::Accent,!selected.is_empty(),false).clicked()&&!selected.is_empty(){
                            done=d.place(selected,d.current,false).is_ok();
                        }
                        cancel|=w::button(ui,p,"Отмена",Kind::Soft).clicked();
                    });
                }
            }
            if !self.desk.error.is_empty(){w::label(ui,p,&self.desk.error,w::T_HINT,false);}
        });
        if done {
            if let Some(k) = added {
                self.say_ok(format!("Готово · {}", d.title(k)));
                if self.tab != DESKTOP_TAB {
                    d.current = k
                }
            }
            self.save_desktop(d)
        } else if !cancel && !result.should_close() {
            self.desk.dialog = Some(dialog)
        }
    }

    pub(super) fn tab_desktop(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        let (mut d, people) = self.cfg(|c| (c.desktop.clone(), c.streamers.clone()));
        if d.folder(d.current).is_none() {
            d.current = 0;
        }
        let at = d.current;
        let mut enter = None;
        let mut drop_to = None;
        let mut reposition = None;
        let mut detach = None;
        let mut watch = None;
        let mut items: Vec<_> = d
            .folders
            .iter()
            .filter(|f| f.parent == at)
            .map(|f| Item::Folder(f.id))
            .collect();
        items.extend_from_slice(d.pins(at));
        let layout = d.arrange(&items, None);
        ui.horizontal(|ui| {
            let path = d.path(at);
            let budget = (ui.available_width() - 310.).max(200.);
            if path.len() > 1 {
                if w::button_compact(ui, p, "Назад", Kind::Soft, true)
                    .clicked()
                {
                    enter = Some(path[path.len() - 2]);
                }
            }
            for (index, k) in path.iter().enumerate() {
                if index != 0 && index + 2 < path.len() {
                    continue;
                }
                if index != 0 {
                    w::label(
                        ui,
                        p,
                        if index > 1 && index + 2 == path.len() {
                            "… /"
                        } else {
                            "/"
                        },
                        w::T_TEXT,
                        true,
                    );
                }
                let full = d.title(*k);
                let label = fit_text(
                    ui.painter(),
                    full,
                    w::fb(w::T_HEAD),
                    budget / path.len().min(3) as f32,
                    false,
                );
                let r = ui
                    .add(
                        egui::Label::new(
                            egui::RichText::new(label)
                                .font(w::fb(w::T_HEAD))
                                .color(if *k == at { p.text } else { p.muted }),
                        )
                        .sense(Sense::click()),
                    )
                    .on_hover_text(d.breadcrumb(*k));
                if *k != at {
                    if r.clicked() {
                        enter = Some(*k)
                    }
                    if let Some(i) = r.dnd_release_payload::<Item>() {
                        drop_to = Some(((*i).clone(), *k))
                    }
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::button(ui, p, "Добавить", Kind::Accent).clicked() {
                    self.desk.show(Dialog::Add(0, String::new(), vec![]));
                }
                if w::button(ui, p, "Новая папка", Kind::Soft).clicked() {
                    self.desk.show(Dialog::Name(None, String::new(), true));
                }
                if (at != 0 || !items.is_empty())
                    && w::button(ui, p, "⋯", Kind::Soft)
                        .on_hover_text("Действия")
                        .clicked()
                {
                    self.desk.tidy = !self.desk.tidy;
                }
            });
        });
        if self.desk.tidy {
            ui.horizontal(|ui| {
                if w::button(ui, p, "Выровнять по сетке", Kind::Soft).clicked() {
                    d.slots.retain(|(f, _, _)| *f != at);
                    self.save_desktop(d.clone());
                    self.desk.tidy = false;
                }
                if at != 0 && w::button(ui, p, "Переименовать", Kind::Soft).clicked() {
                    self.desk
                        .show(Dialog::Name(Some(at), d.title(at).into(), true));
                    self.desk.tidy = false;
                }
                if at != 0 && w::button(ui, p, "Удалить папку…", Kind::Soft).clicked() {
                    self.desk.show(Dialog::Delete(at));
                    self.desk.tidy = false;
                }
            });
        }
        ui.add_space(6.);
        ui.separator();
        let live = self.eng.status.lock().unwrap().clone();
        let cols = ((ui.available_width() - 12.) / 158.).floor().max(1.) as usize;
        let step = vec2(((ui.available_width() - 12.) / cols as f32).floor(), 152.);
        let videos: std::collections::HashMap<_, _> = {
            let ids: HashSet<_> = items
                .iter()
                .filter_map(|i| {
                    if let Item::Video(k) = i {
                        Some(k.as_str())
                    } else {
                        None
                    }
                })
                .collect();
            let store = self.store.lock().unwrap();
            store
                .clips
                .iter()
                .chain(self.editor.recording_drafts())
                .filter(|c| ids.contains(c.id.as_str()))
                .map(|c| (c.id.clone(), c.clone()))
                .collect()
        };
        self.desk.selection.retain(|k| videos.contains_key(k));
        if !self.desk.selection.is_empty() {
            let selected: Vec<_> = self
                .desk
                .selection
                .iter()
                .filter_map(|k| videos.get(k).cloned())
                .collect();
            ui.horizontal_wrapped(|ui| {
                w::label(
                    ui,
                    p,
                    format!("Выбрано · {}", selected.len()),
                    w::T_TEXT,
                    true,
                );
                if w::button(ui, p, "Редактор", Kind::Soft).clicked() {
                    match self.editor.open_many(&selected) {
                        Ok(_) => self.go_tab(1, now),
                        Err(e) => self.say_err(e),
                    }
                }
                if selected.len() > 1 && w::button(ui, p, "Подборка", Kind::Soft).clicked()
                {
                    match crate::compilation::Dialog::new(selected.clone(), &self.eng.cfg()) {
                        Ok(d) => self.compilation_dlg = Some(d),
                        Err(e) => self.say_err(e),
                    }
                }
                if !d.folders.is_empty() && w::button(ui, p, "Переместить…", Kind::Soft).clicked()
                {
                    self.desk.show(Dialog::To(
                        self.desk
                            .selection
                            .iter()
                            .cloned()
                            .map(Item::Video)
                            .collect(),
                        true,
                    ));
                }
                if w::button(ui, p, "Снять выбор", Kind::Ghost).clicked() {
                    self.desk.selection.clear();
                }
            });
        }
        let height = ui.available_height();
        egui::ScrollArea::vertical()
            .id_salt(("workspace", at))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let start = ui.cursor().min;
                let grid = |slot: usize| {
                    Rect::from_min_size(
                        start + vec2((slot % cols) as f32 * step.x, (slot / cols) as f32 * step.y),
                        step,
                    )
                    .shrink(5.)
                };
                let bottom = layout.iter().map(|(_, s)| *s).max().unwrap_or(0) / cols + 2;
                let area = Rect::from_min_size(
                    start,
                    vec2(step.x * cols as f32, (bottom as f32 * step.y).max(height)),
                );
                ui.allocate_rect(area, Sense::hover());
                if items.is_empty() {
                    let center = area.center();
                    folder_icon(
                        ui,
                        Rect::from_center_size(center - vec2(0., 54.), vec2(88., 64.)),
                        false,
                    );
                    ui.painter().text(
                        center,
                        Align2::CENTER_CENTER,
                        if at == 0 {
                            "Собери проект"
                        } else {
                            "Папка пуста"
                        },
                        w::fb(w::T_TITLE),
                        p.text,
                    );
                    ui.painter().text(
                        center + vec2(0., 28.),
                        Align2::CENTER_CENTER,
                        "Добавь стримеров и клипы из библиотеки",
                        w::f(w::T_TEXT),
                        p.muted,
                    );
                }
                let mut over_folder = false;
                for (item, slot) in &layout {
                    let tile = grid(*slot);
                    if !ui.is_rect_visible(tile) {
                        continue;
                    }
                    let id = ui.make_persistent_id(("tile", at, item));
                    let r = ui.interact(tile, id, Sense::click_and_drag());
                    r.dnd_set_drag_payload(item.clone());
                    let drop = r.dnd_hover_payload::<Item>().is_some_and(|v| *v != *item);
                    if r.hovered() || drop || r.dragged() {
                        ui.painter().rect_filled(
                            tile,
                            12,
                            if drop {
                                p.accent.gamma_multiply(0.25)
                            } else {
                                p.soft
                            },
                        );
                    }
                    let media =
                        Rect::from_center_size(tile.center_top() + vec2(0., 52.), vec2(126., 74.));
                    let title: String;
                    let mut sub = String::new();
                    let mut tip = None;
                    match item {
                        Item::Folder(k) => {
                            if drop {
                                over_folder = true;
                                if let Some(i) = r.dnd_release_payload::<Item>() {
                                    drop_to = Some(((*i).clone(), *k));
                                }
                            }

                            title = d.title(*k).to_owned();
                            let count = d.pins(*k).len()
                                + d.folders.iter().filter(|f| f.parent == *k).count();
                            folder_icon(
                                ui,
                                Rect::from_center_size(media.center(), vec2(89., 66.)),
                                count > 0,
                            );
                            sub = if count == 0 {
                                "Пусто".into()
                            } else {
                                format!(
                                    "{count} {}",
                                    match (count % 100, count % 10) {
                                        (11..=14, _) => "объектов",
                                        (_, 1) => "объект",
                                        (_, 2..=4) => "объекта",
                                        _ => "объектов",
                                    }
                                )
                            };
                            tip = Some("Открыть двойным щелчком".to_owned());
                            if r.double_clicked() {
                                enter = Some(*k)
                            }
                        }
                        Item::Video(key) => {
                            if let Some(c) = videos.get(key) {
                                if !self.thumbs.contains_key(key)
                                    && self
                                        .thumbs
                                        .values()
                                        .filter(|v| matches!(v, Thumb::Loading))
                                        .count()
                                        < 4
                                {
                                    self.want_thumb(c);
                                }
                                title = clip_name(c);
                                sub = fmt_len(c.duration.round());
                                ui.painter().rect_filled(media, 8, Color32::BLACK);
                                if let Some(Thumb::Ready(t)) = self.thumbs.get(key) {
                                    let sz = t.size_vec2();
                                    let target = Rect::from_center_size(
                                        media.center(),
                                        sz * (media.width() / sz.x).min(media.height() / sz.y),
                                    );
                                    egui::Image::new((t.id(), target.size()))
                                        .corner_radius(6)
                                        .paint_at(ui, target);
                                } else {
                                    w::icon(ui, media.center(), '\u{e3d0}', 24., p.muted);
                                }
                                let selected = self.desk.selection.contains(key);
                                if selected {
                                    ui.painter().rect_stroke(
                                        tile,
                                        12,
                                        Stroke::new(2., p.accent),
                                        StrokeKind::Inside,
                                    );
                                }
                                if r.clicked() {
                                    if ui.input(|i| i.modifiers.command || i.modifiers.shift)
                                        || !self.desk.selection.is_empty()
                                    {
                                        if selected {
                                            self.desk.selection.retain(|k| k != key)
                                        } else {
                                            self.desk.selection.push(key.clone())
                                        }
                                    } else {
                                        self.open_editor(Some(c.clone()), now);
                                    }
                                }
                            } else {
                                title = "Клип недоступен".into();
                                sub = "Убрать со стола".into();
                            }
                        }
                        Item::Channel(key) => {
                            if let Some(s) = people.iter().find(|s| &s.login == key) {
                                title = nick(s).to_owned();
                                let rows: Vec<_> = std::iter::once(s)
                                    .chain(
                                        people.iter().filter(|v| v.linked_to.as_ref() == Some(key)),
                                    )
                                    .collect();
                                let n = rows.iter().filter(|v| v.watch).count();
                                let active = rows
                                    .iter()
                                    .any(|v| live.get(&v.login).is_some_and(|x| x.live));
                                let center = media.center() - vec2(0., 12.);
                                ui.painter().circle_filled(center, 26., p.soft_hover);
                                ui.painter().text(
                                    center,
                                    Align2::CENTER_CENTER,
                                    title.chars().take(2).collect::<String>().to_uppercase(),
                                    w::fb(w::T_TITLE),
                                    p.text,
                                );
                                w::dot(
                                    ui,
                                    center + vec2(18., 18.),
                                    5.,
                                    if active { p.live } else { p.idle },
                                );
                                for (i, v) in rows.iter().enumerate() {
                                    w::paint_platform(
                                        ui,
                                        Rect::from_center_size(
                                            media.center()
                                                + vec2(
                                                    (i as f32 - (rows.len() - 1) as f32 / 2.) * 24.,
                                                    27.,
                                                ),
                                            vec2(20., 20.),
                                        ),
                                        crate::kick::site(&v.login),
                                    );
                                }
                                sub = if active {
                                    if n == 0 {
                                        "В эфире · не слежу".into()
                                    } else {
                                        format!("В эфире · слежу {n}/{}", rows.len())
                                    }
                                } else if n == 0 {
                                    "Не слежу".into()
                                } else {
                                    format!("Слежу · {n}/{}", rows.len())
                                };
                                if r.clicked() {
                                    self.edit_live(s.clone());
                                }
                            } else {
                                title = "Канал недоступен".into();
                            }
                        }
                    }
                    if r.dragged()
                        && let Some(mouse) = ui.input(|i| i.pointer.interact_pos())
                    {
                        let ghost = ui.ctx().layer_painter(egui::LayerId::new(
                            egui::Order::Tooltip,
                            id.with("ghost"),
                        ));
                        let pos = mouse + vec2(16., 12.);
                        let panel = Rect::from_min_size(pos, vec2(146., 42.));
                        ghost.rect_filled(panel, 9, p.soft_hover);
                        ghost.rect_stroke(panel, 9, Stroke::new(1., p.accent), StrokeKind::Inside);
                        ghost.text(
                            panel.center(),
                            Align2::CENTER_CENTER,
                            truncate(ui, &title, 130.),
                            w::fb(w::T_TEXT),
                            p.text,
                        );
                    }
                    let painter = ui.painter();
                    let short =
                        fit_text(painter, &title, w::fb(w::T_TEXT), tile.width() - 10., false);
                    if short != title {
                        tip = Some(title.clone())
                    }
                    painter.text(
                        tile.center_top() + vec2(0., 103.),
                        Align2::CENTER_CENTER,
                        short,
                        w::fb(w::T_TEXT),
                        p.text,
                    );
                    painter.text(
                        tile.center_top() + vec2(0., 123.),
                        Align2::CENTER_CENTER,
                        sub,
                        w::f(w::T_HINT),
                        p.muted,
                    );
                    if let Some(t) = tip {
                        r.clone().on_hover_text(t);
                    }
                    let rect =
                        Rect::from_min_size(tile.right_top() + vec2(-28., 1.), vec2(28., 24.));
                    let more = ui
                        .interact(rect, id.with("more"), Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    if r.hovered() || more.hovered() {
                        ui.painter().text(
                            rect.center(),
                            Align2::CENTER_CENTER,
                            "•••",
                            w::fb(12.),
                            p.text,
                        );
                    }
                    let mut actions = |ui: &mut Ui| {
                        if let Item::Folder(k) = item {
                            if ui.button("Переименовать").clicked() {
                                self.desk.show(Dialog::Name(Some(*k), title.clone(), true));
                                ui.close();
                            }
                        }
                        if let Item::Channel(k) = item {
                            for row in people
                                .iter()
                                .filter(|s| &s.login == k || s.linked_to.as_ref() == Some(k))
                            {
                                let mut on = row.watch;
                                if w::check(ui, p, &mut on, crate::kick::site(&row.login)).changed()
                                {
                                    watch = Some((row.login.clone(), on));
                                }
                            }
                        }
                        if let Item::Video(k) = item {
                            if let Some(c) = videos.get(k) {
                                if ui.button("Выделить").clicked() {
                                    if !self.desk.selection.contains(k) {
                                        self.desk.selection.push(k.clone());
                                    }
                                    ui.close();
                                }
                                if ui.button("Смотреть").clicked() {
                                    if let Some(path) = c.file() {
                                        open_path(path)
                                    } else {
                                        self.say_err("Файл не найден")
                                    }
                                    ui.close();
                                }
                                if ui.button("В проводнике").clicked() {
                                    if let Some(path) = c.file() {
                                        reveal(path)
                                    } else {
                                        self.say_err("Файл не найден")
                                    }
                                    ui.close();
                                }
                                if ui.button("Добавить ещё в папку…").clicked() {
                                    self.desk.send(vec![item.clone()]);
                                    ui.close();
                                }
                            }
                        }
                        if d.folders
                            .iter()
                            .any(|f| f.id != at && item != &Item::Folder(f.id))
                            || at != 0
                        {
                            if ui.button("Переместить…").clicked() {
                                self.desk.show(Dialog::To(vec![item.clone()], true));
                                ui.close();
                            }
                        }
                        if ui
                            .button(if matches!(item, Item::Folder(_)) {
                                "Удалить папку…"
                            } else if at == 0 {
                                "Убрать со стола"
                            } else {
                                "Убрать из папки"
                            })
                            .clicked()
                        {
                            if let Item::Folder(k) = item {
                                self.desk.show(Dialog::Delete(*k))
                            } else {
                                detach = Some(item.clone())
                            }
                            ui.close();
                        }
                    };
                    r.context_menu(&mut actions);
                    egui::Popup::menu(&more).show(actions);
                }
                if !over_folder
                    && let Some(item) = egui::DragAndDrop::payload::<Item>(ui.ctx())
                    && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
                    && area.contains(pos)
                    && ui.clip_rect().contains(pos)
                {
                    let offset = pos - start;
                    let dst = (offset.y / step.y) as usize * cols + (offset.x / step.x) as usize;
                    ui.painter().rect_stroke(
                        grid(dst),
                        12,
                        Stroke::new(1.5, p.accent),
                        StrokeKind::Inside,
                    );
                    if ui.input(|i| i.pointer.any_released()) {
                        reposition = Some(((*item).clone(), dst));
                    }
                }
            });
        if let Some((key, on)) = watch {
            self.set_cfg(|c| {
                if let Some(s) = c.streamers.iter_mut().find(|s| s.login == key) {
                    s.watch = on;
                }
            });
            self.eng.sync_watchers();
        }
        if let Some((item, target)) = drop_to {
            let moving = if matches!(&item,Item::Video(k) if self.desk.selection.contains(k)) {
                self.desk
                    .selection
                    .iter()
                    .cloned()
                    .map(Item::Video)
                    .collect()
            } else {
                vec![item]
            };
            if let Err(msg) = d.place(&moving, target, true) {
                self.say_hint(msg);
                return;
            }
        } else if let Some((item, slot)) = reposition {
            d.arrange(&items, Some((&item, slot)));
        } else if let Some(i) = detach {
            d.remove(&i);
        } else if let Some(k) = enter {
            d.current = k;
            self.desk.selection.clear();
            self.desk.tidy = false;
        } else {
            return;
        }
        self.save_desktop(d);
    }
}

impl App {
    pub(super) fn first_home(&self) -> bool {
        if self.tab != 0
            || self.desk.start
            || self.update.is_some()
            || self.busy
            || !self.lists[0].search.is_empty()
            || self.editor.recording_drafts().next().is_some()
        {
            return false;
        }
        let s = self.store.lock().unwrap();
        s.clips.is_empty() && s.cfg.streamers.is_empty() && s.cfg.desktop.empty()
    }
    fn first_source(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        let area = ui.available_rect_before_wrap();
        let streamer = self.desk.step == StartStep::Streamer;
        let width = (area.width() - 24.).min(486.);
        let y = (area.center().y - if streamer { 142. } else { 96. }).max(area.top());
        let bounds = Rect::from_min_size(pos2(area.center().x - width / 2., y), vec2(width, area.bottom() - y));
        let mut panel = ui.new_child(egui::UiBuilder::new().max_rect(bounds).layout(egui::Layout::top_down(egui::Align::Min)));
        egui::ScrollArea::vertical().id_salt("first_source").auto_shrink([false,true]).show(&mut panel, |ui| {
            w::title(ui, p, if streamer { "За кем следить?" } else { "Скачать клип по ссылке" }, w::T_TITLE);
            if streamer {
                w::wrap(ui, p, "FastClipper будет искать моменты в эфире и сохранять их в «Клипы».", w::T_TEXT, true);
            }
            ui.add_space(w::GAP_S);
            if streamer {
                if std::mem::take(&mut self.desk.focus) {
                    ui.ctx().data_mut(|d| d.insert_temp(Id::unique("focus_first_login"), true));
                }
                self.pick_channels(ui, p, true);
            } else {
                self.clip_link_field(ui, p, false);
            }
            ui.add_space(w::GAP_S);
            ui.horizontal_wrapped(|ui| {
                if w::button(ui, p, "Назад", Kind::Soft).clicked() {
                    self.picker.cancel_lookup();
                    self.desk.step = StartStep::Choose;
                }
                if streamer && w::button(ui, p, "Выбрать из базы", Kind::Soft).clicked() {
                    self.open_streamer_base(now);
                }
            });
        });
        ui.allocate_rect(area, Sense::hover());
    }
    pub(super) fn simple_home(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        if self.desk.step != StartStep::Choose {
            self.first_source(ui, p, now);
            return;
        }
        let area = ui.available_rect_before_wrap();
        let mid = area.center();
        let width = (area.width() - 24.).min(704.);
        let top = mid.y - 130.;
        ui.painter().text(
            pos2(mid.x, top + 14.),
            Align2::CENTER_CENTER,
            "С чего начнём?",
            w::fb(26.),
            p.text,
        );
        let options = [
            ("Следить за эфиром", "Twitch, Kick, YouTube", "Клипы"),
            ("Найти моменты", "В записи Twitch или Kick", "Записи"),
            ("Открыть файл", "Видео с компьютера", "Фильмы"),
        ];
        for (i, (label, sub, icon)) in options.iter().enumerate() {
            let size = width / 3.;
            let tile = Rect::from_min_size(
                pos2(mid.x - width / 2. + size * i as f32 + 5., top + 62.),
                vec2(size - 10., 136.),
            );
            let hit = ui
                .interact(tile, ui.make_persistent_id(("begin", i)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let paint = ui.painter();
            paint.rect_filled(tile, 16, if hit.hovered() { p.soft_hover } else { p.soft });
            if hit.hovered() {
                paint.rect_stroke(tile, 16, Stroke::new(1.5, p.accent), StrokeKind::Inside);
            }
            let point = tile.center_top() + vec2(0., 38.);
            paint.circle_filled(point, 21., p.accent);
            if let Some(ch) = w::icon_for(if i == 0 {
                "Добавить тех, кто в эфире"
            } else {
                icon
            }) {
                w::icon(ui, point, ch, 22., p.on_accent)
            }
            paint.text(
                tile.center_top() + vec2(0., 84.),
                Align2::CENTER_CENTER,
                label,
                w::fb(w::T_HEAD),
                p.text,
            );
            paint.text(
                tile.center_top() + vec2(0., 108.),
                Align2::CENTER_CENTER,
                sub,
                w::f(w::T_HINT),
                p.muted,
            );
            if hit.clicked() {
                match i {
                    0 => {
                        self.desk.step = StartStep::Streamer;
                        self.desk.focus = true;
                    }
                    1 => self.go_tab(2, now),
                    _ => {
                        self.desk.pick = true;
                        self.go_tab(VIDEO_TAB, now);
                    }
                }
            }
        }
        let link = Rect::from_center_size(pos2(mid.x, top + 238.), vec2(248., 32.));
        let resp = ui
            .interact(link, ui.make_persistent_id("first_link"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        ui.painter()
            .rect_filled(link, 8, if resp.hovered() { p.soft_hover } else { p.soft });
        ui.painter().text(
            link.center(),
            Align2::CENTER_CENTER,
            "Добавить клип по ссылке",
            w::fb(w::T_TEXT),
            p.text,
        );
        if resp.clicked() {
            self.desk.step = StartStep::Clip;
            self.focus_clip_link = true;
        }
        ui.allocate_rect(area, Sense::hover());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folders_keep_links_and_reject_cycles() {
        let mut d = Desktop::default();
        d.name(None, "  Монтаж ").unwrap();
        assert!(d.name(None, "монтаж").is_err());
        assert!(d.name(None, "   ").is_err());
        let a = d.folders[0].id;
        d.current = a;
        d.name(None, "Архив").unwrap();
        let b = d.folders[1].id;
        d.current = 0;
        assert!(d.place(&[Item::Folder(a)], b, true).is_err());
        let clip = Item::Video("1".into());
        d.place(&[clip.clone(), clip.clone()], a, false).unwrap();
        d.place(std::slice::from_ref(&clip), 0, false).unwrap();
        assert_eq!(d.pins(a).len(), 1);
        d.name(None, "Архив").unwrap();
        let other = d.folders[2].id;
        d.current = b;
        d.name(None, "Вложенная").unwrap();
        let c = d.folders[3].id;
        d.current = c;
        d.place(&[Item::Channel("test".into())], c, false).unwrap();
        d.slots = vec![(0, Item::Folder(a), 0), (a, Item::Folder(b), 1),
            (b, Item::Folder(c), 2), (0, Item::Folder(other), 3)];
        d.remove(&Item::Folder(a));
        assert_eq!(d.current, 0);
        assert_eq!(d.folders.len(), 1);
        assert_eq!(d.slots, vec![(0, Item::Folder(other), 3)]);
        assert_eq!(d.pins(0), &[clip]);
        assert_eq!(d.title(other), "Архив");
        assert_eq!(d.path(other), vec![0, other]);
    }
    #[test]
    fn movement_survives_reload() {
        let mut d = Desktop::default();
        let a = Item::Video("a".into());
        let b = Item::Channel("b".into());
        let all = [a.clone(), b.clone()];
        d.place(&all, 0, false).unwrap();
        d.arrange(&all, Some((&a, 14)));
        let mut d: Desktop = serde_json::from_slice(&serde_json::to_vec(&d).unwrap()).unwrap();
        assert!(d.arrange(&all, None).contains(&(a.clone(), 14)));
        let v = d.arrange(&all, Some((&b, 14)));
        assert!(v.contains(&(a.clone(), 1)) && v.contains(&(b.clone(), 14)));
        d.name(None, "Папка").unwrap();
        let k = d.folders[0].id;
        d.place(&all, k, true).unwrap();
        assert!(d.root.is_empty());
        d.replace_channel("b", Some("new@kick"));
        d.remove_videos(&["a".to_owned()].into());
        assert_eq!(d.pins(k), &[Item::Channel("new@kick".into())]);
        d.replace_channel("new@kick", None);
        assert!(d.pins(k).is_empty());
    }
}
