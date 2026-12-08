//! Настройки и список клипов на диске. Файлы совместимы с прежней версией на Python.
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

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
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub streamers: Vec<Streamer>,
    pub out_dir: String,
    pub edited_dir: String,
    pub format: String,
    pub quality: u32,
    pub vertical_mode: String,
    pub pre: u32,
    pub post: u32,
    pub min_score: u32,
    pub sensitivity: u32,
    pub use_chat: bool,
    pub use_audio: bool,
    pub ready_period: String,
    pub ready_top: u32,
    pub ready_keep: u32,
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
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Default for Config {
    fn default() -> Self {
        let videos = home().join("Videos");
        let out = if videos.join("TwitchClipper").is_dir() { videos.join("TwitchClipper") } else { videos.join("FastClipper") };
        Self {
            streamers: vec![],
            out_dir: out.to_string_lossy().into(),
            edited_dir: String::new(),
            format: "vertical".into(),
            quality: 1080,
            vertical_mode: "fill".into(),
            pre: 25,
            post: 15,
            min_score: 45,
            sensitivity: 3,
            use_chat: true,
            use_audio: true,
            ready_period: "LAST_DAY".into(),
            ready_top: 10,
            ready_keep: 5,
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
            rest: Map::new(),
        }
    }
}

impl Config {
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
    pub fn edited(&self) -> bool {
        self.source == "Редактор"
    }
    /// Клип из фильма, сериала или мультика (и его правки): живёт во вкладке «Фильмы».
    pub fn is_movie(&self) -> bool {
        self.source == "Фильм" || self.rest.get("movie").and_then(|v| v.as_bool()).unwrap_or(false)
    }
    /// Вкладка, где живёт клип и его правки: «Фильмы», «YouTube» или «Клипы» (стримы).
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

fn read_json<T: for<'a> Deserialize<'a>>(p: &Path) -> Option<T> {
    let text = std::fs::read_to_string(p).ok()?;
    serde_json::from_str(&text).ok()
}

fn write_json<T: Serialize>(p: &Path, v: &T) {
    let tmp = p.with_extension("json.tmp");
    if let Ok(text) = serde_json::to_string_pretty(v) {
        if std::fs::write(&tmp, text).is_ok() {
            let _ = std::fs::rename(&tmp, p);
        }
    }
}

impl Store {
    pub fn load() -> Self {
        let dir = app_dir();
        let old = dir.with_file_name("TwitchClipper");
        if !dir.exists() && old.is_dir() {
            // так приложение называлось раньше: переносим копией, старая папка остаётся
            let _ = copy_dir(&old, &dir);
        }
        let _ = std::fs::create_dir_all(&dir);
        let mut cfg: Config = read_json(&dir.join("config.json")).unwrap_or_default();
        if cfg.out_dir.trim().is_empty() {
            cfg.out_dir = Config::default().out_dir;
        }
        let clips: Vec<Clip> = read_json(&dir.join("clips.json")).unwrap_or_default();
        Self { cfg, clips }
    }

    pub fn save(&self) {
        let dir = app_dir();
        let _ = std::fs::create_dir_all(&dir);
        write_json(&dir.join("config.json"), &self.cfg);
        write_json(&dir.join("clips.json"), &self.clips);
    }

    pub fn add_clip(&mut self, mut c: Clip) -> Clip {
        if c.id.is_empty() {
            c.id = format!("{:010x}", rand::random::<u64>() & 0xff_ffff_ffff);
        }
        if c.created.is_empty() {
            c.created = chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
        }
        c.grade = crate::score::grade(c.score).into();
        self.clips.insert(0, c.clone());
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
    write_json(&base_path(), rows)
}

/// Подставляет в имя файла только допустимые символы.
pub fn safe_name(s: &str) -> String {
    s.chars().map(|c| if r#"<>:"/\|?*"#.contains(c) || c.is_control() { '_' } else { c }).collect::<String>().trim().to_string()
}
