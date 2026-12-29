//! Загрузка VOD. Адреса сегментов не попадают в командную строку, логи,
//! историю или черновик. В FFmpeg передаются только локальные временные файлы.
use super::*;
use crate::engine::RecordingSource;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub(super) fn segment(frame: &Embed, part: &hls::Part, stop: &AtomicBool) -> R<Vec<u8>> {
    let origin = frame.origin();
    let mut why = crate::t("Не удалось загрузить часть видео.").to_string();
    for attempt in 0..3 {
        check(stop)?;
        if attempt > 0 {
            std::thread::sleep(Duration::from_millis(170 * attempt));
        }
        let mut res = match twitch::agent()
            .get(part.url.as_str())
            .header("User-Agent", UA)
            .header("Origin", &origin)
            .header("Referer", format!("{origin}/"))
            .config()
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(30)))
            .build()
            .call()
        {
            Ok(res) => res,
            Err(_) => continue,
        };
        let status = res.status();
        if !status.is_success() {
            why = crate::tf!("Фрагмент недоступен (HTTP {}).", status.as_u16());
            if !status.is_server_error() {
                break;
            }
            continue;
        }
        let length = res
            .headers()
            .get("Content-Length")
            .and_then(|h| h.to_str().ok())
            .and_then(|s| s.parse::<usize>().ok());
        const LIMIT: usize = 32 * 1024 * 1024;
        if length.is_some_and(|len| len > LIMIT) {
            return Err(crate::t("Размер фрагмента превышает лимит.").into());
        }
        let mut data = Vec::with_capacity(length.unwrap_or(4096));
        let mut buf = [0; 32 * 1024];
        let mut reader = res.body_mut().as_reader();
        loop {
            check(stop)?;
            let Ok(n) = reader.read(&mut buf) else {
                data.clear();
                break;
            };
            if n == 0 {
                break;
            }
            if data.len() + n > LIMIT {
                return Err(crate::t("Слишком большой фрагмент видео.").to_owned());
            }
            data.extend_from_slice(&buf[..n]);
        }
        if data.is_empty() || length.is_some_and(|l| l != data.len()) {
            continue;
        }
        if data.len() < 188 || !(data.starts_with(&[0x47]) || data.starts_with(b"ID3")) {
            return Err(crate::t("Вместо видео пришли другие данные.").into());
        }
        return Ok(data);
    }
    Err(why)
}

#[test]
#[ignore = "Для теста сборки записи нужен FFmpeg"]
fn complete_movie_is_remuxed_and_excerpt_is_trimmed() {
    use std::sync::{Arc, Mutex};
    let dir = crate::live::SessionDir::new("cinema-sample").unwrap();
    let video = dir.0.join("video.ts");
    let audio = dir.0.join("sound.ts");
    let (tx, _) = crossbeam_channel::unbounded();
    let eng = Engine::new(
        Arc::new(Mutex::new(store::Store {
            cfg: Default::default(),
            clips: vec![],
        })),
        tx,
    );
    let sample = ff::run(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=480x270:rate=30:duration=6",
        "-f",
        "lavfi",
        "-i",
        "sine=frequency=550:sample_rate=48000:duration=6",
        "-map",
        "0:v",
        "-c:v",
        "libx264",
        "-g",
        "60",
        "-pix_fmt",
        "yuv420p",
        "-f",
        "mpegts",
        &video.to_string_lossy(),
        "-map",
        "1:a",
        "-c:a",
        "aac",
        "-b:a",
        "160k",
        "-f",
        "mpegts",
        &audio.to_string_lossy(),
    ]);
    assert!(
        ff::ok(&sample),
        "{}",
        String::from_utf8_lossy(&sample.stderr)
    );
    for (out, offset, length, frames) in [
        ("full", 0., 6., 180),
        ("cut", 1.3, 3.2, 96),
        ("tail", 5.5, 0.5, 15),
    ] {
        let file = dir.0.join(format!("{out}.mkv"));
        assemble(
            &eng,
            &file,
            Inputs {
                video: &video,
                audio: Some(&audio),
                video_offset: offset,
                audio_offset: offset,
                duration: length,
                trim: offset > 0.,
                label: Some("Тест"),
            },
        )
        .unwrap();
        let path = file.to_string_lossy();
        let (duration, size, sound) = ff::export_probe(&path, &eng.stop);
        assert!(sound && (duration - length).abs() < 0.1);
        assert_eq!(size, (480, 270));
        let result = ff::run(&[
            "-xerror",
            "-i",
            &path,
            "-map",
            "0:v:0",
            "-map",
            "0:a:0",
            "-progress",
            "pipe:1",
            "-f",
            "null",
            "-",
        ]);
        assert!(ff::ok(&result));
        assert!(
            String::from_utf8_lossy(&result.stdout)
                .lines()
                .any(|v| v == format!("frame={frames}"))
        );
        eprintln!("{out}: {duration} s, {frames} frames + audio");
    }
    let file = dir.0.join("cancelled.mkv");
    let inputs = || Inputs {
        video: &video,
        audio: None,
        video_offset: 0.,
        audio_offset: 0.,
        duration: 6.,
        trim: false,
        label: None,
    };
    assert!(assemble(&eng, &file, inputs()).is_err());
    assert!(!file.exists());
    eng.stop.store(true, Ordering::Release);
    assert!(assemble(&eng, &file, inputs()).is_err());
    assert!(!file.exists());
    assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 5);
}

/// Не более четырёх фрагментов в работе. Результат записываем строго
/// по очереди, даже если сеть вернула последний первым.
fn download(
    engine: &Engine,
    frame: &Embed,
    parts: &[hls::Part],
    file: &mut std::fs::File,
    begin: f64,
    end: f64,
) -> R<()> {
    let workers = 4.min(parts.len());
    if workers == 0 {
        return Err(crate::t("Нет данных выбранного отрывка.").into());
    }
    let interrupted = AtomicBool::new(false);
    let status = crate::tf!("{} · Загружаю видео…", frame.provider.label());
    std::thread::scope(|scope| {
        let mut channels = Vec::new();
        for k in 0..workers {
            let (tx, rx) = crossbeam_channel::bounded(0);
            let interrupted = &interrupted;
            scope.spawn(move || {
                for part in parts.iter().skip(k).step_by(workers) {
                    if interrupted.load(Ordering::Acquire) || engine.stopped() {
                        break;
                    }
                    let res = segment(frame, part, &engine.stop);
                    let failed = res.is_err();
                    if tx.send(res).is_err() || failed {
                        break;
                    }
                }
            });
            channels.push(rx);
        }
        let mut report = Instant::now();
        let result = (|| {
            for i in 0..parts.len() {
                check(&engine.stop)?;
                let packet = channels[i % workers]
                    .recv()
                    .map_err(|_| crate::t("Загрузка прервалась."))??;
                file.write_all(&packet).map_err(|e| store::disk_hint(&e))?;
                if report.elapsed().as_millis() > 200 || i + 1 == parts.len() {
                    engine.progress(
                        &status,
                        begin + (end - begin) * (i + 1) as f64 / parts.len() as f64,
                    );
                    report = Instant::now();
                }
            }
            Ok(())
        })();
        interrupted.store(true, Ordering::Release);
        drop(channels);
        result
    })
}
fn cache_path(
    cfg: &store::Config,
    title: &Title,
    n: Number,
    offer: &Offer,
    selection: Selection,
) -> PathBuf {
    let label = offer.voices.get(selection.voice).map_or("", String::as_str);
    let key = format!(
        "v1\0{}\0{}\0{}\0{}\0{}x{}\0{}\0{}\0{:?}",
        title.id,
        n.season,
        n.episode,
        offer.provider.label(),
        offer.width,
        offer.height,
        selection.voice,
        label,
        selection.range
    );
    let hash = Sha256::digest(key.as_bytes());
    store::layout::cinema_path(Path::new(&cfg.out_dir), title.series, &format!("cinema-{hash:x}"))
}

fn duration_tolerance(duration: f64) -> f64 {
    (duration * 0.001).clamp(0.35, 4.)
}

fn check_voice(video: f64, audio: f64, whole: bool) -> R<()> {
    // При копировании целиком лишний хвост звука увеличивает длительность MKV.
    let delta = audio - video;
    if delta.abs() > 4.0_f64.max(video * 0.005)
        || (whole && delta > duration_tolerance(video))
    {
        return Err(crate::tf!("Длительность озвучки отличается от видео на {:.1} с. Выбери другую озвучку.", delta.abs()));
    }
    Ok(())
}

#[test]
fn voice_length_checked_before_downloading() {
    assert!(check_voice(4008.003, 4018.918, true).is_err());
    assert!(check_voice(4008.003, 4008.09, true).is_ok());
    assert!(check_voice(4008., 4006., true).is_ok());
    assert!(check_voice(4008., 4070., false).is_err());
}

pub fn sample(engine:&Engine,offer:&Offer,voice:usize,start:f64)->R<std::sync::Arc<crate::live::SessionDir>>{
    ff::ensure_ffmpeg(&|_|{})?;
    let range = sample_range(start,offer.duration)?;
    let dir = crate::live::SessionDir::new("cinema-sample")?;
    load(engine,&dir.0.join("sample.mkv"),offer,Selection{voice,range:Some(range)},true)?;
    Ok(dir)
}

fn sample_range(start:f64,duration:f64)->R<(f64,f64)>{
    if !duration.is_finite() || duration < 0.5 || !start.is_finite() || start<0. || start>=duration {
        return Err(crate::t("Выбери момент внутри записи.").into());
    }
    let from=start.min(duration-0.5);
    Ok((from,(from+15.).min(duration)))
}

#[test]
fn sample_stays_inside_episode(){
    assert_eq!(sample_range(90.,7200.).unwrap(),(90.,105.));
    assert_eq!(sample_range(0.,6.).unwrap(),(0.,6.));
    assert_eq!(sample_range(94.,100.).unwrap(),(94.,100.));
    assert!(sample_range(f64::NAN,60.).is_err());
    assert!(sample_range(60.,60.).is_err());
}

fn load(engine: &Engine, path: &Path, offer: &Offer, selection: Selection, preview:bool) -> R<()> {
    let stop = &engine.stop;
    check(stop)?;
    let audio = if offer.audio.is_empty() {
        None
    } else {
        let url = offer
            .audio
            .get(selection.voice)
            .ok_or(crate::t("Выбери другую озвучку."))?;
        url.as_ref().map(|url| hls::media(&offer.frame, url, stop)).transpose()?
    };
    let (begin, end) = selection.range.unwrap_or((0., offer.duration));
    if !begin.is_finite()
        || !end.is_finite()
        || begin < 0.
        || end > offer.duration + 0.01
        || end - begin < 0.5
    {
        return Err(crate::t("Проверь начало и конец отрывка.").into());
    }
    let duration = end - begin;
    if let Some(a) = &audio {
        check_voice(offer.duration, a.duration, selection.range.is_none())?;
    }
    let (pictures, video_offset) = offer.video.window(selection.range)?;
    let (sound, audio_offset) = if let Some(a) = &audio {
        a.window(selection.range)?
    } else {
        (&[][..], 0.)
    };
    if preview && [pictures,sound].iter().any(|parts| {
        parts.len()>80 || parts.first().zip(parts.last()).is_some_and(|(a,b)|b.end-a.start>60.)
    }) {
        return Err(crate::t("Слишком длинные сегменты для короткого предпросмотра.").into());
    }
    std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| store::disk_hint(&e))?;
    let temp = |ext| store::PendingFile::create(path, ext).map_err(|e| store::disk_hint(&e));
    let (v, mut file) = temp("ts")?;
    download(
        engine,
        &offer.frame,
        pictures,
        &mut file,
        0.04,
        if audio.is_some() { 0.66 } else { 0.84 },
    )?;
    drop(file);
    let a = if audio.is_some() {
        let (a, mut file) = temp("ts")?;
        download(engine, &offer.frame, sound, &mut file, 0.66, 0.84)?;
        Some(a)
    } else {
        None
    };
    check(stop)?;
    let inputs = Inputs {
        video: v.path(),
        audio: a.as_ref().map(|file| file.path()),
        video_offset,
        audio_offset,
        duration,
        trim: selection.range.is_some(),
        label: offer.voices.get(selection.voice).map(String::as_str),
    };
    assemble(engine, path, inputs)
}

struct Inputs<'a> {
    video: &'a Path,
    audio: Option<&'a Path>,
    video_offset: f64,
    audio_offset: f64,
    duration: f64,
    trim: bool,
    label: Option<&'a str>,
}

fn assemble(engine: &Engine, path: &Path, inputs: Inputs<'_>) -> R<()> {
    let stop = &engine.stop;
    check(stop)?;
    let Inputs {
        video,
        audio,
        video_offset,
        audio_offset,
        duration,
        trim,
        label,
    } = inputs;
    let (out, file) = store::PendingFile::create(path, "mkv").map_err(|e| store::disk_hint(&e))?;
    drop(file);
    let mut args = Vec::<String>::new();
    let mut input = |file: &Path| {
        args.extend([
            "-protocol_whitelist".into(),
            "file".into(),
            "-f".into(),
            "mpegts".into(),
            "-i".into(),
            file.to_string_lossy().into_owned(),
        ]);
    };
    input(video);
    if let Some(a) = audio {
        input(a);
    }
    args.extend(["-abort_on", "empty_output_stream"].map(String::from));
    args.extend(
        [
            "-map",
            "0:v:0",
            "-map",
            if audio.is_some() { "1:a:0" } else { "0:a:0" },
            "-map_metadata",
            "-1",
            "-map_chapters",
            "-1",
        ]
        .map(String::from),
    );
    if trim {
        // Перемотка внутри короткого TS может пропустить единственный ключевой
        // кадр. Декодируем от начала выбранного сегмента, режем по его PTS.
        let audio_offset = if audio.is_some() {
            audio_offset
        } else {
            video_offset
        };
        args.extend(["-vf".to_owned(),format!("setpts=PTS-STARTPTS,trim=start={video_offset:.6}:duration={duration:.6},setpts=PTS-STARTPTS"),
                     "-af".to_owned(),format!("asetpts=PTS-STARTPTS,atrim=start={audio_offset:.6}:duration={duration:.6},asetpts=PTS-STARTPTS")]);
        args.extend(["-t".into(), format!("{duration:.6}")]);
        args.extend(
            [
                "-c:v", "libx264", "-preset", "veryfast", "-crf", "16", "-pix_fmt", "yuv420p",
                "-c:a", "aac", "-b:a", "192k",
            ]
            .map(String::from),
        );
    } else {
        args.extend(["-c", "copy", "-bsf:a", "aac_adtstoasc"].map(String::from));
    }
    if let Some(label) = label {
        args.extend(["-metadata:s:a:0".into(), format!("title={label}")]);
    }
    args.push(out.path().to_string_lossy().into_owned());
    let mut report = |k: f64| engine.progress(crate::t("Собираю видео и звук…"), 0.85 + 0.11 * k);
    report(0.);
    let result = ff::run_monitored(
        &args,
        stop,
        Duration::from_secs(8 * 3600),
        Some((duration, &mut report)),
    );
    check(stop)?;
    if !ff::ok(&result) {
        if String::from_utf8_lossy(&result.stderr)
            .to_lowercase()
            .contains("no space left")
        {
            return Err(crate::t("Не хватает места на диске.").into());
        }
        return Err(crate::t("Не удалось собрать видео и звук.").into());
    }
    let (length, size, sound) = ff::export_probe(&out.path().to_string_lossy(), stop);
    check(stop)?;
    let tolerance = if trim {
        0.3
    } else {
        duration_tolerance(duration)
    };
    if !sound || size.0 == 0 || size.1 == 0 || (length - duration).abs() > tolerance {
        return Err(crate::t("Запись пришла не полностью. Файл не сохранён.").into());
    }
    let decode = ff::run_stoppable(
        &[
            "-v",
            "error",
            "-xerror",
            "-abort_on",
            "empty_output_stream",
            "-i",
            &out.path().to_string_lossy(),
            "-map",
            "0:v:0",
            "-map",
            "0:a:0",
            "-t",
            "0.35",
            "-f",
            "null",
            "-",
        ],
        stop,
        Duration::from_secs(30),
    );
    check(stop)?;
    if !ff::ok(&decode) {
        return Err(crate::t("Проверка видео и звука не прошла. Файл не сохранён.").into());
    }
    out.publish_new(path).map_err(|e| store::disk_hint(&e))
}

fn open(
    engine: &Engine,
    title: &Title,
    n: Number,
    offer: &Offer,
    selection: Selection,
    cfg: &store::Config,
) -> R<store::Clip> {
    let path = cache_path(cfg, title, n, offer, selection);
    if !path.is_file() {
        load(engine, &path, offer, selection,false)?;
    }
    check(&engine.stop)?;
    let mut c = crate::full_recording::retrieve_at(
        engine,
        RecordingSource::FileOrUrl(path.to_string_lossy().into_owned()),
        cfg.clone(),
        0.98,
    )?;
    c.rest.insert(
        "cinema_voice".to_string(),
        offer
            .voices
            .get(selection.voice)
            .cloned()
            .unwrap_or_default()
            .into(),
    );
    c.rest
        .insert("cinema_provider".to_string(), offer.provider.label().into());
    if let Some((a, b)) = selection.range {
        c.rest
            .insert("cinema_range".to_string(), serde_json::json!([a, b]));
    }
    Ok(c)
}

pub fn retrieve(
    engine: &Engine,
    title: &Title,
    n: Number,
    mut offer: Offer,
    mut selection: Selection,
) -> R<store::Clip> {
    let cfg = engine.cfg();
    let stop = &engine.stop;
    check(stop)?;
    ff::ensure_ffmpeg(&|label| engine.progress(label, 0.01))?;
    let name = offer.voices.get(selection.voice).cloned();
    // Временные ссылки не восстанавливаем из файлов проекта.
    if offer.fetched.elapsed() > Duration::from_secs(300) {
        offer = if offer.manual_provider {
            let previous = offer;
            let mut refreshed = resolve(&previous.frame, n, cfg.quality, stop)?;
            refreshed.manual_provider = true;
            refreshed.alternative = previous.alternative;
            refreshed
        } else {
            find(&title.id, &title.kp, n, cfg.quality, stop)?
        };
        if let Some(name) = &name {
            selection.voice = offer
                .voices
                .iter()
                .position(|v| v == name)
                .ok_or(crate::t("Выбранная озвучка больше недоступна. Обнови список."))?;
        }
    }
    let problem = match open(engine, title, n, &offer, selection, &cfg) {
        Ok(clip) => return Ok(clip),
        Err(e) => e,
    };
    check(stop)?;
    if offer.manual_provider {
        return Err(problem);
    }
    let Some(alt) = offer.alternative else {
        return Err(problem);
    };
    if !problem.starts_with("Фрагмент недоступен")
        && !problem.starts_with("Не удалось загрузить часть")
        && !problem.starts_with("Сервер ответил")
        && !problem.starts_with("Нет ответа")
    {
        return Err(problem);
    }
    engine.progress(crate::t("Collaps недоступен. Проверяю Turbo…"), 0.02);
    let alt = resolve(&alt, n, cfg.quality, stop)
        .map_err(|e| format!("Collaps — {problem} Turbo — {e}"))?;
    if let Some(label) = name {
        selection.voice = alt
            .voices
            .iter()
            .position(|v| *v == label)
            .ok_or(crate::t("На Turbo нет выбранной озвучки. Выбери другую запись."))?;
    }
    open(engine, title, n, &alt, selection, &cfg)
}
