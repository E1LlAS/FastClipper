//! Автоклипы из эфиров, разбор записей, YouTube и готовых клипов. Всё в фоновых потоках, окну шлются события.
use crate::extra;
use crate::ff;
use crate::live::{self, Pending};
use crate::score;
use crate::store::{self, Clip, Shared, Streamer};
use crate::twitch::{self, UserInfo};
use crossbeam_channel::Sender;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

mod checkpoint;
mod completed;
mod input_jobs;
mod recording_plan;
mod replay;
pub(crate) use recording_plan::RecordingPlan;
mod viewer_jobs;
pub(crate) use completed::{ClipReport, Destination, Outcome};
mod recording;
pub(crate) use recording::download_for_editor;
mod shortlist;
mod titles;
pub(crate) use checkpoint::Resume;
pub(crate) fn pending_recording(source:&RecordingSource)->Option<Resume>{checkpoint::find(source)}

#[derive(Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RecordingSource {
    Twitch(String),
    YouTube(String),
    FileOrUrl(String),
}

#[cfg(fc_creator)]
impl RecordingSource {
    pub(crate) fn check_import(&self) -> Result<(), &'static str> {
        match self {
            Self::YouTube(_) => Err(crate::youtube_live::import_disabled()),
            Self::FileOrUrl(url) if !std::path::Path::new(url).is_absolute() && url.contains("://") =>
                crate::extra::web_import::extractor(url).map(|_| ()),
            _ => Ok(()),
        }
    }
}

/// Outcomes with a known severity must not be reclassified by their wording.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Notice {
    Success(String),
    Warning(String),
    Error(String),
}

pub(crate) struct RenderedClip {
    pub clip: Clip,
    pub has_recovery_record: bool,
    pub description_warning: Option<String>,
}

pub enum Event {
    Say(String),
    Notice(Notice),
    Log(String),
    Progress(crate::transfer::Progress),
    Busy(bool),
    ClipAdded,
    Clips,
    Status,
    RecordingMetadata(u64, f64, Vec<crate::cinema::Voice>),
    ClipJobFinished(ClipReport),
    Added(Result<UserInfo, String>),
    Stock(Result<PathBuf, String>,u64,Option<String>),
    Subs(Result<Vec<crate::subs::Word>, String>, Arc<AtomicBool>, bool),
    SubsStep(String, Arc<AtomicBool>),
    Edited { superseded: bool, source_id: String, stamp: String, result: Result<RenderedClip, String>, catalog_error: Option<std::io::Error> },
    ExportsDone { succeeded: usize, failed: usize },
    EditorOpened(Clip),
    OpenEditor(Clip),
    EditorPrepared {
        clip: Clip,
        scope: Arc<AtomicBool>,
        media: Result<Box<crate::editor_ui::PreparedMedia>,String>,
    },
    CinemaReady(Result<(Clip,Box<crate::cinema::Title>,crate::cinema::Number,String),String>),
    CinemaParts(Result<(Clip,Box<crate::cinema::Title>,crate::cinema::Number,String),String>),
    NeedRestore(Clip),
    Restored(Result<Clip, String>),
    ObsImportFailed(Box<crate::studio_link::ImportRetry>),
    ObsImported { id: String, message: String },
    ReplaySaved { id: String, message: String },
    /// Проверка обновлений: Some — вышла версия новее этой.
    Update(Result<Option<crate::update::Release>, String>),
    Updated(Result<(), String>),
}

#[derive(Clone, Default)]
pub struct LiveStatus {
    pub live: bool,
    pub viewers: u64,
    pub title: String,
    pub rec: bool,
    pub chat: Option<&'static str>,
}

#[derive(Clone)]
pub struct Engine {
    pub(crate) files:crate::maintenance::Gate,
    pub store: Shared,
    pub tx: Sender<Event>,
    pub(crate) twitch_account: Arc<twitch::oauth::Session>,
    pub stop: Arc<AtomicBool>,
    pub busy: Arc<AtomicUsize>,
    pub(crate) reviews: crate::review::Queue,
    titles: Arc<Mutex<titles::Queue>>,
    pub(crate) exports: crate::export_queue::Queue,
    shutdown:Arc<AtomicBool>,
    finishing:Arc<Mutex<Vec<std::thread::JoinHandle<()>>>>,
    // A capture owns a read guard from connection through handoff, even
    // between removing its recorder PID and spawning its final clip writer.
    live_sessions: Arc<std::sync::RwLock<()>>,
    pub watchers: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    pub status: Arc<Mutex<HashMap<String, LiveStatus>>>,
    pub(crate) replay: live::replay::Hub,
    /// разбудить опрос статусов раньше минуты (добавили стримера или выключили автоклипы)
    pub poke: Arc<AtomicBool>,
    /// Процессы записи эфира (кто пишется → номер процесса): при выходе их завершаем сразу, не дожидаясь,
    /// пока поток обработки эфира сам дойдёт до остановки. Иначе запись могла остаться работать без программы.
    pub recs: Arc<Mutex<HashMap<String, u32>>>,
}

fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

fn sleep_or_stop(flag: &AtomicBool, secs: f64) {
    let end = Instant::now() + Duration::from_secs_f64(secs);
    while Instant::now() < end && !flag.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Одну и ту же причину подряд пишем в журнал не чаще раза в пять минут: иначе при закрытом сервере
/// журнал засыпает одинаковыми строками.
#[derive(Default)]
struct Rare {
    key: String,
    at: Option<Instant>,
}

impl Rare {
    /// Some(true) — причина новая, Some(false) — та же, но пора напомнить, None — промолчать.
    fn due(&mut self, why: &str) -> Option<bool> {
        let key = same_key(why);
        if self.at.is_none() || self.key != key {
            self.key = key;
            self.at = Some(Instant::now());
            return Some(true);
        }
        if self.at.is_some_and(|a| a.elapsed() >= Duration::from_secs(300)) {
            self.at = Some(Instant::now());
            return Some(false);
        }
        None
    }

    fn clear(&mut self) {
        self.at = None;
    }
}

/// Audio-only picks are provisional until the extracted file contains the
/// predicted passage. This also catches source/stream timestamp and track
/// mismatches. Chat-confirmed visual moments do not require sound.
fn verify_vod_audio(
    check: Option<score::VodAudioCheck>, file: &str, relative_event: u64,
    duration: u64, stop: &AtomicBool,
) -> Result<(), String> {
    let Some(check) = check else { return Ok(()); };
    let from = relative_event.saturating_sub(4);
    let to = relative_event.saturating_add(5).min(duration);
    if to <= from { return Err(crate::t("звуковой момент не вошёл в границы клипа").into()); }
    let levels = ff::vod_levels(file, from as f64, (to - from) as f64, Some(stop), |_| {});
    if stop.load(Ordering::Relaxed) { return Err("остановлено".into()); }
    if levels.is_empty() { return Err(crate::t("не удалось проверить звук вырезанного момента").into()); }
    if !check.matches(&levels) { return Err(crate::t("в вырезанном фрагменте звуковой момент не подтвердился").into()); }
    Ok(())
}

/// Причина без цифр: адреса и счётчики в тексте ошибки меняются от попытки к попытке, а причина та же.
fn same_key(why: &str) -> String {
    why.chars().filter(|c| !c.is_ascii_digit()).collect()
}

/// Если ошибка скачивания сетевая (до сервера не достучались), возвращает её коротко, иначе None.
fn net_fail(err: &str) -> Option<String> {
    let low = err.to_lowercase();
    let net = ["нет связи", "не отвечает", "не соедин", "can't reach", "isn't responding", "timeout", "timed out", "time out", "connect", "resolve", "dns", "network", "io:"];
    if !net.iter().any(|w| low.contains(w)) {
        return None;
    }
    // у «нет связи с сервером X: …» дальше идут подробности и совет, для итоговой строки хватит начала
    let short = if err.starts_with("нет связи") { err.split(": ").next().unwrap_or(err) } else { err };
    Some(short.chars().take(90).collect())
}

/// Сетевые сбои одного рода: адрес сервера у клипов бывает разный, а причина одна.
fn net_key(short: &str) -> String {
    if short.starts_with("нет связи") || short.starts_with("Can't reach ") || short.starts_with("No connection") { "нет связи".into() } else { same_key(short) }
}

/// Последняя содержательная строка из ошибок ffmpeg: без служебной метки в начале и без ссылок с ключами доступа.
fn ff_reason(lines: &[String]) -> Option<String> {
    let good: Vec<&str> = lines
        .iter()
        .filter(|l| !l.contains("token=") && !l.contains("sig=") && !l.contains("http://") && !l.contains("https://"))
        .map(|l| l.strip_prefix('[').and_then(|r| r.split_once("] ")).map(|x| x.1).unwrap_or(l.as_str()))
        .collect();
    // «Error opening input…» лишь повторяет строку выше, настоящая причина перед ней
    let pick = good.iter().rev().find(|l| !l.starts_with("Error opening input")).or(good.last())?;
    // самый частый случай говорим по-человечески: до сервера видео не достучались
    if let Some(host) = pick.strip_prefix("Connection to ").filter(|l| l.contains("failed")).and_then(|l| l.split("://").nth(1)) {
        let host = host.split([':', '/', ' ', '?']).next().unwrap_or("");
        return Some(crate::tf!("нет соединения с сервером {host}"));
    }
    Some(pick.chars().take(160).collect())
}

pub fn stamp(start: u64) -> String {
    format!("{}ч{:02}м{:02}с", start / 3600, start % 3600 / 60, start % 60)
}

impl Engine {
    pub fn new(store: Shared, tx: Sender<Event>) -> Self {
        let me = Self {
            store,
            tx,
            twitch_account: Default::default(),
            stop: Arc::new(AtomicBool::new(false)),
            reviews: Default::default(),
            titles: Default::default(),
            exports: Default::default(),
            files: Default::default(),
            busy: Arc::new(AtomicUsize::new(0)), shutdown:Default::default(),finishing:Default::default(),live_sessions:Default::default(),
            watchers: Default::default(),
            status: Default::default(),
            replay: Default::default(),
            poke: Arc::new(AtomicBool::new(false)),
            recs: Default::default(),
        };
        // чтобы по журналу было видно, каким путём программа ходит в сеть
        if ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"].iter().any(|n| std::env::var_os(n).is_some_and(|s| !s.is_empty())) {
            me.log(crate::t("Сеть через системный прокси"));
        }
        me
    }

    pub fn emit(&self, e: Event) {
        let _ = self.tx.send(e);
    }

    pub fn log(&self, text: impl AsRef<str>) {
        self.emit(Event::Log(format!("{}  {}", chrono::Local::now().format("%H:%M:%S"), crate::diagnostics::redact(text.as_ref()))));
    }

    /// A failed save needs a visible decision even when there is no UI pass.
    fn report_worker_issue(&self, text: &str) {
        if crate::performance::in_tray() && !self.shutdown.load(Ordering::Acquire) {
            self.emit(Event::Notice(Notice::Error(crate::diagnostics::redact(text))));
        }
    }

    fn log_worker_issue(&self, text: String) {
        self.report_worker_issue(&text);
        self.log(text);
    }

    pub fn progress(&self, text: impl Into<String>, v: f64) {
        self.emit(Event::Progress(crate::transfer::Progress::stage(text, v)));
    }

    pub(crate) fn downloading(&self, label: &str, data: crate::transfer::Download, start: f64, span: f64) {
        self.emit(Event::Progress(crate::transfer::Progress::downloading(label, data, start, span)));
    }

    pub fn cfg(&self) -> store::Config {
        self.store.lock().unwrap().cfg.clone()
    }

    fn auto_clips_enabled(&self, login:&str) -> bool {
        self.store.lock().unwrap().cfg.streamers.iter().any(|s|s.login==login && s.watch)
    }

    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst) > 0
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Запускает задачу в фоне. Пока идёт хоть одна задача, в окне видна кнопка «Стоп».
    pub fn start(&self, job: impl FnOnce(Engine) + Send + 'static) {
        let Some(files)=self.files.processing() else {
            self.emit(Event::Notice(Notice::Warning(crate::t("Хранилище занято. Запусти задачу после окончания операции.").into())));
            return;
        };
        self.launch(files,job);
    }
    pub(crate) fn edit_model(&self,job:impl FnOnce(Engine)+Send+'static)->bool {
        let Some(files)=self.files.exclusive() else {
            self.emit(Event::Notice(Notice::Warning(crate::t("Модель сейчас используется. Повтори после завершения обработки или записи.").into())));
            return false;
        };
        self.launch(files,job);
        true
    }
    fn launch(&self,files:crate::maintenance::Guard,job:impl FnOnce(Engine)+Send+'static) {
        if self.busy.fetch_add(1, Ordering::SeqCst) == 0 {
            self.stop.store(false, Ordering::SeqCst);
        }
        self.emit(Event::Busy(true));
        let e = self.clone();
        std::thread::spawn(move || {
            let _files = files;
            let e2 = e.clone();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || job(e2)));
            if r.is_err() {
                let problem = crate::t("Работа прервалась из-за внутренней ошибки. Проверь журнал и повтори попытку.");
                e.log(problem);
                e.emit(Event::Notice(Notice::Error(problem.into())));
            }
            if e.busy.fetch_sub(1, Ordering::SeqCst) == 1 {
                if e.stopped() {
                    e.progress(crate::t("Остановлено"), 0.0);
                }
                e.emit(Event::Busy(false));
            }
        });
    }

    /// Останавливает разбор записей, YouTube и сбор клипов. Автоклипы не затрагивает.
    pub fn cancel(&self) {
        if self.is_busy() {
            self.stop.store(true, Ordering::SeqCst);
            self.log(crate::t("Останавливаю текущую задачу…"));
        }
    }

    /// Only call at producers that just published a new, application-created result.
    fn add_owned_clip(&self, mut clip: Clip) -> Result<Clip, String> {
        let media = clip.files.iter().chain(std::iter::once(&clip.src))
            .filter(|file| !file.is_empty()).map(PathBuf::from).collect::<std::collections::BTreeSet<_>>();
        let descriptions = clip.files.iter().map(|name| Path::new(name).with_extension("txt")).collect::<std::collections::BTreeSet<_>>();
        for path in media { let _ = clip.claim_created_file(&path); }
        for path in descriptions {
            match store::write_description(&path, &clip.desc) {
                Ok(()) => {let _ = clip.claim_created_file(&path);}
                Err(e) => self.log(crate::tf!("Описание осталось в библиотеке. Файл TXT не записан. {}",store::disk_hint(&e))),
            }
        }
        self.add_clip(clip)
    }

    pub(crate) fn review_new(&self, c:&Clip) {
        if !self.shutdown.load(Ordering::Acquire) && c.neural_review.is_none() && crate::review::eligible(c) {
            self.reviews.submit(&self.store,vec![c.id.clone()]);
        }
    }

    /// Only announce a clip after the on-disk library has accepted it.
    /// A receipt covers application-created files, never a user's import.
    pub fn add_clip(&self, mut c: Clip) -> Result<Clip, String> {
        let recoverable=c.generated() && c.intact_outputs() && c.remember_publication().is_ok();
        let file=c.files.first().cloned().unwrap_or_else(||c.src.clone());
        let published=store::publish_render(&self.store,c).map_err(|e| {
            let remedy=if recoverable {crate::t("При следующем запуске попробую добавить его снова.")}
                else {crate::t("Добавь файл вручную, когда папка станет доступна.")};
            crate::tf!("Клип не добавлен в библиотеку. {} {remedy} Видео сохранено в «{file}».",store::disk_hint(&e))
        })?;
        self.notify_clip_added(published.clone());
        Ok(published)
    }

    /// Call once after the catalogue has accepted a new clip.
    pub(crate) fn notify_clip_added(&self, c: Clip) {
        self.emit(Event::ClipAdded);
        crate::logo::milestones::clip(&c);
        self.review_new(&c);
        // название по речи: для клипов, которые режет сама программа; у клипов зрителей название дали люди.
        // Модель не качаем ради этого: если её ещё нет, остаётся прежнее название
        if crate::store::neural() && self.cfg().speech_title && !matches!(c.source.as_str(), "Клип зрителей" | "Подборка" | "Поиск по тексту") && !c.edited() && !c.is_slice() && crate::subs::available_model().is_some() {
            self.title_queue(c);
        }
    }

    /// Куда класть клип: общая папка / категория (Клипы, Записи, YouTube, Фильмы) / кто / файл.
    fn out_base(&self, cat: &str, login: &str, tag: &str) -> PathBuf {
        Self::output_base(&self.cfg(), cat, login, tag)
    }

    pub(crate) fn output_base(cfg: &store::Config, cat: &str, login: &str, tag: &str) -> PathBuf {
        let folder = Path::new(&cfg.out_dir).join(store::layout::category(cat, login)).join(store::safe_name(login));
        let _ = std::fs::create_dir_all(&folder);
        folder.join(format!("{}_{}_{:016x}", store::safe_name(crate::kick::slug(login)), tag, rand::random::<u64>()))
    }

    /// Сохраняет клип в выбранном формате и исходник для редактора. Возвращает файлы, исходник и длину его видеодорожки.
    pub fn save_clip(&self, src: &str, base: &Path, start: Option<f64>, dur: Option<f64>) -> Result<(Vec<String>, String, f64), String> {
        Self::save_clip_with_config(&self.cfg(), src, base, (start, dur), Some(&self.stop))
    }

    pub(crate) fn save_clip_with_config(cfg: &store::Config, src: &str, base: &Path, trim: (Option<f64>, Option<f64>), stop: Option<&AtomicBool>) -> Result<(Vec<String>, String, f64), String> {
        let fmt = if cfg.format == "vertical" { "both" } else { cfg.format.as_str() };
        let (files, seconds) = ff::make_clip(src, base, fmt, trim, &cfg.vertical_mode, stop)?;
        let horiz = format!("{}.mp4", base.to_string_lossy());
        if cfg.format == "vertical" {
            let keep = base.parent().unwrap_or(Path::new(".")).join("исходники");
            let _ = std::fs::create_dir_all(&keep);
            let moved = keep.join(base.file_name().map(|n| format!("{}.mp4", n.to_string_lossy())).unwrap_or_default());
            let source = if std::fs::hard_link(&horiz, &moved).is_ok() {
                let _ = std::fs::remove_file(&horiz);
                moved.to_string_lossy().into_owned()
            } else { horiz.clone() };
            return Ok((files.into_iter().filter(|f| *f != horiz).collect(), source, seconds));
        }
        Ok((files, horiz, seconds))
    }

    // ----- эфир -----

    pub fn sync_watchers(&self) {
        self.poke.store(true, Ordering::SeqCst);
        let cfg = self.cfg();
        let viewing = self.replay.selected();
        let active = cfg.streamers.iter().filter(|s| {
            (s.watch || viewing.as_ref()==Some(&s.login)) && crate::youtube_live::can_watch(&s.login)
        });
        let wanted: HashSet<String> = active.clone().map(|s| s.login.clone()).collect();
        let mut w = self.watchers.lock().unwrap();
        w.retain(|login, flag| {
            if wanted.contains(login) {
                true
            } else {
                flag.store(true, Ordering::SeqCst);
                false
            }
        });
        for s in active {
            if !w.contains_key(&s.login) {
                let flag = Arc::new(AtomicBool::new(false));
                w.insert(s.login.clone(), flag.clone());
                let e = self.clone();
                let s = s.clone();
                std::thread::spawn(move || watcher(e, s, flag));
            }
        }
    }

    /// Раз в минуту узнаёт, кто в эфире, на каналах с выключенными автоклипами: точка и зрители в списке видны всегда.
    pub fn status_poller(&self) {
        let e = self.clone();
        std::thread::spawn(move || loop {
            let idle: Vec<String> = e.cfg().streamers.iter()
                .filter(|s| !s.watch && crate::youtube_live::can_watch(&s.login))
                .map(|s| s.login.clone()).collect();
            for login in idle {
                if e.watchers.lock().unwrap().contains_key(&login) { continue; }
                if let Ok(Some(u)) = twitch::user_info(&login)
                    && !e.watchers.lock().unwrap().contains_key(&login) {
                    e.set_status(&login, |st| {
                        st.live = u.live;
                        st.viewers = u.viewers;
                        st.title = u.title.clone();
                        st.rec = false;
                    });
                }
            }
            for _ in 0..60 {
                std::thread::sleep(Duration::from_secs(1));
                if e.poke.swap(false, Ordering::SeqCst) {
                    break;
                }
            }
        });
    }

    pub(crate) fn resume_after_cleanup(&mut self) {
        // Old sessions keep their own cancelled tokens.
        self.shutdown = Default::default();
        self.titles = Default::default();
        self.stop.store(false,Ordering::Release);
        self.status.lock().unwrap().retain(|_,s| !s.rec);
        self.sync_watchers();
    }

    pub(crate) fn live_work(&self) -> bool {
        self.live_sessions.try_write().is_err() || self.live_writes()
    }

    fn live_writes(&self) -> bool {
        !self.recs.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
            || self.finishing.lock().unwrap_or_else(|e| e.into_inner())
                .iter().any(|job| !job.is_finished())
    }

    /// Prevent a new capture racing the last idle check. Never wait for a
    /// recorder on the window thread and never cancel it to get this lock.
    pub(crate) fn close_if_live_idle(&self, close: impl FnOnce() -> bool) -> Option<bool> {
        let _idle = self.live_sessions.try_write().ok()?;
        if self.live_writes() { return None; }
        let sealed = close();
        if sealed { self.shutdown.store(true, Ordering::Release); }
        Some(sealed)
    }

    pub fn stop_all(&self) {
        self.shutdown.store(true,Ordering::Release);
        self.replay.select(None);
        self.reviews.cancel();
        self.stop.store(true, Ordering::SeqCst);
        for (_, f) in self.watchers.lock().unwrap().drain() {
            f.store(true, Ordering::SeqCst);
        }
        // запись эфира останавливаем сами и вместе с потомками
        let pids: Vec<u32> = self.recs.lock().unwrap().drain().map(|(_, pid)| pid).collect();
        for pid in pids {
            let mut c = std::process::Command::new("taskkill");
            ff::hide(&mut c);
            let _ = c.args(["/PID", &pid.to_string(), "/T", "/F"]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        }
        let jobs=std::mem::take(&mut *self.finishing.lock().unwrap());
        for job in jobs {let _=job.join();}
    }

    pub fn set_status(&self, login: &str, f: impl FnOnce(&mut LiveStatus)) {
        f(self.status.lock().unwrap().entry(login.into()).or_default());
        self.emit(Event::Status);
    }


}

// ---------- автоклипы одного канала ----------

pub fn slice_count(duration: f64, seconds: u32) -> usize {
    // У контейнера бывает хвост короче одного вертикального кадра без отдельного кадра видео.
    // Оставляем его в последней части, чтобы не создавать пустой файл.
    if duration <= 0.0 { return 0; }
    ((duration - 1.0 / 30.0) / f64::from(seconds.max(1))).ceil().max(1.0) as usize
}

fn slice_range(duration: f64, seconds: u32, index: usize) -> (f64, f64) {
    let seconds = f64::from(seconds);
    let start = index as f64 * seconds;
    let remaining = duration - start;
    (start, if remaining <= seconds + 1.0 / 30.0 { remaining } else { seconds })
}

#[cfg(test)]
mod slice_tests {
    use super::*;

    #[test]
    fn contiguous_parts_keep_only_the_video_remainder() {
        assert_eq!(slice_count(600.0, 60), 10);
        assert_eq!(slice_count(60.00306, 20), 3);
        assert_eq!(slice_range(60.00306, 20, 2), (40.0, 60.00306 - 40.0));
        assert_eq!(slice_count(60.05, 20), 4);
        assert_eq!(slice_count(0.01, 20), 1);
        assert_eq!(slice_range(600.0, 60, 9), (540.0, 60.0));
        assert_eq!(slice_count(600.5, 60), 11);
        assert_eq!(slice_range(600.5, 60, 10), (600.0, 0.5));
        assert_eq!(slice_count(0.5, 60), 1);
        assert_eq!(slice_range(0.5, 60, 0), (0.0, 0.5));
    }
}

const SEG: f64 = 4.0;
const KEEP: f64 = 240.0;

fn add_viewer_time(clip:&mut Clip, info:&twitch::TopClip, seconds: f64) {
    // Some Twitch clip cards expose only integer seconds. Use the actual
    // video track already measured at save time, including its final frames.
    clip.duration = seconds;
    if let Some(id) = info.recording_id.as_deref() { attach_recording(clip, id); }
    if let Some(offset)=info.offset {
        clip.rest.insert("source_offset".into(),offset.into());
    } else if let Some(time)=twitch::timestamp(&info.created)
        .and_then(|s|chrono::DateTime::from_timestamp(s as i64,0)) {
        clip.rest.insert("clip_clock".into(),time.with_timezone(&chrono::Local).format("%H:%M:%S").to_string().into());
    }
}
fn attach_recording(clip: &mut Clip, id: &str) {
    if !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit()) {
        clip.rest.insert("recording_id".into(), id.into());
        clip.rest.insert("recording_url".into(), twitch::vod_page(id).into());
    }
}
#[test]
fn viewer_time_retains_the_last_fractional_second_of_chat() {
    let source = twitch::TopClip {
        recording_id: Some("12345".into()),
        offset: Some(9484),
        duration: 7.,
        ..Default::default()
    };
    let mut clip = Clip::default();
    add_viewer_time(&mut clip, &source, 7.4);
    assert_eq!(clip.duration, 7.4);
    assert_eq!(clip.rest["source_offset"], 9484);
    assert_eq!(clip.rest["recording_id"], "12345");
}

#[test]
#[ignore = "Compare a supplied public Twitch clip with the matching recording in the chat archive"]
fn public_viewer_chat_from_clip_metadata() {
    use crate::chat_lines::load;
    let known: Clip = serde_json::from_str(&std::env::var("FC_CHAT_TEST_CLIP").unwrap()).unwrap();
    let (meta, login) = twitch::clip_info(&known.slug).unwrap().expect("public clip");
    assert_eq!(login, known.login);
    assert_eq!(meta.slug, known.slug);
    let mut downloaded = Clip {
        source: "Клип зрителей".into(),
        slug: meta.slug.clone(),
        url: meta.url.clone(),
        login,
        ..Default::default()
    };
    // Use a silent test video matching the reference interval. No public media
    // is downloaded. Exercise the exact save and measurement path of the app.
    assert!(known.duration > 0. && known.duration <= 60.);
    let temp = crate::live::SessionDir::new("clip-clock").unwrap();
    let input = temp.0.join("source.mp4");
    let video = ff::run(&[
        "-f", "lavfi", "-i", "color=black:s=320x180:r=30",
        "-t", &known.duration.to_string(), "-c:v", "libx264", "-bf", "0",
        "-preset", "ultrafast", "-an", &input.to_string_lossy(),
    ]);
    assert!(ff::ok(&video), "{}", ff::err_text(&video));
    let cfg = store::Config {format: "horizontal".into(), ..Default::default()};
    let (files, src, seconds) = Engine::save_clip_with_config(
        &cfg, &input.to_string_lossy(), &temp.0.join("output"), (None, None), None,
    ).unwrap();
    downloaded.files = files;
    downloaded.src = src;
    add_viewer_time(&mut downloaded, &meta, seconds);
    println!("card {} s, video {seconds} s, reference {} s", meta.duration, known.duration);
    assert_eq!(downloaded.rest["recording_id"], known.rest["recording_id"]);
    assert_eq!(downloaded.rest["source_offset"], known.rest["source_offset"]);
    assert!((downloaded.duration - known.duration).abs() < 0.001);
    let recording = Clip { source: "Запись".into(), slug: String::new(), ..known };
    let stop = std::sync::atomic::AtomicBool::new(false);
    let a = load::fetch(&downloaded, 0., downloaded.duration, &stop).unwrap();
    let b = load::fetch(&recording, 0., recording.duration, &stop).unwrap();
    assert!(!a.is_empty() && a == b, "different transcripts, {} vs {} rows", a.len(), b.len());
    println!("{} identical messages from independent clip and recording metadata", a.len());
}

/// Столько секунд ждём новый кусок видео, прежде чем считать, что эфир не идёт.
const STALL: f64 = 40.0;
/// Сессия короче этого не считается удачной: паузы между попытками после неё не сбрасываются.
const SETTLED: f64 = 60.0;

/// Чем закончилась обработка эфира.
enum End {
    /// автоклипы выключили или программа закрывается
    Stopped,
    /// стример закончил эфир
    Offline,
    /// видео не пришло или оборвалось: причина и сколько секунд оно шло
    Dead(String, f64),
}

#[test]
fn tray_exit_waits_for_capture_handoff_and_respects_a_cancelled_close() {
    let store = Arc::new(Mutex::new(crate::store::Store {cfg:Default::default(),clips:vec![]}));
    let engine = Engine::new(store,crossbeam_channel::unbounded().0);
    let hold = engine.live_sessions.read().unwrap();
    assert!(engine.live_work());
    assert_eq!(engine.close_if_live_idle(|| panic!("still recording")), None);
    let (release, wait) = std::sync::mpsc::channel::<()>();
    engine.finishing.lock().unwrap().push(std::thread::spawn(move || { let _ = wait.recv(); }));
    drop(hold);
    assert!(engine.live_work());
    assert_eq!(engine.close_if_live_idle(|| panic!("still saving")), None);
    release.send(()).unwrap();
    engine.finishing.lock().unwrap().pop().unwrap().join().unwrap();
    assert!(!engine.live_work());
    assert_eq!(engine.close_if_live_idle(|| false), Some(false));
    assert!(!engine.shutdown.load(Ordering::Acquire));
    assert_eq!(engine.close_if_live_idle(|| true), Some(true));
    assert!(engine.shutdown.load(Ordering::Acquire));
}

#[test]
fn blocklist_startup_and_manual_view_leave_saved_settings_intact() {
    let mut cfg = store::Config::default();
    for login in ["ENZZAI", "whylollycry@kick", "yt:@EnZzAi"] {
        cfg.streamers.push(Streamer { login: login.into(), watch: true, ..Default::default() });
    }
    let store = Arc::new(Mutex::new(store::Store { cfg, clips: vec![] }));
    let e = Engine::new(store.clone(), crossbeam_channel::unbounded().0);
    let flag = Arc::new(AtomicBool::new(false));
    e.watchers.lock().unwrap().insert("ENZZAI".into(), flag.clone());
    e.sync_watchers();
    assert!(flag.load(Ordering::Acquire));
    assert!(e.watchers.lock().unwrap().is_empty());
    assert!(store.lock().unwrap().cfg.streamers.iter().all(|s| s.watch));
    store.lock().unwrap().cfg.streamers[0].watch = false;
    e.view_channel(Some("ENZZAI"));
    assert!(e.watchers.lock().unwrap().is_empty());
    assert!(e.replay.selected().is_none());
}

#[test]
fn failed_cleanup_rearms_engine_but_not_old_sessions() {
    let store = Arc::new(Mutex::new(crate::store::Store {cfg:Default::default(),clips:vec![]}));
    let mut engine=Engine::new(store,crossbeam_channel::unbounded().0);
    let flag=Arc::new(AtomicBool::new(false));
    engine.watchers.lock().unwrap().insert("test".into(),flag.clone());
    let old=engine.clone();
    engine.stop_all();
    engine.resume_after_cleanup();
    assert!(old.shutdown.load(Ordering::Acquire) && flag.load(Ordering::Acquire));
    assert!(!engine.shutdown.load(Ordering::Acquire) && !engine.stopped());
    assert!(!engine.watchers.lock().unwrap().contains_key("test"));
}

fn watcher(e: Engine, s: Streamer, flag: Arc<AtomicBool>) {
    let login = s.login.clone();
    // неудачные подключения к видео подряд: от них растёт пауза и реже пишется журнал
    let mut fails = 0u32;
    let mut rare = Rare::default();
    let mut ask = Rare::default();
    while !flag.load(Ordering::Relaxed) {
        let response=twitch::user_info(&login);
        if flag.load(Ordering::Acquire) { break; }
        match response {
            Ok(Some(info)) if info.live => {
                let Some(_session_files)=e.files.processing() else {
                    sleep_or_stop(&flag,2.);
                    continue;
                };
                ask.clear();
                e.set_status(&login, |st| {
                    st.live = true;
                    st.viewers = info.viewers;
                    st.title = info.title.clone();
                    st.rec = false;
                });
                if fails == 0 {
                    e.log(crate::tf!("{login}: в эфире, подключаюсь к видео"));
                }
                let end = session(&e, &info, &flag, fails > 0);
                // (причина, полный текст для первого раза)
                let bad: Option<(String, String)> = match end {
                    Ok(End::Stopped) | Ok(End::Offline) => None,
                    Ok(End::Dead(why, lived)) if lived >= SETTLED => {
                        e.log(crate::tf!("{login}: видео эфира оборвалось ({why}). Подключаюсь снова…"));
                        None
                    }
                    Ok(End::Dead(why, lived)) if lived > 0.0 => {
                        let text = crate::tf!("{login}: видео эфира обрывается через {lived:.0} с ({why}). Пробую снова…");
                        Some((why, text))
                    }
                    Ok(End::Dead(why, _)) => {
                        let text = crate::tf!("{login}: видео эфира не идёт ({why}). Похоже, сервер эфира не пускает провайдер или антивирус — попробуй VPN. Пробую снова…");
                        Some((why, text))
                    }
                    Err(err) => {
                        let text = crate::tf!("{login}: не получилось подключиться к эфиру ({err}). Пробую снова…");
                        Some((err, text))
                    }
                };
                let pause = match bad {
                    None => {
                        fails = 0;
                        rare.clear();
                        10.0
                    }
                    Some((why, text)) => {
                        fails += 1;
                        match rare.due(&why) {
                            Some(true) => e.log(text),
                            Some(false) => e.log(crate::tf!("{login}: видео эфира всё ещё не идёт ({why}), попыток: {fails}. Пробую дальше…")),
                            None => {}
                        }
                        // 10 с → 20 → 40 → 80 → 2 минуты: незачем стучаться в закрытый сервер каждые десять секунд
                        (10.0 * 2f64.powi(fails.min(5) as i32 - 1)).min(120.0)
                    }
                };
                sleep_or_stop(&flag, pause);
            }
            Ok(_) => {
                ask.clear();
                fails = 0;
                rare.clear();
                e.set_status(&login, |st| {
                    st.live = false;
                    st.viewers = 0;
                    st.rec = false;
                });
                sleep_or_stop(&flag, 45.0);
            }
            Err(err) if crate::channel_filter::is_error(&err) => {
                e.set_status(&login, |st| { st.live = false; st.rec = false; st.chat = None; });
                e.log(err);
                break;
            }
            Err(err) => {
                match ask.due(&err) {
                    Some(true) => e.log(crate::tf!("{login}: не получилось узнать, идёт ли эфир ({err}). Проверяю снова каждые 45 секунд")),
                    Some(false) => e.log(crate::tf!("{login}: всё ещё не получается узнать, идёт ли эфир ({err})")),
                    None => {}
                }
                sleep_or_stop(&flag, 45.0);
            }
        }
    }
    if !e.shutdown.load(Ordering::Acquire) && !e.watchers.lock().unwrap().contains_key(&login) {
        e.set_status(&login, |st| { st.rec = false; st.chat = None; });
    }
}

fn chat_label(enabled:bool, yt:bool, blocked:bool, online:bool)->Option<&'static str> {
    if !enabled || (yt && blocked) {None}
    else if blocked {Some(crate::t("чат отключён из-за прокси"))}
    else if online {Some(crate::t("чат подключён"))}
    else {Some(crate::t("чат не подключён"))}
}

#[test]
fn youtube_chat_status_distinguishes_a_quiet_connection_from_no_connection() {
    assert_eq!(chat_label(true,true,false,true),Some(crate::t("чат подключён")));
    assert_eq!(chat_label(true,true,false,false),Some(crate::t("чат не подключён")));
    assert_eq!(chat_label(false,true,false,false),None);
}

#[test]
fn proxy_blocks_only_unsupported_chats() {
    assert_eq!(chat_label(true,false,true,true),Some("чат отключён из-за прокси"));
    assert_eq!(chat_label(true,false,false,false),Some("чат не подключён"));
    assert_eq!(chat_label(true,false,false,true),Some("чат подключён"));
    assert_eq!(chat_label(true,true,true,false),None);
    assert_eq!(chat_label(false,false,true,false),None);
}

/// quiet: при повторном подключении ждём, пока видео пойдёт устойчиво.
fn session(e: &Engine, info: &UserInfo, flag: &Arc<AtomicBool>, quiet: bool) -> Result<End, String> {
    let _capture = e.live_sessions.read().unwrap_or_else(|err| err.into_inner());
    if e.shutdown.load(Ordering::Acquire) { return Ok(End::Stopped); }
    let result = capture_session(e, info, flag, quiet);
    if !flag.load(Ordering::Acquire) && let Some(message) = reconnect_notice(&info.login, &result) {
        // Queue the issue before dropping the live guard. A retry sleeps for
        // much longer than the drain grace period.
        e.report_worker_issue(&message);
    }
    result
}

fn reconnect_notice(login: &str, result: &Result<End, String>) -> Option<String> {
    match result {
        Err(why) | Ok(End::Dead(why, _)) => Some(crate::tf!("{login}: видео эфира оборвалось ({why}). Подключаюсь снова…")),
        Ok(End::Stopped | End::Offline) => None,
    }
}

#[test]
fn tray_connection_loss_is_not_a_completed_broadcast() {
    assert!(reconnect_notice("live", &Ok(End::Offline)).is_none());
    assert!(reconnect_notice("live", &Ok(End::Stopped)).is_none());
    assert!(reconnect_notice("live", &Ok(End::Dead("offline".into(), 18.))).is_some());
    assert!(reconnect_notice("live", &Err("network".into())).is_some());
}

type StatusReply=crossbeam_channel::Receiver<twitch::R<Option<UserInfo>>>;

// The recorder and the DVR must keep advancing even if channel metadata stalls.
fn refresh_stream(login: &str) -> StatusReply {
    let (tx, rx) = crossbeam_channel::bounded(1);
    let channel = login.to_owned();
    let _ = std::thread::Builder::new().name("live-metadata-refresh".into()).spawn(move || {
        let _ = tx.send(twitch::user_info(&channel));
    });
    rx
}

fn capture_session(e: &Engine, info: &UserInfo, flag: &Arc<AtomicBool>, quiet: bool) -> Result<End, String> {
    let cfg = e.cfg();
    let login = info.login.clone();
    let yt = crate::youtube_live::is(&login);
    let stream = if yt && !info.id.is_empty() { format!("yt:{}",info.id) } else { login.clone() };
    let (video,audio) = twitch::live_urls(&stream, cfg.quality)?;
    let video = video.ok_or(crate::t("нет видеопотока"))?;
    let broadcast_start = info.started_at.or_else(|| if yt { crate::youtube_live::stream_start(&stream).ok().flatten() } else {None});
    if flag.load(Ordering::Acquire) { return Ok(End::Stopped); }
    let dir = live::SessionDir::new(&login)?;
    let buf = &dir.0;
    let mut args = Vec::<String>::new();
    let mut input = |url:&str| args.extend(["-rw_timeout",ff::RW_TIMEOUT,"-user_agent",ff::UA,"-i",url].map(String::from));
    input(&video);
    let separate = yt && audio.is_some();
    if let Some(au)=audio.as_deref().filter(|_|separate) { input(au); }
    args.extend(["-map","0:v:0","-map",if separate { "1:a:0" } else { "0:a:0?" }].map(String::from));
    args.extend(segment_args(buf));
    record_stream(e,info,flag,quiet,RecordingInput{dir,stream:Some(stream),broadcast_start,args},refresh_stream)
}

struct RecordingInput {
    dir:Arc<live::SessionDir>,
    stream:Option<String>,
    broadcast_start:Option<u64>,
    args:Vec<String>,
}

fn record_stream(e:&Engine, info:&UserInfo, flag:&Arc<AtomicBool>, quiet:bool,
    input:RecordingInput, refresh:fn(&str)->StatusReply) -> Result<End,String> {
    let RecordingInput{dir,stream,broadcast_start,args}=input;
    let buf=&dir.0;
    let login=info.login.clone();
    let yt=crate::youtube_live::is(&login);
    let mut rec=ff::spawn_logged(&args).map_err(|x|crate::tf!("ffmpeg не запустился ({x})"))?;
    {
        let mut active=e.recs.lock().unwrap();
        if flag.load(Ordering::Acquire) || e.shutdown.load(Ordering::Acquire) {
            drop(active);
            let _=rec.kill();
            let _=rec.wait();
            return Ok(End::Stopped);
        }
        active.insert(login.clone(), rec.id());
    }
    let replay=e.replay.attach(info,broadcast_start,dir.clone());
    let errs: Arc<Mutex<VecDeque<String>>> = Default::default();
    if let Some(se) = rec.stderr.take() {
        let errs = errs.clone();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(se).split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line).trim().to_string();
                if !line.is_empty() && !line.contains("://") {
                    let mut g = errs.lock().unwrap();
                    if g.len() >= 8 { g.pop_front(); }
                    g.push_back(line);
                }
            }
        });
    }
    let chat: Arc<Mutex<replay::ChatFeed>> = Default::default();
    let mut emotes_requested=false;
    let mut reactions=crate::moments::realtime::Watcher::default();
    let mut voice = live::voice::Scanner::default();
    let mut chat_stop:Option<Arc<AtomicBool>> = None;
    let mut connected=Arc::new(AtomicBool::new(false));
    let mut last_chat=None;
    e.set_status(&login, |s| s.chat=None);
    let mut segs = live::Segments::default();
    let mut audio: VecDeque<(f64, f64)> = VecDeque::new();
    let mut pending = Vec::new();
    let mut last_moment = 0.0;
    let mut last_sound = f64::NEG_INFINITY;
    let mut last_command = 0.0;
    let started = now();
    let mut last_check = started;
    let mut refreshing:Option<StatusReply>=None;
    let mut first_seg: Option<f64> = None;
    let mut last_seg = started;
    let mut said = false;
    let mut end: Option<End> = None;
    loop {
        let (opts, automatic) = {
            let s=e.store.lock().unwrap();
            let mut opts=s.cfg.live_for(&login).clone();
            let automatic=s.cfg.streamers.iter().any(|c|c.login==login && c.watch);
            if !automatic {
                opts.use_chat=false;
                opts.use_audio=false;
                opts.command=false;
                opts.viewer.enabled=false;
                opts.weights.neural=false;
            }
            (opts,automatic)
        };
        let blocked=!yt && crate::proxy::configured();
        // Every live recording can be saved locally. Reuse its one chat
        // connection when automatic detection is turned on or off.
        let listen=stream.is_some();
        let detect=listen && !blocked && (opts.use_chat || opts.viewer.enabled);
        chat.lock().unwrap().configure(detect,&opts.viewer);
        if detect && !yt && !emotes_requested {
            emotes_requested=true;
            let (feed,account)=(Arc::downgrade(&chat),info.id.clone());
            std::thread::spawn(move|| {
                let emotes=twitch::seventv_emotes(&account);
                if let Some(c)=feed.upgrade() { c.lock().unwrap().emotes=emotes; }
            });
        }
        reactions.configure(e,&login,&opts);
        let state=chat_label(listen,yt,blocked,connected.load(Ordering::Acquire));
        if state!=last_chat {
            e.set_status(&login,|s|s.chat=state);
            last_chat=state;
        }
        if let Some(user)=stream.as_ref() && !blocked && chat_stop.is_none() {
            connected=Arc::new(AtomicBool::new(false));
            let online=connected.clone();
            let stop=Arc::new(AtomicBool::new(false));
            chat_stop=Some(stop.clone());
            let (feed,buffer)=(Arc::downgrade(&chat),Arc::downgrade(&replay.0));
            let active=stop.clone();
            twitch::live_chat_events(user.clone(),stop,online,move |msg| {
                if active.load(Ordering::Acquire){return;}
                let (Some(c),Some(b))=(feed.upgrade(),buffer.upgrade()) else {return;};
                let at=now();
                b.push_chat(at,&msg);
                c.lock().unwrap().observe(at,&msg);
            });
        } else if !listen || blocked {
            if let Some(stop)=chat_stop.take(){
                stop.store(true,Ordering::Release);
                connected=Arc::new(AtomicBool::new(false));
            }
        }
        std::thread::sleep(Duration::from_millis(450));
        let t=now();
        let exited=matches!(rec.try_wait(),Ok(Some(_)));
        if flag.load(Ordering::Acquire) { end=Some(End::Stopped); }
        let mut added=segs.update(buf,t,false);
        if !added.is_empty() {last_seg=t;}
        if end.is_none() && let Some(check)=&refreshing {
            match check.try_recv() {
                Ok(Ok(Some(st))) if st.live && (!yt || st.id==info.id) => {
                    e.set_status(&login,|s|{s.viewers=st.viewers;s.title=st.title;});
                    refreshing=None;
                }
                Ok(Ok(_)) => end=Some(End::Offline),
                Ok(Err(_)) | Err(crossbeam_channel::TryRecvError::Disconnected) => refreshing=None,
                Err(crossbeam_channel::TryRecvError::Empty) => {}
            }
        }
        let stalled=t-last_seg>STALL;
        if end.is_none() && refreshing.is_none() && (exited || stalled || t-last_check>60.0) {
            last_check=t;
            refreshing=Some(refresh(&login));
        }
        if end.is_none() && (exited || stalled) {
            let lines:Vec<String>=errs.lock().unwrap().iter().cloned().collect();
            let why=ff_reason(&lines).unwrap_or_else(|| if exited {crate::t("видеопоток закрыт").into()} else {crate::tf!("нет новых кадров {STALL:.0} с")});
            end=Some(End::Dead(why,first_seg.map_or(0.0,|f|last_seg-f)));
        }
        if end.is_some() {
            if let Some(stop)=chat_stop.take(){stop.store(true,Ordering::Release);}
            if !exited { let _=rec.kill(); }
            let _=rec.wait();
            let mut active=e.recs.lock().unwrap();
            if active.get(&login)==Some(&rec.id()) { active.remove(&login); }
            drop(active);
            if matches!(end,Some(End::Stopped)) { break; }
            added.extend(segs.update(buf,now(),true));
        }
        replay.0.update(&added,segs.origin.unwrap_or(t));
        if end.is_some() {
            replay.finish();
            // The final packets are readable before any network wait or voice drain.
            if matches!(end,Some(End::Dead(..))) && let Some(check)=refreshing.take()
                && let Ok(Ok(status))=check.recv_timeout(Duration::from_secs(2))
                && !status.is_some_and(|st|st.live && (!yt || st.id==info.id)) {
                end=Some(End::Offline);
            }
        }
        if !added.is_empty() {
            last_seg=t;
            if first_seg.is_none() {
                first_seg=Some(t);
                e.set_status(&login,|s|s.rec=true);
            }
        }
        let automatic=automatic && !flag.load(Ordering::Acquire) && e.auto_clips_enabled(&login);
        if !said && first_seg.is_some_and(|f|!quiet || t-f>=SETTLED) {
            said=true;
            if automatic { e.log(crate::tf!("{login} · Эфир подключён. Автоклипы работают.")); }
            else { e.log(crate::tf!("{login} · Просмотр эфира без автоклипов.")); }
        }
        let (log_engine,log_login)=(e.clone(),login.clone());
        let heard=voice.tick(&segs,&dir,automatic && opts.command,opts.accurate,end.is_some(),flag,
            move |msg|log_engine.log(format!("{log_login}: {msg}")));
        if !automatic {
            pending.clear();
            audio.clear();
            segs.trim(KEEP,|idx|replay.0.retire(idx));
            if end.is_some(){break;}
            continue;
        }
        pending.retain(|p| opts.accepts(p));
        for (at,word) in heard {
            if live::enqueue_command(&mut pending,&mut last_command,at,word,&opts) {
                last_moment=at.max(last_moment);
                e.log(crate::tf!("{login} · Команда «{}» распознана. Сохраняю момент.",pending.last().and_then(|p|p.word.as_deref()).unwrap_or("клип")));
            }
        }
        if opts.use_audio {
            for seg in added {
                let at=segs.origin.unwrap_or(t)+seg.start;
                reactions.push(at,live::segment(buf,seg.index));
                let lv=ff::levels(&live::segment(buf,seg.index).to_string_lossy(),None,None,Some(flag),|_|{});
                for (i,&v) in lv.iter().enumerate() {
                    audio.push_back((at+(seg.end-seg.start)*i as f64/lv.len() as f64,v));
                }
                if let Some(hit)=audio_hit(&audio,at,opts.sensitivity)
                    && t-last_moment>45.0 && t-last_sound>45.0 {
                    pending.push(Pending::new(hit,"звук",None,&opts));
                    last_sound=hit;
                    }
            }
        }
        while audio.front().is_some_and(|a| t-a.0>400.0) { audio.pop_front(); }
        if let Some(at)=reactions.poll(t,&opts) {
            if let Some(sound)=pending.iter_mut().find(|m|m.by=="звук" && (m.event-at).abs()<=3.5) {
                sound.by="эмоция";
            } else if t-last_moment>45. && t-last_sound>45. {
                pending.push(Pending::new(at,"эмоция",None,&opts));
                last_sound=at;
            }
        }
        let (snap,marks)=chat.lock().unwrap().take(t);
        for vote in marks {
            let live::marks::Vote{at,viewers,first}=vote;
            let mark=live::marks::Mark{login:login.clone(),title:info.title.clone(),at:at as u64,
                start:broadcast_start,youtube_id:yt.then(||info.id.clone()),viewers,
                before:opts.viewer.before,after:opts.viewer.after,marker_only:opts.viewer.marker_only};
            match mark.save(){
                Ok(()) if first=>e.log(crate::tf!("{login}: метка зрителей · {viewers} голосов")),
                Ok(())=>{},
                Err(err)=>e.log(crate::tf!("{login}: не удалось записать метку зрителей ({err})")),
            }
            live::marks::enqueue(&mut pending,&opts,vote);
            if !opts.viewer.marker_only {
                if first {last_moment=at;} else {live::marks::update_clip(e,&mark);}
            }
        }
        if opts.use_chat && chat_window_open(t,started,last_moment,last_sound) {
            let (ratio,_) = chat_ratio(&snap,t,8.0);
            if ratio>=score::ratio_threshold(opts.sensitivity) {
                pending.push(Pending::new(t-4.0,"чат",None,&opts));
                last_moment=t;
            }
        }
        let (ready,rest):(Vec<_>,Vec<_>)=pending.into_iter().partition(|m|end.is_some()||segs.through().is_some_and(|until|until>=m.due));
        pending=rest;
        for mut m in ready {
            if flag.load(Ordering::Acquire) || !e.auto_clips_enabled(&login) {
                pending.clear();
                break;
            }
            m.events=reactions.near(m.event);
            let Some(mut window)=segs.window(&m) else {
                e.log(crate::tf!("{login}: к моменту не успело поступить видео"));
                continue;
            };
            replay.0.attach_chat(&mut window);
            let work=match window.pin(buf) { Ok(w)=>w,Err(err)=>{e.log_worker_issue(crate::tf!("{login}: не удалось подготовить запись ({err})"));continue;} };
            let (e2,info2,snap2,audio2,keep)=(e.clone(),info.clone(),snap.clone(),audio.iter().copied().collect::<Vec<_>>(),dir.clone());
            let ended=end.is_some();
            let stop_session = Arc::clone(flag);
            let mut jobs=e.finishing.lock().unwrap();
            if e.shutdown.load(Ordering::Acquire){break;}
            jobs.retain(|job|!job.is_finished());
            let files=e.files.processing();
            jobs.push(std::thread::spawn(move||{
                let _files=files;
                let _session=keep;
                if let Err(why)=finish(&e2,m,&snap2,&audio2,&info2,&work,window,broadcast_start,ended,&stop_session) {
                    e2.log_worker_issue(crate::tf!("{}: не удалось сохранить момент ({why})",info2.login));
                }
                drop(work);
            }));
        }
        segs.trim(KEEP,|idx|replay.0.retire(idx));
        if end.is_some(){break;}
    }
    let end=end.unwrap_or(End::Stopped);
    if e.shutdown.load(Ordering::Acquire) || flag.load(Ordering::Acquire) {return Ok(end);}
    e.set_status(&login,|st|{
        st.rec=false;
        if matches!(end,End::Offline) {st.live=false;st.viewers=0;st.title.clear();}
    });
    Ok(end)
}

fn segment_args(buf:&Path)->Vec<String> {
    ["-c","copy","-f","segment","-segment_time",&format!("{SEG}"),"-segment_format","mpegts",
     "-segment_list_type","csv","-segment_list_size","180","-segment_list_flags","+live",
     "-segment_list",&buf.join("segments.csv").to_string_lossy(),&buf.join("seg_%06d.ts").to_string_lossy()].map(String::from).to_vec()
}
// Within the same reaction window finish() already looks for delayed chat.
// A sound candidate must not otherwise silence chat for its full cooldown.
fn chat_window_open(now:f64, started:f64, last_moment:f64, last_sound:f64)->bool {
    now-started>20.0 && now-last_moment>45.0 && now-4.0-last_sound>12.0
}

#[test]
fn sound_does_not_hide_the_next_chat_burst() {
    assert!(!chat_window_open(108.,0.,0.,100.));
    assert!(chat_window_open(122.,0.,0.,100.));
    assert!(!chat_window_open(122.,0.,110.,100.));
}

/// Во сколько раз чат быстрее обычного в окне перед моментом at, и доля реакций.
fn chat_ratio(snap: &[(f64, bool)], at: f64, window: f64) -> (f64, f64) {
    let (mut cur, mut hist, mut reactions) = (0usize, 0usize, 0usize);
    for &(t, reaction) in snap {
        if t > at { continue; }
        if t > at - window {
            cur += 1;
            reactions += usize::from(reaction);
        } else if t > at - 188.0 {
            hist += 1;
        }
    }
    if cur < 5 && (cur < 3 || reactions < 2) {
        return (0.0, 0.0);
    }
    let first = snap.first().map(|x| x.0).unwrap_or(at);
    let span = (at - window - first).clamp(30.0, 180.0);
    let base = (hist as f64 / span * window).max(if cur<5 {1.0}else{1.5});
    (cur as f64 / base, reactions as f64 / cur as f64)
}

#[test]
fn dense_chat_thousand_authors() {
    let names: Vec<_> = (0..1000).map(|i| format!("user{i}")).collect();
    let mut filter = score::ChatFilter::default();
    let mut events = Vec::new();
    let emotes = HashSet::new();
    let started = std::time::Instant::now();
    for round in 0..100 {
        let t = 200. + round as f64 * 0.05;
        for user in &names {
            for msg in ["клип https://clips.twitch.tv/Example", "ахахаха"] {
                if !score::contains_link(msg) && filter.accept(t, user) {
                    events.push((t, score::is_reaction(msg, &emotes)));
                }
            }
        }
        assert_eq!(events.len(), 1000);
    }
    eprintln!("200000 messages, 1000 authors, {:?}", started.elapsed());
    let (ratio, reactions) = chat_ratio(&events, 205., 8.);
    assert!(ratio > score::ratio_threshold(1));
    assert_eq!(reactions, 1.);
    assert_eq!(chat_ratio(&events[..1], 205., 8.), (0., 0.));
    assert!(!filter.accept(214., &names[0]));
    assert!(filter.accept(225., &names[0]));
    assert!(filter.accept(260., &names[0]));
}

/// Время громкого всплеска в свежем куске или None.
fn audio_hit(audio: &VecDeque<(f64, f64)>, seg_time: f64, sens: u32) -> Option<f64> {
    let history: Vec<_> = audio.iter()
        .filter(|&&(t, v)| seg_time - 180. < t && t < seg_time && v.is_finite() && v > -80.)
        .map(|&(_, v)| v)
        .collect();
    if history.len() < 30 {
        return None;
    }
    let fresh: Vec<_> = audio.iter().copied().filter(|(t, _)| t.is_finite() && *t >= seg_time).collect();
    let (at, loud) = fresh.windows(2)
        .filter_map(|pair| {
            let average = (pair[0].1 + pair[1].1) / 2.;
            average.is_finite().then_some((pair[0].0, average))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    let base = score::median(&history);
    (loud > -40. && loud - base >= score::audio_threshold(sens)).then_some(at)
}

#[test]
fn unavailable_level_does_not_create_a_peak_across_a_gap() {
    let mut audio: VecDeque<_> = (0..40).map(|t| (t as f64, -48.)).collect();
    audio.extend([(40., -6.), (41., f64::NAN), (42., -5.), (43., f64::INFINITY)]);
    assert_eq!(audio_hit(&audio, 40., 50), None);
    audio.extend([(44., -3.), (45., -4.)]);
    assert_eq!(audio_hit(&audio, 40., 50), Some(44.));
}

fn audio_over(audio: &[(f64, f64)], event: f64) -> f64 {
    let hist: Vec<f64> = audio.iter().filter(|(t, v)| event - 190.0 < *t && *t < event - 10.0 && *v > -80.0).map(|x| x.1).collect();
    if hist.len() < 20 { return 0.0; }
    let base=score::median(&hist).max(-55.0);
    audio.windows(2).filter(|pair| {
        let gap=pair[1].0-pair[0].0;
        gap>0.0 && gap<=1.5 && pair.iter().all(|(t,v)| (t-event).abs()<=8.0 && v.is_finite())
    }).map(|pair|pair[0].1.min(pair[1].1)-base).fold(0.,f64::max)
}

#[test]
fn live_spikes_need_adjacent_seconds() {
    let mut audio=(0..60).map(|t|(t as f64,-40.)).collect::<Vec<_>>();
    audio[48].1 = -5.;
    audio[54].1 = -6.;
    assert_eq!(audio_over(&audio,50.),0.);
    audio[49].1 = -19.;
    assert_eq!(audio_over(&audio,50.),21.);
}

// Slow transcription can still name the local file, but must not shift the Twitch capture window.
fn live_title<T>(budget: Duration, recognize: impl FnOnce() -> Option<String> + Send,
    publish: impl FnOnce(Option<&str>) -> T) -> (Option<String>, T) {
    std::thread::scope(|scope| {
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = scope.spawn(move || {
            let title = recognize();
            let _ = tx.send(title.clone());
            title
        });
        let early = rx.recv_timeout(budget).ok().flatten();
        let result = publish(early.as_deref());
        (worker.join().unwrap_or(None), result)
    })
}

#[test]
fn live_title_sends_once_even_when_speech_is_late() {
    let (tx, rx) = std::sync::mpsc::channel();
    let (title, sent) = live_title(Duration::ZERO, move || {
        rx.recv_timeout(Duration::from_secs(2)).ok()?;
        Some("late".into())
    }, |t| { tx.send(()).unwrap(); t.map(str::to_owned) });
    assert_eq!(sent, None);
    assert_eq!(title.as_deref(), Some("late"));
    let (title, sent) = live_title(Duration::from_secs(2), || Some("fast".into()), |t| t.map(str::to_owned));
    assert_eq!(sent.as_deref(), Some("fast"));
    assert_eq!(title, sent);
}

fn permits_live_clip(previous: &twitch::oauth::Snapshot, current: &store::Config, login: &str) -> bool {
    current.twitch_clips && !current.token.is_empty()
        && previous.matches(current)
        && current.streamers.iter().any(|entry| entry.login == login && entry.watch)
}

#[test]
fn queued_publication_obeys_current_local_authorization() {
    let c = store::Config { twitch_clips: true, token: "synthetic".into(), ..Default::default() };
    let mut previous = c.clone();
    previous.streamers.push(Streamer { login: "test".into(), watch: true, ..Default::default() });
    let grant = twitch::oauth::Snapshot::from_cfg(&previous);
    assert!(permits_live_clip(&grant,&previous,"test"));
    assert!(!permits_live_clip(&grant,&c,"test"));
    let mut current = previous.clone();
    current.twitch_clips = false;
    assert!(!permits_live_clip(&grant,&current,"test"));
    current.twitch_clips = true;
    current.token.clear();
    assert!(!permits_live_clip(&grant,&current,"test"));
}

fn finish(e:&Engine, m:Pending, snap:&[(f64,bool)], audio:&[(f64,f64)], info:&UserInfo,
    work:&live::SessionDir, window:live::Window, broadcast_start:Option<u64>, ended:bool, stop_session:&AtomicBool) -> Result<(),String> {
    finish_with_client(e,m,snap,audio,info,work,window,broadcast_start,ended,stop_session,None)
}

fn finish_with_client(e:&Engine, m:Pending, snap:&[(f64,bool)], audio:&[(f64,f64)], info:&UserInfo,
    work:&live::SessionDir, window:live::Window, broadcast_start:Option<u64>, ended:bool, stop_session:&AtomicBool,
    test_client:Option<twitch::ClipClient>) -> Result<(),String> {
    let cfg=e.cfg();
    let login=&info.login;
    let opts=cfg.live_for(login);
    if !opts.accepts(&m) || !cfg.streamers.iter().any(|s|s.login==*login && s.watch) { return Ok(()); }
    if m.by=="эмоция" && (!opts.weights.neural || !crate::store::neural() || !m.events.clear_reaction()) {
        return Ok(());
    }
    let yt=crate::youtube_live::is(login);
    let mut best=(0.,0.);
    let mut users=0;
    if opts.use_chat {
        for off in -2..13 {
            let pair=chat_ratio(snap,m.event+4.+off as f64,8.);
            if score::score_moment(pair.0,pair.1,0.,true,false).0 >
               score::score_moment(best.0,best.1,0.,true,false).0 {
                best=pair;
                let at=m.event+4.+off as f64;
                // The input has already been deduplicated over a 10 s window.
                users=snap.iter().filter(|(t,_)|*t<=at && *t>at-8.).count() as u32;
            }
        }
    }
    let db=if opts.use_audio { audio_over(audio,m.event) } else {0.};
    let (sc,mut why)=crate::moments::realtime::evaluate(&m,opts,snap,audio,db,(best.0,best.1,users));
    let signal=if let Some(word)=&m.word {
        why=crate::tf!("Голосовая команда «{word}». {why}");
        format!("голос «{word}»")
    } else {
        if m.by!=live::marks::BY && sc < opts.min_score as i32 {
            e.log(crate::tf!("{login}: момент по сигналу «{}» получил {sc}, ниже порога, пропускаю",m.by));
            return Ok(());
        }
        m.by.to_owned()
    };
    use crate::studio_link::Route;
    let connection=crate::studio_link::generation();
    if !e.auto_clips_enabled(login) {return Ok(());}
    let route=if ended || stop_session.load(Ordering::Acquire) || e.shutdown.load(Ordering::Acquire) {
        Route::Local
    }else{
        crate::studio_link::trigger(login,crate::moments::realtime::kind(&m).unwrap_or(""),||crate::studio_link::Signal{
            at:m.event as u64,viewers:m.viewers,word:m.word.clone(),trigger:signal.clone(),
            score:sc,why:why.clone(),start:broadcast_start,
        })
    };
    if route==Route::Obs {return Ok(());}
    let no_twitch=route==Route::Local||stop_session.load(Ordering::Acquire)||e.shutdown.load(Ordering::Acquire);
    let age = now()-m.event;
    let want_tw = if no_twitch || !cfg.twitch_clips || crate::kick::is(login) || yt {
        false
    } else if ended {
        e.log(crate::tf!("{login} · Обработка эфира завершена. Запрос на Twitch не отправлен."));
        false
    } else if cfg.token.is_empty() || cfg.token_client.is_empty() || e.twitch_account.needs_login() {
        e.log(crate::tf!("{login}: для создания клипов подключи аккаунт Twitch в настройках эфира"));
        false
    } else if m.word.is_some() && age >= 57.0 {
        e.log(crate::tf!("{login}: голосовая команда обработана слишком поздно ({age:.0} с), клип только на ПК"));
        false
    } else { true };
    // Prepare the local video concurrently; slow disk/FFmpeg and recognition cannot
    // consume the live capture window. Local save does not rely on Twitch's reply.
    let materialized=std::sync::OnceLock::new();
    let allowed=|account:&twitch::oauth::Snapshot| {
        let current=e.cfg();
        !stop_session.load(Ordering::Acquire) && !e.shutdown.load(Ordering::Acquire)
            && crate::studio_link::generation()==connection
            && !e.twitch_account.needs_login() && permits_live_clip(account, &current, login)
            && current.live_for(login).accepts(&m)
            && (m.by != live::marks::BY || current.live_for(login).viewer == opts.viewer)
    };
    let publish = |speech: Option<&str>| {
        let account=twitch::oauth::Snapshot::from_cfg(&cfg);
        if !allowed(&account) {
            e.log(crate::tf!("{login} · Запрос отменён. Автоклипы остановлены или настройки Twitch изменились."));
            return None;
        }
        let duration=(m.pre+m.post).min(60);
        let api=test_client.unwrap_or_else(twitch::ClipClient::new);
        let result=twitch::oauth::publish_with_grant(&account,|active|{
            let extra=(now()-m.due-6.0).max(0.0);
            api.create(&active.access,&active.client,&info.id,Some(duration),speech,extra,||allowed(active))
        },||e.twitch_account.ensure(&e.store,&account,true));
        match result {
            Ok((c,active))=>{
                e.log(crate::tf!("{login}: Twitch принял запрос, ожидаю подтверждения"));
                // Start GET polling immediately, not after transcription or encoding.
                let (engine,token,client,login)=(e.clone(),active.access,active.client,login.clone());
                Some(std::thread::spawn(move || {
                    match api.confirm(&token,&client,&c, || {
                        if engine.shutdown.load(Ordering::Acquire) { return false; }
                        let current=engine.cfg();
                        current.token==token && current.token_client==client
                    }) {
                        Ok(true)=>{engine.log(crate::tf!("{login}: клип подтверждён Twitch: {}",c.url));Some(c)}
                        Ok(false)=>{engine.log(crate::tf!("{login}: Twitch не подтвердил клип за 60 с; ссылка не добавлена."));None}
                        Err(reason)=>{engine.log(crate::tf!("{login}: не удалось подтвердить клип Twitch ({reason}); ссылка не добавлена."));None}
                    }
                }))
            }
            Err(x)=>{e.log(crate::tf!("{login}: ошибка запроса клипа Twitch ({x}). Сохраняю на компьютере."));None}
        }
    };
    let prepare=|| {
        let tmp=materialized.get_or_init(||window.materialize(work,&e.shutdown)).as_ref().ok()?;
        if !cfg.speech_title || !want_tw || !crate::subs::tiny::installed() { return None; }
        let at=(m.event-window.start-12.0).clamp(0.0,window.len);
        crate::subs::transcribe_now(&tmp.to_string_lossy(),window.seek+at,window.seek+window.len,crate::subs::tiny::NAME,"auto",&e.shutdown).ok().and_then(|w|crate::subs::title_from(&w))
    };
    let (speech,tw) = if !want_tw { (prepare(),None) }
    else {
        let budget=if cfg.speech_title { (54.0-age).clamp(0.0,2.0) } else {0.0};
        live_title(Duration::from_secs_f64(budget),prepare,publish)
    };
    // Always retain the confirmation job even if the local encoder fails; the
    // remote clip may legitimately succeed independently of the local copy.
    let local=(|| -> Result<String,String> {
    let tmp=materialized.into_inner().ok_or_else(||crate::t("подготовка видео не завершилась").to_string())??;
    replay::LocalMoment {
        event:m.event, viewers:m.viewers, word:m.word, sc, why, signal, speech,
    }.write(e,&cfg,info,&tmp,window,broadcast_start).map(|(id,_)|id)
    })();
    // A provisional slug is not a published clip; only expose a link after
    // matching Get Clips confirmation, and never resurrect a deleted local row.
    if let Some(job)=tw {
        if let Ok(Some(t))=job.join() {
            if let Ok(id)=&local {
                let mut s=e.store.lock().unwrap();
                if attach_confirmed_clip(&mut s.clips,id,&t.id,&t.url,&t.edit_url) {
                    let result = s.save_catalog();
                    drop(s);
                    if let Err(err)=result {
                        e.log(crate::tf!("Клип на Twitch создан. Ссылку не удалось записать на диск. {}",store::disk_hint(&err)));
                    }
                    e.emit(Event::Clips);
                }
            }
        }
    }
    local.map(|_|())
}

fn attach_confirmed_clip(clips:&mut [Clip], id:&str, slug:&str, url:&str, edit_url:&str)->bool {
    let Some(c)=clips.iter_mut().find(|c|c.id==id && c.source=="Эфир" && c.url.is_empty() && c.slug.is_empty()) else {return false;};
    c.slug=slug.into();
    c.url=url.into();
    c.edit_url=edit_url.into();
    true
}

#[test]
fn confirmed_link_updates_only_the_existing_unlinked_live_row() {
    let mut clips=vec![Clip{id:"other".into(),source:"Эфир".into(),..Default::default()},
        Clip{id:"wanted".into(),source:"Эфир".into(),title:"edited locally".into(),..Default::default()}];
    assert!(!attach_confirmed_clip(&mut clips,"deleted","slug","url","edit"));
    assert!(attach_confirmed_clip(&mut clips,"wanted","slug","url","edit"));
    assert_eq!(clips[1].slug,"slug");
    assert_eq!(clips[1].title,"edited locally");
    assert!(clips[0].url.is_empty());
    assert!(!attach_confirmed_clip(&mut clips,"wanted","wrong","bad","bad"));
}


#[cfg(test)]
mod live_tests {
    use super::*;
    #[test]
    #[ignore = "Local recording with one known spoken command, FFmpeg and TinyASR"]
    fn replay_recorded_command() {
        let test_profile=std::env::var_os("FC_PROFILE_DIR").expect("isolated temporary FC_PROFILE_DIR");
        assert_eq!(store::app_dir(),PathBuf::from(test_profile));
        let input = std::env::var("FC_REPLAY").unwrap();
        let expected = std::env::var("FC_AT").expect("FC_AT: seconds or <none>");
        let fixture = live::SessionDir::new("replay").unwrap();
        let buf = &fixture.0;
        let mut args = vec!["-i".to_owned(),input];
        args.extend(segment_args(buf));
        let out = ff::run(&args);
        assert!(ff::ok(&out), "{}", ff::err_text(&out));
        let csv = buf.join("segments.csv");
        let text = std::fs::read_to_string(&csv).unwrap();
        let mut segs = live::Segments::default();
        let mut voice = live::voice::Scanner::default();
        let mut pending = vec![];
        let mut last = -100.0;
        let stop = AtomicBool::new(false);
        let mut closed = String::new();
        let lines: Vec<_> = text.lines().collect();
        let settings = live::Settings::default();
        for (i,line) in lines.iter().enumerate() {
            closed.push_str(line);
            closed.push('\n');
            std::fs::write(&csv, &closed).unwrap();
            let time = line.rsplit(',').next().unwrap().parse::<f64>().unwrap();
            let done = i+1 == lines.len();
            segs.update(buf,1000.0+time,done);
            for (at, word) in voice.tick(&segs,&fixture,true,std::env::var_os("FC_ACCURATE").is_some(),done,&stop,|s|println!("{s}")) {
                println!("voice {:.3} {word}", at-1000.0);
                live::enqueue_command(&mut pending,&mut last,at,word,&settings);
            }
            if !done { std::thread::sleep(Duration::from_millis(450)); }
        }
        assert!(voice.drained_through(segs.through().unwrap()-1000.0), "incomplete scan");
        if expected == "<none>" {
            assert!(pending.is_empty(), "unexpected commands: {pending:?}");
            return;
        }
        let target = expected.parse::<f64>().unwrap();
        assert_eq!(pending.len(),1);
        let m = pending.pop().unwrap();
        assert!((m.event-1000.0-target).abs()<0.65);
        let expected_len = (segs.through().unwrap().min(m.due) - (m.event-m.pre as f64).max(1000.0)).max(0.0);
        let win = segs.window(&m).unwrap();
        let work = win.pin(buf).unwrap();
        let cfg = store::Config { out_dir:buf.join("out").to_string_lossy().into(), speech_title:false,
            format:"horizontal".into(),gpu_encode:false,twitch_clips:false,
            streamers:vec![Streamer{login:"replay".into(),watch:true,..Default::default()}],..Default::default() };
        let shared = Arc::new(Mutex::new(store::Store{cfg,clips:vec![]}));
        let engine = Engine::new(shared.clone(),crossbeam_channel::unbounded().0);
        let info = UserInfo{login:"replay".into(),title:"Replay".into(),..Default::default()};
        let save_started = std::time::Instant::now();
        finish(&engine,m,&[],&[],&info,&work,win,Some(1000),true,&AtomicBool::new(false)).unwrap();
        println!("save elapsed {:?}", save_started.elapsed());
        assert_eq!(shared.lock().unwrap().clips.len(), 1);
        let c = shared.lock().unwrap().clips[0].clone();
        println!("{} start={} length={} audio={}", c.moment_label().unwrap(), c.rest["source_offset"], c.duration, ff::probe(&c.src).2);
        assert!(ff::probe(&c.src).2 && (c.duration-expected_len).abs()<0.12);
        assert!(c.rest.contains_key("voice_command"));
        if let Ok(path) = std::env::var("FC_REPLAY_OUT") {
            assert!(!std::path::Path::new(&path).exists());
            std::fs::copy(&c.src,path).unwrap();
        }
    }

    #[test]
    #[ignore="Isolated FFmpeg and loopback HTTP integration"]
    fn live_finish_http_and_local_file() {
        let test_profile=std::env::var_os("FC_PROFILE_DIR").expect("isolated temporary FC_PROFILE_DIR");
        assert_eq!(store::app_dir(),PathBuf::from(test_profile));
        let fixture=live::SessionDir::new("twitch_finish_fixture").unwrap();
        let buf=&fixture.0;
        let mut args=["-f","lavfi","-i","testsrc2=s=320x180:r=30:d=12","-f","lavfi","-i",
            "anullsrc=r=48000:cl=stereo","-t","12","-c:v","libx264","-g","60","-bf","0","-c:a","aac"].map(String::from).to_vec();
        let seg_args=segment_args(buf);
        args.extend_from_slice(&seg_args[2..]);
        let result=ff::run(&args);
        assert!(ff::ok(&result),"{}",ff::err_text(&result));
        let mut segs=live::Segments::default();
        let end=now();
        assert_eq!(segs.update(buf,end,true).len(),3);
        let settings=live::Settings{pre:3,post:3,min_score:0,command_pre:3,command_post:3,..Default::default()};
        let cfg=store::Config{out_dir:buf.join("out").to_string_lossy().into(),speech_title:false,
            format:"horizontal".into(),gpu_encode:false,twitch_clips:true,token:"synthetic".into(),token_client:"fixture-client".into(),
            live:settings.clone(),streamers:vec![Streamer{login:"fixture".into(),watch:true,..Default::default()}],..Default::default()};
        let shared=Arc::new(Mutex::new(store::Store{cfg,clips:vec![]}));
        let engine=Engine::new(shared.clone(),crossbeam_channel::unbounded().0);
        // The application resolves the OBS profile before sending anything to
        // Twitch. Exercise that real startup path rather than relying on global
        // state left by an earlier test. Never read the desktop user's vault.
        let profile=std::env::var_os("FC_PROFILE_DIR").expect("isolated empty FC_PROFILE_DIR");
        assert_eq!(store::app_dir(),PathBuf::from(&profile));
        assert!(!store::app_dir().join("obs-connection.dat").try_exists().unwrap());
        let mut panel=crate::studio_link::Panel::new(&engine);
        let limit=std::time::Instant::now()+Duration::from_secs(8);
        while panel.tick(&engine) {
            assert!(std::time::Instant::now()<limit,"profile startup timed out");
            std::thread::sleep(Duration::from_millis(5));
        }
        // A missing OBS profile is the ordinary Twitch configuration.
        assert!(!panel.capture_active());
        let info=UserInfo{id:"123".into(),login:"fixture".into(),title:"Fixture".into(),..Default::default()};
        let accepted=r#"{"data":[{"id":"fixture-ok","edit_url":"https://clips.twitch.tv/fixture-ok/edit"}]}"#;
        for (i,word,stop,responses,has_link) in [
            (0,None,false,vec![(202,accepted),(200,r#"{"data":[]}"#),(200,r#"{"data":[{"id":"fixture-ok","duration":20}]}"#)],true),
            (1,Some("клип".to_string()),false,vec![(202,accepted),(401,"{}")],false),
            (2,None,true,vec![],false),
            (3,None,false,vec![(403,"{}")],false),
        ] {
            let (endpoint,server)=twitch::tests::clip_http_fixture(responses);
            let expected=match i {0=>3,1=>2,2=>0,_=>1};
            let m=Pending::new(end-6.,if word.is_some(){"по голосу"}else{"звук"},word,&settings);
            let win=segs.window(&m).unwrap();
            let work=win.pin(buf).unwrap();
            finish_with_client(&engine,m,&[],&[],&info,&work,win,None,false,&AtomicBool::new(stop),Some(twitch::ClipClient::fixture(endpoint))).unwrap();
            let requests=server.join().unwrap();
            assert_eq!(requests.len(),expected);
            if expected>0 {assert!(requests[0].starts_with("POST "));assert!(requests[1..].iter().all(|r|r.starts_with("GET ")));}
            let guard=shared.lock().unwrap();
            assert_eq!(guard.clips.len(),i+1);
            let durable=store::read_json::<Vec<Clip>>(&store::app_dir().join("clips.json")).unwrap();
            assert_eq!(durable,guard.clips);
            assert!(durable[0].intact_outputs());
            let c=&guard.clips[0];
            assert_eq!(!c.url.is_empty(),has_link);
            assert_eq!(!c.slug.is_empty(),has_link);
            assert_eq!(!c.edit_url.is_empty(),has_link);
            assert!(Path::new(&c.src).is_file());
            assert!(ff::probe(&c.src).2);
            assert!((c.duration-6.).abs()<0.12,"duration {}",c.duration);
            println!("live case {i}: local {:.2}s, HTTP requests {expected}, verified link {has_link}",c.duration);
        }
    }

    #[test]
    #[ignore="Локальный прогон ffmpeg, без подключения к сервисам"]
    fn end_of_stream_with_command() {
        let test_profile=std::env::var_os("FC_PROFILE_DIR").expect("isolated temporary FC_PROFILE_DIR");
        assert_eq!(store::app_dir(),PathBuf::from(test_profile));
        let fixture=live::SessionDir::new("test_live").unwrap();
        let buf=&fixture.0;
        let mut args=["-f","lavfi","-i","testsrc2=s=320x180:r=30:d=12","-f","lavfi","-i",
            "sine=frequency=600:sample_rate=48000:duration=12","-c:v","libx264","-g","60","-bf","0","-c:a","aac"].map(String::from).to_vec();
        let seg_args=segment_args(buf);
        args.extend_from_slice(&seg_args[2..]);
        let result=ff::run(&args);
        assert!(ff::ok(&result),"{}",ff::err_text(&result));
        let mut segs=live::Segments::default();
        assert_eq!(segs.update(buf,112.,true).len(),3);
        let cfg=store::Config{ out_dir:buf.join("out").to_string_lossy().into(), speech_title:false,
            format:"horizontal".into(),gpu_encode:false,
            streamers:vec![Streamer{login:"test@kick".into(),watch:true,..Default::default()}],..Default::default() };
        let shared=Arc::new(Mutex::new(store::Store{cfg,clips:vec![]}));
        let engine=Engine::new(shared.clone(),crossbeam_channel::unbounded().0);
        let info=UserInfo{login:"test@kick".into(),title:"Эфир".into(),..Default::default()};
        let settings=live::Settings{command_pre:2,command_post:2,..Default::default()};
        let session=engine.replay.attach(&info,None,fixture.clone());
        for (at,text) in [(106.,"first"),(111.5,"second")] {
            session.0.push_chat(at,&twitch::LiveChatEvent{name:"Guest".into(),text:text.into(),..Default::default()});
        }
        for (i,(event,want)) in [(106.,4.),(111.5,2.5)].into_iter().enumerate() {
            let m=Pending::new(event,"по голосу",live::request("клипаните"),&settings);
            let mut win=segs.window(&m).unwrap();
            session.0.attach_chat(&mut win);
            let work=win.pin(buf).unwrap();
            if i==1 { segs.trim(0.0, |idx| {let _ = std::fs::remove_file(live::segment(buf, idx));}); }
            finish(&engine,m,&[],&[],&info,&work,win,None,true,&AtomicBool::new(false)).unwrap();
            let c=shared.lock().unwrap().clips[0].clone();
            assert!(c.moment_label().unwrap().contains("клипаните"));
            let lines=crate::chat_lines::local(&c);
            assert_eq!(lines.len(),1);
            assert_eq!(lines[0].text,["first","second"][i]);
            assert!((lines[0].at-2.).abs()<0.001);
            assert!(!c.rest.contains_key("chat_channel_id"));
            assert!((c.duration-want).abs()<0.12,"{} vs {want}",c.duration);
            println!("live capture {event} -> {:.3} s (expected {want}), command, audio {}",c.duration,ff::probe(&c.src).2);
            assert!(ff::probe(&c.src).2);
        }
    }
}
