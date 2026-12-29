//! Кадр для выбора чата. Один запрос yt-dlp даёт и длительность, и адрес.
use super::{AtomicBool, Duration, Ordering, R, ff, ytdlp};
use crate::store;

pub(crate) fn yt_frame(url: &str, stop: &AtomicBool) -> R<egui::ColorImage> {
    let output = ytdlp(
        &[
            "-f".into(),
            "bv*[height<=720]/b[height<=720]/b".into(),
            "--print".into(),
            "duration".into(),
            "-g".into(),
            "--".into(),
            url.into(),
        ],
        Some(stop),
        |_| {},
    )?;
    let (src, at) = location(&output)?;
    capture(src, at, stop)
}

fn location(output: &str) -> R<(&str, u64)> {
    let mut lines = output.lines().map(str::trim).filter(|line| !line.is_empty());
    let first = lines.next().unwrap_or_default();
    let (src, at) = if first.starts_with("http") {
        (first, 0)
    } else {
        let duration = first
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or_default();
        (lines.next().unwrap_or_default(), (duration as u64 / 3).min(1800))
    };
    if !src.starts_with("https://") && !src.starts_with("http://") {
        return Err(crate::t("YouTube не отдал видео").into());
    }
    Ok((src, at))
}

fn capture(src: &str, at: u64, stop: &AtomicBool) -> R<egui::ColorImage> {
    if stop.load(Ordering::Relaxed) {
        return Err(crate::t("Загрузка отменена").into());
    }
    let dir = store::tmp_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let (file, handle) =
        store::PendingFile::create(&dir.join("chat.jpg"), "jpg").map_err(|e| e.to_string())?;
    drop(handle);
    let at = at.to_string();
    let mut args = vec!["-ss", at.as_str()];
    if src.starts_with("https://") || src.starts_with("http://") {
        args.extend(["-user_agent", ff::UA]);
    }
    let target = file.path().to_str().ok_or(crate::t("Недоступен путь к временному файлу"))?;
    args.extend([
        "-i",
        src,
        "-map",
        "0:V:0",
        "-frames:v",
        "1",
        "-abort_on",
        "empty_output",
        "-q:v",
        "3",
        "-f",
        "mjpeg",
        target,
    ]);
    let result = ff::run_stoppable(&args, stop, Duration::from_secs(40));
    if !ff::ok(&result) || stop.load(Ordering::Relaxed) {
        return Err(crate::t("не удалось прочитать видео").into());
    }
    let img = image::open(file.path()).map_err(|e| e.to_string())?.to_rgb8();
    Ok(egui::ColorImage::from_rgb(
        [img.width() as usize, img.height() as usize],
        img.as_raw(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_a_frame_inside_short_clips_and_handles_unknown_lengths() {
        for (prefix, at) in [
            ("", 0),
            ("NA\n", 0),
            ("0.45\n", 0),
            ("4.5\n", 1),
            ("99999\n", 1800),
        ] {
            let text = format!("{prefix}https://example.test/clip\n");
            assert_eq!(location(&text).unwrap(), ("https://example.test/clip", at));
        }
        assert!(location("90\n").is_err());
    }

    #[test]
    #[ignore = "Requires ffmpeg and an isolated TEMP"]
    fn decoding_after_the_end_cannot_reuse_the_previous_image() {
        let dir = store::tmp_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let (video, handle) = store::PendingFile::create(&dir.join("in.mp4"), "mp4").unwrap();
        drop(handle);
        let path = video.path().to_str().unwrap();
        let stop = AtomicBool::new(false);
        let created = ff::run_stoppable(
            &[
                "-f",
                "lavfi",
                "-i",
                "color=c=red:size=80x48:d=0.4",
                "-c:v",
                "libx264",
                path,
            ],
            &stop,
            Duration::from_secs(10),
        );
        assert!(ff::ok(&created));
        let image = capture(path, 0, &stop).unwrap();
        assert_eq!(image.size, [80, 48]);
        assert!(image.pixels[0].r() > 225);
        assert!(capture(path, 4, &stop).is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    }
}
