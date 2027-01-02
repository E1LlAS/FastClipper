//! В истории хранятся карточки открытых в редакторе клипов. Видео не копируем.
use crate::{engine::{Engine, Event}, extra, ff, store::{self, Clip, Config}, twitch};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use std::time::Instant;

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub clip: Clip,
    pub opened: String,
    pub size: Option<u64>,
}

/// Кадрирование в черновике привязано к конкретному исходнику. Вертикальный
/// экспорт не заменяет пропавший горизонтальный файл в таком проекте.
pub fn editor_path<'a>(c: &'a Clip, draft: Option<&'a str>) -> Option<&'a str> {
    let existing = |path: &&str| !path.is_empty() && Path::new(path).is_file();
    if let Some(path) = draft.filter(existing) { return Some(path); }
    // A render can remember its unedited original in src. Never silently
    // substitute that original for «Монтаж файла» or for a missing draft.
    if !c.edited() && Path::new(&c.src).is_file() { return Some(&c.src); }
    if draft.is_some() { return None; }
    c.files.iter().map(String::as_str).find(existing)
}

#[derive(Clone, Copy)]
pub struct Media {
    pub size: (u32, u32),
    pub duration: f64,
}

impl Media {
    pub(crate) fn from_edit(e:&crate::edit::Edit)->Self { Self {size:e.size,duration:e.dur} }
    pub fn compatible(self, size: (u32, u32), duration: f64) -> bool {
        let aspect = |(w,h): (u32, u32)| w as f64 / h.max(1) as f64;
        (self.duration - duration).abs() <= 0.1 && (aspect(size) / aspect(self.size) - 1.0).abs() <= 0.005
    }
}

pub fn bytes(n: u64) -> String {
    if n >= 1_000_000 { crate::transfer::size(n) }
    else { crate::tf!("{} КБ", n.div_ceil(1000)) }
}

#[derive(Default)]
pub struct History {
    pub entries: Vec<Entry>,
    pub query: String,
    pub filter: usize,
}

impl History {
    pub fn load() -> Self {
        Self { entries: store::read_user_json(&store::app_dir().join("history.json")).unwrap_or_default(), ..Default::default() }
    }

    /// Update only playback facts for the same card and file. A history
    /// entry must not inherit ownership, draft settings or the catalog title.
    pub(crate) fn observe_video(&mut self, id:&str, path:&str, revision:&str, duration:f64, bytes:u64) -> bool {
        let Some(entry)=self.entries.iter_mut().find(|e| e.clip.id==id
            && e.clip.tracked_video().map(String::as_str)==Some(path)) else { return false; };
        if !entry.clip.refresh_video(revision,duration) {return false;}
        entry.size=Some(bytes);
        true
    }

    pub(crate) fn save(&self) -> std::io::Result<()> {
        if store::NO_SAVE.load(Ordering::Relaxed) { return Ok(()); }
        store::write_json(&store::app_dir().join("history.json"), &self.entries)
    }

    pub fn opened(&mut self, clip: Clip) -> std::io::Result<()> {
        if clip.id.is_empty() { return Ok(()); }
        self.remember(clip);
        self.save()
    }

    fn remember(&mut self, mut clip: Clip) {
        let size = editor_path(&clip, None).and_then(|path| std::fs::metadata(path).ok()).map(|m| m.len());
        // Сохраняем публичный адрес, без ссылки для редактирования на платформе.
        clip.edit_url.clear();
        let source_track = clip.source_audio_track();
        // History can be the only remaining card. Keep clip-local public
        // messages, never arbitrary extra fields from a deserialized line.
        let chat = crate::chat_lines::local(&clip);
        let chat_revisions = if clip.rest.contains_key(store::CHAT_REVISIONS)
            || (clip.video_revision().is_some()
                && (!chat.is_empty() || crate::chat_lines::load::available(&clip)))
        {
            clip.chat_revisions()
        } else { None };
        clip.rest.retain(|key, value| matches!(key.as_str(), "home" | "movie" | "compilation" | "source_offset" | "source_length" |
            "source_path" | "recording_revision" | "local_media_revision" | "moment_offset" | "moment_clock" | "moment_trigger" | "slice_batch" | "views" | "download_bytes" |
            "recording_quality" | "recording_duration" | "full_recording" | "chat_command" | "voice_command" | "clip_clock" |
            "viewer_mark" | "viewer_votes" | "recording_id" | "broadcast_start") || match key.as_str() {
                "manual_replay" | "chat_native_clip" => value.as_bool() == Some(true),
                "chat_start_ms" => value.as_i64().is_some_and(|t| t > 0 && chrono::DateTime::from_timestamp_millis(t).is_some()),
                "chat_channel_id" => value.as_str().and_then(store::twitch_recording_id).is_some(),
                _ => false,
            });
        if let Some(keys) = chat_revisions {
            clip.rest.insert(store::CHAT_REVISIONS.into(), keys.into());
        }
        if !chat.is_empty() && let Ok(value) = serde_json::to_value(chat) {
            clip.rest.insert("chat_lines".into(), value);
        }
        clip.sanitize_recording_identity();
        clip.remember_source_audio(source_track);
        if clip.url.is_empty() && !clip.slug.is_empty() && clip.source == "Клип зрителей" {
            clip.url = if let Some(id) = clip.slug.strip_prefix(crate::kick::CLIP_PREFIX) {
                format!("https://kick.com/{}/clips/{id}", crate::kick::slug(&clip.login))
            } else { format!("https://clips.twitch.tv/{}", clip.slug) };
        }
        let older = self.entries.iter().position(|e| e.clip.id == clip.id).map(|pos| self.entries.remove(pos));
        if let Some(e) = &older
            && clip.url.is_empty() { clip.url.clone_from(&e.clip.url); }
        let size = size.or_else(|| older.and_then(|e| e.size));
        self.entries.insert(0, Entry { clip, size, opened: chrono::Local::now().format("%d.%m.%Y %H:%M").to_string() });
    }

    pub fn remove(&mut self, id: &str) -> std::io::Result<()> {
        if let Some(i) = self.entries.iter().position(|e| e.clip.id == id) {
            let removed = self.entries.remove(i);
            if let Err(e) = self.save() {
                self.entries.insert(i, removed);
                return Err(e);
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub enum Source {
    Direct(String),
    TwitchVod(String, f64, f64),
    Section(String, f64, f64),
    Local(String, f64, f64),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Missing {
    Restore,
    ChooseSource,
    Import,
}

impl Missing {
    pub(crate) fn action(c: &Clip, draft: bool) -> Self {
        if Source::for_restore(c).is_some() { Self::Restore }
        else if draft { Self::ChooseSource }
        else { Self::Import }
    }
}

fn legacy_start(title: &str) -> Option<f64> {
    let time = Clip::original_title(title).rsplit_once(" · ")?.1;
    let (h, mm) = time.split_once('ч')?;
    let (m, ss) = mm.split_once('м')?;
    Some(h.parse::<u32>().ok()? as f64 * 3600.0 + m.parse::<u32>().ok()? as f64 * 60.0 + ss.strip_suffix('с')?.parse::<u32>().ok()? as f64)
}

impl Source {
    /// A remembered local path alone cannot restore a missing clip.
    pub(crate) fn for_restore(c: &Clip) -> Option<Self> {
        // A public recording can restore its original, never a user's edit.
        if c.edited() { return None; }
        if c.is_full_recording() && c.url.is_empty() { return None; }
        Self::from_clip(c).filter(|source| match source {
            Self::Local(path, ..) => Path::new(path).is_file(),
            _ => true,
        })
    }

    pub fn from_clip(c: &Clip) -> Option<Self> {
        // A direct link or a timestamp in a title cannot restore a whole reel.
        if c.is_compilation() { return None; }
        if !c.url.is_empty() && let Some(slug) = twitch::parse_clip_slug(&c.url) {
            return Some(Self::Direct(slug));
        }
        if !c.slug.is_empty() && matches!(c.source.as_str(), "Клип зрителей" | "Эфир") {
            return Some(Self::Direct(c.slug.clone()));
        }
        let start = c.rest.get("source_offset").and_then(|v| v.as_f64()).or_else(|| legacy_start(&c.title))?;
        let length = c.rest.get("source_length").and_then(|v| v.as_f64()).unwrap_or(c.duration);
        if start < 0.0 || length <= 0.0 || !length.is_finite() { return None; }
        if let Some(file) = c.rest.get("source_path").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
            return Some(Self::Local(file.into(), start, length));
        }
        if let Some(id) = crate::kick::parse_vod_id(&c.url) {
            return Some(Self::TwitchVod(id,start,length));
        }
        if let Some(id) = c.url.strip_prefix("https://www.twitch.tv/videos/").or_else(|| c.url.strip_prefix("https://twitch.tv/videos/")) {
            let id = id.split(['?', '#', '/']).next()?;
            if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) {
                return Some(Self::TwitchVod(id.into(), start, length));
            }
        }
        if c.url.starts_with("https://") || c.url.starts_with("http://") {
            return Some(Self::Section(c.url.clone(), start, length));
        }
        None
    }

    pub(crate) fn estimate(&self, quality: u32, stop: &AtomicBool) -> Option<(u64, bool)> {
        match self {
            Self::Direct(slug) => {
                let url = twitch::clip_download_url_q(slug, quality).ok()?;
                if url.split('?').next()?.ends_with(".m3u8") { return None; }
                let response = twitch::agent().head(&url).call().ok()?;
                if !response.status().is_success() { return None; }
                let bytes: u64 = response.headers().get("content-length")?.to_str().ok()?.parse().ok()?;
                (bytes > 0).then_some((bytes, true))
            }
            Self::Section(url, _, length) => extra::section_bytes(url, *length, quality, stop).map(|n| (n, false)),
            Self::TwitchVod(id, _, length) => {
                let bps = twitch::vod_bandwidth(id, quality)?;
                Some(((bps as f64 * length / 8.0).ceil() as u64, false))
            }
            Self::Local(..) => Some((0, true)),
        }
    }
}

#[derive(Clone)]
pub(crate) struct RecoveryTarget {
    pub media: Media,
    pub source: Option<crate::editor_ui::SourceId>,
}

pub struct Confirm {
    pub(crate) recording: store::RecordingCheck,
    pub clip: Clip,
    pub source: Source,
    pub quality: u32,
    pub estimate: String,
    pub waiting: bool,
    draft: Option<RecoveryTarget>,
    previous_bytes: Option<u64>,
    started: Instant,
    stop: Arc<AtomicBool>,
    rx: crossbeam_channel::Receiver<Option<(u64, bool)>>,
}

impl Drop for Confirm {
    fn drop(&mut self) { self.stop.store(true, Ordering::Relaxed); }
}

impl Confirm {
    pub fn new(mut clip: Clip, source: Source, cfg: &Config, previous_bytes: Option<u64>, draft: Option<RecoveryTarget>) -> Self {
        // A draft can have an existing vertical rendition alongside its missing
        // original. Never pick up new files at old paths after confirmation.
        let missing = store::path_key(Path::new(&clip.src));
        clip.files.retain(|file| {
            draft.is_some() && Path::new(file).is_file() && store::path_key(Path::new(file)) != missing
        });
        let recording = clip.check_for_dialog(&source);
        let default = if matches!(source, Source::Direct(_)) { cfg.ready_quality } else { cfg.quality };
        let quality = clip.rest.get("recording_quality").and_then(|v|v.as_u64()).map(|v|v as u32)
            .unwrap_or_else(||draft.as_ref().map_or(default, |d| d.media.size.1));
        let (tx, rx) = crossbeam_channel::bounded(1);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let probe = source.clone();
        std::thread::spawn(move || {
            let _ = tx.send(probe.estimate(quality, &flag));
        });
        Self { clip, source, quality, recording, estimate: crate::t("Уточняю объём загрузки…").into(), waiting: true,
            draft, previous_bytes, started: Instant::now(), stop, rx }
    }

    pub fn poll(&mut self) {
        if !self.waiting { return; }
        let result = match self.rx.try_recv() {
            Ok(value) => value,
            Err(crossbeam_channel::TryRecvError::Empty) if self.started.elapsed().as_secs() < 12 => return,
            Err(_) => None,
        };
        self.waiting = false;
        self.estimate = match result {
            Some((0, _)) => crate::t("Отрезок будет вырезан из исходной записи на компьютере. Скачивать ничего не нужно.").into(),
            Some((n, true)) => crate::tf!("Будет скачано {}", bytes(n)),
            Some((n, false)) => crate::tf!("Будет скачано ≈ {}. Объём зависит от границ сегментов.", bytes(n)),
            None if self.clip.rest.get("download_bytes").and_then(|n| n.as_u64()).is_some_and(|n| n > 0) =>
                crate::tf!("Около {} по прошлой загрузке. Размер зависит от качества.", bytes(self.clip.rest["download_bytes"].as_u64().unwrap_or_default())),
            None if self.previous_bytes.is_some() => crate::tf!("Объём загрузки неизвестен. Прошлый файл занимал {}.", bytes(self.previous_bytes.unwrap())),
            None => crate::t("Сервис не сообщил объём загрузки.").into(),
        };
    }

    pub fn start(&self, engine: &Engine) {
        if !self.recording.allowed() { return; }
        let (clip, source, quality, draft) = (self.clip.clone(), self.source.clone(), self.quality, self.draft.clone());
        engine.start(move |e| {
            let r = restore(&e, clip, source, quality, draft).and_then(|c| {
                if c.is_full_recording() {return Ok(c);}
                let original=c.src.clone();
                e.store.lock().map_err(|_|crate::t("Список клипов недоступен.").to_owned())?
                    .commit_restoration(c)
                    .map_err(|err|crate::tf!("Файл остался в папке «Восстановленные». Список клипов не обновлён. {} {}",store::disk_hint(&err),original))
            });
            e.progress("", 0.0);
            e.emit(Event::Restored(r));
        });
    }
}

fn check_duration(source: &Source, duration: f64) -> Result<(), String> {
    if !duration.is_finite() || duration <= 0. {
        return Err(crate::t("В отрезке не оказалось кадров видео.").to_owned());
    }
    // ffmpeg may report success even if it reached EOF after only a few frames.
    // Allow frame rounding, but never replace a clip with a truncated fragment.
    if let Source::Local(_, _, length) | Source::TwitchVod(_, _, length) | Source::Section(_, _, length) = source
        && duration + 0.1_f64.min(length * 0.05) < *length
    {
        return Err(crate::tf!("Доступно только {duration:.2} с из {length:.2} с. Проверь исходник. Запись в истории не изменена."));
    }
    Ok(())
}

fn restore(e: &Engine, mut c: Clip, source: Source, quality: u32, draft: Option<RecoveryTarget>) -> Result<Clip, String> {
    // The operation is bound to the confirmed source. A file reappearing
    // under the missing clip's name does not prove that it is the same cut.
    if c.is_full_recording() {
        let mut cfg=e.cfg();
        cfg.quality=quality;
        if c.url.is_empty() { return Err(crate::t("Исходный файл перемещён. Верни его в прежнюю папку.").into()); }
        let mut restored=crate::full_recording::retrieve(e,crate::engine::RecordingSource::FileOrUrl(c.url.clone()),cfg)?;
        restored.id=c.id;
        return Ok(restored);
    }
    let dir = Path::new(&e.cfg().out_dir).join(crate::store::layout::category(c.home(), &c.login)).join("Восстановленные");
    std::fs::create_dir_all(&dir).map_err(|err| err.to_string())?;
    let tag = format!("{:016x}", rand::random::<u64>());
    let work = dir.join(format!("tmp_{tag}"));
    std::fs::create_dir(&work).map_err(|err| err.to_string())?;
    let out = work.join("clip.mp4");
    let dest = dir.join(crate::store::layout::named(&c.login, &format!("clip_{tag}.mp4")));
    let result = (|| {
        e.progress(crate::t("Восстанавливаю клип…"), 0.02);
        let cut = |src: &str, start: f64, length: f64, track: Option<usize>| {
            let result = ff::cut_exact_on_track(src, start, length, &out, &e.stop, track);
            if ff::ok(&result) { Ok(()) } else { Err(crate::t("Не удалось получить отрезок записи.").to_owned()) }
        };
        match &source {
            Source::Direct(slug) => {
                let link = twitch::clip_download_url_q(slug, quality)?;
                twitch::download(&link, &out, Some(&e.stop), |p| e.progress(crate::t("Скачиваю клип…"), 0.05 + p * 0.9))?;
            }
            Source::TwitchVod(id, start, length) => {
                let (url, _) = twitch::vod_urls(id, quality)?;
                cut(&url.ok_or(crate::t("Запись недоступна."))?, *start, *length, None)?;
            }
            Source::Section(url, start, length) => {
                extra::cut_url(url, *start, *length, &out, quality, &e.stop, true)?;
            }
            Source::Local(path, start, length) => {
                let recording = c.check_recording(path)?;
                cut(path, *start, *length, c.source_audio_track())?;
                recording.verify(path)?;
                c.remember_recording(&recording);
            }
        }
        if e.stopped() { return Err(crate::t("Восстановление остановлено.").to_owned()); }
        let duration = ff::video_duration_stoppable(&out.to_string_lossy(), &e.stop);
        if e.stopped() { return Err(crate::t("Восстановление остановлено.").to_owned()); }
        check_duration(&source, duration)?;
        if let Some(draft) = draft {
            let (len, size, _) = ff::probe(&out.to_string_lossy());
            if !draft.media.compatible(size, len) {
                return Err(crate::t("Длина или пропорции видео изменились. Черновик сохранён, для него нужен прежний исходник.").into());
            }
            if let Some(expected) = &draft.source {
                // Check the bytes, not just geometry, while the result is still private.
                let _guard = crate::editor_ui::lock_source_tracked(&out, Some(expected), &e.stop, &|_| {})
                    .map_err(|_| if e.stopped() {
                        crate::t("Восстановление остановлено.")
                    } else {
                        crate::t("Полученный файл отличается от исходника черновика. Найди прежнее видео. Клип и черновик не изменены.")
                    })?;
            }
        }
        if e.stopped() { return Err(crate::t("Восстановление остановлено.").to_owned()); }
        store::publish_created(&out, &dest).map_err(|err| store::disk_hint(&err))?;
        c.src = dest.to_string_lossy().into_owned();
        if let Source::Direct(slug) = &source {
            restored_native_chat(&mut c, slug);
        }
        if matches!(Source::from_clip(&c), Some(Source::Direct(_)))
            && let Ok(meta) = dest.metadata() { c.rest.insert("download_bytes".into(), meta.len().into()); }
        // Ссылка опубликованного клипа не может вернуть локальный монтаж.
        if c.edited() {
            c.source = "Исходник".into();
            c.title = Clip::original_title(&c.title).to_string();
        }
        c.files.retain(|file| Path::new(file).is_file());
        if c.files.is_empty() { c.files.push(c.src.clone()); }
        c.duration = duration;
        let _ = c.claim_created_file(&dest);
        Ok(c)
    })();
    // Только что созданный рабочий каталог. Могут остаться .part и временные дорожки yt-dlp.
    let _ = std::fs::remove_dir_all(&work);
    result
}

#[cfg(test)]
pub(crate) fn restore_voice_fixture(e: &Engine, mut c: Clip) -> Result<Clip, String> {
    let source = Source::from_clip(&c).unwrap();
    c.src.clear();
    c.files.clear();
    restore(e, c, source, 480, None)
}

// A confirmed Twitch link can recover a missing local auto-clip, but the
// platform file has its own trim. The local recording's chat no longer fits.
fn restored_native_chat(clip: &mut Clip, slug: &str) {
    if clip.source == "Эфир" {
        clip.slug = slug.to_owned();
        for key in ["chat_lines", "chat_start_ms", "chat_channel_id", store::CHAT_REVISIONS] {
            clip.rest.remove(key);
        }
        clip.rest.insert("chat_native_clip".into(), true.into());
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn history_only_accepts_timing_for_the_current_video() {
        let mut history=History::default();
        let clip=Clip{id:"card".into(),source:"Редактор".into(),src:"source.mp4".into(),
            files:vec!["render.mp4".into()],title:"Моя версия".into(),duration:7.,score:55,..Default::default()};
        history.remember(clip);
        assert!(!history.observe_video("card","source.mp4","A",10.,800));
        assert!(!history.observe_video("other","render.mp4","A",10.,800));
        assert!(history.observe_video("card","render.mp4","B",1.6,400));
        assert!(!history.observe_video("card","render.mp4","B",1.6,400));
        let current=&history.entries[0];
        assert_eq!(current.size,Some(400));
        assert_eq!(current.clip.duration,1.6);
        assert_eq!(current.clip.rating(),0);
        assert_eq!(current.clip.title,"Моя версия");
        assert!(current.clip.owned_media().is_empty());
    }

    #[test]
    fn analysis_voice_history_keeps_only_the_source_index() {
        let mut history = History::default();
        let mut clip = Clip { id: "qa-voice".into(), ..Default::default() };
        clip.remember_source_audio(Some(1));
        history.remember(clip.clone());
        assert_eq!(history.entries[0].clip.source_audio_track(), Some(1));
        assert!(history.entries[0].clip.rest.get("audio_track").is_none());
        clip.rest.insert("source_audio_track".into(), "not a stream".into());
        history.remember(clip);
        assert!(!history.entries[0].clip.rest.contains_key("source_audio_track"));
    }

    #[test]
    fn chat_review_never_rebinds_an_archive_to_a_replacement_with_the_same_length() {
        let mut history = History::default();
        let mut clip = Clip {
            id:"qa-replace".into(), source:"Запись стрима".into(), login:"fixture".into(),
            src:"recording.mp4".into(), files:vec!["recording.mp4".into()],duration:30.,
            ..Default::default()
        };
        clip.rest.insert("recording_id".into(), "123456789".into());
        clip.rest.insert("source_offset".into(), 45.25.into());
        assert!(clip.refresh_video("original", 30.));
        assert!(crate::chat_lines::load::available(&clip));
        assert!(clip.refresh_video("changed", 30.));
        assert!(!crate::chat_lines::load::available(&clip));
        history.remember(clip);
        let mut reopened = history.entries[0].clip.clone();
        assert!(!crate::chat_lines::load::available(&reopened));
        assert!(reopened.refresh_video("replaced-again", 30.));
        assert!(!crate::chat_lines::load::available(&reopened));
        assert!(reopened.refresh_video("original", 30.));
        assert!(crate::chat_lines::load::available(&reopened));
    }

    #[test]
    fn history_reopens_live_chat_without_the_catalog_and_drops_it_for_a_native_recovery() {
        let mut history = History::default();
        let mut clip = Clip { id:"qa-live".into(), source:"Эфир".into(), login:"guest".into(),
            duration:30., ..Default::default() };
        clip.rest.insert("chat_start_ms".into(), 1_700_000_000_123_i64.into());
        clip.rest.insert("chat_channel_id".into(), "123".into());
        clip.rest.insert("manual_replay".into(), true.into());
        clip.rest.insert("chat_lines".into(), serde_json::json!([
            {"at":1.5,"author":"Nick","text":"Hello","color":[1,2,3],"extra":"private"},
            {"at":30.0,"author":"Nick","text":"After"},
            {"at":2.5,"author":"Nick","text":"Edited","manual":true}
        ]));
        history.remember(clip);
        let mut saved = history.entries[0].clip.clone();
        assert_eq!(saved.rest["chat_channel_id"], "123");
        assert_eq!(saved.rest["chat_start_ms"], 1_700_000_000_123_i64);
        assert_eq!(saved.rest["manual_replay"], true);
        assert!(saved.rest["chat_lines"][0].get("extra").is_none());
        let lines = crate::chat_lines::local(&saved);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].color, Some([1,2,3]));
        assert!(crate::chat_lines::load::available(&saved));
        restored_native_chat(&mut saved, "ActiveSlug");
        history.remember(saved);
        let recovered = &history.entries[0].clip;
        assert!(crate::chat_lines::local(recovered).is_empty());
        assert!(!recovered.rest.contains_key("chat_start_ms") && !recovered.rest.contains_key("chat_channel_id"));
        assert!(crate::chat_lines::load::available(recovered));
    }

    #[test]
    fn history_keeps_only_verified_recording_identity() {
        let mut history = History::default();
        let mut clip = Clip { id: "qa-recording".into(), ..Default::default() };
        clip.rest.insert("recording_id".into(), "1234".into());
        clip.rest.insert("recording_url".into(), "https://example.invalid/?token=test".into());
        clip.rest.insert("source_offset".into(), 17.25.into());
        clip.rest.insert("broadcast_start".into(), 1798216700.into());
        history.remember(clip.clone());
        let memo = &history.entries[0].clip.rest;
        assert_eq!(memo["recording_url"], "https://www.twitch.tv/videos/1234");
        assert_eq!(memo["broadcast_start"], 1798216700);
        assert_eq!(memo["source_offset"], 17.25);
        for id in ["0", "", "1234?key=test", "123456789012345678901"] {
            clip.rest.insert("recording_id".into(), id.into());
            clip.rest.insert("broadcast_start".into(), (-1).into());
            history.remember(clip.clone());
            let memo = &history.entries[0].clip.rest;
            assert!(!memo.contains_key("recording_id") && !memo.contains_key("recording_url"));
            assert!(!memo.contains_key("broadcast_start"));
        }
    }

    #[test]
    fn history_recalls_the_viewer_badge_without_claiming_late_votes() {
        let mut history = History::default();
        let mut clip = Clip { id:"qa-chat".into(), ..Default::default() };
        clip.rest.insert("viewer_mark".into(),true.into());
        clip.rest.insert("viewer_votes".into(),17.into());
        clip.rest.insert("viewer_mark_id".into(),"original".into());
        history.remember(clip);
        let memo=&history.entries[0].clip.rest;
        assert_eq!(memo["viewer_mark"],true);
        assert_eq!(memo["viewer_votes"],17);
        assert!(!memo.contains_key("viewer_mark_id"));
    }
    use super::*;

    #[test]
    fn missing_history_file_offers_import_or_draft_selection_without_a_source() {
        let mut c = Clip { id: "original".into(), source: "Файл".into(), duration: 24., ..Default::default() };
        assert_eq!(Missing::action(&c, false), Missing::Import);
        assert_eq!(Missing::action(&c, true), Missing::ChooseSource);
        c.url = "https://clips.twitch.tv/ExampleSlug".into();
        assert_eq!(Missing::action(&c, false), Missing::Restore);
        assert_eq!(Missing::action(&c, true), Missing::Restore);
        // A public link on an edited compilation cannot restore the entire sequence.
        c.rest.insert("compilation".into(), true.into());
        assert_eq!(Missing::action(&c, false), Missing::Import);
        assert_eq!(Missing::action(&c, true), Missing::ChooseSource);
    }

    #[test]
    fn missing_history_slice_requires_an_existing_local_recording() {
        let dir = crate::live::SessionDir::new("history-source").unwrap();
        let path = dir.0.join("recording.mp4");
        let mut c = Clip { source: "Запись стрима".into(), duration: 9., ..Default::default() };
        c.rest.insert("source_offset".into(), 5.into());
        c.rest.insert("source_path".into(), path.to_str().unwrap().into());
        assert!(matches!(Source::from_clip(&c), Some(Source::Local(..))));
        assert_eq!(Missing::action(&c, false), Missing::Import);
        assert_eq!(Missing::action(&c, true), Missing::ChooseSource);
        std::fs::write(&path, b"recording").unwrap();
        assert_eq!(Missing::action(&c, false), Missing::Restore);
        assert!(c.owned_media().is_empty());
        c.source = "Полная запись".into();
        c.rest.insert("full_recording".into(), true.into());
        assert_eq!(Missing::action(&c, false), Missing::Import);
    }

    #[test]
    #[ignore="Нужны интернет, общедоступная запись Kick и ffmpeg"]
    fn public_history_kick_section() {
        let tmp = crate::live::SessionDir::new("history-qa").unwrap();
        let cfg=Config{out_dir:tmp.0.to_string_lossy().to_string(),quality:480,ready_quality:480,..Default::default()};
        let e=Engine::new(Arc::new(std::sync::Mutex::new(store::Store{cfg, clips:vec![]})),crossbeam_channel::unbounded().0);
        let mut c=Clip{ id:"qa".into(),url:"https://kick.com/gmhikaru/videos/01a2600e-d310-7dbf-9d68-746188d71edb".into(), duration:3.0,source:"Запись стрима".into(),..Default::default() };
        c.rest.insert("source_offset".into(),10.into());
        let src=Source::from_clip(&c).unwrap();
        assert!(matches!(src,Source::TwitchVod(_,10.0,3.0)));
        let estimate=src.estimate(480,&e.stop);
        let clip=restore(&e,c,src,480,None).expect("Восстановление отрезка Kick");
        assert!((clip.duration-3.0).abs()<0.15 && ff::probe(&clip.src).2);
        println!("Kick duration {} s, bytes {estimate:?}",clip.duration);
        assert!(estimate.is_some_and(|(bytes,_)|bytes>0));
    }

    #[test]
    #[ignore="Нужны интернет, общедоступный клип Twitch и ffmpeg"]
    fn public_history_twitch_clip() {
        let tmp = crate::live::SessionDir::new("clip-qa").unwrap();
        let cfg=Config{out_dir:tmp.0.to_string_lossy().to_string(),quality:480,ready_quality:480,..Default::default()};
        let e=Engine::new(Arc::new(std::sync::Mutex::new(store::Store{cfg,clips:vec![]})),crossbeam_channel::unbounded().0);
        let sample=twitch::top_clips("chess","LAST_MONTH",10).expect("Получить список клипов Twitch").into_iter()
            .filter(|c|c.duration>1.).min_by(|a,b|a.duration.total_cmp(&b.duration)).expect("Нужен клип");
        let c=Clip{ id:"qa".into(),slug:sample.slug,url:sample.url,duration:sample.duration,source:"Клип зрителей".into(),..Default::default() };
        let src=Source::from_clip(&c).unwrap();
        let size=src.estimate(480,&e.stop);
        let clip=restore(&e,c,src,480,None).expect("Восстановление клипа Twitch");
        assert!(clip.duration>0.5);
        let actual=std::fs::metadata(&clip.src).unwrap().len();
        println!("Twitch duration {} s, bytes {size:?} actual {actual}",clip.duration);
        assert_eq!(size,Some((actual,true)));
    }

    #[test]
    fn a_render_is_not_a_draft_source() {
        let render = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let c = Clip { src: "missing/source.mp4".into(), files: vec![render.clone()], ..Default::default() };
        assert_eq!(editor_path(&c, None), Some(render.as_str()));
        assert_eq!(editor_path(&c, Some(&c.src)), None);
        assert_eq!(editor_path(&c, Some(&render)), Some(render.as_str()));
    }
    #[test]
    fn rendered_file_and_its_original_are_different_editor_choices() {
        let path=std::env::current_exe().unwrap();
        let original=path.to_string_lossy().to_string();
        let rendered=path.parent().unwrap().join(".").join(path.file_name().unwrap()).to_string_lossy().to_string();
        assert_ne!(original,rendered);
        let mut c=Clip {src:original.clone(),source:"Редактор".into(),files:vec![rendered.clone()],..Default::default()};
        assert_eq!(editor_path(&c,None),Some(rendered.as_str()));
        assert_eq!(editor_path(&c,Some(&original)),Some(original.as_str()));
        c.source="Запись стрима".into();
        assert_eq!(editor_path(&c,None),Some(original.as_str()));
    }
    #[test]
    #[ignore = "Requires local FFmpeg"]
    fn restore_uses_the_confirmed_recording_even_if_the_old_path_reappears() {
        let tmp = crate::live::SessionDir::new("recover-race").unwrap();
        let recording = tmp.0.join("recording.mp4");
        let previous = tmp.0.join("cut.mp4");
        let input = ff::run(&[
            "-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=3",
            "-c:v", "libx264", "-preset", "ultrafast", &recording.to_string_lossy(),
        ]);
        assert!(ff::ok(&input), "{}", ff::err_text(&input));
        let cfg = Config { out_dir: tmp.0.to_string_lossy().into_owned(), ..Default::default() };
        let clip = Clip {
            id: "history-reappeared".into(),
            src: previous.display().to_string(),
            files: vec![previous.display().to_string()],
            source: "Запись стрима".into(),
            duration: 1.5,
            ..Default::default()
        };
        let src = Source::Local(recording.display().to_string(), 0.5, 1.5);
        let dialog = Confirm::new(clip, src.clone(), &cfg, None, None);
        let store = store::Store { cfg, clips: vec![] };
        let engine = Engine::new(Arc::new(std::sync::Mutex::new(store)), crossbeam_channel::unbounded().0);
        std::fs::write(&previous, b"unrelated").unwrap();
        let result = restore(&engine, dialog.clip.clone(), src, 480, None).unwrap();
        assert_ne!(Path::new(&result.src), previous);
        assert_eq!(result.files, [result.src.clone()]);
        assert!((ff::probe(&result.src).0 - 1.5).abs() < 0.1);
        assert_eq!(std::fs::read(previous).unwrap(), b"unrelated");
    }

    #[test]
    fn restore_rejects_truncation_before_publication() {
        for source in [Source::Local("input".into(), 3.8, 5.), Source::TwitchVod("id".into(), 3.8, 5.),
                       Source::Section("url".into(), 3.8, 5.)] {
            assert!(check_duration(&source, 0.6).is_err());
            assert!(check_duration(&source, 4.98).is_ok());
        }
        let source = Source::Local("input".into(), 1., 1.8);
        assert!(check_duration(&source, 1.793).is_ok());
        assert!(check_duration(&source, f64::NAN).is_err());
        assert!(check_duration(&Source::Direct("clip".into()), 0.6).is_ok());
    }
    #[test]
    fn missing_render_never_opens_the_unedited_original() {
        let dir = crate::live::SessionDir::new("history-render").unwrap();
        let raw = dir.0.join("original.mp4");
        let render = dir.0.join("original_edit1.mp4");
        std::fs::write(&raw, b"source").unwrap();
        std::fs::write(&render, b"rendered").unwrap();
        let c = Clip {
            id:"test-result".into(), source:"Редактор".into(),
            src:raw.to_string_lossy().into_owned(), files:vec![render.to_string_lossy().into_owned()],
            url:"https://clips.twitch.tv/ExampleSlug".into(), ..Default::default()
        };
        let mut history = History::default();
        history.remember(c.clone());
        assert_eq!(history.entries[0].size, Some(8));
        std::fs::rename(&render, dir.0.join("moved.mp4")).unwrap();
        assert_eq!(editor_path(&c, None), None);
        assert_eq!(editor_path(&c, Some(&c.files[0])), None);
        assert_eq!(Missing::action(&c, false), Missing::Import);
        assert_eq!(Missing::action(&c, true), Missing::ChooseSource);
        assert_eq!(editor_path(&c, Some(&c.src)), Some(c.src.as_str()));
    }
    #[test]
    fn drafts_allow_proportional_rescaling_only() {
        let m = Media { size: (1920,1080), duration: 30.0 };
        assert!(m.compatible((1280,720), 30.033));
        assert!(!m.compatible((1080,1920), 30.0));
        assert!(!m.compatible((1920,1080), 27.0));
    }
    #[test]
    fn editor_history_is_unique_and_keeps_public_links() {
        let mut history = History::default();
        for id in ["first", "second", "first"] {
            history.remember(Clip { id: id.into(), source: "Эфир".into(), url: "https://clips.twitch.tv/ExampleSlug".into(),
                edit_url: "private".into(), ..Default::default() });
        }
        assert_eq!(history.entries.len(), 2);
        let first = &history.entries[0].clip;
        assert_eq!(first.id, "first");
        assert!(first.edit_url.is_empty());
        assert!(matches!(Source::from_clip(first), Some(Source::Direct(s)) if s == "ExampleSlug"));
    }
    #[test]
    fn recording_uses_cut_start_not_reaction_time() {
        let mut clip = Clip { url: "https://www.twitch.tv/videos/123456".into(), duration: 22.0,
            title: "Тест · 0ч00м13с".into(), ..Default::default() };
        clip.rest.insert("moment_offset".into(), 22.into());
        assert!(matches!(Source::from_clip(&clip), Some(Source::TwitchVod(_, 13.0, 22.0))));
        clip.rest.insert("source_offset".into(), 11.into());
        clip.rest.insert("source_length".into(), 8.25.into());
        assert!(matches!(Source::from_clip(&clip), Some(Source::TwitchVod(_, 11.0, 8.25))));
        clip.url.clear();
        assert!(Source::from_clip(&clip).is_none());
    }
}
