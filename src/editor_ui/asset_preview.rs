//! Versioned local assets. Drawing never reads a file or waits for a decoder.
mod decoder;
#[cfg(test)]
mod tests;

use super::{Banner, BannerPlacement, EditorUi, draft_source::FileState, folder, store};
use crossbeam_channel::{Receiver, Sender, bounded};
use decoder::Frame;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

const RECHECK: Duration = Duration::from_secs(1);
const RETRY: Duration = Duration::from_secs(5);
const CHANGED: &str = "Файл изменился во время чтения. Выбери его ещё раз.";

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Kind {
    Stock,
    Banner,
}
type Key = (Kind, String);

/// File identity detects replacement even when timestamps have been copied.
/// Sample three small windows for in-place edits on coarse timestamp volumes.
#[derive(PartialEq, Eq, Debug)]
struct Version(FileState, [u8; 32]);
impl Version {
    fn read(path: &Path) -> Result<Self, String> {
        let run = || -> std::io::Result<Self> {
            let mut file = File::open(path)?;
            let state = FileState::of(&file)?;
            let bytes = file.metadata()?.len();
            let mut hash = Sha256::new();
            let mut buf = [0; 8192];
            let size = bytes.min(buf.len() as u64);
            for offset in [0, (bytes - size) / 2, bytes - size] {
                file.seek(SeekFrom::Start(offset))?;
                file.read_exact(&mut buf[..size as usize])?;
                hash.update(&buf[..size as usize]);
                if size == bytes {
                    break;
                }
            }
            Ok(Self(state, hash.finalize().into()))
        };
        run().map_err(|_| crate::t("Файл перемещён или недоступен.").to_owned())
    }
}

pub(crate) struct Prepared {
    pub(super) path: String,
    pub(super) frame: Frame,
    version: Arc<Version>,
}

fn read(
    file: &Path,
    kind: Kind,
    destination: Option<&Path>,
    before: Version,
    stopped: &dyn Fn() -> bool,
) -> Result<Prepared, String> {
    let path = file.to_str().ok_or(crate::t("Не удалось прочитать имя файла."))?;
    let frame = decoder::decode(path, kind, stopped)?;
    if stopped() {
        return Err(crate::t("Импорт отменён.").into());
    }
    let target = match destination {
        Some(dir) => {
            if before != Version::read(file)? {
                return Err(CHANGED.into());
            }
            store::import_asset_stoppable(file, dir, stopped).map_err(|e| {
                if e.kind() == std::io::ErrorKind::Interrupted {
                    crate::t("Импорт отменён.").to_owned()
                } else {
                    store::disk_hint(&e).to_string()
                }
            })?
        }
        None => file.to_path_buf(),
    };
    if stopped() {
        return Err(crate::t("Импорт отменён.").into());
    }
    let after = Version::read(file)?;
    if before != after {
        return Err(CHANGED.into());
    }
    let version = if file == target {
        after
    } else {
        let copy = Version::read(&target)?;
        if copy.1 != after.1 {
            return Err(CHANGED.into());
        }
        copy
    };
    Ok(Prepared {
        path: target.to_string_lossy().into_owned(),
        frame,
        version: Arc::new(version),
    })
}

/// The drop importer is already on a background worker.
pub(super) fn import(
    file: &Path,
    kind: Kind,
    dir: &Path,
    stopped: &dyn Fn() -> bool,
) -> Result<Prepared, String> {
    if stopped() {
        return Err(crate::t("Импорт отменён.").into());
    }
    read(file, kind, Some(dir), Version::read(file)?, stopped)
}

enum Action {
    Watch,
    Add(BannerPlacement),
    SelectStock(u64),
}
struct Task {
    key: Key,
    action: Action,
    stop: Arc<AtomicBool>,
}
impl Drop for Task {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}
struct Request {
    id: u64,
    key: Key,
    destination: Option<PathBuf>,
    previous: Option<Arc<Version>>,
    stop: Arc<AtomicBool>,
    ctx: egui::Context,
}
enum ResultMsg {
    Changed(u64),
    Done(u64, Result<Option<Prepared>, String>),
}
struct Workers {
    send: Sender<Request>,
    results: Receiver<ResultMsg>,
}
struct Writing<'a>(&'a AtomicUsize);
impl Drop for Writing<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}
impl Workers {
    fn new(active: Arc<AtomicUsize>) -> Self {
        let (send, jobs) = bounded::<Request>(32);
        let (tx, results) = bounded(4);
        for _ in 0..2 {
            let jobs = jobs.clone();
            let tx = tx.clone();
            let active = active.clone();
            let _ = std::thread::Builder::new()
                .name("fc-asset".into())
                .spawn(move || {
                    for request in jobs {
                        // Keep cache cleanup and exit away from a cancelled import
                        // until its private staging file has been closed.
                        let writing = request.destination.as_ref().map(|_| {
                            active.fetch_add(1, Ordering::SeqCst);
                            Writing(&active)
                        });
                        let stopped = || request.stop.load(Ordering::SeqCst);
                        if stopped() {
                            continue;
                        }
                        let file = Path::new(&request.key.1);
                        let result = Version::read(file).and_then(|before| {
                            if let Some(old) = &request.previous {
                                if **old == before {
                                    return Ok(None);
                                }
                                let _ = tx.send(ResultMsg::Changed(request.id));
                                request.ctx.request_repaint();
                            }
                            if stopped() {
                                return Err(crate::t("Импорт отменён.").to_owned());
                            }
                            read(
                                file,
                                request.key.0,
                                request.destination.as_deref(),
                                before,
                                &stopped,
                            )
                            .map(Some)
                        });
                        drop(writing);
                        if stopped() {
                            continue;
                        }
                        if tx.send(ResultMsg::Done(request.id, result)).is_err() {
                            break;
                        }
                        request.ctx.request_repaint();
                    }
                });
        }
        Self { send, results }
    }
}

#[derive(Clone)]
pub(super) struct Cached {
    pub token: u64,
    pub frame: Frame,
    version: Arc<Version>,
}
struct Slot {
    value: Option<Cached>,
    next: Instant,
    seen: Instant,
}
#[derive(Default)]
pub(super) struct Previews {
    serial: u64,
    dropping: bool,
    writing: Arc<AtomicUsize>,
    failed_frame: Option<u64>,
    workers: Option<Workers>,
    jobs: HashMap<u64, Task>,
    slots: HashMap<Key, Slot>,
}

impl Previews {
    pub(super) fn reset(&mut self) {
        self.jobs.clear();
        self.slots.clear();
        self.failed_frame = None;
    }
    pub(super) fn leave(&mut self) {
        self.jobs.retain(|_, t| !matches!(t.action, Action::Watch));
        self.slots.clear();
    }
    pub(super) fn cancel_additions(&mut self) {
        self.jobs.retain(|_, t| matches!(t.action, Action::Watch));
    }
    pub(super) fn cancel_stock(&mut self) {
        self.jobs.retain(|_, task| task.key.0 != Kind::Stock);
        self.slots.retain(|key, _| key.0 != Kind::Stock);
    }
    pub(super) fn adding(&self) -> bool {
        self.jobs
            .values()
            .any(|t| !matches!(t.action, Action::Watch))
    }
    pub(super) fn writing(&self) -> bool {
        self.writing.load(Ordering::SeqCst) != 0
    }
    pub(super) fn selecting_stock(&self) -> bool {
        self.jobs
            .values()
            .any(|t| matches!(t.action, Action::SelectStock(_)))
    }
    fn start(
        &mut self,
        ctx: &egui::Context,
        key: Key,
        destination: Option<PathBuf>,
        action: Action,
    ) -> bool {
        self.serial = self.serial.wrapping_add(1);
        let id = self.serial;
        let stop = Arc::new(AtomicBool::new(false));
        let previous = if matches!(action, Action::Watch) {
            self.slots
                .get(&key)
                .and_then(|s| s.value.as_ref())
                .map(|c| c.version.clone())
        } else {
            None
        };
        let request = Request {
            id,
            key: key.clone(),
            destination,
            previous,
            stop: stop.clone(),
            ctx: ctx.clone(),
        };
        let workers = self
            .workers
            .get_or_insert_with(|| Workers::new(self.writing.clone()));
        if workers.send.try_send(request).is_err() {
            return false;
        }
        self.jobs.insert(id, Task { key, action, stop });
        true
    }
    fn watch(&mut self, ctx: &egui::Context, key: Key) -> Option<Cached> {
        let now = Instant::now();
        let slot = self.slots.get_mut(&key);
        if let Some(s) = slot {
            s.seen = now;
            if now < s.next {
                ctx.request_repaint_after(s.next - now);
                return s.value.clone();
            }
        }
        if !self.jobs.values().any(|t| t.key == key)
            && !self.start(ctx, key.clone(), None, Action::Watch)
        {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        self.slots.get(&key).and_then(|s| s.value.clone())
    }
    pub(super) fn banner(&mut self, ctx: &egui::Context, path: &str) -> Option<Cached> {
        self.watch(ctx, (Kind::Banner, path.to_owned()))
    }
    pub(super) fn duration(&self, path: &str) -> Option<f64> {
        self.slots
            .get(&(Kind::Stock, path.into()))?
            .value
            .as_ref()?
            .frame
            .duration
    }
    fn insert(&mut self, kind: Kind, asset: Prepared) {
        self.serial = self.serial.wrapping_add(1);
        let key = (kind, asset.path);
        self.jobs
            .retain(|_, t| t.key != key || !matches!(t.action, Action::Watch));
        let now = Instant::now();
        let cache = Cached {
            token: self.serial,
            frame: asset.frame,
            version: asset.version,
        };
        self.slots.insert(
            key,
            Slot {
                value: Some(cache),
                next: now + RECHECK,
                seen: now,
            },
        );
        self.slots
            .retain(|_, slot| slot.seen.elapsed() < Duration::from_secs(10));
    }
}

impl EditorUi {
    // Explorer drops have their own worker in App. Do not snapshot the old
    // edit while that worker is still preparing a track for this project.
    pub(crate) fn set_drop_pending(&mut self, pending: bool) {
        self.previews.dropping = pending;
    }

    pub(super) fn assets_pending(&self) -> bool {
        self.previews.dropping || self.previews.adding() || self.library.busy()
    }

    pub(super) fn request_banner(&mut self, source: PathBuf, copy: bool) {
        let settings = self.banner_settings();
        let target = copy.then(|| folder(&self.store, "баннеры"));
        let key = (Kind::Banner, source.to_string_lossy().into_owned());
        if !self
            .previews
            .start(&self.ctx, key, target, Action::Add(settings))
        {
            self.say(crate::t("Не удалось начать загрузку медиа. Повтори попытку."));
        }
    }

    pub(super) fn request_stock_file(&mut self, source: PathBuf, copy: bool) {
        self.stock_revision = self.stock_revision.wrapping_add(1);
        self.previews
            .jobs
            .retain(|_, t| !matches!(t.action, Action::SelectStock(_)));
        let key = (Kind::Stock, source.to_string_lossy().into_owned());
        let dir = copy.then(|| folder(&self.store, "стоки"));
        if !self.previews.start(
            &self.ctx,
            key,
            dir,
            Action::SelectStock(self.stock_revision),
        ) {
            self.say(crate::t("Не удалось начать загрузку фонового видео. Повтори попытку."));
        }
    }

    pub(super) fn asset_progress(&mut self, ui: &mut egui::Ui, p: &crate::w::Pal) {
        if !self.previews.adding() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            crate::w::label(ui, p, crate::t("Добавляю медиа…"), crate::w::T_HINT, true);
            if crate::w::button(ui, p, "Отменить добавление", crate::w::Kind::Soft).clicked()
            {
                self.previews.cancel_additions();
                self.say(crate::t("Добавление медиа отменено."));
            }
        });
    }

    pub(super) fn clear_stock_frame(&mut self) {
        self.stock_play.reset();
        self.stock_img = None;
        self.stock_tex = None;
        self.blur_preview.invalidate();
        self.studio.preview.invalidate();
    }

    pub(super) fn set_stock_frame(&mut self, media: Prepared) {
        self.clear_stock_frame();
        let (w, h) = media.frame.pixels.dimensions();
        self.e.stock_size = (w, h);
        let size = [w as usize, h as usize];
        let rgb: Vec<u8> = media
            .frame
            .pixels
            .as_raw()
            .chunks_exact(4)
            .flat_map(|p| [p[0], p[1], p[2]])
            .collect();
        self.stock_tex = Some(self.ctx.load_texture(
            "stock",
            egui::ColorImage::from_rgb(size, &rgb),
            egui::TextureOptions::LINEAR,
        ));
        self.stock_img = Some((size[0], size[1], rgb));
        self.previews.insert(Kind::Stock, media);
    }

    fn invalidate_asset(&mut self, key: &Key) {
        self.previews.slots.remove(key);
        if key.0 == Kind::Stock {
            if self.e.stock.as_ref() == Some(&key.1) {
                self.clear_stock_frame();
            }
        } else {
            self.banner_previews
                .retain(|_, preview| preview.path != key.1);
            self.blur_preview.invalidate();
            self.studio.preview.invalidate();
        }
    }

    fn update_banner_sound(&mut self, path: &str, sound: bool) {
        let changed = |b: &Banner| b.video && b.path == path && b.sound != sound;
        if !self.e.banners.iter().any(changed) {
            return;
        }
        // A metadata refresh must not create an undo step or dirty a fresh draft.
        let clean = self.draft_baseline == super::draft_stamp(&self.e, &self.desc);
        let update = |edit: &mut crate::edit::Edit| {
            for banner in &mut edit.banners {
                if changed(banner) {
                    banner.sound = sound;
                }
            }
        };
        update(&mut self.e);
        update(&mut self.hist_base);
        for edit in self.undo.iter_mut().chain(&mut self.redo) {
            update(edit);
        }
        self.hist_stamp = super::stamp(&self.hist_base);
        if clean {
            self.draft_baseline = super::draft_stamp(&self.e, &self.desc);
        }
    }

    fn finish_preview(&mut self, task: Task, result: Result<Option<Prepared>, String>) {
        let key = &task.key;
        if let Action::SelectStock(revision) = &task.action
            && *revision != self.stock_revision
        {
            return;
        }
        let media = match result {
            Ok(Some(media)) => media,
            Ok(None) => {
                if let Some(slot) = self.previews.slots.get_mut(key) {
                    slot.next = Instant::now() + RECHECK;
                }
                return;
            }
            Err(error) => {
                if matches!(task.action, Action::Watch) {
                    self.invalidate_asset(key);
                    let now = Instant::now();
                    self.previews.slots.insert(
                        key.clone(),
                        Slot {
                            next: now + RETRY,
                            seen: now,
                            value: None,
                        },
                    );
                } else {
                    self.previews.failed_frame = Some(self.ctx.cumulative_frame_nr());
                    self.say(crate::tf!("Медиа не добавлено. {error}"));
                }
                return;
            }
        };
        match &task.action {
            Action::SelectStock(_) => {
                self.previews.cancel_stock();
                self.e.stock = Some(media.path.clone());
                self.set_stock_frame(media);
                self.refresh_assets();
                self.say(crate::t("Файл добавлен в фоновые видео."));
            }
            Action::Add(settings) => {
                if media.path != key.1 {
                    self.refresh_assets();
                }
                if let Some(i) = self.banner_files.iter().position(|name| {
                    Path::new(&media.path).file_name() == Some(std::ffi::OsStr::new(name))
                }) {
                    self.banner_pick = i;
                }
                self.place_banner(
                    media.path.clone(),
                    media.frame.aspect,
                    media.frame.duration,
                    media.frame.sound,
                    settings,
                );
                self.previews.insert(Kind::Banner, media);
                self.say(crate::t("Медиа добавлено в клип."));
            }
            Action::Watch if key.0 == Kind::Stock => {
                if self.e.stock.as_ref() == Some(&key.1) {
                    self.set_stock_frame(media);
                }
            }
            Action::Watch => {
                self.update_banner_sound(&media.path, media.frame.sound);
                self.previews.insert(Kind::Banner, media);
            }
        }
    }

    pub(super) fn collect_asset_results(&mut self) {
        // GIF/WebP/sticker imports use the library's own worker. Their result
        // belongs to the same snapshot as locally decoded overlays.
        if let Some(result) = self.library.poll() {
            let settings = self
                .bn_library
                .take()
                .unwrap_or_else(|| self.banner_settings());
            match result {
                Ok(media) => {
                    self.place_banner(
                        media.path.to_string_lossy().into_owned(),
                        media.aspect,
                        media.duration,
                        false,
                        &settings,
                    );
                    self.say(crate::tf!("«{}» добавлено в клип.", media.name));
                }
                Err(error) => {
                    self.previews.failed_frame = Some(self.ctx.cumulative_frame_nr());
                    if !self.library.open {
                        self.say(crate::tf!("Не удалось добавить медиа. {error}"));
                    }
                }
            }
        }
        if let Some(workers) = &self.previews.workers {
            let results = workers.results.clone();
            for msg in results.try_iter().take(36) {
                match msg {
                    ResultMsg::Changed(id) => {
                        if let Some(key) = self.previews.jobs.get(&id).map(|t| t.key.clone()) {
                            self.invalidate_asset(&key);
                        }
                    }
                    ResultMsg::Done(id, result) => {
                        if let Some(task) = self.previews.jobs.remove(&id) {
                            self.finish_preview(task, result);
                        }
                    }
                }
            }
            if !results.is_empty() {
                self.ctx.request_repaint();
            }
        }
    }

    pub(super) fn asset_snapshot_ready(&mut self) -> bool {
        self.collect_asset_results();
        if self.previews.failed_frame == Some(self.ctx.cumulative_frame_nr()) {
            return false;
        }
        if self.previews.dropping {
            self.say(crate::t("Дождись завершения импорта из Проводника."));
            return false;
        }
        if self.library.busy() {
            self.say(crate::t("Дождись завершения импорта из библиотеки медиа."));
            return false;
        }
        if self.previews.adding() {
            self.say(crate::t("Медиа ещё загружается. Дождись завершения или отмени добавление."));
            return false;
        }
        true
    }

    pub(super) fn poll_asset_previews(&mut self) {
        self.collect_asset_results();
        if let Some(path) = self.e.stock.clone()
            && (self.e.has_sdvg() || self.stock_img.is_none())
        {
            self.previews.watch(&self.ctx, (Kind::Stock, path));
        }
    }
}
