//! Small, atomic run header and independently reusable chunks. Only aggregates,
//! relative positions and a digest identifying the source belong here. No
//! Config, clip URLs, playback credentials, chat text or raw audio.
use super::*;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const REVISION: u32 = 1;
const HEADER_LIMIT: u64 = 32 * 1024;
static RUNNING: Mutex<Vec<String>> = Mutex::new(Vec::new());

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Settings {
    count: u32,
    pre: u32,
    post: u32,
    threshold: u32,
    sensitivity: u32,
    quality: u32,
    format: String,
    vertical: String,
    audio: bool,
    chat: bool,
    screen_chat: bool,
    region: Option<[f32; 4]>,
    context: bool,
    smart: bool,
    track: Option<usize>,
}
impl Settings {
    pub(super) fn apply(&self, cfg: &mut store::Config) -> Option<usize> {
        let s = self;
        cfg.vod_top = s.count;
        cfg.pre = s.pre;
        cfg.post = s.post;
        cfg.min_score = s.threshold;
        cfg.sensitivity = s.sensitivity;
        cfg.quality = s.quality;
        cfg.format = s.format.clone();
        cfg.vertical_mode = s.vertical.clone();
        cfg.use_audio = s.audio;
        cfg.use_chat = s.chat;
        cfg.yt_chat = s.screen_chat;
        cfg.yt_chat_rect = s.region;
        cfg.context = s.context;
        cfg.smart_selection = s.smart;
        s.track
    }
    pub(super) fn new(cfg: &store::Config, track: Option<usize>) -> Self {
        Self {
            count: cfg.vod_top,
            pre: cfg.pre,
            post: cfg.post,
            threshold: cfg.min_score,
            sensitivity: cfg.sensitivity,
            quality: cfg.quality,
            format: cfg.format.clone(),
            vertical: cfg.vertical_mode.clone(),
            audio: cfg.use_audio,
            chat: cfg.use_chat,
            screen_chat: cfg.yt_chat,
            region: cfg.yt_chat_rect,
            context: cfg.context,
            smart: cfg.smart_selection,
            track,
        }
    }
    pub(super) fn summary(&self) -> String {
        let mut text = crate::tf!("Лимит клипов · {} · {} с до и {} с после",self.count,self.pre,self.post);
        if let Some(n) = self.track { text.push_str(&crate::tf!(" · дорожка {}",n+1)); }
        text
    }
    pub(super) fn valid(&self) -> bool {
        (1..=100).contains(&self.count)
            && self.pre <= 300
            && self.post <= 300
            && self.threshold <= 100
            && self.sensitivity <= 5
            && self.quality <= 8192
            && self.track.is_none_or(|t| t < 1024)
            && matches!(self.format.as_str(), "horizontal" | "vertical" | "both")
            && self.vertical.len() < 32
            && self
                .vertical
                .chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
            && self
                .region
                .is_none_or(|r| r.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)))
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub(super) enum Phase {
    Open,
    Audio,
    Chat,
    Cuts,
    Review,
    Saving,
}
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Resume {
    revision: u32,
    source: String,
    run: u64,
    options: Settings,
    phase: Phase,
    done: usize,
    total: usize,
    published: BTreeSet<usize>,
}
impl Resume {
    pub(crate) fn label(&self) -> String {
        let phase = match self.phase {
            Phase::Open => crate::t("открытие записи"),
            Phase::Audio => crate::t("звук"),
            Phase::Chat => crate::t("чат"),
            Phase::Cuts => crate::t("монтаж"),
            Phase::Review => crate::t("оценка"),
            Phase::Saving => crate::t("сохранение"),
        };
        let progress = if self.total == 0 {
            String::new()
        } else {
            crate::tf!(" · {} из {}", self.done, self.total)
        };
        crate::tf!(
            "Остался незавершённый разбор. Этап «{phase}»{progress}. Сохранено клипов: {}.",
            self.published.len()
        )
    }
    pub(crate) fn apply(&self, cfg: &mut store::Config) -> Option<usize> {
        self.options.apply(cfg)
    }
    pub(super) fn run_id(&self) -> u64 { self.run }
    pub(super) fn compatible(&self, options:&Settings) -> bool { self.options == *options }
    fn read(path: &Path, key: &str) -> Option<Self> {
        if !regular_file(path) || path.metadata().ok()?.len() > HEADER_LIMIT {
            return None;
        }
        let data = store::read_packed::<Self>(path, HEADER_LIMIT)?;
        (data.revision == REVISION
            && data.source == key
            && data.options.valid()
            && data.published.len() <= 100
            && data.done <= data.total
            && data.total <= crate::moments::track::MAX_SECONDS
            && data
                .published
                .iter()
                .all(|&s| s < crate::moments::track::MAX_SECONDS))
        .then_some(data)
    }
}
fn regular_file(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| m.is_file() && !redirected(&m))
}
fn redirected(meta: &std::fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}
fn safe_dir(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| m.is_dir() && !redirected(&m))
}
fn root() -> PathBuf {
    store::app_dir().join("recording-progress")
}
pub(super) fn source_key(source: &RecordingSource) -> Result<String, String> {
    use crate::transcript::Source;
    let version = match source {
        RecordingSource::Twitch(v) => Source::Twitch(v.clone()),
        RecordingSource::YouTube(v) => Source::YouTube(v.clone()),
        RecordingSource::FileOrUrl(v) => Source::FileOrUrl(v.clone()),
    }
    .cache_id()?;
    Ok(format!("{:x}", Sha256::digest(version.as_bytes())))
}
fn header(root: &Path, key: &str) -> PathBuf {
    root.join(format!("{key}.json.gz"))
}
pub(super) fn find(source: &RecordingSource) -> Option<Resume> {
    let dir = root();
    if !safe_dir(&dir) {
        return None;
    }
    let key = source_key(source).ok()?;
    Resume::read(&header(&dir, &key), &key)
}

pub(super) struct Checkpoint {
    dir: PathBuf,
    state: Resume,
    writable: bool,
}
impl Drop for Checkpoint {
    fn drop(&mut self) {
        RUNNING
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|s| s != &self.state.source);
    }
}
impl Checkpoint {
    pub(super) fn begin(
        source: &RecordingSource,
        cfg: &store::Config,
        track: Option<usize>,
        resume: Option<Resume>,
    ) -> Result<Self, String> {
        Self::open(
            root(),
            source_key(source)?,
            Settings::new(cfg, track),
            resume,
        )
    }
    fn open(
        dir: PathBuf,
        key: String,
        options: Settings,
        request: Option<Resume>,
    ) -> Result<Self, String> {
        if store::NO_SAVE.load(Ordering::Acquire) || !options.valid() {
            return Err(
                crate::t("Не удалось сохранить параметры анализа. Проверь профиль и настройки записи.")
                    .into(),
            );
        }
        std::fs::create_dir_all(&dir).map_err(|e| store::disk_hint(&e))?;
        if !safe_dir(&dir) {
            return Err(crate::t("Папка хода анализа недоступна.").into());
        }
        let mut active = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        if active.contains(&key) {
            return Err(crate::t("Эта запись уже разбирается.").into());
        }
        let path = header(&dir, &key);
        let previous = Resume::read(&path, &key);
        let retry = request.is_some();
        let data = if let Some(expected) = request {
            previous
                .as_ref()
                .filter(|s| {
                    s.source == expected.source && s.run == expected.run && s.options == options
                })
                .cloned()
                .ok_or(crate::t("Источник или сохранённый разбор изменился. Открой запись заново."))?
        } else {
            Resume {
                revision: REVISION,
                source: key.clone(),
                run: rand::random(),
                options,
                phase: Phase::Open,
                done: 0,
                total: 0,
                published: BTreeSet::new(),
            }
        };
        active.push(key);
        drop(active);
        let checkpoint = Self {
            dir,
            state: data,
            writable: true,
        };
        if !retry {
            checkpoint.flush()?;
            if let Some(old) = previous {
                checkpoint.retire(old.run);
            }
        }
        Ok(checkpoint)
    }
    pub(super) fn key(&self) -> String {
        format!("{:016x}", self.state.run)
    }
    pub(super) fn verify_source(&self, source: &RecordingSource) -> Result<(), String> {
        if self.state.source == source_key(source)? {
            Ok(())
        } else {
            Err(crate::t("Исходник изменился. Открой запись заново.").into())
        }
    }
    pub(super) fn clip_id(&self, event: usize) -> String {
        let material = format!(
            "fc-recording-v1:{}:{}:{event}",
            self.state.source,
            self.key()
        );
        format!("{:x}", Sha256::digest(material.as_bytes()))[..16].to_owned()
    }
    pub(super) fn already_saved(&self, e: &Engine, event: usize) -> Result<bool, String> {
        if self.state.published.contains(&event) {
            return Ok(true);
        }
        let id = self.clip_id(event);
        // Recovery receipts intentionally whitelist a few provenance fields,
        // including moment_offset but excluding the run-specific metadata.
        // The deterministic ID already covers the run, source and event.
        let existing = e.store.lock().unwrap().clips.iter().any(|clip| {
            clip.id == id
                && match clip.rest.get("analysis_run") {
                    Some(key) => key.as_str() == Some(self.key().as_str()),
                    None => {
                        clip.rest.get("moment_offset").and_then(|v| v.as_u64())
                            == Some(event as u64)
                    }
                }
        });
        if !existing
            && store::app_dir()
                .join("published")
                .join(format!("{id}.json"))
                .exists()
        {
            return Err(crate::t("Сохранённый файл ожидает восстановления в библиотеке. Перезапусти приложение перед продолжением.").into());
        }
        Ok(existing)
    }
    pub(super) fn saved(&mut self, event: usize) -> Result<(), String> {
        if self.state.published.insert(event) {
            self.flush()?;
        }
        Ok(())
    }
    pub(super) fn count(&self) -> usize {
        self.state.published.len()
    }
    pub(super) fn saving(&self) -> bool {
        self.state.phase == Phase::Saving || self.count() > 0
    }
    fn flush(&self) -> Result<(), String> {
        if !self.writable || store::NO_SAVE.load(Ordering::Acquire) || !safe_dir(&self.dir) {
            return Err(crate::t("Папка хода анализа недоступна.").into());
        }
        let path = header(&self.dir, &self.state.source);
        if path.exists() && !regular_file(&path) {
            return Err(crate::t("Неверный файл хода анализа.").into());
        }
        store::write_packed(&path, &self.state).map_err(|e| store::disk_hint(&e).to_string())
    }
    pub(super) fn stage(&mut self, phase: Phase, done: usize, total: usize) -> Result<(), String> {
        self.state.phase = phase;
        self.state.done = done.min(total);
        self.state.total = total;
        self.flush()
    }
    fn chunk(&self, kind: &str, index: usize) -> PathBuf {
        debug_assert!(kind.bytes().all(|c| c.is_ascii_alphanumeric()));
        self.dir.join(format!(
            "{}-{}-{kind}-{index}.json.gz",
            self.state.source,
            self.key()
        ))
    }
    pub(super) fn put<T: Serialize>(
        &self,
        kind: &str,
        index: usize,
        chunk: &T,
    ) -> Result<(), String> {
        if store::NO_SAVE.load(Ordering::Acquire) || !safe_dir(&self.dir) {
            return Err(crate::t("Папка хода анализа недоступна.").into());
        }
        let path = self.chunk(kind, index);
        if path.exists() && !regular_file(&path) {
            return Err(crate::t("Неверный файл этапа анализа.").into());
        }
        store::write_packed(&path, chunk).map_err(|e| store::disk_hint(&e).to_string())
    }
    pub(super) fn get<T: serde::de::DeserializeOwned>(
        &self,
        kind: &str,
        index: usize,
        limit: u64,
    ) -> Option<T> {
        let path = self.chunk(kind, index);
        if !regular_file(&path) || path.metadata().ok()?.len() > limit {
            return None;
        }
        store::read_packed(&path, limit)
    }
    fn retire(&self, run: u64) {
        if !safe_dir(&self.dir) {
            return;
        }
        let prefix = format!("{}-{run:016x}-", self.state.source);
        if let Ok(files) = std::fs::read_dir(&self.dir) {
            for file in files.flatten() {
                let name = file.file_name();
                let Some((kind, index)) = name
                    .to_str()
                    .and_then(|s| s.strip_prefix(&prefix))
                    .and_then(|s| s.strip_suffix(".json.gz"))
                    .and_then(|s| s.split_once('-'))
                else {
                    continue;
                };
                if matches!(
                    kind,
                    "audio" | "chat" | "scenes" | "youtube" | "ranking" | "weights" | "duration"
                ) && index.parse::<usize>().is_ok()
                    && regular_file(&file.path())
                {
                    let _ = std::fs::remove_file(file.path());
                }
            }
        }
    }
    pub(super) fn complete(&mut self) -> Result<(), String> {
        let path = header(&self.dir, &self.state.source);
        if !safe_dir(&self.dir)
            || Resume::read(&path, &self.state.source).is_none_or(|p| p.run != self.state.run)
        {
            return Err(crate::t("Сохранённый разбор изменился. Новые данные не удалены.").into());
        }
        // Remove the header first. Interruption cannot leave a resumable entry
        // referring to deliberately discarded chunks.
        std::fs::remove_file(path).map_err(|e| store::disk_hint(&e).to_string())?;
        self.writable = false;
        self.retire(self.state.run);
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gate31_clip_limit_in_resume_is_count_neutral_in_both_languages() {
        use crate::i18n::{self, Language};

        let mut cfg = store::Config {
            pre: 5,
            post: 14,
            ..Default::default()
        };
        for limit in [1, 2, 5, 11, 21, 22, 25, 100] {
            cfg.vod_top = limit;
            let saved = Settings::new(&cfg, Some(1));
            i18n::set(Language::Ru);
            assert_eq!(
                saved.summary(),
                format!("Лимит клипов · {limit} · 5 с до и 14 с после · дорожка 2")
            );
            i18n::set(Language::En);
            assert_eq!(
                saved.summary(),
                format!("Clip limit · {limit} · 5 s before and 14 s after · track 2")
            );
        }
        i18n::set(Language::Ru);
    }

    #[test]
    fn recording_checkpoint_rejects_a_foreign_source_and_reuses_only_intact_chunks() {
        let root = std::env::temp_dir().join(format!("fc-resume-{:016x}", rand::random::<u64>()));
        let source = RecordingSource::Twitch(format!("fixture-{}", rand::random::<u64>()));
        let key = source_key(&source).unwrap();
        let cfg = Settings::new(&store::Config::default(), None);
        let open = |request| Checkpoint::open(root.clone(), key.clone(), cfg.clone(), request);
        let mut cp = open(None).unwrap();
        assert!(cp.verify_source(&source).is_ok());
        assert!(
            cp.verify_source(&RecordingSource::Twitch("other".into()))
                .is_err()
        );
        cp.put("audio", 0, &[1, 2, 3]).unwrap();
        cp.put("audio", 300, &[4, 5, 6]).unwrap();
        cp.stage(Phase::Audio, 600, 900).unwrap();
        let path = header(&root, &key);
        let request = Resume::read(&path, &key).unwrap();
        std::fs::write(cp.chunk("audio", 300), b"truncated").unwrap();
        drop(cp);
        let mut next = open(Some(request.clone())).unwrap();
        assert_eq!(next.get::<[u32; 3]>("audio", 0, 256), Some([1, 2, 3]));
        assert!(next.get::<[u32; 3]>("audio", 300, 256).is_none());
        next.put("audio", 300, &[4, 5, 6]).unwrap();
        assert_eq!(next.get::<[u32; 3]>("audio", 300, 256), Some([4, 5, 6]));
        next.complete().unwrap();
        drop(next);
        let mut fresh = open(None).unwrap();
        let replacement = fresh.key();
        drop(fresh);
        assert!(open(Some(request)).is_err());
        let current = Resume::read(&path, &key).unwrap();
        fresh = open(Some(current)).unwrap();
        assert_eq!(fresh.key(), replacement);
        fresh.complete().unwrap();
        drop(fresh);
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn recording_checkpoint_resume_skips_committed_and_restart_uses_a_fresh_id() {
        let root =
            std::env::temp_dir().join(format!("fc-checkpoint-{:016x}", rand::random::<u64>()));
        let cfg = store::Config {
            token: "test-value-should-not-be-saved".into(),
            ..Default::default()
        };
        let settings = Settings::new(&cfg, Some(1));
        let url = format!(
            "https://test.invalid/{}?token=test-only",
            rand::random::<u64>()
        );
        let key = source_key(&RecordingSource::FileOrUrl(url)).unwrap();
        let open = |r| Checkpoint::open(root.clone(), key.clone(), settings.clone(), r);
        let mut first = open(None).unwrap();
        let first_id = first.clip_id(45);
        assert!(open(None).is_err());
        first.put("audio", 0, &vec![-10., -50.]).unwrap();
        first.stage(Phase::Audio, 2, 7).unwrap();
        first.saved(45).unwrap();
        let path = header(&root, &key);
        let header = Resume::read(&path, &key).unwrap();
        let json = serde_json::to_string(&header).unwrap();
        for s in ["https", "test-only", "test-value", "token"] {
            assert!(!json.contains(s));
        }
        let mut restored = store::Config::default();
        assert_eq!(header.apply(&mut restored), Some(1));
        assert_eq!(Settings::new(&restored, Some(1)), settings);
        drop(first);
        let second = open(Some(header.clone())).unwrap();
        assert_eq!(second.clip_id(45), first_id);
        assert_eq!(second.count(), 1);
        assert_eq!(
            second.get::<Vec<f64>>("audio", 0, 200).unwrap(),
            [-10., -50.]
        );
        let old = second.chunk("audio", 0);
        drop(second);
        let mut restart = open(None).unwrap();
        assert!(!old.exists());
        assert_ne!(restart.clip_id(45), first_id);
        let unrelated = root.join("other.txt");
        std::fs::write(&unrelated, b"keep").unwrap();
        let own = restart.chunk("chat", 0);
        restart.put("chat", 0, &[1u32]).unwrap();
        restart.complete().unwrap();
        drop(restart);
        assert!(!path.exists() && !own.exists() && unrelated.is_file());
        assert!(open(Some(header)).is_err());
        std::fs::remove_file(unrelated).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
