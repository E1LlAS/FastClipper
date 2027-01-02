//! Analysis of long recordings in resumable chunks. URLs live only for the
//! current attempt and are always reacquired from the original provider.
use super::{
    checkpoint::{Checkpoint, Phase},
    shortlist::{Candidate, Selection},
    *,
};
use crate::moments::{
    self, Events, Weights,
    track::{self, Chat, Track},
};
use serde::{Deserialize, Serialize};

const AUDIO_STEP: usize = 300;
const RETRIES: usize = 3;
const HALTED: &str = "остановлено";
const INTERRUPTED: &str = "Связь с записью оборвалась. Готовые части сохранены. Открой запись снова и нажми «Продолжить разбор».";
const FORBIDDEN: &str = "Сервис отказал в доступе к записи (HTTP 403). Проверь, открывается ли она на сайте без входа в аккаунт.";
const UNAUTHORIZED: &str = "Для просмотра записи нужна авторизация (HTTP 401).";
const NOT_FOUND: &str = "Запись недоступна на сайте (HTTP 404 или 410). Проверь ссылку.";
const NO_VIDEO: &str = "В записи нет доступного видеопотока.";
const DISK_FULL: &str = ff::VOD_DISK_FULL;
const CUT_FAILED: &str = "Не удалось обработать этот фрагмент видео.";
const DOWNLOAD_FAILED: &str = "Загрузка прервалась. Проверь соединение и повтори загрузку записи.";
const MODEL_FAILED: &str = "Не удалось завершить анализ YAMNet.";

// Only these local messages cross the boundary to the candidate selector.
// Never pass a response body or FFmpeg stderr to the log or the UI.
pub(super) fn should_pause(reason: &str) -> bool {
    matches!(
        reason,
        INTERRUPTED
            | FORBIDDEN
            | UNAUTHORIZED
            | NOT_FOUND
            | NO_VIDEO
            | DISK_FULL
            | ff::VOD_DENIED_SEGMENT
            | twitch::NO_PLAYBACK
    )
}

fn terminal_error(reason: &str) -> Option<&'static str> {
    if crate::channel_filter::is_error(reason) {
        return Some(crate::channel_filter::message());
    }
    if reason.contains("HTTP 403") || reason.contains("HTTP Error 403") {
        Some(FORBIDDEN)
    } else if reason.contains("HTTP 401") || reason.contains("HTTP Error 401") {
        Some(UNAUTHORIZED)
    } else if reason.contains("HTTP 404") || reason.contains("HTTP 410") {
        Some(NOT_FOUND)
    } else {
        match reason {
            HALTED => Some(HALTED),
            DISK_FULL => Some(DISK_FULL),
            ff::VOD_DENIED_SEGMENT => Some(ff::VOD_DENIED_SEGMENT),
            CUT_FAILED => Some(CUT_FAILED),
            MODEL_FAILED => Some(MODEL_FAILED),
            DOWNLOAD_FAILED => Some(DOWNLOAD_FAILED),
            NO_VIDEO => Some(NO_VIDEO),
            twitch::NO_PLAYBACK => Some(twitch::NO_PLAYBACK),
            _ => None,
        }
    }
}

fn retry<T>(
    e: &Engine,
    operation: &str,
    mut work: impl FnMut(usize) -> Result<T, String>,
) -> Result<T, String> {
    for attempt in 0..RETRIES {
        if e.stopped() {
            return Err(HALTED.into());
        }
        match work(attempt) {
            Ok(value) => {
                if attempt > 0 {
                    e.log(crate::tf!("{operation} · связь восстановлена."));
                }
                return Ok(value);
            }
            Err(reason) => {
                if e.stopped() {
                    return Err(HALTED.into());
                }
                if let Some(message) = terminal_error(&reason) {
                    return Err(message.into());
                }
                if attempt + 1 == RETRIES {
                    return Err(INTERRUPTED.into());
                }
                e.log(crate::tf!(
                    "{operation} · связь прервалась, повторяю попытку {} из {RETRIES}.",
                    attempt + 2
                ));
                sleep_or_stop(&e.stop, (1 << attempt) as f64);
            }
        }
    }
    unreachable!()
}

#[derive(Serialize, Deserialize)]
struct Sound {
    start: usize,
    levels: Vec<f64>,
    events: Vec<Events>,
}
impl Sound {
    fn valid(&self, start: usize, n: usize, neural: bool) -> bool {
        self.start == start
            && self.levels.len() == n
            && self
                .levels
                .iter()
                .all(|v| v.is_finite() && (-100.0..=15.0).contains(v))
            && self.events.len() == if neural { n } else { 0 }
    }
}
enum Audio<'a> {
    Local(&'a str, Option<usize>),
    Stream(&'a mut VodStream),
}
impl Audio<'_> {
    fn input(&self) -> (&str, Option<usize>) {
        match self {
            Self::Local(path, track) => (path, *track),
            Self::Stream(vod) => (vod.audio(), None),
        }
    }
}
struct VodStream {
    resolve: Box<dyn FnMut() -> twitch::R<twitch::VodStreams>>,
    video: String,
    audio: Option<String>,
    video_bps: u64,
    playlist: Option<String>,
}
impl VodStream {
    fn open(id: &str, quality: u32) -> Result<Self, String> {
        let id = id.to_owned();
        Self::from_provider(move || twitch::vod_streams(&id, quality))
    }
    fn from_provider(
        mut resolve: impl FnMut() -> twitch::R<twitch::VodStreams> + 'static,
    ) -> Result<Self, String> {
        let streams = resolve()?;
        Ok(Self {
            resolve: Box::new(resolve),
            video: streams.video.ok_or(NO_VIDEO)?,
            audio: streams.audio,
            video_bps: streams.video_bps,
            playlist: None,
        })
    }
    fn audio(&self) -> &str {
        self.audio.as_deref().unwrap_or(&self.video)
    }
    fn renew(&mut self) -> Result<(), String> {
        let streams = (self.resolve)()?;
        self.video = streams.video.ok_or(NO_VIDEO)?;
        self.audio = streams.audio;
        self.video_bps = streams.video_bps;
        self.playlist = None;
        Ok(())
    }
    // Both URLs belong to the same issuance, and the provider closure fixes
    // source and quality for this entire run. A refused master is terminal.
    fn read<T>(
        &mut self,
        e: &Engine,
        operation: &str,
        mut consume: impl FnMut(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut renewed = false;
        retry(e, operation, |attempt| {
            if attempt > 0 {
                self.renew()?;
            }
            if e.stopped() {
                return Err(HALTED.into());
            }
            match consume(self) {
                Err(reason) if reason == "HTTP 403" && !renewed && !e.stopped() => {
                    renewed = true;
                    e.log(crate::tf!(
                        "{operation} · HTTP 403, заново запрашиваю доступ к записи."
                    ));
                    self.renew()?;
                    if e.stopped() {
                        return Err(HALTED.into());
                    }
                    let result = consume(self);
                    if result.is_ok() && attempt == 0 {
                        e.log(crate::tf!("{operation} · связь восстановлена."));
                    }
                    result
                }
                result => result,
            }
        })
    }
    fn fetch(&mut self, e: &Engine, c: &Candidate, out: &Path) -> Result<PathBuf, String> {
        self.read(e, crate::t("Фрагмент записи"), |stream| {
            let r = ff::cut_vod(&stream.video, c.start as f64, c.len as f64, out, &e.stop);
            verify_transfer(&r, out, c.len, e)?;
            Ok(out.to_owned())
        })
    }
    fn download(
        &mut self,
        e: &Engine,
        file: &Path,
        length: f64,
        editor: bool,
    ) -> Result<(), String> {
        let seconds = length.max(1.);
        let hours = if editor { 8 } else { 4 };
        self.read(e, crate::t("Загрузка записи"), |stream| {
            let mut meter = crate::transfer::hls::Meter::new(
                Some(length), stream.video_bps, stream.playlist.take().as_deref(), true,
            );
            let mut received = 0.0_f64;
            let mut progress = |elapsed: f64, output: Option<u64>| {
                received = received.max(elapsed.min(seconds));
                let data = meter.sample(elapsed, output);
                if editor {
                    e.downloading(crate::t("Скачиваю полную запись…"), data, 0.05, 0.88);
                } else {
                    e.downloading(crate::t("Нарезка: скачиваю запись…"), data, 0.05, 0.3);
                }
            };
            progress(0., None);
            let result = ff::run_transfer(
                &[
                    "-loglevel",
                    "warning",
                    "-rw_timeout",
                    ff::RW_TIMEOUT,
                    "-user_agent",
                    ff::UA,
                    "-i",
                    &stream.video,
                    "-map",
                    "0:v:0",
                    "-map",
                    "0:a:0?",
                    "-c",
                    "copy",
                    &file.to_string_lossy(),
                ],
                &e.stop,
                Duration::from_secs(hours * 60 * 60),
                &mut progress,
            );
            // Whole-VOD remuxing has no safe append point. Never silently
            // start over after a substantial transfer, even on an expired URL.
            let started =
                received >= 30. || file.metadata().is_ok_and(|f| f.len() >= 16 * 1024 * 1024);
            match verify_transfer(&result, file, length.floor() as u64, e) {
                Err(reason) if started => {
                    Err(terminal_error(&reason).unwrap_or(DOWNLOAD_FAILED).into())
                }
                result => result,
            }
        })
    }
}

fn verify_transfer(
    r: &std::process::Output,
    out: &Path,
    seconds: u64,
    e: &Engine,
) -> Result<(), String> {
    let problem = ff::vod_error(&r.stderr);
    if !e.stopped() && problem.is_none() && ff::ok(r) && enough_media(out, seconds) {
        return Ok(());
    }
    let _ = std::fs::remove_file(out);
    if e.stopped() {
        return Err(HALTED.into());
    }
    if let Some(reason) = problem {
        return Err(reason.into());
    }
    Err(if ff::ok(r) { INTERRUPTED } else { CUT_FAILED }.into())
}

fn download_error(reason: String) -> String {
    if reason == INTERRUPTED {
        DOWNLOAD_FAILED.into()
    } else {
        reason
    }
}

pub(super) fn download_vod(
    e: &Engine,
    id: &str,
    quality: u32,
    file: &Path,
    length: u64,
) -> Result<(), String> {
    retry(e, crate::t("Плейлист записи"), |_| {
        VodStream::open(id, quality)
    })
    .and_then(|mut stream| stream.download(e, file, length as f64, false))
    .map_err(download_error)
}

pub(crate) fn download_for_editor(
    e: &Engine,
    id: &str,
    quality: u32,
    file: &Path,
) -> Result<f64, String> {
    let mut stream = retry(e, crate::t("Плейлист записи"), |_| {
        VodStream::open(id, quality)
    })
    .map_err(download_error)?;
    let body = stream
        .read(e, crate::t("Проверка записи"), |v| {
            if crate::kick::is_vod(id) {
                return crate::kick::playlist(&v.video);
            }
            let (code, text) = twitch::read_playlist(&twitch::agent(), &v.video)?;
            if code != 200 {
                return Err(format!("HTTP {code}"));
            }
            Ok(text)
        })
        .map_err(download_error)?;
    let expected = crate::full_recording::closed_hls_duration(&body)?;
    stream.playlist = Some(body);
    stream
        .download(e, file, expected, true)
        .map_err(download_error)?;
    Ok(expected)
}

fn enough_media(out: &Path, seconds: u64) -> bool {
    let dur = ff::probe(&out.to_string_lossy()).0;
    dur.is_finite() && dur > 0. && dur + 1. >= seconds as f64
}

fn one_sound(
    e: &Engine,
    src: &Audio<'_>,
    model: &mut Option<moments::yamnet::Model>,
    begin: usize,
    n: usize,
    total: usize,
) -> Result<Sound, String> {
    let (input, track) = src.input();
    let progress = |s: usize| {
        if s.is_multiple_of(10) {
            let at = (begin + s).min(total);
            e.progress(
                crate::tf!("Звук · {at} из {total} с"),
                at as f64 / total as f64,
            );
        }
    };
    let (mut levels, mut events) = if let Some(m) = model {
        // Twelve seconds are an exact multiple of the model's 480 ms hop.
        // Overlap keeps edge patches identical to a continuous scan.
        let overlap = begin.min(12);
        let from = begin - overlap;
        let length = (n + overlap + 12).min(total - from);
        let range = (from != 0 || length != total).then_some((from, length));
        let (audio, classes) = m
            .scan_range(input, track.unwrap_or(0), range, &e.stop, &|s| {
                progress(s.saturating_sub(overlap))
            })
            .map_err(|why| {
                if matches!(src, Audio::Stream(_))
                    && !why.starts_with("HTTP ")
                    && why != ff::VOD_LOST
                    && why != ff::VOD_DENIED_SEGMENT
                    && why != DISK_FULL
                    && !e.stopped()
                {
                    MODEL_FAILED.into()
                } else {
                    why
                }
            })?;
        (
            audio.into_iter().skip(overlap).take(n).collect::<Vec<_>>(),
            classes
                .into_iter()
                .skip(overlap)
                .take(n)
                .collect::<Vec<_>>(),
        )
    } else {
        let levels = match src {
            Audio::Stream(_) => {
                ff::vod_levels_checked(input, begin as f64, n as f64, Some(&e.stop), progress)?
            }
            Audio::Local(..) => ff::levels_on_track(
                input,
                (begin > 0).then_some(begin as f64),
                (n < total).then_some(n as f64),
                track,
                Some(&e.stop),
                progress,
            ),
        };
        (levels, vec![])
    };
    if e.stopped() {
        return Err(HALTED.into());
    }
    if levels.is_empty() || levels.len() + usize::from(begin + n == total) < n {
        return Err(crate::t("Звук считан не полностью.").into());
    }
    levels.resize(n, -90.);
    if model.is_some() {
        events.resize(n, Events::default());
    }
    Ok(Sound {
        start: begin,
        levels,
        events,
    })
}
fn sound(
    e: &Engine,
    cp: &mut Checkpoint,
    mut src: Audio<'_>,
    weights: &Weights,
    total: usize,
) -> Result<(Vec<f64>, Vec<Events>), String> {
    let mut model = if weights.neural && store::neural() {
        moments::yamnet::Model::open()
            .map_err(|_| e.log(crate::t("YAMNet недоступна. Анализирую громкость.")))
            .ok()
    } else {
        None
    };
    if let Some(m) = &model {
        e.log(format!("YAMNet · {}", m.device()));
    }
    let mut audio = Vec::with_capacity(total);
    let mut classes = Vec::new();
    let mut reused = 0;
    for begin in (0..total).step_by(AUDIO_STEP) {
        if e.stopped() {
            return Err(HALTED.into());
        }
        let n = AUDIO_STEP.min(total - begin);
        let chunk = if let Some(saved) = cp
            .get::<Sound>("audio", begin, 256 * 1024)
            .filter(|s| s.valid(begin, n, model.is_some()))
        {
            reused += n;
            saved
        } else {
            let read = |src: &mut Audio<'_>, model: &mut Option<moments::yamnet::Model>| {
                if let Audio::Stream(stream) = src {
                    stream.read(e, crate::t("Читаю звук"), |v| {
                        one_sound(e, &Audio::Stream(v), model, begin, n, total)
                    })
                } else {
                    one_sound(e, src, model, begin, n, total)
                }
            };
            let chunk = match read(&mut src, &mut model) {
                Ok(data) => data,
                Err(reason) if !e.stopped() && model.is_some() && !should_pause(&reason) => {
                    e.log(crate::t("Не удалось завершить анализ YAMNet. Перехожу на громкость без классификации."));
                    model = None;
                    classes.clear();
                    read(&mut src, &mut model)?
                }
                Err(reason) => return Err(reason),
            };
            cp.put("audio", begin, &chunk)?;
            cp.stage(Phase::Audio, begin + n, total)?;
            chunk
        };
        audio.extend(chunk.levels);
        classes.extend(chunk.events);
    }
    if reused > 0 {
        e.log(crate::tf!(
            "Из сохранённого разбора загружено {reused} с звука."
        ));
    }
    Ok((audio, classes))
}

fn chat(
    e: &Engine,
    cp: &mut Checkpoint,
    id: &str,
    login: &str,
    total: usize,
) -> Result<Option<Chat>, String> {
    let mut joined: Option<Chat> = None;
    const STEP: usize = 1800;
    for begin in (0..total).step_by(STEP) {
        if e.stopped() {
            return Err(HALTED.into());
        }
        let n = (total - begin).min(STEP);
        let chunk = if let Some(part) = cp
            .get::<Chat>("chat", begin, 256 * 1024)
            .filter(|v| v.valid_range(n) && !v.has_gaps())
        {
            part
        } else {
            let read = || {
                track::read_chat_range(id, login, begin, n, &e.stop, |f| {
                    let seconds = begin + (n as f64 * f).round() as usize;
                    e.progress(
                        crate::tf!("Читаю чат · {seconds} из {total} с"),
                        seconds as f64 / total as f64,
                    );
                })
            };
            let result = read();
            if e.stopped() {
                return Err(HALTED.into());
            }
            let result =
                if result.as_ref().is_some_and(Chat::has_gaps) || (result.is_none() && begin > 0) {
                    e.log(crate::t("Часть чата не получена. Повторяю запрос."));
                    read().or(result)
                } else {
                    result
                };
            if e.stopped() {
                return Err(HALTED.into());
            }
            if result.is_none() && begin == 0 {
                e.log(crate::t("Чат записи недоступен. Использую другие сигналы."));
                return Ok(None);
            }
            let part = result.unwrap_or_else(|| Chat::missing_range(n));
            cp.put("chat", begin, &part)?;
            cp.stage(Phase::Chat, begin + n, total)?;
            part
        };
        if let Some(all) = joined.as_mut() {
            all.append_range(chunk);
        } else {
            joined = Some(chunk);
        }
    }
    Ok(joined)
}
fn scene_range(src: &str, begin: usize, n: usize, stop: &AtomicBool) -> Result<Vec<u32>, String> {
    let overlap = usize::from(begin > 0);
    let from = (begin - overlap).to_string();
    let seconds = (n + overlap).to_string();
    let out = ff::run_for_audio_analysis(
        &[
            "-loglevel",
            "info",
            "-nostats",
            "-ss",
            &from,
            "-t",
            &seconds,
            "-i",
            src,
            "-an",
            "-sn",
            "-vf",
            "fps=3,scale=128:-2,select='gt(scene,0.25)',metadata=print:key=lavfi.scene_score",
            "-f",
            "null",
            "-",
        ],
        stop,
        Duration::from_secs(600),
    );
    if !ff::ok(&out) {
        return Err(crate::t("Не удалось прочитать видеоряд. Готовые части сохранены.").into());
    }
    let mut result = vec![0; n];
    for line in String::from_utf8_lossy(&out.stderr).lines() {
        if !line.contains("Parsed_metadata_") {
            continue;
        }
        if let Some(t) = line
            .split_ascii_whitespace()
            .find_map(|s| s.strip_prefix("pts_time:")?.parse::<f64>().ok())
            && t.is_finite()
            && t >= overlap as f64
            && t < (n + overlap) as f64
        {
            result[t as usize - overlap] += 1;
        }
    }
    Ok(result)
}
fn scene_cuts(
    e: &Engine,
    cp: &mut Checkpoint,
    path: &str,
    total: usize,
) -> Result<Vec<u32>, String> {
    let mut result = Vec::with_capacity(total);
    for begin in (0..total).step_by(AUDIO_STEP) {
        if e.stopped() {
            return Err(HALTED.into());
        }
        let n = (total - begin).min(AUDIO_STEP);
        let chunk = if let Some(saved) = cp
            .get::<Vec<u32>>("scenes", begin, 32 * 1024)
            .filter(|v| v.len() == n && v.iter().all(|&x| x <= 6))
        {
            saved
        } else {
            e.progress(
                crate::tf!("Смотрю монтаж · {begin} из {total} с"),
                begin as f64 / total as f64,
            );
            let data = if n == total {
                ff::scene_cuts(path, total, Some(&e.stop), |_| {})
            } else {
                scene_range(path, begin, n, &e.stop)?
            };
            if e.stopped() {
                return Err(HALTED.into());
            }
            cp.put("scenes", begin, &data)?;
            cp.stage(Phase::Cuts, begin + n, total)?;
            data
        };
        result.extend(chunk);
    }
    Ok(result)
}
fn length(cp: &Checkpoint, dur: f64) -> Result<usize, String> {
    if !dur.is_finite() || dur < 4. {
        return Err(crate::t("Для поиска моментов нужно хотя бы 4 секунды видео.").into());
    }
    let n = dur.ceil() as usize;
    if n > track::MAX_SECONDS {
        return Err(crate::t("Запись превышает 7 суток.").into());
    }
    if cp
        .get::<usize>("duration", 0, 256)
        .is_some_and(|old| old != n)
    {
        return Err(crate::t("Изменилась длительность исходника. Начни разбор заново.").into());
    }
    cp.put("duration", 0, &n)?;
    Ok(n)
}
fn original_weights(cp: &Checkpoint, current: &Weights) -> Result<Weights, String> {
    if let Some(mut saved) = cp.get::<Weights>("weights", 0, 1024) {
        saved.normalize();
        return Ok(saved);
    }
    let mut snapshot = *current;
    snapshot.normalize();
    cp.put("weights", 0, &snapshot)?;
    Ok(snapshot)
}
fn base_clip(
    c: &Candidate,
    who: &str,
    source: &str,
    url: &str,
    title: &str,
    dur: f64,
    cfg: &store::Config,
    files: Vec<String>,
    src: String,
    desc: String,
) -> Clip {
    Clip {
        files,
        src,
        desc,
        login: who.into(),
        source: source.into(),
        rest: serde_json::Map::from_iter([
            ("moment_offset".into(), (c.event as u64).into()),
            ("source_offset".into(), c.start.into()),
            ("source_length".into(), c.len.into()),
            ("recording_duration".into(), dur.into()),
            ("recording_quality".into(), cfg.quality.into()),
        ]),
        url: url.into(),
        title: format!(
            "{} · {}",
            title.chars().take(60).collect::<String>(),
            stamp(c.start)
        ),
        duration: c.len as f64,
        score: c.score,
        why: c.why.clone(),
        ..Default::default()
    }
}
fn has_plan(cp: &Checkpoint) -> bool {
    cp.saving()
        || cp
            .get::<Vec<Candidate>>("ranking", 0, 4 * 1024 * 1024)
            .is_some()
}

pub(super) fn vod(
    e: &Engine,
    id: &str,
    cfg: &store::Config,
    cp: &mut Checkpoint,
    work: &Path,
) -> Result<usize, String> {
    cp.verify_source(&RecordingSource::Twitch(id.into()))?;
    let info = retry(e, crate::t("Сведения о записи"), |_| {
        twitch::vod_info(id)
    })?
    .ok_or(crate::t("Запись не найдена."))?;
    let login = &info.login;
    let n = length(cp, info.length as f64)?;
    let is_kick = crate::kick::is_vod(id);
    if is_kick && !cfg.use_audio {
        return Err(crate::t("Для записей Kick включи анализ громкости в настройках записей.").into());
    }
    e.log(crate::tf!(
        "{login} · разбираю запись длительностью {} мин",
        n / 60
    ));
    let mut stream = retry(e, crate::t("Плейлист записи"), |_| {
        VodStream::open(id, cfg.quality)
    })?;
    let weights = &original_weights(cp, &cfg.live_for(login).weights)?;
    let mut map = Track::default();
    let mut levels = None;
    let mut history = None;
    if !has_plan(cp) {
        let mut events = vec![];
        if cfg.use_audio {
            let (audio, detected) = sound(e, cp, Audio::Stream(&mut stream), weights, n)?;
            levels = Some(audio);
            events = detected;
        }
        if cfg.use_chat && !is_kick {
            history = chat(e, cp, id, login, n)?;
        }
        if e.stopped() {
            return Err(HALTED.into());
        }
        let source = crate::transcript::Source::Twitch(id.into());
        map = Track::build(
            n,
            levels.as_deref().unwrap_or_default(),
            &events,
            history.as_ref(),
        );
        map.attach(&source, login, cfg.use_chat);
        map.automatic_save(e, &source);
        if !map.has_chat && !map.has_audio && !map.points.iter().any(|p| p.marks > 0 || p.clips > 0)
        {
            return Err(crate::t("Нет ни чата, ни звука для разбора. Готовые части сохранены.").into());
        }
    }
    let batch = cp.key();
    let speech = stream.audio().to_string();
    let selection = Selection {
        e,
        cfg,
        work,
        length: n,
        levels: levels.as_deref(),
        speech: cfg.use_audio.then_some(speech.as_str()),
        track: None,
    };
    selection.save(
        cp,
        |cap| {
            score::rank_recording(
                n,
                score::Chat::Messages {
                    counts: history.as_ref().map(|x| x.accepted.as_slice()),
                    reactions: history.as_ref().map(|x| x.responses.as_slice()),
                },
                levels.as_deref(),
                score::SelectionPolicy::from_config(cfg, cap),
                Some((&map, weights)),
            )
        },
        |c, out| stream.fetch(e, c, out),
        |c, path| {
            let tag = format!(
                "vod{}_{batch}_{:06}_{}",
                store::safe_name(id),
                c.start,
                c.score
            );
            let base = Engine::output_base(cfg, "Клипы", login, &tag);
            let (files, src, _) = Engine::save_clip_with_config(
                cfg,
                &path.to_string_lossy(),
                &base,
                (None, None),
                Some(&e.stop),
            )?;
            let mut clip = base_clip(
                c,
                login,
                "Запись стрима",
                &twitch::vod_page(id),
                &info.title,
                info.length as f64,
                cfg,
                files,
                src,
                extra::describe(login, &info.name, "", "", &tag),
            );
            attach_recording(&mut clip, id);
            Ok(clip)
        },
    )
}

fn safe_page(page: &str) -> String {
    let Ok(mut url) = url::Url::parse(page) else {
        return String::new();
    };
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return String::new();
    }
    let yt = crate::yt_preview::video_id(page).map(str::to_owned);
    if let Some(id) = yt {
        return format!("https://www.youtube.com/watch?v={id}");
    }
    if url.path().to_ascii_lowercase().ends_with(".m3u8") {
        return String::new();
    }
    url.set_fragment(None);
    if url
        .query_pairs()
        .any(|(key, _)| !matches!(key.as_ref(), "v" | "id" | "video" | "t"))
    {
        url.set_query(None);
    }
    url.into()
}
fn internet_cut(
    e: &Engine,
    url: &str,
    cfg: &store::Config,
    c: &Candidate,
    out: &Path,
) -> Result<PathBuf, String> {
    retry(e, crate::t("Загрузка отрезка"), |_| {
        let path = extra::yt_cut(url, c.start, c.len, out, cfg.quality, &e.stop)?;
        if enough_media(&path, c.len) {
            Ok(path)
        } else {
            let _ = std::fs::remove_file(path);
            Err(crate::t("Получен только фрагмент видео.").into())
        }
    })
}
pub(super) fn youtube(
    e: &Engine,
    url: &str,
    cfg: &store::Config,
    cp: &mut Checkpoint,
    work: &Path,
) -> Result<usize, String> {
    cp.verify_source(&RecordingSource::YouTube(url.into()))?;
    e.progress(crate::t("YouTube · проверяю ролик"), 0.);
    let info = retry(e, crate::t("Сведения о ролике"), |_| {
        extra::yt_info_with_stop(url, &e.stop)
    })?;
    let n = length(cp, info.length as f64)?;
    let mut who: String = info
        .channel
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_')
        .take(20)
        .collect();
    if who.is_empty() {
        who = "youtube".into();
    }
    let weights = &original_weights(cp, &cfg.live_for(&who).weights)?;
    let mut map = Track::default();
    let mut levels = None;
    let mut chat = None;
    let mut local = None;
    let plan = has_plan(cp);
    if !plan
        && cfg.yt_chat
        && let Some(rect) = cfg.yt_chat_rect
    {
        let messages = if let Some(cached) = cp
            .get::<Vec<u32>>("youtube", 0, 16 * 1024 * 1024)
            .filter(|v| v.len() <= n + 2)
        {
            cached
        } else {
            let low = retry(e, crate::t("YouTube · видео для чата"), |_| {
                extra::yt_video_low(url, work, &e.stop, |p| {
                    e.downloading(crate::t("Загружаю видео для чата"), p, 0., 1.)
                })
            })?;
            let motion = ff::chat_motion(&low.to_string_lossy(), rect, Some(&e.stop), |s| {
                if s % 30 == 0 {
                    e.progress(crate::t("Читаю чат на видео"), s as f64 / n as f64);
                }
            });
            if e.stopped() {
                return Err(HALTED.into());
            }
            cp.put("youtube", 0, &motion)?;
            cp.stage(Phase::Chat, n, n)?;
            motion
        };
        if messages.iter().filter(|v| **v > 0).count() >= 20 {
            chat = Some(messages);
        } else {
            e.log(crate::t("YouTube · в заданной области мало движения, анализирую звук."));
        }
    }
    let need_voice = cfg.context
        && cfg.neural_enabled
        && store::neural()
        && crate::subs::available_model().is_some();
    if (!plan && (cfg.use_audio || chat.is_none())) || need_voice {
        let download = retry(e, crate::t("YouTube · загрузка звука"), |_| {
            extra::yt_audio(url, work, &e.stop, |p| e.downloading(crate::t("Загружаю звук"), p, 0., 1.))
        });
        match download {
            Ok(path) => local = Some(path.to_string_lossy().to_string()),
            Err(reason) if !plan && chat.is_none() => return Err(reason),
            Err(_) => e.log(crate::t("Звук недоступен. Продолжаю по сохранённым данным.")),
        }
    }
    if !plan {
        let mut events = vec![];
        if let Some(path) = &local
            && (cfg.use_audio || chat.is_none())
        {
            let (audio, detected) = sound(e, cp, Audio::Local(path, None), weights, n)?;
            levels = Some(audio);
            events = detected;
        }
        let source = crate::transcript::Source::YouTube(url.into());
        map = Track::build(n, levels.as_deref().unwrap_or_default(), &events, None);
        map.attach(&source, &who, false);
        map.automatic_save(e, &source);
    }
    let batch = cp.key();
    Selection {
        e,
        cfg,
        work,
        length: n,
        levels: levels.as_deref(),
        speech: local.as_deref(),
        track: None,
    }
    .save(
        cp,
        |cap| {
            score::rank_recording(
                n,
                score::Chat::Screen(chat.as_deref()),
                levels.as_deref(),
                score::SelectionPolicy::from_config(cfg, cap),
                Some((&map, weights)),
            )
        },
        |c, out| internet_cut(e, url, cfg, c, out),
        |c, path| {
            let tag =
                store::safe_name(&format!("yt{}_{batch}_{:06}_{}", info.id, c.start, c.score));
            let base = Engine::output_base(cfg, "YouTube", &who, &tag);
            let (files, src, _) = Engine::save_clip_with_config(
                cfg,
                &path.to_string_lossy(),
                &base,
                (None, None),
                Some(&e.stop),
            )?;
            let desc = extra::describe(
                &who,
                &info.channel,
                "",
                "",
                &format!("{}{}", info.id, c.start),
            );
            Ok(base_clip(
                c,
                &who,
                "YouTube",
                &safe_page(&info.url),
                &info.title,
                n as f64,
                cfg,
                files,
                src,
                desc,
            ))
        },
    )
}

pub(super) fn movie(
    e: &Engine,
    input: &str,
    cfg: &store::Config,
    track: Option<usize>,
    cp: &mut Checkpoint,
    work: &Path,
) -> Result<usize, String> {
    let online = input.starts_with("https://") || input.starts_with("http://");
    let track = track.filter(|_| !online);
    let source = crate::transcript::Source::FileOrUrl(input.into());
    let identity = source.cache_id()?;
    cp.verify_source(&RecordingSource::FileOrUrl(input.into()))?;
    let unchanged = || -> Result<(), String> {
        if source.cache_id().as_deref() == Ok(identity.as_str()) {
            Ok(())
        } else {
            Err(crate::t("Исходный файл изменился. Открой его заново и повтори разбор.").into())
        }
    };
    let (title, page, file) = if online {
        let info = retry(e, crate::t("Проверяю видео"), |_| {
            extra::yt_info_with_stop(input, &e.stop)
        })?;
        let path = retry(e, crate::t("Видео для анализа"), |_| {
            extra::movie_low(input, work, &e.stop, |f| {
                e.downloading(crate::t("Скачиваю видео для разбора"), f, 0., 1.)
            })
        })?;
        (info.title, safe_page(&info.url), path)
    } else {
        let file = PathBuf::from(input);
        let title = file
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        (title, String::new(), file)
    };
    let path = file.to_string_lossy();
    let (dur, _, has_audio) = ff::probe_for_analysis(&path, track)?;
    let n = length(cp, dur)?;
    let weights = &original_weights(cp, &cfg.live.weights)?;
    let mut levels = vec![];
    let mut map = Track::default();
    let mut cuts = vec![];
    if !has_plan(cp) {
        let mut events = vec![];
        if has_audio {
            (levels, events) = sound(e, cp, Audio::Local(&path, track), weights, n)?;
        }
        unchanged()?;
        map = Track::build(n, &levels, &events, None);
        map.no_audio_stream = !has_audio;
        map.automatic_save_version(e, &source, &identity, track);
        cuts = scene_cuts(e, cp, &path, n)?;
        unchanged()?;
    }
    let mut who = title
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == ' ')
        .take(30)
        .collect::<String>()
        .trim()
        .replace(' ', "_");
    if who.is_empty() {
        who = "film".into();
    }
    let batch = cp.key();
    let analysis = Selection {
        e,
        cfg,
        work,
        length: n,
        levels: Some(&levels),
        speech: has_audio.then_some(&*path),
        track,
    };
    analysis.save(
        cp,
        |cap| {
            score::movie_rank(
                n,
                &cuts,
                &levels,
                score::SelectionPolicy::from_config(cfg, cap),
                Some((&map, weights)),
            )
            .into_iter()
            .map(|(score, event, why)| (score, event, why, None))
            .collect()
        },
        |c, out| {
            unchanged()?;
            if online && let Ok(p) = internet_cut(e, input, cfg, c, out) {
                return Ok(p);
            }
            if e.stopped() {
                return Err(HALTED.into());
            }
            let result =
                ff::cut_exact_on_track(&path, c.start as f64, c.len as f64, out, &e.stop, track);
            if !ff::ok(&result) {
                return Err(crate::t("Не удалось вырезать отрезок из видео.").into());
            }
            unchanged()?;
            Ok(out.to_owned())
        },
        |c, part| {
            unchanged()?;
            let base = Engine::output_base(
                cfg,
                "Фильмы",
                &who,
                &format!("{batch}_{:06}_{}", c.start, c.score),
            );
            let (files, src, _) = Engine::save_clip_with_config(
                cfg,
                &part.to_string_lossy(),
                &base,
                (None, None),
                Some(&e.stop),
            )?;
            let desc = extra::tagged_description(
                &title,
                [crate::t("#фильм"), crate::t("#нарезка"), crate::t("#моменты")].map(String::from),
            );
            let mut clip = base_clip(c, &who, "Фильм", &page, &title, dur, cfg, files, src, desc);
            clip.rest.insert(
                "source_path".into(),
                if online {
                    String::new()
                } else {
                    path.to_string()
                }
                .into(),
            );
            if !online {
                clip.remember_recording(&store::RecordingVersion::from_cache_id(&identity));
            }
            clip.slug = format!("{batch}{}", c.event);
            clip.remember_source_audio(track);
            Ok(clip)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};
    use std::fs;

    mod network;

    fn test_engine(
        cfg: &store::Config,
        clips: Vec<Clip>,
    ) -> (Engine, crossbeam_channel::Receiver<Event>) {
        let (tx, rx) = crossbeam_channel::unbounded();
        (
            Engine::new(
                Arc::new(Mutex::new(store::Store {
                    cfg: cfg.clone(),
                    clips,
                })),
                tx,
            ),
            rx,
        )
    }
    fn sandbox() -> PathBuf {
        let dir = PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated profile"));
        assert!(
            dir.is_absolute()
                && dir == store::app_dir()
                && dir
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("test-recording-")
        );
        assert!(std::env::var_os("FC_TEST").is_some() && ff::ffmpeg().is_some());
        dir
    }
    #[test]
    fn blocklist_is_terminal_instead_of_a_connection_failure() {
        let (engine, _) = test_engine(&store::Config::default(), vec![]);
        let mut calls = 0;
        let err = retry(&engine, "metadata", |_| {
            calls += 1;
            crate::channel_filter::check("ENZZAI")
        }).unwrap_err();
        assert_eq!(calls, 1);
        assert_eq!(err, crate::channel_filter::message());
        assert!(!should_pause(&err));
    }

    #[test]
    fn recording_retry_refreshes_and_never_echoes_remote_errors() {
        let (e, rx) = test_engine(&store::Config::default(), vec![]);
        let count = retry(&e, "Плейлист", |i| {
            if i == 0 {
                Err("https://example.invalid/?access=secret-fixture".into())
            } else {
                Ok(i + 1)
            }
        })
        .unwrap();
        assert_eq!(count, 2);
        let mut calls = 0;
        let denied = retry::<()>(&e, "Плейлист", |_| {
            calls += 1;
            Err("HTTP 403 /secret-fixture".into())
        })
        .unwrap_err();
        assert_eq!(calls, 1);
        assert!(!denied.contains("secret-fixture"));
        for event in rx.try_iter() {
            if let Event::Log(line) = event {
                assert!(!line.contains("secret-fixture"));
            }
        }
        e.stop.store(true, Ordering::Release);
        assert_eq!(
            retry::<()>(&e, "Плейлист", |_| panic!("cancelled")).unwrap_err(),
            HALTED
        );
    }

    #[test]
    #[ignore = "Isolated FC_PROFILE_DIR, synthetic 608s media, local FFmpeg only"]
    fn recording_continues_audio_and_video_at_chunk_boundaries() {
        let dir = sandbox();
        let path = dir.join("Поворот сцены.mkv");
        let file = path.to_str().unwrap();
        assert!(!path.exists());
        let input = ff::run(&[
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=128x72:r=3:d=608",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=8000:duration=608",
            "-vf",
            "drawbox=color=white:t=fill:enable='between(t,300,599.9)'",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-threads",
            "1",
            "-c:a",
            "pcm_s16le",
            file,
        ]);
        assert!(ff::ok(&input), "{}", String::from_utf8_lossy(&input.stderr));
        let src = RecordingSource::FileOrUrl(file.into());
        let cfg = store::Config {
            neural_enabled: false,
            ..Default::default()
        };
        let (e, rx) = test_engine(&cfg, vec![]);
        let mut cp = Checkpoint::begin(&src, &cfg, None, None).unwrap();
        let first =
            one_sound(&e, &Audio::Local(file, None), &mut None, 0, AUDIO_STEP, 608).unwrap();
        cp.put("audio", 0, &first).unwrap();
        cp.stage(Phase::Audio, AUDIO_STEP, 608).unwrap();
        drop(cp);
        let previous = pending_recording(&src).unwrap();
        let mut cp = Checkpoint::begin(&src, &cfg, None, Some(previous)).unwrap();
        let (levels, events) = sound(
            &e,
            &mut cp,
            Audio::Local(file, None),
            &Weights::default(),
            608,
        )
        .unwrap();
        assert_eq!(levels.len(), 608);
        assert_eq!(levels[..300], first.levels);
        assert!(levels.iter().all(|v| *v > -40.));
        assert!(events.is_empty());
        assert!(
            rx.try_iter()
                .any(|e| matches!(e,Event::Log(s) if s.contains("300 с звука")))
        );
        let cuts = scene_cuts(&e, &mut cp, file, 608).unwrap();
        let found = cuts
            .iter()
            .enumerate()
            .filter(|(_, count)| **count > 0)
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        eprintln!(
            "reused 300s, total {}s; scene boundaries {found:?}",
            levels.len()
        );
        assert_eq!(found, [300, 600]);
        assert_eq!(cuts, scene_cuts(&e, &mut cp, file, 608).unwrap());
        cp.complete().unwrap();
    }

    /// The two phases run in different processes. Until the first clip is
    /// already on disk the normal checkpoint is intentionally left untouched.
    #[test]
    #[ignore = "Two runs with FC_TEST_STAGE=interrupt then resume, isolated FC_PROFILE_DIR and FC_TEST_VOICE"]
    fn recording_resumes_native_after_interruption() {
        let dir = sandbox();
        let phase = std::env::var("FC_TEST_STAGE").unwrap();
        let src = dir.join("Тест с двумя дорожками.mkv");
        let store_path = dir.join("clips.json");
        let before = dir.join("first.json");
        let work = dir.join("work");
        let original = PathBuf::from(std::env::var_os("FC_TEST_VOICE").unwrap());
        let hash = |p: &Path| format!("{:x}", Sha256::digest(fs::read(p).unwrap()));
        let path = src.to_str().unwrap();
        let source = RecordingSource::FileOrUrl(path.into());
        let mut cfg = store::Config {
            out_dir: dir.to_string_lossy().into_owned(),
            format: "horizontal".into(),
            use_audio: true,
            neural_enabled: false,
            neural_cpu: true,
            gpu_encode: false,
            rate_clips: false,
            speech_title: false,
            context: false,
            pre: 2,
            post: 3,
            min_score: 1,
            sensitivity: 5,
            vod_top: 2,
            ..Default::default()
        };
        cfg.live.weights.neural = false;
        if phase == "interrupt" {
            assert!(!src.exists() && !store_path.exists());
            fs::create_dir(&work).unwrap();
            fs::copy(&original, &src).unwrap();
            let (e, _rx) = test_engine(&cfg, vec![]);
            let mut cp = Checkpoint::begin(&source, &cfg, Some(1), None).unwrap();
            let n = length(&cp, ff::probe_for_analysis(path, Some(1)).unwrap().0).unwrap();
            let (levels, _) = sound(
                &e,
                &mut cp,
                Audio::Local(path, Some(1)),
                &cfg.live.weights,
                n,
            )
            .unwrap();
            assert!(levels[22..30].iter().any(|&db| db > -40.));
            let folder = dir.join("recording-progress");
            let header = fs::read_dir(&folder)
                .unwrap()
                .flatten()
                .map(|d| d.path())
                .find(|p| p.file_name().unwrap().len() == 72)
                .unwrap();
            let mut saved_header = None;
            let result = Selection {
                e: &e,
                cfg: &cfg,
                work: &work,
                length: n,
                levels: Some(&levels),
                speech: Some(path),
                track: Some(1),
            }
            .save(
                &mut cp,
                |cap| {
                    assert_eq!(cap, 2);
                    vec![
                        (99, 23, "речь".into(), None),
                        (91, 28, "реакция".into(), None),
                    ]
                },
                |c, out| {
                    if c.event == 28 {
                        e.stop.store(true, Ordering::Release);
                        return Err(HALTED.into());
                    }
                    saved_header = Some(fs::read(&header).unwrap());
                    let result = ff::cut_exact_on_track(
                        path,
                        c.start as f64,
                        c.len as f64,
                        out,
                        &e.stop,
                        Some(1),
                    );
                    assert!(ff::ok(&result));
                    Ok(out.to_owned())
                },
                |c, f| {
                    let base = Engine::output_base(&cfg, "Фильмы", "test", "first");
                    let (files, source, _) = Engine::save_clip_with_config(
                        &cfg,
                        &f.to_string_lossy(),
                        &base,
                        (None, None),
                        Some(&e.stop),
                    )?;
                    let mut clip = base_clip(
                        c,
                        "test",
                        "Фильм",
                        "",
                        "первый",
                        n as f64,
                        &cfg,
                        files,
                        source,
                        "тест".into(),
                    );
                    clip.remember_source_audio(Some(1));
                    Ok(clip)
                },
            );
            assert_eq!(result.unwrap_err(), HALTED);
            assert_eq!(cp.count(), 1);
            let clips = store::read_json::<Vec<Clip>>(&store_path).unwrap();
            assert_eq!(clips.len(), 1);
            let clip = &clips[0];
            assert_eq!(clip.id, cp.clip_id(23));
            let digest = hash(Path::new(&clip.files[0]));
            store::write_json(&before, &(&clip.id, &clip.files[0], &digest)).unwrap();
            eprintln!(
                "committed id={} offset={} sha={digest}",
                clip.id, clip.rest["source_offset"]
            );
            // Simulate process death after the catalogue committed but before
            // the checkpoint's acknowledgement reached the filesystem.
            fs::write(&header, saved_header.unwrap()).unwrap();
            assert!(pending_recording(&source).is_some());
        } else {
            assert_eq!(phase, "resume");
            let mut clips = store::read_json::<Vec<Clip>>(&store_path).unwrap();
            assert_eq!(clips.len(), 1);
            let previous = pending_recording(&source).unwrap();
            cfg.vod_top = 1;
            let track = previous.apply(&mut cfg);
            assert_eq!(track, Some(1));
            assert_eq!(cfg.vod_top, 2);
            let (e, rx) = test_engine(&cfg, std::mem::take(&mut clips));
            e.start_recording(source.clone(), cfg, None, track, Some(previous));
            loop {
                match rx.recv_timeout(Duration::from_secs(30)).unwrap() {
                    Event::Busy(false) => break,
                    Event::Log(msg) => eprintln!("{msg}"),
                    _ => {}
                }
            }
            assert!(pending_recording(&source).is_none());
            assert_eq!(
                fs::read_dir(dir.join("recording-progress"))
                    .unwrap()
                    .count(),
                0
            );
            let clips = store::read_json::<Vec<Clip>>(&store_path).unwrap();
            assert_eq!(clips.len(), 2);
            let (id, file, digest) = store::read_json::<(String, String, String)>(&before).unwrap();
            assert_eq!(clips.iter().filter(|c| c.id == id).count(), 1);
            assert_eq!(digest, hash(Path::new(&file)));
            let mut starts = clips
                .iter()
                .map(|v| v.rest["source_offset"].as_u64().unwrap())
                .collect::<Vec<_>>();
            starts.sort();
            assert_eq!(starts, [21, 26]);
            for c in &clips {
                assert!(enough_media(Path::new(&c.files[0]), 5));
                assert_eq!(ff::editor_info(&c.files[0]).2.len(), 1);
                eprintln!(
                    "replayed id={} offset={} sha={}",
                    c.id,
                    c.rest["source_offset"],
                    hash(Path::new(&c.files[0]))
                );
            }
        }
        assert_eq!(hash(&src), hash(&original));
    }
}
