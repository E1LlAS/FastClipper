//! Проверка автоматических рамок, заголовков и субтитров.
use crate::{camfind, edit, engine, ff, open_profile_writer, store, subs};

// --camrender папка файл...: как клип выйдет после автоматических рамок (по секунде из середины)
pub(super) fn render_frames(dir: &str, files: &[String]) {
    let dir = std::path::PathBuf::from(dir);
    let _ = std::fs::create_dir_all(&dir);
    for f in files {
        let mut e = edit::Edit::open(f);
        let l = camfind::analyze(f, e.dur);
        e.apply_layout(&l);
        e.a = (e.dur * 0.5).max(0.0);
        e.b = (e.a + 1.0).min(e.dur);
        let name = std::path::Path::new(f)
            .file_stem()
            .map(|x| x.to_string_lossy().to_string())
            .unwrap_or_default();
        let out = dir.join(format!(".fc_cam_{:016x}.mp4", rand::random::<u64>()));
        let r = e.export_new(&out, &|_| {});
        if r.is_ok() {
            let _ = ff::run(&[
                "-y",
                "-v",
                "error",
                "-i",
                &out.to_string_lossy(),
                "-frames:v",
                "1",
                "-vf",
                "scale=360:640",
                &dir.join(format!("{name}.jpg")).to_string_lossy(),
            ]);
            let _ = std::fs::remove_file(&out);
        }
        println!("{name}: {:?} {} {:?}", l, e.mode, r.map(|_| ()));
    }
}

// --camtest отчёт.json файл...: где вебка на каждом клипе
pub(super) fn find_camera(report: &str, files: &[String]) {
    let mut out = vec![];
    for f in files {
        let t0 = std::time::Instant::now();
        let d = ff::probe(f).0;
        let r = camfind::analyze(f, d);
        out.push(format!(
            "{{\"file\": {:?}, \"sec\": {:.1}, \"res\": {:?}}}",
            f,
            t0.elapsed().as_secs_f32(),
            format!("{r:?}")
        ));
    }
    let _ = std::fs::write(report, format!("[{}]", out.join(",\n")));
}

// --titleflow отчёт.txt файл: клип добавляется как обычно, в отчёт пишется, когда и на что менялось название
pub(super) fn trace_title(report: &str, video: &str) {
    let Some(_profile) = open_profile_writer() else {
        return;
    };
    let store: store::Shared = std::sync::Arc::new(std::sync::Mutex::new(store::Store::load()));
    let (tx, _rx) = crossbeam_channel::unbounded();
    let eng = engine::Engine::new(store.clone(), tx);
    let d = ff::probe(video).0;
    let c = store::Clip {
        files: vec![video.to_owned()],
        login: "test".into(),
        source: "Эфир".into(),
        title: "Название стрима".into(),
        desc: "Название стрима\n#test".into(),
        duration: d,
        ..Default::default()
    };
    let t0 = std::time::Instant::now();
    let id = match eng.add_clip(c) {
        Ok(clip) => clip.id,
        Err(error) => {
            let _ = std::fs::write(report, error);
            return;
        }
    };
    let mut out = vec![format!("0.0 с: {}", "Название стрима")];
    let mut last = "Название стрима".to_string();
    while t0.elapsed().as_secs() < 400 {
        std::thread::sleep(std::time::Duration::from_millis(200));
        let t = store
            .lock()
            .unwrap()
            .clips
            .iter()
            .find(|k| k.id == id)
            .map(|k| k.title.clone())
            .unwrap_or_default();
        if t != last {
            out.push(format!("{:.1} с: {t}", t0.elapsed().as_secs_f32()));
            last = t;
            if out.len() >= 3 {
                break;
            }
        }
    }
    let desc = store
        .lock()
        .unwrap()
        .clips
        .iter()
        .find(|k| k.id == id)
        .map(|k| k.desc.clone())
        .unwrap_or_default();
    out.push(format!("описание: {desc:?}"));
    store.lock().unwrap().clips.retain(|k| k.id != id);
    store.lock().unwrap().save();
    let _ = std::fs::write(report, out.join("\n"));
}

// --titletest отчёт.txt файл...: название клипа по речи для каждого файла
pub(super) fn test_titles(report: &str, files: &[String]) {
    let never = std::sync::atomic::AtomicBool::new(false);
    let mut out = vec![];
    for f in files {
        let d = ff::probe(f).0;
        let q = std::env::var("FC_TITLE_Q").unwrap_or("Точнее".into());
        let r = subs::transcribe(f, 0.0, d, &q, "auto", &never, &|_| {});
        let line = match r {
            Ok(w) => format!(
                "{f}\n  речь: {}\n  название: {:?}",
                w.iter().map(|x| x.text.as_str()).collect::<Vec<_>>().join(" "),
                subs::title_from(&w)
            ),
            Err(e) => format!("{f}\n  ошибка: {e}"),
        };
        out.push(line);
    }
    let _ = std::fs::write(report, out.join("\n"));
}

// --subtest ролик качество файл: только распознавание речи, слова и фразы со временем пишутся в файл
pub(super) fn transcribe(video: &str, quality: &str, report: &str) {
    let stop = std::sync::atomic::AtomicBool::new(false);
    let d = ff::media_duration(video);
    let t0 = std::time::Instant::now();
    let mut lines = vec![];
    match subs::transcribe(video, 0.0, d, quality, "Русский", &stop, &|_| {}) {
        Ok(w) => {
            lines.push(format!(
                "заняло {:.1} с, слов {}",
                t0.elapsed().as_secs_f64(),
                w.len()
            ));
            lines.push(
                w.iter()
                    .map(|x| format!("{:.2}-{:.2}|{}", x.t0, x.t1, x.text))
                    .collect::<Vec<_>>()
                    .join("  "),
            );
            lines.push(
                subs::chunk(&w, 3)
                    .iter()
                    .map(|x| format!("{:.2}-{:.2}|{}", x.t0, x.t1, x.text))
                    .collect::<Vec<_>>()
                    .join("\n"),
            );
        }
        Err(e) => lines.push(format!("ошибка: {e}")),
    }
    let _ = std::fs::write(report, lines.join("\n"));
}

// --ffmpegtest файл_отчёта: поставить ffmpeg, если его нет
pub(super) fn test_ffmpeg(report: &str) {
    let t0 = std::time::Instant::now();
    let r = ff::ensure_ffmpeg(&|t| eprintln!("{t}"));
    let _ = std::fs::write(report, format!("{:?} за {:.0} с", r, t0.elapsed().as_secs_f64()));
}
