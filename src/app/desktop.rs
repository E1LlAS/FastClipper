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
#[derive(Clone, Debug, Serialize, Deserialize)]
enum Trash {
    Pin { parent: u64, item: Item, slot: Option<usize> },
    Tree { folders: Vec<Folder>, slots: Vec<(u64, Item, usize)> },
}
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Smart {
    #[default]
    Normal,
    Favorite,
    Streamer,
    Score,
    Date,
}
impl Smart {
    fn label(self) -> &'static str { match self {
        Self::Normal => "Папки", Self::Favorite => "Избранное", Self::Streamer => "По стримерам",
        Self::Score => "По оценке", Self::Date => "По дате",
    } }
    fn group(self, c: &Clip) -> String { match self {
        Self::Streamer => if c.login.is_empty() { "Без стримера".into() } else { crate::kick::slug(&c.login).into() },
        Self::Score => format!("Оценка: {}", c.rating()),
        Self::Date => {
            let time = c.created.trim();
            time.get(..10).filter(|day| day.as_bytes().iter().enumerate().all(|(i,b)|
                if matches!(i,4|7) {*b==b'-'} else {b.is_ascii_digit()}))
                .or_else(||time.split_whitespace().next()).unwrap_or("Без даты").into()
        },
        _ => String::new(),
    } }
}

fn smart_clips<'a>(mode: Smart, clips: &'a [Clip], favorites: &HashSet<String>) -> Vec<&'a Clip> {
    let mut rows: Vec<_> = clips.iter().filter(|c| mode != Smart::Favorite || favorites.contains(&c.id)).collect();
    rows.sort_by(|a,b| {
        let order = match mode {
            Smart::Streamer => mode.group(a).to_lowercase().cmp(&mode.group(b).to_lowercase()),
            Smart::Score => b.rating().cmp(&a.rating()),
            _ => b.created.cmp(&a.created),
        };
        order.then_with(|| b.created.cmp(&a.created)).then_with(|| a.id.cmp(&b.id))
    });
    rows
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub(crate) struct Desktop {
    trash: Vec<Trash>,
    favorite: HashSet<String>,
    colors: std::collections::BTreeMap<String, u8>,
    slots: Vec<(u64, Item, usize)>,
    current: u64,
    root: Vec<Item>,
    folders: Vec<Folder>,
}
impl Desktop {
    pub(super) fn drop_parent(&self) -> u64 { self.current }
    pub fn empty(&self) -> bool {
        self.folders.is_empty() && self.root.is_empty() && self.trash.is_empty() && self.favorite.is_empty() && self.colors.is_empty() && self.slots.is_empty() && self.current == 0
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
    fn discard(&mut self, item: &Item) {
        let entry = if let Item::Folder(k) = item {
            if self.folder(*k).is_none() { return; }
            let folders: Vec<_> = self.folders.iter().filter(|f| self.path(f.id).contains(k)).cloned().collect();
            let ids: HashSet<_> = folders.iter().map(|f| f.id).collect();
            let slots = self.slots.iter().filter(|(at, item, _)| ids.contains(at)
                || matches!(item, Item::Folder(id) if ids.contains(id))).cloned().collect();
            Trash::Tree { folders, slots }
        } else {
            if !self.pins(self.current).contains(item) { return; }
            let slot = self.slots.iter().find(|(parent, saved, _)| *parent == self.current && saved == item).map(|(_,_,slot)| *slot);
            Trash::Pin { parent: self.current, item: item.clone(), slot }
        };
        self.remove(item);
        self.trash.push(entry);
    }

    fn restore(&mut self, index: usize) -> Result<(), &'static str> {
        match self.trash.get(index).cloned().ok_or("Элемент не найден")? {
            Trash::Pin { parent, item, slot } => {
                let parent = if self.folder(parent).is_some() { parent } else { 0 };
                if !self.pins(parent).contains(&item) { self.pins_mut(parent).push(item.clone()); }
                if let Some(slot) = slot && !self.slots.iter().any(|(id, i, n)| *id == parent && (i == &item || *n == slot)) {
                    self.slots.push((parent, item, slot));
                }
            }
            Trash::Tree { mut folders, slots } => {
                let ids: HashSet<_> = folders.iter().map(|f| f.id).collect();
                if self.folders.iter().any(|f| ids.contains(&f.id)) { return Err("Папка уже существует"); }
                for f in &mut folders {
                    if !ids.contains(&f.parent) {
                        if self.folder(f.parent).is_none() { f.parent = 0; }
                        if self.duplicate(f.parent, &f.name, f.id) {
                            let name = f.name.clone();
                            let mut n = 2;
                            while self.duplicate(f.parent, &format!("{name} ({n})"), f.id) { n += 1; }
                            f.name = format!("{name} ({n})");
                        }
                    }
                }
                self.folders.extend(folders);
                for (id, item, slot) in slots {
                    let id = match item {
                        Item::Folder(k) => self.folder(k).map_or(id, |f| f.parent),
                        _ => id,
                    };
                    if !self.slots.iter().any(|(f, i, n)| *f == id && (i == &item || *n == slot)) {
                        self.slots.push((id, item, slot));
                    }
                }
            }
        }
        self.trash.remove(index);
        Ok(())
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
        self.favorite.retain(|id| !ids.contains(id));
        self.colors.retain(|id, _| !ids.contains(id));
        self.trash.retain_mut(|entry| match entry {
            Trash::Pin { item, .. } => keep(item),
            Trash::Tree { folders, slots } => {
                for f in folders { f.pins.retain(keep); }
                slots.retain(|(_, item, _)| keep(item));
                true
            }
        });
    }
    pub(super) fn replace_channel(&mut self, old: &str, next: Option<&str>) {
        fn replace(item: &mut Item, old: &str, next: Option<&str>) -> bool {
            if let Item::Channel(key) = item && key == old {
                let Some(next) = next else { return false; };
                *key = next.to_owned();
            }
            true
        }
        let pins = |list: &mut Vec<Item>| {
            let mut seen = HashSet::new();
            list.retain_mut(|i| replace(i, old, next) && seen.insert(i.clone()));
        };
        let slots = |list: &mut Vec<(u64, Item, usize)>| {
            let mut seen = HashSet::new();
            list.retain_mut(|(parent, item, _)| replace(item, old, next) && seen.insert((*parent, item.clone())));
        };
        pins(&mut self.root);
        for f in &mut self.folders { pins(&mut f.pins); }
        slots(&mut self.slots);
        self.trash.retain_mut(|entry| match entry {
            Trash::Pin { item, .. } => replace(item, old, next),
            Trash::Tree { folders, slots: tree_slots } => {
                for f in folders { pins(&mut f.pins); }
                slots(tree_slots);
                true
            }
        });
    }
}
enum Dialog {
    Name(Option<u64>, String, bool),
    Add(usize, String, Vec<Item>),
    To(Vec<Item>, bool),
    Trash,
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
    smart: Smart,
    smart_group: Option<String>,
    preview: HoverVideo,
    imports: Option<std::sync::mpsc::Receiver<(u64, std::io::Result<Vec<String>>)>>,
    step: StartStep,
    pub(super) tidy: bool,
    selection: Vec<Item>,
    marquee: Option<Marquee>,
    focus_contents: bool,
    pub(super) start: bool,
    pub(super) advanced: bool,
    pub(super) focus: bool,
    pub(super) settings: usize,
    pub(super) pick: bool,
    dialog: Option<Dialog>,
    error: String,
}
struct Marquee {
    id: Id,
    origin: egui::Vec2,
    base: Vec<Item>,
    live: Vec<Item>,
}

impl State {
    fn moving(&self, item: &Item) -> Vec<Item> {
        if self.selection.contains(item) { self.selection.clone() } else { vec![item.clone()] }
    }

    fn select_area(&mut self, ui: &mut Ui, p: &Pal, area: Rect, layout: &[(Item, usize)],
                   grid: impl Fn(usize) -> Rect) -> egui::Response {
        let response = ui.allocate_rect(area, Sense::click_and_drag());
        let primary = egui::PointerButton::Primary;
        let (origin, pos, add, cancel) = ui.input(|i| (
            i.pointer.press_origin(), i.pointer.interact_pos(),
            i.modifiers.command || i.modifiers.shift,
            i.key_pressed(Key::Escape) || !i.focused || i.pointer.secondary_down()
        ));
        if cancel || self.marquee.as_ref().is_some_and(|m| m.id != response.id) {
            self.marquee = None;
        }
        if response.clicked_by(primary) && !add {
            self.selection.clear();
        }
        if !cancel && response.drag_started_by(primary) && let Some(from) = origin {
            self.marquee = Some(Marquee {
                id: response.id,
                origin: from - area.min,
                base: if add { self.selection.clone() } else { vec![] },
                live: vec![],
            });
        }
        if let Some(m) = &mut self.marquee {
            let released = response.drag_stopped_by(primary);
            if !(response.dragged_by(primary) || released) {
                self.marquee = None;
            } else if let Some(mouse) = pos {
                let bounds = area.intersect(ui.clip_rect());
                let band = Rect::from_two_pos(area.min + m.origin, bounds.clamp(mouse));
                m.live.clone_from(&m.base);
                for (item,slot) in layout {
                    if band.intersects(grid(*slot)) && !m.base.contains(item) {
                        m.live.push(item.clone());
                    }
                }
                if released {
                    self.selection = std::mem::take(&mut m.live);
                    self.marquee = None;
                    ui.ctx().request_repaint();
                } else {
                    let paint = ui.painter_at(bounds);
                    let (wash, edge) = if p.glass {
                        (cards::neutral(p, 0.045), p.text)
                    } else { (p.accent.gamma_multiply(0.13), p.accent) };
                    paint.rect_filled(band, 2, wash);
                    paint.rect_stroke(band, 2, Stroke::new(1.,edge), StrokeKind::Inside);
                }
            }
        }
        response
    }

    fn show(&mut self, d: Dialog) {
        self.dialog = Some(d);
        self.error.clear()
    }
    fn send(&mut self, items: Vec<Item>) {
        self.show(Dialog::To(items, false))
    }
}
const PREVIEW_SIZE: [usize; 2] = [160, 90];
const PREVIEW_FPS: f64 = 12.;
const PREVIEW_FRAMES: usize = 30;

#[derive(Default)]
struct HoverVideo {
    key: String,
    path: String,
    pending: Option<HoverDecode>,
    frames: Vec<egui::TextureHandle>,
    started: f64,
    touched: f64,
}

struct HoverDecode {
    rx: std::sync::mpsc::Receiver<egui::ColorImage>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for HoverDecode {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

fn hover_offset(duration: f64) -> f64 {
    if duration.is_finite() {
        (duration * 0.1).clamp(0., (duration - 3.).clamp(0.,5.))
    } else {0.}
}

fn hover_decode(path: &str, at: f64, job: &std::sync::atomic::AtomicBool,
    on_frame: impl FnMut(egui::ColorImage) -> bool + Send,
) -> bool {
    use std::{io::Read, sync::atomic::Ordering, time::{Duration, Instant}};
    if job.load(Ordering::Relaxed) { return false; }
    let seek = format!("{at:.3}");
    let count = PREVIEW_FRAMES.to_string();
    let filter = format!("fps={PREVIEW_FPS},scale=160:90:force_original_aspect_ratio=decrease,pad=160:90:(ow-iw)/2:(oh-ih)/2");
    let Ok(mut child) = crate::ff::spawn(&["-protocol_whitelist", "file", "-filter_threads", "2", "-threads", "2", "-ss", &seek, "-i", path,
        "-map","0:v:0","-an","-sn","-dn","-frames:v",&count,"-vf",&filter,
        "-f","rawvideo","-pix_fmt","rgb24","-"],true) else {return false;};
    let Some(mut out) = child.stdout.take() else {
        let _=child.kill();
        let _=child.wait();
        return false;
    };
    std::thread::scope(|scope| {
        let reader = scope.spawn(move || {
            let mut on_frame=on_frame;
            let mut raw = vec![0u8; PREVIEW_SIZE[0]*PREVIEW_SIZE[1]*3];
            for _ in 0..PREVIEW_FRAMES {
                if out.read_exact(&mut raw).is_err() || !on_frame(egui::ColorImage::from_rgb(PREVIEW_SIZE,&raw)) {break}
            }
        });
        let start=Instant::now();
        let ok=loop {
            if let Ok(Some(status))=child.try_wait() {break status.success()}
            if job.load(Ordering::Relaxed) || start.elapsed() >= Duration::from_secs(8) {
                let _=child.kill();
                let _=child.wait();
                break false;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let _=reader.join();
        ok
    })
}

impl HoverVideo {
    fn expire(&mut self, now: f64) {
        if self.pending.is_some() && now-self.touched > 0.55 {
            self.pending.take();
            self.key.clear();
            self.frames.clear();
        }
    }

    fn show(&mut self, ui: &mut Ui, clip: &Clip, now: f64) {
        use std::{sync::{Arc,atomic::{AtomicBool,Ordering}},sync::mpsc::TryRecvError,time::Duration};
        let Some(file)=clip.file() else { return; };
        let reentered = now-self.touched > 0.7;
        self.touched = now;
        if &self.key != &clip.id || &self.path != file
            || (reentered && self.frames.is_empty() && self.pending.is_none())
        {
            // Dropping the previous handle cancels the obsolete decoder.
            self.pending.take();
            self.key.clone_from(&clip.id);
            self.path.clone_from(file);
            self.frames.clear();
            let at = hover_offset(clip.duration);
            let stop = Arc::new(AtomicBool::new(false));
            let running = stop.clone();
            let (tx,rx) = std::sync::mpsc::channel();
            let ctx = ui.ctx().clone();
            let source = file.clone();
            self.pending = Some(HoverDecode{rx,stop});
            std::thread::spawn(move || {
                hover_decode(&source,at,&running,|image| {
                    let sent = !running.load(Ordering::Relaxed) && tx.send(image).is_ok();
                    if sent {ctx.request_repaint();}
                    sent
                });
                drop(tx);
                ctx.request_repaint();
            });
        }
        let mut finished = false;
        if let Some(job) = &self.pending {
            loop {
                match job.rx.try_recv() {
                    Ok(image) => {
                        if self.frames.is_empty() {self.started = now;}
                        self.frames.push(ui.ctx().load_texture(
                            format!("desktop-motion-{}-{}", self.key,self.frames.len()),
                            image,egui::TextureOptions::LINEAR));
                    }
                    Err(TryRecvError::Disconnected) => {finished=true; break}
                    Err(TryRecvError::Empty) => break,
                }
            }
        }
        if finished {self.pending.take();}
        if !self.frames.is_empty() {
            let tick=((now-self.started).max(0.)*PREVIEW_FPS) as usize;
            let frame=if self.pending.is_some() {tick.min(self.frames.len()-1)} else {tick%self.frames.len()};
            ui.image((self.frames[frame].id(),vec2(240.,135.)));
            ui.ctx().request_repaint_after(Duration::from_millis(83));
        } else if self.pending.is_some() {
            ui.label("Загрузка превью…");
        } else {
            ui.label("Превью недоступно");
        }
    }
}

#[test]
fn desktop_preview_offset_uses_available_headroom() {
    assert_eq!(hover_offset(f64::NAN),0.);
    assert_eq!(hover_offset(2.),0.);
    assert_eq!(hover_offset(3.1),3.1-3.);
    assert_eq!(hover_offset(100.),5.);
}

#[test]
#[ignore = "requires FFmpeg"]
fn desktop_hover_decodes_smooth_local_clip_and_respects_cancellation() {
    use std::sync::atomic::{AtomicBool,Ordering};
    let dir = std::env::temp_dir().join(format!("fc_hover_{:016x}",rand::random::<u64>()));
    std::fs::create_dir(&dir).unwrap();
    let path=dir.join("video.mp4");
    let out=crate::ff::run(&["-f","lavfi","-i","testsrc2=s=160x90:r=30:d=3",
        "-c:v","libx264","-preset","ultrafast",path.to_str().unwrap()]);
    assert!(crate::ff::ok(&out));
    let stop=AtomicBool::new(false);
    let mut frames=vec![];
    assert!(hover_decode(path.to_str().unwrap(),0.,&stop,|frame| {frames.push(frame);true}));
    assert_eq!(frames.len(),PREVIEW_FRAMES);
    assert_ne!(frames[0].pixels,frames[15].pixels);
    stop.store(true,Ordering::Relaxed);
    assert!(!hover_decode(path.to_str().unwrap(),0.,&stop,|_|panic!("cancelled")));
    std::fs::remove_dir_all(dir).unwrap();
}

// Hover and release take exactly the same route. Probe extensions only;
// expensive filesystem checks and stream probing stay on the import worker.
impl State {
    pub(super) fn plan_drop(&self, files: &mut Vec<std::path::PathBuf>) -> Result<usize, String> {
        if self.smart != Smart::Normal {
            return Err("Для импорта открой обычную папку на рабочем столе.".into());
        }
        if self.imports.is_some() {
            return Err("Дождись завершения импорта на рабочий стол.".into());
        }
        let total = files.len();
        files.retain(|file| crate::cinema::import::supported(file));
        if files.is_empty() {
            return Err("Перетащи видео из Проводника.".into());
        }
        Ok(total - files.len())
    }
}

#[test]
fn desktop_drag_is_consistent_for_mixed_files_busy_and_smart_folders() {
    let mut desk = State::default();
    let mut paths = vec!["a.mp4".into(), "сноска.txt".into(), "b.mkv".into()];
    assert_eq!(desk.plan_drop(&mut paths), Ok(1));
    assert_eq!(paths, [std::path::PathBuf::from("a.mp4"), std::path::PathBuf::from("b.mkv")]);
    assert!(desk.plan_drop(&mut vec!["сноска.txt".into()]).is_err());
    for view in [Smart::Favorite, Smart::Streamer, Smart::Score, Smart::Date] {
        desk.smart = view;
        assert!(desk.plan_drop(&mut paths).is_err());
    }
    desk.smart = Smart::Normal;
    desk.imports = Some(std::sync::mpsc::channel().1);
    assert!(desk.plan_drop(&mut paths).is_err());
    desk.imports = None;
    assert_eq!(desk.plan_drop(&mut paths), Ok(0));
}

pub(super) fn desktop_imports(paths: impl IntoIterator<Item=std::path::PathBuf>) -> Vec<Clip> {
    paths.into_iter().filter_map(|path| {
        if !path.is_file() || !crate::cinema::import::supported(&path) { return None; }
        let title = path.file_stem()?.to_string_lossy().into_owned();
        let file = path.to_str()?.to_owned();
        let duration = crate::ff::import_video_duration(&file)?;
        if !duration.is_finite() || duration <= 0. { return None; }
        let mut clip = Clip { files: vec![file.clone()], src: file.clone(), title,
            source: "Файл".into(), duration, ..Default::default() };
        // An imported external file is never owned or deleted by FastClipper.
        clip.rest.insert("source_path".into(), serde_json::Value::String(file));
        Some(clip)
    }).collect()
}
#[test]
fn desktop_smart_folders_group_calendar_days_and_sort_scores() {
    let dates=[
        Clip{id:"yesterday".into(),created:"2026-12-15 22:00:00".into(),score:90,..Default::default()},
        Clip{id:"morning".into(),created:"2026-12-16T08:30:00Z".into(),score:100,..Default::default()},
        Clip{id:"night".into(),created:"2026-12-16T22:30:00Z".into(),score:10,..Default::default()},
    ];
    let favorites=HashSet::from(["morning".to_string()]);
    assert_eq!(Smart::Date.group(&dates[1]),Smart::Date.group(&dates[2]));
    assert_ne!(Smart::Date.group(&dates[0]),Smart::Date.group(&dates[1]));
    assert_eq!(smart_clips(Smart::Date,&dates,&favorites).iter().map(|c|c.id.as_str()).collect::<Vec<_>>(),["night","morning","yesterday"]);
    assert_eq!(smart_clips(Smart::Score,&dates,&favorites).iter().map(|c|c.id.as_str()).collect::<Vec<_>>(),["morning","yesterday","night"]);
    assert_eq!(smart_clips(Smart::Favorite,&dates,&favorites).len(),1);
}

#[test]
#[ignore = "requires FFmpeg"]
fn desktop_import_of_a_real_local_video_is_non_owning() {
    let dir=std::env::temp_dir().join(format!("fc_import_{:016x}",rand::random::<u64>()));
    std::fs::create_dir(&dir).unwrap();
    let video=dir.join("input.mp4");
    let other=dir.join("ignore.txt");
    std::fs::write(&other,"not a media file").unwrap();
    let fixture=crate::ff::run(&["-f","lavfi","-i","testsrc2=s=160x90:r=25:d=1",
        "-c:v","libx264","-preset","ultrafast",video.to_str().unwrap()]);
    assert!(crate::ff::ok(&fixture));
    let bytes=std::fs::read(&video).unwrap();
    let audio=dir.join("audio.mp4");
    assert!(crate::ff::ok(&crate::ff::run(&["-f","lavfi","-i","sine=duration=1","-c:a","aac",audio.to_str().unwrap()])));
    let imported=desktop_imports(vec![other,audio,video.clone()]);
    assert_eq!(imported.len(),1);
    let clip=&imported[0];
    assert_eq!(clip.title,"input");
    assert_eq!(clip.rest["source_path"].as_str(),video.to_str());
    crate::app::remove_clip_files(clip, |_| false);
    assert_eq!(std::fs::read(&video).unwrap(),bytes);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn desktop_metadata_only_survives_preferences_roundtrip() {
    let mut cfg = crate::store::Config::default();
    cfg.desktop.favorite.insert("clip".into());
    cfg.desktop.colors.insert("clip".into(), 2);
    assert!(cfg.desktop.folders.is_empty() && cfg.desktop.root.is_empty() && cfg.desktop.trash.is_empty());
    let saved = serde_json::to_value(&cfg).unwrap();
    assert_eq!(saved["desktop"]["favorite"][0], "clip");
    let restored: crate::store::Config = serde_json::from_value(saved).unwrap();
    assert!(restored.desktop.favorite.contains("clip"));
    assert_eq!(restored.desktop.colors.get("clip"), Some(&2));
}

const DESKTOP_COLORS: [(&str, Color32); 4] = [
    ("Красная", Color32::from_rgb(240,110,110)),
    ("Зелёная", Color32::from_rgb(90,183,120)),
    ("Синяя", Color32::from_rgb(104,158,240)),
    ("Жёлтая", Color32::from_rgb(220,179,73)),
];
// A single drawing at both desktop scales. The hinge stays fixed when
// the lip opens; the two sheets are also the occupied-folder indicator.
fn glass_folder(ui: &Ui, p: &Pal, area: Rect, filled: bool, open: f32) {
    let paint = ui.painter_at(area);
    let at = |x: f32, y: f32| area.min + vec2(area.width() * x / 96., area.height() * y / 72.);
    let back = p.text.gamma_multiply(if p.dark {0.18} else {0.23});
    paint.add(egui::Shape::convex_polygon(
        vec![
            at(5., 20.), at(5., 12.), at(5.5, 9.5), at(7., 7.), at(10., 6.),
            at(30., 6.), at(34., 6.5), at(37., 8.), at(50., 17.),
        ],
        back, Stroke::NONE,
    ));
    paint.rect_filled(Rect::from_min_max(at(5., 13.), at(91., 62.)), 6, back);
    if filled {
        let lift = open * 5.;
        let rear = Rect::from_min_max(at(14., 16. - lift), at(79., 52.));
        let front = Rect::from_min_max(at(10., 20. - lift), at(86., 56.));
        paint.rect_filled(rear, 4, Color32::from_gray(197));
        paint.rect_filled(front, 4, Color32::from_gray(248));
    }

    // The pocket uses the same refracting material as other glass controls.
    // The two sheets lift independently and remain behind the front panel.
    let top = 23. + 8. * open;
    let pocket = Rect::from_min_max(at(2., top), at(94., 67.));
    w::glass_piece(&paint, p, pocket, area.height() * 0.135, 0.34 + 0.42 * open, None);

}

fn folder_icon(ui: &Ui, p:&Pal, r: Rect, filled: bool) {
    let over = ui.rect_contains_pointer(r) && !ui.ctx().egui_is_using_pointer();
    let t = w::symbol_phase(ui, ui.scope_id().with("empty-folder"), over);
    let open = t * t * (3. - 2. * t);
    if p.glass {
        glass_folder(ui, p, r, filled, open);
        return;
    }
    let paint = ui.painter();
    let front=p.accent;
    let ink=w::lerp(front,p.bg,0.29);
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
            w::lerp(front,p.text,0.70),
        );
    }
    paint.rect_filled(
        r.with_min_y(r.top() + 16. + 8. * open),
        8,
        w::lerp(front,p.text,0.38),
    );
    paint.rect_filled(
        r.with_min_y(r.top() + 18. + 8. * open),
        8,
        front,
    );
}
/// A tile's resting and hovered folder use the same icon slot; the large illustration
/// is reserved for the non-interactive empty state. The content mark is independent.
fn folder_tile_icon(ui: &Ui, p: &Pal, area: Rect, filled: bool, id: Id, hovered: bool) {
    if p.glass {
        let t = w::symbol_phase(ui, id.with("folder_hinge"), hovered);
        let open = t * t * (3. - 2. * t);
        glass_folder(ui, p, area.shrink(5.), filled, open);
        return;
    }
    let surface = if hovered { p.soft } else { p.bg };
    let tint = w::accent_glyph_between(p, p.text, p.bg, p.soft, surface, false);
    w::icon_hover_for(ui, area.center(), '\u{e24a}', 54., tint, id, hovered);
    if filled {
        let mark = area.center() + w::folder_mark_offset(ui,id,hovered);
        ui.painter().circle_filled(mark, 3.5, p.text);
        ui.painter().circle_stroke(mark, 3.5, Stroke::new(1.0, p.card));
    }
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
fn desktop_tile_access(ui: &Ui, p: &Pal, r: &egui::Response, label: &str) {
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, r.enabled(), label));
    if p.glass && r.has_focus() && !r.hovered() {
        ui.painter().hline(r.rect.shrink(6.).x_range(), r.rect.bottom() - 2., Stroke::new(1.5, p.text));
    } else if !p.glass && r.has_focus() {
        ui.painter().rect_stroke(r.rect.shrink(2.0), 12, Stroke::new(2.0, p.text), StrokeKind::Inside);
    }
}
fn desktop_video_activate(ui: &Ui, p: &Pal, r: &egui::Response, title: &str) -> (bool, bool) {
    desktop_tile_access(ui, p, r, &format!("Открыть клип: {title}"));
    let pointer = r.clicked_by(egui::PointerButton::Primary);
    // Keep multi-selection on pointer clicks. Enter, Space and accessibility
    // activation must open the named clip even when other clips are selected.
    (r.clicked() && !pointer, pointer)
}
fn desktop_folder_activate(ui: &Ui, p: &Pal, r: &egui::Response, title: &str) -> bool {
    desktop_tile_access(ui, p, r, title);
    // A pointer click keeps the conventional double-click behavior. A synthetic
    // click from Enter, Space or accessibility has no primary pointer event.
    r.double_clicked() || (r.clicked() && !r.clicked_by(egui::PointerButton::Primary))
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
                Dialog::Trash=>{
                    w::title(ui,p,"Корзина рабочего стола",w::T_TITLE);
                    if d.trash.is_empty() { ui.label("Корзина пуста"); }
                    let mut restore = None;
                    let clips = self.store.lock().unwrap();
                    w::modal_scroll((ui.ctx().content_rect().height()-165.).clamp(64.,280.)).id_salt("desktop_trash").show(ui, |ui| {
                        for (index, entry) in d.trash.iter().enumerate().rev() {
                            let title = match entry {
                                Trash::Tree{folders,..} => folders.iter().find(|f| !folders.iter().any(|p| p.id==f.parent))
                                    .map(|f| f.name.clone()).unwrap_or_else(|| "Папка".into()),
                                Trash::Pin{item:Item::Video(key),..} => clips.clips.iter().find(|c| &c.id==key)
                                    .map(clip_name).unwrap_or_else(|| "Клип недоступен".into()),
                                Trash::Pin{item:Item::Channel(key),..} => crate::kick::slug(key).to_owned(),
                                _ => "Ярлык".into(),
                            };
                            ui.horizontal(|ui|{
                                ui.label(title);
                                if w::button(ui,p,"Восстановить",Kind::Soft).clicked() { restore=Some(index); }
                            });
                        }
                    });
                    drop(clips);
                    if let Some(index)=restore { match d.restore(index) {
                        Ok(()) => { self.save_desktop(d.clone()); self.desk.error.clear(); },
                        Err(e) => self.desk.error=e.into(),
                    }}
                    cancel|=w::button(ui,p,"Закрыть",Kind::Soft).clicked();
                }
                Dialog::Delete(k)=>{
                    w::title(ui,p,"Удалить папку?",w::T_TITLE);
                    w::wrap(ui,p,format!("«{}» и все вложенные папки вместе с ярлыками попадут в корзину. Клипы останутся в библиотеке, слежение продолжится.",d.title(*k)),w::T_TEXT,false);
                    ui.horizontal(|ui|{
                        cancel|=w::button(ui,p,"Отмена",Kind::Soft).clicked();
                        if w::button(ui,p,"Удалить папку",Kind::Danger).clicked(){d.discard(&Item::Folder(*k));done=true;}
                    });
                }
                Dialog::To(items,moving)=>{
                    w::title(ui,p,if *moving{"Переместить"}else{"Добавить на рабочий стол"},w::T_TITLE);
                    let mut targets=vec![0];
                    targets.extend(d.folders.iter().map(|f|f.id));
                    let mut dest=None;
                    w::modal_scroll((ui.ctx().content_rect().height()-165.).clamp(64.,280.)).id_salt("desktop_targets").show(ui,|ui|{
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
                            rows.push((Item::Video(c.id.clone()),format!("{} · {}  {}  {}",clip_name(c),crate::kick::slug(&c.login),super::media_duration(c.duration),c.created)));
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
                    w::modal_scroll((ui.ctx().content_rect().height()-230.).clamp(64.,285.)).id_salt(("pin",*kind,query.as_str())).show_rows(ui,w::CTL_H,rows.len(),|ui,range|{
                        for i in range{
                            let (key,title)=&rows[i];
                            let mut on=selected.contains(key);
                            let changed=ui.horizontal(|ui|{
                                let check=w::check(ui,p,&mut on,&truncate(ui,title,if *kind==0{270.}else{360.})).on_hover_text(title);
                                if let Item::Channel(k)=key && let Some(sites)=badges.get(k){
                                    for site in sites{
                                        let (r,mark)=ui.allocate_exact_size(vec2(20.,20.),Sense::hover());
                                        w::paint_platform_hover(ui,r,site,mark.id,mark.hovered() || check.hovered() || check.has_focus());
                                    }
                                }
                                check.changed()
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

    pub(super) fn start_checked_desktop_import(&mut self,ui:&Ui,parent:u64,drops:Vec<std::path::PathBuf>) {
        if self.tab!=DESKTOP_TAB || self.desk.smart!=Smart::Normal || self.desk.imports.is_some()
            || !self.cfg(|c| c.desktop.current==parent && (parent==0 || c.desktop.folder(parent).is_some())) {
            self.say_hint("Папка изменилась или занята. Перетащи видео ещё раз.");
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let ctx = ui.ctx().clone();
        self.desk.imports = Some(rx);
        self.eng.start(move |engine| {
            let mut seen=HashSet::new();
            let rows=desktop_imports(drops.into_iter().take_while(|_| !engine.stopped())
                .filter(|file|seen.insert(crate::store::path_key(file))));
            if engine.stopped(){
                let _=tx.send((parent,Err(std::io::ErrorKind::Interrupted.into())));
                ctx.request_repaint();
                return;
            }
            let keys=crate::store::ImportKeys::for_batch(&engine.store,&rows);
            let (result,new_ids)={
                let mut store=engine.store.lock().unwrap();
                let previous=store.clips.len();
                let result=store.import_batch(rows,&keys);
                let added=store.clips.len().saturating_sub(previous);
                let ids=store.clips[..added].iter().filter(|c|crate::review::eligible(c)).map(|c|c.id.clone()).collect();
                (result,ids)
            };
            engine.reviews.submit(&engine.store,new_ids);
            let _ = tx.send((parent, result));
            ctx.request_repaint();
        });
    }

    pub(super) fn tab_desktop(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        self.desk.preview.expire(now);
        let (mut d, people) = self.cfg(|c| (c.desktop.clone(), c.streamers.clone()));
        if d.folder(d.current).is_none() {
            d.current = 0;
        }
        if let Some(rx) = &self.desk.imports {
            match rx.try_recv() {
                Ok((parent, result)) => {
                    self.desk.imports = None;
                    match result {
                        Err(e) if e.kind()==std::io::ErrorKind::Interrupted=>self.say_hint("Импорт остановлен"),
                        Err(e)=>self.say_err(format!("Не удалось сохранить импорт. {}", store::disk_hint(&e))),
                        Ok(ids) if ids.is_empty()=>self.say_err("Нет файлов с видеодорожкой"),
                        Ok(ids)=>{
                            let parent=if d.folder(parent).is_some(){parent}else{0};
                            let mut count=0;
                            let mut pinned=d.pins(parent).iter().cloned().collect::<HashSet<_>>();
                            for id in ids {
                                let item=Item::Video(id);
                                if pinned.insert(item.clone()){d.pins_mut(parent).push(item);count+=1;}
                            }
                            let saved={
                                let mut st=self.store.lock().unwrap();
                                st.cfg.desktop=d.clone();
                                st.save_preferences()
                            };
                            match saved {
                                Ok(())=>self.say_ok(format!("Добавлено на рабочий стол: {count}")),
                                Err(e)=>self.say_err(format!("Видео в библиотеке, но ярлыки не сохранены. {}",store::disk_hint(&e))),
                            }
                        }
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.desk.imports = None;
                    self.say_err("Не удалось импортировать видео");
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => (),
            }
        }
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("smart_desktop").selected_text(self.desk.smart.label()).show_combo(ui, |ui| {
                for mode in [Smart::Normal, Smart::Favorite, Smart::Streamer, Smart::Score, Smart::Date] {
                    if ui.fc_value(&mut self.desk.smart, mode, mode.label()).changed() {
                        self.desk.smart_group=None;
                        self.desk.selection.clear();
                    }
                }
            });
            if w::button(ui,p,"Корзина",Kind::Soft).clicked() { self.desk.show(Dialog::Trash); }
            if self.desk.imports.is_some() { ui.label("Импортирую видео…"); }
            else if self.desk.smart == Smart::Normal { ui.label("Перетащи видео из проводника"); }
            if self.desk.dialog.is_none() {
                ui.label(egui::RichText::new("F6: к карточкам").color(p.muted));
            }
        });
        let smart = self.desk.smart;
        let at = d.current;
        let mut enter = None;
        let mut keyboard_enter = false;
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
        if smart != Smart::Normal {
            let groups = {
                let store=self.store.lock().unwrap();
                let rows=smart_clips(smart,&store.clips,&d.favorite);
                let mut groups=Vec::<(String,Vec<String>)>::new();
                let mut by_name=std::collections::HashMap::new();
                for clip in rows {
                    let group=smart.group(clip);
                    let index=*by_name.entry(group.to_lowercase()).or_insert_with(||{
                        groups.push((group,Vec::new()));
                        groups.len()-1
                    });
                    groups[index].1.push(clip.id.clone());
                }
                groups
            };
            if matches!(smart,Smart::Streamer|Smart::Score|Smart::Date) {
                if self.desk.smart_group.as_ref().is_some_and(|group|!groups.iter().any(|(name,_)|name==group)){
                    self.desk.smart_group=None;
                }
                egui::ComboBox::from_id_salt(("smart_desktop_group",smart.label()))
                    .selected_text(self.desk.smart_group.as_deref().unwrap_or("Все группы"))
                    .show_combo(ui,|ui|{
                        if ui.fc_value(&mut self.desk.smart_group,None,"Все группы").changed(){
                            self.desk.selection.clear();
                        }
                        for (group,ids) in &groups {
                            if ui.fc_value(&mut self.desk.smart_group,Some(group.clone()),format!("{group} · {}",ids.len())).changed(){
                                self.desk.selection.clear();
                            }
                        }
                    }).response.on_hover_text("Открыть умную папку. Состав меняется вместе с библиотекой.");
            }
            items=groups.into_iter().filter(|(group,_)|self.desk.smart_group.as_ref().is_none_or(|name|name==group))
                .flat_map(|(_,ids)|ids.into_iter().map(Item::Video)).collect();
        }
        let layout = if smart == Smart::Normal { d.arrange(&items, None) }
            else { items.iter().cloned().enumerate().map(|(n,i)|(i,n)).collect() };
        let mut join = None;
        let mut metadata_changed = false;
        let compact_header = ui.available_width() < 670.;
        let show_actions = at != 0 || !items.is_empty();
        let toolbar = |this: &mut Self, ui: &mut Ui| {
            if w::button(ui, p, "Действия", if this.desk.tidy { Kind::Accent } else { Kind::Soft })
                .on_hover_text("Действия с текущей папкой")
                .clicked() && show_actions
            {
                this.desk.tidy = !this.desk.tidy;
            }
        };
        let buttons = |this: &mut Self, ui: &mut Ui| {
            if w::button(ui, p, "Добавить", Kind::Accent).clicked() {
                this.desk.show(Dialog::Add(0, String::new(), vec![]));
            }
            if w::button(ui, p, "Новая папка", Kind::Soft).clicked() {
                this.desk.show(Dialog::Name(None, String::new(), true));
            }
            if show_actions { toolbar(this, ui); }
        };
        ui.horizontal(|ui| {
            if smart != Smart::Normal { ui.strong(smart.label()); return; }
            let path = d.path(at);
            let reserved = if compact_header { 90. } else { 360. };
            let budget = (ui.available_width() - reserved).max(125.);
            if path.len() > 1 && smart == Smart::Normal {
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
            if !compact_header {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    buttons(self, ui);
                });
            }
        });
        if smart == Smart::Normal && compact_header {
            ui.horizontal_wrapped(|ui| buttons(self, ui));
        }
        if smart == Smart::Normal && self.desk.tidy {
            ui.horizontal_wrapped(|ui| {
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
        self.desk.selection.retain(|item| items.contains(item));
        if self.desk.dialog.is_none() && ui.is_enabled() && self.compilation_dlg.is_none() && !egui::Popup::is_any_open(ui.ctx()) {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND,Key::A)) {
                self.desk.selection.clone_from(&items);
            }
            if self.desk.marquee.is_none() && ui.input(|i|i.key_pressed(Key::Escape)) {
                self.desk.selection.clear();
            }
        }
        if !matches!(self.desk.selection.as_slice(), [] | [Item::Folder(_)]) {
            let selected: Vec<_> = self
                .desk
                .selection
                .iter()
                .filter_map(|i| if let Item::Video(k)=i { videos.get(k).cloned() } else { None })
                .collect();
            ui.horizontal_wrapped(|ui| {
                w::label(
                    ui,
                    p,
                    format!("Выбрано · {}", self.desk.selection.len()),
                    w::T_TEXT,
                    true,
                );
                if !selected.is_empty() && w::button(ui, p, "Редактор", Kind::Soft).clicked() {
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
                if smart == Smart::Normal && !d.folders.is_empty() && w::button(ui, p, "Переместить…", Kind::Soft).clicked()
                {
                    self.desk.show(Dialog::To(
                        self.desk.selection.clone(),
                        true,
                    ));
                }
                if w::button(ui, p, "Снять выбор", Kind::Ghost).clicked() {
                    self.desk.selection.clear();
                }
            });
        }
        let height = ui.available_height();
        let keyboard_jump = std::mem::take(&mut self.desk.focus_contents)
            || (self.desk.dialog.is_none() && self.compilation_dlg.is_none() && ui.is_enabled()
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::F6)));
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
                let canvas = self.desk.select_area(ui,p,area,&layout,grid);
                canvas.context_menu(|ui| {
                    ui.set_min_width(182.);
                    if smart == Smart::Normal {
                        for (label, dialog) in [
                            ("Создать папку", Dialog::Name(None,String::new(),true)),
                            ("Добавить стримера", Dialog::Add(0,String::new(),vec![])),
                            ("Добавить клипы", Dialog::Add(1,String::new(),vec![])),
                        ] {
                            if ui.fc_button(label).clicked() {
                                self.desk.show(dialog);
                                ui.close();
                            }
                        }
                        ui.separator();
                        if ui.fc_button("Выровнять по сетке").clicked() {
                            d.slots.retain(|(f,_,_)|*f!=at);
                            metadata_changed=true;
                            ui.close();
                        }
                    }
                    if !items.is_empty() && ui.fc_button("Выделить всё").clicked() {
                        self.desk.selection.clone_from(&items);
                        ui.close();
                    }
                    if !self.desk.selection.is_empty() && ui.fc_button("Снять выделение").clicked() {
                        self.desk.selection.clear();
                        ui.close();
                    }
                    if ui.fc_button("Корзина").clicked() {
                        self.desk.show(Dialog::Trash);
                        ui.close();
                    }
                });
                if items.is_empty() {
                    let center = area.center();
                    folder_icon(
                        ui,p,
                        Rect::from_center_size(center - vec2(0., 54.), vec2(88., 64.)),
                        false,
                    );
                    ui.painter().text(
                        center,
                        Align2::CENTER_CENTER,
                        if smart == Smart::Favorite {
                            "Нет избранных клипов"
                        } else if at == 0 {
                            "Рабочий стол пуст"
                        } else {
                            "Папка пуста"
                        },
                        w::fb(w::T_TITLE),
                        p.text,
                    );
                    ui.painter().text(
                        center + vec2(0., 28.),
                        Align2::CENTER_CENTER,
                        if smart == Smart::Favorite { "Добавь клип в избранное через меню ⋯" }
                        else if smart == Smart::Normal { "Перетащи видео сюда или нажми «Добавить»" }
                        else { "В библиотеке пока нет клипов" },
                        w::f(w::T_TEXT),
                        p.muted,
                    );
                }
                let mut over_folder = false;
                let focus_slot = keyboard_jump.then(|| layout.iter().filter(|(item, slot)| {
                    ui.is_rect_visible(grid(*slot)) && match item {
                        Item::Folder(_) => true,
                        Item::Video(k) => videos.contains_key(k),
                        Item::Channel(k) => people.iter().any(|s| s.login == *k),
                    }
                }).map(|(_, slot)| *slot).min()).flatten();
                for (item, slot) in &layout {
                    let tile = grid(*slot);
                    if !ui.is_rect_visible(tile) {
                        continue;
                    }
                    let id = ui.make_persistent_id(("tile", at, item));
                    let r = ui.interact(tile, id, Sense::click_and_drag());
                    if focus_slot == Some(*slot) && r.enabled() { r.request_focus(); }
                    r.dnd_set_drag_payload(item.clone());
                    let drop = r.dnd_hover_payload::<Item>().is_some_and(|v| *v != *item);
                    let selected = self.desk.marquee.as_ref().map_or(&self.desk.selection,|m| &m.live).contains(item);
                    let secondary = if p.glass {
                        let picked = w::glass_progress(ui, id.with("tile-picked"), selected || drop);
                        let hover = w::glass_progress(ui, id.with("tile-hover"), r.hovered() || r.dragged());
                        let ink = cards::library_ink(p, picked, hover);
                        if picked > 0. || hover > 0. {
                            ui.painter().rect_filled(tile, 8, ink.wash);
                        }
                        if selected {
                            cards::tick(ui, &r, tile.min + vec2(12., 8.), p.text);
                        }
                        if drop {
                            ui.painter().hline(tile.shrink(8.).x_range(), tile.bottom() - 3., Stroke::new(2., p.text));
                        }
                        ink.secondary
                    } else {
                        if r.hovered() || drop || r.dragged() {
                            ui.painter().rect_filled(tile, 12, if drop { p.accent.gamma_multiply(0.25) } else { p.soft });
                        }
                        if selected {
                            ui.painter().rect_filled(tile,12,p.accent.gamma_multiply(0.14));
                            ui.painter().rect_stroke(tile,12,Stroke::new(1.5,p.accent),StrokeKind::Inside);
                        }
                        p.muted
                    };
                    let toggle = r.clicked_by(egui::PointerButton::Primary) && ui.input(|i| i.modifiers.command || i.modifiers.shift);
                    if toggle {
                        if selected { self.desk.selection.retain(|k|k!=item); }
                        else { self.desk.selection.push(item.clone()); }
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
                            folder_tile_icon(
                                ui,
                                p,
                                Rect::from_center_size(media.center(), vec2(89., 66.)),
                                count > 0,
                                r.id,
                                r.enabled() && !r.dragged() && (if drop { p.glass } else { r.hovered() || r.has_focus() }),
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
                            r.clone().on_hover_ui(|ui| {
                                ui.strong(&title);
                                let store = self.store.lock().unwrap();
                                let mut shown = 0;
                                for child in d.folders.iter().filter(|f| f.parent == *k).take(6) {
                                    ui.label(format!("Папка: {}", child.name)); shown += 1;
                                }
                                for entry in d.pins(*k).iter().take(6usize.saturating_sub(shown)) {
                                    ui.label(match entry {
                                        Item::Video(key) => store.clips.iter().find(|c| &c.id == key).map(clip_name).unwrap_or_else(|| "Клип недоступен".into()),
                                        Item::Channel(key) => crate::kick::slug(key).into(),
                                        Item::Folder(key) => d.title(*key).into(),
                                    });
                                    shown += 1;
                                }
                                if count > shown { ui.label(format!("И ещё {}", count-shown)); }
                                if count == 0 { ui.label("Пусто"); }
                                ui.small("Открыть: двойной щелчок или Enter");
                            });
                            if desktop_folder_activate(ui, p, &r, &title) && !toggle {
                                keyboard_enter = !r.clicked_by(egui::PointerButton::Primary);
                                enter = Some(*k);
                            } else if r.clicked() && !toggle {
                                self.desk.selection = vec![item.clone()];
                            }
                        }
                        Item::Video(key) => {
                            if let Some(c) = videos.get(key) {
                                if drop && r.dnd_hover_payload::<Item>().is_some_and(|v| matches!(*v, Item::Video(_)) && !(self.desk.selection.len()>1 && self.desk.selection.contains(v.as_ref()))) {
                                    over_folder = true;
                                    if let Some(origin) = r.dnd_release_payload::<Item>()
                                        && let Item::Video(from) = origin.as_ref() && from != key
                                        && let Some(first) = videos.get(from) {
                                        join = Some(vec![first.clone(), c.clone()]);
                                    }
                                }
                                if let Some(i) = d.colors.get(key).and_then(|i| DESKTOP_COLORS.get(*i as usize)) {
                                    let at = if p.glass { vec2(27., 8.) } else { vec2(12., 8.) };
                                    ui.painter().circle_filled(tile.left_top() + at, 4., i.1);
                                }
                                if d.favorite.contains(key) {
                                    let (x, ink) = if p.glass { (42., p.text) } else {
                                        (27., w::accent_glyph_between(p, p.text, p.bg, p.soft, p.soft, false))
                                    };
                                    w::icon_hover_for(ui, tile.min + vec2(x, 8.), '\u{e0ea}', 14., ink,
                                        r.id.with("bookmark"), !r.dragged() && (r.hovered() || r.has_focus()));
                                }
                                r.clone().on_hover_ui(|ui| { ui.label(clip_name(c)); self.desk.preview.show(ui,c,now); });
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
                                sub = super::media_duration(c.duration);
                                let group = smart.group(c);
                                if !group.is_empty() { sub = format!("{group} · {sub}"); }
                                if let Some(Thumb::Ready(t)) = self.thumbs.get(key) {
                                    ui.painter().rect_filled(media, 8, Color32::BLACK);
                                    let sz = t.size_vec2();
                                    let target = Rect::from_center_size(
                                        media.center(),
                                        sz * (media.width() / sz.x).min(media.height() / sz.y),
                                    );
                                    egui::Image::new((t.id(), target.size()))
                                        .corner_radius(6)
                                        .paint_at(ui, target);
                                } else {
                                    let backing = if p.glass { cards::neutral(p, 0.065) } else { Color32::BLACK };
                                    ui.painter().rect_filled(media, 8, backing);
                                    let icon_ink = if p.glass { p.text } else { p.muted };
                                    w::icon_hover_for(ui, media.center(), '\u{e3d0}', 24., icon_ink, r.id,
                                        r.enabled() && (r.hovered() || r.has_focus()) && !r.dragged());
                                }
                                let (open, pointer) = desktop_video_activate(ui,p,&r,&title);
                                if open || (pointer && !toggle && (r.double_clicked() || self.desk.selection.is_empty())) {
                                    self.open_editor(Some(c.clone()),now);
                                } else if pointer && !toggle {
                                    self.desk.selection = vec![item.clone()];
                                }
                            } else {
                                title = "Клип недоступен".into();
                                sub = "Ярлык в корзину".into();
                            }
                        }
                        Item::Channel(key) => {
                            if let Some(s) = people.iter().find(|s| &s.login == key) {
                                title = nick(s).to_owned();
                                desktop_tile_access(ui, p, &r, &format!("Настройки стримера: {title}"));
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
                                let avatar = if p.glass { cards::neutral(p, 0.08) } else { p.soft_hover };
                                ui.painter().circle_filled(center, 26., avatar);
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
                                    w::paint_platform_hover(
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
                                        r.id.with(("platform", i)),
                                        !r.dragged() && (r.hovered() || r.has_focus()),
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
                                if r.clicked() && !toggle {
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
                        if p.glass {
                            w::paint_control_surface(&ghost, panel, p, 8);
                        } else {
                            ghost.rect_filled(panel, 9, p.soft_hover);
                            ghost.rect_stroke(panel, 9, Stroke::new(1., p.accent), StrokeKind::Inside);
                        }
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
                        secondary,
                    );
                    if let Some(t) = tip {
                        r.clone().on_hover_text(t);
                    }
                    let rect =
                        Rect::from_min_size(tile.right_top() + vec2(-28., 1.), vec2(28., 24.));
                    let more = ui
                        .interact(rect, id.with("more"), Sense::click())
                        .on_hover_cursor(egui::CursorIcon::PointingHand);
                    more.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, more.enabled(), "Ещё действия"));
                    if r.hovered() || more.hovered() || more.has_focus() {
                        let tint = if p.glass { p.text } else { w::accent_glyph_between(p, p.text, p.bg, p.soft, p.soft, false) };
                        let at = if p.glass { rect.center() - vec2(0., 5.) } else { rect.center() };
                        w::icon_hover_for(ui, at, '\u{e1fe}', 15., tint, more.id, more.enabled() && (more.hovered() || more.has_focus()));
                    }
                    let mut actions = |ui: &mut Ui| {
                        if let Item::Folder(k) = item {
                            if ui.fc_button("Переименовать").clicked() {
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
                                let is_favorite = d.favorite.contains(k);
                                if ui.fc_button(if is_favorite {"Убрать из избранного"} else {"В избранное"}).clicked() {
                                    if is_favorite { d.favorite.remove(k); } else { d.favorite.insert(k.clone()); }
                                    metadata_changed = true;
                                    ui.close();
                                }
                                ui.fc_menu("Цветная метка", |ui| {
                                    for (index, (name, color)) in DESKTOP_COLORS.iter().enumerate() {
                                        if ui.fc_button(egui::RichText::new(*name).color(*color)).clicked() {
                                            d.colors.insert(k.clone(),index as u8); metadata_changed=true; ui.close();
                                        }
                                    }
                                    if ui.fc_button("Без метки").clicked() {
                                        d.colors.remove(k); metadata_changed=true; ui.close();
                                    }
                                });
                                if ui.fc_button("Выделить").clicked() {
                                    if !self.desk.selection.contains(item) {
                                        self.desk.selection.push(item.clone());
                                    }
                                    ui.close();
                                }
                                if ui.fc_button("Смотреть").clicked() {
                                    if let Some(path) = c.file() {
                                        open_path(path)
                                    } else {
                                        self.say_err("Файл не найден")
                                    }
                                    ui.close();
                                }
                                if ui.fc_button("В проводнике").clicked() {
                                    if let Some(path) = c.file() {
                                        reveal(path)
                                    } else {
                                        self.say_err("Файл не найден")
                                    }
                                    ui.close();
                                }
                                if ui.fc_button("Добавить ещё в папку…").clicked() {
                                    self.desk.send(vec![item.clone()]);
                                    ui.close();
                                }
                            }
                        }
                        if smart == Smart::Normal && (d.folders
                            .iter()
                            .any(|f| f.id != at && item != &Item::Folder(f.id))
                            || at != 0)
                        {
                            if ui.fc_button("Переместить…").clicked() {
                                self.desk.show(Dialog::To(self.desk.moving(item), true));
                                ui.close();
                            }
                        }
                        if smart == Smart::Normal && ui
                            .fc_button(if matches!(item, Item::Folder(_)) {
                                "Удалить папку…"
                            } else if at == 0 {
                                "Убрать со стола"
                            } else {
                                "Ярлык в корзину"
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
                if smart == Smart::Normal && !over_folder
                    && let Some(item) = egui::DragAndDrop::payload::<Item>(ui.ctx())
                    && let Some(pos) = ui.input(|i| i.pointer.interact_pos())
                    && area.contains(pos)
                    && ui.clip_rect().contains(pos)
                {
                    let offset = pos - start;
                    let dst = (offset.y / step.y) as usize * cols + (offset.x / step.x) as usize;
                    ui.painter().rect_stroke(
                        grid(dst),
                        if p.glass { 8 } else { 12 },
                        Stroke::new(1.5, if p.glass { p.text } else { p.accent }),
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
        if let Some(clips) = join {
            match crate::compilation::Dialog::new(clips, &self.eng.cfg()) {
                Ok(dialog) => self.compilation_dlg = Some(dialog),
                Err(e) => self.say_err(e),
            }
        }
        if let Some((item, target)) = drop_to {
            let moving = self.desk.moving(&item);
            if let Err(msg) = d.place(&moving, target, true) {
                self.say_hint(msg);
                return;
            }
        } else if let Some((item, slot)) = reposition {
            d.arrange(&items, Some((&item, slot)));
        } else if let Some(i) = detach {
            d.discard(&i);
        } else if let Some(k) = enter {
            d.current = k;
            self.desk.focus_contents = keyboard_enter;
            self.desk.selection.clear();
            self.desk.tidy = false;
        } else if !metadata_changed {
            return;
        }
        self.save_desktop(d);
    }
}

impl App {
    pub(super) fn first_link_step(&mut self) {
        self.picker.cancel_lookup();
        self.desk.step = StartStep::Clip;
    }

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
    fn first_source(&mut self, ui: &mut Ui, p: &Pal, _now: f64) {
        let area = ui.available_rect_before_wrap();
        let streamer = self.desk.step == StartStep::Streamer;
        let width = (area.width() - 24.).min(486.);
        let y = (area.center().y - if streamer { 142. } else { 96. }).max(area.top());
        let bounds = Rect::from_min_size(pos2(area.center().x - width / 2., y), vec2(width, area.bottom() - y));
        let mut panel = ui.new_child(egui::UiBuilder::new().max_rect(bounds).layout(egui::Layout::top_down(egui::Align::Min)));
        egui::ScrollArea::vertical().id_salt("first_source").auto_shrink([false,true]).show(&mut panel, |ui| {
            w::title(ui, p, if streamer { "За кем следить?" } else { "Скачать клип по ссылке" }, w::T_TITLE);
            if streamer {
                w::wrap(ui, p, "Введи ник и выбери площадку или вставь ссылку на канал.", w::T_TEXT, true);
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
        let width = (area.width() - 24.).min(816.);
        let top = mid.y - 143.;
        let left=mid.x-width*0.5;
        let ink=if p.glass {p.text}else{w::legible_ink(p.accent,p.card)};
        ui.painter().text(pos2(left+6.,top+12.),Align2::LEFT_CENTER,"Новый клип",w::fb(32.),p.text);
        ui.painter().text(pos2(left+6.,top+46.),Align2::LEFT_CENTER,"Выбери источник видео",w::f(15.),p.muted);
        let options = [
            ("Следить за эфиром", "Twitch, Kick, YouTube", "Эфир"),
            ("Найти моменты", "Запись Twitch или Kick", "Записи"),
            ("Открыть файл", "Видео с компьютера", "Фильмы"),
        ];
        for (i, (label, sub, icon)) in options.iter().enumerate() {
            let size=width/3.;
            let tile=Rect::from_min_size(pos2(left+size*i as f32+6.,top+81.),vec2(size-12.,148.));
            let hit=ui.interact(tile,ui.make_persistent_id(("begin",i)),Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            hit.widget_info(||egui::WidgetInfo::labeled(egui::Role::Button,hit.enabled(),*label));
            let hover = if p.glass {
                w::glass_progress(ui, hit.id.with("source-arrow"), hit.hovered())
            } else {
                ui.ctx().animate_bool_with_time(hit.id.with("edge"),hit.hovered(),0.12)
            };
            let paint=ui.painter();
            if !w::light_action(ui,p,&hit,18.) {
                paint.rect_filled(tile,18,w::lerp(p.soft,p.soft_hover,hover));
            }
            if !p.glass {
                let border=if hit.has_focus(){1.}else{0.12+0.52*hover};
                paint.rect_stroke(tile,18,Stroke::new(if hit.has_focus(){2.}else{1.},ink.gamma_multiply(border)),StrokeKind::Inside);
            }
            // Move the entire group together. Keep the two baselines and
            // the hit target independent of the lens's changing thickness.
            let face = w::painted_rect(ui, p, &hit, tile);
            let content = tile.translate(face.center() - tile.center());
            let point=content.min+vec2(34.,35.);
            if let Some(ch)=w::icon_for(icon) {
                w::icon_hover_for(ui,point,ch,28.,ink,hit.id,hit.hovered() || hit.has_focus());
            }
            let t=w::symbol_phase(ui,hit.id.with("source-arrow"),hit.hovered() || hit.has_focus());
            let step=3.6*t*t*(3.-2.*t);
            let arrow=content.right_top()+vec2(-27.+step,26.-step);
            let pen=Stroke::new(1.5,w::lerp(p.muted,ink,hover));
            for start in [vec2(-10.-step,10.+step),vec2(-10.,0.),vec2(0.,10.)] {
                paint.line_segment([arrow+start,arrow],pen);
            }
            let x=content.left()+20.;
            paint.text(pos2(x,content.bottom()-53.),Align2::LEFT_CENTER,label,w::fb(17.),p.text);
            paint.text(pos2(x,content.bottom()-27.),Align2::LEFT_CENTER,sub,w::f(w::T_TEXT),p.muted);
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
        let link = Rect::from_center_size(pos2(mid.x, top + 271.), vec2(248., 36.));
        let resp = ui
            .interact(link, ui.make_persistent_id("first_link"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        resp.widget_info(||egui::WidgetInfo::labeled(egui::Role::Button,true,"Добавить клип по ссылке"));
        if !p.glass && resp.has_focus(){ui.painter().rect_stroke(link.expand(2.),12,Stroke::new(1.5,p.text),StrokeKind::Outside);}
        if !w::light_action(ui, p, &resp, 16.) {
            ui.painter().rect_filled(link, 8, if resp.hovered() { p.soft_hover } else { p.soft });
        }
        ui.painter().text(
            w::painted_rect(ui, p, &resp, link).center(),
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
    fn desktop_trash_recovers_nested_pins_and_preserves_metadata() {
        let mut d=Desktop::default();
        d.name(None,"Проект").unwrap();
        let top=d.folders[0].id;
        d.current=top;
        d.name(None,"Черновики").unwrap();
        let child=d.folders[1].id;
        let clip=Item::Video("clip".into());
        d.place(&[clip.clone()],child,false).unwrap();
        d.favorite.insert("clip".into());
        d.colors.insert("clip".into(),2);
        d.discard(&Item::Folder(top));
        assert_eq!(d.current,0);
        let mut d:Desktop=serde_json::from_slice(&serde_json::to_vec(&d).unwrap()).unwrap();
        d.name(None,"Проект").unwrap();
        d.restore(0).unwrap();
        assert_eq!(d.title(top),"Проект (2)");
        assert_eq!(d.path(child),vec![0,top,child]);
        assert_eq!(d.pins(child),&[clip.clone()]);
        assert!(d.favorite.contains("clip"));
        assert_eq!(d.colors.get("clip"),Some(&2));
        d.current=child;
        d.discard(&clip);
        assert!(d.pins(child).is_empty());
        d.restore(0).unwrap();
        assert_eq!(d.pins(child),&[clip]);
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
    #[test]
    fn desktop_folder_content_follows_flap_and_returns() {
        let ctx = egui::Context::default();
        let sample = |time, hovered| {
            let mut offset = egui::Vec2::ZERO;
            ctx.run_ui(egui::RawInput {time:Some(time),..Default::default()},|ui|{
                let id = Id::unique("occupied-folder");
                let area = Rect::from_min_size(ui.cursor().min,vec2(89.,66.));
                folder_tile_icon(ui,&w::palette("dark"),area,true,id,hovered);
                offset = w::folder_mark_offset(ui,id,hovered);
            }).textures_delta.clear();
            offset
        };
        let rest = sample(0.,false);
        sample(0.1,true);
        assert!(sample(0.5,true).x < rest.x - 4.);
        sample(0.6,false);
        assert_eq!(sample(1.,false),rest);
    }

    #[test]
    fn desktop_marquee_selects_mixed_items_and_respects_tile_drags() {
        use egui::{Event, PointerButton, pos2};
        let ctx = egui::Context::default();
        let p = w::palette("dark");
        let mut desk = State::default();
        let layout = vec![(Item::Folder(2),0),(Item::Channel("test".into()),1),(Item::Video("1".into()),2)];
        let grid = |i:usize| Rect::from_min_size(pos2(20.+100.*i as f32,20.),vec2(80.,80.));
        let button = |pos,pressed| Event::PointerButton {pos,button:PointerButton::Primary,pressed,modifiers:Default::default()};
        let mut draw = |events| {
            let mut menu = false;
            ctx.run_ui(egui::RawInput {events,..Default::default()},|ui|{
                egui::ScrollArea::vertical().show(ui,|ui|{
                    let area=Rect::from_min_size(ui.cursor().min,vec2(440.,400.));
                    let bg=desk.select_area(ui,&p,area,&layout,grid);
                    bg.context_menu(|ui|{menu=true;ui.label("Создать папку");});
                    for (_,i) in &layout {ui.interact(grid(*i),Id::unique(i),Sense::click_and_drag());}
                });
            }).textures_delta.clear();
            (desk.selection.len(),desk.marquee.is_some(),menu)
        };
        let a=pos2(360.,190.);
        let b=pos2(50.,50.);
        draw(vec![]);
        draw(vec![Event::PointerMoved(a),button(a,true)]);
        assert!(draw(vec![Event::PointerMoved(b)]).1);
        assert_eq!(draw(vec![button(b,false)]).0,3);
        draw(vec![button(b,true)]);
        assert!(!draw(vec![Event::PointerMoved(a)]).1);
        assert_eq!(draw(vec![button(a,false)]).0,3);
        draw(vec![button(a,true)]);
        assert_eq!(draw(vec![button(a,false)]).0,0);
        let right = |pressed| Event::PointerButton {pos:a,button:PointerButton::Secondary,pressed,modifiers:Default::default()};
        draw(vec![right(true)]);
        assert!(draw(vec![right(false)]).2);
    }

    #[test]
    fn desktop_video_has_focus_ring_and_separates_keyboard_open_from_mouse_selection() {
        let ctx = egui::Context::default();
        let p = w::palette("dark");
        let rect = Rect::from_min_size(egui::pos2(32., 48.), vec2(126., 96.));
        let id = egui::Id::unique("video_fixture");
        let draw = |time, events| {
            let mut action = (false, false);
            let mut output = ctx.run_ui(egui::RawInput { time: Some(time), events, ..Default::default() }, |ui| {
                let tile = ui.interact(rect, id, Sense::click_and_drag());
                action = desktop_video_activate(ui, &p, &tile, "Второй клип");
            });
            let ring = output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r)
                if r.rect == rect.shrink(2.0) && r.stroke.width == 2.0 && r.stroke.color == p.text));
            output.textures_delta.clear();
            (action, ring)
        };
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let button = |pressed| egui::Event::PointerButton { pos: rect.center(), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        assert_eq!(draw(0.0, vec![]), ((false, false), false));
        assert_eq!(draw(0.1, vec![key(Key::Enter)]), ((false, false), false));
        assert_eq!(draw(0.2, vec![key(Key::Tab)]), ((false, false), true));
        assert_eq!(draw(0.3, vec![key(Key::Enter)]), ((true, false), true));
        assert_eq!(draw(0.4, vec![key(Key::Space)]), ((true, false), true));
        assert!(!draw(1.0, vec![egui::Event::PointerMoved(rect.center()), button(true)]).0.1);
        assert_eq!(draw(1.05, vec![button(false)]).0, (false, true));
    }

    #[test]
    fn desktop_folder_opens_with_keyboard_or_double_click_not_single_click() {
        let ctx = egui::Context::default();
        let p = w::palette("dark");
        let id = egui::Id::unique("folder_fixture");
        let rect = Rect::from_min_size(egui::pos2(32., 48.), vec2(126., 96.));
        let draw = |time, events| {
            let mut active = false;
            let mut focused = false;
            let mut output = ctx.run_ui(egui::RawInput { time: Some(time), events, ..Default::default() }, |ui| {
                let tile = ui.interact(rect, id, Sense::click_and_drag());
                active = desktop_folder_activate(ui, &p, &tile, "Тестовая папка с клипом");
                focused = tile.has_focus();
            });
            let ring = output.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r)
                if r.rect == rect.shrink(2.0) && r.stroke.width == 2.0 && r.stroke.color == p.text));
            output.textures_delta.clear();
            (active, focused, ring)
        };
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        let button = |pressed| egui::Event::PointerButton { pos: rect.center(), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        assert_eq!(draw(0.0, vec![]), (false, false, false));
        assert_eq!(draw(0.1, vec![key(Key::Tab)]), (false, true, true));
        assert_eq!(draw(0.2, vec![key(Key::Enter)]), (true, true, true));
        assert!(!draw(1.0, vec![egui::Event::PointerMoved(rect.center()), button(true)]).0);
        assert!(!draw(1.05, vec![button(false)]).0, "first physical click must not open");
        assert!(!draw(1.15, vec![button(true)]).0);
        assert!(draw(1.20, vec![button(false)]).0, "second physical click must open");
    }

}
