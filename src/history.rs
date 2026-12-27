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
    let files = || std::iter::once(c.src.as_str()).chain(c.files.iter().map(String::as_str));
    if let Some(path) = draft {
        return Path::new(path).is_file().then_some(path)
            .or_else(|| Path::new(&c.src).is_file().then_some(c.src.as_str()));
    }
    // «Монтаж файла» takes the rendered file. A separate action reopens
    // the linked project. Older cards can have both paths under one id.
    if c.edited() && let Some(file)=c.files.iter().find(|file|Path::new(file).is_file()) {
        return Some(file);
    }
    files().find(|f| !f.is_empty() && Path::new(f).is_file())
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
    if n >= 1_000_000_000 { format!("{:.2} ГБ", n as f64 / 1e9) }
    else if n >= 1_000_000 { format!("{:.1} МБ", n as f64 / 1e6) }
    else { format!("{} КБ", n.div_ceil(1000)) }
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

    fn save(&self) -> std::io::Result<()> {
        if store::NO_SAVE.load(Ordering::Relaxed) { return Ok(()); }
        store::write_json(&store::app_dir().join("history.json"), &self.entries)
    }

    pub fn opened(&mut self, clip: Clip) -> std::io::Result<()> {
        if clip.id.is_empty() { return Ok(()); }
        self.remember(clip);
        self.save()
    }

    fn remember(&mut self, mut clip: Clip) {
        let size = std::iter::once(&clip.src).chain(&clip.files).find_map(|f| {
            std::fs::metadata(f).ok().filter(|m| m.is_file()).map(|m| m.len())
        });
        // Сохраняем публичный адрес, без ссылки для редактирования на платформе.
        clip.edit_url.clear();
        let source_track = clip.source_audio_track();
        clip.rest.retain(|key, _| matches!(key.as_str(), "home" | "movie" | "compilation" | "source_offset" | "source_length" |
            "source_path" | "moment_offset" | "moment_clock" | "moment_trigger" | "slice_batch" | "views" | "download_bytes" |
            "recording_quality" | "recording_duration" | "full_recording" | "chat_command" | "voice_command" | "clip_clock" |
            "viewer_mark" | "viewer_votes" | "recording_id" | "broadcast_start"));
        clip.sanitize_recording_identity();
        clip.remember_source_audio(source_track);
        if clip.url.is_empty() && !clip.slug.is_empty() && clip.source == "Клип зрителей" {
            clip.url = if let Some(id) = clip.slug.strip_prefix(crate::kick::CLIP_PREFIX) {
                format!("https://kick.com/{}/clips/{id}", crate::kick::slug(&clip.login))
            } else { format!("https://clips.twitch.tv/{}", clip.slug) };
        }
        let older = self.entries.iter().position(|e| e.clip.id == clip.id).map(|pos| self.entries.remove(pos));
        if let Some(e) = &older {
            if clip.url.is_empty() { clip.url.clone_from(&e.clip.url); }
        }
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
    let time = title.trim_end_matches(" · правка").rsplit_once(" · ")?.1;
    let (h, mm) = time.split_once('ч')?;
    let (m, ss) = mm.split_once('м')?;
    Some(h.parse::<u32>().ok()? as f64 * 3600.0 + m.parse::<u32>().ok()? as f64 * 60.0 + ss.strip_suffix('с')?.parse::<u32>().ok()? as f64)
}

impl Source {
    /// A remembered local path alone cannot restore a missing clip.
    pub(crate) fn for_restore(c: &Clip) -> Option<Self> {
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

pub struct Confirm {
    pub clip: Clip,
    pub source: Source,
    pub quality: u32,
    pub estimate: String,
    pub waiting: bool,
    draft: Option<Media>,
    previous_bytes: Option<u64>,
    started: Instant,
    stop: Arc<AtomicBool>,
    rx: crossbeam_channel::Receiver<Option<(u64, bool)>>,
}

impl Drop for Confirm {
    fn drop(&mut self) { self.stop.store(true, Ordering::Relaxed); }
}

impl Confirm {
    pub fn new(clip: Clip, source: Source, cfg: &Config, previous_bytes: Option<u64>, draft: Option<Media>) -> Self {
        let default = if matches!(source, Source::Direct(_)) { cfg.ready_quality } else { cfg.quality };
        let quality = clip.rest.get("recording_quality").and_then(|v|v.as_u64()).map(|v|v as u32)
            .unwrap_or_else(||draft.map_or(default, |d| d.size.1));
        let (tx, rx) = crossbeam_channel::bounded(1);
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let probe = source.clone();
        std::thread::spawn(move || {
            let _ = tx.send(probe.estimate(quality, &flag));
        });
        Self { clip, source, quality, estimate: "Уточняю объём загрузки…".into(), waiting: true,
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
            Some((0, _)) => "Отрезок будет вырезан из исходной записи на компьютере. Скачивать ничего не нужно.".into(),
            Some((n, true)) => format!("Будет скачано {}", bytes(n)),
            Some((n, false)) => format!("Будет скачано ≈ {}. Объём зависит от границ сегментов.", bytes(n)),
            None if self.clip.rest.get("download_bytes").and_then(|n| n.as_u64()).is_some_and(|n| n > 0) =>
                format!("Около {} по прошлой загрузке. Размер зависит от качества.", bytes(self.clip.rest["download_bytes"].as_u64().unwrap_or_default())),
            None if self.previous_bytes.is_some() => format!("Объём загрузки неизвестен. Прошлый файл занимал {}.", bytes(self.previous_bytes.unwrap())),
            None => "Сервис не сообщил объём загрузки.".into(),
        };
    }

    pub fn start(&self, engine: &Engine) {
        let (clip, source, quality, draft) = (self.clip.clone(), self.source.clone(), self.quality, self.draft);
        engine.start(move |e| {
            let r = restore(&e, clip, source, quality, draft).and_then(|c| {
                if c.is_full_recording() {return Ok(c);}
                let original=c.src.clone();
                e.store.lock().map_err(|_|"Список клипов недоступен.".to_owned())?
                    .commit_restoration(c)
                    .map_err(|err|format!("Файл остался в папке «Восстановленные». Список клипов не обновлён. {} {}",store::disk_hint(&err),original))
            });
            e.progress("", 0.0);
            e.emit(Event::Restored(r));
        });
    }
}

fn restore(e: &Engine, mut c: Clip, source: Source, quality: u32, draft: Option<Media>) -> Result<Clip, String> {
    if Path::new(&c.src).is_file() || (draft.is_none() && editor_path(&c, None).is_some()) { return Ok(c); }
    if c.is_full_recording() {
        let mut cfg=e.cfg();
        cfg.quality=quality;
        if c.url.is_empty() { return Err("Исходный файл перемещён. Верни его в прежнюю папку.".into()); }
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
        e.progress("Восстанавливаю клип…", 0.02);
        let cut = |src: &str, start: f64, length: f64, track: Option<usize>| {
            let result = ff::cut_exact_on_track(src, start, length, &out, &e.stop, track);
            if ff::ok(&result) { Ok(()) } else { Err("Не удалось получить отрезок записи.".to_owned()) }
        };
        match source {
            Source::Direct(slug) => {
                let link = twitch::clip_download_url_q(&slug, quality)?;
                twitch::download(&link, &out, Some(&e.stop), |p| e.progress("Скачиваю клип…", 0.05 + p * 0.9))?;
            }
            Source::TwitchVod(id, start, length) => {
                let (url, _) = twitch::vod_urls(&id, quality)?;
                cut(&url.ok_or("Запись недоступна.")?, start, length, None)?;
            }
            Source::Section(url, start, length) => {
                extra::cut_url(&url, start, length, &out, quality, &e.stop, true)?;
            }
            Source::Local(path, start, length) => cut(&path, start, length, c.source_audio_track())?,
        }
        if e.stopped() { return Err("Восстановление остановлено.".to_owned()); }
        let duration = ff::video_duration_stoppable(&out.to_string_lossy(), &e.stop);
        if duration <= 0.0 { return Err("В отрезке не оказалось кадров видео.".to_owned()); }
        if let Some(draft) = draft {
            let (len, size, _) = ff::probe(&out.to_string_lossy());
            if !draft.compatible(size, len) {
                return Err("Длина или пропорции видео изменились. Черновик сохранён, для него нужен прежний исходник.".into());
            }
        }
        if e.stopped() { return Err("Восстановление остановлено.".to_owned()); }
        store::publish_created(&out, &dest).map_err(|err| store::disk_hint(&err))?;
        let _=c.claim_created_file(&dest);
        c.src = dest.to_string_lossy().into_owned();
        if matches!(Source::from_clip(&c), Some(Source::Direct(_))) {
            if let Ok(meta) = dest.metadata() { c.rest.insert("download_bytes".into(), meta.len().into()); }
        }
        // Ссылка опубликованного клипа не может вернуть локальный монтаж.
        if c.edited() {
            c.source = "Исходник".into();
            c.title = c.title.trim_end_matches(" · правка").to_string();
        }
        c.files.retain(|file| Path::new(file).is_file());
        if c.files.is_empty() { c.files.push(c.src.clone()); }
        c.duration = duration;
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

#[cfg(test)]
mod tests {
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
