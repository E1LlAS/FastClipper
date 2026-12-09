//! Слежение за эфирами, разбор записей, YouTube и готовых клипов. Всё в фоновых потоках, окну шлются события.
use crate::extra::{self, LiveRow};
use crate::ff;
use crate::score;
use crate::store::{self, Clip, Shared, Streamer};
use crate::twitch::{self, UserInfo, Vod};
use crossbeam_channel::Sender;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub enum Event {
    Say(String),
    Log(String),
    Progress(String, f32),
    Busy(bool),
    Clips,
    Status,
    Base,
    LiveFound(Vec<LiveRow>),
    Vods(String, Result<Vec<Vod>, String>),
    Added(Result<UserInfo, String>, bool),
    YtFound(Result<Vec<extra::YtVideo>, String>),
    YtFrame(Result<(PathBuf, u64), String>),
    Token(Result<Option<twitch::TokenInfo>, String>),
    Stock(Result<PathBuf, String>),
    Subs(Result<Vec<crate::subs::Word>, String>, String),
    SubsStep(String),
    Edited(Result<Clip, String>),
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
}

#[derive(Clone)]
pub struct Engine {
    pub store: Shared,
    pub tx: Sender<Event>,
    pub stop: Arc<AtomicBool>,
    pub busy: Arc<AtomicUsize>,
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
        .filter(|l| !l.contains("token=") && !l.contains("sig="))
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
            busy: Arc::new(AtomicUsize::new(0)),
            watchers: Default::default(),
            status: Default::default(),
            poke: Arc::new(AtomicBool::new(false)),
            recs: Default::default(),
        };
        // чтобы по журналу было видно, каким путём программа ходит в сеть
        if let Some(p) = ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"].iter().find_map(|n| std::env::var(n).ok().filter(|v| !v.is_empty())) {
            // в адресе прокси могут быть логин и пароль: в журнал только то, что после «@»
            me.log(format!("Сеть: через прокси из настроек Windows ({})", p.rsplit('@').next().unwrap_or("")));
        }
        me
    }

    pub fn emit(&self, e: Event) {
        let _ = self.tx.send(e);
    }

    pub fn log(&self, text: impl AsRef<str>) {
        self.emit(Event::Log(format!("{}  {}", chrono::Local::now().format("%H:%M:%S"), text.as_ref())));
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
        if self.busy.fetch_add(1, Ordering::SeqCst) == 0 {
            self.stop.store(false, Ordering::SeqCst);
        }
        self.emit(Event::Busy(true));
        let e = self.clone();
        std::thread::spawn(move || {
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

    pub fn add_clip(&self, c: Clip) {
        let c = self.store.lock().unwrap().add_clip(c);
        self.emit(Event::Clips);
        // название по речи: для клипов, которые режет сама программа; у клипов зрителей название дали люди.
        // Модель не качаем ради этого: если её ещё нет, остаётся прежнее название
        if self.cfg().speech_title && c.source != "Клип зрителей" && !c.edited() && (crate::subs::have_model("Точнее") || crate::subs::have_model("Быстро")) {
            self.title_queue(c);
        }
    }

    /// Очередь названий по речи: сначала быстрая модель для всех новых клипов (секунды),
    /// потом точная проходит их ещё раз в фоне. Один поток на всё: модели не делят процессор.
    fn title_queue(&self, c: Clip) {
        use std::collections::VecDeque;
        static QUEUE: Mutex<(VecDeque<Clip>, VecDeque<(Clip, String)>, bool)> = Mutex::new((VecDeque::new(), VecDeque::new(), false));
        let mut q = QUEUE.lock().unwrap();
        q.0.push_back(c);
        if q.2 {
            return;
        }
        q.2 = true;
        drop(q);
        let e = self.clone();
        std::thread::spawn(move || loop {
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
                    let _ = std::fs::write(Path::new(f).with_extension("txt"), &k.desc);
                }
            }
            k.title = title.clone();
            s.save();
        }
        self.emit(Event::Clips);
        Some(title)
    }

    /// Куда класть клип: общая папка / категория (Клипы, Записи, YouTube, Фильмы) / кто / файл.
    fn out_base(&self, cat: &str, login: &str, tag: &str) -> PathBuf {
        let folder = Path::new(&self.cfg().out_dir).join(cat).join(store::safe_name(login));
        let _ = std::fs::create_dir_all(&folder);
        folder.join(format!("{}_{}", store::safe_name(login), tag))
    }

    /// Сохраняет клип в выбранном формате и исходник для редактора. Возвращает (файлы, исходник).
    pub fn save_clip(&self, src: &str, base: &Path, start: Option<f64>, dur: Option<f64>) -> Result<(Vec<String>, String), String> {
        let cfg = self.cfg();
        let fmt = if cfg.format == "vertical" { "both" } else { cfg.format.as_str() };
        let files = ff::make_clip(src, base, fmt, start, dur, &cfg.vertical_mode)?;
        let horiz = format!("{}.mp4", base.to_string_lossy());
        if cfg.format == "vertical" {
            let keep = base.parent().unwrap_or(Path::new(".")).join("исходники");
            let _ = std::fs::create_dir_all(&keep);
            let moved = keep.join(base.file_name().map(|n| format!("{}.mp4", n.to_string_lossy())).unwrap_or_default());
            let _ = std::fs::rename(&horiz, &moved);
            return Ok((files.into_iter().filter(|f| *f != horiz).collect(), moved.to_string_lossy().into()));
        }
        Ok((files, horiz))
    }

    pub fn write_desc(files: &[String], desc: &str) {
        for f in files {
            let _ = std::fs::write(Path::new(f).with_extension("txt"), desc);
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

    pub fn stop_all(&self) {
        self.stop.store(true, Ordering::SeqCst);
        for f in self.watchers.lock().unwrap().values() {
            f.store(true, Ordering::SeqCst);
        }
        // запись эфира останавливаем сами и вместе с потомками
        let pids: Vec<u32> = self.recs.lock().unwrap().drain().map(|(_, pid)| pid).collect();
        for pid in pids {
            let mut c = std::process::Command::new("taskkill");
            ff::hide(&mut c);
            let _ = c.args(["/PID", &pid.to_string(), "/T", "/F"]).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
        }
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
                let (sc, why) = score::score_ready_clip(c.views, age, c.duration, &c.title, &c.stream_title, score::dynamics(&lv));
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
                        Self::write_desc(&files, &desc);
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
                        clip.rest.insert("views".into(), c.views.into());
                        self.add_clip(clip);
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
        let path = work.join(format!("{}.mp4", store::safe_name(&c.slug.chars().take(40).collect::<String>())));
        self.progress(format!("Клип {site}: скачиваю"), 0.1);
        let dl = twitch::clip_download_url(&c.slug).and_then(|u| twitch::download(&u, &path, Some(&self.stop), |p| self.progress(format!("Клип {site}: скачиваю {:.0}%", p * 100.0), 0.1 + 0.7 * p)));
        if let Err(err) = dl {
            self.log(format!("Клип {site}: не скачался ({err})"));
            self.progress(format!("Не скачался: {err}"), 0.0);
            return;
        }
        self.progress(format!("Клип {site}: сохраняю"), 0.85);
        let tag = crate::kick::file_tag(&c.created, &c.slug);
        match self.save_clip(&path.to_string_lossy(), &self.out_base("Клипы", &login, &store::safe_name(&tag)), None, None) {
            Ok((files, src)) => {
                let desc = extra::describe(&login, &login, &c.game, &c.title, &c.slug);
                Self::write_desc(&files, &desc);
                // клип по ссылке оценивается так же, как собранные клипы зрителей: раньше у него стоял ноль
                let lv = ff::levels(&src, None, None, Some(&self.stop), |_| {});
                let age = chrono::DateTime::parse_from_rfc3339(&c.created)
                    .map(|t| (chrono::Utc::now() - t.with_timezone(&chrono::Utc)).num_seconds() as f64 / 3600.0)
                    .unwrap_or(24.0);
                let (sc, why) = score::score_ready_clip(c.views, age, c.duration, &c.title, &c.stream_title, score::dynamics(&lv));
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
                clip.rest.insert("views".into(), c.views.into());
                self.add_clip(clip);
                self.log(format!("{login}: клип «{}» добавлен по ссылке", c.title.chars().take(40).collect::<String>()));
                self.progress("Клип добавлен, он в списке «Клипы»", 1.0);
            }
            Err(err) => {
                self.log(format!("Клип {site}: не сохранился ({err})"));
                self.progress(format!("Не сохранился: {err}"), 0.0);
            }
        }
        let _ = std::fs::remove_file(&path);
    }

    // ----- YouTube -----

    pub fn analyze_youtube(&self, url: String, login: String) {
        self.start(move |e| e.yt_job(url, login));
    }

    fn yt_job(&self, url: String, login: String) {
        let cfg = self.cfg();
        let work = store::tmp_dir().join("yt").join(format!("{:08x}", rand::random::<u32>()));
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
            let audio = extra::yt_audio(&url, &work, &self.stop, |p| self.progress(format!("YouTube: скачиваю звук {:.0}%", p * 100.0), 0.35 + p * 0.1))?;
            self.progress("YouTube: слушаю звук", 0.45);
            let lv = if cfg.use_audio || chat.is_none() { Some(ff::levels(&audio.to_string_lossy(), None, None, Some(&self.stop), |_| {})) } else { None };
            if self.stopped() {
                return Err("остановлено".into());
            }
            let zeros = chat.as_ref().map(|c| vec![0u32; c.len()]);
            let moments = score::find_moments(info.length as usize, chat.as_deref(), zeros.as_deref(), lv.as_deref(), cfg.sensitivity, cfg.min_score as i32, cfg.vod_top as usize);
            if moments.is_empty() {
                self.log(format!("YouTube: моментов с оценкой от {} не нашлось", cfg.min_score));
            }
            let (pre, post) = (cfg.pre as u64, cfg.post as u64);
            let total = moments.len();
            // клипы качаются и пережимаются по три сразу: так в 2–3 раза быстрее, чем по одному
            let done = std::sync::atomic::AtomicUsize::new(0);
            let items: Vec<(usize, (i32, usize, String))> = moments.into_iter().enumerate().collect();
            let made = extra::par_map(&items, 3, |(i, (sc, ev, why))| {
                if self.stopped() {
                    return 0;
                }
                let (i, sc, ev) = (*i, *sc, *ev);
                let (start, len) = score::context_bounds(lv.as_deref(), ev, pre, post, 8, info.length as usize, cfg.context);
                let st = stamp(start);
                let part = work.join(format!("cut{i}.mp4"));
                let saved = extra::yt_cut(&url, start, len, &part, cfg.quality, &self.stop)
                    .and_then(|p| self.save_clip(&p.to_string_lossy(), &self.out_base("YouTube", &who, &store::safe_name(&format!("yt{}_{start:06}_{sc}", info.id))), None, None));
                let k = done.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                self.progress(format!("YouTube: готово клипов {k} из {total}"), 0.5 + 0.5 * k as f64 / total.max(1) as f64);
                match saved {
                    Ok((files, src)) => {
                        let desc = extra::describe(&who, if login.is_empty() { &info.channel } else { &login }, "", "", &format!("{}{start}", info.id));
                        Self::write_desc(&files, &desc);
                        self.add_clip(Clip {
                            files,
                            src,
                            desc,
                            login: who.clone(),
                            source: "YouTube".into(),
                            title: format!("{} · {st}", info.title.chars().take(60).collect::<String>()),
                            duration: len as f64,
                            score: sc,
                            why: why.clone(),
                            url: info.url.clone(),
                            ..Default::default()
                        });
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
            let total = made.iter().sum::<usize>();
            self.log(format!("YouTube: ролик разобран, клипов {total}. Они во вкладке YouTube → «Готовые клипы»."));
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

    /// src: ссылка на страницу с видео (любой сайт, который понимает yt-dlp) или путь к файлу на компьютере.
    pub fn analyze_movie(&self, src: String) {
        self.start(move |e| e.movie_job(src));
    }

    fn movie_job(&self, src: String) {
        let cfg = self.cfg();
        let work = store::tmp_dir().join("movie").join(format!("{:08x}", rand::random::<u32>()));
        let _ = std::fs::create_dir_all(&work);
        let is_url = src.starts_with("http");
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
            let fs = file.to_string_lossy().to_string();
            let (dur, _, has_audio) = ff::probe(&fs);
            let length = dur as usize;
            if length < 60 {
                return Err("видео короче минуты, моменты искать не в чем".into());
            }
            if self.stopped() {
                return Err("остановлено".into());
            }
            // 2. звук и монтаж
            let n = length.max(1) as f64;
            let base = if is_url { 0.32 } else { 0.02 };
            self.progress("Фильм: слушаю звук", base);
            let lv = if has_audio {
                ff::levels(&fs, None, None, Some(&self.stop), |sec| {
                    if sec % 60 == 0 {
                        self.progress(format!("Фильм: слушаю звук {:.0}%", sec as f64 / n * 100.0), base + 0.2 * sec as f64 / n);
                    }
                })
            } else {
                vec![]
            };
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
            let moments = score::find_movie_moments(length, &cuts, &lv, cfg.sensitivity, cfg.min_score as i32, cfg.vod_top as usize);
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
            let from = base + 0.45;
            let key = format!("{:08x}", rand::random::<u32>());
            for (i, (sc, ev, why)) in moments.into_iter().enumerate() {
                if self.stopped() {
                    return Err("остановлено".into());
                }
                self.progress(format!("Фильм: вырезаю момент {} из {total}", i + 1), from + (1.0 - from) * i as f64 / total.max(1) as f64);
                let (start, len) = score::context_bounds(Some(lv.as_slice()), ev, pre, post, 8, length, cfg.context);
                let start = start.min((length as u64).saturating_sub(len));
                let st = stamp(start);
                let base_out = self.out_base("Фильмы", &who, &format!("{start:06}_{sc}"));
                // по ссылке берём отрезок в хорошем качестве, если сайт отдаёт; иначе режем из того, что есть
                let mut cut: Option<PathBuf> = None;
                if is_url {
                    let part = work.join(format!("cut{i}.mp4"));
                    if let Ok(p) = extra::yt_cut(&src, start, len, &part, cfg.quality, &self.stop) {
                        cut = Some(p);
                    }
                }
                let saved = match &cut {
                    Some(p) => self.save_clip(&p.to_string_lossy(), &base_out, None, None),
                    None => {
                        let part = work.join(format!("re{i}.mp4"));
                        let r = ff::run(&[
                            "-ss".to_string(), start.to_string(), "-t".into(), len.to_string(), "-i".into(), fs.clone(),
                            "-map".into(), "0:v:0".into(), "-map".into(), "0:a:0?".into(), "-c:v".into(), "libx264".into(),
                            "-preset".into(), "veryfast".into(), "-crf".into(), "18".into(), "-c:a".into(), "aac".into(),
                            "-b:a".into(), "192k".into(), "-movflags".into(), "+faststart".into(), part.to_string_lossy().to_string(),
                        ]);
                        if !ff::ok(&r) {
                            Err(ff::err_text(&r))
                        } else {
                            self.save_clip(&part.to_string_lossy(), &base_out, None, None)
                        }
                    }
                };
                match saved {
                    Ok((files, srcf)) => {
                        let desc = format!("{title}\n#фильм #нарезка #моменты");
                        Self::write_desc(&files, &desc);
                        self.add_clip(Clip {
                            files,
                            src: srcf,
                            desc,
                            login: who.clone(),
                            source: "Фильм".into(),
                            title: format!("{} · {st}", title.chars().take(60).collect::<String>()),
                            duration: len as f64,
                            score: sc,
                            why,
                            url: page.clone(),
                            slug: format!("{key}{i}"),
                            ..Default::default()
                        });
                    }
                    Err(err) => self.log(format!("Фильм: момент на {st} не вырезался ({err})")),
                }
            }
            self.log(format!("Фильм: разобран, моментов {total}. Они во вкладке «Клипы», правятся в редакторе."));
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

    // ----- база стримеров -----

    pub fn build_base(&self) {
        self.start(|e| {
            let mut logins: Vec<String> = extra::SEED.iter().map(|s| s.to_string()).collect();
            for s in e.cfg().streamers {
                if !logins.contains(&s.login) {
                    logins.push(s.login);
                }
            }
            let rows = extra::build_base(&logins, |p| e.progress(format!("Собираю базу стримеров {:.0}%", p * 100.0), p));
            if rows.is_empty() {
                e.log("База стримеров не собралась: Twitch не ответил");
                return;
            }
            store::save_base(&rows);
            e.log(format!("База стримеров обновлена: {} каналов", rows.len()));
            e.emit(Event::Base);
            e.progress("Готово", 1.0);
        });
    }

    /// Ищет, кто из базы и списка известных стримеров сейчас в эфире.
    pub fn add_live(&self, have: HashSet<String>) {
        self.start(move |e| {
            let mut logins: Vec<String> = store::load_base().into_iter().map(|r| r.login).collect();
            for s in extra::SEED {
                if !logins.iter().any(|l| l == s) {
                    logins.push(s.to_string());
                }
            }
            logins.retain(|l| !have.contains(l));
            let rows = extra::live_now(&logins, |p| e.progress(format!("Смотрю, кто в эфире {:.0}%", p * 100.0), p));
            e.emit(Event::LiveFound(rows));
            e.progress("Готово", 1.0);
        });
    }

    // ----- запись стрима -----

    pub fn analyze_vod(&self, id: String) {
        self.start(move |e| e.vod_job(id));
    }

    fn vod_job(&self, id: String) {
        let cfg = self.cfg();
        let work = store::tmp_dir().join("vod").join(format!("{:08x}", rand::random::<u32>()));
        let r = (|| -> Result<(), String> {
            let info = twitch::vod_info(&id)?.ok_or("запись не найдена")?;
            let login = info.login.clone();
            let length = info.length as usize;
            self.log(format!("{login}: разбираю запись «{}», {} мин", info.title.chars().take(50).collect::<String>(), length / 60));
            let (video_url, audio_url) = twitch::vod_urls(&id, cfg.quality)?;
            let video_url = video_url.ok_or("нет видеопотока")?;
            let done_chat = Arc::new(Mutex::new(0.0f64));
            let done_audio = Arc::new(Mutex::new(0.0f64));
            let show = {
                let (dc, da, e, login) = (done_chat.clone(), done_audio.clone(), self.clone(), login.clone());
                move || {
                    let (c, a) = (*dc.lock().unwrap(), *da.lock().unwrap());
                    e.progress(format!("{login}: слушаю звук {:.0}%, читаю чат {:.0}%", a * 100.0, c * 100.0), (a + c) / 2.0);
                }
            };
            let counts = Arc::new(Mutex::new(None::<(Vec<u32>, Vec<u32>)>));
            let mut chat_thread = None;
            if cfg.use_chat {
                let first = twitch::vod_chat_page(&id, 0).ok().flatten();
                let probe = match &first {
                    Some(p) if !p.is_empty() => first.clone(),
                    _ => twitch::vod_chat_page(&id, info.length / 2).ok().flatten(),
                };
                if probe.as_ref().is_none_or(|p| p.is_empty()) {
                    self.log(format!("{login}: чат этой записи недоступен, ищу моменты по звуку"));
                    *done_chat.lock().unwrap() = 1.0;
                } else {
                    *counts.lock().unwrap() = Some((vec![0; length + 2], vec![0; length + 2]));
                    let emotes = twitch::user_info(&login).ok().flatten().map(|u| twitch::seventv_emotes(&u.id)).unwrap_or_default();
                    let (e, id2, counts2, dc, show2) = (self.clone(), id.clone(), counts.clone(), done_chat.clone(), show.clone());
                    chat_thread = Some(std::thread::spawn(move || {
                        let ranges: Vec<(u64, u64)> = (0..length as u64).step_by(300).map(|a| (a, (a + 300).min(length as u64))).collect();
                        let nr = ranges.len().max(1);
                        let k = AtomicUsize::new(0);
                        extra::par_map(&ranges, 8, |rg| {
                            let msgs = twitch::vod_chat_range(&id2, rg.0, rg.1, &e.stop);
                            {
                                let mut g = counts2.lock().unwrap();
                                if let Some((c, rx)) = g.as_mut() {
                                    for (t, m) in msgs {
                                        let t = t as usize;
                                        if t <= length {
                                            c[t] += 1;
                                            if score::is_reaction(&m, &emotes) {
                                                rx[t] += 1;
                                            }
                                        }
                                    }
                                }
                            }
                            *dc.lock().unwrap() = (k.fetch_add(1, Ordering::SeqCst) + 1) as f64 / nr as f64;
                            show2();
                        });
                    }));
                }
            } else {
                *done_chat.lock().unwrap() = 1.0;
            }
            let mut audio: Option<Vec<f64>> = None;
            if let (true, Some(au)) = (cfg.use_audio, audio_url.as_ref()) {
                let parts = if length > 1200 { 4 } else { 1 };
                let size = length as f64 / parts as f64;
                let prog: Vec<AtomicUsize> = (0..parts).map(|_| AtomicUsize::new(0)).collect();
                let idx: Vec<usize> = (0..parts).collect();
                let chunks = extra::par_map(&idx, parts, |&i| {
                    ff::levels(au, Some(i as f64 * size), Some(size), Some(&self.stop), |sec| {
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
                    let want = ((i + 1) as f64 * size).round() as usize - (i as f64 * size).round() as usize;
                    let mut ch = ch;
                    ch.resize(want, -90.0);
                    a.extend(ch);
                }
                audio = Some(a);
            }
            *done_audio.lock().unwrap() = 1.0;
            if let Some(t) = chat_thread {
                let _ = t.join();
            }
            if self.stopped() {
                return Err("остановлено".into());
            }
            let mut cr = counts.lock().unwrap().take();
            if cr.as_ref().is_some_and(|(c, _)| c.iter().sum::<u32>() < 20) {
                cr = None;
            }
            if cr.is_none() && audio.as_ref().is_none_or(|a| a.is_empty()) {
                return Err("нет ни чата, ни звука для разбора".into());
            }
            let moments = score::find_moments(
                length,
                cr.as_ref().map(|x| x.0.as_slice()),
                cr.as_ref().map(|x| x.1.as_slice()),
                audio.as_deref(),
                cfg.sensitivity,
                cfg.min_score as i32,
                cfg.vod_top as usize,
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
            for (i, (sc, ev, why)) in moments.into_iter().enumerate() {
                if self.stopped() {
                    return Err("остановлено".into());
                }
                self.progress(format!("{login}: вырезаю клип {} из {total}", i + 1), i as f64 / total as f64);
                let (start, len) = score::context_bounds(audio.as_deref(), ev, pre, post, 8, length, cfg.context);
                let st = stamp(start);
                let tag = format!("vod{id}_{start:06}_{sc}");
                // из сети режем сами во временный файл: так вырезку можно остановить и она не висит на оборванной связи
                let part = work.join(format!("cut{i}.mp4"));
                let ps = part.to_string_lossy().to_string();
                let (ss, tt) = (format!("{start}"), format!("{len}"));
                let cut = ff::run_stoppable(
                    &["-ss", ss.as_str(), "-t", tt.as_str(), "-rw_timeout", ff::RW_TIMEOUT, "-user_agent", ff::UA, "-i", video_url.as_str(),
                      "-c", "copy", "-movflags", "+faststart", "-avoid_negative_ts", "make_zero", ps.as_str()],
                    &self.stop,
                    Duration::from_secs(600),
                );
                if self.stopped() {
                    return Err("остановлено".into());
                }
                let made = if ff::ok(&cut) {
                    self.save_clip(&ps, &self.out_base("Клипы", &login, &tag), None, None)
                } else {
                    Err(format!("ffmpeg не смог вырезать клип: {}", ff::err_text(&cut)))
                };
                let _ = std::fs::remove_file(&part);
                match made {
                    Ok((files, src)) => {
                        saved += 1;
                        let desc = extra::describe(&login, &info.name, "", "", &tag);
                        Self::write_desc(&files, &desc);
                        self.add_clip(Clip {
                            files,
                            src,
                            desc,
                            login: login.clone(),
                            source: "Запись стрима".into(),
                            title: format!("{} · {st}", info.title.chars().take(60).collect::<String>()),
                            duration: len as f64,
                            score: sc,
                            why,
                            ..Default::default()
                        });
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

const SEG: f64 = 4.0;
const KEEP: f64 = 240.0;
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

fn watcher(e: Engine, s: Streamer, flag: Arc<AtomicBool>) {
    let login = s.login.clone();
    // неудачные подключения к видео подряд: от них растёт пауза и реже пишется журнал
    let mut fails = 0u32;
    let mut rare = Rare::default();
    let mut ask = Rare::default();
    while !flag.load(Ordering::Relaxed) {
        match twitch::user_info(&login) {
            Ok(Some(info)) if info.live => {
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
    e.set_status(&login, |st| st.rec = false);
}

struct Pending {
    event: f64,
    due: f64,
    by: &'static str,
}

/// quiet: до этого подряд были неудачные подключения, и «слежу» пишем, только когда видео идёт уверенно.
fn session(e: &Engine, info: &UserInfo, flag: &Arc<AtomicBool>, quiet: bool) -> Result<End, String> {
    let cfg = e.cfg();
    let login = info.login.clone();
    // у каждой сессии своя папка: кусок прошлой сессии, который не удалился (был занят сборкой клипа),
    // новая сессия принимала за своё видео и потом писала ложное «видео не идёт»
    let live = store::tmp_dir().join("live");
    if let Ok(rd) = std::fs::read_dir(&live) {
        for d in rd.flatten() {
            let n = d.file_name().to_string_lossy().to_string();
            // у логинов Twitch бывают подчёркивания: «buster» не должен стереть папку «buster__x»
            if n == login || n.strip_prefix(&format!("{login}__")).is_some_and(|x| x.len() == 8 && x.chars().all(|c| c.is_ascii_hexdigit())) {
                let _ = std::fs::remove_dir_all(d.path());
            }
        }
    }
    let buf = live.join(format!("{login}__{:08x}", rand::random::<u32>()));
    std::fs::create_dir_all(&buf).map_err(|x| x.to_string())?;
    let (video, _) = twitch::live_urls(&login, cfg.quality)?;
    let video = video.ok_or("нет видеопотока")?;
    let pattern = buf.join("seg_%06d.ts");
    let mut rec = ff::spawn_logged(
        &["-rw_timeout", ff::RW_TIMEOUT, "-user_agent", ff::UA, "-i", &video, "-c", "copy", "-f", "segment", "-segment_time", &format!("{SEG}"), "-segment_format", "mpegts", &pattern.to_string_lossy()],
    )
    .map_err(|x| format!("ffmpeg не запустился: {x}"))?;
    e.recs.lock().unwrap().insert(login.clone(), rec.id());
    // последние строки ошибок ffmpeg: по ним объясняем, почему видео не идёт
    let errs: Arc<Mutex<VecDeque<String>>> = Default::default();
    if let Some(se) = rec.stderr.take() {
        let errs = errs.clone();
        std::thread::spawn(move || {
            use std::io::BufRead;
            for line in std::io::BufReader::new(se).split(b'\n').map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line).trim().to_string();
                if !line.is_empty() {
                    let mut g = errs.lock().unwrap();
                    g.push_back(line);
                    if g.len() > 8 {
                        g.pop_front();
                    }
                }
            }
        });
    }
    let emotes = if cfg.use_chat { twitch::seventv_emotes(&info.id) } else { HashSet::new() };
    let chat: Arc<Mutex<VecDeque<(f64, bool)>>> = Default::default();
    let chat_stop = Arc::new(AtomicBool::new(false));
    if cfg.use_chat {
        let c = chat.clone();
        twitch::live_chat(login.clone(), chat_stop.clone(), move |text| {
            c.lock().unwrap().push_back((now(), score::is_reaction(text, &emotes)));
        });
    }
    let mut segs: HashMap<usize, f64> = HashMap::new();
    let mut audio: VecDeque<(f64, f64)> = VecDeque::new();
    let mut analyzed: i64 = -1;
    let mut pending: Vec<Pending> = vec![];
    let mut last_moment = 0.0;
    let started = now();
    let mut last_check = now();
    // когда пришёл первый кусок видео и когда последний новый: по ним видно, идёт ли эфир на самом деле
    let mut first_seg: Option<f64> = None;
    let mut last_seg = now();
    // старший номер куска: новым считается только кусок с номером больше, а не старый файл, который не удалился
    let mut top: Option<usize> = None;
    let mut said = false;
    let thr_r = score::ratio_threshold(cfg.sensitivity);
    let result = loop {
        if flag.load(Ordering::Relaxed) {
            break End::Stopped;
        }
        std::thread::sleep(Duration::from_millis(500));
        let t = now();
        let exited = matches!(rec.try_wait(), Ok(Some(_)));
        if let Ok(rd) = std::fs::read_dir(&buf) {
            for f in rd.filter_map(|x| x.ok()) {
                let name = f.file_name().to_string_lossy().to_string();
                if let Some(idx) = name.strip_prefix("seg_").and_then(|r| r.strip_suffix(".ts")).and_then(|r| r.parse::<usize>().ok()) {
                    segs.entry(idx).or_insert(t);
                    if top.is_none_or(|m| idx > m) {
                        top = Some(idx);
                        last_seg = t;
                        if first_seg.is_none() {
                            first_seg = Some(t);
                            // статус «слежу за эфиром» — только когда видео действительно пришло
                            e.set_status(&login, |st| st.rec = true);
                        }
                    }
                }
            }
        }
        if !said && first_seg.is_some_and(|f| !quiet || t - f >= SETTLED) {
            said = true;
            e.log(if quiet { format!("{login}: видео эфира пошло, слежу") } else { format!("{login}: в эфире, слежу") });
        }
        // ffmpeg завершился сам или завис без новых кусков: выходим с причиной, а не молча
        if exited || t - last_seg > STALL {
            let lived = first_seg.map(|f| last_seg - f).unwrap_or(0.0);
            // эфир мог просто закончиться: тогда это не сбой
            if twitch::user_info(&login).is_ok_and(|u| u.is_none_or(|u| !u.live)) {
                break End::Offline;
            }
            let lines: Vec<String> = errs.lock().unwrap().iter().cloned().collect();
            let why = match (ff_reason(&lines), exited) {
                (Some(r), _) => r,
                (None, true) => "ffmpeg завершился и не объяснил почему".to_string(),
                (None, false) => format!("видео не приходит уже {STALL:.0} с"),
            };
            break End::Dead(why, lived);
        }
        // звук завершённых кусков
        if cfg.use_audio && !segs.is_empty() {
            let newest = *segs.keys().max().unwrap();
            let mut todo: Vec<usize> = segs.keys().copied().filter(|i| (*i as i64) > analyzed && *i < newest).collect();
            todo.sort();
            for idx in todo {
                let lv = ff::levels(&buf.join(format!("seg_{idx:06}.ts")).to_string_lossy(), None, None, None, |_| {});
                let span = segs.get(&(idx + 1)).map(|n| (n - segs[&idx]).max(1.0)).unwrap_or(SEG);
                for (k, v) in lv.iter().enumerate() {
                    audio.push_back((segs[&idx] + span * k as f64 / lv.len().max(1) as f64, *v));
                }
                analyzed = idx as i64;
                if let Some(hit) = audio_hit(&audio, segs[&idx], cfg.sensitivity) {
                    if t - last_moment > 45.0 && t - started > 60.0 {
                        pending.push(Pending { event: hit, due: t + cfg.post as f64 + 6.0, by: "звук" });
                        last_moment = t;
                    }
                }
            }
        }
        while audio.front().is_some_and(|a| t - a.0 > 400.0) {
            audio.pop_front();
        }
        let snap: Vec<(f64, bool)> = {
            let mut c = chat.lock().unwrap();
            while c.front().is_some_and(|x| t - x.0 > 400.0) {
                c.pop_front();
            }
            c.iter().copied().collect()
        };
        if cfg.use_chat && t - last_moment > 45.0 && t - started > 60.0 {
            let (ratio, _) = chat_ratio(&snap, t, 8.0);
            if ratio >= thr_r {
                pending.push(Pending { event: t - 4.0, due: t + cfg.post as f64 + 6.0, by: "чат" });
                last_moment = t;
            }
        }
        // вырезка созревших моментов
        let (ready, rest): (Vec<Pending>, Vec<Pending>) = pending.into_iter().partition(|m| t >= m.due);
        pending = rest;
        for m in ready {
            let (e2, snap2, audio2, segs2, info2, buf2) = (e.clone(), snap.clone(), audio.iter().copied().collect::<Vec<_>>(), segs.clone(), info.clone(), buf.clone());
            std::thread::spawn(move || finish(&e2, m, &snap2, &audio2, &segs2, &info2, &buf2));
        }
        // чистка буфера
        let old: Vec<usize> = segs.iter().filter(|(_, tt)| t - **tt > KEEP).map(|(i, _)| *i).collect();
        for i in old {
            let _ = std::fs::remove_file(buf.join(format!("seg_{i:06}.ts")));
            segs.remove(&i);
        }
        if t - last_check > 60.0 {
            last_check = t;
            if let Ok(Some(st)) = twitch::user_info(&login) {
                if !st.live {
                    break End::Offline;
                }
                e.set_status(&login, |x| {
                    x.viewers = st.viewers;
                    x.title = st.title.clone();
                });
            }
        }
    };
    let _ = rec.kill();
    let _ = rec.wait();
    e.recs.lock().unwrap().remove(&login);
    chat_stop.store(true, Ordering::SeqCst);
    e.set_status(&login, |st| st.rec = false);
    std::thread::sleep(Duration::from_secs(1));
    let _ = std::fs::remove_dir_all(&buf);
    Ok(result)
}

/// Во сколько раз чат быстрее обычного в окне перед моментом at, и доля реакций.
fn chat_ratio(snap: &[(f64, bool)], at: f64, window: f64) -> (f64, f64) {
    let cur: Vec<bool> = snap.iter().filter(|(t, _)| at - window < *t && *t <= at).map(|x| x.1).collect();
    let hist = snap.iter().filter(|(t, _)| at - 188.0 < *t && *t <= at - window).count();
    if cur.len() < 5 {
        return (0.0, 0.0);
    }
    let first = snap.first().map(|x| x.0).unwrap_or(at);
    let span = (at - window - first).clamp(30.0, 180.0);
    let base = (hist as f64 / span * window).max(1.5);
    (cur.len() as f64 / base, cur.iter().filter(|x| **x).count() as f64 / cur.len() as f64)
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
    let mut near: Vec<f64> = audio.iter().filter(|(t, _)| event - 8.0 <= *t && *t <= event + 8.0).map(|x| x.1).collect();
    if hist.len() < 20 || near.len() < 2 {
        return 0.0;
    }
    near.sort_by(|a, b| b.partial_cmp(a).unwrap());
    (near[0] + near[1]) / 2.0 - score::median(&hist)
}

fn finish(e: &Engine, m: Pending, snap: &[(f64, bool)], audio: &[(f64, f64)], segs: &HashMap<usize, f64>, info: &UserInfo, buf: &Path) {
    let cfg = e.cfg();
    let login = &info.login;
    let event = m.event;
    let (mut best_r, mut best_s) = (0.0, 0.0);
    if cfg.use_chat {
        for off in -2..13 {
            let (r, s) = chat_ratio(snap, event + 4.0 + off as f64, 8.0);
            if r > best_r {
                (best_r, best_s) = (r, s);
            }
        }
    }
    let db = if cfg.use_audio { audio_over(audio, event) } else { 0.0 };
    let (sc, why) = score::score_moment(best_r, best_s, db, cfg.use_chat, cfg.use_audio);
    if sc < cfg.min_score as i32 {
        e.log(format!("{login}: момент по сигналу «{}» получил {sc}, ниже порога, пропускаю", m.by));
        return;
    }
    let (a, b) = (event - cfg.pre as f64, event + cfg.post as f64);
    let newest = segs.keys().max().copied().unwrap_or(0);
    let mut ids: Vec<usize> = segs.iter().filter(|(i, t)| **t + SEG > a && **t < b && **i < newest).map(|(i, _)| *i).collect();
    ids.sort();
    if ids.len() < 2 {
        return;
    }
    let tmp = buf.join(format!("cut_{}.ts", event as i64));
    if let Ok(mut out) = std::fs::File::create(&tmp) {
        for i in &ids {
            if let Ok(mut f) = std::fs::File::open(buf.join(format!("seg_{i:06}.ts"))) {
                let _ = std::io::copy(&mut f, &mut out);
            }
        }
    }
    let want_tw = !cfg.token.is_empty() && cfg.twitch_clips && !crate::kick::is(login);
    // название по речи до клипа на Twitch: переименовать его потом Twitch не даёт. Быстрая модель,
    // не дольше нескольких секунд; если она занята или не скачана, клип создаётся как раньше
    let t_speech = std::time::Instant::now();
    let speech = if want_tw && cfg.speech_title && crate::subs::ready("Быстро") {
        static NEVER: AtomicBool = AtomicBool::new(false);
        // слушаем только сам момент (12 с до него и всё после): так распознавание идёт вдвое быстрее
        crate::subs::transcribe_now(&tmp.to_string_lossy(), (cfg.pre as f64 - 12.0).max(0.0), b - a, "Быстро", "auto", &NEVER).ok().and_then(|w| crate::subs::title_from(&w))
    } else {
        None
    };
    let spent = t_speech.elapsed().as_secs_f64();
    let mut tw = None;
    // клип с аккаунта зрителя создаётся только на Twitch
    if want_tw {
        match twitch::create_clip(&cfg.token, &cfg.token_client, &info.id, Some(cfg.pre + cfg.post), speech.as_deref(), spent) {
            Ok(c) => {
                e.log(format!("{login}: создал клип на Twitch с аккаунта {}", cfg.token_login));
                tw = Some(c);
            }
            Err(x) => e.log(format!("{login}: клип на Twitch не создан ({x})")),
        }
    }
    let when = chrono::DateTime::from_timestamp(event as i64, 0).map(|d| d.with_timezone(&chrono::Local)).unwrap_or_else(chrono::Local::now);
    let tag = format!("{}_{sc}", when.format("%Y%m%d_%H%M%S"));
    match e.save_clip(&tmp.to_string_lossy(), &e.out_base("Записи", login, &tag), None, None) {
        Ok((files, src)) => {
            let dur = ff::media_duration(&files[0]).round();
            let desc = extra::describe(login, &info.name, &info.game, speech.as_deref().unwrap_or(""), &tag);
            Engine::write_desc(&files, &desc);
            let mut rest = serde_json::Map::new();
            // быстрое название уже есть: повторно быстрой моделью не проходим, только точной
            if speech.is_some() {
                rest.insert("speech_fast".into(), true.into());
            }
            let title = speech.clone().unwrap_or_else(|| format!("{} · {}", info.title.chars().take(60).collect::<String>(), when.format("%H:%M")));
            e.add_clip(Clip {
                files,
                src,
                desc,
                login: login.clone(),
                source: "Эфир".into(),
                title,
                rest,
                duration: dur,
                score: sc,
                why,
                url: tw.as_ref().map(|t| t.url.clone()).unwrap_or_default(),
                edit_url: tw.as_ref().map(|t| t.edit_url.clone()).unwrap_or_default(),
                ..Default::default()
            });
            e.log(format!("{login}: клип готов, оценка {sc} ({})", score::grade(sc)));
            if let Some(t) = tw {
                std::thread::sleep(Duration::from_secs_f64((20.0 - (now() - m.due)).max(0.0)));
                if !twitch::clip_exists(&cfg.token, &cfg.token_client, &t.id) {
                    e.log(format!("{login}: Twitch не сохранил клип, возможно, стример ограничил клипы"));
                }
            }
        }
        Err(x) => e.log(format!("{login}: клип не сохранился ({x})")),
    }
    let _ = std::fs::remove_file(&tmp);
}
