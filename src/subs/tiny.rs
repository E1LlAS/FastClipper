//! TinyASR is a separate, optional local executable. It contains the language
//! model, voice detector and language detector. Never look it up on PATH.
use super::{R, Word, speech_run, tidy};
use serde::Deserialize;
#[cfg(test)]
use std::sync::atomic::AtomicBool;
use std::{
    path::{Path, PathBuf},
    sync::atomic::Ordering,
};

pub(crate) const NAME: &str = "TinyASR";
pub(crate) const FILE: &str = "tinyasr-cli.exe";
#[path = "tiny_release.rs"]
mod release;
pub(crate) use release::{BYTES, SHA256};

pub(crate) static INSTALLER: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/tinyasr-cli.exe.zst"));

pub(crate) fn bundled() -> PathBuf {
    crate::ff::exe_dir().join("speech-tools").join(FILE)
}

pub(crate) fn installed() -> bool {
    looks_complete(&crate::store::models_dir().join(FILE))
}

pub(crate) fn available() -> bool {
    installed() || !INSTALLER.is_empty() || looks_complete(&bundled())
}

// This cheap presence check is only for the UI. The manager and the launcher
// both check the digest before trusting a file.
fn looks_complete(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() == BYTES)
}

#[derive(Deserialize)]
struct Transcript {
    words: Vec<TimedToken>,
}
#[derive(Deserialize)]
struct TimedToken {
    start: f64,
    end: f64,
    text: String,
    #[serde(default)]
    join: bool,
}

fn parse(json: &str, start: f64, end: f64) -> R<Vec<Word>> {
    let report: Transcript = serde_json::from_str(json)
        .map_err(|_| crate::t("TinyASR вернул неполную расшифровку. Повтори распознавание.").to_owned())?;
    let mut words: Vec<Word> = Vec::with_capacity(report.words.len());
    for w in report.words {
        if w.end < w.start || w.start < 0. {
            return Err(crate::t("TinyASR вернул неверное время слова.").into());
        }
        let text = w.text.trim();
        let t0 = start + w.start;
        if text.is_empty() || t0 >= end {
            continue;
        }
        let t1 = (start + w.end).min(end);
        // Punctuation and split text belong to the previous displayed word.
        // Never turn punctuation alone into a new highlight or extend a pause.
        let has_letters = text.chars().any(char::is_alphanumeric);
        if (w.join || !has_letters)
            && let Some(prev) = words.last_mut()
        {
            prev.text.push_str(text);
            if has_letters {
                prev.t1 = prev.t1.max(t1);
            }
        } else if has_letters {
            words.push(Word {
                t0,
                t1,
                text: text.to_owned(),
                alignment: None,
            });
        }
    }
    // The model already returns acoustic timings. Whisper-specific onset and
    // DTW corrections would move these words off the spoken audio.
    tidy(&mut words, end);
    words.retain_mut(|w| {
        w.t0 = w.t0.max(start);
        w.t1 = w.t1.min(end);
        w.t0 < w.t1
    });
    Ok(words)
}

pub(super) fn transcribe(cli: &Path, threads: usize, window: super::SpeechWindow<'_>) -> R<Vec<Word>> {
    let super::SpeechWindow {
        wav,
        start,
        end,
        language,
        stop,
        step,
        ..
    } = window;
    if stop.load(Ordering::Acquire) {
        return Err("остановлено".into());
    }
    if !looks_complete(cli) {
        return Err(crate::t("Установи TinyASR в «Настройки → Нейросети».").into());
    }
    // Keep Windows from replacing the executable between verification and
    // process creation. The file is never accepted from an arbitrary path.
    let mut opts = std::fs::OpenOptions::new();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.share_mode(1); // FILE_SHARE_READ
    }
    let _guard = opts
        .read(true)
        .open(cli)
        .map_err(|e| crate::tf!("Не удалось открыть TinyASR ({e})"))?;
    super::checked_model(cli)?;
    // The live scanner supplies complete overlapping WAV windows. Finalize
    // each window once, without appending provisional tokens to later windows.
    let args = [
        "--file",
        &wav.to_string_lossy(),
        "--language",
        language,
        "--threads",
        &threads.clamp(1, 16).to_string(),
        "--format",
        "json",
    ]
    .map(str::to_owned);
    let response = speech_run(cli, &args, "", wav, true, "", stop, step)?;
    parse(&response, start, end)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_words_keep_the_source_clock_and_join_suffixes() {
        let v = parse(
            r#"{"language":"ru","words":[
        {"start":0.1,"end":0.28,"text":"Веб"},
        {"start":0.28,"end":0.40,"text":"ка","join":true},
        {"start":0.41,"end":0.80,"text":"!"},
        {"start":0.85,"end":1.09,"text":"Да."},
        {"start":1.15,"end":1.22,"text":"за"}]}"#,
            178.5,
            179.5,
        )
        .unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].t0, v[0].t1, v[0].text.as_str()), (178.6, 178.9, "Вебка!"));
        assert_eq!((v[1].t0, v[1].t1), (179.35, 179.5));
        assert!(v.iter().all(|w| w.alignment.is_none()));
    }
    #[test]
    fn silence_is_distinct_from_corrupt_output() {
        assert!(parse(r#"{"words":[]}"#, 0., 3.).unwrap().is_empty());
        for data in ["", "{}", r#"{"words":[{"start":2.1,"end":1.0,"text":"bad"}]}"#] {
            assert!(parse(data, 0., 3.).is_err());
        }
        let v = parse(
            r#"{"words":[{"start":0.933,"end":0.963,"text":"а"},{"start":0.933,"end":0.972,"text":"б"}]}"#,
            0.,
            0.998,
        )
        .unwrap();
        assert!(v.iter().all(|w| w.t0 < w.t1 && w.t1 <= 0.998));
    }
}

#[test]
#[ignore = "Requires FC_TINY_FIXTURES, approved local TinyASR and FFmpeg in an isolated profile"]
fn local_tracks_and_commands() {
    use crate::{live::commands, subs};
    let root = PathBuf::from(std::env::var_os("FC_TINY_FIXTURES").unwrap());
    assert!(std::env::var_os("FC_PROFILE_DIR").is_some());
    let file = |name: &str| root.join(name).display().to_string();
    let stop = AtomicBool::new(false);
    assert_eq!(subs::available_model(), Some(NAME));
    let recognize = |name: &str, start: f64, end: f64, lang: &str, track| {
        let v =
            subs::transcribe_track(&file(name), start, end, NAME, lang, &stop, &|_, _| {}, track).unwrap();
        assert!(v.iter().all(|w| w.t0 >= start && w.t1 > w.t0 && w.t1 <= end));
        assert!(v.windows(2).all(|p| p[0].t1 <= p[1].t0));
        v
    };
    let silent = recognize("две дорожки.mkv", 0., 6., "ru", Some(0));
    assert!(silent.is_empty());
    let spoken = recognize("две дорожки.mkv", 0., 6., "Русский", Some(1));
    assert_eq!(commands::detect(&spoken).len(), 1);
    let joined = |v: &[Word]| {
        v.iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase()
    };
    assert!(joined(&spoken).contains("сохрани этот момент"));
    let en = recognize("en.wav", 0., 10., "auto", None);
    assert!(joined(&en).contains("get ready"));
    let words = recognize("long.wav", 0., 188., "ru", None);
    println!("180 s seam: {words:?}");
    assert_eq!(joined(&words), joined(&spoken));
    assert!(words.iter().any(|w| w.t0 < 180.) && words.iter().any(|w| w.t0 >= 180.));
    let offset = recognize("long.wav", 178., 187., "ru", None);
    assert_eq!(joined(&words), joined(&offset));
    let work = crate::live::SessionDir::new("asr-test").unwrap();
    let wav = work.0.join("проверка.wav");
    for (name, expected) in [
        ("capture", 1),
        ("save", 1),
        ("ignore", 0),
        ("reject", 0),
        ("silence", 0),
        ("fx", 0),
    ] {
        std::fs::copy(root.join(format!("{name}.wav")), &wav).unwrap();
        let levels = subs::envelope(&wav);
        let v = subs::stream_words(&wav, &levels, 35., 45., false, &stop, || {}, |_| {}).unwrap();
        let hits = commands::detect(&v);
        println!("{name}: {} words, {} hits", v.len(), hits.len());
        assert_eq!(hits.len(), expected, "{name} {v:?}");
        assert!(hits.iter().all(|(t, _)| *t >= 35. && *t < 45.));
        if matches!(name, "silence" | "fx") {
            assert!(v.is_empty());
        }
    }
    stop.store(true, Ordering::Release);
    assert!(subs::transcribe_range(&file("save.wav"), 0., 6., NAME, "ru", &stop, &|_, _| {}).is_err());
}
