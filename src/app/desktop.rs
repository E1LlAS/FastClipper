use super::*;
use serde::{Deserialize, Serialize};
mod workspace;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
enum Item {
    Folder(u64),
    Channel(String),
    Video(String),
}
#[derive(PartialEq, Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
struct Folder {
    id: u64,
    parent: u64,
    name: String,
    pins: Vec<Item>,
}
#[derive(PartialEq, Clone, Debug, Serialize, Deserialize)]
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
        Self::Normal => crate::t("Папки"), Self::Favorite => crate::t("Избранное"), Self::Streamer => crate::t("По стримерам"),
        Self::Score => crate::t("По оценке"), Self::Date => crate::t("По дате"),
    } }
    fn group(self, c: &Clip) -> String { match self {
        Self::Streamer => if c.login.is_empty() { crate::t("Без стримера").into() } else { crate::kick::slug(&c.login).into() },
        Self::Score => c.displayed_rating().map_or_else(|| crate::t("Без оценки").into(), |score| crate::tf!("Оценка: {score}")),
        Self::Date => {
            let time = c.created.trim();
            time.get(..10).filter(|day| day.as_bytes().iter().enumerate().all(|(i,b)|
                if matches!(i,4|7) {*b==b'-'} else {b.is_ascii_digit()}))
                .or_else(||time.split_whitespace().next()).unwrap_or(crate::t("Без даты")).into()
        },
        _ => String::new(),
    } }
}

fn smart_clips<'a>(mode: Smart, clips: impl IntoIterator<Item=&'a Clip>, favorites: &HashSet<String>) -> Vec<&'a Clip> {
    let mut rows: Vec<_> = clips.into_iter().filter(|c| mode != Smart::Favorite || favorites.contains(&c.id)).collect();
    rows.sort_by(|a,b| {
        let order = match mode {
            Smart::Streamer => mode.group(a).to_lowercase().cmp(&mode.group(b).to_lowercase()),
            Smart::Score => b.displayed_rating().cmp(&a.displayed_rating()),
            _ => b.created.cmp(&a.created),
        };
        order.then_with(|| b.created.cmp(&a.created)).then_with(|| a.id.cmp(&b.id))
    });
    rows
}

#[derive(PartialEq, Clone, Debug, Serialize, Deserialize, Default)]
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
        self.folders.iter_mut()
            .find(|f| f.id == id && id != 0)
            .map_or(&mut self.root, |f| &mut f.pins)
    }
    fn pin_imports(&mut self, parent: u64, ids: impl Iterator<Item = String>) -> usize {
        let parent = self.folder(parent).map_or(0, |f| f.id);
        let pins = self.pins_mut(parent);
        let mut seen: HashSet<_> = pins.iter().cloned().collect();
        let before = pins.len();
        pins.extend(ids.map(Item::Video).filter(|item| seen.insert(item.clone())));
        pins.len() - before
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
        self.folder(id).map_or(crate::t("Рабочий стол"), |f| f.name.as_str())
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
    const NAME_LIMIT: usize = 60;

    fn available_name(&self, parent: u64, base: &str, id: u64) -> String {
        let mut number = 2;
        loop {
            let suffix = format!(" ({number})");
            let stem: String = base.chars().take(Self::NAME_LIMIT - suffix.len()).collect();
            let candidate = format!("{}{suffix}", stem.trim_end());
            if !self.duplicate(parent, &candidate, id) { return candidate; }
            number += 1;
        }
    }

    fn name(&mut self, id: Option<u64>, text: &str) -> Result<(), &'static str> {
        let name = text.trim();
        if name.is_empty() || name.chars().count() > Self::NAME_LIMIT {
            return Err(crate::t("Введи название от 1 до 60 символов"));
        }
        let parent = id
            .and_then(|k| self.folder(k))
            .map_or(self.current, |f| f.parent);
        if self.duplicate(parent, name, id.unwrap_or(0)) {
            return Err(crate::t("Такая папка уже есть"));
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
            return Err(crate::t("Папка не найдена"));
        }
        for item in items {
            if let Item::Folder(k) = item {
                let Some(f) = self.folder(*k) else {
                    return Err(crate::t("Папка не найдена"));
                };
                if self.path(target).contains(k) {
                    return Err(crate::t("Нельзя переместить папку внутрь себя"));
                }
                if self.duplicate(target, &f.name, *k) {
                    return Err(crate::t("Внутри уже есть папка с таким именем"));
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
        if let Some((i, dst)) = drag
            && let Some(src) = result.iter().find(|(k, _)| k == i).map(|(_, n)| *n) {
            for (_, slot) in &mut result {
                if *slot == dst {
                    *slot = src
                } else if *slot == src {
                    *slot = dst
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
        match self.trash.get(index).cloned().ok_or(crate::t("Элемент не найден"))? {
            Trash::Pin { parent, item, slot } => {
                let parent = if self.folder(parent).is_some() { parent } else { 0 };
                if !self.pins(parent).contains(&item) { self.pins_mut(parent).push(item.clone()); }
                if let Some(slot) = slot && !self.slots.iter().any(|(id, i, n)| *id == parent && (i == &item || *n == slot)) {
                    self.slots.push((parent, item, slot));
                }
            }
            Trash::Tree { mut folders, slots } => {
                let ids: HashSet<_> = folders.iter().map(|f| f.id).collect();
                if self.folders.iter().any(|f| ids.contains(&f.id)) { return Err(crate::t("Папка уже существует")); }
                for f in &mut folders {
                    if !ids.contains(&f.parent) {
                        if self.folder(f.parent).is_none() { f.parent = 0; }
                        if self.duplicate(f.parent, &f.name, f.id) {
                            f.name = self.available_name(f.parent, &f.name, f.id);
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
        if self.key != clip.id || &self.path != file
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
            ui.label(crate::t("Загрузка превью…"));
        } else {
            ui.label(crate::t("Превью недоступно"));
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
            return Err(crate::t("Для импорта открой обычную папку на рабочем столе.").into());
        }
        if self.imports.is_some() {
            return Err(crate::t("Дождись завершения импорта на рабочий стол.").into());
        }
        let total = files.len();
        files.retain(|file| crate::cinema::import::supported(file));
        if files.is_empty() {
            return Err(crate::t("Перетащи видео из Проводника.").into());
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
        let identity = store::OwnedMedia::inspect(&path).ok();
        let duration = crate::ff::import_video_duration(&file)?;
        if !duration.is_finite() || duration <= 0. { return None; }
        let mut clip = Clip { files: vec![file.clone()], src: file.clone(), title,
            source: "Файл".into(), duration, ..Default::default() };
        // An imported external file is never owned or deleted by FastClipper.
        if let Some(identity) = identity {
            if !identity.still_owned().unwrap_or(false) {return None;}
            clip.refresh_video(&identity.video_revision(),duration);
        }
        clip.rest.insert("source_path".into(), serde_json::Value::String(file));
        Some(clip)
    }).collect()
}
#[test]
fn desktop_includes_local_projects_once_in_all_views() {
    let catalog = [Clip {id:"recording".into(),..Default::default()}];
    let drafts = [catalog[0].clone(), Clip { id:"local-project-9".into(),..Default::default() }];
    let favorites = HashSet::from(["local-project-9".to_string()]);
    let all = || library_clips(&catalog, drafts.iter());
    assert_eq!(all().find(|c| favorites.contains(&c.id)).unwrap().id, "local-project-9");
    let rows = smart_clips(Smart::Favorite, all(), &favorites);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "local-project-9");
    for mode in [Smart::Streamer, Smart::Date, Smart::Score] {
        assert_eq!(smart_clips(mode, all(), &favorites).len(), 2);
    }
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
    let title = c.library_title();
    if !title.trim().is_empty() {
        title.into_owned()
    } else if !c.login.is_empty() {
        crate::kick::slug(&c.login).into()
    } else {
        crate::t("Клип").into()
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
    desktop_tile_access(ui, p, r, &crate::tf!("Открыть клип: {title}"));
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
                    w::title(ui,p,if id.is_some(){crate::t("Переименовать папку")}else{crate::t("Новая папка")},w::T_TITLE);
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
                    w::title(ui,p,crate::t("Корзина рабочего стола"),w::T_TITLE);
                    if d.trash.is_empty() { ui.label(crate::t("Корзина пуста")); }
                    let mut restore = None;
                    let titles = {
                        let needed: HashSet<_> = d.trash.iter().filter_map(|entry| match entry {
                            Trash::Pin { item: Item::Video(key), .. } => Some(key.as_str()),
                            _ => None,
                        }).collect();
                        let store = self.store.lock().unwrap();
                        library_clips(&store.clips, self.editor.recording_drafts())
                            .filter(|clip| needed.contains(clip.id.as_str()))
                            .map(|clip| (clip.id.clone(), clip_name(clip)))
                            .collect::<std::collections::HashMap<_, _>>()
                    };
                    w::modal_scroll((ui.ctx().content_rect().height()-165.).clamp(64.,280.)).id_salt("desktop_trash").show(ui, |ui| {
                        for (index, entry) in d.trash.iter().enumerate().rev() {
                            let title = match entry {
                                Trash::Tree{folders,..} => folders.iter().find(|f| !folders.iter().any(|p| p.id==f.parent))
                                    .map(|f| f.name.clone()).unwrap_or_else(|| crate::t("Папка").into()),
                                Trash::Pin{item:Item::Video(key),..} => titles.get(key).cloned().unwrap_or_else(|| crate::t("Клип недоступен").into()),
                                Trash::Pin{item:Item::Channel(key),..} => crate::kick::slug(key).to_owned(),
                                _ => crate::t("Ярлык").into(),
                            };
                            ui.horizontal(|ui|{
                                ui.label(title);
                                if w::button(ui,p,"Восстановить",Kind::Soft).clicked() { restore=Some(index); }
                            });
                        }
                    });
                    if let Some(index)=restore { match d.restore(index) {
                        Ok(()) => { self.save_desktop(d.clone()); self.desk.error.clear(); },
                        Err(e) => self.desk.error=e.into(),
                    }}
                    cancel|=w::button(ui,p,"Закрыть",Kind::Soft).clicked();
                }
                Dialog::Delete(k)=>{
                    w::title(ui,p,crate::t("Удалить папку?"),w::T_TITLE);
                    w::wrap(ui,p,crate::tf!("«{}» и все вложенные папки вместе с ярлыками попадут в корзину. Клипы останутся в библиотеке, слежение продолжится.",d.title(*k)),w::T_TEXT,false);
                    ui.horizontal(|ui|{
                        cancel|=w::button(ui,p,"Отмена",Kind::Soft).clicked();
                        if w::button(ui,p,"Удалить папку",Kind::Danger).clicked(){d.discard(&Item::Folder(*k));done=true;}
                    });
                }
                Dialog::To(items,moving)=>{
                    w::title(ui,p,if *moving{crate::t("Переместить")}else{crate::t("Добавить на рабочий стол")},w::T_TITLE);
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
                        let visible = store.cfg.streamers.iter().filter(|s| crate::youtube_live::can_watch(&s.login));
                        for s in visible.clone().filter(|s| s.linked_to.as_deref().is_none_or(|id| !crate::youtube_live::can_watch(id))) {
                            let linked=visible.clone().filter(|r|r.login==s.login||r.linked_to.as_ref()==Some(&s.login)).collect::<Vec<_>>();
                            let mut label=nick(s).to_string();
                            if !label.to_lowercase().contains(&q){
                                let Some(r)=linked.iter().find(|r|format!("{} {}",crate::kick::site(&r.login),crate::kick::slug(&r.login)).to_lowercase().contains(&q))else{continue};
                                label=format!("{label} · {} {}",crate::kick::site(&r.login),crate::kick::slug(&r.login));
                            }
                            badges.insert(s.login.clone(),linked.iter().map(|r|crate::kick::site(&r.login)).collect::<Vec<_>>());
                            rows.push((Item::Channel(s.login.clone()),label));
                        }
                    }else{
                        for c in library_clips(&store.clips, self.editor.recording_drafts()){
                            rows.push((Item::Video(c.id.clone()),format!("{} · {}  {}  {}",clip_name(c),crate::kick::slug(&c.login),super::media_duration(self.editor.library_duration(c)),c.created)));
                        }
                    }
                    drop(store);
                    rows.retain(|(i,name)|!existing.contains(i)&&name.to_lowercase().contains(&q));
                    if rows.is_empty(){w::label(ui,p,if q.is_empty(){crate::t("Больше нечего добавить")}else{crate::t("Ничего не найдено")},w::T_HINT,true);}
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
                        if w::button_dim(ui,p,&crate::tf!("Добавить ({})",selected.len()),Kind::Accent,!selected.is_empty(),false).clicked()&&!selected.is_empty(){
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
                self.say_ok(crate::tf!("Готово · {}", d.title(k)));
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
            self.say_hint(crate::t("Папка изменилась или занята. Перетащи видео ещё раз."));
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
            let imported = engine.store.lock().unwrap().import_batch(rows, &keys);
            let result = imported.map(|batch| {
                engine.reviews.submit(&engine.store, batch.review);
                batch.ids
            });
            let _ = tx.send((parent, result));
            ctx.request_repaint();
        });
    }

    // Import completion belongs to the task, even if its tab has been closed.
    pub(super) fn poll_desktop_import(&mut self) -> bool {
        use std::sync::mpsc::TryRecvError;
        let Some(rx) = &self.desk.imports else { return false };
        let outcome = rx.try_recv();
        if matches!(outcome, Err(TryRecvError::Empty)) { return true; }
        self.desk.imports = None;
        match outcome {
            Err(_) => self.say_err(crate::t("Не удалось импортировать видео")),
            Ok((_, Err(e))) if e.kind() == std::io::ErrorKind::Interrupted =>
                self.say_hint(crate::t("Импорт остановлен")),
            Ok((_, Err(e))) => self.say_err(crate::tf!("Не удалось сохранить импорт. {}", store::disk_hint(&e))),
            Ok((_, Ok(ids))) if ids.is_empty() => self.say_err(crate::t("Нет файлов с видеодорожкой")),
            Ok((parent, Ok(ids))) => {
                let (count, saved) = {
                    let mut st = self.store.lock().unwrap();
                    let live: HashSet<_> = st.clips.iter().map(|c| c.id.clone()).collect();
                    let count = st.cfg.desktop.pin_imports(parent, ids.into_iter().filter(|id| live.contains(id)));
                    let saved = if count > 0 { st.save_preferences() } else { Ok(()) };
                    (count, saved)
                };
                match saved {
                    Ok(()) => self.say_ok(crate::tf!("Добавлено на рабочий стол: {count}")),
                    Err(e) => self.say_err(crate::tf!("Видео в библиотеке, но ярлыки не сохранены. {}", store::disk_hint(&e))),
                }
            }
        }
        false
    }
}

fn source_rects(area: Rect, min_link: f32) -> ([Rect; 3], Rect) {
    let width = (area.width() - 36.).clamp(24., 804.);
    let card_w = (width - 2. * w::GAP_M) / 3.;
    let compact = area.height() < 288.;
    let (header, gap, footer) = if compact { (52., w::GAP_M, w::CTL_H) } else { (80., 24., 36.) };
    let card_h = (area.height() - header - gap - footer).clamp(86., 148.);
    let y = area.center().y + (header - card_h - gap - footer) * 0.5;
    let cards = std::array::from_fn(|i| Rect::from_min_size(
        pos2(area.center().x - width * 0.5 + i as f32 * (card_w + w::GAP_M), y),
        vec2(card_w, card_h),
    ));
    let link = Rect::from_center_size(
        pos2(area.center().x, y + card_h + gap + footer * 0.5),
        vec2(card_w.max(min_link).min(width), footer),
    );
    (cards, link)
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
        s.clips.is_empty() && !s.cfg.streamers.iter().any(|r| crate::youtube_live::can_watch(&r.login)) && s.cfg.desktop.empty()
    }
    fn first_source(&mut self, ui: &mut Ui, p: &Pal, _now: f64) {
        let area = ui.available_rect_before_wrap();
        let streamer = self.desk.step == StartStep::Streamer;
        let width = (area.width() - 24.).clamp(1., 486.);
        let title = if streamer { crate::t("За кем следить?") } else { crate::t("Скачать клип по ссылке") };
        let hint = crate::t("Введи ник и выбери площадку или вставь ссылку на канал.");
        let gap = ui.spacing().item_spacing.y;
        // Keep the text field stable when validation or extra account options appear.
        let mut height = ui.painter().layout(title.into(), w::fb(w::T_TITLE), p.text, width).size().y
            + 2. * (w::GAP_S + gap + w::CTL_H);
        if streamer {
            height += ui.painter().layout(hint.into(), w::f(w::T_TEXT), p.muted, width).size().y
                + w::CTL_H + 2. * gap;
        }
        let y = (area.center().y - 0.5 * height).max(area.top());
        let bounds = Rect::from_min_size(pos2(area.center().x - width / 2., y), vec2(width, area.bottom() - y));
        let mut panel = ui.new_child(egui::UiBuilder::new().max_rect(bounds).layout(egui::Layout::top_down(egui::Align::Min)));
        egui::ScrollArea::vertical().id_salt("first_source").auto_shrink([false,true]).show(&mut panel, |ui| {
            w::title(ui, p, title, w::T_TITLE);
            if streamer {
                w::wrap(ui, p, hint, w::T_TEXT, true);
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
        let (cards, link) = source_rects(area, w::button_width(ui, "Клип по ссылке Twitch или Kick"));
        let compact = area.height() < 288.;
        let first = cards[0].left_top();
        let ink=if p.glass {p.text}else{w::legible_ink(p.accent,p.card)};
        ui.painter().text(first - vec2(0., if compact { 40. } else { 66. }),
            Align2::LEFT_CENTER, crate::t("Новый клип"), w::fb(if compact { 24. } else { 32. }), p.text);
        ui.painter().text(first - vec2(0., if compact { 18. } else { 32. }),
            Align2::LEFT_CENTER, crate::t("Выбери источник видео"), w::f(if compact { w::T_TEXT } else { w::T_HEAD }), p.muted);
        let options = [
            (crate::t("Следить за эфиром"), if cfg!(fc_creator) { "Twitch, Kick" } else { "Twitch, Kick, YouTube" }, "Эфир"),
            (crate::t("Найти моменты"), crate::t("Запись Twitch или Kick"), "Записи"),
            (crate::t("Открыть файл"), crate::t("Видео с компьютера"), "Фильмы"),
        ];
        let inset = if cards[0].width() < 158. { w::GAP_S }
            else if cards[0].width() < 202. { w::GAP_M } else { 20. };
        let text_width = (cards[0].width() - 2. * inset).max(1.);
        let title_font = if text_width < 140. { w::fb(w::T_TEXT) }
            else if text_width < 159. { w::fb(w::T_HEAD) } else { w::fb(17.) };
        let sub_font = if text_width < 159. { w::f(w::T_HINT) } else { w::f(w::T_TEXT) };
        for (i, (label, sub, icon)) in options.iter().enumerate() {
            let tile = cards[i];
            let hit=ui.interact(tile,ui.make_persistent_id(("begin",i)),Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            if p.festive {
                w::winter::ledge(ui, hit.id, tile, 18., if compact { 5. } else { 15. });
            }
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
            let point = content.min + vec2(inset + 14., if compact { 20. } else { 35. });
            if let Some(ch)=w::icon_for(icon) {
                w::icon_hover_for(ui,point,ch,if compact { 24. } else { 28. },ink,hit.id,hit.hovered() || hit.has_focus());
            }
            let t=w::symbol_phase(ui,hit.id.with("source-arrow"),hit.hovered() || hit.has_focus());
            let step=3.6*t*t*(3.-2.*t);
            let arrow = pos2(content.right() - inset - 9. + step, point.y - 5. - step);
            let pen=Stroke::new(1.5,w::lerp(p.muted,ink,hover));
            for start in [vec2(-10.-step,10.+step),vec2(-10.,0.),vec2(0.,10.)] {
                paint.line_segment([arrow+start,arrow],pen);
            }
            let x = content.left() + inset;
            let name = fit_text(paint, label, title_font.clone(), text_width, false);
            let details = fit_text(paint, sub, sub_font.clone(), text_width, false);
            paint.text(pos2(x, content.bottom() - if compact { 42. } else { 53. }),
                Align2::LEFT_CENTER, &name, title_font.clone(), p.text);
            paint.text(pos2(x, content.bottom() - if compact { 19. } else { 27. }),
                Align2::LEFT_CENTER, &details, sub_font.clone(), p.muted);
            if name != *label || details != *sub {
                hit.clone().on_hover_text(format!("{label} · {sub}"));
            }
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
        let resp = ui
            .interact(link, ui.make_persistent_id("first_link"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        w::paint_button(ui, p, link, &resp, "Клип по ссылке Twitch или Kick", Kind::Soft, true);
        if p.festive {
            let gap = link.top() - cards[1].bottom();
            w::winter::ledge(ui, resp.id, link, 10., (gap - 3.).min(10.));
        }
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, crate::t("Клип по ссылке Twitch или Kick")));
        if resp.on_hover_text(crate::t("Вставить ссылку на клип Twitch или Kick  ·  Ctrl+V")).clicked() {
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
    fn source_cards_align_with_the_link_and_fit_a_short_window() {
        for (width, height) in [(1296., 674.), (603.5, 306.), (476., 183.), (400., 192.)] {
            let area = Rect::from_min_size(pos2(32., 78.), vec2(width, height));
            let (cards, link) = source_rects(area, 190.);
            for card in cards {
                assert!(area.contains_rect(card));
                assert!(card.bottom() + w::GAP_M <= link.top() + 0.01);
            }
            assert!(area.contains_rect(link));
            assert!((cards[1].center().x - link.center().x).abs() < 0.01);
            assert!((cards[1].width().max(190.) - link.width()).abs() < 0.01);
            assert!((link.center().x - area.center().x).abs() < 0.01);
        }
    }
    #[test]
    fn imports_use_the_original_folder_and_fall_back_to_root_if_removed() {
        let mut d = Desktop::default();
        d.name(None, "Загрузка").unwrap();
        let parent = d.folders[0].id;
        d.current = 0;
        assert_eq!(d.pin_imports(parent, ["a", "a", "b"].into_iter().map(String::from)), 2);
        assert!(d.root.is_empty());
        assert_eq!(d.pins(parent).len(), 2);
        assert_eq!(d.pin_imports(parent, std::iter::once("a".into())), 0);
        d.folders.clear();
        assert_eq!(d.pin_imports(parent, std::iter::once("b".into())), 1);
        assert_eq!(d.root.len(), 1);
    }

    #[test]
    fn restored_duplicate_folder_name_fits_the_same_limit_as_rename() {
        let mut d = Desktop::default();
        let base = "Я".repeat(60);
        d.name(None, &base).unwrap();
        let id = d.folders[0].id;
        d.discard(&Item::Folder(id));
        d.name(None, &base).unwrap();
        d.name(None, &format!("{} (2)", "Я".repeat(56))).unwrap();
        d.restore(0).unwrap();
        let restored = d.title(id).to_owned();
        assert_eq!(restored, format!("{} (3)", "Я".repeat(56)));
        d.name(Some(id), &restored).unwrap();
    }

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
    fn read_and_write_use_the_same_fallback_for_a_vanished_folder() {
        let mut desktop = Desktop::default();
        let video = Item::Video("detached".to_owned());
        desktop.pins_mut(99).push(video.clone());
        assert_eq!(desktop.pins(99), std::slice::from_ref(&video));
        assert_eq!(desktop.pins(0), desktop.pins(99));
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
        d.place(std::slice::from_ref(&clip),child,false).unwrap();
        d.favorite.insert("clip".into());
        d.colors.insert("clip".into(),2);
        d.discard(&Item::Folder(top));
        assert_eq!(d.current,0);
        let mut d:Desktop=serde_json::from_slice(&serde_json::to_vec(&d).unwrap()).unwrap();
        d.name(None,"Проект").unwrap();
        d.restore(0).unwrap();
        assert_eq!(d.title(top),"Проект (2)");
        assert_eq!(d.path(child),vec![0,top,child]);
        assert_eq!(d.pins(child),std::slice::from_ref(&clip));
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

#[test]
fn desktop_separates_unrated_rows_from_measured_zero() {
    let absent = Clip { id: "absent".into(), ..Default::default() };
    let zero = Clip { id: "zero".into(), why: "Только звук".into(), ..Default::default() };
    assert_eq!(Smart::Score.group(&absent), "Без оценки");
    assert_eq!(Smart::Score.group(&zero), "Оценка: 0");
    let rows = smart_clips(Smart::Score, [&absent, &zero], &HashSet::new());
    assert_eq!(rows[0].id, "zero");
}
