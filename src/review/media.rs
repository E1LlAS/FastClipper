//! Decode the saved media only. Never fetch the URL or use the underlying
//! unedited stream to judge a published cut.
use crate::{
    ff,
    store::{self, Clip, OwnedMedia},
    subs,
};
use std::{
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

pub(super) struct Sample {
    pub jpeg: Vec<u8>,
    pub spoken: String,
    pub count: u8,
    pub seconds: f64,
}

pub(super) fn paths(c: &Clip) -> Vec<&str> {
    let mut out = Vec::new();
    if !c.edited() && !c.src.is_empty() {
        out.push(c.src.as_str());
    }
    for path in &c.files {
        if !path.is_empty() && !out.contains(&path.as_str()) {
            out.push(path);
        }
    }
    out
}

fn input(s: &str) -> bool {
    let p = Path::new(s);
    !s.starts_with(r"\\")
        && !s.starts_with("//")
        && p.is_absolute()
        && p.extension().and_then(|v| v.to_str()).is_some_and(|v| {
            [
                "mp4", "mkv", "mov", "avi", "webm", "flv", "m4v", "ts", "m2ts", "mpeg", "mpg",
            ]
            .iter()
            .any(|e| v.eq_ignore_ascii_case(e))
        })
}

fn times(c: &Clip, dur: f64) -> Vec<f64> {
    let mut at = (0..9)
        .map(|i| dur * (i as f64 + 0.5) / 9.)
        .collect::<Vec<_>>();
    // Include both edges. A known chat/audio trigger is only a temporal hint;
    // the model receives no statistics or score from the first pass.
    at[0] = at[0].min(0.35);
    at[8] = at[8].max(dur - 0.45);
    if !c.edited()
        && dur >= 6.
        && let (Some(t), Some(start)) = (
            c.rest.get("moment_offset").and_then(|v| v.as_f64()),
            c.rest.get("source_offset").and_then(|v| v.as_f64()),
        )
        && (0.0..dur).contains(&(t - start))
    {
        let t = t - start;
        for extra in [t - 1.0, t, t + 0.7] {
            at.push(extra.clamp(0.08, dur - 0.12));
        }
        at.sort_by(f64::total_cmp);
        for i in 1..at.len() {
            at[i] = at[i].max(at[i - 1] + 0.08);
        }
        for i in (0..at.len()).rev() {
            at[i] = at[i].min(dur - 0.08 * (at.len() - i) as f64);
        }
    }
    at
}

fn sheet(path: &str, at: &[f64], vertical: bool, stop: &AtomicBool) -> Result<Vec<u8>, String> {
    let dir = crate::live::SessionDir::new("clip-review")?;
    let out = dir.0.join("timeline.jpg");
    let (w, h) = if vertical { (162, 288) } else { (288, 162) };
    let expr = at
        .iter()
        .enumerate()
        .fold("0".to_string(), |mut s, (i, t)| {
            s += &format!("+eq(selected_n,{i})*gte(t,{t:.4})");
            s
        });
    let count = at.len();
    let vf = format!(
        "setpts=PTS-STARTPTS,select='{expr}',scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,setsar=1,tile=3x{}:nb_frames={count}:padding=2",
        count / 3
    );
    let r = ff::run_video_analysis(
        &[
            "-loglevel",
            "error",
            "-nostdin",
            "-protocol_whitelist",
            "file",
            "-threads",
            "2",
            "-i",
            path,
            "-map",
            "0:V:0",
            "-an",
            "-sn",
            "-dn",
            "-filter_threads",
            "1",
            "-vf",
            &vf,
            "-frames:v",
            "1",
            "-c:v",
            "mjpeg",
            "-q:v",
            "3",
            "-update",
            "1",
            &out.to_string_lossy(),
        ],
        stop,
        Duration::from_secs(60),
    );
    let err = crate::t("Не удалось прочитать кадры клипа.");
    if !ff::ok(&r)
        || !out
            .metadata()
            .is_ok_and(|v| (100..=2_000_000).contains(&v.len()))
    {
        return Err(err.into());
    }
    std::fs::read(out).map_err(|_| err.to_string())
}

fn speech(path: &str, seconds: f64, stop: &AtomicBool) -> String {
    if stop.load(Ordering::Acquire) || !store::neural() {
        return String::new();
    }
    let Some(quality) = subs::available_model()
    else {
        return String::new();
    };
    let Ok(words) = subs::transcribe(path, 0., seconds, quality, "auto", stop, &|_| {}) else {
        return String::new();
    };
    spoken_text(words.iter().map(|w| w.text.as_str()))
}

pub(crate) fn spoken_text<'a>(words: impl IntoIterator<Item=&'a str>) -> String {
    let text = words
        .into_iter()
        .collect::<Vec<_>>()
        .join(" ");
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    // Long monologues must retain their ending. Never persist raw speech.
    let len = text.chars().count();
    if len <= 1900 {
        text
    } else {
        format!(
            "{} […] {}",
            text.chars().take(900).collect::<String>(),
            text.chars().skip(len - 960).collect::<String>()
        )
    }
}

pub(super) fn take(c: &Clip, stop: &AtomicBool) -> Result<(Sample, OwnedMedia), String> {
    take_with_transcript(c, None, stop)
}

pub(super) fn take_with_transcript(
    c: &Clip,
    transcript: Option<String>,
    stop: &AtomicBool,
) -> Result<(Sample, OwnedMedia), String> {
    let file = paths(c)
        .into_iter()
        .filter(|s| input(s))
        .find_map(|s| OwnedMedia::inspect(Path::new(s)).ok())
        .ok_or(crate::t("Локальный файл клипа недоступен."))?;
    let (seconds, (w, h), audio) = ff::probe(&file.path);
    if !(0.3..=super::MAX_SECONDS + 0.5).contains(&seconds) {
        return Err(crate::t("Для оценки нужен клип длиной до трёх минут.").into());
    }
    if stop.load(Ordering::Acquire) {
        return Err(crate::t("Остановлено.").into());
    }
    let at = times(c, seconds);
    let jpeg = sheet(&file.path, &at, h > w, stop)?;
    let spoken = if audio {
        transcript.unwrap_or_else(|| speech(&file.path, seconds, stop))
    } else {
        String::new()
    };
    Ok((
        Sample {
            jpeg,
            spoken,
            count: at.len() as u8,
            seconds,
        },
        file,
    ))
}

#[test]
fn keeps_context_and_samples_around_trigger_in_chronological_order() {
    let mut c = Clip::default();
    for t in [10., 13., 20., 39.97] {
        c.rest.insert("moment_offset".into(), t.into());
        c.rest.insert("source_offset".into(), 10.into());
        let a = times(&c, 30.);
        assert_eq!(a.len(), 12);
        assert!(a[0] >= 0. && a[0] < 0.5 && a[11] > 29.4 && a[11] < 30.);
        assert!(a.windows(2).all(|p| p[1] > p[0]));
        assert!(a.iter().any(|&v| (t - 10. - v).abs() < 0.3));
    }
    c.source = "Редактор".into();
    assert_eq!(times(&c, 30.).len(), 9);
    assert!(!input("https://server/video.mp4"));
    assert!(!input(r"\\server\video.mp4"));
}
