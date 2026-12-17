use super::{Edit, Range};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// Conservative cleanup for source dialogue, before bleeping, music and speed changes.
pub(crate) const ENHANCE: &str =
    "afftdn=nr=8:nf=-44,dynaudnorm=f=250:g=7:m=2,alimiter=limit=0.891:level=0:latency=1";

pub(crate) fn silence_candidates(path: &str, from: f64, duration: f64, track: usize, stop: &AtomicBool) -> Result<Vec<(f64, f64)>, String> {
    if !from.is_finite() || from < 0. || !duration.is_finite() || !(0.8..=3600.).contains(&duration) {
        return Err("Для поиска пауз выбери отрезок от 0,8 секунды до часа.".into());
    }
    let out = crate::ff::run_for_audio_analysis(
        &["-loglevel", "info", "-nostats", "-ss", &format!("{from:.6}"), "-i", path, "-t", &format!("{duration:.6}"),
          "-map", &format!("0:a:{track}"), "-vn", "-af", "silencedetect=n=-42dB:d=0.8", "-f", "null", "-"],
        stop, Duration::from_secs(90),
    );
    if !crate::ff::ok(&out) {
        return Err("Не удалось проверить звуковую дорожку. Проверь исходный файл и FFmpeg.".into());
    }
    Ok(parse_silence(&String::from_utf8_lossy(&out.stderr), duration))
}

fn parse_silence(log: &str, duration: f64) -> Vec<(f64, f64)> {
    let mut cuts = Vec::new();
    let mut start = None;
    for line in log.lines().filter(|l| l.contains("[silencedetect @")) {
        let read = |key| line.split_once(key).and_then(|(_, tail)| tail.split_whitespace().next())
            .and_then(|x| x.parse::<f64>().ok()).filter(|v| v.is_finite());
        if let Some(a) = read("silence_start:") { start = Some(a); }
        if let Some(b) = read("silence_end:") {
            if let Some(a) = start.take() {
                let (a, b) = (a.max(0.), b.min(duration));
                // Keep natural breaths and never offer to erase an entirely silent clip.
                if b - a >= 0.8 && b - a < duration - 0.1 {
                    cuts.push((a + 0.12, b - 0.12));
                }
            }
        }
    }
    cuts
}

/// Put suggestions onto the ordinary non-destructive timeline so they can be undone or edited.
pub(crate) fn add_silence_ranges(edit: &mut Edit, candidates: &[(f64, f64)]) -> usize {
    let mut count = 0;
    for &(t0, t1) in candidates {
        if t0 >= 0. && t1 <= edit.span() && t1 - t0 >= 0.3
            && !edit.ranges.iter().any(|r| r.t0 < t1 && t0 < r.t1)
        {
            edit.ranges.push(Range { t0, t1, cut: true, beep: 0., sound: Default::default() });
            count += 1;
        }
    }
    count
}

#[test]
fn detects_only_complete_nontrivial_pause_intervals() {
    let log = "[silencedetect @ a] silence_start: 2\n[silencedetect @ a] silence_end: 4 | silence_duration: 2\n[silencedetect @ a] silence_end: 6\n[silencedetect @ a] silence_start: 8";
    assert_eq!(parse_silence(log, 10.), vec![(2.12, 3.88)]);
    assert!(parse_silence("[silencedetect @ a] silence_start: 0\n[silencedetect @ a] silence_end: 10", 10.).is_empty());
}


#[test]
fn silence_never_consumes_manual_audio_regions() {
    let mut edit = Edit { b: 10.0, ..Default::default() };
    edit.ranges.push(Range { t0: 2.0, t1: 4.0, cut: false, beep: 1.0, sound: Default::default() });
    assert_eq!(add_silence_ranges(&mut edit, &[(1., 3.), (6., 8.)]), 1);
    assert!(!edit.ranges[0].cut);
    assert_eq!(edit.ranges.len(), 2);
}
