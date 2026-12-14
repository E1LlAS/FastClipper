//! Настройки и список клипов на диске. Файлы совместимы с прежней версией на Python.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// Выставляется при удалении программы: после этого на диск ничего не сохраняется.
pub static NO_SAVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn app_dir() -> PathBuf {
    let root = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(home);
    root.join("FastClipper")
}

pub fn home() -> PathBuf {
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

pub fn tmp_dir() -> PathBuf {
    std::env::temp_dir().join("FastClipper")
}

/// Папка для скачанных инструментов (yt-dlp, распознавание речи) и моделей.
pub fn tools_dir() -> PathBuf {
    app_dir().join("tools")
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Streamer {
    pub login: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "yes")]
    pub watch: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<crate::live::Settings>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_to: Option<String>,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub streamers: Vec<Streamer>,
    pub streamer_sort: u8,
    #[serde(default,skip_serializing_if="crate::app::desktop::Desktop::empty")]
    pub desktop:crate::app::desktop::Desktop,
    #[serde(default, skip_serializing_if="std::collections::BTreeSet::is_empty")]
    pub folded_cards: std::collections::BTreeSet<String>,
    pub live_first: bool,
    pub out_dir: String,
    pub edited_dir: String,
    pub format: String,
    pub quality: u32,
    pub vertical_mode: String,
    pub live: crate::live::Settings,
    pub shared_live: bool,
    pub pre: u32,
    pub post: u32,
    pub min_score: u32,
    pub sensitivity: u32,
    pub use_chat: bool,
    pub use_audio: bool,
    pub ready_period: String,
    pub ready_top: u32,
    pub ready_keep: u32,
    /// качество скачивания клипов зрителей: 0 – лучшее, иначе высота не больше этой
    pub ready_quality: u32,
    /// клипы зрителей сохраняются с оценкой от этой (свой порог, не общий)
    pub ready_min: u32,
    /// у кого собирать: запомненный выбор стримеров в окне сбора
    pub ready_pick: Vec<String>,
    pub ready_remember: bool,
    /// сохранять клипы на видеокарте, если она есть
    pub gpu_encode: bool,
    /// название клипа по тому, что в нём говорят
    pub speech_title: bool,
    /// версия значений по умолчанию для секунд до и после момента: у старых настроек её нет (0)
    #[serde(default)]
    pub margins_v: u32,
    pub vod_top: u32,
    pub token: String,
    pub token_login: String,
    pub token_client: String,
    pub twitch_clips: bool,
    pub theme: String,
    pub yt_chat: bool,
    pub yt_chat_rect: Option<[f32; 4]>,
    pub editor_scale: f32,
    /// Границы своего клипа подстраиваются под звук: начало с начала фразы, конец когда реакция стихла.
    pub context: bool,
    /// Пользователь уже выбрал, где лежит папка FastClipper (спрашиваем один раз при первом запуске).
    pub setup_done: bool,
    /// Свой цвет акцента и лого, шесть знаков hex. Пусто — родной фиолетовый; пустой цвет лого — как акцент.
    pub accent: String,
    pub logo_color: String,
    pub helper_color: String,
    pub helper_eyes: usize,
    pub scenes: ScenePrefs,
    /// Лого изредка запускает в стоящий курсор бумажный самолётик; при попадании курсор сдвигается на несколько пикселей.
    pub logo_nudge: bool,
    /// спокойное лого: без самолётика, танца и сердечка
    pub logo_calm: bool,
    /// обновляться прямо из программы, без браузера (выключено по умолчанию: антивирус может ругаться)
    pub direct_update: bool,
    /// Когда программу запускали в прошлый раз, секунды Unix. 0 – ещё ни разу.
    pub last_seen: i64,
    #[serde(skip)]
    pub incompatible: Map<String, Value>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Default for Config {
    fn default() -> Self {
        let videos = home().join("Videos");
        let out = if videos.join("TwitchClipper").is_dir() { videos.join("TwitchClipper") } else { videos.join("FastClipper") };
        Self {
            streamers: vec![],
            streamer_sort: 0,
            desktop:Default::default(),
            folded_cards: Default::default(),
            live_first: true,
            out_dir: out.to_string_lossy().into(),
            edited_dir: String::new(),
            format: "vertical".into(),
            quality: 1080,
            vertical_mode: "fill".into(),
            live: Default::default(),
            shared_live: false,
            pre: 10,
            post: 10,
            min_score: 45,
            sensitivity: 3,
            use_chat: true,
            use_audio: true,
            ready_period: "LAST_DAY".into(),
            ready_top: 10,
            ready_keep: 5,
            ready_quality: 0,
            ready_min: 45,
            ready_pick: vec![],
            ready_remember: true,
            gpu_encode: true,
            speech_title: true,
            margins_v: 1,
            vod_top: 10,
            token: String::new(),
            token_login: String::new(),
            token_client: String::new(),
            twitch_clips: true,
            theme: "dark".into(),
            yt_chat: false,
            yt_chat_rect: None,
            editor_scale: 1.0,
            context: true,
            setup_done: false,
            accent: String::new(),
            logo_color: String::new(),
            helper_color: String::new(),
            helper_eyes: 0,
            scenes: ScenePrefs::default(),
            logo_nudge: true,
            logo_calm: false,
            direct_update: false,
            last_seen: 0,
            incompatible: Map::new(),
            rest: Map::new(),
        }
    }
}

impl Config {
    // При смене схемы одно несовместимое поле не должно сбрасывать авторизацию.
    fn decode(raw: Value, path: &Path) -> Self {
        if let Ok(cfg) = serde_json::from_value(raw.clone()) { return cfg; }
        let Value::Object(mut fields) = raw else {
            protect_unread(path);
            return Self::default();
        };
        let mut incompatible = Map::new();
        fields.retain(|key, value| {
            let one = Value::Object(Map::from_iter([(key.clone(), value.clone())]));
            if serde_json::from_value::<Self>(one).is_ok() { return true; }
            incompatible.insert(key.clone(),value.clone());
            false
        });
        let Ok(mut cfg) = serde_json::from_value::<Self>(Value::Object(fields)) else {
            protect_unread(path);
            return Self::default();
        };
        cfg.incompatible = incompatible;
        cfg
    }

    fn save_config(&self, path: &Path) -> io::Result<()> {
        if self.incompatible.is_empty() { return write_json(path,self); }
        // Сохраняем неизвестный формат до явной замены значения пользователем.
        let mut data = serde_json::to_value(self)?;
        let defaults = serde_json::to_value(Self::default())?;
        for (key,value) in &self.incompatible {
            if data.get(key)==defaults.get(key) && !matches!(key.as_str(),"token"|"token_login"|"token_client") {
                data[key]=value.clone();
            }
        }
        write_json(path,&data)
    }

    pub fn disconnect_twitch(&mut self) {
        self.token.clear();
        self.token_login.clear();
        self.token_client.clear();
    }

    pub fn live_for(&self, login: &str) -> &crate::live::Settings {
        if !self.shared_live {
            if let Some(channel) = self.streamers.iter().find(|s| s.login == login) {
                let profile = channel.linked_to.as_ref()
                    .and_then(|key| self.streamers.iter().find(|s| &s.login == key)).unwrap_or(channel);
                if let Some(settings) = &profile.live { return settings; }
            }
        }
        &self.live
    }

    fn normalize_live(&mut self) {
        self.live.normalize();
        for local in self.streamers.iter_mut().filter_map(|s| s.live.as_mut()) {
            local.normalize();
        }
    }

    pub fn edited_root(&self) -> PathBuf {
        if self.edited_dir.trim().is_empty() {
            Path::new(&self.out_dir).join("Отредактированные")
        } else {
            PathBuf::from(&self.edited_dir)
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Clip {
    pub id: String,
    pub files: Vec<String>,
    pub src: String,
    pub login: String,
    pub source: String,
    pub title: String,
    pub duration: f64,
    pub score: i32,
    pub grade: String,
    pub desc: String,
    pub why: String,
    pub created: String,
    pub slug: String,
    pub url: String,
    pub edit_url: String,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Clip {
    pub fn is_full_recording(&self) -> bool {
        self.source == "Полная запись" && self.rest.get("full_recording").and_then(|v|v.as_bool())==Some(true)
    }

    pub fn moment_label(&self) -> Option<String> {
        if self.is_full_recording() {return None;}
        let clock = |sec: u64| format!("{:02}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60);
        let mut label = if let Some(sec) = self.rest.get("moment_offset").and_then(Value::as_u64) {
            if self.rest.contains_key("moment_clock") {format!("Эфир ≈ {}",clock(sec))} else {format!("Момент в записи {}", clock(sec))}
        } else if let Some(time) = self.rest.get("moment_clock").and_then(Value::as_str) {
            format!("Момент эфира {time}")
        } else if let Some(time) = self.rest.get("clip_clock").and_then(Value::as_str) {
            format!("Создан в {time}")
        } else if let Some(sec) = self.rest.get("source_offset").and_then(Value::as_f64) {
            let ms = (sec.max(0.0) * 1000.0).round() as u64;
            let mut time = clock(ms / 1000);
            if ms % 1000 > 0 { time += format!(".{:03}", ms % 1000).trim_end_matches('0'); }
            format!("Начало в записи {time}")
        } else if matches!(self.source.as_str(), "Запись стрима" | "YouTube" | "Фильм" | "Редактор") {
            let part = self.title.trim_end_matches(" · правка").rsplit_once(" · ")?.1;
            let (h, mm) = part.split_once('ч')?;
            let (m, ss) = mm.split_once('м')?;
            let sec = h.parse::<u64>().ok()?.checked_mul(3600)?
                .checked_add(m.parse::<u64>().ok()?.checked_mul(60)?)?
                .checked_add(ss.strip_suffix('с')?.parse::<u64>().ok()?)?;
            format!("Начало в записи {}", clock(sec))
        } else {
            return None;
        };
        if let Some(trigger) = self.rest.get("moment_trigger").and_then(Value::as_str) {
            label.push_str(" · ");
            label.push_str(trigger);
        }
        Some(label)
    }

    pub fn is_slice(&self) -> bool {
        self.rest.contains_key("slice_batch")
    }

    pub fn edited(&self) -> bool {
        self.source == "Редактор"
    }
    /// Клип из файла или видео по ссылке, включая монтаж.
    pub fn is_movie(&self) -> bool {
        self.source == "Фильм" || self.rest.get("movie").and_then(|v| v.as_bool()).unwrap_or(false)
    }
    /// Категория на диске. «Фильмы» и «YouTube» объединены в интерфейсе.
    pub fn home(&self) -> &'static str {
        if self.is_movie() {
            "Фильмы"
        } else if self.source == "YouTube" || self.rest.get("home").and_then(|v| v.as_str()) == Some("YouTube") {
            "YouTube"
        } else {
            "Клипы"
        }
    }
    pub fn file(&self) -> Option<&String> {
        self.files.iter().find(|f| Path::new(f).exists())
    }
}

pub struct Store {
    pub cfg: Config,
    pub clips: Vec<Clip>,
}

pub type Shared = Arc<Mutex<Store>>;

// Если файл не прочитался, нельзя записывать поверх него пустую коллекцию при выходе.
static UNREAD: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
fn protect_unread(path:&Path) {
    let mut paths=UNREAD.lock().unwrap_or_else(|e|e.into_inner());
    if !paths.iter().any(|p|p==path) { paths.push(path.to_owned()); }
}

pub(crate) fn read_user_json<T: for<'a> Deserialize<'a>>(path:&Path)->Option<T> {
    match std::fs::read(path) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(value) => Some(value),
            Err(_) => { protect_unread(path); None }
        },
        Err(e) if e.kind()==io::ErrorKind::NotFound => None,
        Err(_) => { protect_unread(path); None }
    }
}

#[test]
fn unread_user_data_survives_save() {
    let path=std::env::temp_dir().join(format!("fc-corrupt-{}.json",rand::random::<u64>()));
    let (tmp,mut file)=PendingFile::create(&path,"json").unwrap();
    file.write_all(b"broken").unwrap();
    drop(file);
    assert!(read_user_json::<Config>(tmp.path()).is_none());
    assert!(write_json(tmp.path(),&Config::default()).is_err());
    assert_eq!(std::fs::read(tmp.path()).unwrap(),b"broken");
}

pub(crate) fn read_json<T: for<'a> Deserialize<'a>>(p: &Path) -> Option<T> {
    let text = std::fs::read_to_string(p).ok()?;
    serde_json::from_str(&text).ok()
}

/// Личный временный файл рядом с результатом. Даже при сбое и панике не удаляем
/// конечный путь, на котором за это время мог появиться другой файл.
pub(crate) struct PendingFile(PathBuf);

impl PendingFile {
    pub fn create(target: &Path, extension: &str) -> io::Result<(Self, std::fs::File)> {
        let path = target.with_file_name(format!(".fc-{:016x}.{extension}", rand::random::<u64>()));
        let file = std::fs::File::create_new(&path)?;
        Ok((Self(path), file))
    }

    pub fn path(&self) -> &Path { &self.0 }

    /// Для видео и описания публикация не должна заменить существующий файл.
    pub fn publish_new(self, target: &Path) -> io::Result<()> {
        // На NTFS готовый файл появляется сразу. FAT/exFAT не поддерживают жёсткие ссылки.
        if std::fs::hard_link(&self.0, target).is_ok() { return Ok(()); }
        drop(std::fs::File::create_new(target)?);
        if let Err(err) = std::fs::rename(&self.0, target) {
            if std::fs::symlink_metadata(target).is_ok_and(|m| m.is_file() && m.len() == 0) {
                let _ = std::fs::remove_file(target);
            }
            return Err(err);
        }
        Ok(())
    }
}

impl Drop for PendingFile {
    fn drop(&mut self) { let _ = std::fs::remove_file(&self.0); }
}

pub(crate) fn write_json<T: Serialize>(p: &Path, v: &T) -> io::Result<()> {
    if UNREAD.lock().unwrap_or_else(|e|e.into_inner()).iter().any(|path|path==p) {
        return Err(io::Error::new(io::ErrorKind::InvalidData,"Исходный файл не прочитан и оставлен без изменений"));
    }
    let text = serde_json::to_vec_pretty(v)?;
    let (tmp, mut file) = PendingFile::create(p, "tmp")?;
    file.write_all(&text)?;
    drop(file);
    std::fs::rename(tmp.path(), p)
}

pub(crate) fn write_description(path: &Path, text: &str) -> io::Result<()> {
    let (tmp, mut file) = PendingFile::create(path, "tmp")?;
    file.write_all(text.as_bytes())?;
    drop(file);
    tmp.publish_new(path)
}

/// Сообщение не включает полный путь, содержимое файла или строку запуска.
pub(crate) fn disk_hint(err: &io::Error) -> String {
    #[cfg(windows)]
    match err.raw_os_error() {
        Some(32 | 33) => return "Файл занят. Закрой его в другой программе и повтори.".into(),
        Some(39 | 112) => return "На диске нет места. Освободи место и повтори.".into(),
        Some(123 | 206) => return "Проверь имя и выбери папку с более коротким путём.".into(),
        _ => {}
    }
    match err.kind() {
        io::ErrorKind::InvalidData => "Не удалось прочитать исходный файл. Он оставлен без изменений. Проверь файл и перезапусти приложение.".into(),
        io::ErrorKind::AlreadyExists => "Имя уже занято. Повтори сохранение с другим именем.".into(),
        io::ErrorKind::PermissionDenied => "Нет доступа на запись. Проверь права на папку.".into(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => "Папка недоступна. Проверь путь и подключение диска.".into(),
        io::ErrorKind::StorageFull => "На диске нет места. Освободи место и повтори.".into(),
        _ => format!("Ошибка записи на диск ({}).", err.raw_os_error().map_or_else(|| err.kind().to_string(), |v| v.to_string())),
    }
}

static SAVE_ERROR: Mutex<Option<String>> = Mutex::new(None);

pub fn take_save_error() -> Option<String> { SAVE_ERROR.lock().ok()?.take() }

impl Store {
    pub fn load() -> Self {
        let dir = app_dir();
        let old = legacy_dir();
        // Так приложение называлось раньше: переносим копией, старая папка остаётся. Перенос делается один раз:
        // после него в старой папке остаётся метка. Без неё настройки «оживали» после удаления программы,
        // и приветственное окно на чистом запуске не появлялось.
        if !dir.exists() && old.is_dir() && !old.join(MIGRATED_MARK).exists() {
            let _ = copy_dir(&old, &dir);
            mark_legacy_migrated();
        }
        let _ = std::fs::create_dir_all(&dir);
        // У кого программа стояла до появления приветственного окна, тот папку давно выбрал: в его настройках
        // ещё нет самого ключа setup_done. Если ключ есть и он false, окно просто не прошли до конца: покажем снова.
        let raw: Option<Value> = read_user_json(&dir.join("config.json"));
        let old_cfg = raw.as_ref().is_some_and(|v| v.get("setup_done").is_none());
        let migrate_live = raw.as_ref().is_some_and(|v| !v.get("live").is_some_and(Value::is_object));
        let mut cfg: Config = raw.map(|v| Config::decode(v,&dir.join("config.json"))).unwrap_or_default();
        if old_cfg {
            cfg.setup_done = true;
        }
        // было 25 с до момента и 15 после, стало по 10: короче и под ограничение Twitch в 60 с.
        // Меняем только тем, кто прежние значения не трогал
        if cfg.margins_v < 1 {
            if cfg.pre == 25 && cfg.post == 15 {
                (cfg.pre, cfg.post) = (10, 10);
            }
            cfg.margins_v = 1;
        }
        if migrate_live {
            cfg.live = crate::live::Settings::migrate(&cfg);
        }
        cfg.normalize_live();
        if cfg.out_dir.trim().is_empty() {
            cfg.out_dir = Config::default().out_dir;
        }
        let clips: Vec<Clip> = read_user_json(&dir.join("clips.json")).unwrap_or_default();
        Self { cfg, clips }
    }

    pub fn save(&self) {
        // программа удаляет себя: настройки больше не пишем, иначе папка появилась бы снова
        if NO_SAVE.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let dir = app_dir();
        let failed = match std::fs::create_dir_all(&dir) {
            Err(err) => Some(("Папка настроек недоступна.", err)),
            Ok(()) => match (self.cfg.save_config(&dir.join("config.json")), write_json(&dir.join("clips.json"), &self.clips)) {
                (Err(err), Err(_)) => Some(("Настройки и список клипов не сохранились.", err)),
                (Err(err), _) => Some(("Настройки не сохранились.", err)),
                (_, Err(err)) => Some(("Список клипов не сохранился.", err)),
                _ => None,
            },
        };
        if let Ok(mut notice) = SAVE_ERROR.lock() {
            *notice = failed.map(|(msg, err)| format!("{msg} {}", disk_hint(&err)));
        }
    }

    pub fn add_clip(&mut self, mut c: Clip) -> Clip {
        if c.id.is_empty() {
            c.id = format!("{:010x}", rand::random::<u64>() & 0xff_ffff_ffff);
        }
        if c.created.is_empty() {
            c.created = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
        }
        c.grade = crate::score::grade(c.score).into();
        let after = (!c.edited()).then(|| c.rest.get("slice_batch")).flatten().and_then(|batch| {
            self.clips.iter().rposition(|clip| !clip.edited() && clip.rest.get("slice_batch") == Some(batch))
        });
        self.clips.insert(after.map_or(0, |i| i + 1), c.clone());
        self.save();
        c
    }
}

pub fn copy_dir(a: &Path, b: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(b)?;
    for e in std::fs::read_dir(a)? {
        let e = e?;
        let to = b.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &to)?;
        } else {
            std::fs::copy(e.path(), to)?;
        }
    }
    Ok(())
}

/// Папки внутри общей папки FastClipper: по вкладкам программы и для заготовок редактора.
pub const CATEGORIES: &[&str] = &["Клипы", "Записи", "YouTube", "Фильмы", "Отредактированные", "баннеры", "стоки"];

/// Папка настроек прежней версии программы (тогда она называлась TwitchClipper).
pub fn legacy_dir() -> PathBuf {
    app_dir().with_file_name("TwitchClipper")
}

const MIGRATED_MARK: &str = ".migrated_to_fastclipper";

/// Помечает старую папку настроек как уже перенесённую: больше её содержимое в новую папку не копируется.
pub fn mark_legacy_migrated() {
    let old = legacy_dir();
    if old.is_dir() {
        let _ = std::fs::write(old.join(MIGRATED_MARK), "1");
    }
}

/// Файл-метка: папку с ним программа завела сама и может стереть целиком при удалении.
pub const OWN_MARK: &str = ".fastclipper";

/// Ставит метку, только если папка пустая (только что создана): чужую папку с файлами своей не считаем.
pub fn mark_own(root: &Path) {
    let empty = std::fs::read_dir(root).map(|mut d| d.next().is_none()).unwrap_or(false);
    if empty {
        let _ = std::fs::write(root.join(OWN_MARK), "FastClipper");
    }
}

/// Общая папка внутри выбранной пользователем: если он выбрал саму «FastClipper», вторую внутри не заводим.
pub fn root_in(picked: &Path) -> PathBuf {
    let same = picked.file_name().map(|n| n.to_string_lossy().eq_ignore_ascii_case("FastClipper")).unwrap_or(false);
    if same { picked.to_path_buf() } else { picked.join("FastClipper") }
}

pub fn base_path() -> PathBuf {
    app_dir().join("base.json")
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct BaseRow {
    pub login: String,
    pub name: String,
    pub followers: u64,
    pub live: bool,
    pub clip_views: u64,
    pub clips: u32,
    pub yt_views: u64,
    pub score: i32,
}

pub fn load_base() -> Vec<BaseRow> {
    read_json(&base_path()).unwrap_or_default()
}

pub fn save_base(rows: &Vec<BaseRow>) {
    let _ = write_json(&base_path(), rows);
}

/// Подставляет в имя файла только допустимые символы.
pub fn safe_name(s: &str) -> String {
    let mut n = s.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '_' } else { c }).collect::<String>().trim().to_string();
    // имена устройств (CON, NUL, COM1…) система не даёт завести как папку или файл
    n.truncate(n.trim_end_matches(['.', ' ']).len());
    let up = n.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let reserved = matches!(up.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || (up.chars().count() == 4 && (up.starts_with("COM") || up.starts_with("LPT"))
            && up.ends_with(|c: char| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³')));
    if n.is_empty() || (reserved && !n.contains('.')) { n.push('_'); }
    else if reserved { n.insert(0, '_'); }
    n
}

/// Сокращаем только слишком длинные компоненты нового пути. Windows считает
/// длину в UTF-16, эмодзи могут занимать больше одной позиции.
fn shortened(s: &str, max: usize) -> String {
    let s = safe_name(s);
    if s.encode_utf16().count() <= max { return s; }
    let mut budget = max.saturating_sub(9);
    let mut short = String::new();
    for c in s.chars() {
        if c.len_utf16() > budget { break; }
        short.push(c);
        budget -= c.len_utf16();
    }
    safe_name(&format!("{short}_{:08x}", crc32fast::hash(s.as_bytes())))
}

pub fn new_edit_path(root: &Path, login: &str, stem: &str) -> Result<PathBuf, String> {
    let root_len = root.to_string_lossy().encode_utf16().count();
    let room = 250usize.saturating_sub(root_len + 2);
    if room < 40 { return Err("слишком длинный путь. Выбери папку экспорта ближе к корню диска.".into()); }
    let dir = root.join(shortened(login, (room-30).min(80)));
    std::fs::create_dir_all(&dir).map_err(|e|format!("не удалось создать папку экспорта. {}", disk_hint(&e)))?;
    let max = 250usize.saturating_sub(dir.to_string_lossy().encode_utf16().count()+16);
    let stem = shortened(stem,max);
    for n in 1..=99_999 {
        let out = dir.join(format!("{stem}_edit{n}.mp4"));
        let exists = |path:&Path| path.try_exists().map_err(|e|disk_hint(&e));
        if !exists(&out)? && !exists(&out.with_extension("txt"))? {return Ok(out);}
    }
    Err("в папке слишком много версий этого клипа. Выбери другую папку экспорта.".into())
}

#[cfg(test)]
mod save_tests {
    use super::*;
    use std::fs;

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fc_save_{:016x}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        dir
    }

    #[test]
    fn repeated_json_saves_replace_only_their_destination() {
        let dir = temp();
        let stale = dir.join("config.json.tmp");
        fs::write(&stale, b"unrelated").unwrap();
        for name in ["config.json", "clips.json"] {
            let path = dir.join(name);
            for n in 1..=3 {
                let expected = serde_json::json!({"version": n, "name": "Проверка"});
                write_json(&path, &expected).unwrap();
                assert_eq!(read_json::<serde_json::Value>(&path).unwrap(), expected);
            }
        }
        assert_eq!(fs::read(&stale).unwrap(), b"unrelated");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 3);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn locked_settings_survive_failed_save() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = temp();
        let path = dir.join("config.json");
        write_json(&path, &1u32).unwrap();
        let lock = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        let err = write_json(&path, &2u32).unwrap_err();
        assert!(!disk_hint(&err).contains("config.json"));
        drop(lock);
        assert_eq!(read_json::<u32>(&path).unwrap(), 1);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        write_json(&path, &3u32).unwrap();
        assert_eq!(read_json::<u32>(&path).unwrap(), 3);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn export_skips_existing_files_and_reserved_windows_names() {
        assert_eq!(safe_name("CON.txt"), "_CON.txt");
        assert_eq!(safe_name("lpt³.mp4"), "_lpt³.mp4");
        assert_eq!(safe_name("NUL"), "NUL_");
        assert_eq!(safe_name(".."), "_");
        let dir = temp();
        let stem = "🎬 Ролик".repeat(75);
        let next = || new_edit_path(&dir, "aux.txt", &stem).unwrap();
        let first = next();
        assert!(first.to_string_lossy().encode_utf16().count() <= 250);
        let notes = first.with_extension("txt");
        write_description(&notes, "original").unwrap();
        assert!(write_description(&notes, "replacement").is_err());
        assert_eq!(fs::read_to_string(&notes).unwrap(), "original");
        let second = next();
        assert_ne!(second, first);
        let (tmp, mut file) = PendingFile::create(&second, "mp4").unwrap();
        file.write_all(b"new").unwrap();
        drop(file);
        fs::write(&second, b"original").unwrap();
        assert!(tmp.publish_new(&second).is_err());
        assert_eq!(fs::read(&second).unwrap(), b"original");
        assert_ne!(next(), second);
        assert_eq!(fs::read_dir(second.parent().unwrap()).unwrap().count(), 2);
        fs::remove_dir_all(&dir).unwrap();
    }
}

#[test]
fn update_keeps_twitch_until_explicit_disconnect() {
    let (tmp,file)=PendingFile::create(&std::env::temp_dir().join("config.json"),"json").unwrap();
    drop(file);
    let path=tmp.path();
    let raw=serde_json::json!({"token":"fake-test","token_client":"example","token_login":"tester",
        "streamer_sort":"legacy","theme":"light","twitch_clips":false});
    write_json(path,&raw).unwrap();
    let load=||Config::decode(read_user_json(path).unwrap(),path);
    let mut cfg=load();
    cfg.last_seen=123;
    cfg.save_config(path).unwrap();
    let mut restored=load();
    assert_eq!(restored.token,"fake-test");
    assert_eq!(restored.token_login,"tester");
    assert_eq!(restored.token_client,"example");
    assert!(!restored.twitch_clips);
    assert_eq!(restored.theme,"light");
    assert_eq!(restored.incompatible["streamer_sort"],"legacy");
    restored.disconnect_twitch();
    restored.save_config(path).unwrap();
    let cfg=load();
    assert!(cfg.token.is_empty() && cfg.token_login.is_empty() && cfg.token_client.is_empty());
}

impl Config {
    pub fn color(&self, target: usize) -> &String {
        match target {
            1 => &self.logo_color,
            2 => &self.helper_color,
            _ => &self.accent,
        }
    }

    pub fn set_color(&mut self, target: usize, value: String) {
        match target {
            1 => self.logo_color = value,
            2 => self.helper_color = value,
            _ => self.accent = value,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ScenePrefs {
    pub phone: bool,
    pub movie: bool,
    pub book: bool,
    pub tea: bool,
    pub ball: bool,
    pub code: bool,
    pub clap: bool,
    pub helper: bool,
    pub share: bool,
    pub tuck: bool,
    pub peek: bool,
    pub sweep: bool,
    pub short: bool,
}

impl Default for ScenePrefs {
    fn default() -> Self {
        Self {
            phone: true, movie: true, book: true, tea: true, ball: true,
            code: true, clap: true, helper: true, share: true, tuck: true,
            peek: true, sweep: true, short: false,
        }
    }
}
