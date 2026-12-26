//! Слежение за эфирами, разбор записей, YouTube и готовых клипов. Всё в фоновых потоках, окну шлются события.
use crate::extra;
use crate::ff;
use crate::live::{self, Pending};
use crate::score;
use crate::store::{self, Clip, Shared, Streamer};
use crate::twitch::{self, UserInfo, Vod};
use crossbeam_channel::Sender;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Clone)]
pub enum RecordingSource {
    Twitch(String),
    YouTube(String),
    FileOrUrl(String),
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
    Progress(String, f32),
    Busy(bool),
    ClipAdded,
    Clips,
    Status,
    Vods(String, Result<Vec<Vod>, String>),
    RecordingMetadata(u64, f64, Vec<crate::cinema::Voice>),
    SliceFinished(Result<(usize, usize), String>),
    Added(Result<UserInfo, String>, bool),
    YtFrame(Result<(PathBuf, u64), String>),
    Token(Result<Option<twitch::TokenInfo>, String>),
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
    pub stop: Arc<AtomicBool>,
    pub busy: Arc<AtomicUsize>,
    pub(crate) reviews: crate::review::Queue,
    pub(crate) exports: crate::export_queue::Queue,
    shutdown:Arc<AtomicBool>,
    finishing:Arc<Mutex<Vec<std::thread::JoinHandle<()>>>>,
    pub watchers: Arc<Mutex<HashMap<String, Arc<AtomicBool>>>>,
    pub status: Arc<Mutex<HashMap<String, LiveStatus>>>,
    /// разбудить опрос статусов раньше минуты (добавили стримера или выключили слежение)
    pub poke: Arc<AtomicBool>,
    /// Процессы записи эфира (кто пишется → номер процесса): при выходе их завершаем сразу, не дожидаясь,
    /// пока поток слежения сам дойдёт до остановки. Иначе запись могла остаться работать без программы.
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
    if to <= from { return Err("звуковой момент не вошёл в границы клипа".into()); }
    let levels = ff::vod_levels(file, from as f64, (to - from) as f64, Some(stop), |_| {});
    if stop.load(Ordering::Relaxed) { return Err("остановлено".into()); }
    if levels.is_empty() { return Err("не удалось проверить звук вырезанного момента".into()); }
    if !check.matches(&levels) { return Err("в вырезанном фрагменте звуковой момент не подтвердился".into()); }
    Ok(())
}

/// Причина без цифр: адреса и счётчики в тексте ошибки меняются от попытки к попытке, а причина та же.
fn same_key(why: &str) -> String {
    why.chars().filter(|c| !c.is_ascii_digit()).collect()
}

/// Если ошибка скачивания сетевая (до сервера не достучались), возвращает её коротко, иначе None.
fn net_fail(err: &str) -> Option<String> {
    let low = err.to_lowercase();
    let net = ["нет связи", "не отвечает", "не соедин", "timeout", "timed out", "time out", "connect", "resolve", "dns", "network", "io:"];
    if !net.iter().any(|w| low.contains(w)) {
        return None;
    }
    // у «нет связи с сервером X: …» дальше идут подробности и совет, для итоговой строки хватит начала
    let short = if err.starts_with("нет связи") { err.split(": ").next().unwrap_or(err) } else { err };
    Some(short.chars().take(90).collect())
}

/// Сетевые сбои одного рода: адрес сервера у клипов бывает разный, а причина одна.
fn net_key(short: &str) -> String {
    if short.starts_with("нет связи") { "нет связи".into() } else { same_key(short) }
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
        return Some(format!("нет соединения с сервером {host}"));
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
            stop: Arc::new(AtomicBool::new(false)),
            reviews: Default::default(),
            exports: Default::default(),
            files: Default::default(),
            busy: Arc::new(AtomicUsize::new(0)), shutdown:Default::default(),finishing:Default::default(),
            watchers: Default::default(),
            status: Default::default(),
            poke: Arc::new(AtomicBool::new(false)),
            recs: Default::default(),
        };
        // чтобы по журналу было видно, каким путём программа ходит в сеть
        if ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"].iter().any(|n| std::env::var_os(n).is_some_and(|s| !s.is_empty())) {
            me.log("Сеть через системный прокси");
        }
        me
    }

    pub fn emit(&self, e: Event) {
        let _ = self.tx.send(e);
    }

    pub fn log(&self, text: impl AsRef<str>) {
        self.emit(Event::Log(format!("{}  {}", chrono::Local::now().format("%H:%M:%S"), crate::diagnostics::redact(text.as_ref()))));
    }

    pub fn progress(&self, text: impl Into<String>, v: f64) {
        self.emit(Event::Progress(text.into(), v as f32));
    }

    pub fn cfg(&self) -> store::Config {
        self.store.lock().unwrap().cfg.clone()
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
            self.emit(Event::Notice(Notice::Warning("Хранилище занято. Запусти задачу после окончания операции.".into())));
            return;
        };
        self.launch(files,job);
    }
    pub(crate) fn edit_model(&self,job:impl FnOnce(Engine)+Send+'static)->bool {
        let Some(files)=self.files.exclusive() else {
            self.emit(Event::Notice(Notice::Warning("Модель сейчас используется. Повтори после завершения обработки или записи.".into())));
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
                e.log("Задача упала с ошибкой, подробности не сохранились");
            }
            if e.busy.fetch_sub(1, Ordering::SeqCst) == 1 {
                if e.stopped() {
                    e.progress("Остановлено", 0.0);
                }
                e.emit(Event::Busy(false));
            }
        });
    }

    /// Останавливает разбор записей, YouTube и сбор клипов. Слежение за эфиром не трогает.
    pub fn cancel(&self) {
        if self.is_busy() {
            self.stop.store(true, Ordering::SeqCst);
            self.log("Останавливаю текущую задачу…");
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
                Err(e) => self.log(format!("Описание осталось в библиотеке. Файл TXT не записан. {}",store::disk_hint(&e))),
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
            let remedy=if recoverable {"При следующем запуске попробую добавить его снова."}
                else {"Добавь файл вручную, когда папка станет доступна."};
            format!("Клип не добавлен в библиотеку. {} {remedy} Видео сохранено в «{file}».",store::disk_hint(&e))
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
        if crate::store::neural() && self.cfg().speech_title && !matches!(c.source.as_str(), "Клип зрителей" | "Подборка" | "Поиск по тексту") && !c.edited() && !c.is_slice() && (crate::subs::have_model("Точнее") || crate::subs::have_model("Быстро")) {
            self.title_queue(c);
        }
    }

    /// Очередь названий по речи: сначала быстрая модель для всех новых клипов (секунды),
    /// потом точная проходит их ещё раз в фоне. Один поток на всё: модели не делят процессор.
    fn title_queue(&self, c: Clip) {
        use std::collections::VecDeque;
        static QUEUE: Mutex<(VecDeque<Clip>, VecDeque<(Clip, String)>, bool)> = Mutex::new((VecDeque::new(), VecDeque::new(), false));
        let Some(files)=self.files.processing() else { return };
        let mut q = QUEUE.lock().unwrap();
        q.0.push_back(c);
        if q.2 {
            return;
        }
        q.2 = true;
        drop(q);
        let e = self.clone();
        std::thread::spawn(move || loop {
            let _files=&files;
            let job = {
                let mut q = QUEUE.lock().unwrap();
                if let Some(c) = q.0.pop_front() {
                    Some((c, None))
                } else if let Some((c, fast)) = q.1.pop_front() {
                    Some((c, Some(fast)))
                } else {
                    q.2 = false;
                    None
                }
            };
            let Some((c, fast)) = job else { return };
            match fast {
                // первый проход: быстрая модель, если есть; точную ставим в очередь следом
                None if c.rest.contains_key("speech_fast") => {
                    if crate::subs::have_model("Точнее") {
                        let t = c.title.clone();
                        QUEUE.lock().unwrap().1.push_back((c, t));
                    }
                }
                None => {
                    let quick = crate::subs::have_model("Быстро");
                    let acc = crate::subs::have_model("Точнее");
                    let got = if quick { e.speech_title(&c, "Быстро", None) } else { None };
                    if acc {
                        QUEUE.lock().unwrap().1.push_back((c, got.unwrap_or_default()));
                    }
                }
                // второй проход: точная модель меняет название, только если его не трогали после быстрого
                Some(fast) => {
                    e.speech_title(&c, "Точнее", Some(&fast));
                }
            }
        });
    }

    /// Ставит клипу название по речи моделью `q`. `only_if` – менять, только если сейчас стоит это название
    /// (пустое – если быстрого прохода не было: тогда только если название ещё исходное).
    fn speech_title(&self, c: &Clip, q: &str, only_if: Option<&str>) -> Option<String> {
        let file = if !c.src.is_empty() && Path::new(&c.src).is_file() { c.src.clone() } else { c.files.first().cloned().unwrap_or_default() };
        if file.is_empty() {
            return None;
        }
        static NEVER: AtomicBool = AtomicBool::new(false);
        let words = crate::subs::transcribe(&file, 0.0, c.duration.max(1.0), q, "auto", &NEVER, &|_| {}).ok()?;
        let title = crate::subs::title_from(&words)?;
        {
            let mut s = self.store.lock().unwrap();
            let k = s.clips.iter_mut().find(|k| k.id == c.id)?;
            let expect = match only_if {
                Some(f) if !f.is_empty() => f.to_string(),
                _ => c.title.clone(),
            };
            // человек уже переименовал клип: его название главнее
            if k.title != expect {
                return None;
            }
            // описание начинается с названия: меняем и его, если человек его ещё не трогал
            if k.desc.starts_with(&k.title) {
                k.desc = format!("{title}{}", &k.desc[k.title.len()..]);
                for f in &k.files {
                    let path = Path::new(f).with_extension("txt");
                    // Preserve notes and older unknown sidecars rather than deriving ownership.
                    let _ = store::write_description(&path, &k.desc);
                }
            }
            k.title = title.clone();
            if let Err(err)=s.save_catalog() {
                drop(s);
                self.log(format!("Заголовок не сохранился на диске. {}",store::disk_hint(&err)));
            }
        }
        self.emit(Event::Clips);
        Some(title)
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

    /// Сохраняет клип в выбранном формате и исходник для редактора. Возвращает (файлы, исходник).
    pub fn save_clip(&self, src: &str, base: &Path, start: Option<f64>, dur: Option<f64>) -> Result<(Vec<String>, String), String> {
        Self::save_clip_with_config(&self.cfg(), src, base, (start, dur), Some(&self.stop))
    }

    pub(crate) fn save_clip_with_config(cfg: &store::Config, src: &str, base: &Path, trim: (Option<f64>, Option<f64>), stop: Option<&AtomicBool>) -> Result<(Vec<String>, String), String> {
        let fmt = if cfg.format == "vertical" { "both" } else { cfg.format.as_str() };
        let files = ff::make_clip(src, base, fmt, trim, &cfg.vertical_mode, stop)?;
        let horiz = format!("{}.mp4", base.to_string_lossy());
        if cfg.format == "vertical" {
            let keep = base.parent().unwrap_or(Path::new(".")).join("исходники");
            let _ = std::fs::create_dir_all(&keep);
            let moved = keep.join(base.file_name().map(|n| format!("{}.mp4", n.to_string_lossy())).unwrap_or_default());
            let source = if std::fs::hard_link(&horiz, &moved).is_ok() {
                let _ = std::fs::remove_file(&horiz);
                moved.to_string_lossy().into_owned()
            } else { horiz.clone() };
            return Ok((files.into_iter().filter(|f| *f != horiz).collect(), source));
        }
        Ok((files, horiz))
    }

    pub fn write_desc(files: &[String], desc: &str) {
        for f in files {
            if let Err(err) = store::write_description(&Path::new(f).with_extension("txt"), desc) {
                crate::diagnostics::record(format_args!("Описание клипа не сохранено. {}", store::disk_hint(&err)));
            }
        }
    }

    // ----- эфир -----

    pub fn sync_watchers(&self) {
        self.poke.store(true, Ordering::SeqCst);
        let cfg = self.cfg();
        let wanted: HashSet<String> = cfg.streamers.iter().filter(|s| s.watch).map(|s| s.login.clone()).collect();
        let mut w = self.watchers.lock().unwrap();
        w.retain(|login, flag| {
            if wanted.contains(login) {
                true
            } else {
                flag.store(true, Ordering::SeqCst);
                false
            }
        });
        for s in cfg.streamers.iter().filter(|s| s.watch) {
            if !w.contains_key(&s.login) {
                let flag = Arc::new(AtomicBool::new(false));
                w.insert(s.login.clone(), flag.clone());
                let e = self.clone();
                let s = s.clone();
                std::thread::spawn(move || watcher(e, s, flag));
            }
        }
    }

    /// Раз в минуту узнаёт, кто в эфире, у стримеров без слежения: точка и зрители в списке видны всегда.
    pub fn status_poller(&self) {
        let e = self.clone();
        std::thread::spawn(move || loop {
            let idle: Vec<String> = e.cfg().streamers.iter().filter(|s| !s.watch).map(|s| s.login.clone()).collect();
            for login in idle {
                if let Ok(Some(u)) = twitch::user_info(&login) {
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
        self.stop.store(false,Ordering::Release);
        self.status.lock().unwrap().retain(|_,s| !s.rec);
        self.sync_watchers();
    }

    pub fn stop_all(&self) {
        self.shutdown.store(true,Ordering::Release);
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

    // ----- готовые клипы -----

    pub fn fetch_ready(&self, logins: Vec<String>) {
        self.start(move |e| e.ready_job(logins));
    }

    fn ready_job(&self, logins: Vec<String>) {
        let cfg = self.cfg();
        // сервер клипов уже не ответил у прошлого стримера: следующего проверяем одним клипом, а не всем списком
        let mut down: Option<String> = None;
        let all = logins.len();
        for (li, login) in logins.into_iter().enumerate() {
            if self.stopped() {
                return;
            }
            self.progress(format!("{login}: ищу самые просматриваемые клипы"), 0.0);
            let clips = match twitch::top_clips(&login, &cfg.ready_period, cfg.ready_top) {
                Ok(c) => c,
                Err(err) => {
                    self.log(format!("{login}: не получилось собрать клипы зрителей ({err})"));
                    continue;
                }
            };
            let known: HashSet<String> = self.store.lock().unwrap().clips.iter().map(|c| c.slug.clone()).collect();
            let clips: Vec<_> = clips.into_iter().filter(|c| !known.contains(&c.slug)).collect();
            if clips.is_empty() {
                self.log(format!("{login}: новых клипов зрителей нет"));
                continue;
            }
            let work = store::tmp_dir().join("ready").join(&login);
            let _ = std::fs::remove_dir_all(&work);
            let _ = std::fs::create_dir_all(&work);
            let mut scored = vec![];
            let total = clips.len();
            // сетевые сбои подряд: род причины и (название клипа, причина); строки о них пишем, только если дело не в сервере
            let mut streak_key = String::new();
            let mut held: Vec<(String, String)> = vec![];
            let mut gave_up = false;
            for (i, c) in clips.into_iter().enumerate() {
                if self.stopped() {
                    // остановили посреди сбора: скачанное во временной папке больше не нужно
                    let _ = std::fs::remove_dir_all(&work);
                    return;
                }
                self.progress(format!("{login}: смотрю клип {} из {total}", i + 1), 0.95 * i as f64 / total as f64);
                let slug: String = c.slug.chars().take(40).collect();
                let path = work.join(format!("{}.mp4", store::safe_name(&slug)));
                let dl = twitch::clip_download_url_q(&c.slug, cfg.ready_quality).and_then(|u| twitch::download(&u, &path, Some(&self.stop), |_| {}));
                if let Err(err) = dl {
                    if self.stopped() {
                        continue;
                    }
                    let title: String = c.title.chars().take(30).collect();
                    let Some(short) = net_fail(&err) else {
                        self.log(format!("{login}: клип «{title}» не скачался ({err})"));
                        continue;
                    };
                    let key = net_key(&short);
                    if streak_key != key {
                        for (t, why) in held.drain(..) {
                            self.log(format!("{login}: клип «{t}» не скачался ({why})"));
                        }
                        streak_key = key;
                    }
                    held.push((title, short.clone()));
                    if down.is_some() {
                        // второй стример подряд с той же бедой: дальше ждать нечего
                        let left = all - li - 1;
                        let tail = if left > 0 { format!(" Остальных стримеров ({left}) пропускаю.") } else { String::new() };
                        self.log(format!("{login}: клипы зрителей по-прежнему не скачиваются ({short}). Остановил.{tail}"));
                        let _ = std::fs::remove_dir_all(&work);
                        self.progress("Клипы зрителей не скачались: сервер клипов недоступен", 0.0);
                        return;
                    }
                    if held.len() >= 3 {
                        self.log(format!("{login}: клипы зрителей не скачиваются, сервер клипов недоступен ({short}). Остановил, чтобы не ждать впустую. {}.", crate::twitch::net_hint()));
                        down = Some(short);
                        gave_up = true;
                        break;
                    }
                    continue;
                }
                // скачалось: сервер жив, прежние сбои были случайными
                down = None;
                for (t, why) in held.drain(..) {
                    self.log(format!("{login}: клип «{t}» не скачался ({why})"));
                }
                let lv = ff::levels(&path.to_string_lossy(), None, None, Some(&self.stop), |_| {});
                let age = chrono::DateTime::parse_from_rfc3339(&c.created)
                    .map(|t| (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_seconds() as f64 / 3600.0)
                    .unwrap_or(24.0);
                let (sc, why) = score::score_ready_clip(c.views, age, c.duration, &c.title, &c.stream_title, &lv);
                scored.push((sc, why, c, path));
            }
            if !gave_up {
                for (t, why) in held.drain(..) {
                    self.log(format!("{login}: клип «{t}» не скачался ({why})"));
                }
            }
            if self.stopped() {
                let _ = std::fs::remove_dir_all(&work);
                return;
            }
            if gave_up && scored.is_empty() {
                let _ = std::fs::remove_dir_all(&work);
                continue;
            }
            scored.sort_by(|a, b| b.0.cmp(&a.0));
            let mut kept = 0;
            let n = scored.len();
            let want = scored.iter().filter(|s| s.0 >= cfg.ready_min as i32).count().min(cfg.ready_keep as usize);
            for (sc, why, c, path) in scored {
                if kept >= cfg.ready_keep as usize || sc < cfg.ready_min as i32 {
                    continue;
                }
                // «Стоп» во время сохранения: уже сохранённые клипы остаются, остальные не делаем
                if self.stopped() {
                    break;
                }
                self.progress(format!("{login}: сохраняю клип {} из {want}", kept + 1), 0.95 + 0.05 * kept as f64 / want.max(1) as f64);
                let tag = format!("{}_{sc}", crate::kick::file_tag(&c.created, &c.slug));
                match self.save_clip(&path.to_string_lossy(), &self.out_base("Клипы", &login, &store::safe_name(&tag)), None, None) {
                    Ok((files, src)) => {
                        let desc = extra::describe(&login, &login, &c.game, &c.title, &c.slug);
                        let mut clip = Clip {
                            files,
                            src,
                            desc,
                            login: login.clone(),
                            source: "Клип зрителей".into(),
                            title: c.title.clone(),
                            duration: c.duration.round(),
                            score: sc,
                            why,
                            slug: c.slug.clone(),
                            url: c.url.clone(),
                            ..Default::default()
                        };
                        add_viewer_time(&mut clip,&c);
                        clip.rest.insert("views".into(), c.views.into());
                        if let Ok(meta) = path.metadata() { clip.rest.insert("download_bytes".into(), meta.len().into()); }
                        if let Err(error)=self.add_owned_clip(clip) {
                            self.log(&error);
                            self.progress(error,0.0);
                            let _=std::fs::remove_dir_all(&work);
                            return;
                        }
                        kept += 1;
                    }
                    Err(err) => self.log(format!("{login}: клип не сохранился ({err})")),
                }
            }
            let _ = std::fs::remove_dir_all(&work);
            if self.stopped() {
                self.log(format!("{login}: остановлено, клипов зрителей сохранено {kept}"));
                return;
            }
            self.log(format!("{login}: из {n} клипов зрителей оставил {kept} лучших"));
        }
        if down.is_some() {
            self.progress("Клипы зрителей не скачались: сервер клипов недоступен", 0.0);
        } else {
            self.progress("Готово", 1.0);
        }
    }

    /// Готовый клип Twitch по ссылке: скачивается и попадает в список, дальше его можно открыть в редакторе.
    pub fn add_twitch_clip(&self, slug: String) {
        self.start(move |e| e.clip_link_job(slug));
    }

    fn clip_link_job(&self, slug: String) {
        let site = crate::kick::clip_site(&slug);
        self.progress(format!("Клип {site}: узнаю, что это за клип"), 0.05);
        let info = match twitch::clip_info(&slug) {
            Ok(Some(c)) => c,
            Ok(None) => {
                self.log(format!("Клип {site}: такого клипа нет. Проверь ссылку."));
                self.progress("Клип не найден", 0.0);
                return;
            }
            Err(err) => {
                self.log(format!("Клип {site}: не получилось узнать про клип ({err})"));
                self.progress(format!("Не получилось: {err}"), 0.0);
                return;
            }
        };
        if self.store.lock().unwrap().clips.iter().any(|c| c.slug == info.0.slug) {
            self.log(format!("Клип «{}» уже есть в списке.", info.0.title.chars().take(40).collect::<String>()));
            self.progress("Этот клип уже в списке", 1.0);
            return;
        }
        let (c, login) = info;
        let work = store::tmp_dir().join("cliplink");
        let _ = std::fs::create_dir_all(&work);
        if self.stopped(){return;}
        let path=work.join(format!("{:032x}.mp4",rand::random::<u128>()));
        self.progress(format!("Клип {site}: скачиваю"), 0.1);
        let dl = twitch::clip_download_url(&c.slug).and_then(|u| twitch::download(&u, &path, Some(&self.stop), |p| self.progress(format!("Клип {site}: скачиваю {:.0}%", p * 100.0), 0.1 + 0.7 * p)));
        if let Err(err) = dl {
            let _=std::fs::remove_file(&path);
            self.log(format!("Клип {site}: не скачался ({err})"));
            self.progress(format!("Не скачался: {err}"), 0.0);
            return;
        }
        if self.stopped(){let _=std::fs::remove_file(&path);return;}
        self.progress(format!("Клип {site}: сохраняю"), 0.85);
        let tag = crate::kick::file_tag(&c.created, &c.slug);
        match Self::save_clip_with_config(&self.cfg(),&path.to_string_lossy(), &self.out_base("Клипы", &login, &store::safe_name(&tag)),(None,None),Some(&self.stop)) {
            Ok((files, src)) => {
                let desc = extra::describe(&login, &login, &c.game, &c.title, &c.slug);
                // клип по ссылке оценивается так же, как собранные клипы зрителей: раньше у него стоял ноль
                let lv = ff::levels(&src, None, None, Some(&self.stop), |_| {});
                let age = chrono::DateTime::parse_from_rfc3339(&c.created)
                    .map(|t| (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_seconds() as f64 / 3600.0)
                    .unwrap_or(24.0);
                let (sc, why) = score::score_ready_clip(c.views, age, c.duration, &c.title, &c.stream_title, &lv);
                let mut clip = Clip {
                    files,
                    src,
                    desc,
                    login: login.clone(),
                    source: "Клип зрителей".into(),
                    title: c.title.clone(),
                    duration: c.duration.round(),
                    score: sc,
                    why,
                    slug: c.slug.clone(),
                    url: c.url.clone(),
                    ..Default::default()
                };
                add_viewer_time(&mut clip,&c);
                clip.rest.insert("views".into(), c.views.into());
                if let Ok(meta) = path.metadata() { clip.rest.insert("download_bytes".into(), meta.len().into()); }
                if self.stopped(){
                    for f in clip.files.iter().chain(std::iter::once(&clip.src)){let _=std::fs::remove_file(f);}
                    let _=std::fs::remove_file(&path);
                    return;
                }
                match self.add_owned_clip(clip) {
                    Ok(_) => {
                        self.log(format!("{login}: клип «{}» добавлен по ссылке", c.title.chars().take(40).collect::<String>()));
                        self.progress("Клип добавлен, он в списке «Клипы»", 1.0);
                    }
                    Err(error) => { self.log(&error); self.progress(error,0.0); }
                }
            }
            Err(err) => {
                self.log(format!("Клип {site}: не сохранился ({err})"));
                self.progress(format!("Не сохранился: {err}"), 0.0);
            }
        }
        let _ = std::fs::remove_file(&path);
    }

    // ----- YouTube -----

    fn yt_job(&self, url: String, login: String, cfg: store::Config) {
        let analyzed_at = Instant::now();
        let tag = format!("{:016x}", rand::random::<u64>());
        let work = store::tmp_dir().join("yt").join(&tag);
        let _ = std::fs::create_dir_all(&work);
        let r = (|| -> Result<(), String> {
            self.progress("YouTube: проверяю ролик", 0.02);
            let info = extra::yt_info(&url)?;
            let who: String = if !login.is_empty() {
                login.clone()
            } else {
                let c: String = info.channel.chars().filter(|c| c.is_alphanumeric() || *c == '_').take(20).collect();
                if c.is_empty() { "youtube".into() } else { c }
            };
            self.log(format!("YouTube: разбираю «{}», {} мин", info.title.chars().take(50).collect::<String>(), info.length / 60));
            let mut chat: Option<Vec<u32>> = None;
            if let (true, Some(rect)) = (cfg.yt_chat, cfg.yt_chat_rect) {
                let low = extra::yt_video_low(&url, &work, &self.stop, |p| self.progress(format!("YouTube: скачиваю видео для чата {:.0}%", p * 100.0), p * 0.2))?;
                let n = info.length.max(1) as f64;
                let c = ff::chat_motion(&low.to_string_lossy(), rect, Some(&self.stop), |sec| {
                    if sec % 30 == 0 {
                        self.progress(format!("YouTube: смотрю чат на видео {:.0}%", sec as f64 / n * 100.0), 0.2 + 0.15 * sec as f64 / n);
                    }
                });
                if c.iter().filter(|v| **v > 0).count() < 20 {
                    self.log("YouTube: в выбранной области чат почти не двигается, ищу моменты по звуку");
                } else {
                    self.log("YouTube: чат на видео найден, учитываю его скорость");
                    chat = Some(c);
                }
            }
            if self.stopped() {
                return Err("остановлено".into());
            }
            if info.length as usize>crate::moments::track::MAX_SECONDS{return Err("Запись превышает 7 суток.".into());}
            let weights=&cfg.live_for(&who).weights;
            let mut events=vec![];
            let lv = if cfg.use_audio || chat.is_none() {
                let audio = extra::yt_audio(&url, &work, &self.stop, |p| self.progress(format!("YouTube: скачиваю звук {:.0}%", p * 100.0), 0.35 + p * 0.1))?;
                self.progress("YouTube: слушаю звук", 0.45);
                let (levels,detected)=crate::moments::track::local_audio(&audio.to_string_lossy(),self,weights,None,&|sec|{
                    self.progress("YouTube: анализ звука",0.45+0.05*(sec as f64/info.length.max(1) as f64).min(1.));
                });
                events=detected;
                Some(levels)
            } else { None };
            if self.stopped() {
                return Err("остановлено".into());
            }
            let zeros = chat.as_ref().map(|c| vec![0u32; c.len()]);
            let source=crate::transcript::Source::YouTube(url.clone());
            let mut map=crate::moments::track::Track::build(info.length as usize,lv.as_deref().unwrap_or_default(),&events,None);
            map.attach(&source,&who,false);
            map.automatic_save(self,&source);
            let moments = score::rank_recording(info.length as usize, chat.as_deref(), zeros.as_deref(), lv.as_deref(), cfg.sensitivity, cfg.min_score as i32, cfg.vod_top as usize, (cfg.pre as u64, cfg.post as u64, cfg.context),false,Some((&map,weights)))
                .into_iter().map(|(score,sec,why,_)|(score,sec,why)).collect::<Vec<_>>();
            if moments.is_empty() {
                self.log(format!("YouTube: моментов с оценкой от {} не нашлось", cfg.min_score));
            }
            let (pre, post) = (cfg.pre as u64, cfg.post as u64);
            let total = moments.len();
            // клипы качаются и пережимаются по три сразу: так в 2–3 раза быстрее, чем по одному
            let done = std::sync::atomic::AtomicUsize::new(0);
            let items: Vec<(usize, (i32, usize, String))> = moments.into_iter().enumerate().collect();
            // Каждая точная нарезка запускает собственный декодер и кодировщик.
            let workers = if cfg.quality <= 1080 && std::thread::available_parallelism().is_ok_and(|n| n.get() >= 16) { 2 } else { 1 };
            let refusal=std::sync::OnceLock::new();
            let made = extra::par_map(&items, workers, |(i, (sc, ev, why))| {
                if refusal.get().is_some() {return 0;}
                if self.stopped() {
                    return 0;
                }
                let (i, sc, ev) = (*i, *sc, *ev);
                let (start, len) = score::context_bounds(lv.as_deref(), ev, pre, post, 8, info.length as usize, cfg.context);
                let st = stamp(start);
                let part = work.join(format!("cut{i}.mp4"));
                let base = Self::output_base(&cfg, "YouTube", &who, &store::safe_name(&format!("yt{}_{tag}_{start:06}_{sc}", info.id)));
                let saved = extra::yt_cut(&url, start, len, &part, cfg.quality, &self.stop)
                    .and_then(|p| Self::save_clip_with_config(&cfg, &p.to_string_lossy(), &base, (None, None), Some(&self.stop)));
                let k = done.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                self.progress(format!("YouTube: обработано {k} из {total}"), 0.5 + 0.48 * k as f64 / total.max(1) as f64);
                match saved {
                    Ok((files, src)) => {
                        let desc = extra::describe(&who, if login.is_empty() { &info.channel } else { &login }, "", "", &format!("{}{start}", info.id));
                        let result=self.add_owned_clip(Clip {
                            files,
                            src,
                            desc,
                            login: who.clone(),
                            source: "YouTube".into(),
                            rest: serde_json::Map::from_iter([("moment_offset".into(), (ev as u64).into()), ("source_offset".into(), start.into()), ("source_length".into(), len.into()),
                                ("recording_duration".into(), info.length.into()), ("recording_quality".into(), cfg.quality.into())]),
                            title: format!("{} · {st}", info.title.chars().take(60).collect::<String>()),
                            duration: len as f64,
                            score: sc,
                            why: why.clone(),
                            url: info.url.clone(),
                            ..Default::default()
                        });
                        if let Err(error)=result {
                            let _=refusal.set(error);
                            return 0;
                        }
                        1
                    }
                    Err(err) => {
                        self.log(format!("YouTube: клип на {st} не вырезался ({err})"));
                        0
                    }
                }
            });
            if self.stopped() {
                return Err("остановлено".into());
            }
            if let Some(error)=refusal.into_inner(){return Err(error);}
            let total = made.iter().sum::<usize>();
            if total==0 && !items.is_empty() {return Err("Не удалось сохранить ни одного клипа. Подробности в журнале.".into());}
            self.log(format!("YouTube: ролик разобран, клипов {total}. Они во вкладке YouTube → «Клипы»."));
            if total > 0 || items.is_empty() { crate::logo::milestones::analyzed(analyzed_at.elapsed()); }
            self.progress("Готово", 1.0);
            Ok(())
        })();
        if let Err(err) = r {
            if !self.stopped() {
                self.log(format!("YouTube: не получилось разобрать ({err})"));
                self.progress(format!("Не получилось: {err}"), 0.0);
            }
        }
        let _ = std::fs::remove_dir_all(&work);
    }

    // ----- фильмы, сериалы, мультики -----

    fn movie_job(&self, src: String, cfg: store::Config, track: Option<usize>) {
        let analyzed_at = Instant::now();
        let work = store::tmp_dir().join("movie").join(format!("{:08x}", rand::random::<u32>()));
        let _ = std::fs::create_dir_all(&work);
        let is_url = src.starts_with("http");
        let track = track.filter(|_| !is_url);
        let r = (|| -> Result<(), String> {
            // 1. откуда берём видео
            let (title, page, file) = if is_url {
                self.progress("Фильм: проверяю ссылку", 0.02);
                let info = extra::yt_info(&src).map_err(|e| format!("сайт не отдал видео ({e})"))?;
                self.log(format!("Фильм: «{}», {} мин", info.title.chars().take(60).collect::<String>(), info.length / 60));
                let f = extra::movie_low(&src, &work, &self.stop, |p| self.progress(format!("Фильм: скачиваю для разбора {:.0}%", p * 100.0), 0.02 + p * 0.3))?;
                (info.title, info.url, f)
            } else {
                let p = PathBuf::from(&src);
                if !p.exists() {
                    return Err("файл не найден".into());
                }
                let t = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                self.log(format!("Фильм: разбираю файл «{t}»"));
                (t, String::new(), p)
            };
            let original = crate::transcript::Source::FileOrUrl(src.clone());
            let identity = original.cache_id()?;
            let unchanged = || -> Result<(), String> {
                if original.cache_id().as_deref() == Ok(identity.as_str()) { Ok(()) }
                else { Err("Исходный файл изменился. Открой его заново и повтори анализ.".into()) }
            };
            let fs = file.to_string_lossy().to_string();
            let (dur, _, has_audio) = ff::probe_for_analysis(&fs, track)?;
            let length = dur.ceil() as usize;
            if dur < 4.0 {
                return Err("Для поиска моментов нужно хотя бы 4 секунды видео.".into());
            }
            if self.stopped() {
                return Err("остановлено".into());
            }
            // 2. звук и монтаж
            let n = length.max(1) as f64;
            let base = if is_url { 0.32 } else { 0.02 };
            self.progress("Фильм: слушаю звук", base);
            if length>crate::moments::track::MAX_SECONDS{return Err("Запись превышает 7 суток.".into());}
            let weights=&cfg.live.weights;
            let (lv,events) = if has_audio {
                crate::moments::track::local_audio(&fs,self,weights,track,&|sec| {
                    if sec % 60 == 0 {
                        self.progress(format!("Фильм: слушаю звук {:.0}%", sec as f64 / n * 100.0), base + 0.2 * sec as f64 / n);
                    }
                })
            } else { (vec![],vec![]) };
            if track.is_some() && lv.is_empty() && !self.stopped() {
                return Err("Не удалось прочитать выбранную звуковую дорожку.".into());
            }
            let mut map=crate::moments::track::Track::build(length,&lv,&events,None);
            unchanged()?;
            map.automatic_save_version(self, &original, &identity, track);
            if self.stopped() {
                return Err("остановлено".into());
            }
            self.progress("Фильм: смотрю монтаж", base + 0.2);
            let cuts = ff::scene_cuts(&fs, length, Some(&self.stop), |sec| {
                self.progress(format!("Фильм: смотрю монтаж {:.0}%", sec as f64 / n * 100.0), base + 0.2 + 0.25 * sec as f64 / n);
            });
            if self.stopped() {
                return Err("остановлено".into());
            }
            let moments = score::movie_rank(length, &cuts, &lv, cfg.sensitivity, cfg.min_score as i32, cfg.vod_top as usize,
                (cfg.pre as u64, cfg.post as u64, cfg.context),Some((&map,weights)));
            if moments.is_empty() {
                self.log(format!("Фильм: моментов с оценкой от {} не нашлось. Попробуй поднять чувствительность в настройках.", cfg.min_score));
            }
            // 3. вырезаем клипы
            let who: String = {
                let c: String = title.chars().filter(|c| c.is_alphanumeric() || *c == ' ').take(30).collect::<String>().trim().replace(' ', "_");
                if c.is_empty() { "film".into() } else { c }
            };
            let (pre, post) = (cfg.pre as u64, cfg.post as u64);
            let total = moments.len();
            let mut committed=0usize;
            let from = base + 0.45;
            let key = format!("{:08x}", rand::random::<u32>());
            for (i, (sc, ev, why)) in moments.into_iter().enumerate() {
                if self.stopped() {
                    return Err("остановлено".into());
                }
                unchanged()?;
                self.progress(format!("Фильм: вырезаю момент {} из {total}", i + 1), from + (1.0 - from) * i as f64 / total.max(1) as f64);
                let (start, len) = score::context_bounds(Some(lv.as_slice()), ev, pre, post, 8, length, cfg.context);
                let start = start.min((length as u64).saturating_sub(len));
                let st = stamp(start);
                let base_out = Self::output_base(&cfg, "Фильмы", &who, &format!("{key}_{start:06}_{sc}"));
                // по ссылке берём отрезок в хорошем качестве, если сайт отдаёт; иначе режем из того, что есть
                let mut cut: Option<PathBuf> = None;
                if is_url {
                    let part = work.join(format!("cut{i}.mp4"));
                    if let Ok(p) = extra::yt_cut(&src, start, len, &part, cfg.quality, &self.stop) {
                        cut = Some(p);
                    }
                }
                let saved = match &cut {
                    Some(p) => Self::save_clip_with_config(&cfg, &p.to_string_lossy(), &base_out, (None, None), Some(&self.stop)),
                    None => {
                        let part = work.join(format!("re{i}.mp4"));
                        let r = ff::cut_exact_on_track(&fs, start as f64, len as f64, &part, &self.stop, track);
                        if !ff::ok(&r) {
                            Err(ff::err_text(&r))
                        } else {
                            Self::save_clip_with_config(&cfg, &part.to_string_lossy(), &base_out, (None, None), Some(&self.stop))
                        }
                    }
                };
                match saved {
                    Ok((files, srcf)) => {
                        let desc = extra::tagged_description(&title, ["#фильм", "#нарезка", "#моменты"].map(String::from));
                        let mut clip = Clip {
                            files,
                            src: srcf,
                            desc,
                            login: who.clone(),
                            source: "Фильм".into(),
                            rest: serde_json::Map::from_iter([("moment_offset".into(), (ev as u64).into()), ("source_offset".into(), start.into()), ("source_length".into(), len.into()),
                                ("recording_duration".into(), dur.into()), ("recording_quality".into(), cfg.quality.into()),
                                ("source_path".into(), if is_url { String::new() } else { fs.clone() }.into())]),
                            title: format!("{} · {st}", title.chars().take(60).collect::<String>()),
                            duration: len as f64,
                            score: sc,
                            why,
                            url: page.clone(),
                            slug: format!("{key}{i}"),
                            ..Default::default()
                        };
                        clip.remember_source_audio(track);
                        self.add_owned_clip(clip)?;
                        committed+=1;
                    }
                    Err(err) => self.log(format!("Фильм: момент на {st} не вырезался ({err})")),
                }
            }
            if committed==0 && total>0 {return Err("Ни один момент не сохранился. Подробности в журнале.".into());}
            self.log(format!("Фильм: в «Клипы» добавлено {committed} из {total} моментов."));
            if !self.stopped() { crate::logo::milestones::analyzed(analyzed_at.elapsed()); }
            self.progress("Готово", 1.0);
            Ok(())
        })();
        if let Err(err) = r {
            if !self.stopped() {
                self.log(format!("Фильм: не получилось разобрать ({err})"));
                self.progress(format!("Не получилось: {err}"), 0.0);
            }
        }
        let _ = std::fs::remove_dir_all(&work);
    }

    /// Без длины части запускает поиск моментов. Настройки относятся только к этой работе.
    pub fn cut_recording(&self, source: RecordingSource, cfg: store::Config, part_seconds: Option<u32>) {
        self.cut_recording_on_track(source, cfg, part_seconds, None);
    }

    pub(crate) fn cut_recording_on_track(&self, source: RecordingSource, cfg: store::Config, part_seconds: Option<u32>, track: Option<usize>) {
        self.start(move |e| {
            if let Some(seconds) = part_seconds {
                e.slice_recording(source, &cfg, seconds);
                return;
            }
            match source {
                RecordingSource::Twitch(id) => e.vod_job(id, cfg),
                RecordingSource::YouTube(url) => e.yt_job(url, String::new(), cfg),
                RecordingSource::FileOrUrl(src) => e.movie_job(src, cfg, track),
            }
        });
    }

    pub(crate) fn slice_recording(&self, source: RecordingSource, cfg: &store::Config, seconds: u32) {
        let batch = format!("{:016x}", rand::random::<u64>());
        let work = store::tmp_dir().join("slice").join(&batch);
        let result = std::fs::create_dir_all(&work)
            .map_err(|err| err.to_string())
            .and_then(|_| self.slice_job(source, cfg, seconds.max(1), &batch, &work));
        if let Err(err) = &result {
            if !self.stopped() {
                self.log(format!("Нарезка: {err}"));
            }
        }
        let _ = std::fs::remove_dir_all(&work);
        self.emit(Event::SliceFinished(result));
    }

    fn slice_job(&self, source: RecordingSource, cfg: &store::Config, seconds: u32, batch: &str, work: &Path) -> Result<(usize, usize), String> {
        self.progress("Нарезка: открываю видео", 0.02);
        let download = |url: &str| {
            extra::download_video(url, work, cfg.quality, &self.stop, |p| {
                self.progress(format!("Нарезка: скачиваю видео {:.0}%", p * 100.0), 0.02 + p * 0.33);
            })
        };
        let (file, title, login, home, page) = match source {
            RecordingSource::Twitch(id) => {
                let info = twitch::vod_info(&id)?.ok_or("запись не найдена")?;
                let (video, _) = twitch::vod_urls(&id, cfg.quality)?;
                let video = video.ok_or("нет видеопотока")?;
                let file = work.join("source.mkv");
                self.progress(if crate::kick::is_vod(&id) { "Нарезка: скачиваю запись Kick" } else { "Нарезка: скачиваю запись Twitch" }, 0.05);
                let result = ff::run_stoppable(
                    &["-rw_timeout", ff::RW_TIMEOUT, "-user_agent", ff::UA, "-i", &video,
                      "-map", "0:v:0", "-map", "0:a:0?", "-c", "copy", &file.to_string_lossy()],
                    &self.stop, Duration::from_secs(4 * 60 * 60),
                );
                if !ff::ok(&result) {
                    return Err(ff::err_text(&result));
                }
                (file, info.title, info.login, "Клипы", twitch::vod_page(&id))
            }
            RecordingSource::YouTube(url) => {
                let info = extra::yt_info(&url)?;
                let file = download(&url)?;
                (file, info.title, info.channel, "YouTube", url)
            }
            RecordingSource::FileOrUrl(src) if src.starts_with("http") => {
                let info = extra::yt_info(&src)?;
                let file = download(&src)?;
                let title = info.title;
                let login = title.chars().take(30).collect();
                (file, title, login, "Фильмы", src)
            }
            RecordingSource::FileOrUrl(src) => {
                let file = PathBuf::from(src);
                let title = file.file_stem().and_then(|s| s.to_str()).unwrap_or("Видео").to_string();
                let login = title.chars().take(30).collect();
                (file, title, login, "Фильмы", String::new())
            }
        };
        let src = file.to_string_lossy();
        let duration = ff::video_duration_stoppable(&src, &self.stop);
        if duration <= 0.0 {
            return Err("не удалось определить длительность видео".into());
        }
        let total = slice_count(duration, seconds);
        let digits = total.to_string().len().max(2);
        let short_title: String = title.chars().take(70).collect();
        let login: String = login.chars().take(30).collect();
        let progress_start = if page.is_empty() { 0.02 } else { 0.35 };
        let vertical = matches!(cfg.format.as_str(), "vertical" | "both");
        let mut gpu = cfg.gpu_encode;
        let began = Instant::now();
        let mut copy = if cfg.format == "horizontal" {
            ff::SliceCopy::plan(&file, seconds, total, duration, &self.stop)
        } else { None };
        let mut saved = 0;
        for i in 0..total {
            if self.stopped() {
                break;
            }
            let (start, len) = slice_range(duration, seconds, i);
            let number = i + 1;
            let base = Self::output_base(cfg, "Нарезки", &login, &format!("{batch}_{number:0digits$}"));
            let horiz = if cfg.format == "vertical" {
                let keep = base.parent().unwrap_or(Path::new(".")).join("исходники");
                std::fs::create_dir_all(&keep).map_err(|e| e.to_string())?;
                keep.join(format!("{}.mp4", base.file_name().unwrap_or_default().to_string_lossy()))
            } else {
                PathBuf::from(format!("{}.mp4", base.display()))
            };
            let vert = PathBuf::from(format!("{}_9x16.mp4", base.display()));
            let mut last = 0.0_f64;
            let mut report = |fraction: f64| {
                last = last.max(fraction);
                let done = (start + last * len) / duration;
                let elapsed = began.elapsed().as_secs_f64();
                let eta = if elapsed >= 4.0 && done > 0.01 && done < 0.999 {
                    let left = (elapsed * (1.0 - done) / done).ceil() as u64;
                    format!(" · осталось ≈ {}:{:02}", left / 60, left % 60)
                } else { String::new() };
                self.progress(format!("Нарезка: часть {number} из {total} · {:.0}%{eta}", last * 100.0),
                    progress_start + (1.0 - progress_start) * done);
            };
            report(0.0);
            let was_gpu = gpu;
            let result = if copy.as_ref().is_some_and(|plan|
                plan.try_part(i, (start, len), &horiz, &self.stop, &mut report)) {
                Ok(())
            } else {
                if self.stopped() { break; }
                if copy.take().is_some() {
                    self.log("Нарезка: не удалось подтвердить точность копирования, продолжаю с перекодированием.");
                }
                ff::slice_exact(&src, (start, len), &horiz, vertical.then_some((&vert, cfg.vertical_mode.as_str())),
                    &mut gpu, &self.stop, &mut report)
            };
            if was_gpu && !gpu {
                self.log("Нарезка: аппаратный кодировщик не принял видео, продолжаю на процессоре.");
            }
            match result {
                Ok(()) => {
                    let src = horiz.to_string_lossy().into_owned();
                    let out_duration = ff::video_duration(&src);
                    if out_duration <= 0.0 || (vertical && ff::video_duration(&vert.to_string_lossy()) <= 0.0) {
                        let _ = std::fs::remove_file(&horiz);
                        let _ = std::fs::remove_file(&vert);
                        self.log(format!("Нарезка: в части {number} нет кадров видео"));
                        continue;
                    }
                    let mut files = vec![];
                    if vertical {
                        files.push(vert.to_string_lossy().into_owned());
                    }
                    if cfg.format != "vertical" {
                        files.push(src.clone());
                    }
                    report(1.0);
                    let part_title = format!("Часть {number:0digits$}/{total} · {short_title}");
                    self.add_owned_clip(Clip {
                        files,
                        src,
                        login: login.clone(),
                        source: "Нарезка".into(),
                        title: part_title.clone(),
                        desc: part_title,
                        duration: out_duration,
                        url: page.clone(),
                        rest: serde_json::Map::from_iter([
                            ("slice_batch".into(), batch.into()),
                            ("source_offset".into(), start.into()),
                            ("recording_duration".into(), duration.into()),
                            ("recording_quality".into(), cfg.quality.into()),
                            ("source_length".into(), len.into()),
                            ("source_path".into(), if page.is_empty() { file.to_string_lossy().into_owned() } else { String::new() }.into()),
                            ("movie".into(), (home == "Фильмы").into()),
                            ("home".into(), home.into()),
                        ]),
                        ..Default::default()
                    })?;
                    saved += 1;
                }
                Err(err) if !self.stopped() => self.log(format!("Нарезка: часть {number} не сохранилась ({err})")),
                Err(_) => break,
            }
        }
        let msg = format!("Нарезка: сохранено {saved} из {total} частей");
        self.log(&msg);
        Ok((saved, total))
    }

    // ----- запись стрима -----

    fn vod_job(&self, id: String, cfg: store::Config) {
        let analyzed_at = Instant::now();
        let batch = format!("{:016x}", rand::random::<u64>());
        let work = store::tmp_dir().join("vod").join(&batch);
        let r = (|| -> Result<(), String> {
            let info = twitch::vod_info(&id)?.ok_or("запись не найдена")?;
            let login = info.login.clone();
            let length = info.length as usize;
            if length == 0 { return Err("Не удалось определить длительность записи.".into()); }
            if length>crate::moments::track::MAX_SECONDS{return Err("Запись превышает 7 суток.".into());}
            if crate::kick::is_vod(&id) && !cfg.use_audio { return Err("Для записей Kick включи анализ громкости в настройках записей.".into()); }
            self.log(format!("{login}: разбираю запись «{}», {} мин", info.title.chars().take(50).collect::<String>(), length / 60));
            let (video_url, audio_url) = twitch::vod_urls(&id, cfg.quality)?;
            let video_url = video_url.ok_or("нет видеопотока")?;
            let done_chat = Arc::new(Mutex::new(0.0f64));
            let done_audio = Arc::new(Mutex::new(0.0f64));
            let show = {
                let (dc, da, e, login) = (done_chat.clone(), done_audio.clone(), self.clone(), login.clone());
                move || {
                    let (c, a) = (*dc.lock().unwrap(), *da.lock().unwrap());
                    let text = if a >= 1.0 && c < 1.0 {
                        let total=length.div_ceil(300);
                        format!("{login}: читаю чат Twitch · готово {} из {total} частей", (c*total as f64).round() as usize)
                    } else if c >= 1.0 {
                        format!("{login}: анализ звука {:.0}%", a * 100.0)
                    } else {
                        format!("{login}: слушаю звук {:.0}%, читаю чат {:.0}%", a * 100.0, c * 100.0)
                    };
                    e.progress(text, ((a+c)/2.).min(0.99));
                }
            };
            let weights=cfg.live_for(&login).weights;
            let chat_thread=if cfg.use_chat && !crate::kick::is_vod(&id) {
                let (e,id2,who,dc,show2)=(self.clone(),id.clone(),login.clone(),done_chat.clone(),show.clone());
                Some(std::thread::spawn(move || {
                    let result=crate::moments::track::chat(&id2,&who,length,&e.stop,|f|{
                        *dc.lock().unwrap()=f;
                        show2();
                    });
                    *dc.lock().unwrap()=1.;
                    if result.is_none() && !e.stopped(){e.log(format!("{who}: чат записи недоступен, использую другие сигналы"));}
                    result
                }))
            } else {
                *done_chat.lock().unwrap() = 1.0;
                None
            };
            let mut audio: Option<Vec<f64>> = None;
            let mut events=vec![];
            if let (true, Some(au)) = (cfg.use_audio, audio_url.as_ref().or(Some(&video_url))) {
                if let Some((levels,detected))=crate::moments::track::neural_scan(au,self,&weights,None,&|sec|{
                    *done_audio.lock().unwrap()=(sec as f64/length as f64).min(1.);
                    show();
                }){
                    audio=Some(levels);
                    events=detected;
                }else if !self.stopped(){
                let parts = if length > 1200 { 4 } else { 1 };
                let boundary = |index: usize| index * length / parts;
                let prog: Vec<AtomicUsize> = (0..parts).map(|_| AtomicUsize::new(0)).collect();
                let idx: Vec<usize> = (0..parts).collect();
                let chunks = extra::par_map(&idx, parts, |&i| {
                    ff::vod_levels(au, boundary(i) as f64, (boundary(i + 1) - boundary(i)) as f64, Some(&self.stop), |sec| {
                        prog[i].store(sec, Ordering::Relaxed);
                        if sec % 20 == 0 {
                            let s: usize = prog.iter().map(|p| p.load(Ordering::Relaxed)).sum();
                            *done_audio.lock().unwrap() = (s as f64 / length.max(1) as f64).min(1.0);
                            show();
                        }
                    })
                });
                let mut a = vec![];
                for (i, ch) in chunks.into_iter().enumerate() {
                    let want = boundary(i + 1) - boundary(i);
                    let mut ch = ch;
                    ch.resize(want, -90.0);
                    a.extend(ch);
                }
                if a.iter().any(|v| *v > -80.0) {
                    audio = Some(a);
                }
                }
            }
            *done_audio.lock().unwrap() = 1.0;
            show();
            let cr=chat_thread.and_then(|t|t.join().ok()).flatten();
            if self.stopped() {return Err("остановлено".into());}
            self.progress(format!("{login}: оцениваю найденные моменты…"),0.99);
            let source=crate::transcript::Source::Twitch(id.clone());
            let mut map=crate::moments::track::Track::build(length,audio.as_deref().unwrap_or_default(),&events,cr.as_ref());
            map.attach(&source,&login,cfg.use_chat);
            map.automatic_save(self,&source);
            if !map.has_chat && !map.has_audio && !map.points.iter().any(|p|p.marks>0||p.clips>0) {
                return Err("нет ни чата, ни звука для разбора".into());
            }
            let moments = score::rank_recording(
                length,
                cr.as_ref().map(|x| x.accepted.as_slice()),
                cr.as_ref().map(|x| x.responses.as_slice()),
                audio.as_deref(),
                cfg.sensitivity,
                cfg.min_score as i32,
                cfg.vod_top as usize,
                (cfg.pre as u64, cfg.post as u64, cfg.context),
                true,Some((&map,&weights)),
            );
            let (pre, post) = (cfg.pre as u64, cfg.post as u64);
            let total = moments.len();
            if moments.is_empty() {
                self.log(format!("{login}: запись разобрана, моментов с оценкой от {} не нашлось", cfg.min_score));
            } else {
                self.log(format!("{login}: запись разобрана, найдено моментов: {total}. Вырезаю клипы"));
            }
            let _ = std::fs::create_dir_all(&work);
            let mut saved = 0usize;
            let mut fails: Vec<String> = vec![];
            for (i, (sc, ev, why, check)) in moments.into_iter().enumerate() {
                if self.stopped() {
                    return Err("остановлено".into());
                }
                self.progress(format!("{login}: вырезаю клип {} из {total}", i + 1), i as f64 / total as f64);
                let (start, len) = score::context_bounds(audio.as_deref(), ev, pre, post, 8, length, cfg.context);
                let st = stamp(start);
                let tag = format!("vod{}_{batch}_{start:06}_{sc}",store::safe_name(&id));
                // из сети режем сами во временный файл: так вырезку можно остановить и она не висит на оборванной связи
                let part = work.join(format!("cut{i}.mp4"));
                let ps = part.to_string_lossy().to_string();
                let cut = ff::cut_exact(&video_url, start as f64, len as f64, &part, &self.stop);
                if self.stopped() {
                    return Err("остановлено".into());
                }
                let made = if ff::ok(&cut) {
                    verify_vod_audio(check, &ps, (ev as u64).saturating_sub(start), len, &self.stop)
                        .and_then(|()| Self::save_clip_with_config(&cfg, &ps, &Self::output_base(&cfg, "Клипы", &login, &tag), (None, None), Some(&self.stop)))
                } else {
                    Err(format!("ffmpeg не смог вырезать клип: {}", ff::err_text(&cut)))
                };
                let _ = std::fs::remove_file(&part);
                match made {
                    Ok((files, src)) => {
                        let desc = extra::describe(&login, &info.name, "", "", &tag);
                        self.add_owned_clip(Clip {
                            files,
                            src,
                            desc,
                            login: login.clone(),
                            source: "Запись стрима".into(),
                            rest: serde_json::Map::from_iter([("moment_offset".into(), (ev as u64).into()), ("source_offset".into(), start.into()), ("source_length".into(), len.into()),
                                ("recording_duration".into(), info.length.into()), ("recording_quality".into(), cfg.quality.into())]),
                            url: twitch::vod_page(&id),
                            title: format!("{} · {st}", info.title.chars().take(60).collect::<String>()),
                            duration: len as f64,
                            score: sc,
                            why,
                            ..Default::default()
                        })?;
                        saved+=1;
                    }
                    Err(err) => {
                        self.log(format!("{login}: клип на {st} не вырезался ({err})"));
                        fails.push(err);
                    }
                }
            }
            if total > 0 {
                if saved > 0 {
                    self.log(format!("{login}: сохранено клипов: {saved} из {total}"));
                } else if fails.iter().all(|f| same_key(f) == same_key(&fails[0])) {
                    // причина одна на всех: повторяем её в итоге, чтобы не искать по строкам выше
                    let why: String = fails.first().map(|f| f.chars().take(200).collect()).unwrap_or_default();
                    self.log(format!("{login}: ни один клип из {total} не сохранился ({why})"));
                } else {
                    self.log(format!("{login}: ни один клип из {total} не сохранился, причины разные — они в строках выше"));
                }
            }
            if total > 0 && saved == 0 {
                self.progress("Клипы из записи не сохранились, причина в журнале", 0.0);
            } else {
                if !self.stopped() { crate::logo::milestones::analyzed(analyzed_at.elapsed()); }
                self.progress("Готово", 1.0);
            }
            Ok(())
        })();
        if let Err(err) = r {
            if !self.stopped() {
                self.log(format!("Запись {id}: не получилось разобрать ({err})"));
                self.progress(format!("Не получилось: {err}"), 0.0);
            }
        }
        let _ = std::fs::remove_dir_all(&work);
    }
}

// ---------- слежение за одним стримером ----------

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

fn add_viewer_time(clip:&mut Clip, info:&twitch::TopClip) {
    if let Some(offset)=info.offset {
        clip.rest.insert("source_offset".into(),offset.into());
    } else if let Some(time)=twitch::timestamp(&info.created)
        .and_then(|s|chrono::DateTime::from_timestamp(s as i64,0)) {
        clip.rest.insert("clip_clock".into(),time.with_timezone(&chrono::Local).format("%H:%M:%S").to_string().into());
    }
}
/// Столько секунд ждём новый кусок видео, прежде чем считать, что эфир не идёт.
const STALL: f64 = 40.0;
/// Сессия короче этого не считается удачной: паузы между попытками после неё не сбрасываются.
const SETTLED: f64 = 60.0;

/// Чем закончилась сессия слежения.
enum End {
    /// слежение выключили или программа закрывается
    Stopped,
    /// стример закончил эфир
    Offline,
    /// видео не пришло или оборвалось: причина и сколько секунд оно шло
    Dead(String, f64),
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
                    e.log(format!("{login}: в эфире, подключаюсь к видео"));
                }
                let end = session(&e, &info, &flag, fails > 0);
                // (причина, полный текст для первого раза)
                let bad: Option<(String, String)> = match end {
                    Ok(End::Stopped) | Ok(End::Offline) => None,
                    Ok(End::Dead(why, lived)) if lived >= SETTLED => {
                        e.log(format!("{login}: видео эфира оборвалось ({why}). Подключаюсь снова…"));
                        None
                    }
                    Ok(End::Dead(why, lived)) if lived > 0.0 => {
                        let text = format!("{login}: видео эфира обрывается через {lived:.0} с ({why}). Пробую снова…");
                        Some((why, text))
                    }
                    Ok(End::Dead(why, _)) => {
                        let text = format!("{login}: видео эфира не идёт ({why}). Похоже, сервер эфира не пускает провайдер или антивирус — попробуй VPN. Пробую снова…");
                        Some((why, text))
                    }
                    Err(err) => {
                        let text = format!("{login}: не получилось подключиться к эфиру ({err}). Пробую снова…");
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
                            Some(false) => e.log(format!("{login}: видео эфира всё ещё не идёт ({why}), попыток: {fails}. Пробую дальше…")),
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
            Err(err) => {
                match ask.due(&err) {
                    Some(true) => e.log(format!("{login}: не получилось узнать, идёт ли эфир ({err}). Проверяю снова каждые 45 секунд")),
                    Some(false) => e.log(format!("{login}: всё ещё не получается узнать, идёт ли эфир ({err})")),
                    None => {}
                }
                sleep_or_stop(&flag, 45.0);
            }
        }
    }
    if !e.shutdown.load(Ordering::Acquire) {
        e.set_status(&login, |st| st.rec = false);
    }
}

fn chat_label(enabled:bool, yt:bool, blocked:bool, online:bool)->Option<&'static str> {
    if !enabled || yt {None}
    else if blocked {Some("чат отключён из-за прокси")}
    else if online {Some("чат подключён")}
    else {Some("чат не подключён")}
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
    let cfg = e.cfg();
    let login = info.login.clone();
    let yt = crate::youtube_live::is(&login);
    let stream = if yt && !info.id.is_empty() { format!("yt:{}",info.id) } else { login.clone() };
    let (video,audio) = twitch::live_urls(&stream, cfg.quality)?;
    let video = video.ok_or("нет видеопотока")?;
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
    let mut rec=ff::spawn_logged(&args).map_err(|x|format!("ffmpeg не запустился ({x})"))?;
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
    let chat: Arc<Mutex<live::marks::Inbox>> = Default::default();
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
    let mut first_seg: Option<f64> = None;
    let mut last_seg = started;
    let mut said = false;
    let mut end: Option<End> = None;
    loop {
        let opts = e.store.lock().unwrap().cfg.live_for(&login).clone();
        let blocked=!yt && crate::proxy::configured();
        let listen=opts.use_chat || opts.viewer.enabled;
        chat.lock().unwrap().configure(&opts.viewer);
        reactions.configure(e,&login,&opts);
        let state=chat_label(listen,yt,blocked,connected.load(Ordering::Acquire));
        if state!=last_chat {
            e.set_status(&login,|s|s.chat=state);
            last_chat=state;
        }
        if listen && !blocked && chat_stop.is_none() {
            connected=Arc::new(AtomicBool::new(false));
            let online=connected.clone();
            let stop=Arc::new(AtomicBool::new(false));
            chat_stop=Some(stop.clone());
            let (c,user,account)=(chat.clone(),stream.clone(),info.id.clone());
            std::thread::spawn(move|| {
                let emotes = if yt {HashSet::new()} else { twitch::seventv_emotes(&account) };
                if stop.load(Ordering::Acquire) { return; }
                let active=stop.clone();
                twitch::live_chat_events(user,stop,online,move |author,text,moderator| {
                    if active.load(Ordering::Acquire){return;}
                    let at=now();
                    let reaction = score::is_reaction(text, &emotes);
                    c.lock().unwrap().push(at,author,text,moderator,reaction,true);
                });
            });
        } else if !listen || blocked {
            if let Some(stop)=chat_stop.take(){
                stop.store(true,Ordering::Release);
                connected=Arc::new(AtomicBool::new(false));
                *chat.lock().unwrap()=Default::default();
            }
        }
        std::thread::sleep(Duration::from_millis(450));
        let t=now();
        let exited=matches!(rec.try_wait(),Ok(Some(_)));
        if flag.load(Ordering::Acquire) { end=Some(End::Stopped); }
        if end.is_none() && (exited || t-last_seg>STALL || t-last_check>60.0) {
            last_check=t;
            match twitch::user_info(&login) {
                Ok(Some(st)) if st.live && (!yt || st.id==info.id) => {
                    e.set_status(&login,|s|{s.viewers=st.viewers;s.title=st.title;});
                }
                Ok(_) => end=Some(End::Offline),
                Err(_) => {}
            }
            if end.is_none() && (exited || t-last_seg>STALL) {
                let lines:Vec<String>=errs.lock().unwrap().iter().cloned().collect();
                let why=ff_reason(&lines).unwrap_or_else(|| if exited {"видеопоток закрыт".into()} else {format!("нет новых кадров {STALL:.0} с")});
                end=Some(End::Dead(why,first_seg.map_or(0.0,|f|last_seg-f)));
            }
        }
        if end.is_some() {
            if let Some(stop)=chat_stop.take(){stop.store(true,Ordering::Release);}
            if !exited { let _=rec.kill(); }
            let _=rec.wait();
            let mut active=e.recs.lock().unwrap();
            if active.get(&login)==Some(&rec.id()) { active.remove(&login); }
            drop(active);
            if matches!(end,Some(End::Stopped)) { break; }
        }
        let added=segs.update(buf,t,end.is_some());
        if !added.is_empty() {
            last_seg=t;
            if first_seg.is_none() {
                first_seg=Some(t);
                e.set_status(&login,|s|s.rec=true);
            }
        }
        if !said && first_seg.is_some_and(|f|!quiet || t-f>=SETTLED) {
            said=true;
            e.log(format!("{login}: видео эфира пошло, слежу"));
        }
        let (log_engine,log_login)=(e.clone(),login.clone());
        let heard=voice.tick(&segs,&dir,opts.command,opts.accurate,end.is_some(),flag,
            move |msg|log_engine.log(format!("{log_login}: {msg}")));
        pending.retain(|p| opts.accepts(p));
        for (at,word) in heard {
            if live::enqueue_command(&mut pending,&mut last_command,at,word,&opts) {
                last_moment=at.max(last_moment);
                e.log(format!("{login}: услышал «{}» в эфире, сохраняю момент",pending.last().and_then(|p|p.word.as_deref()).unwrap_or("клип")));
            }
        }
        if opts.use_audio {
            for seg in added {
                let at=segs.origin.unwrap_or(t)+seg.start;
                reactions.push(at,live::segment(buf,seg.index));
                let lv=ff::levels(&live::segment(buf,seg.index).to_string_lossy(),None,None,None,|_|{});
                for (i,&v) in lv.iter().enumerate() {
                    audio.push_back((at+(seg.end-seg.start)*i as f64/lv.len() as f64,v));
                }
                if let Some(hit)=audio_hit(&audio,at,opts.sensitivity) {
                    if t-last_moment>45.0 && t-last_sound>45.0 {
                        pending.push(Pending::new(hit,"звук",None,&opts));
                        last_sound=hit;
                    }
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
                Ok(()) if first=>e.log(format!("{login}: метка зрителей · {viewers} голосов")),
                Ok(())=>{},
                Err(err)=>e.log(format!("{login}: не удалось записать метку зрителей ({err})")),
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
            m.events=reactions.near(m.event);
            let Some(window)=segs.window(&m) else {
                e.log(format!("{login}: к моменту не успело поступить видео"));
                continue;
            };
            let work=match window.pin(buf) { Ok(w)=>w,Err(err)=>{e.log(format!("{login}: не удалось подготовить запись ({err})"));continue;} };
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
                    e2.log(format!("{}: не удалось сохранить момент ({why})",info2.login));
                }
                drop(work);
            }));
        }
        segs.trim(buf,KEEP);
        if end.is_some(){break;}
    }
    let end=end.unwrap_or(End::Stopped);
    if e.shutdown.load(Ordering::Acquire) {return Ok(end);}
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
    let thr = score::audio_threshold(sens);
    let hist: Vec<f64> = audio.iter().filter(|(t, v)| seg_time - 180.0 < *t && *t < seg_time && *v > -80.0).map(|x| x.1).collect();
    let fresh: Vec<(f64, f64)> = audio.iter().copied().filter(|(t, _)| *t >= seg_time).collect();
    if hist.len() < 30 || fresh.len() < 2 {
        return None;
    }
    let base = score::median(&hist);
    let best = (0..fresh.len() - 1).max_by(|a, b| (fresh[*a].1 + fresh[*a + 1].1).partial_cmp(&(fresh[*b].1 + fresh[*b + 1].1)).unwrap())?;
    let loud = (fresh[best].1 + fresh[best + 1].1) / 2.0;
    (loud > -40.0 && loud - base >= thr).then_some(fresh[best].0)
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
    audio[48].1=-5.;
    audio[54].1=-6.;
    assert_eq!(audio_over(&audio,50.),0.);
    audio[49].1=-19.;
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

fn permits_live_clip(previous: &store::Config, current: &store::Config, login: &str) -> bool {
    current.twitch_clips && !current.token.is_empty()
        && current.token == previous.token && current.token_client == previous.token_client
        && current.streamers.iter().any(|entry| entry.login == login && entry.watch)
}

#[test]
fn queued_publication_obeys_current_local_authorization() {
    let c = store::Config { twitch_clips: true, token: "synthetic".into(), ..Default::default() };
    let mut previous = c.clone();
    previous.streamers.push(Streamer { login: "test".into(), watch: true, ..Default::default() });
    assert!(permits_live_clip(&previous,&previous,"test"));
    assert!(!permits_live_clip(&previous,&c,"test"));
    let mut current = previous.clone();
    current.twitch_clips = false;
    assert!(!permits_live_clip(&previous,&current,"test"));
    current.twitch_clips = true;
    current.token.clear();
    assert!(!permits_live_clip(&previous,&current,"test"));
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
    if !opts.accepts(&m) { return Ok(()); }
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
        why=format!("Голосовая команда «{word}». {why}");
        format!("голос «{word}»")
    } else {
        if m.by!=live::marks::BY && sc < opts.min_score as i32 {
            e.log(format!("{login}: момент по сигналу «{}» получил {sc}, ниже порога, пропускаю",m.by));
            return Ok(());
        }
        m.by.to_owned()
    };
    use crate::studio_link::Route;
    let connection=crate::studio_link::generation();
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
        e.log(format!("{login}: отслеживание эфира завершено, запрос на Twitch не отправлен"));
        false
    } else if cfg.token.is_empty() || cfg.token_client.is_empty() {
        e.log(format!("{login}: для создания клипов подключи аккаунт Twitch в настройках эфира"));
        false
    } else if m.word.is_some() && age >= 57.0 {
        e.log(format!("{login}: голосовая команда обработана слишком поздно ({age:.0} с), клип только на ПК"));
        false
    } else { true };
    // Prepare the local video concurrently; slow disk/FFmpeg and recognition cannot
    // consume the live capture window. Local save does not rely on Twitch's reply.
    let materialized=std::sync::OnceLock::new();
    let allowed=|| {
        let current=e.cfg();
        !stop_session.load(Ordering::Acquire) && !e.shutdown.load(Ordering::Acquire)
            && crate::studio_link::generation()==connection
            && permits_live_clip(&cfg, &current, login)
            && current.live_for(login).accepts(&m)
            && (m.by != live::marks::BY || current.live_for(login).viewer == opts.viewer)
    };
    let publish = |speech: Option<&str>| {
        if !allowed() {
            e.log(format!("{login}: отслеживание остановлено или изменились настройки Twitch, запрос отменён"));
            return None;
        }
        let duration=(m.pre+m.post).min(60);
        let extra=(now()-m.due-6.0).max(0.0);
        let api=test_client.unwrap_or_else(twitch::ClipClient::new);
        match api.create(&cfg.token,&cfg.token_client,&info.id,Some(duration),speech,extra,allowed) {
            Ok(c)=>{
                e.log(format!("{login}: Twitch принял запрос, ожидаю подтверждения"));
                // Start GET polling immediately, not after transcription or encoding.
                let (engine,token,client,login)=(e.clone(),cfg.token.clone(),cfg.token_client.clone(),login.clone());
                Some(std::thread::spawn(move || {
                    match api.confirm(&token,&client,&c, || {
                        if engine.shutdown.load(Ordering::Acquire) { return false; }
                        let current=engine.cfg();
                        current.token==token && current.token_client==client
                    }) {
                        Ok(true)=>{engine.log(format!("{login}: клип подтверждён Twitch: {}",c.url));Some(c)}
                        Ok(false)=>{engine.log(format!("{login}: Twitch не подтвердил клип за 60 с; ссылка не добавлена."));None}
                        Err(reason)=>{engine.log(format!("{login}: не удалось подтвердить клип Twitch ({reason}); ссылка не добавлена."));None}
                    }
                }))
            }
            Err(x)=>{e.log(format!("{login}: ошибка запроса клипа Twitch ({x}). Сохраняю на компьютере."));None}
        }
    };
    let prepare=|| {
        let tmp=materialized.get_or_init(||window.materialize(work)).as_ref().ok()?;
        if !cfg.speech_title || !want_tw || !crate::subs::ready("Быстро") { return None; }
        let at=(m.event-window.start-12.0).clamp(0.0,window.len);
        crate::subs::transcribe_now(&tmp.to_string_lossy(),window.seek+at,window.seek+window.len,"Быстро","auto",&e.shutdown).ok().and_then(|w|crate::subs::title_from(&w))
    };
    let (speech,tw) = if !want_tw { (prepare(),None) }
    else {
        let budget=if cfg.speech_title { (54.0-age).clamp(0.0,2.0) } else {0.0};
        live_title(Duration::from_secs_f64(budget),prepare,publish)
    };
    // Always retain the confirmation job even if the local encoder fails; the
    // remote clip may legitimately succeed independently of the local copy.
    let local=(|| -> Result<String,String> {
    let tmp=materialized.into_inner().ok_or_else(||"подготовка видео не завершилась".to_string())??;
    let when=chrono::DateTime::from_timestamp(m.event as i64,0).map(|d|d.with_timezone(&chrono::Local)).unwrap_or_else(chrono::Local::now);
    let tag=format!("{}_{sc}_{:08x}",when.format("%Y%m%d_%H%M%S"),rand::random::<u32>());
    let base=e.out_base("Записи",login,&tag);
    let mut horiz=PathBuf::from(format!("{}.mp4",base.display()));
    if cfg.format=="vertical" {
        let keep=base.parent().unwrap_or(Path::new(".")).join("исходники");
        std::fs::create_dir_all(&keep).map_err(|e|e.to_string())?;
        horiz=keep.join(horiz.file_name().unwrap_or_default());
    }
    let vert=PathBuf::from(format!("{}_9x16.mp4",base.display()));
    let vertical=matches!(cfg.format.as_str(),"vertical"|"both");
    let mut gpu=cfg.gpu_encode;
    ff::slice_exact(&tmp.to_string_lossy(),(window.seek,window.len),&horiz,
        vertical.then_some((&vert,cfg.vertical_mode.as_str())),&mut gpu,&e.shutdown,|_|{})?;
    let src=horiz.to_string_lossy().into_owned();
    let dur=ff::video_duration(&src);
    if dur<=0.0 || (vertical && ff::video_duration(&vert.to_string_lossy())<=0.0) {
        let _=std::fs::remove_file(horiz);
        let _=std::fs::remove_file(vert);
        return Err("нет кадров в сохранённом фрагменте".into());
    }
    let mut files=Vec::new();
    if vertical {files.push(vert.to_string_lossy().into_owned());}
    if cfg.format!="vertical"{files.push(src.clone());}
    let desc=extra::describe(login,&info.name,&info.game,speech.as_deref().unwrap_or(""),&tag);
    let mut rest=serde_json::Map::new();
    rest.insert("moment_clock".into(),when.format("%H:%M:%S").to_string().into());
    rest.insert("moment_trigger".into(),signal.into());
    if m.viewers>0 {
        rest.insert("viewer_mark".into(),true.into());
        rest.insert("viewer_mark_id".into(),live::marks::Mark::key(login,m.event as u64).into());
        rest.insert("viewer_votes".into(),m.viewers.into());
    }
    if let Some(word)=m.word {rest.insert("voice_command".into(),word.into());}
    if speech.is_some(){rest.insert("speech_fast".into(),true.into());}
    let mut url=String::new();
    if yt {
        url=crate::youtube_live::channel_url(&format!("yt:{}",info.id));
    }
    if let Some(zero)=broadcast_start.filter(|&s|s>0 && (s as f64)<=window.start && (s as f64)<=m.event) {
        rest.insert("source_offset".into(),(window.start-zero as f64).into());
        rest.insert("source_length".into(),dur.into());
        rest.insert("moment_offset".into(),(m.event as u64-zero).into());
    }
    let title=speech.unwrap_or_else(|| format!("{} · {}",info.title.chars().take(60).collect::<String>(),when.format("%H:%M")));
    let id=format!("{:016x}",rand::random::<u64>());
    e.add_owned_clip(Clip{ id:id.clone(),files,src,desc,login:login.clone(),source:"Эфир".into(),title,rest,duration:dur,score:sc,why,url,
        ..Default::default() })?;
    // Votes can arrive while this clip is being rendered.
    if m.viewers>0 && let Some(mark)=live::marks::Mark::latest(login,m.event as u64){
        live::marks::update_clip(e,&mark);
    }
    e.log(format!("{login}: момент сохранён, {dur:.1} с · {sc} баллов"));
    Ok(id)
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
                        e.log(format!("Клип на Twitch создан. Ссылку не удалось записать на диск. {}",store::disk_hint(&err)));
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
    #[ignore = "Local recording with one known spoken command, FFmpeg and Parakeet"]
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
            format:"horizontal".into(),gpu_encode:false,twitch_clips:false,..Default::default() };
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
            format:"horizontal".into(),gpu_encode:false, ..Default::default() };
        let shared=Arc::new(Mutex::new(store::Store{cfg,clips:vec![]}));
        let engine=Engine::new(shared.clone(),crossbeam_channel::unbounded().0);
        let info=UserInfo{login:"test@kick".into(),title:"Эфир".into(),..Default::default()};
        let settings=live::Settings{command_pre:2,command_post:2,..Default::default()};
        for (i,(event,want)) in [(106.,4.),(111.5,2.5)].into_iter().enumerate() {
            let m=Pending::new(event,"по голосу",live::request("клипаните"),&settings);
            let win=segs.window(&m).unwrap();
            let work=win.pin(buf).unwrap();
            if i==1 { segs.trim(buf,0.0); }
            finish(&engine,m,&[],&[],&info,&work,win,None,true,&AtomicBool::new(false)).unwrap();
            let c=shared.lock().unwrap().clips[0].clone();
            assert!(c.moment_label().unwrap().contains("клипаните"));
            assert!((c.duration-want).abs()<0.12,"{} vs {want}",c.duration);
            println!("live capture {event} -> {:.3} s (expected {want}), command, audio {}",c.duration,ff::probe(&c.src).2);
            assert!(ff::probe(&c.src).2);
        }
    }
}
