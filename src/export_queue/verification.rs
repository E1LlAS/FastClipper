//! Validate a finished export or a resumable fragment before publication.
use crate::{
    export_progress::{Progress, Stage},
    ff,
};
use std::path::Path;
// Container timestamps may include AAC priming and the final rounded video
// frame. Neither grows with the length of the project.
const TIMESTAMP_TOLERANCE: f64 = 0.1;

pub(crate) fn duration_matches(planned: f64, actual: f64) -> bool {
    planned.is_finite()
        && planned > 0.
        && actual.is_finite()
        && actual > 0.
        && (planned - actual).abs() <= TIMESTAMP_TOLERANCE
}

fn frames_match(planned: u64, decoded: u64, exact: bool) -> bool {
    // The single-pass clock can round the input and output frame boundaries
    // independently. Reassembled slices always have an exact frame plan.
    planned > 0 && decoded > 0 && decoded.abs_diff(planned) <= if exact { 0 } else { 2 }
}

pub(crate) fn verify_final(
    path: &Path,
    seconds: f64,
    exact: bool,
    audio_end: Option<f64>,
    progress: &Progress,
) -> Result<(), String> {
    progress.begin(Stage::Verify);
    progress.check()?;
    let actual = ff::export_duration(&path.to_string_lossy(), &progress.stop);
    progress.check()?;
    if !duration_matches(seconds, actual?) {
        return Err(crate::t("Длительность видео не совпала с монтажом. Проверь исходник и свободное место.").into());
    }
    verify(path, seconds, exact, audio_end, progress)
}

/// Keep the full decode and the two late-starting checks on independent
/// null muxers. With one muxer FFmpeg holds a reference to every full-size
/// frame until trim/atrim produces a first packet, even for the null format.
/// The first stream remains the frame counter reported by -progress.
fn verification_args<'a>(
    path: &'a str,
    video_tail: &'a str,
    audio_tail: Option<&'a str>,
) -> Vec<&'a str> {
    let mut args = vec![
        "-xerror",
        "-abort_on",
        "empty_output_stream",
        "-err_detect",
        "explode",
        "-threads",
        "2",
        "-i",
        path,
    ];
    let video_sink = ["-fps_mode", "passthrough", "-f", "null", "-"];
    args.extend(["-map", "0:v:0", "-map", "0:a?"]);
    args.extend(video_sink);
    args.extend(["-map", "0:v:0", "-filter:v:0", video_tail]);
    args.extend(video_sink);
    if let Some(tail) = audio_tail {
        args.extend(["-map", "0:a:0", "-filter:a:0", tail, "-f", "null", "-"]);
    }
    args
}

/// Verify all frames and the required tails in one pass. Each trimmed
/// stream must contain data, including audio that ends before the video.
pub(super) fn verify(
    path: &Path,
    seconds: f64,
    exact: bool,
    audio_end: Option<f64>,
    progress: &Progress,
) -> Result<(), String> {
    progress.check()?;
    let target = (seconds * 30.).round() as u64;
    if !seconds.is_finite()
        || target == 0
        || audio_end.is_some_and(|t| !t.is_finite() || t <= 0. || t > seconds)
    {
        return Err(crate::t("Не удалось определить длительность дорожек. Проверь монтаж.").into());
    }
    let complete = ff::complete_container(path, &progress.stop);
    progress.check()?;
    if !complete {
        return Err(crate::t("Файл видео неполный или не читается. Проверь свободное место и доступ к папке.").into());
    }
    let path = path.to_string_lossy();
    let video = format!("trim=start={:.6}", seconds - 0.25_f64.min(seconds * 0.5));
    let audio = audio_end.map(|end| format!("atrim=start={:.6}", (end - TIMESTAMP_TOLERANCE).max(0.)));
    let args = verification_args(&path, &video, audio.as_deref());
    let result = progress.ffmpeg(Stage::Verify, seconds, &args);
    progress.check()?;
    let frames = progress.snapshot().frame_count;
    if !ff::ok(&result) || frames == 0 {
        if let Some(reason) = ff::inspection_failure(&result) {
            return Err(reason.into());
        }
        let err = String::from_utf8_lossy(&result.stderr).to_ascii_lowercase();
        if audio_end.is_some()
            && (err.contains("0:a")
                || err
                    .lines()
                    .any(|line| line.contains("aost#") && line.contains("empty output stream")))
        {
            return Err(
                crate::t("Нет звука или дорожка закончилась раньше времени. Проверь источник звука и монтаж.").into(),
            );
        }
        return Err(crate::t("Полная проверка декодирования не пройдена. Видео не опубликовано.").into());
    }
    if !frames_match(target, frames, exact) {
        let next = if exact {
            crate::t("Выбери «С начала», чтобы собрать клип за один проход.")
        } else {
            crate::t("Проверь исходник и границы монтажа.")
        };
        return Err(crate::tf!(
            "Число кадров не совпало с планом ({frames} вместо {target}). {next}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tail_probes_never_hold_the_full_video_in_a_shared_muxer() {
        for audio in [None, Some("atrim=start=119.9")] {
            let args = verification_args("clip.mp4", "trim=start=119.75", audio);
            let outputs: Vec<_> = args.split_inclusive(|a| *a == "-").collect();
            assert_eq!(outputs.len(), if audio.is_some() { 3 } else { 2 });
            assert!(outputs.iter().all(|args| args.ends_with(&["-f", "null", "-"])));
            assert!(outputs[0].windows(2).any(|p| p == ["-map", "0:v:0"]));
            assert!(outputs[0].contains(&"0:a?"));
            assert!(!outputs[0].iter().any(|arg| arg.starts_with("-filter:")));
            assert!(outputs[1].starts_with(&["-map", "0:v:0", "-filter:v:0", "trim=start=119.75"]));
            if let Some(tail) = audio {
                assert!(outputs[2].starts_with(&["-map", "0:a:0", "-filter:a:0", tail]));
            }
        }
    }

    #[test]
    fn verification_tolerance_does_not_scale_with_duration() {
        assert!(duration_matches(120., 120.023));
        assert!(duration_matches(14_400., 14_399.967));
        for (planned, actual) in [
            (120., 119.6),
            (14_400., 14_340.),
            (60., 60.4),
            (1., 0.),
            (1., f64::NAN),
        ] {
            assert!(!duration_matches(planned, actual));
        }
        assert!(frames_match(3600, 3599, false));
        assert!(!frames_match(3600, 3599, true));
        assert!(!frames_match(3600, 3588, false));
        assert!(!frames_match(432_000, 430_200, false));
        assert!(!frames_match(2, 0, false));
    }
}
