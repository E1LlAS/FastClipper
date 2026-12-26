//! Полная запись в редакторе. Локальный оригинал остаётся в своей папке.
use crate::{
    engine::{Engine, Event, RecordingSource},
    extra, ff,
    store::{self, Clip, Config},
    twitch,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub fn open(engine: &Engine, source: RecordingSource, cfg: Config) {
    engine.start(move |engine| match retrieve(&engine, source, cfg) {
        Ok(clip) => engine.emit(Event::OpenEditor(clip)),
        Err(err) if !engine.stopped() => engine.emit(Event::Say(format!("Не удалось открыть запись. {err}"))),
        Err(_) => (),
    });
}

pub fn retrieve(engine: &Engine, source: RecordingSource, cfg: Config) -> Result<Clip, String> {
    retrieve_at(engine, source, cfg, 0.02)
}

pub(crate) fn retrieve_at(engine: &Engine, source: RecordingSource, cfg: Config, start:f64) -> Result<Clip, String> {
    let source = normalize(source);
    check_stop(&engine.stop)?;
    engine.progress("Открываю видео…", start);
    let say = |label| engine.progress(label, start);
    let (path, info, id) = if let RecordingSource::FileOrUrl(file) = &source
        && !is_url(file)
    {
        let path = std::path::absolute(file).map_err(|err| err.to_string())?;
        if !path.is_file() {
            return Err("Исходный файл записи не найден.".into());
        }
        let canonical = path.canonicalize().map_err(|err| err.to_string())?;
        let id = digest(&format!("local\0{}", canonical.display()));
        ff::ensure_ffmpeg(&say)?;
        let duration = duration(&path, &engine.stop)?;
        let title = path.file_stem().and_then(|part| part.to_str()).unwrap_or("Видео").to_owned();
        (path, Media { title, login: String::new(), duration, ..Default::default() }, id)
    } else {
        let id = remote_id(&source, cfg.quality);
        let directory = cache_directory(&cfg, &id);
        let (path, info) = if let Some(cached) = read_cache(&directory) {
            cached
        } else {
            ff::ensure_ffmpeg(&say)?;
            download(engine, &source, cfg.quality, &directory)?
        };
        (path, info, id)
    };

    check_stop(&engine.stop)?;
    let path = path.to_string_lossy().into_owned();
    let (url, home) = match &source {
        RecordingSource::Twitch(id) => (twitch::vod_page(id), "Клипы"),
        RecordingSource::YouTube(url) => (url.clone(), "YouTube"),
        RecordingSource::FileOrUrl(url) if is_url(url) => (url.clone(), "Фильмы"),
        RecordingSource::FileOrUrl(_) => (String::new(), "Фильмы"),
    };
    let clip = Clip {
        id,
        src: path.clone(),
        files: vec![path.clone()],
        login: info.login,
        source: "Полная запись".into(),
        created: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
        title: if info.title.trim().is_empty() { "Полная запись".into() } else { info.title },
        duration: info.duration,
        url: url.clone(),
        rest: serde_json::Map::from_iter([
            ("full_recording".into(), true.into()),
            ("recording_quality".into(), cfg.quality.into()),
            ("source_offset".into(), 0.into()),
            ("source_length".into(), info.duration.into()),
            ("source_path".into(), if url.is_empty() { path } else { String::new() }.into()),
            ("movie".into(), (home == "Фильмы").into()),
            ("home".into(), home.into()),
        ]),
        ..Default::default()
    };
    engine.progress("Видео готово к монтажу", 1.0);
    Ok(clip)
}

/// Удалённая запись уже загружена в выбранном качестве.
pub fn cached(source: &RecordingSource, cfg: &Config) -> bool {
    let source = normalize(source.clone());
    if matches!(&source, RecordingSource::FileOrUrl(path) if !is_url(path)) {
        return false;
    }
    read_cache(&cache_directory(cfg, &remote_id(&source, cfg.quality))).is_some()
}

fn cache_directory(cfg: &Config, id: &str) -> PathBuf {
    Path::new(&cfg.out_dir).join("Записи").join("Для редактора").join(id)
}

/// Оценка для подтверждения скачивания. Локальный файл передавать не нужно.
pub fn estimate(source: &RecordingSource, quality: u32, stop: &AtomicBool) -> Option<u64> {
    check_stop(stop).ok()?;
    match normalize(source.clone()) {
        RecordingSource::Twitch(id) => {
            let length = twitch::vod_info(&id).ok()??.length;
            check_stop(stop).ok()?;
            let bandwidth = twitch::vod_bandwidth(&id, quality)?;
            (length > 0).then_some((bandwidth as f64 * length as f64 / 8.0).ceil() as u64)
        }
        RecordingSource::FileOrUrl(file) if !is_url(&file) => Some(0),
        RecordingSource::YouTube(url) | RecordingSource::FileOrUrl(url) => {
            if !extra::ytdlp_path().is_file() {
                return None;
            }
            let length = extra::yt_info_with_stop(&url, stop).ok()?.length;
            (length > 0).then_some(())?;
            extra::section_bytes(&url, length as f64, quality, stop)
        }
    }
}

fn is_url(value: &str) -> bool {
    value.starts_with("https://") || value.starts_with("http://")
}

fn normalize(source: RecordingSource) -> RecordingSource {
    let RecordingSource::FileOrUrl(url) = source else { return source };
    if !is_url(&url) {
        return RecordingSource::FileOrUrl(url);
    }
    if let Some(id) = crate::kick::parse_vod_id(&url) {
        return RecordingSource::Twitch(id);
    }
    if let Ok(uri) = url.parse::<ureq::http::Uri>()
        && uri.host().is_some_and(|host| host.eq_ignore_ascii_case("twitch.tv") || host.eq_ignore_ascii_case("www.twitch.tv"))
        && let Some(id) = uri.path().trim_end_matches('/').strip_prefix("/videos/")
        && !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit())
    {
        return RecordingSource::Twitch(id.into());
    }
    if crate::yt_preview::video_id(&url).is_some() {
        return RecordingSource::YouTube(url);
    }
    RecordingSource::FileOrUrl(url)
}

fn digest(identity: &str) -> String {
    let hash = Sha256::digest(identity.as_bytes());
    format!("recording-{hash:x}")
}

fn remote_id(source: &RecordingSource, quality: u32) -> String {
    let identity = match source {
        RecordingSource::Twitch(id) => format!("vod\0{id}"),
        RecordingSource::YouTube(url) => format!("youtube\0{}", crate::yt_preview::video_id(url).unwrap_or(url)),
        RecordingSource::FileOrUrl(url) => format!("url\0{url}"),
    };
    digest(&format!("v1\0{quality}\0{identity}"))
}

fn check_stop(stop: &AtomicBool) -> Result<(), String> {
    if stop.load(Ordering::Relaxed) {
        return Err("Открытие записи остановлено.".into());
    }
    Ok(())
}

#[derive(Default, Deserialize, Serialize)]
struct Media {
    file: String,
    title: String,
    login: String,
    duration: f64,
    bytes: u64,
}

fn duration(path: &Path, stop: &AtomicBool) -> Result<f64, String> {
    let duration = ff::video_duration_stoppable(&path.to_string_lossy(), stop);
    check_stop(stop)?;
    if !duration.is_finite() || duration <= 0.0 {
        return Err("Не удалось определить длительность видео.".into());
    }
    Ok(duration)
}

fn read_cache(directory: &Path) -> Option<(PathBuf, Media)> {
    fs::read_dir(directory).ok()?.filter_map(Result::ok).find_map(|entry| {
        if !entry.file_name().to_string_lossy().starts_with("media-") || !entry.file_type().ok()?.is_dir() {
            return None;
        }
        let folder = entry.path();
        let data = store::read_json::<Media>(&folder.join("media.json"))?;
        let mut components = Path::new(&data.file).components();
        if !matches!(components.next(), Some(Component::Normal(_))) || components.next().is_some()
            || !data.duration.is_finite() || data.duration <= 0.0 || data.bytes == 0
        {
            return None;
        }
        let path = folder.join(&data.file);
        let metadata = fs::symlink_metadata(&path).ok()?;
        (metadata.is_file() && metadata.len() == data.bytes).then_some((path, data))
    })
}

/// Каждое скачивание владеет только своей новой папкой. Кэш виден после записи media.json.
struct DownloadDir {
    path: PathBuf,
    committed: bool,
}

impl DownloadDir {
    fn new(parent: &Path) -> Result<Self, String> {
        fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        let path = parent.join(format!("media-{:016x}", rand::random::<u64>()));
        fs::create_dir(&path).map_err(|err| err.to_string())?;
        Ok(Self { path, committed: false })
    }

    fn commit(&mut self, data: &Media) -> Result<(), String> {
        store::write_json(&self.path.join("media.json"), data).map_err(|err| err.to_string())?;
        self.committed = true;
        Ok(())
    }
}

impl Drop for DownloadDir {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

fn download(engine: &Engine, source: &RecordingSource, quality: u32, directory: &Path) -> Result<(PathBuf, Media), String> {
    let work = &mut DownloadDir::new(directory)?;
    let (path, title, login, expected) = match source {
        RecordingSource::Twitch(id) => {
            let info = twitch::vod_info(id)?.ok_or("Запись недоступна или эфир ещё идёт.")?;
            check_stop(&engine.stop)?;
            let (video, _) = twitch::vod_urls(id, quality)?;
            let video = video.ok_or("У записи нет доступного видеопотока.")?;
            let expected = if crate::kick::is_vod(id) {
                closed_hls_duration(&crate::kick::playlist(&video)?)?
            } else { finished_hls_duration(&video, &engine.stop)? };
            let path = work.path.join("source.mkv");
            let mut report = |value| engine.progress("Скачиваю полную запись…", 0.05 + 0.88 * value);
            report(0.0);
            let result = ff::run_monitored(
                &["-rw_timeout", ff::RW_TIMEOUT, "-user_agent", ff::UA, "-i", &video,
                    "-map", "0:v:0", "-map", "0:a:0?", "-c", "copy", &path.to_string_lossy()],
                &engine.stop,
                Duration::from_secs(8 * 60 * 60),
                Some((expected, &mut report)),
            );
            check_stop(&engine.stop)?;
            if !ff::ok(&result) {
                return Err("Не удалось скачать видеопоток записи.".into());
            }
            (path, info.title, info.login, expected)
        }
        RecordingSource::YouTube(url) | RecordingSource::FileOrUrl(url) => {
            extra::ensure_ytdlp(&|label| engine.progress(label, 0.02))?;
            check_stop(&engine.stop)?;
            let info = extra::yt_info_with_stop(url, &engine.stop)?;
            let mut sent = 0.0_f64;
            engine.progress("Скачиваю полную запись…", 0.05);
            let path = extra::download_video(url, &work.path, quality, &engine.stop, |progress| {
                sent = sent.max(progress);
                engine.progress("Скачиваю полную запись…", 0.05 + 0.88 * sent);
            })?;
            (path, info.title, info.channel, info.length as f64)
        }
    };
    check_stop(&engine.stop)?;
    engine.progress("Проверяю скачанную запись…", 0.95);
    let duration = duration(&path, &engine.stop)?;
    let tolerance = 3.0_f64.max(expected * 0.005);
    if expected > 0.0 && duration < expected - tolerance {
        return Err("Запись скачалась не полностью. Попробуй ещё раз.".into());
    }
    if let Some(cached) = read_cache(directory) {
        return Ok(cached);
    }
    let bytes = fs::metadata(&path).map_err(|err| err.to_string())?.len();
    let file = path.file_name().and_then(|name| name.to_str()).ok_or("Не удалось сохранить имя файла записи.")?.to_owned();
    let info = Media { file, title, login, duration, bytes };
    check_stop(&engine.stop)?;
    work.commit(&info)?;
    Ok((path, info))
}

fn finished_hls_duration(url: &str, stop: &AtomicBool) -> Result<f64, String> {
    check_stop(stop)?;
    let mut response = twitch::agent().get(url).call().map_err(|_| "Плейлист записи недоступен.")?;
    if !response.status().is_success() {
        return Err(format!("Плейлист записи недоступен ({}).", response.status()));
    }
    let text = response.body_mut().with_config().limit(8 * 1024 * 1024).read_to_string()
        .map_err(|_| "Не удалось прочитать плейлист записи.")?;
    check_stop(stop)?;
    closed_hls_duration(&text)
}

pub(crate) fn closed_hls_duration(text: &str) -> Result<f64, String> {
    if !text.trim_start().starts_with("#EXTM3U") {
        return Err("Сервис не вернул плейлист записи.".into());
    }
    if text.lines().any(|line| line.starts_with("#EXT-X-STREAM-INF:")) {
        return Err("Сервис не вернул видеопоток для выбранного качества записи.".into());
    }
    if !text.lines().any(|line| line.trim() == "#EXT-X-ENDLIST") {
        return Err("Эфир ещё идёт или полная запись пока обрабатывается.".into());
    }
    let duration: f64 = text.lines().filter_map(|line| {
        line.strip_prefix("#EXTINF:")?.split(',').next()?.parse::<f64>().ok()
    }).filter(|length| length.is_finite() && *length > 0.0).sum();
    if duration <= 0.0 {
        return Err("В плейлисте записи нет сегментов видео.".into());
    }
    Ok(duration)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_finished_hls_media_playlist_has_a_full_length() {
        let media = "#EXTM3U\n#EXTINF:3.0,\npart1.ts\n#EXTINF:4.5,\npart2.ts\n";
        assert!(closed_hls_duration(media).is_err());
        assert_eq!(closed_hls_duration(&format!("{media}#EXT-X-ENDLIST\n")).unwrap(), 7.5);
        assert!(closed_hls_duration("#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=2000000\nvariant.m3u8\n").is_err());
    }

    #[test]
    fn recognizes_public_recording_links() {
        assert!(matches!(normalize(RecordingSource::FileOrUrl("https://www.twitch.tv/videos/42?t=10s".into())), RecordingSource::Twitch(id) if id == "42"));
        let a = normalize(RecordingSource::FileOrUrl("https://www.youtube.com/watch?v=abcdefghijk".into()));
        let b = RecordingSource::YouTube("https://youtu.be/abcdefghijk".into());
        assert_eq!(remote_id(&a, 1080), remote_id(&b, 1080));
        assert_ne!(remote_id(&a, 1080), remote_id(&a, 720));
    }

    #[test]
    #[ignore = "requires FFmpeg and FC_TRANSCRIPT_FIXTURE"]
    fn full_recording_export_cannot_delete_source() {
        store::NO_SAVE.store(true,Ordering::Relaxed);
        let fixture=PathBuf::from(std::env::var_os("FC_TRANSCRIPT_FIXTURE").unwrap());
        let tmp=crate::live::SessionDir::new("source-qa").unwrap();
        let input=tmp.0.join("original.mp4");
        fs::copy(fixture,&input).unwrap();
        let sidecar=input.with_extension("txt");
        fs::write(&sidecar,"original notes").unwrap();
        let original=fs::read(&input).unwrap();
        let cfg=Config{out_dir:tmp.0.to_string_lossy().into_owned(),..Default::default()};
        let store=std::sync::Arc::new(std::sync::Mutex::new(store::Store{cfg:cfg.clone(),clips:vec![]}));
        let (tx,rx)=crossbeam_channel::unbounded();
        let e=Engine::new(store.clone(),tx);
        let c=retrieve(&e,RecordingSource::FileOrUrl(input.to_string_lossy().into()),cfg).unwrap();
        let mut editor=crate::editor_ui::EditorUi::new(store,e,egui::Context::default());
        editor.load(&c).unwrap();
        editor.e.a=editor.e.dur-2.0;
        editor.e.mode="frame".into();
        editor.e.ranges.push(crate::edit::Range{t0:0.3,t1:0.9,cut:false,beep:crate::censor::DEFAULT, sound: Default::default()});
        editor.export_test();
        let rendered=loop {
            if let Event::Edited {result,..}=rx.recv_timeout(Duration::from_secs(60)).unwrap(){
                break result.unwrap().clip;
            }
        };
        assert_eq!(rendered.src,rendered.files[0]);
        assert_ne!(rendered.src,c.src);
        assert!((ff::probe(&rendered.src).0-2.).abs()<0.2);
        assert!(Path::new(&rendered.src).starts_with(&tmp.0));
        crate::app::remove_clip_files(&rendered,|_|false);
        assert!(!Path::new(&rendered.src).exists());
        assert_eq!(original,fs::read(&input).unwrap());
        assert_eq!(fs::read_to_string(sidecar).unwrap(),"original notes");
    }

    #[test]
    #[ignore = "requires FFmpeg and FC_TRANSCRIPT_FIXTURE"]
    fn full_local_recording_opens_without_copy_or_library_entry() {
        let fixture = PathBuf::from(std::env::var_os("FC_TRANSCRIPT_FIXTURE").expect("Set FC_TRANSCRIPT_FIXTURE to a local video"));
        assert!(fixture.is_file());
        assert!(ff::ffmpeg().is_some(), "FFmpeg must be installed before the test");
        let before = fs::metadata(&fixture).unwrap();
        let out = std::env::temp_dir().join(format!("full-recording-test-{:016x}", rand::random::<u64>()));
        let cfg = Config { out_dir: out.to_string_lossy().into_owned(), ..Default::default() };
        let store = std::sync::Arc::new(std::sync::Mutex::new(store::Store { cfg: cfg.clone(), clips: Vec::new() }));
        let (tx, rx) = crossbeam_channel::unbounded();
        let engine = Engine::new(store.clone(), tx);
        let source = RecordingSource::FileOrUrl(fixture.to_string_lossy().into_owned());
        assert_eq!(estimate(&source, 1080, &engine.stop), Some(0));
        open(&engine, source, cfg);
        let clip = loop {
            match rx.recv_timeout(Duration::from_secs(30)).expect("full recording opened") {
                Event::OpenEditor(clip) => break clip,
                Event::Say(err) => panic!("{err}"),
                _ => (),
            }
        };
        assert_eq!(Path::new(&clip.src).canonicalize().unwrap(), fixture.canonicalize().unwrap());
        assert_eq!(clip.rest["source_path"].as_str(), Some(clip.src.as_str()));
        assert_eq!(clip.rest["full_recording"].as_bool(), Some(true));
        assert_eq!(clip.rest["source_length"].as_f64(), Some(clip.duration));
        assert_eq!(clip.rest["source_offset"].as_f64(), Some(0.0));
        assert!(clip.duration > 0.0);
        assert!(store.lock().unwrap().clips.is_empty());
        assert!(!out.exists());
        let after = fs::metadata(&fixture).unwrap();
        assert_eq!(before.len(), after.len());
        assert_eq!(before.modified().ok(), after.modified().ok());
    }
}
