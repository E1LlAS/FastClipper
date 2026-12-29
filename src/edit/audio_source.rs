//! Validate each requested input before mixing. The result can contain
//! the original audio, even when an extra stream has disappeared.
use super::{Music, ff, studio};
use std::{sync::atomic::AtomicBool, time::Duration};

impl super::Edit {
    /// The graph and the finished-file check must agree when a cut removes
    /// the entire insert. Both endpoints collapse to the same output time.
    pub(super) fn music_window(&self, total: f64, pauses: &[(f64, f64)]) -> Option<(&Music, f64, f64)> {
        let music = self.music.as_ref().filter(|m| m.vol > 0.005)?;
        let at = self.mapped_with(music.at, pauses);
        let visible_end = self.mapped_with(music.at + music.plays(), pauses).min(total);
        if visible_end - at <= 1e-6 {
            return None;
        }
        // An explicit trim follows the cut timeline. An untrimmed insert
        // plays continuously across a cut, until the source or project ends.
        let mut end = if music.length.is_some() {
            visible_end
        } else {
            total
        };
        if !music.repeat && music.dur > 0. {
            end = end.min(at + (music.dur - music.from).max(0.));
        }
        (end - at > 1e-6).then_some((music, at, end))
    }

    pub(crate) fn audible_music(&self) -> Option<(&Music, f64, f64)> {
        self.music.as_ref()?;
        let pauses = self.mapped_pauses();
        let total = self.cm(self.span()) + pauses.iter().map(|(_, d)| d).sum::<f64>();
        self.music_window(total, &pauses)
    }
}

impl Music {
    /// Reserve up to a tenth of a second for playback, even for short cues.
    pub(crate) fn max_offset(&self) -> f64 {
        if self.dur > 0. {
            (self.dur - 0.1).max(0.)
        } else {
            3600.
        }
    }

    pub(super) fn validate_start(&self) -> Result<(), String> {
        if self.vol > 0.005 && self.dur > 0. && self.from >= self.dur {
            Err(
                crate::t("Начало добавленной дорожки за концом файла. Уменьши «Начать трек с» в настройках звука.")
                    .into(),
            )
        } else {
            Ok(())
        }
    }

    // Looping requires at most one full copy of the original file.
    pub(super) fn required_end(&self, span: f64) -> f64 {
        let requested = self.from.max(0.) + span;
        if self.dur > 0. {
            requested.min(self.dur)
        } else {
            requested
        }
    }
}

pub(super) fn require(path: &str, until: f64, source: &str, stop: &AtomicBool) -> Result<(), String> {
    studio::check(stop)?;
    if until <= 0. {
        return Ok(());
    }
    // A readable header cannot establish that the samples still exist.
    // Seek near the last requested sample, allowing for codec frame rounding.
    let at = format!("{:.6}", until - (until * 0.05).min(0.10));
    let out = ff::run_stoppable(
        &[
            "-xerror",
            "-abort_on",
            "empty_output",
            "-ss",
            &at,
            "-i",
            path,
            "-map",
            "0:a:0",
            "-frames:a",
            "1",
            "-f",
            "null",
            "-",
        ],
        stop,
        Duration::from_secs(30),
    );
    studio::check(stop)?;
    if !ff::ok(&out) {
        return Err(crate::tf!(
            "Не удалось прочитать звук {source} до {until:.2} с. Проверь файл, замени его или отключи этот звук."
        ));
    }
    Ok(())
}

/// A video can outlast its embedded audio. Preserve each requested source
/// to its own end, then align the resulting mix with the picture. Padding
/// before amix would hide the end of one source; duration=first would lose
/// every sound after it. Inputs have already passed require().
pub(super) fn mix(
    chain: &mut String,
    primary: Option<&str>,
    added: &[String],
    total: f64,
    full_length: bool,
    output: &str,
) {
    use std::fmt::Write as _;
    debug_assert!(!added.is_empty());
    let count = added.len() + usize::from(primary.is_some());
    chain.push(';');
    if let Some(label) = primary {
        chain.push_str(if label == "0:a?" { "[0:a]" } else { label });
    }
    for label in added {
        chain.push_str(label);
    }
    if count > 1 {
        let _ = write!(
            chain,
            "amix=inputs={count}:duration=longest:dropout_transition=0:normalize=0,"
        );
        if primary.is_some() {
            chain.push_str("alimiter=limit=0.97,");
        }
    }
    let _ = write!(chain, "atrim=end={total:.6}");
    if full_length {
        let _ = write!(chain, ",apad=whole_dur={total:.6}");
    }
    chain.push_str(output);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sound() -> Music {
        Music {
            path: "sound.wav".into(),
            vol: 0.5,
            at: 2.,
            from: 0.,
            dur: 1.,
            repeat: false,
            length: Some(1.),
        }
    }

    #[test]
    fn cut_away_music_does_not_require_a_nonexistent_output_stream() {
        let mut edit = super::super::Edit {
            a: 0.,
            b: 9.,
            dur: 9.,
            has_audio: false,
            ranges: vec![super::super::Range {
                t0: 1.5,
                t1: 3.5,
                cut: true,
                beep: 0.,
                sound: Default::default(),
            }],
            music: Some(sound()),
            ..Default::default()
        };
        assert_eq!(edit.export_audio_end(7.), None);
        edit.music.as_mut().unwrap().length = None;
        assert_eq!(edit.export_audio_end(7.), None);
        edit.music.as_mut().unwrap().at = 3.0;
        assert_eq!(edit.export_audio_end(7.), Some(7.));
        let (_, start, end) = edit.audible_music().unwrap();
        assert_eq!((start, end), (1.5, 2.5));
        edit.music.as_mut().unwrap().length = Some(1.);
        assert_eq!(edit.audible_music().unwrap().2, 2.);
        edit.music.as_mut().unwrap().at = 5.;
        edit.speed = 2.;
        assert_eq!(edit.export_audio_end(3.5), Some(3.5));
    }

    #[test]
    fn a_short_sound_cannot_start_after_its_own_end() {
        let mut s = sound();
        for duration in [0.04, 0.1, 0.72, 1., 1.01, 21.] {
            s.dur = duration;
            s.from = s.max_offset();
            assert!(s.plays() > 0. && s.validate_start().is_ok());
            s.from = duration;
            assert!(s.validate_start().is_err());
        }
    }

    #[test]
    fn short_original_does_not_cut_off_music_or_sound_inserts() {
        let mut chain = String::new();
        mix(&mut chain, Some("0:a?"), &["[clip]".into()], 9., true, "[mix]");
        assert!(chain.starts_with(";[0:a][clip]amix=inputs=2:duration=longest:"));
        assert!(chain.ends_with("atrim=end=9.000000,apad=whole_dur=9.000000[mix]"));
        let mut overlay = String::new();
        mix(&mut overlay, None, &["[clip]".into()], 9., false, "[mix]");
        assert_eq!(overlay, ";[clip]atrim=end=9.000000[mix]");
    }

    #[test]
    #[ignore = "Runs an actual FFmpeg export including a partial AAC stream"]
    fn real_export_keeps_the_added_audio_after_the_original_ends() {
        let d = crate::live::SessionDir::new("mixed-short-source").unwrap();
        let input = d.0.join("short-track.mp4");
        let extra = d.0.join("long.wav");
        let out = d.0.join("mixed.mp4");
        let stop = AtomicBool::new(false);
        let make = |args: &[&str]| {
            let output = ff::run_stoppable(args, &stop, Duration::from_secs(30));
            assert!(ff::ok(&output), "{}", String::from_utf8_lossy(&output.stderr));
        };
        make(&[
            "-f",
            "lavfi",
            "-i",
            "color=navy:s=320x180:r=30:d=4",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=300:duration=0.45",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-c:a",
            "aac",
            input.to_str().unwrap(),
        ]);
        make(&[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=770:duration=2.5",
            extra.to_str().unwrap(),
        ]);
        let mut edit = super::super::Edit::open(input.to_str().unwrap());
        assert!(edit.has_audio && (edit.dur - 4.).abs() < 0.06);
        edit.mode = "wide".into();
        edit.music = Some(Music {
            path: extra.display().to_string(),
            vol: 1.,
            at: 0.,
            from: 0.,
            dur: 2.5,
            repeat: false,
            length: Some(2.5),
        });
        let duration = edit.export(&out).unwrap();
        assert!((duration - 4.).abs() < 0.1);
        let levels = ff::levels(out.to_str().unwrap(), None, None, Some(&stop), |_| {});
        assert!(
            levels.len() >= 4 && levels[1] > -40. && levels[3] < -65.,
            "{levels:?}"
        );
    }

    #[test]
    fn only_the_used_part_of_the_source_is_required() {
        let mut m = Music {
            path: String::new(),
            vol: 1.,
            at: 2.,
            from: 1.5,
            dur: 6.,
            repeat: false,
            length: None,
        };
        assert_eq!(m.required_end(2.), 3.5);
        assert_eq!(m.required_end(9.), 6.);
        m.repeat = true;
        assert_eq!(m.required_end(10.), 6.);
        assert_eq!(m.required_end(1.), 2.5);
    }

    #[test]
    fn silent_but_decodable_is_valid_and_a_missing_tail_is_not() {
        if ff::ffmpeg().is_none() {
            return;
        }
        let d = crate::live::SessionDir::new("input-audio").unwrap();
        let file = d.0.join("silence.wav");
        let path = file.to_str().unwrap();
        let stop = AtomicBool::new(false);
        let sample = ff::run_stoppable(
            &["-f", "lavfi", "-i", "anullsrc=r=48000:cl=mono", "-t", "1", path],
            &stop,
            Duration::from_secs(20),
        );
        assert!(ff::ok(&sample));
        require(path, 1., "дорожки", &stop).unwrap();
        assert!(require(path, 6., "дорожки", &stop).is_err());
        std::fs::write(&file, b"broken wav").unwrap();
        assert!(require(path, 1., "дорожки", &stop).is_err());
    }
}
