//! Настройки и список клипов на диске. Файлы совместимы с прежней версией на Python.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

mod credential;

/// Выставляется при удалении программы: после этого на диск ничего не сохраняется.
pub static NO_SAVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn portable_profile() -> io::Result<Option<PathBuf>> {
    if let Some(value) = std::env::var_os("FC_PROFILE_DIR") {
        let path = PathBuf::from(value);
        if !path.is_absolute() || path.parent().is_none() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "FC_PROFILE_DIR должен указывать на отдельную папку полным путём."));
        }
        Ok(Some(path))
    } else if let Some(output) = std::env::var_os("FC_TEST") {
        if output.is_empty() { return Err(io::Error::from(io::ErrorKind::InvalidInput)); }
        Ok(Some(std::path::absolute(output)?.join("FastClipperProfile")))
    } else { Ok(None) }
}

pub fn app_dir() -> PathBuf {
    if let Ok(Some(path)) = portable_profile() { return path; }
    let root = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(home);
    root.join("FastClipper")
}

pub fn home() -> PathBuf {
    if let Ok(Some(path)) = portable_profile() { return path.join("home"); }
    std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
}

pub fn tmp_dir() -> PathBuf {
    use std::hash::{Hash, Hasher};
    // Different profiles may run at the same time: they must never share
    // transient inputs, download parts, caches or uninstall cleanup.
    static KEY: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    let key = KEY.get_or_init(|| {
        let mut key = std::collections::hash_map::DefaultHasher::new();
        path_key(&app_dir()).hash(&mut key);
        key.finish()
    });
    std::env::temp_dir().join("FastClipper").join(format!("{key:016x}"))
}

pub mod layout;
static NEURAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(cfg!(test));
static NEURAL_CPU: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn set_neural(on:bool,cpu:bool) {
    NEURAL_CPU.store(cpu,std::sync::atomic::Ordering::Relaxed);
    NEURAL.store(on, std::sync::atomic::Ordering::Relaxed);
}
pub fn neural_gpu()->bool {
    use std::sync::atomic::Ordering::Relaxed;
    !NEURAL_CPU.load(Relaxed) && crate::ff::GPU_ON.load(Relaxed)
}
pub fn neural() -> bool { NEURAL.load(std::sync::atomic::Ordering::Relaxed) }
pub fn require_neural() -> Result<(),String> {
    if neural() {Ok(())} else {Err("Включи нейросети в «Настройки → Нейросети».".into())}
}
pub fn models_dir() -> PathBuf { app_dir().join("models") }
pub fn cache_dir() -> PathBuf { app_dir().join("cache") }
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

/// Only the Timeline layout remains opt-in. The retired `workspace` key used
/// the classic editor and falls back to Classic, like unrecognized layout IDs.
pub(crate) fn normalize_ui_layout(_: &str) -> &'static str {
    "classic"
}

fn deserialize_ui_layout<'de, D>(de: D) -> Result<String, D::Error>
where D: serde::Deserializer<'de> {
    String::deserialize(de).map(|key| normalize_ui_layout(&key).into())
}

#[derive(Clone, Serialize, Deserialize)]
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
    pub neural_enabled: bool,
    pub neural_cpu: bool,
    pub rate_clips: bool,
    #[serde(default)]
    pub model_setup_started: bool,
    /// сохранять клипы на видеокарте, если она есть
    pub gpu_encode: bool,
    /// Доверенная сборка FFmpeg для NVENC-экспорта; другие задачи используют основной файл.
    pub export_ffmpeg: String,
    /// название клипа по тому, что в нём говорят
    pub speech_title: bool,
    /// версия значений по умолчанию для секунд до и после момента: у старых настроек её нет (0)
    #[serde(default)]
    pub margins_v: u32,
    pub vod_top: u32,
    // Read compatibility only. The encoder can never put these values in JSON.
    #[serde(skip_serializing)]
    pub token: String,
    #[serde(skip_serializing)]
    pub token_login: String,
    #[serde(skip_serializing)]
    pub token_client: String,
    #[serde(skip)]
    pub(crate) twitch_storage: credential::Status,
    pub twitch_clips: bool,
    pub theme: String,
    #[serde(deserialize_with = "deserialize_ui_layout")]
    pub ui_layout: String,
    pub ui_font: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub imported_ui_fonts: Vec<crate::w::ui_fonts::ImportedFont>,
    pub yt_chat: bool,
    pub yt_chat_rect: Option<[f32; 4]>,
    pub editor_scale: f32,
    /// Границы своего клипа подстраиваются под звук: начало с начала фразы, конец когда реакция стихла.
    pub context: bool,
    /// Пользователь уже выбрал, где лежит папка FastClipper (спрашиваем один раз при первом запуске).
    pub setup_done: bool,
    /// Свой цвет акцента и лого, шесть знаков hex. Пусто — родной фиолетовый; пустой цвет лого — как акцент.
    pub accent: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub accent_preset: String,
    pub logo_color: String,
    pub helper_color: String,
    pub helper_eyes: usize,
    pub scenes: ScenePrefs,
    /// Лого изредка запускает в стоящий курсор бумажный самолётик; при попадании курсор сдвигается на несколько пикселей.
    pub logo_nudge: bool,
    /// спокойное лого: без самолётика, танца и сердечка
    pub logo_calm: bool,
    pub glass_opaque: bool,
    /// обновляться прямо из программы, без браузера (выключено по умолчанию: антивирус может ругаться)
    pub direct_update: bool,
    /// Когда программу запускали в прошлый раз, секунды Unix. 0 – ещё ни разу.
    pub last_seen: i64,
    #[serde(skip)]
    pub incompatible: Map<String, Value>,
    #[serde(flatten, serialize_with = "credential::safe_rest")]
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
            neural_enabled: false,
            neural_cpu: false,
            rate_clips: false,
            model_setup_started: false,
            gpu_encode: true,
            export_ffmpeg: String::new(),
            speech_title: true,
            margins_v: 1,
            vod_top: 10,
            token: String::new(),
            token_login: String::new(),
            token_client: String::new(),
            twitch_storage: Default::default(),
            twitch_clips: true,
            theme: "dark".into(),
            ui_layout: "classic".into(),
            ui_font: "auto".into(),
            imported_ui_fonts: vec![],
            yt_chat: false,
            yt_chat_rect: None,
            editor_scale: 1.0,
            context: true,
            setup_done: false,
            accent: String::new(),
            accent_preset: String::new(),
            logo_color: String::new(),
            helper_color: String::new(),
            helper_eyes: 0,
            scenes: ScenePrefs::default(),
            logo_nudge: false,
            logo_calm: false,
            glass_opaque: false,
            direct_update: false,
            last_seen: 0,
            incompatible: Map::new(),
            rest: Map::new(),
        }
    }
}

#[test]
fn layout_config_migrates_workspace_and_unknown_to_classic_without_touching_other_values() {
    for (saved, wanted) in [("workspace", "classic"), ("typo", "classic"), ("classic", "classic"), ("timeline", "classic")] {
        let raw = serde_json::json!({"ui_layout": saved, "theme": "glass_light", "accent": "123456", "custom_key": "keep"});
        let cfg = Config::decode(raw, Path::new("layout-test.json"));
        assert_eq!(cfg.ui_layout, wanted);
        assert_eq!(cfg.theme, "glass_light");
        assert_eq!(cfg.accent, "123456");
        assert_eq!(cfg.rest["custom_key"], "keep");
        let round_trip: Config = serde_json::from_value(serde_json::to_value(cfg).unwrap()).unwrap();
        assert_eq!(round_trip.ui_layout, wanted);
    }
    let missing: Config = serde_json::from_str("{}").unwrap();
    assert_eq!(missing.ui_layout, "classic");
    let malformed = Config::decode(serde_json::json!({"ui_layout": 42}), Path::new("layout-test.json"));
    assert_eq!(malformed.ui_layout, "classic");
    assert_eq!(malformed.incompatible["ui_layout"], 42);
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

    fn from_disk(mut raw: Value, path: &Path, protection: &impl credential::Protector) -> Self {
        let (status, login) = credential::load(path, &mut raw, protection);
        let mut cfg = Self::decode(raw, path);
        cfg.twitch_storage = status;
        if let Some(login) = login {
            cfg.token = login.token;
            cfg.token_login = login.login;
            cfg.token_client = login.client;
        }
        cfg
    }

    fn save_config(&self, path: &Path) -> io::Result<()> {
        // A runtime token can only be committed through set_twitch_at.
        if !self.token.is_empty() && !matches!(self.twitch_storage, credential::Status::Saved(_)) {
            return Err(credential::unavailable());
        }
        // Сохраняем неизвестный формат до явной замены значения пользователем.
        let mut data = serde_json::to_value(self)?;
        if !self.incompatible.is_empty() {
            let defaults = serde_json::to_value(Self::default())?;
            for (key,value) in &self.incompatible {
                if !credential::reserved(key) && data.get(key)==defaults.get(key) {
                    data[key]=value.clone();
                }
            }
        }
        self.twitch_storage.insert(&mut data)?;
        write_json(path,&data)
    }

    pub(crate) fn twitch_storage_notice(&self) -> Option<&'static str> { self.twitch_storage.account_notice() }
    pub(crate) fn twitch_connect_available(&self) -> bool { self.twitch_storage.can_connect() }

    fn set_twitch_at(&mut self, path: &Path, login: Option<credential::Login>, protection: &impl credential::Protector) -> io::Result<()> {
        if matches!(self.twitch_storage, credential::Status::Blocked) { return Err(credential::unavailable()); }
        let mut next = self.clone();
        if let Some(login) = login {
            let profile = path.parent().ok_or_else(credential::unavailable)?;
            let envelope = credential::seal(protection, profile, &login)?;
            next.twitch_storage = credential::Status::Saved(envelope);
            next.token = login.token;
            next.token_login = login.login;
            next.token_client = login.client;
        } else {
            next.twitch_storage = credential::Status::Empty;
            next.token.clear();
            next.token_login.clear();
            next.token_client.clear();
        }
        next.save_config(path)?;
        *self = next;
        Ok(())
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
    #[serde(default,skip_serializing_if="Option::is_none",deserialize_with="crate::review::Review::read")]
    pub(crate) neural_review: Option<crate::review::Review>,
    pub desc: String,
    pub why: String,
    pub created: String,
    pub slug: String,
    pub url: String,
    pub edit_url: String,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

const OWNED_MEDIA_KEY: &str = "fastclipper_created_files_v1";

/// Ownership is explicit, never inferred from filenames, output folders,
/// sidecar names, or a reference to the original recording.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct OwnedMedia {
    pub path: String,
    identity: (u64, u64),
    size: u64,
    modified: (u64, u32),
}

impl OwnedMedia {
    pub(crate) fn inspect(path: &Path) -> io::Result<Self> {
        if !path.symlink_metadata()?.file_type().is_file() {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        let path = path.canonicalize()?;
        let file = std::fs::File::open(&path)?;
        let metadata = file.metadata()?;
        let time = metadata.modified()?.duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
        Ok(Self {
            path: path.into_os_string().into_string().map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?,
            identity: media_identity(&file, &metadata)?,
            size: metadata.len(),
            modified: (time.as_secs(), time.subsec_nanos()),
        })
    }

    pub(crate) fn still_owned(&self) -> io::Result<bool> {
        match Self::inspect(Path::new(&self.path)) {
            Ok(found) => Ok(found.identity == self.identity && found.size == self.size && found.modified == self.modified),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(err),
        }
    }
}

#[cfg(unix)]
fn media_identity(_: &std::fs::File, meta: &std::fs::Metadata) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Ok((meta.dev(), meta.ino()))
}

#[cfg(windows)]
fn media_identity(file: &std::fs::File, _: &std::fs::Metadata) -> io::Result<(u64, u64)> {
    use std::os::windows::io::AsRawHandle;
    #[repr(C)]
    struct Identity {
        attributes: u32,
        creation: [u32; 2],
        access: [u32; 2],
        write: [u32; 2],
        volume: u32,
        size_hi: u32,
        size_lo: u32,
        links: u32,
        index_hi: u32,
        index_lo: u32,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(handle: *mut std::ffi::c_void, info: *mut Identity) -> i32;
    }
    let mut info = std::mem::MaybeUninit::uninit();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let info = unsafe { info.assume_init() };
    let index = (u64::from(info.index_hi) << 32) | u64::from(info.index_lo);
    if index == 0 { return Err(io::Error::from(io::ErrorKind::Unsupported)); }
    Ok((u64::from(info.volume), index))
}

#[cfg(not(any(unix, windows)))]
fn media_identity(_: &std::fs::File, _: &std::fs::Metadata) -> io::Result<(u64, u64)> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

pub(crate) fn path_key(path: &Path) -> PathBuf {
    let path = path.canonicalize().or_else(|_| std::path::absolute(path)).unwrap_or_else(|_| path.to_owned());
    #[cfg(windows)]
    return PathBuf::from(path.to_string_lossy().to_lowercase());
    #[cfg(not(windows))]
    return path;
}

impl Clip {
    /// Call only after a producer has successfully published a new file.
    pub(crate) fn clear_ownership(&mut self){self.rest.remove(OWNED_MEDIA_KEY);}
    pub(crate) fn claim_created_file(&mut self, path: &Path) -> io::Result<()> {
        let media = OwnedMedia::inspect(path)?;
        let mut list = self.owned_media();
        if !list.iter().any(|entry| path_key(Path::new(&entry.path)) == path_key(Path::new(&media.path))) {
            list.push(media);
        }
        self.rest.insert(OWNED_MEDIA_KEY.into(), serde_json::to_value(list)?);
        Ok(())
    }

    pub(crate) fn owned_media(&self) -> Vec<OwnedMedia> {
        self.rest.get(OWNED_MEDIA_KEY).cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
    }

    /// The rendered media already exists. Persist a recovery record before
    /// notifying the UI, so unexpected shutdown cannot lose the sole link.
    pub(crate) fn remember_publication(&mut self) -> io::Result<()> {
        if NO_SAVE.load(std::sync::atomic::Ordering::Relaxed) { return Err(io::Error::from(io::ErrorKind::PermissionDenied)); }
        if self.id.is_empty() { self.id = format!("{:016x}", rand::random::<u64>()); }
        create_publication(&app_dir(), self)
    }

    pub(crate) fn media_references(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(String::as_str).chain(std::iter::once(self.src.as_str()))
            .chain(self.rest.get("source_path").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
    }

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

#[test]
fn bulk_import_deduplicates_and_rolls_back() {
    let dir=crate::live::SessionDir::new("batch-test").unwrap();
    let mut store=Store{cfg:Default::default(),clips:vec![]};
    let batch=|| (0..501).map(|i| Clip{files:vec![format!("{}.mp4",i%500)],..Default::default()}).collect();
    assert!(store.import_batch_at(batch(),&dir.0).is_err());
    assert!(store.clips.is_empty());
    let ids=store.import_batch_at(batch(),&dir.0.join("clips.json")).unwrap();
    assert_eq!(ids[0],ids[500]);
    assert_eq!(store.clips.len(),500);
}

pub type Shared = Arc<Mutex<Store>>;

/// Exactly one writer for a profile, independent of which executable opened it.
/// The OS drops the lock on exit or crash; we never unlink the lock inode.
#[derive(Debug)]
pub(crate) struct ProfileWriter {
    _lock: std::fs::File,
}

impl ProfileWriter {
    pub fn acquire() -> io::Result<Self> {
        let portable = portable_profile()?;
        let dir = portable.clone().unwrap_or_else(app_dir);
        let guard = Self::acquire_at(&dir)?;
        if portable.is_some() {
            std::fs::create_dir_all(&dir)?;
        } else {
            prepare_profile(&legacy_dir(), &dir)?;
        }
        Ok(guard)
    }

    fn acquire_at(dir: &Path) -> io::Result<Self> {
        let actual = if dir.exists() { dir.canonicalize()? } else {
            let parent = dir.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
            std::fs::create_dir_all(parent)?;
            parent.canonicalize()?.join(dir.file_name().unwrap_or(std::ffi::OsStr::new("FastClipper")))
        };
        let parent = actual.parent().ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let mut name = actual.file_name().ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?.to_os_string();
        name.push(".writer.lock");
        let lock = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false)
            .open(parent.join(name))?;
        match lock.try_lock() {
            Ok(()) => Ok(Self { _lock: lock }),
            Err(std::fs::TryLockError::WouldBlock) => Err(io::Error::from(io::ErrorKind::WouldBlock)),
            Err(std::fs::TryLockError::Error(err)) => Err(err),
        }
    }
}

/// Stage a legacy migration beside the destination; only mark the old copy
/// after the complete new profile is visible. Failure never writes defaults.
fn prepare_profile(old: &Path, dir: &Path) -> io::Result<()> {
    prepare_profile_with(old, dir, &credential::System)
}

fn prepare_profile_with(old: &Path, dir: &Path, protection: &impl credential::Protector) -> io::Result<()> {
    let source_mark = old.join(MIGRATED_MARK);
    let imported_mark = ".fastclipper-legacy-import-v1";
    if dir.exists() || !old.is_dir() || source_mark.exists() {
        std::fs::create_dir_all(dir)?;
        // Includes folders imported by a previous release. Never infer that an
        // unrelated isolated profile is entitled to touch this old sibling.
        if old.is_dir() && (source_mark.exists() || dir.join(imported_mark).is_file()) {
            finish_legacy_credential_cleanup(old, protection);
        }
        return Ok(());
    }
    let stage = dir.with_file_name(format!(".fc-profile-{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&stage)?;
    let result = (|| {
        credential::copy_legacy_config(old, &stage, dir, protection)?;
        copy_profile_tree(old, &stage)?;
        write_json(&stage.join(imported_mark), &1u8)?;
        if dir.exists() { return Err(io::Error::from(io::ErrorKind::AlreadyExists)); }
        move_file(&stage, dir)?;
        sync_parent(dir)?;
        Ok(())
    })();
    if result.is_err() { let _ = std::fs::remove_dir_all(&stage); }
    result?;
    // The completed destination was committed before we touch the old token.
    finish_legacy_credential_cleanup(old, protection);
    Ok(())
}

fn finish_legacy_credential_cleanup(old: &Path, protection: &impl credential::Protector) {
    match credential::sanitize_legacy(old, protection) {
        Ok(()) => { let _ = std::fs::write(old.join(MIGRATED_MARK), "1"); }
        Err(_) => {
            if let Ok(mut notice) = SAVE_ERROR.lock() {
                *notice = Some("Не удалось обновить защиту токена в старом профиле TwitchClipper. Исходный файл не изменён.".into());
            }
        }
    }
}

fn copy_profile_tree(from: &Path, into: &Path) -> io::Result<()> {
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let name = entry.file_name();
        if credential::snapshot_name(&name) { continue; }
        let path = into.join(name);
        let kind = entry.file_type()?;
        if kind.is_dir() {
            std::fs::create_dir(&path)?;
            copy_profile_tree(&entry.path(), &path)?;
        } else if kind.is_file() {
            let mut input = std::fs::File::open(entry.path())?;
            let mut output = std::fs::File::create_new(&path)?;
            io::copy(&mut input, &mut output)?;
            output.sync_all()?;
        } else {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "В старом профиле есть нестандартные файлы. Исходная папка не изменена."));
        }
    }
    sync_directory(into)
}

#[cfg(unix)]
fn sync_directory(path: &Path) -> io::Result<()> { std::fs::File::open(path)?.sync_all() }

#[cfg(not(unix))]
fn sync_directory(_: &Path) -> io::Result<()> { Ok(()) }

fn sync_parent(path: &Path) -> io::Result<()> {
    sync_directory(path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new(".")))
}

#[cfg(windows)]
fn windows_move(from: &Path, to: &Path, replace: bool) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" { fn MoveFileExW(old: *const u16, new: *const u16, flags: u32) -> i32; }
    let wide = |p: &Path| -> io::Result<Vec<u16>> {
        let p = std::path::absolute(p)?;
        let out: Vec<_> = p.as_os_str().encode_wide().map(|c| if c == 47 { 92 } else { c }).collect();
        if out.contains(&0) { return Err(io::Error::from(io::ErrorKind::InvalidInput)); }
        // The verbatim Win32 prefix removes an artificial path length limit.
        let mut out = if out.starts_with(&[92, 92, 63, 92]) || out.starts_with(&[92, 92, 46, 92]) { out }
        else if out.starts_with(&[92, 92]) { [92, 92, 63, 92, 85, 78, 67, 92].into_iter().chain(out.into_iter().skip(2)).collect() }
        else { [92, 92, 63, 92].into_iter().chain(out).collect() };
        out.push(0);
        Ok(out)
    };
    let from = wide(from)?;
    let to = wide(to)?;
    let flags = 0x8 | u32::from(replace); // WRITE_THROUGH and (optionally) REPLACE_EXISTING.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), flags) } == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(windows)]
fn move_file(from: &Path, to: &Path) -> io::Result<()> { windows_move(from, to, false) }
#[cfg(not(windows))]
fn move_file(from: &Path, to: &Path) -> io::Result<()> { std::fs::rename(from, to) }

#[cfg(windows)]
fn replace_file(from: &Path, to: &Path) -> io::Result<()> { windows_move(from, to, true) }
#[cfg(not(windows))]
fn replace_file(from: &Path, to: &Path) -> io::Result<()> { std::fs::rename(from, to) }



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
        publish_created(&self.0, target)
    }
}

/// Flush and publish a staged regular file without replacing an existing path.
/// Unix may retain the staging name; its private workspace owns cleanup.
pub(crate) fn publish_created(staged: &Path, target: &Path) -> io::Result<()> {
    std::fs::OpenOptions::new().write(true).open(staged)?.sync_all()?;
    #[cfg(windows)]
    move_file(staged, target)?;
    #[cfg(not(windows))]
    std::fs::hard_link(staged, target)?;
    sync_parent(target)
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
    file.sync_all()?;
    drop(file);
    replace_file(tmp.path(), p)?;
    sync_parent(p)
}

pub(crate) fn write_description(path: &Path, text: &str) -> io::Result<()> {
    let (tmp, mut file) = PendingFile::create(path, "tmp")?;
    file.write_all(text.as_bytes())?;
    drop(file);
    tmp.publish_new(path)
}

/// Import into the managed media library without changing files already
/// referenced by an edit. Same bytes and extension reuse the stable copy.
pub(crate) fn import_asset(source: &Path, folder: &Path) -> io::Result<PathBuf> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let ext = source.extension().and_then(|v| v.to_str())
        .filter(|ext| (1..=8).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric()))
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?.to_ascii_lowercase();
    let mut input = std::fs::File::open(source)?;
    if !input.metadata()?.is_file() { return Err(io::Error::from(io::ErrorKind::InvalidInput)); }
    std::fs::create_dir_all(folder)?;
    let (staged, mut output) = PendingFile::create(&folder.join("asset"), "asset")?;
    let mut buf = vec![0u8; 128 * 1024];
    let mut sha = Sha256::new();
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 { break; }
        sha.update(&buf[..n]);
        output.write_all(&buf[..n])?;
    }
    drop(output);
    let digest = sha.finalize();
    let stem = shortened(&source.file_stem().unwrap_or_default().to_string_lossy(), 38);
    let target = folder.join(format!("{stem}-{digest:x}.{ext}"));
    match staged.publish_new(&target) {
        Ok(()) => Ok(target),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            if !target.symlink_metadata()?.file_type().is_file() {
                return Err(err);
            }
            let mut found = std::fs::File::open(&target)?;
            let mut verify = Sha256::new();
            loop {
                let n = found.read(&mut buf)?;
                if n == 0 { break; }
                verify.update(&buf[..n]);
            }
            if verify.finalize() == digest { Ok(target) } else { Err(err) }
        }
        Err(err) => Err(err),
    }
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

fn receipt_path(dir: &Path, id: &str) -> Option<PathBuf> {
    (id.len() == 16 && id.bytes().all(|c| c.is_ascii_hexdigit()))
        .then(|| dir.join("published").join(format!("{id}.json")))
}

fn create_publication(dir: &Path, clip: &Clip) -> io::Result<()> {
    let path = receipt_path(dir, &clip.id).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    std::fs::create_dir_all(path.parent().unwrap())?;
    sync_directory(dir)?;
    write_description(&path, &serde_json::to_string(clip)?)
}

fn retire_publication(dir: &Path, id: &str) -> io::Result<()> {
    let Some(path) = receipt_path(dir, id) else { return Ok(()); };
    match std::fs::remove_file(&path) {
        Ok(()) => sync_parent(&path),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

fn recover_publications(dir: &Path, clips: &mut Vec<Clip>) -> io::Result<()> {
    let receipts = match std::fs::read_dir(dir.join("published")) {
        Ok(receipts) => receipts,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    let mut verified = Vec::<Clip>::new();
    let mut obsolete = Vec::<String>::new();
    for entry in receipts {
        let entry = entry?;
        if !entry.file_type()?.is_file() { continue; }
        let Some(clip) = read_json::<Clip>(&entry.path()) else { continue; };
        if !clip.edited() || receipt_path(dir, &clip.id).as_ref() != Some(&entry.path()) { continue; }
        if clips.iter().any(|c| c.id == clip.id) {
            obsolete.push(clip.id);
            continue;
        }
        let Some(output) = clip.files.first() else { continue; };
        let output = path_key(Path::new(output));
        let own = clip.owned_media();
        if own.iter().any(|a| path_key(Path::new(&a.path)) == output && a.still_owned().unwrap_or(false)) {
            verified.push(clip);
        }
    }
    if !verified.is_empty() {
        let mut next = verified.clone();
        next.extend(clips.iter().cloned());
        write_json(&dir.join("clips.json"), &next)?;
        *clips = next;
    }
    for id in obsolete.into_iter().chain(verified.into_iter().map(|c| c.id)) {
        let _ = retire_publication(dir, &id);
    }
    Ok(())
}

static SAVE_ERROR: Mutex<Option<String>> = Mutex::new(None);

pub fn take_save_error() -> Option<String> { SAVE_ERROR.lock().ok()?.take() }

impl Store {
    pub fn load() -> Self {
        let dir = app_dir();
        // The entry point holds ProfileWriter and has prepared/migrated this directory.
        let _ = std::fs::create_dir_all(&dir);
        // У кого программа стояла до появления приветственного окна, тот папку давно выбрал: в его настройках
        // ещё нет самого ключа setup_done. Если ключ есть и он false, окно просто не прошли до конца: покажем снова.
        let path = dir.join("config.json");
        let raw: Option<Value> = read_user_json(&path);
        let old_cfg = raw.as_ref().is_some_and(|v| v.get("setup_done").is_none());
        let migrate_live = raw.as_ref().is_some_and(|v| !v.get("live").is_some_and(Value::is_object));
        let config_unread = UNREAD.lock().unwrap_or_else(|e|e.into_inner()).contains(&path);
        let fresh=raw.is_none()&&!config_unread&&!path.exists();
        let first_rating=raw.as_ref().is_some_and(|v|v.get("rate_clips").is_none());
        let mut cfg: Config = raw.map(|v| Config::from_disk(v, &path, &credential::System)).unwrap_or_default();
        if fresh {cfg.neural_enabled=true;}
        if fresh || first_rating {cfg.rate_clips=cfg.neural_enabled;}
        if config_unread { cfg.twitch_storage = credential::Status::Blocked; }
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
        let mut clips: Vec<Clip> = read_user_json(&dir.join("clips.json")).unwrap_or_default();
        if let Err(err) = recover_publications(&dir, &mut clips) {
            if let Ok(mut notice) = SAVE_ERROR.lock() {
                *notice = Some(format!("Восстановление списка готовых клипов отложено. {}", disk_hint(&err)));
            }
        }
        if let Err(e) = layout::migrate_clips(&dir, Path::new(&cfg.out_dir), &mut clips) {
            if let Ok(mut notice) = SAVE_ERROR.lock() {
                notice.get_or_insert_with(||format!("Перенос клипов отложен. {}",disk_hint(&e)));
            }
        }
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
        if let Some((msg, err)) = failed {
            if let Ok(mut notice) = SAVE_ERROR.lock() {
                *notice = Some(format!("{msg} {}", disk_hint(&err)));
            }
        }
    }

    fn prepared_clip(&self, mut c: Clip) -> (usize, Clip) {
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
        (after.map_or(0, |i| i + 1), c)
    }

    pub(crate) fn import_batch(&mut self, incoming: Vec<Clip>) -> io::Result<Vec<String>> {
        self.ensure_catalog_removal()?;
        self.import_batch_at(incoming, &app_dir().join("clips.json"))
    }

    fn import_batch_at(&mut self, incoming: Vec<Clip>, catalog: &Path) -> io::Result<Vec<String>> {
        let mut known=std::collections::HashMap::new();
        for c in &self.clips { known.entry(c.files.clone()).or_insert_with(||c.id.clone()); }
        let mut fresh=Vec::new();
        let mut ids=Vec::new();
        for c in incoming {
            let id=known.entry(c.files.clone()).or_insert_with(|| {
                let (_, clip)=self.prepared_clip(c);
                let id=clip.id.clone();
                fresh.push(clip);
                id
            });
            ids.push(id.clone());
        }
        let count=fresh.len();
        if count>0 {
            self.clips.splice(..0, fresh.into_iter().rev());
            if let Err(e)=write_json(catalog,&self.clips) {
                self.clips.drain(..count);
                return Err(e);
            }
        }
        Ok(ids)
    }

    pub fn add_clip(&mut self, c: Clip) -> Clip {
        let (at, c) = self.prepared_clip(c);
        self.clips.insert(at, c.clone());
        self.save();
        c
    }

    /// The editor must only retire a draft after this confirms the catalog write.
    pub(crate) fn add_clip_checked(&mut self, c: Clip) -> io::Result<Clip> {
        self.ensure_saving()?;
        let dir = app_dir();
        let clip = self.add_clip_checked_at(c, &dir.join("clips.json"))?;
        let _ = retire_publication(&dir, &clip.id);
        Ok(clip)
    }

    fn add_clip_checked_at(&mut self, c: Clip, catalog: &Path) -> io::Result<Clip> {
        let (at, c) = self.prepared_clip(c);
        self.clips.insert(at, c.clone());
        if let Err(err) = write_json(catalog, &self.clips) {
            self.clips.remove(at);
            return Err(err);
        }
        Ok(c)
    }

    pub(crate) fn ensure_catalog_removal(&self) -> io::Result<()> {
        self.ensure_saving()?;
        if UNREAD.lock().unwrap_or_else(|e|e.into_inner()).contains(&app_dir().join("clips.json")) {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        Ok(())
    }

    /// Commit only the optional second pass, rolling back a failed catalog write.
    pub(crate) fn commit_review(&mut self, pos:usize, result:crate::review::Review)->io::Result<()>{
        self.ensure_catalog_removal()?;
        self.commit_review_at(pos,result,&app_dir().join("clips.json"))
    }
    fn commit_review_at(&mut self, pos:usize, result:crate::review::Review, path:&Path)->io::Result<()>{
        let old=self.clips[pos].neural_review.replace(result);
        if let Err(e)=write_json(path,&self.clips){
            self.clips[pos].neural_review=old;
            return Err(e);
        }
        Ok(())
    }

    pub(crate) fn remove_catalog_clips(&mut self, ids: &std::collections::HashSet<String>) -> io::Result<Vec<Clip>> {
        self.ensure_catalog_removal()?;
        self.remove_catalog_clips_at(ids, &app_dir())
    }

    pub(crate) fn remove_catalog_clips_at(&mut self, ids: &std::collections::HashSet<String>, dir: &Path) -> io::Result<Vec<Clip>> {
        let (kept, removed): (Vec<_>, Vec<_>) = self.clips.iter().cloned().partition(|c| !ids.contains(&c.id));
        if removed.is_empty() { return Ok(removed); }
        let mut staged = Vec::<(PathBuf,PathBuf)>::new();
        let commit = (|| {
            for clip in &removed {
                let Some(receipt) = receipt_path(dir,&clip.id) else { continue; };
                match receipt.symlink_metadata() {
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(e) => return Err(e),
                    Ok(m) if !m.is_file() => return Err(io::Error::from(io::ErrorKind::InvalidData)),
                    Ok(_) => {}
                }
                // A coincidentally named file is not a publication receipt.
                if !read_json::<Clip>(&receipt).is_some_and(|entry| entry.id == clip.id) { continue; }
                // Suppress recovery before committing the catalog, but keep
                // the receipt bytes until the commit succeeds. On a crash
                // before commit the old catalog row itself is still present.
                let backup = receipt.with_file_name(format!(".deleting-{}-{:016x}.receipt",clip.id,rand::random::<u64>()));
                move_file(&receipt,&backup)?;
                staged.push((receipt,backup));
                sync_parent(&staged.last().unwrap().1)?;
            }
            write_json(&dir.join("clips.json"), &kept)
        })();
        if let Err(error) = commit {
            for (receipt, backup) in staged.into_iter().rev() {
                if receipt.symlink_metadata().is_err_and(|e|e.kind()==io::ErrorKind::NotFound) {
                    if move_file(&backup,&receipt).is_ok() { let _ = sync_parent(&receipt); }
                }
            }
            return Err(error);
        }
        self.clips = kept;
        // These private backups no longer participate in recovery. A cleanup
        // error must not roll back a completed catalog transaction.
        for (_, backup) in staged { let _ = std::fs::remove_file(&backup); }
        Ok(removed)
    }

    pub(crate) fn save_preferences(&self) -> io::Result<()> {
        self.ensure_saving()?;
        self.cfg.save_config(&app_dir().join("config.json"))
    }

    pub(crate) fn connect_twitch(&mut self, info: crate::twitch::TokenInfo) -> io::Result<()> {
        self.ensure_saving()?;
        self.cfg.set_twitch_at(&app_dir().join("config.json"), Some(credential::Login {
            token: info.token, login: info.login, client: info.client_id,
        }), &credential::System)
    }

    pub(crate) fn disconnect_twitch(&mut self) -> io::Result<()> {
        self.ensure_saving()?;
        self.cfg.set_twitch_at(&app_dir().join("config.json"), None, &credential::System)
    }

    fn ensure_saving(&self) -> io::Result<()> {
        if NO_SAVE.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        std::fs::create_dir_all(app_dir())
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
pub const MEDIA_DIRS: &[&str] = &["Twitch", "Kick", "Записи", "YouTube", "Фильмы", "Сериалы", "Отредактированные", "Подборки", "Нарезки"];
pub const CATEGORIES: &[&str] = &["баннеры", "стоки"];

/// Папка настроек прежней версии программы (тогда она называлась TwitchClipper).
pub fn legacy_dir() -> PathBuf {
    app_dir().with_file_name("TwitchClipper")
}

const MIGRATED_MARK: &str = ".migrated_to_fastclipper";

/// Помечает старую папку настроек как уже перенесённую: больше её содержимое в новую папку не копируется.
pub fn mark_legacy_migrated() {
    if portable_profile().ok().flatten().is_some() { return; }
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
    // Export names also need room for "_edit99999.mp4". Unix caps one
    // path component in bytes, unlike the Windows UTF-16 whole path budget.
    let bytes = if cfg!(unix) {239} else {usize::MAX};
    if s.encode_utf16().count() <= max && s.len() <= bytes { return s; }
    let mut budget = max.saturating_sub(9);
    let mut byte_budget = bytes.saturating_sub(9);
    let mut short = String::new();
    for c in s.chars() {
        if c.len_utf16() > budget || c.len_utf8() > byte_budget { break; }
        short.push(c);
        budget -= c.len_utf16();
        byte_budget -= c.len_utf8();
    }
    safe_name(&format!("{short}_{:08x}", crc32fast::hash(s.as_bytes())))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExportFormat { Mp4, Mov, Mkv }

impl ExportFormat {
    pub const ALL: [Self; 3] = [Self::Mp4, Self::Mov, Self::Mkv];
    pub fn extension(self) -> &'static str {
        match self { Self::Mp4 => "mp4", Self::Mov => "mov", Self::Mkv => "mkv" }
    }
}

pub fn new_edit_path(root: &Path, login: &str, stem: &str, format: ExportFormat) -> Result<PathBuf, String> {
    let root_len = root.to_string_lossy().encode_utf16().count();
    let room = 250usize.saturating_sub(root_len + 2);
    if room < 40 { return Err("слишком длинный путь. Выбери папку экспорта ближе к корню диска.".into()); }
    let dir = root.join(shortened(login, (room-30).min(80)));
    std::fs::create_dir_all(&dir).map_err(|e|format!("не удалось создать папку экспорта. {}", disk_hint(&e)))?;
    let max = 250usize.saturating_sub(dir.to_string_lossy().encode_utf16().count()+16);
    let stem = shortened(&layout::named(login,stem),max);
    for n in 1..=99_999 {
        let out = dir.join(format!("{stem}_edit{n}.{}", format.extension()));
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
        let next = || new_edit_path(&dir, "aux.txt", &stem, ExportFormat::Mp4).unwrap();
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
            _ => { self.accent = value; self.accent_preset.clear(); }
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
    pub shield: bool,
    pub screening: bool,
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
            code: true, clap: true,
            shield: true, screening: true, helper: true, share: true, tuck: true,
            peek: true, sweep: true, short: false,
        }
    }
}


#[test]
fn catalog_delete_retains_publication_receipt_when_catalog_write_fails() {
    let tmp = crate::live::SessionDir::new("catalog-delete-receipt").unwrap();
    let clip = Clip { id:"9876543210abcdef".into(), ..Default::default() };
    let mut catalog = Store { cfg: Default::default(), clips: vec![clip.clone()] };
    let ids = [clip.id.clone()].into_iter().collect();
    create_publication(&tmp.0,&clip).unwrap();
    let receipt = receipt_path(&tmp.0,&clip.id).unwrap();
    let bytes = std::fs::read(&receipt).unwrap();
    let target = tmp.0.join("clips.json");
    std::fs::create_dir(&target).unwrap(); // regular-file replacement must fail
    assert!(catalog.remove_catalog_clips_at(&ids,&tmp.0).is_err());
    assert_eq!(catalog.clips.len(),1);
    assert_eq!(std::fs::read(&receipt).unwrap(),bytes);
    assert_eq!(std::fs::read_dir(receipt.parent().unwrap()).unwrap().count(),1);
    std::fs::remove_dir(&target).unwrap();
    catalog.remove_catalog_clips_at(&ids,&tmp.0).unwrap();
    assert!(catalog.clips.is_empty() && !receipt.exists());
    let saved:Vec<Clip> = read_json(&target).unwrap();
    assert!(saved.is_empty());
}

#[cfg(test)]
mod profile_integrity_tests {
    use super::*;
    fn case() -> PathBuf {
        let path = std::env::temp_dir().join(format!("fc-profile-fixture-{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&path).unwrap();
        path
    }

    #[test]
    fn one_writer_per_profile_different_profiles_independent_and_reopen_uses_fresh_data() {
        let root = case();
        let profile = root.join("one");
        let other_profile = root.join("two");
        let first = ProfileWriter::acquire_at(&profile).unwrap();
        assert_eq!(ProfileWriter::acquire_at(&profile).unwrap_err().kind(), io::ErrorKind::WouldBlock);
        let other = ProfileWriter::acquire_at(&other_profile).unwrap();
        std::fs::create_dir(&profile).unwrap();
        let path = profile.join("clips.json");
        write_json(&path, &vec![Clip { id: "first".into(), ..Default::default() }]).unwrap();
        drop(first);
        let reopened = ProfileWriter::acquire_at(&profile).unwrap();
        assert_eq!(read_user_json::<Vec<Clip>>(&path).unwrap()[0].id, "first");
        drop(reopened);
        drop(other);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn migration_preserves_old_tree_and_marks_only_complete_copy() {
        let root = case();
        let old = root.join("TwitchClipper");
        let dir = root.join("FastClipper");
        std::fs::create_dir_all(old.join("drafts")).unwrap();
        std::fs::write(old.join("drafts/example.json"), "example draft").unwrap();
        std::fs::write(old.join("config.json"), r#"{"theme":"light"}"#).unwrap();
        let bad_parent = root.join("ordinary-file");
        std::fs::write(&bad_parent, b"cannot create child here").unwrap();
        assert!(prepare_profile(&old, &bad_parent.join("FastClipper")).is_err());
        assert!(!old.join(MIGRATED_MARK).exists());
        prepare_profile(&old, &dir).unwrap();
        assert_eq!(std::fs::read(dir.join("drafts/example.json")).unwrap(), b"example draft");
        assert_eq!(std::fs::read(old.join("config.json")).unwrap(), br#"{"theme":"light"}"#);
        assert_eq!(read_user_json::<Value>(&dir.join("config.json")).unwrap()["theme"], "light");
        assert!(old.join(MIGRATED_MARK).is_file());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn managed_assets_with_same_display_name_keep_both_original_versions() {
        let root = case();
        let a = root.join("first");
        let b = root.join("second");
        let out = root.join("managed");
        std::fs::create_dir(&a).unwrap();
        std::fs::create_dir(&b).unwrap();
        let a = a.join("video.mp4");
        let b = b.join("video.mp4");
        std::fs::write(&a, b"old edit uses this file").unwrap();
        std::fs::write(&b, b"new edit uses the other copy").unwrap();
        let old = import_asset(&a, &out).unwrap();
        let new = import_asset(&b, &out).unwrap();
        assert_ne!(old, new);
        assert_eq!(std::fs::read(&old).unwrap(), b"old edit uses this file");
        assert_eq!(std::fs::read(&new).unwrap(), b"new edit uses the other copy");
        assert_eq!(import_asset(&b, &out).unwrap(), new);
        assert_eq!(std::fs::read_dir(&out).unwrap().count(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn published_media_is_recovered_once_without_consuming_a_draft() {
        let root = case();
        let file = root.join("output.mp4");
        let draft = root.join("draft.json");
        std::fs::write(&file, b"record of completed synthetic export").unwrap();
        std::fs::write(&draft, b"unsaved project").unwrap();
        let mut c = Clip {
            id: "0123456789abcdef".into(),
            source: "Редактор".into(),
            files: vec![file.to_string_lossy().into_owned()],
            ..Default::default()
        };
        c.claim_created_file(&file).unwrap();
        create_publication(&root, &c).unwrap();
        let mut clips = Vec::new();
        recover_publications(&root, &mut clips).unwrap();
        assert_eq!(clips.len(), 1);
        assert!(read_json::<Vec<Clip>>(&root.join("clips.json")).is_some());
        assert_eq!(std::fs::read(&draft).unwrap(), b"unsaved project");
        // Even a receipt left behind at the end of the last process is harmless.
        create_publication(&root, &c).unwrap();
        recover_publications(&root, &mut clips).unwrap();
        assert_eq!(clips.len(), 1);
        assert!(!receipt_path(&root, &c.id).unwrap().exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn checked_publication_rolls_back_catalog_on_failure_then_writes_retry() {
        let root = case();
        let blocked = root.join("not-a-directory");
        std::fs::write(&blocked, b"existing content").unwrap();
        let clip = || Clip { id: "new".into(), ..Default::default() };
        let mut store = Store { cfg: Config::default(), clips: vec![Clip { id: "old".into(), ..Default::default() }] };
        assert!(store.add_clip_checked_at(clip(), &blocked.join("clips.json")).is_err());
        assert_eq!(store.clips.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["old"]);
        assert_eq!(std::fs::read(&blocked).unwrap(), b"existing content");
        let catalog = root.join("clips.json");
        store.add_clip_checked_at(clip(), &catalog).unwrap();
        let on_disk: Vec<Clip> = read_user_json(&catalog).unwrap();
        assert_eq!(on_disk.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["new", "old"]);
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[cfg(test)]
mod credential_tests;
