//! Проверки источников и загрузок. Локальные команды не запускают их автоматически.
use crate::{extra, ff, kick, paint, subs, twitch};

/// Проверка сборки без окна: ffmpeg, шрифты, Twitch, при желании распознавание речи на файле.
pub(super) fn selftest(out: &str, speech: Option<&str>) {
    let mut lines = vec![];
    lines.push(format!("ffmpeg: {:?}", ff::ffmpeg()));
    lines.push(format!("шрифты: {:?}", paint::available()));
    lines.push(format!(
        "twitch: {:?}",
        twitch::user_info("buster").map(|u| u.map(|x| x.login))
    ));
    lines.push(format!(
        "клипы зрителей: {:?}",
        twitch::top_clips("buster", "LAST_WEEK", 2).map(|v| v.len())
    ));
    #[cfg(not(fc_creator))]
    lines.push(format!(
        "youtube: {:?}",
        extra::ensure_ytdlp(&|_| {})
            .and_then(|_| extra::yt_search("buster нарезка", 2))
            .map(|v| v.iter().map(|x| x.title.clone()).collect::<Vec<_>>())
    ));
    if let Some(p) = speech {
        let stop = std::sync::atomic::AtomicBool::new(false);
        let d = ff::media_duration(p);
        let r = subs::transcribe(p, 0.0, d, subs::tiny::NAME, "Русский", &stop, &|_| {});
        lines.push(format!(
            "речь: {:?}",
            r.map(|w| w.iter().map(|x| x.text.clone()).collect::<Vec<_>>().join(" "))
        ));
    }
    let _ = std::fs::write(out, lines.join("\n"));
}

// --grabclips папка ник...: самый просматриваемый клип недели у каждого стримера, 720p (для проверок)
pub(super) fn grab_clips(dir: &str, channels: &[String]) {
    let dir = std::path::PathBuf::from(dir);
    let _ = std::fs::create_dir_all(&dir);
    let mut out = vec![];
    for l in channels {
        let r = twitch::top_clips(l, "LAST_WEEK", 1)
            .and_then(|v| v.into_iter().next().ok_or("нет клипов".into()))
            .and_then(|c| {
                let p = dir.join(format!("{l}.mp4"));
                twitch::clip_download_url_q(&c.slug, 720)
                    .and_then(|u| twitch::download(&u, &p, None, |_| {}))
                    .map(|_| c.title)
            });
        out.push(format!("{l}: {r:?}"));
    }
    let _ = std::fs::write(dir.join("grab.txt"), out.join("\n"));
}

// --kicktest ник папка: проверка Kick на живом канале – канал, клипы, скачивание клипа, плейлист эфира, чат
pub(super) fn test_kick(name: &str, dir: &str) {
    let dir = std::path::PathBuf::from(dir);
    let _ = std::fs::create_dir_all(&dir);
    let mut lines = vec![];
    let login = twitch::parse_login(&format!("kick.com/{}", name)).unwrap_or_default();
    lines.push(format!("логин: {login}"));
    let info = twitch::user_info(&login);
    lines.push(format!("канал: {info:?}"));
    let clips = twitch::top_clips(&login, "LAST_WEEK", 3);
    lines.push(format!(
        "клипы недели: {:?}",
        clips.as_ref().map(|v| v
            .iter()
            .map(|c| (c.slug.clone(), c.views, c.duration))
            .collect::<Vec<_>>())
    ));
    if let Ok(Some(c)) = clips.map(|v| v.into_iter().next()) {
        lines.push(format!("слаг из ссылки: {:?}", twitch::parse_clip_slug(&c.url)));
        lines.push(format!(
            "клип по слагу: {:?}",
            twitch::clip_info(&c.slug).map(|x| x.map(|(c, l)| (l, c.title)))
        ));
        let out = dir.join("clip.mp4");
        let t0 = std::time::Instant::now();
        let r = twitch::clip_download_url(&c.slug).and_then(|u| twitch::download(&u, &out, None, |_| {}));
        lines.push(format!(
            "скачивание клипа: {r:?}, {} байт за {:.1} с",
            std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0),
            t0.elapsed().as_secs_f32()
        ));
    }
    if info.as_ref().is_ok_and(|i| i.as_ref().is_some_and(|i| i.live)) {
        lines.push(format!(
            "эфир: {:?}",
            twitch::live_urls(&login, 1080)
                .map(|(v, a)| (v.map(|u| u.chars().take(60).collect::<String>()), a.is_some()))
        ));
        let got = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let g2 = got.clone();
        twitch::live_chat(login.clone(), stop.clone(), move |t| {
            g2.lock().unwrap().push(t.to_string())
        });
        std::thread::sleep(std::time::Duration::from_secs(20));
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let g = got.lock().unwrap();
        lines.push(format!(
            "чат за 20 с: {} сообщений, примеры: {:?}",
            g.len(),
            g.iter().take(5).collect::<Vec<_>>()
        ));
        if let Ok(Some(i)) = &info {
            lines.push(format!("смайлики 7TV: {}", twitch::seventv_emotes(&i.id).len()));
        }
    } else {
        lines.push("эфир: канал не в эфире, плейлист и чат не проверены".into());
    }
    lines.push(format!(
        "через curl: {}",
        kick::VIA_CURL.load(std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::write(dir.join("report.txt"), lines.join("\n"));
}

// --dltest ссылка файл_отчёта: скорость скачивания
pub(super) fn test_download(url: &str, report: &str, has_proxy: bool) {
    let t0 = std::time::Instant::now();
    let session = match crate::live::SessionDir::new("download-test") {
        Ok(session) => session,
        Err(error) => {
            let _ = std::fs::write(report, error);
            return;
        }
    };
    let out = session.0.join("download.bin");
    let r = twitch::download(url, &out, None, |_| {});
    let n = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
    let _ = std::fs::write(
        report,
        format!(
            "скачано={} {} байт за {:.1} с, прокси={}",
            r.is_ok(),
            n,
            t0.elapsed().as_secs_f64(),
            has_proxy
        ),
    );
}

// --stocktest тема папка файл_отчёта: скачать один сток и замерить время
pub(super) fn test_stock(query: &str, dir: &str, report: &str) {
    let stop = std::sync::atomic::AtomicBool::new(false);
    let t0 = std::time::Instant::now();
    let r = extra::stock_download(query, std::path::Path::new(dir), &stop, |_| {});
    let _ = std::fs::write(report, format!("{:?} за {:.0} с", r, t0.elapsed().as_secs_f64()));
}
