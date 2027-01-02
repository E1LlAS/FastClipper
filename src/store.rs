//! Настройки и список клипов на диске. Файлы совместимы с прежней версией на Python.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

mod credential;
mod background;
mod document;
mod unlink;
mod recording;
pub(crate) mod recording_queue;
pub(crate) use recording::{RecordingCheck, RecordingVersion};
pub(crate) use unlink::remove_verified_group;
mod output;
pub(crate) use document::{folder_id,verify_project_files,expect_draft,remove_document,read_connection,observed_connection,remove_matching,verify_document};
pub(crate) use background::{Preferences, PreferenceState, publish_render};

// The connection vault has a separate payload format. DPAPI binds it to
// this Windows account and the profile. Never serialize cleartext to cfg.
pub(crate) fn connection_vault(bytes:&[u8],seal:bool)->std::io::Result<Vec<u8>> {
    use credential::Protector;
    if seal { credential::System.protect(&app_dir(),bytes) }
    else { credential::System.unprotect(&app_dir(),bytes) }
}


/// Выставляется при удалении программы: после этого на диск ничего не сохраняется.
pub static NO_SAVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn portable_profile() -> io::Result<Option<PathBuf>> {
    if let Some(value) = std::env::var_os("FC_PROFILE_DIR") {
        let path = PathBuf::from(value);
        if !path.is_absolute() || path.parent().is_none() {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, crate::t("FC_PROFILE_DIR должен указывать на отдельную папку полным путём.")));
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
    neural() && !NEURAL_CPU.load(Relaxed)
}
pub fn neural() -> bool { NEURAL.load(std::sync::atomic::Ordering::Relaxed) }
pub fn require_neural() -> Result<(),String> {
    if neural() {Ok(())} else {Err(crate::t("Включи нейросети в «Настройки → Нейросети».").into())}
}
pub fn models_dir() -> PathBuf { crate::storage::models() }
pub fn cache_dir() -> PathBuf { crate::storage::cache() }
pub fn tools_dir() -> PathBuf {
    app_dir().join("tools")
}

#[derive(PartialEq, Clone, Debug, Serialize, Deserialize, Default)]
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

fn deserialize_config_rest<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Map<String, Value>, D::Error> {
    let mut rest = Map::<String, Value>::deserialize(de)?;
    // Preserve other versions' fields, excluding retired and credential keys.
    rest.retain(|key, _| key != "glass_opaque" && !credential::reserved(key));
    Ok(rest)
}

#[derive(PartialEq, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    #[serde(default,skip_serializing_if="crate::bindings::Bindings::empty")]
    pub shortcuts:crate::bindings::Bindings,
    pub streamers: Vec<Streamer>,
    pub streamer_sort: u8,
    #[serde(default,skip_serializing_if="crate::app::desktop::Desktop::empty")]
    pub desktop:crate::app::desktop::Desktop,
    #[serde(default, skip_serializing_if="std::collections::BTreeSet::is_empty")]
    pub folded_cards: std::collections::BTreeSet<String>,
    pub live_first: bool,
    /// Length of a manual replay from a channel, independent of OBS.
    pub replay_minute: bool,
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
    /// Separate permission for evaluating temporary probes before publication.
    #[serde(default)]
    pub ready_smart: bool,
    #[serde(skip)]
    pub smart_selection: bool,
    #[serde(default)]
    pub model_setup_started: bool,
    /// Separate from the old generic marker. Explicit removal must survive restart.
    pub tinyasr_setup_done: bool,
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
    pub(crate) token_refresh: String,
    #[serde(skip)]
    pub(crate) token_user_id: String,
    #[serde(skip)]
    pub(crate) twitch_storage: credential::Status,
    pub twitch_clips: bool,
    pub theme: String,
    pub ui_language: crate::i18n::Language,
    #[serde(deserialize_with = "deserialize_ui_layout")]
    pub ui_layout: String,
    pub ui_font: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub imported_ui_fonts: Vec<crate::w::ui_fonts::ImportedFont>,
    pub yt_chat: bool,
    pub yt_chat_rect: Option<[f32; 4]>,
    pub editor_scale: f32,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub editor_favorites: Vec<String>,
    #[serde(skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub editor_tips_seen: std::collections::BTreeSet<String>,
    pub streamers_collapsed: bool,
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
    /// Only a preference for the header. The connection and hotkey live separately.
    #[serde(default = "yes")]
    pub show_obs_button: bool,
    #[serde(default)]
    pub glass_wallpaper: String,
    #[serde(default)]
    pub glass_motion: String,
    pub winter_snow: bool,
    pub performance: crate::performance::Settings,
    pub storage_limits: crate::storage::Limits,
    /// обновляться прямо из программы, без браузера (выключено по умолчанию: антивирус может ругаться)
    pub direct_update: bool,
    /// Когда программу запускали в прошлый раз, секунды Unix. 0 – ещё ни разу.
    pub last_seen: i64,
    #[serde(skip)]
    pub incompatible: Map<String, Value>,
    #[serde(flatten, deserialize_with = "deserialize_config_rest", serialize_with = "credential::safe_rest")]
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
            replay_minute: false,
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
            ready_smart: false,
            smart_selection: false,
            model_setup_started: false,
            tinyasr_setup_done: false,
            gpu_encode: true,
            export_ffmpeg: String::new(),
            speech_title: true,
            margins_v: 1,
            vod_top: 10,
            token: String::new(),
            token_login: String::new(),
            token_client: String::new(),
            token_refresh: String::new(),
            token_user_id: String::new(),
            twitch_storage: Default::default(),
            twitch_clips: true,
            theme: "dark".into(),
            ui_language: crate::i18n::Language::default(),
            ui_layout: "classic".into(),
            ui_font: "auto".into(),
            imported_ui_fonts: vec![],
            editor_favorites: vec![],
            editor_tips_seen: Default::default(),
            streamers_collapsed: false,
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
            show_obs_button: true,
            glass_wallpaper:String::new(),
            glass_motion: String::new(),
            shortcuts: Default::default(),
            winter_snow: true,
            performance: Default::default(),
            storage_limits: Default::default(),
            direct_update: false,
            last_seen: 0,
            incompatible: Map::new(),
            rest: Map::new(),
        }
    }
}

#[test]
fn clip_library_and_editor_options_survive_a_profile_upgrade() {
    let path = Path::new("editor-options-test.json");
    let mut cfg = Config::decode(serde_json::json!({"theme":"ny_dark","extension_key":73}), path);
    assert!(!cfg.streamers_collapsed);
    assert!(cfg.editor_favorites.is_empty() && cfg.editor_tips_seen.is_empty());
    cfg.editor_favorites = vec!["captions".into(), "frames".into()];
    cfg.editor_tips_seen.insert("sound".into());
    cfg.streamers_collapsed = true;
    let reloaded = Config::decode(serde_json::to_value(cfg).unwrap(), path);
    assert_eq!(reloaded.editor_favorites, ["captions", "frames"]);
    assert_eq!(reloaded.editor_tips_seen.len(), 1);
    assert!(reloaded.editor_tips_seen.contains("sound"));
    assert!(reloaded.streamers_collapsed);
    assert_eq!(reloaded.theme, "ny_dark");
    assert_eq!(reloaded.rest["extension_key"], 73);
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
        cfg.apply_twitch_login(login.unwrap_or_default());
        cfg
    }

    fn apply_twitch_login(&mut self, login: credential::Login) {
        self.token = login.token;
        self.token_login = login.login;
        self.token_client = login.client;
        self.token_refresh = login.refresh;
        self.token_user_id = login.user_id;
    }

    fn save_config(&self, path: &Path) -> io::Result<()> {
        write_json(path, &self.config_document()?)
    }

    fn config_document(&self) -> io::Result<Value> {
        // A runtime token can only be committed through set_twitch_at.
        if (!self.token.is_empty() || !self.token_refresh.is_empty() || !self.token_user_id.is_empty())
            && !matches!(self.twitch_storage, credential::Status::Saved(_))
        {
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
        Ok(data)
    }

    pub(crate) fn twitch_storage_notice(&self) -> Option<&'static str> { self.twitch_storage.account_notice() }
    pub(crate) fn twitch_connect_available(&self) -> bool { self.twitch_storage.can_connect() }

    fn set_twitch_at(&mut self, path: &Path, login: Option<credential::Login>, protection: &impl credential::Protector) -> io::Result<()> {
        if matches!(self.twitch_storage, credential::Status::Blocked) { return Err(credential::unavailable()); }
        let mut next = self.clone();
        if let Some(login) = &login {
            let profile = path.parent().ok_or_else(credential::unavailable)?;
            let envelope = credential::seal(protection, profile, login)?;
            next.twitch_storage = credential::Status::Saved(envelope);
        } else {
            next.twitch_storage = credential::Status::Empty;
        }
        next.apply_twitch_login(login.unwrap_or_default());
        // A renamed account keeps its choice across token rotation. A matching
        // login alone cannot transfer consent from a legacy or disconnected profile.
        let same_account = matches!(self.twitch_storage, credential::Status::Saved(_))
            && !self.token_user_id.is_empty()
            && self.token_user_id == next.token_user_id
            && self.token_client == next.token_client;
        next.twitch_clips = same_account && self.twitch_clips;
        next.save_config(path)?;
        *self = next;
        Ok(())
    }

    pub fn live_for(&self, login: &str) -> &crate::live::Settings {
        if !self.shared_live
            && let Some(channel) = self.streamers.iter().find(|s| s.login == login) {
            let profile = channel.linked_to.as_ref()
                .and_then(|key| self.streamers.iter().find(|s| &s.login == key)).unwrap_or(channel);
            if let Some(settings) = &profile.live { return settings; }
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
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
    // Transient UI intent carried by the individual editor-open request.
    // Saved metadata must never be able to request a remote chat download.
    #[serde(skip)]
    pub(crate) open_chat: Option<crate::chat_lines::ReadFrom>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

pub(crate) fn publication_link(value:&str)->String {
    let Ok(mut parsed)=url::Url::parse(value) else{return String::new();};
    if !matches!(parsed.scheme(),"http"|"https") || !parsed.username().is_empty() || parsed.password().is_some(){
        return String::new();
    }
    let youtube=parsed.host_str().is_some_and(|s|s=="youtube.com" || s.ends_with(".youtube.com") || s=="youtu.be");
    let video=if youtube {
        parsed.query_pairs().find(|(k,_)|k=="v").map(|(_,v)|v.into_owned())
    } else {None};
    parsed.set_query(None);
    parsed.set_fragment(None);
    if let Some(video)=video {parsed.query_pairs_mut().append_pair("v",&video);}
    parsed.into()
}

const VIDEO_REVISION_KEY: &str = "local_media_revision";
pub(crate) const CHAT_REVISIONS: &str = "chat_media_revisions";
const OWNED_MEDIA_KEY: &str = "fastclipper_created_files_v1";

/// Ownership is explicit, never inferred from filenames, output folders,
/// sidecar names, or a reference to the original recording.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(crate) struct OwnedMedia {
    pub path: String,
    identity: (u64, u64),
    size: u64,
    modified: (u64, u32),
}

pub(crate) fn note_catalog_error(error: &io::Error) {
    if let Ok(mut notice) = SAVE_ERROR.lock() {
        *notice = Some(crate::tf!("Список клипов не сохранился. {}", disk_hint(error)));
    }
}

/// A read-only version for display and analysis. It never grants ownership.
pub(crate) fn media_revision(identity: (u64, u64), size: u64, modified: (u64, u32)) -> String {
    let (volume, index) = identity;
    let (seconds, nanos) = modified;
    format!("{volume}:{index}:{size}:{seconds}:{nanos}")
}

impl OwnedMedia {
    pub(crate) fn bytes(&self) -> u64 { self.size }

    pub(crate) fn video_revision(&self) -> String {
        media_revision(self.identity, self.size, self.modified)
    }

    pub(crate) fn inspect(path: &Path) -> io::Result<Self> {
        if !path.symlink_metadata()?.file_type().is_file() {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        let path = path.canonicalize()?;
        let file = std::fs::File::open(&path)?;
        Self::from_handle(&file, path.into_os_string().into_string().map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?)
    }

    fn from_handle(file: &std::fs::File, path: String) -> io::Result<Self> {
        let metadata = file.metadata()?;
        let time = metadata.modified()?.duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| io::Error::from(io::ErrorKind::InvalidData))?;
        Ok(Self {
            path,
            identity: media_identity(file, &metadata)?,
            size: metadata.len(),
            modified: (time.as_secs(), time.subsec_nanos()),
        })
    }

    /// Capture the proof *before* publication. Updating the name preserves the file ID.
    fn staged_output(staged: &Path, target: &Path) -> io::Result<Self> {
        if staged.parent() != target.parent() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let name = target.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let mut media = Self::inspect(staged)?;
        media.path = Path::new(&media.path).with_file_name(name).into_os_string()
            .into_string().map_err(|_| io::ErrorKind::InvalidData)?;
        Ok(media)
    }

    /// Index a specific local recording, not another file subsequently put in its place.
    pub(crate) fn cache_key(&self) -> String {
        format!("file2:{}:{}", self.video_revision(), self.path)
    }

    pub(crate) fn remove_owned(&self) -> io::Result<bool> {
        unlink::checked(Path::new(&self.path), |file| {
            Ok(Self::from_handle(file, self.path.clone())? == *self)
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
pub(crate) fn media_identity(_: &std::fs::File, meta: &std::fs::Metadata) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Ok((meta.dev(), meta.ino()))
}

#[cfg(windows)]
pub(crate) fn media_identity(file: &std::fs::File, _: &std::fs::Metadata) -> io::Result<(u64, u64)> {
    let (volume, index) = file_identity(file)?;
    // A zero index cannot establish ownership for destructive operations.
    if index == 0 {
        return Err(io::Error::from(io::ErrorKind::Unsupported));
    }
    Ok((volume, index))
}

#[cfg(windows)]
pub(crate) fn file_identity(file: &std::fs::File) -> io::Result<(u64, u64)> {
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
    // SAFETY: File keeps the handle live. Identity matches BY_HANDLE_FILE_INFORMATION.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), info.as_mut_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: Windows initialized the whole structure on the success path above.
    let info = unsafe { info.assume_init() };
    let index = (u64::from(info.index_hi) << 32) | u64::from(info.index_lo);
    Ok((u64::from(info.volume), index))
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn media_identity(_: &std::fs::File, _: &std::fs::Metadata) -> io::Result<(u64, u64)> {
    Err(io::Error::from(io::ErrorKind::Unsupported))
}

pub(crate) fn path_key(path: &Path) -> PathBuf {
    let path = path.canonicalize().or_else(|_| std::path::absolute(path)).unwrap_or_else(|_| path.to_owned());
    #[cfg(windows)]
    return PathBuf::from(path.to_string_lossy().to_lowercase());
    #[cfg(not(windows))]
    return path;
}

pub(crate) fn twitch_recording_id(s: &str) -> Option<&str> {
    (!s.is_empty() && s.len() <= 20 && s.bytes().all(|c| c.is_ascii_digit())
        && s.bytes().any(|b| b != b'0')).then_some(s)
}

impl Clip {
    pub(crate) fn broadcast_start(&self) -> Option<i64> {
        let at = self.rest.get("broadcast_start")?.as_i64()?;
        (at > 0 && chrono::DateTime::from_timestamp(at, 0).is_some()).then_some(at)
    }

    // Both history and crash recovery save the same public identity. A copied
    // URL may contain a signed query, so reconstruct it exclusively from the ID.
    pub(crate) fn sanitize_recording_identity(&mut self) {
        self.rest.remove("recording_url");
        if let Some(id) = self.rest.get("recording_id").and_then(Value::as_str).and_then(twitch_recording_id) {
            let url = crate::twitch::vod_page(id);
            self.rest.insert("recording_url".into(), url.into());
        } else {
            self.rest.remove("recording_id");
        }
        if self.broadcast_start().is_none() {
            self.rest.remove("broadcast_start");
        }
    }

    pub(crate) fn replace_editor_source(&mut self, path: &str) {
        // Changing src can detach the tracked file from this editor copy.
        // Preserve the original receipts before that lookup becomes impossible.
        if self.src != path && !self.rest.contains_key(CHAT_REVISIONS)
            && self.has_chat_origin() && let Some(keys) = self.chat_revisions()
        {
            self.rest.insert(CHAT_REVISIONS.into(), keys.into());
        }
        if self.rest.get("source_path").and_then(Value::as_str) != Some(path) {
            self.rest.remove("source_audio_track");
            self.rest.remove("recording_revision");
        }
        self.src = path.to_owned();
        self.rest.insert("source_path".into(), path.into());
    }

    /// Index in source_path only. The generated clip has its own stream 0.
    pub(crate) fn source_audio_track(&self) -> Option<usize> {
        self.rest.get("source_audio_track")?.as_u64()?.try_into().ok()
    }

    pub(crate) fn remember_source_audio(&mut self, track: Option<usize>) {
        if let Some(index) = track {
            self.rest.insert("source_audio_track".into(), index.into());
        }
    }

    /// Call only after a producer has successfully published a new file.
    pub(crate) fn clear_ownership(&mut self) {
        if self.chat_current() {
            self.rest.remove(CHAT_REVISIONS);
        }
        self.rest.remove(OWNED_MEDIA_KEY);
        self.rest.remove(VIDEO_REVISION_KEY);
    }

    // Only the video itself starts a new playback revision. A description,
    // a poster or an input recording can also have an ownership receipt.
    fn stamp_video(&mut self, path: &Path, media: &OwnedMedia) {
        if self.tracked_video().is_some_and(|file| Path::new(file) == path) {
            self.rest.insert(VIDEO_REVISION_KEY.into(), media.video_revision().into());
        }
    }
    pub(crate) fn claim_created_file(&mut self, path: &Path) -> io::Result<()> {
        let media = OwnedMedia::inspect(path)?;
        let mut list = self.owned_media();
        if !list.iter().any(|entry| path_key(Path::new(&entry.path)) == path_key(Path::new(&media.path))) {
            self.stamp_video(path, &media);
            list.push(media);
        }
        self.rest.insert(OWNED_MEDIA_KEY.into(), serde_json::to_value(list)?);
        Ok(())
    }

    pub(crate) fn claim_staged_output(&mut self, staged:&Path, target:&Path)->io::Result<()> {
        if !self.owned_media().is_empty() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let media = OwnedMedia::staged_output(staged, target)?;
        self.stamp_video(target, &media);
        self.rest.insert(OWNED_MEDIA_KEY.into(),serde_json::to_value([media])?);
        Ok(())
    }

    pub(crate) fn abandon_publication(&self) {
        let dir=app_dir();
        let _=retire_publication(&dir,self);
    }

    pub(crate) fn sidecar_pending(&self)->bool {
        self.rest.get("sidecar_pending").and_then(Value::as_bool)==Some(true)
    }

    pub(crate) fn owned_media(&self) -> Vec<OwnedMedia> {
        self.rest.get(OWNED_MEDIA_KEY).cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default()
    }

    /// Only files produced by these jobs can be restored from a receipt.
    /// Referenced source recordings and files imported by the user do not
    /// implicitly become owned by the application.
    pub(crate) fn generated(&self)->bool {
        matches!(self.source.as_str(), "Поиск по тексту" | "Карта активности" | "OBS"
            | "Эфир" | "Клип зрителей" | "Запись стрима" | "YouTube" | "Фильм" | "Нарезка" | "Подборка")
    }

    fn same_publication(&self, incoming: &Clip) -> bool {
        if self.id.is_empty() || self.id != incoming.id || self.files != incoming.files
            || self.src != incoming.src || self.source != incoming.source {return false;}
        if self == incoming {return true;}
        let own=self.owned_media();
        let other=incoming.owned_media();
        !self.files.is_empty() && self.files.iter().all(|path|
            own.iter().any(|entry|path_key(Path::new(&entry.path))==path_key(Path::new(path))
                && other.contains(entry)))
    }

    /// The rendered media already exists. Persist a recovery record before
    /// notifying the UI, so unexpected shutdown cannot lose the sole link.
    pub(crate) fn remember_publication(&mut self) -> io::Result<()> {
        if NO_SAVE.load(std::sync::atomic::Ordering::Relaxed) { return Err(io::Error::from(io::ErrorKind::PermissionDenied)); }
        document::check_profile(&app_dir())?;
        if self.id.is_empty() { self.id = format!("{:016x}", rand::random::<u64>()); }
        if self.created.is_empty() { self.created = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(); }
        self.grade = crate::score::grade(self.score).into();
        create_publication(&app_dir(), self)
    }

    /// A retry must never attach a replacement video under a stale caption.
    pub(crate) fn intact_outputs(&self) -> bool {
        let owned=self.owned_media();
        !self.files.is_empty() && self.files.iter().chain(std::iter::once(&self.src).filter(|s|!s.is_empty()))
            .all(|path| !path.is_empty() && owned.iter().any(|entry|
                path_key(Path::new(&entry.path))==path_key(Path::new(path)) && entry.still_owned().unwrap_or(false)))
    }

    pub(crate) fn media_references(&self) -> impl Iterator<Item = &str> {
        self.files.iter().map(String::as_str).chain(std::iter::once(self.src.as_str()))
            .chain(self.rest.get("source_path").and_then(Value::as_str))
            .filter(|s| !s.is_empty())
    }

    /// Generated names are read across UI language changes and profile upgrades.
    pub(crate) fn original_title(title: &str) -> &str {
        let mut current = title;
        while let Some(previous) = current
            .strip_suffix(" · правка")
            .or_else(|| current.strip_suffix(" · edit"))
        {
            current = previous;
        }
        current
    }

    pub fn is_full_recording(&self) -> bool {
        self.source == "Полная запись" && self.rest.get("full_recording").and_then(|v|v.as_bool())==Some(true)
    }

    /// A compiled sequence has no single offset in a stream or source file.
    pub(crate) fn is_compilation(&self) -> bool {
        self.rest.get("compilation").and_then(Value::as_bool) == Some(true)
    }

    pub(crate) fn moment_trigger(&self) -> Option<&str> {
        let signal = self.rest.get("moment_trigger").and_then(Value::as_str);
        if signal == Some("manual_replay")
            || self.rest.get("manual_replay").and_then(Value::as_bool) == Some(true)
        {
            return Some(crate::t("Сохранено вручную"));
        }
        signal
    }

    pub fn moment_label(&self) -> Option<String> {
        if self.is_full_recording() || self.is_compilation() {return None;}
        let clock = |sec: u64| format!("{:02}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60);
        let mut label = if let Some(sec) = self.rest.get("moment_offset").and_then(Value::as_u64) {
            if self.rest.contains_key("moment_clock") {crate::tf!("Эфир ≈ {}",clock(sec))} else {crate::tf!("Момент в записи {}", clock(sec))}
        } else if let Some(time) = self.rest.get("moment_clock").and_then(Value::as_str) {
            crate::tf!("Момент эфира {time}")
        } else if let Some(time) = self.rest.get("clip_clock").and_then(Value::as_str) {
            crate::tf!("Создан в {time}")
        } else if let Some(sec) = self.rest.get("source_offset").and_then(Value::as_f64) {
            let ms = (sec.max(0.0) * 1000.0).round() as u64;
            let mut time = clock(ms / 1000);
            if !ms.is_multiple_of(1000) { time += format!(".{:03}", ms % 1000).trim_end_matches('0'); }
            crate::tf!("Начало в записи {time}")
        } else if matches!(self.source.as_str(), "Запись стрима" | "YouTube" | "Фильм" | "Редактор") {
            let part = Self::original_title(&self.title).rsplit_once(" · ")?.1;
            let (h, mm) = part.split_once('ч')?;
            let (m, ss) = mm.split_once('м')?;
            let sec = h.parse::<u64>().ok()?.checked_mul(3600)?
                .checked_add(m.parse::<u64>().ok()?.checked_mul(60)?)?
                .checked_add(ss.strip_suffix('с')?.parse::<u64>().ok()?)?;
            crate::tf!("Начало в записи {}", clock(sec))
        } else {
            return None;
        };
        if let Some(trigger) = self.moment_trigger() {
            label.push_str(" · ");
            label.push_str(trigger);
        }
        Some(label)
    }

    pub fn is_slice(&self) -> bool {
        self.rest.contains_key("slice_batch")
    }

    /// Display the export number at the start, even on a narrow card.
    /// Keep persisted titles untouched for history, timestamps and old drafts.
    pub(crate) fn library_title(&self) -> std::borrow::Cow<'_, str> {
        if self.edited() && let Some(path)=self.files.first()
            && let Some(title)=Self::version_title(&self.title, Path::new(path)) {
            return std::borrow::Cow::Owned(title);
        }
        std::borrow::Cow::Borrowed(&self.title)
    }

    pub(crate) fn version_title(title:&str, path:&Path) -> Option<String> {
        let (_, suffix) = path.file_stem()?.to_str()?.rsplit_once("_edit")?;
        let number = suffix.parse::<u32>().ok().filter(|n| *n>0)?;
        let name = Self::original_title(title).trim();
        Some(if name.is_empty() { crate::tf!("Версия {number}") }
            else { crate::tf!("Версия {number} · {name}") })
    }

    /// Only catalog identifiers can be used as links. Never treat arbitrary
    /// metadata, file names or source URLs as paths to an editable project.
    pub(crate) fn project_id(&self) -> Option<&str> {
        let id = self.rest.get("project_id")?.as_str()?;
        (self.edited() && id != self.id && Self::valid_project_id(id)).then_some(id)
    }

    pub(crate) fn valid_project_id(id: &str) -> bool {
        !id.is_empty() && id.len() <= 160
            && id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    }

    pub fn edited(&self) -> bool {
        self.source == "Редактор"
    }

    pub(crate) fn local_import(&self) -> bool {
        self.source == "Файл" && !self.src.is_empty() && self.files.len() == 1 && self.files[0] == self.src
    }
    /// The main playback file is also the source of the cover and model input.
    /// No filesystem calls here. The table asks about every visible card each frame.
    /// An editor render may point back at a completely different original.
    pub(crate) fn tracked_video(&self) -> Option<&String> {
        if self.edited() {
            return match self.files.as_slice() {
                [render] if !render.is_empty() => Some(render),
                _ => None,
            };
        }
        if self.src.is_empty() || self.files.is_empty() || self.files.len() > 2 {
            return None;
        }
        if self.files.contains(&self.src) {
            return Some(&self.src);
        }
        // In vertical-only mode the matching horizontal clip lives separately
        // in «исходники». Never treat an unrelated long recording as the clip.
        if self.generated() && let [portrait] = self.files.as_slice() {
            let main = Path::new(&self.src);
            let name = main.file_stem()?.to_str()?;
            let paired = Path::new(portrait).file_stem()?.to_str()?.strip_suffix("_9x16")?;
            if name == paired && main.parent()?.file_name()? == "исходники" {
                return Some(&self.src);
            }
        }
        None
    }

    pub(crate) fn alternate_video(&self) -> Option<&String> {
        let main = self.tracked_video()?;
        self.files.iter().find(|file| !file.is_empty() && *file != main)
    }

    pub(crate) fn video_revision(&self) -> Option<&str> {
        self.rest.get(VIDEO_REVISION_KEY)?.as_str()
    }

    // Both shapes recorded from the same timeline are valid. A replacement
    // with an identical name and duration is not proof of the same timeline.
    // This reads the receipts once when opening a clip, never on a UI timer.
    pub(crate) fn chat_revisions(&self) -> Option<Vec<String>> {
        if let Some(known) = self.rest.get(CHAT_REVISIONS) {
            return Some(known.as_array().into_iter().flatten().take(2)
                .filter_map(|v| v.as_str().filter(|s| !s.is_empty()).map(str::to_owned))
                .collect());
        }
        fn path_tag(s: &str) -> String {
            #[cfg(windows)]
            return s.strip_prefix(r"\\?\").unwrap_or(s).replace('/', "\\").to_lowercase();
            #[cfg(not(windows))]
            s.to_owned()
        }
        let main = self.tracked_video()?;
        let owned = self.owned_media();
        if owned.is_empty() {
            return self.video_revision().map(|key| vec![key.to_owned()]);
        }
        // Receipts use canonical paths. The library may still have the Windows
        // short directory name, e.g. RUNNER~1. Resolve only on a spelling miss.
        // If a file moved, its old parent can still identify the stored receipt.
        let receipt_path = |name: &String| {
            let tag = path_tag(name);
            if owned.iter().any(|entry| path_tag(&entry.path) == tag) {
                return tag;
            }
            let path = Path::new(name);
            let resolved = path.canonicalize().ok().or_else(|| {
                Some(path.parent()?.canonicalize().ok()?.join(path.file_name()?))
            });
            resolved.as_deref().and_then(Path::to_str).map(path_tag).unwrap_or(tag)
        };
        let main = receipt_path(main);
        let other = self.alternate_video().map(receipt_path);
        let original: Vec<_> = owned.into_iter()
            .filter(|file| {
                let key = path_tag(&file.path);
                key == main || other.as_ref() == Some(&key)
            })
            .map(|file| file.video_revision()).take(2).collect();
        if !original.is_empty() { return Some(original); }
        self.video_revision().map(|key| vec![key.to_owned()])
    }

    pub(crate) fn chat_current(&self) -> bool {
        self.rest.get(CHAT_REVISIONS).is_none_or(|known| {
            self.video_revision().is_some_and(|key| known.as_array().is_some_and(|keys|
                keys.iter().take(2).any(|v| v.as_str() == Some(key))))
        })
    }

    fn has_chat_origin(&self) -> bool {
        self.rest.contains_key("chat_lines") || crate::chat_lines::load::available(self)
    }

    /// Also used by direct editor opens before the library watcher runs.
    pub(crate) fn chat_for_media(&self, revision: Option<&str>, duration: f64) -> std::borrow::Cow<'_, Self> {
        use std::borrow::Cow;
        // Archive availability itself depends on chat_current(). A card whose
        // path was reused can still have a valid archive for the old video.
        if !self.rest.contains_key(CHAT_REVISIONS) && !self.has_chat_origin() {
            return Cow::Borrowed(self);
        }
        let Some(keys) = self.chat_revisions() else { return Cow::Borrowed(self) };
        let Some(key) = revision.filter(|r| keys.iter().any(|k| k.as_str() == *r)) else {
            let mut hidden = self.clone();
            hidden.rest.insert(CHAT_REVISIONS.into(), Value::Array(Vec::new()));
            return Cow::Owned(hidden);
        };
        // Bind only the editor copy to the file actually opened. The library
        // continues to describe whatever currently occupies the old path.
        let adjust = duration.is_finite() && duration > 0. && duration != self.duration;
        if self.video_revision() == Some(key) && !adjust {
            return Cow::Borrowed(self);
        }
        let mut bound = self.clone();
        bound.rest.insert(VIDEO_REVISION_KEY.into(), key.into());
        if adjust { bound.duration = duration; }
        Cow::Owned(bound)
    }
    /// Ownership is independent of observed revisions. Replacing a render
    /// never grants the application permission to delete the replacement.
    fn playback_changed(&self, key: &str, duration: f64) -> bool {
        if let Some(old) = self.video_revision() {
            return old != key;
        }
        // Older releases stored a creation receipt but no playback stamp.
        // Match it by path so a TXT sidecar cannot be mistaken for a clip.
        if let Some(path) = self.tracked_video()
            && let Some(original) = self.owned_media().iter().find(|entry| {
                path_key(Path::new(path)) == path_key(Path::new(&entry.path))
            })
        {
            return original.video_revision() != key;
        }
        (self.duration - duration).abs() > 0.05
    }

    /// Only metadata belongs to the new bytes. Keep the project ID, title
    /// and draft link so the editor can check its own saved source proof.
    pub(crate) fn refresh_video(&mut self, key: &str, duration: f64) -> bool {
        if self.tracked_video().is_none() || !duration.is_finite() || duration <= 0. || key.is_empty() {
            return false;
        }
        let old_key = self.video_revision();
        let changed = self.playback_changed(key, duration);
        if !changed && old_key.is_some() && (self.duration - duration).abs() <= 0.05 {
            return false;
        }
        if changed {
            // Keep the original data for a restored file, but never let a
            // later library refresh attach it to the replacement.
            if !self.rest.contains_key(CHAT_REVISIONS) && self.has_chat_origin() {
                let keys = self.chat_revisions().unwrap_or_default();
                self.rest.insert(CHAT_REVISIONS.into(), keys.into());
            }
            // Both the first pass and the model describe the previous video.
            // Clearing only the model would reveal the old audio score again.
            self.score = 0;
            self.grade.clear();
            self.why.clear();
            self.neural_review = None;
        }
        self.duration = duration;
        self.rest.insert(VIDEO_REVISION_KEY.into(), key.into());
        true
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
fn export_cards_show_version_without_changing_title_or_paths() {
    let mut c = Clip {
        source: "Редактор".into(),
        title: "Тест · 04:32 · правка".into(),
        files: vec!["D:/QA/Тест_edit12.mp4".into()],
        ..Default::default()
    };
    assert_eq!(c.library_title(), "Версия 12 · Тест · 04:32");
    assert_eq!(c.title, "Тест · 04:32 · правка");
    assert_eq!(c.files[0], "D:/QA/Тест_edit12.mp4");
    c.source = "Запись".into();
    assert_eq!(c.library_title(), c.title);
    c.source = "Редактор".into();
    c.files[0] = "D:/QA/Тест_edited.mov".into();
    assert_eq!(c.library_title(), c.title);
}

#[test]
fn bulk_import_deduplicates_and_rolls_back() {
    let dir=crate::live::SessionDir::new("batch-test").unwrap();
    let mut store=Store{cfg:Default::default(),clips:vec![]};
    let batch=|| (0..501).map(|i| Clip{files:vec![format!("{}.mp4",i%500)],..Default::default()}).collect();
    assert!(store.import_batch_at(batch(),&dir.0,&ImportKeys::default()).is_err());
    assert!(store.clips.is_empty());
    let ids=store.import_batch_at(batch(),&dir.0.join("clips.json"),&ImportKeys::default()).unwrap();
    assert_eq!(ids.ids[0],ids.ids[500]);
    assert_eq!(ids.added,500);
    assert_eq!(store.clips.len(),500);
}

pub type Shared = Arc<Mutex<Store>>;

/// A late thumbnail or editor event must not revert a newer catalog probe.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum VideoSync {
    Stale,
    Unchanged,
    Saved { review: bool },
}

impl Store {
    pub(crate) fn sync_video(
        &mut self,
        observed: &Clip,
        revision: &str,
        seconds: f64,
    ) -> io::Result<VideoSync> {
        self.sync_video_with(observed, revision, seconds, Store::save_catalog)
    }

    pub(crate) fn sync_video_with(
        &mut self,
        observed: &Clip,
        revision: &str,
        seconds: f64,
        save: impl FnOnce(&Self) -> io::Result<()>,
    ) -> io::Result<VideoSync> {
        let Some(index) = self.clips.iter().position(|row| {
            row.id == observed.id && row.src == observed.src && row.source == observed.source && row.files == observed.files
                && row.tracked_video().is_some() && row.tracked_video() == observed.tracked_video()
        }) else {
            // History may outlive its catalog entry. Never resurrect a removed row.
            return Ok(VideoSync::Unchanged);
        };
        let row = &mut self.clips[index];
        if row.video_revision() != observed.video_revision() && row.video_revision() != Some(revision) {
            return Ok(VideoSync::Stale);
        }
        let mut next = row.clone();
        if !next.refresh_video(revision, seconds) {
            return Ok(VideoSync::Unchanged);
        }
        let changed = row.playback_changed(revision, seconds);
        let review = changed && crate::review::eligible(&next);
        self.commit_row_with(index, next, save)?;
        Ok(VideoSync::Saved { review })
    }

    /// Keep a failed disk write from becoming the next job's input.
    pub(crate) fn commit_row_with(
        &mut self,
        index: usize,
        next: Clip,
        save: impl FnOnce(&Self) -> io::Result<()>,
    ) -> io::Result<()> {
        let row = self.clips.get_mut(index)
            .filter(|row| row.id == next.id)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let old = std::mem::replace(row, next);
        if let Err(error) = save(self) {
            self.clips[index] = old;
            return Err(error);
        }
        Ok(())
    }
}

#[test]
fn replacing_a_render_refreshes_playback_without_adopting_the_new_file() {
    let dir = crate::live::SessionDir::new("edited-replacement").unwrap();
    let output = dir.0.join("render.mp4");
    std::fs::write(&output, b"saved by app").unwrap();
    let name = output.to_string_lossy().to_string();
    let mut snapshot = Clip {
        id:"render-id".into(), source:"Редактор".into(), title:"Обрезка".into(),
        src:"original-long-recording.mp4".into(), files:vec![name.clone()], duration:7.32,
        ..Default::default()
    };
    snapshot.claim_created_file(&output).unwrap();
    let receipts = snapshot.owned_media();
    assert_eq!(snapshot.tracked_video(), Some(&name));
    std::fs::write(&output, b"user replacement").unwrap();
    let key = OwnedMedia::inspect(&output).unwrap().video_revision();
    assert!(snapshot.playback_changed(&key, 7.32));
    let mut store = Store {cfg:Default::default(), clips:vec![snapshot.clone()]};
    store.sync_video_with(&snapshot, &key, 5.50, |_| Ok(())).unwrap();
    let row = &store.clips[0];
    assert_eq!(row.duration, 5.5);
    assert_eq!(row.src, snapshot.src);
    assert_eq!(row.owned_media(), receipts);
    assert!(!row.owned_media()[0].remove_owned().unwrap());
    assert_eq!(std::fs::read(&output).unwrap(), b"user replacement");
    let mut unrelated = row.clone();
    unrelated.files = vec!["another.mp4".into()];
    store.sync_video_with(&unrelated, "bad", 10., |_| panic!("different video")).unwrap();
    assert_eq!(store.clips[0].duration,5.5);
}

#[test]
fn replacing_a_cut_discards_all_scores_even_at_the_same_duration() {
    let dir = crate::live::SessionDir::new("replaced-cut").unwrap();
    let output = dir.0.join("fragment.mp4");
    let note = dir.0.join("fragment.txt");
    std::fs::write(&output, b"loud").unwrap();
    std::fs::write(&note, b"description").unwrap();
    let name = output.to_string_lossy().to_string();
    let mut cut = Clip {
        id:"cut".into(), source:"Фильм".into(), src:name.clone(), files:vec![name.clone()],
        score:55, grade:"хорошо".into(), why:"+37 дБ".into(), duration:8.,
        ..Default::default()
    };
    cut.rest.insert("source_path".into(), "long-movie.mp4".into());
    cut.claim_created_file(&output).unwrap();
    let first = cut.video_revision().unwrap().to_owned();
    cut.claim_created_file(&note).unwrap();
    assert_eq!(cut.video_revision(),Some(first.as_str()));
    assert!(!cut.playback_changed(&first, 8.08));
    let owned = cut.owned_media();
    std::fs::rename(&output, dir.0.join("old.mp4")).unwrap();
    std::fs::write(&output,b"mute").unwrap();
    let now = OwnedMedia::inspect(&output).unwrap().video_revision();
    for kind in ["Фильм","Эфир","Запись стрима","Клип зрителей","YouTube"] {
        for legacy in [true,false] {
            let mut row = cut.clone();
            row.source = kind.into();
            if legacy {row.rest.remove(VIDEO_REVISION_KEY);}
            assert!(row.refresh_video(&now,8.));
            assert_eq!(row.score,0);
            assert!(row.why.is_empty() && row.grade.is_empty() && row.neural_review.is_none());
            assert_eq!(row.rest.get("source_path").unwrap(), "long-movie.mp4");
            assert_eq!(row.owned_media(),owned);
            assert!(!row.owned_media()[0].still_owned().unwrap_or(false));
        }
    }
    cut.src="long-movie.mp4".into();
    assert!(cut.tracked_video().is_none());
    cut.files.push("backup.mp4".into());
    assert!(cut.tracked_video().is_none());
}

#[test]
fn editor_and_thumbnail_apply_the_same_probe_only_once() {
    let mut snapshot = Clip {
        id:"test".into(), files:vec!["a.mp4".into()], src:"a.mp4".into(),
        duration:6., source:"Файл".into(), ..Default::default()
    };
    snapshot.refresh_video("blue",6.);
    let mut store = Store {cfg:Default::default(), clips:vec![snapshot.clone()]};
    let failed = store.sync_video_with(&snapshot, "bars", 9., |_| Err(io::Error::other("full")));
    assert!(failed.is_err());
    assert_eq!(store.clips[0].duration,6.);
    let update = store.sync_video_with(&snapshot,"bars",9., |s| {
        assert_eq!(s.clips[0].video_revision(),Some("bars"));
        Ok(())
    });
    assert_eq!(update.unwrap(),VideoSync::Saved { review:true });
    assert_eq!(store.clips[0].duration,9.);
    let duplicate = store.sync_video_with(&snapshot,"bars",9., |_| panic!("duplicate write"));
    assert_eq!(duplicate.unwrap(),VideoSync::Unchanged);
    let stale = store.sync_video_with(&snapshot,"blue",6., |_| panic!("stale write"));
    assert_eq!(stale.unwrap(),VideoSync::Stale);
    assert_eq!(store.clips[0].duration,9.);
    store.clips.clear();
    store.sync_video_with(&snapshot,"bars",9., |_| panic!("removed")).unwrap();
    assert!(store.clips.is_empty());
}

/// Keep the order the user dropped the files in, independent of catalog order.
/// Only new or replaced media can need an automatic review.
pub(crate) struct ImportBatch {
    pub ids: Vec<String>,
    pub added: usize,
    pub review: Vec<String>,
}

/// Resolve aliases on the import worker, never on a drag-hover frame or
/// while holding the library mutex. Keep the first path spelling in the UI.
#[derive(Default)]
pub(crate) struct ImportKeys(std::collections::HashMap<String, PathBuf>);
impl ImportKeys {
    pub(crate) fn for_batch(store:&Shared, rows:&[Clip]) -> Self {
        let mut keys=Self::default();
        for path in rows.iter().flat_map(|c|&c.files) {
            keys.0.entry(path.clone()).or_insert_with(||path_key(Path::new(path)));
        }
        let name=|p:&Path|p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
        let wanted=keys.0.values().map(|p|name(p)).collect::<std::collections::HashSet<_>>();
        let possible=store.lock().unwrap().clips.iter().filter(|c|c.files.len()==1)
            .map(|c|&c.files[0]).filter(|path|!keys.0.contains_key(*path) && wanted.contains(&name(Path::new(path))))
            .cloned().collect::<Vec<_>>();
        for path in possible {keys.0.entry(path.clone()).or_insert_with(||path_key(Path::new(&path)));}
        keys
    }
    fn group(&self,c:&Clip) -> Vec<PathBuf> {
        c.files.iter().map(|file|self.0.get(file).cloned().unwrap_or_else(||PathBuf::from(file))).collect()
    }
}
#[test]
fn local_replacement_keeps_the_project_but_forgets_old_media_results() {
    let dir = crate::live::SessionDir::new("local-replacement").unwrap();
    let path = dir.0.join("one.mp4").display().to_string();
    let catalog = dir.0.join("clips.json");
    let mut clip = Clip {
        id:"original".into(), files:vec![path.clone()], src:path, source:"Файл".into(),
        title:"Не менять".into(), duration:5., ..Default::default()
    };
    assert!(clip.refresh_video("A", 5.));
    clip.score = 52;
    clip.grade = "B".into();
    clip.why = "Перепад громкости 19 дБ".into();
    clip.neural_review = Some(serde_json::from_value(serde_json::json!({
        "marks":[4,3,4,4,4],"evidence":"Событие","frames":12,"speech":false
    })).unwrap());
    let shared = Arc::new(Mutex::new(Store {cfg:Default::default(), clips:vec![clip.clone()]}));
    let keys = ImportKeys::for_batch(&shared,std::slice::from_ref(&clip));
    let mut s = shared.lock().unwrap();
    let mut incoming = clip.clone();
    incoming.title = "перезаписано".into();
    assert!(s.import_batch_at(vec![incoming.clone()], &catalog, &keys).unwrap().review.is_empty());
    assert!(s.clips[0].neural_review.is_some());
    assert!(incoming.refresh_video("B",5.));
    assert!(s.import_batch_at(vec![incoming.clone()],&dir.0,&keys).is_err());
    assert_eq!(s.clips[0].video_revision(),Some("A"));
    assert_eq!(s.clips[0].score, 52);
    assert!(s.clips[0].why.contains("19 дБ"));
    assert!(s.clips[0].neural_review.is_some());
    let replacement = s.import_batch_at(vec![incoming.clone()], &catalog, &keys).unwrap();
    assert_eq!(replacement.ids, ["original"]);
    assert_eq!(replacement.added, 0);
    assert_eq!(replacement.review, ["original"]);
    assert!(s.clips[0].neural_review.is_none());
    assert_eq!(s.clips[0].rating(), 0);
    assert!(s.clips[0].grade.is_empty() && s.clips[0].why.is_empty());
    assert!(incoming.refresh_video("C",7.5));
    s.import_batch_at(vec![incoming], &catalog, &keys).unwrap();
    let saved: Vec<Clip> = serde_json::from_slice(&std::fs::read(catalog).unwrap()).unwrap();
    assert_eq!(saved.len(),1);
    assert_eq!(saved[0].title, "Не менять");
    assert_eq!(saved[0].duration,7.5);
    assert_eq!(saved[0].video_revision(),Some("C"));
}

#[test]
fn import_aliases_keep_first_spelling_and_order_without_duplicate_rows() {
    let dir=crate::live::SessionDir::new("alias-import").unwrap();
    let shared=Arc::new(Mutex::new(Store{cfg:Default::default(),clips:vec![]}));
    let catalog=dir.0.join("clips.json");
    std::fs::create_dir(dir.0.join("other")).unwrap();
    let original=dir.0.join("one.mp4");
    std::fs::write(&original,b"original").unwrap();
    let alias=dir.0.join("other").join("..").join("one.mp4");
    let row=|p:&Path| Clip{files:vec![p.display().to_string()],..Default::default()};
    let save=|batch:Vec<Clip>|{
        let keys=ImportKeys::for_batch(&shared,&batch);
        shared.lock().unwrap().import_batch_at(batch,&catalog,&keys).unwrap().ids
    };
    let ids=save(vec![row(&original),row(&alias),row(&dir.0.join("two.mp4"))]);
    assert_eq!(ids[0],ids[1]);assert_ne!(ids[0],ids[2]);
    assert_eq!(save(vec![row(&alias)]),[ids[0].clone()]);
    #[cfg(windows)]
    assert_eq!(save(vec![row(&dir.0.join("ONE.MP4"))]),[ids[0].clone()]);
    let locked=shared.lock().unwrap();
    assert_eq!(locked.clips.len(),2);
    assert_eq!(locked.clips[1].files,row(&original).files);
}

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
        document::bind_profile(&dir)?;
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
                *notice = Some(crate::t("Не удалось обновить защиту токена в старом профиле TwitchClipper. Исходный файл не изменён.").into());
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
            return Err(io::Error::new(io::ErrorKind::InvalidData, crate::t("В старом профиле есть нестандартные файлы. Исходная папка не изменена.")));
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
pub(crate) fn unread_projects()->bool {
    let dir=app_dir();
    UNREAD.lock().unwrap_or_else(|e|e.into_inner()).iter().any(|p| {
        p.starts_with(dir.join("drafts")) ||
        ["history.json","presets.json","clips.json","config.json","cinema.json"].iter().any(|name|*p==dir.join(name))
    })
}
fn protect_unread(path:&Path) {
    let mut paths=UNREAD.lock().unwrap_or_else(|e|e.into_inner());
    if !paths.iter().any(|p|p==path) { paths.push(path.to_owned()); }
}

pub(crate) fn read_user_json<T: for<'a> Deserialize<'a>>(path:&Path)->Option<T> {
    match document::read(path) {
        Ok(Some(bytes)) => match serde_json::from_slice(&bytes) {
            Ok(value) => Some(value),
            Err(_) => { protect_unread(path); None }
        },
        Ok(None) => None,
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
pub(crate) struct PendingFile(PathBuf, Option<unlink::Origin>);

impl PendingFile {
    pub fn create(target: &Path, extension: &str) -> io::Result<(Self, std::fs::File)> {
        let path = target.with_file_name(format!(".fc-{:016x}.{extension}", rand::random::<u64>()));
        let file = std::fs::File::create_new(&path)?;
        let origin = unlink::Origin::capture(&file).ok();
        Ok((Self(path, origin), file))
    }

    pub fn path(&self) -> &Path { &self.0 }

    /// FFmpeg writes to the reserved name, never to the final name.
    pub(crate) fn video(target: &Path) -> io::Result<Self> {
        let (staged, file) = Self::create(target, "mp4")?;
        drop(file);
        Ok(staged)
    }

    /// The two formats of a clip belong together. If the second name was
    /// taken, roll back only the exact first file that we just published.
    pub(crate) fn publish_video(self, target: &Path, other: Option<(Self, &Path)>) -> io::Result<()> {
        let Some((secondary, second_target)) = other else { return self.publish_new(target); };
        let proof = OwnedMedia::staged_output(self.path(), target)?;
        self.publish_new(target)?;
        if let Err(error) = secondary.publish_new(second_target) {
            let _ = proof.remove_owned();
            return Err(error);
        }
        Ok(())
    }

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
    fn drop(&mut self) {
        if let Some(origin) = &self.1 { origin.discard(&self.0); }
    }
}

/// Create-only, like publishing a new file, but register its exact identity
/// while committing it. Autosave must be able to update it in this session.
/// Never adopt an existing file or register the target after a separate rename.
pub(crate) fn create_draft_json<T: Serialize>(p: &Path, v: &T) -> io::Result<()> {
    expect_draft(p);
    let (tmp,target) = stage_json(p, v)?;
    target.commit_new(&tmp)?;
    sync_parent(p)
}

pub(crate) fn write_json<T: Serialize>(p: &Path, v: &T) -> io::Result<()> {
    let (tmp,target) = stage_json(p, v)?;
    target.commit(&tmp)?;
    sync_parent(p)
}

fn stage_json<T: Serialize>(p: &Path, v: &T) -> io::Result<(PendingFile, document::Target)> {
    stage_document(p, |file| file.write_all(&serde_json::to_vec_pretty(v)?))
}

fn stage_document(
    p: &Path, write: impl FnOnce(&mut std::fs::File) -> io::Result<()>,
) -> io::Result<(PendingFile, document::Target)> {
    let target = document::Target::begin(p)?;
    if UNREAD.lock().unwrap_or_else(|e|e.into_inner()).iter().any(|path|path==p) {
        return Err(io::Error::new(io::ErrorKind::InvalidData,crate::t("Исходный файл не прочитан и оставлен без изменений")));
    }
    let (tmp, mut file) = PendingFile::create(p, "tmp")?;
    write(&mut file)?;
    file.sync_all()?;
    drop(file);
    Ok((tmp,target))
}

/// Large derived data is streamed and compressed. The cache receipt is created
/// only after the staged file has been flushed and atomically published.
pub(crate) fn write_packed<T:Serialize>(path:&Path,value:&T)->io::Result<()> {
    if let Some(dir)=path.parent(){std::fs::create_dir_all(dir)?;}
    let (tmp,file)=PendingFile::create(path,"gz")?;
    let gzip=flate2::write::GzEncoder::new(file,flate2::Compression::fast());
    let mut buffer=std::io::BufWriter::new(gzip);
    serde_json::to_writer(&mut buffer,value)?;
    let file=buffer.into_inner().map_err(|e|e.into_error())?.finish()?;
    file.sync_all()?;
    drop(file);
    replace_file(tmp.path(),path)?;
    sync_parent(path)?;
    crate::storage::remember(path);
    Ok(())
}

pub(crate) fn read_packed<T:for<'a>Deserialize<'a>>(path:&Path,limit:u64)->Option<T>{
    use std::io::Read;
    let file=std::fs::File::open(path).ok()?;
    let decoder=flate2::read::GzDecoder::new(file).take(limit);
    serde_json::from_reader(std::io::BufReader::new(decoder)).ok()
}

pub(crate) fn write_description(path: &Path, text: &str) -> io::Result<()> {
    let (tmp, mut file) = PendingFile::create(path, "tmp")?;
    file.write_all(text.as_bytes())?;
    drop(file);
    tmp.publish_new(path)
}

/// Import into the managed media library without changing files already
/// referenced by an edit. Same bytes and extension reuse the stable copy.
#[cfg(test)]
pub(crate) fn import_asset(source: &Path, folder: &Path) -> io::Result<PathBuf> {
    import_asset_stoppable(source, folder, &|| false)
}

pub(crate) fn import_asset_stoppable(source: &Path, folder: &Path, stopped: &dyn Fn() -> bool) -> io::Result<PathBuf> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let check = || -> io::Result<()> {
        if stopped() { Err(io::Error::from(io::ErrorKind::Interrupted)) } else { Ok(()) }
    };
    check()?;
    let ext = source.extension().and_then(|v| v.to_str())
        .filter(|ext| (1..=8).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric()))
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?.to_ascii_lowercase();
    let mut input = std::fs::File::open(source)?;
    if !input.metadata()?.is_file() { return Err(io::Error::from(io::ErrorKind::InvalidInput)); }
    check()?;
    std::fs::create_dir_all(folder)?;
    let (staged, mut output) = PendingFile::create(&folder.join("asset"), "asset")?;
    let mut buf = vec![0u8; 128 * 1024];
    let mut sha = Sha256::new();
    loop {
        check()?;
        let n = input.read(&mut buf)?;
        if n == 0 { break; }
        check()?;
        sha.update(&buf[..n]);
        output.write_all(&buf[..n])?;
    }
    drop(output);
    let digest = sha.finalize();
    let stem = shortened(&source.file_stem().unwrap_or_default().to_string_lossy(), 38);
    let target = folder.join(format!("{stem}-{digest:x}.{ext}"));
    // Only the private staging file belongs to this task. A published asset
    // may already be shared by other drafts, including on late cancellation.
    check()?;
    match staged.publish_new(&target) {
        Ok(()) => Ok(target),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            if !target.symlink_metadata()?.file_type().is_file() {
                return Err(err);
            }
            let mut found = std::fs::File::open(&target)?;
            let mut verify = Sha256::new();
            loop {
                check()?;
                let n = found.read(&mut buf)?;
                if n == 0 { break; }
                verify.update(&buf[..n]);
            }
            check()?;
            if verify.finalize() == digest { Ok(target) } else { Err(err) }
        }
        Err(err) => Err(err),
    }
}

/// Сообщение не включает полный путь, содержимое файла или строку запуска.
pub(crate) fn disk_hint(err: &io::Error) -> String {
    #[cfg(windows)]
    match err.raw_os_error() {
        Some(32 | 33) => return crate::t("Файл занят. Закрой его в другой программе и повтори.").into(),
        Some(39 | 112) => return crate::t("На диске нет места. Освободи место и повтори.").into(),
        Some(123 | 206) => return crate::t("Проверь имя и выбери папку с более коротким путём.").into(),
        _ => {}
    }
    match err.kind() {
        io::ErrorKind::InvalidData => crate::t("Не удалось прочитать исходный файл. Он оставлен без изменений. Проверь файл и перезапусти приложение.").into(),
        io::ErrorKind::ResourceBusy => crate::t("Файл или папка изменились во время работы. Содержимое на диске не заменено.").into(),
        io::ErrorKind::AlreadyExists => crate::t("Имя уже занято. Повтори сохранение с другим именем.").into(),
        io::ErrorKind::PermissionDenied => crate::t("Нет доступа на запись. Проверь права на папку.").into(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => crate::t("Папка недоступна. Проверь путь и подключение диска.").into(),
        io::ErrorKind::StorageFull => crate::t("На диске нет места. Освободи место и повтори.").into(),
        _ => crate::tf!("Ошибка записи на диск ({}).", err.raw_os_error().map_or_else(|| err.kind().to_string(), |v| v.to_string())),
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
    let mut entry=clip.clone();
    entry.edit_url.clear();
    entry.url=publication_link(&entry.url);
    entry.neural_review=None;
    // Keep only provenance required by the recovered clip. Never copy a
    // producer's transient links or an arbitrary blob from an older project.
    entry.rest.retain(|name,_| matches!(name.as_str(),
        OWNED_MEDIA_KEY | VIDEO_REVISION_KEY | "source_path" | "recording_revision" | "source_offset" | "source_length" | "source_clock"
        | "recording_quality" | "recording_duration" | "moment_offset" | "moment_clock"
        | "moment_trigger" | "voice_command" | "chat_command" | "clip_clock"
        | "chat_lines" | "chat_start_ms" | "chat_channel_id" | "manual_replay" | "chat_native_clip" | CHAT_REVISIONS
        | "viewer_mark" | "viewer_mark_id" | "viewer_votes" | "views" | "download_bytes"
        | "slice_batch" | "movie" | "home" | "compilation" | "speech_fast" | "recording_id" | "broadcast_start"
        | "full_recording" | "obs" | "obs_tracks" | "search_text" | "obs_webcam_source" | "obs_scenes_v1" | "sidecar_pending"));
    entry.sanitize_recording_identity();
    entry.remember_source_audio(clip.source_audio_track());
    if let Some(id) = clip.project_id() {
        entry.rest.insert("project_id".into(), id.into());
    }
    if let Some(Value::String(path))=entry.rest.get_mut("source_path") && path.contains("://") {
        *path=publication_link(path);
    }
    match write_description(&path, &serde_json::to_string(&entry)?) {
        Err(err) if err.kind()==io::ErrorKind::AlreadyExists && is_our_receipt(&path,clip)=>Ok(()),
        result=>result,
    }
}

fn is_our_receipt(path:&Path,clip:&Clip)->bool {
    path.symlink_metadata().is_ok_and(|m|m.is_file() && !m.is_symlink() && m.len()<=16*1024*1024)
        && read_json::<Clip>(path).is_some_and(|entry|clip.same_publication(&entry))
}

fn retire_publication(dir:&Path,clip:&Clip)->io::Result<()> {
    let Some(path)=receipt_path(dir,&clip.id) else{return Ok(());};
    document::remove_matching(&path,|path|is_our_receipt(path,clip)).map(|_|())
}

/// Only called for a receipt whose final video passed the file-ID check.
/// A file already present is never attributed to us or modified here.
fn recover_description(clip:&mut Clip) {
    if !clip.edited() || clip.desc.is_empty() && !clip.sidecar_pending() {return;}
    let Some(file)=clip.files.first() else{return};
    let out=Path::new(file);
    if !ExportFormat::ALL.iter().any(|f|out.extension().is_some_and(|e|e.eq_ignore_ascii_case(f.extension()))) {return;}
    let txt=out.with_extension("txt");
    let ok=match txt.symlink_metadata() {
        Ok(meta) if meta.is_file() && !meta.is_symlink() => {
            !clip.sidecar_pending() || (meta.len()==clip.desc.len() as u64
                && std::fs::read(&txt).is_ok_and(|bytes|bytes==clip.desc.as_bytes()))
        }
        Err(e) if e.kind()==io::ErrorKind::NotFound => {
            if write_description(&txt,&clip.desc).is_ok(){
                let _=clip.claim_created_file(&txt);
                true
            } else {false}
        }
        _=>false,
    };
    if ok {clip.rest.remove("sidecar_pending");}
    else {clip.rest.insert("sidecar_pending".into(),true.into());}
}

fn recover_publications(dir: &Path, clips: &mut Vec<Clip>) -> io::Result<()> {
    let receipts = match std::fs::read_dir(dir.join("published")) {
        Ok(receipts) => receipts,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err),
    };
    let mut verified = Vec::<Clip>::new();
    // Hold each verified output until the catalogue and its receipts agree.
    // If a file is busy, leave its receipt for the next launch.
    let mut recovery_handles = Vec::new();
    let mut obsolete = Vec::<Clip>::new();
    for entry in receipts {
        let entry = entry?;
        if !entry.file_type()?.is_file() { continue; }
        let Some(mut clip) = read_json::<Clip>(&entry.path()) else { continue; };
        let recorded=clip.generated();
        if !(clip.edited() || recorded) || receipt_path(dir, &clip.id).as_ref() != Some(&entry.path()) { continue; }
        if let Some(current)=clips.iter().find(|c| c.id == clip.id) {
            // A collision needs manual resolution. Never delete its proof
            // merely because an unrelated row uses the same ID.
            if current.same_publication(&clip) {obsolete.push(clip);}
            continue;
        }
        let Ok(handles)=clip.pin_outputs() else {continue;};
        if handles.is_empty() {continue;}
        if recorded {
            if clip.intact_outputs() {
                recovery_handles.extend(handles);
                verified.push(clip);
            }
            continue;
        }
        let Some(output) = clip.files.first() else { continue; };
        let output = path_key(Path::new(output));
        let own = clip.owned_media();
        if own.iter().any(|a| path_key(Path::new(&a.path)) == output && a.still_owned().unwrap_or(false)) {
            recover_description(&mut clip);
            recovery_handles.extend(handles);
            verified.push(clip);
        }
    }
    if !verified.is_empty() {
        let mut next = verified.clone();
        next.extend(clips.iter().cloned());
        write_json(&dir.join("clips.json"), &next)?;
        *clips = next;
    }
    for clip in obsolete.iter().chain(verified.iter()) {
        let _ = retire_publication(dir, clip);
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
        if let Err(err) = recover_publications(&dir, &mut clips)
            .and_then(|_| output::repair_descriptions(&dir,&mut clips)) {
            if let Ok(mut notice) = SAVE_ERROR.lock() {
                *notice = Some(crate::tf!("Восстановление списка готовых клипов отложено. {}", disk_hint(&err)));
            }
        }
        if let Err(e) = layout::migrate_clips(&dir, Path::new(&cfg.out_dir), &mut clips) {
            if let Ok(mut notice) = SAVE_ERROR.lock() {
                notice.get_or_insert_with(||crate::tf!("Перенос клипов отложен. {}",disk_hint(&e)));
            }
        }
        Self { cfg, clips }
    }

    pub fn save(&self) { self.save_at_exit(true); }
    pub(crate) fn save_at_exit(&self,include_preferences:bool) {
        // программа удаляет себя: настройки больше не пишем, иначе папка появилась бы снова
        if NO_SAVE.load(std::sync::atomic::Ordering::Relaxed) {
            return;
        }
        let dir = app_dir();
        let failed = match document::check_profile(&dir).and_then(|_|std::fs::create_dir_all(&dir)) {
            Err(err) => Some((crate::t("Папка настроек недоступна."), err)),
            Ok(()) => match (if include_preferences {self.cfg.save_config(&dir.join("config.json"))} else {Ok(())}, write_json(&dir.join("clips.json"), &self.clips)) {
                (Err(err), Err(_)) => Some((crate::t("Настройки и список клипов не сохранились."), err)),
                (Err(err), _) => Some((crate::t("Настройки не сохранились."), err)),
                (_, Err(err)) => Some((crate::t("Список клипов не сохранился."), err)),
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

    pub(crate) fn import_batch(&mut self, incoming: Vec<Clip>, keys:&ImportKeys) -> io::Result<ImportBatch> {
        self.ensure_catalog_removal()?;
        self.import_batch_at(incoming, &app_dir().join("clips.json"), keys)
    }

    fn import_batch_at(&mut self, incoming: Vec<Clip>, catalog: &Path, keys:&ImportKeys) -> io::Result<ImportBatch> {
        let mut known=std::collections::HashMap::new();
        for (i,c) in self.clips.iter().enumerate() { known.entry(keys.group(c)).or_insert_with(||(c.id.clone(),Some(i))); }
        let mut fresh=Vec::new();
        let mut previous=Vec::new();
        let mut ids=Vec::new();
        for c in incoming {
            let group = keys.group(&c);
            if let Some((id, index)) = known.get(&group) {
                if let Some(index) = index && c.local_import() && let Some(key) = c.video_revision() {
                    let old = &mut self.clips[*index];
                    let before = old.clone();
                    if old.refresh_video(key, c.duration) { previous.push((*index,before)); }
                }
                ids.push(id.clone());
            } else {
                let (_, clip)=self.prepared_clip(c);
                known.insert(group, (clip.id.clone(), None));
                ids.push(clip.id.clone());
                fresh.push(clip);
            }
        }
        let count = fresh.len();
        let review = fresh.iter()
            .chain(previous.iter().map(|(index, _)| &self.clips[*index]))
            .filter(|c| c.neural_review.is_none() && crate::review::eligible(c))
            .map(|c| c.id.clone()).collect();
        if count>0 || !previous.is_empty() {
            self.clips.splice(..0, fresh.into_iter().rev());
            if let Err(e)=write_json(catalog,&self.clips) {
                self.clips.drain(..count);
                for (i, old) in previous.into_iter().rev() {self.clips[i] = old;}
                return Err(e);
            }
        }
        Ok(ImportBatch { ids, added: count, review })
    }

    /// A retry from the same producer can reuse a committed row, but
    /// must keep edits made to its title, description or score since then.
    fn published(&self, clip:&Clip) -> io::Result<Option<Clip>> {
        if clip.id.is_empty() {return Ok(None);}
        let Some(existing)=self.clips.iter().find(|c|c.id==clip.id) else{return Ok(None);};
        if existing.same_publication(clip) {Ok(Some(existing.clone()))}
        else {Err(io::Error::from(io::ErrorKind::AlreadyExists))}
    }

    pub(crate) fn commit_restoration(&mut self, clip:Clip) -> io::Result<Clip> {
        self.ensure_catalog_removal()?;
        self.commit_restoration_at(clip, &app_dir().join("clips.json"))
    }

    fn commit_restoration_at(&mut self, clip:Clip, catalog:&Path) -> io::Result<Clip> {
        let Some(pos)=self.clips.iter().position(|c| c.id==clip.id) else {
            return self.add_clip_checked_at(clip,catalog);
        };
        let mut next=self.clips[pos].clone();
        next.src=clip.src;
        next.files=clip.files;
        next.duration=clip.duration;
        next.source=clip.source;
        next.title=clip.title;
        next.rest.remove(VIDEO_REVISION_KEY);
        if clip.rest.get("chat_native_clip").and_then(Value::as_bool)==Some(true) {
            next.slug=clip.slug.clone();
            for key in ["chat_lines","chat_start_ms","chat_channel_id",CHAT_REVISIONS] {
                next.rest.remove(key);
            }
            next.rest.insert("chat_native_clip".into(), true.into());
        }
        for key in ["download_bytes", "recording_revision", OWNED_MEDIA_KEY, VIDEO_REVISION_KEY] {
            if let Some(value)=clip.rest.get(key) {next.rest.insert(key.into(),value.clone());}
        }
        let old=std::mem::replace(&mut self.clips[pos],next.clone());
        if let Err(e)=write_json(catalog,&self.clips) {
            self.clips[pos]=old;
            return Err(e);
        }
        Ok(next)
    }

    /// The editor must only retire a draft after this confirms the catalog write.
    pub(crate) fn add_clip_checked(&mut self, c: Clip) -> io::Result<Clip> {
        self.ensure_saving()?;
        let dir = app_dir();
        let clip = self.add_clip_checked_at(c, &dir.join("clips.json"))?;
        let _ = retire_publication(&dir, &clip);
        Ok(clip)
    }

    fn add_clip_checked_at(&mut self, c: Clip, catalog: &Path) -> io::Result<Clip> {
        let _pins=c.pin_outputs()?;
        if let Some(existing)=self.published(&c)? { return Ok(existing); }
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
        verify_document(&app_dir().join("clips.json"))?;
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
        let mut staged = Vec::<(PathBuf,PathBuf,OwnedMedia)>::new();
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
                let mut owner=OwnedMedia::inspect(&receipt)?;
                if !read_json::<Clip>(&receipt).is_some_and(|entry| entry.id == clip.id) { continue; }
                if !owner.still_owned()? {return Err(document::changed());}
                // Suppress recovery before committing the catalog, but keep
                // the receipt bytes until the commit succeeds. On a crash
                // before commit the old catalog row itself is still present.
                let backup = receipt.with_file_name(format!(".deleting-{}-{:016x}.receipt",clip.id,rand::random::<u64>()));
                owner.path=backup.to_str().ok_or(io::ErrorKind::InvalidData)?.to_owned();
                move_file(&receipt,&backup)?;
                staged.push((receipt,backup,owner));
                if !staged.last().unwrap().2.still_owned()? {return Err(document::changed());}
                sync_parent(&staged.last().unwrap().1)?;
            }
            write_json(&dir.join("clips.json"), &kept)
        })();
        if let Err(error) = commit {
            for (receipt, backup, owner) in staged.into_iter().rev() {
                if owner.still_owned().unwrap_or(false) && receipt.symlink_metadata().is_err_and(|e|e.kind()==io::ErrorKind::NotFound)
                    && move_file(&backup,&receipt).is_ok() { let _ = sync_parent(&receipt); }
            }
            return Err(error);
        }
        self.clips = kept;
        // These private backups no longer participate in recovery. A cleanup
        // error must not roll back a completed catalog transaction.
        for (_, _, owner) in staged { let _ = owner.remove_owned(); }
        Ok(removed)
    }

    pub(crate) fn save_catalog(&self) -> io::Result<()> {
        self.ensure_catalog_removal()?;
        write_json(&app_dir().join("clips.json"),&self.clips)
    }

    pub(crate) fn save_preferences(&self) -> io::Result<()> {
        self.ensure_saving()?;
        self.cfg.save_config(&app_dir().join("config.json"))
    }

    pub(crate) fn connect_twitch(&mut self, info: crate::twitch::TokenInfo) -> io::Result<()> {
        self.ensure_saving()?;
        self.cfg.set_twitch_at(&app_dir().join("config.json"), Some(info.into()), &credential::System)
    }

    pub(crate) fn disconnect_twitch(&mut self) -> io::Result<()> {
        self.ensure_saving()?;
        self.cfg.set_twitch_at(&app_dir().join("config.json"), None, &credential::System)
    }

    fn ensure_saving(&self) -> io::Result<()> {
        if NO_SAVE.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(io::Error::from(io::ErrorKind::PermissionDenied));
        }
        let dir=app_dir();
        document::check_profile(&dir)?;
        std::fs::create_dir_all(dir)
    }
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportFormat { #[default] Mp4, Mov, Mkv }

impl ExportFormat {
    pub const ALL: [Self; 3] = [Self::Mp4, Self::Mov, Self::Mkv];
    pub fn extension(self) -> &'static str {
        match self { Self::Mp4 => "mp4", Self::Mov => "mov", Self::Mkv => "mkv" }
    }
}

#[cfg(test)]
pub fn new_edit_path(root: &Path, login: &str, stem: &str, format: ExportFormat) -> Result<PathBuf, String> {
    new_edit_path_reserved(&edit_directory(root, login)?, login, stem, format, "", |_| false)
}

/// Resolve the same per-channel directory during export and crash recovery.
/// Recovery must never create a missing output directory.
pub(crate) fn edit_directory(root:&Path,login:&str) -> Result<PathBuf,String> {
    let root_len = root.to_string_lossy().encode_utf16().count();
    let room = 250usize.saturating_sub(root_len + 2);
    if room < 40 { return Err(crate::t("слишком длинный путь. Выбери папку экспорта ближе к корню диска.").into()); }
    let dir = root.join(shortened(login, (room-30).min(80)));
    Ok(dir)
}

/// The queue also reserves the description path across simultaneous formats.
pub(crate) fn new_edit_path_reserved(dir: &Path, login: &str, stem: &str, format: ExportFormat, aspect:&'static str, reserved: impl Fn(&Path) -> bool) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e|crate::tf!("не удалось создать папку экспорта. {}", disk_hint(&e)))?;
    let max = 250usize.saturating_sub(dir.to_string_lossy().encode_utf16().count()+16);
    let stem = shortened(&layout::named(login,stem),max.saturating_sub(aspect.len()));
    for n in 1..=99_999 {
        let out = dir.join(format!("{stem}{aspect}_edit{n}.{}", format.extension()));
        let exists = |path:&Path| path.try_exists().map_err(|e|disk_hint(&e));
        if !reserved(&out) && !exists(&out)? && !exists(&out.with_extension("txt"))? {return Ok(out);}
    }
    Err(crate::t("в папке слишком много версий этого клипа. Выбери другую папку экспорта.").into())
}

#[cfg(test)]
mod save_tests;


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
mod profile_integrity_tests;

#[cfg(test)]
mod credential_tests;
