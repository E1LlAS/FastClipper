//! Поиск моментов и отдельный запуск обработки записи с отчётом.
use crate::{engine, extra, ff, open_profile_writer, score, store};

// --movietest ссылка_или_файл файл_отчёта: только поиск моментов в фильме, без нарезки
pub(super) fn analyze(input: &str, report: &str) {
    #[cfg(fc_creator)]
    if !std::path::Path::new(input).is_file()
        && (!input.starts_with("http") || extra::web_import::extractor(input).is_err())
    {
        let _ = std::fs::write(report, extra::web_import::unsupported());
        return;
    }
    let stop = std::sync::atomic::AtomicBool::new(false);
    let t0 = std::time::Instant::now();
    let mut lines = vec![];
    // A previous run may have downloaded a completely different movie.
    // Keep this directory alive only while measuring this recording.
    let workspace;
    let src = if input.starts_with("http") {
        workspace = match crate::live::SessionDir::new("movie-test") {
            Ok(dir) => dir,
            Err(error) => {
                let _ = std::fs::write(report, error);
                return;
            }
        };
        match extra::movie_low(input, &workspace.0, &stop, |_| {}) {
            Ok(p) => {
                lines.push(format!("скачано за {:.0} с", t0.elapsed().as_secs_f64()));
                p.to_string_lossy().into_owned()
            }
            Err(error) => {
                let _ = std::fs::write(report, format!("скачивание: {error}"));
                return;
            }
        }
    } else {
        input.to_owned()
    };
    let (dur, size, audio) = ff::probe(&src);
    lines.push(format!("длина {dur:.0} с, кадр {size:?}, звук {audio}"));
    let t1 = std::time::Instant::now();
    let lv = ff::levels(&src, None, None, Some(&stop), |_| {});
    lines.push(format!(
        "звук за {:.0} с, секунд {}",
        t1.elapsed().as_secs_f64(),
        lv.len()
    ));
    let t2 = std::time::Instant::now();
    let cuts = ff::scene_cuts(&src, dur as usize, Some(&stop), |_| {});
    lines.push(format!(
        "склейки за {:.0} с, всего {}",
        t2.elapsed().as_secs_f64(),
        cuts.iter().sum::<u32>()
    ));
    for sens in [3u32, 5] {
        let selection = score::SelectionPolicy::new(sens, 35, 15, (10, 10, true));
        let m = score::find_movie_moments(dur as usize, &cuts, &lv, selection);
        lines.push(format!("чувствительность {sens}: моментов {}", m.len()));
        for (sc, t, why) in m {
            lines.push(format!(
                "  {:02}:{:02}:{:02} оценка {sc} | {why}",
                t / 3600,
                t % 3600 / 60,
                t % 60
            ));
        }
    }
    let _ = std::fs::write(report, lines.join("\n"));
}

// --movierun / --ytrun источник отчёт; --slicerun источник отчёт секунд_в_части.
pub(super) fn cut(command: &str, input: &str, report: &str, length: Option<&str>) {
    let Some(_profile) = open_profile_writer() else {
        return;
    };
    let seconds = if command == "--slicerun" {
        let Some(seconds) = length.and_then(|s| s.parse::<u32>().ok()).filter(|&n| n > 0) else {
            let _ = std::fs::write(report, "Нужна длительность части в секундах.");
            return;
        };
        Some(seconds)
    } else {
        None
    };
    let store = std::sync::Arc::new(std::sync::Mutex::new(store::Store::load()));
    let (tx, rx) = crossbeam_channel::unbounded();
    let eng = engine::Engine::new(store.clone(), tx);
    let source = if command == "--ytrun" {
        engine::RecordingSource::YouTube(input.to_owned())
    } else {
        engine::RecordingSource::FileOrUrl(input.to_owned())
    };
    let cfg = eng.cfg();
    store::set_neural(cfg.neural_enabled, cfg.neural_cpu);
    ff::GPU_ON.store(cfg.gpu_encode, std::sync::atomic::Ordering::Relaxed);
    eng.cut_recording(source, cfg, seconds);
    let mut lines = vec![];
    let mut seen_busy = false;
    while let Ok(ev) = rx.recv_timeout(std::time::Duration::from_secs(900)) {
        match ev {
            engine::Event::Log(t) => lines.push(t),
            engine::Event::Progress(stage) if seconds.is_some() => lines.push(format!("{:.4} {}", stage.overall, stage.line())),
            engine::Event::Busy(b) => {
                if b {
                    seen_busy = true;
                } else if seen_busy {
                    break;
                }
            }
            _ => {}
        }
    }
    for c in store
        .lock()
        .unwrap()
        .clips
        .iter()
        .filter(|c| matches!(c.source.as_str(), "Фильм" | "YouTube" | "Нарезка"))
    {
        lines.push(format!("клип: {} | {} | {:?}", c.title, c.score, c.files));
    }
    let _ = std::fs::write(report, lines.join("\n"));
}
