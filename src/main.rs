//! General-purpose local TinyASR transcription tool. GPL-3.0-or-later.
mod wav;
use serde_json::json;
use std::io::{BufWriter, Write, stdout};
use std::path::PathBuf;
use tinyasr::{Event, Files, Models, Options, Session, Transcription, Word, lid};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
const ASR: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/en-ru-uk.tzf"));
const VAD: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/silero_vad.onnx"));
const LID: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/tinylid.bin"));
const SR: usize = tinyasr::SAMPLE_RATE as usize;
const USAGE: &str = "tinyasr-cli --file audio.wav [--language ru|en|uk|auto] [--threads 1..16] [--format text|json|srt] [--beam 1..8] [--stream]\nInput: mono PCM16 16000 Hz. Output: UTF-8 stdout. TinyASR + Silero VAD + TinyLID. GPL-3.0-or-later.";

struct Config {
    path: PathBuf,
    language: String,
    threads: usize,
    beam: usize,
    stream: bool,
    format: String,
}
impl Config {
    fn parse() -> Result<Option<Self>> {
        let mut cfg = Config {
            path: PathBuf::new(),
            language: "auto".into(),
            threads: 2,
            beam: tinyasr::DEFAULT_BEAM,
            stream: false,
            format: "text".into(),
        };
        let mut args = std::env::args_os().skip(1);
        while let Some(k) = args.next() {
            let mut value = || args.next().ok_or("Missing option value");
            match k.to_str() {
                Some("--help" | "-h") => {
                    println!("{USAGE}");
                    return Ok(None);
                }
                Some("--version") => {
                    println!(
                        "tinyasr-cli {} · TinyASR API {} · en-ru-uk · GPL-3.0-or-later",
                        env!("CARGO_PKG_VERSION"),
                        tinyasr::version()
                    );
                    return Ok(None);
                }
                Some("--file" | "-f") => cfg.path = PathBuf::from(value()?),
                Some("--language" | "-l") => cfg.language = value()?.to_string_lossy().to_string(),
                Some("--threads" | "-t") => cfg.threads = value()?.to_string_lossy().parse()?,
                Some("--beam") => cfg.beam = value()?.to_string_lossy().parse()?,
                Some("--format") => cfg.format = value()?.to_string_lossy().to_string(),
                Some("--stream") => cfg.stream = true,
                _ => return Err(USAGE.into()),
            }
        }
        if cfg.path.as_os_str().is_empty()
            || !matches!(cfg.format.as_str(), "json" | "text" | "srt")
            || !matches!(cfg.language.as_str(), "ru" | "en" | "uk" | "auto")
            || !(1..=16).contains(&cfg.threads)
            || !(1..=8).contains(&cfg.beam)
        {
            return Err(USAGE.into());
        }
        Ok(Some(cfg))
    }
}

fn language(cfg: &Config, audio: &[f32], model: &Models) -> Result<String> {
    if cfg.language != "auto" {
        return Ok(cfg.language.clone());
    }
    let mut lid = lid::Model::from_bytes(LID)?;
    lid.set_threads(cfg.threads);
    lid.set_vad(VAD)?;
    Ok(lid
        .detect(audio, &model.langs())
        .map_or_else(|| "ru".to_owned(), |(lang, _)| lang))
}

fn recognize(cfg: &Config) -> Result<(String, Vec<Word>)> {
    let mut pcm = wav::Pcm::file(&cfg.path)?;
    let mut model = Models::load(Files { asr: ASR, vad: VAD })?;
    model.set_threads(cfg.threads);
    let mut buffer = pcm.read(if cfg.language == "auto" {
        SR * 60
    } else {
        SR * 3
    })?;
    let lang = language(cfg, &buffer, &model)?;
    let mut words = Vec::new();
    if cfg.stream {
        let mut session = Session::new(
            &model,
            &lang,
            Options {
                beam: cfg.beam,
                low_cpu: true,
                ..Default::default()
            },
        )?;
        let mut collect = |event: Event| match event {
            Event::Commit(new) => words.extend(new),
            Event::Replace(new) => words = new,
            _ => {}
        };
        let chunk = (model.chunk_ms() as usize * SR / 1000).max(1);
        while !buffer.is_empty() {
            for part in buffer.chunks(chunk) {
                session.push(part).into_iter().for_each(&mut collect);
            }
            buffer = pcm.read(SR * 3)?;
        }
        session.finish().into_iter().for_each(collect);
    } else {
        let mut t = Transcription::new(&model, &lang, cfg.beam)?;
        while !buffer.is_empty() {
            t.push(&buffer);
            words.extend(t.by_ref().flatten());
            buffer = pcm.read(SR * 3)?;
        }
        t.finish();
        words.extend(t.flatten());
    }
    let length = pcm.samples as f32 / SR as f32;
    for w in &mut words {
        if !w.start.is_finite() || !w.end.is_finite() {
            return Err("Invalid model timestamp".into());
        }
        w.start = w.start.clamp(0., length);
        w.end = w.end.clamp(w.start, length);
    }
    Ok((lang, words))
}

fn stamp(time: f32) -> String {
    let t = (time * 1000.).round() as u64;
    format!(
        "{:02}:{:02}:{:02},{:03}",
        t / 3_600_000,
        t / 60_000 % 60,
        t / 1000 % 60,
        t % 1000
    )
}
fn phrase(words: &[Word]) -> String {
    let mut text = String::new();
    for w in words {
        if !w.join && !text.is_empty() {
            text.push(' ');
        }
        text.push_str(&w.text);
    }
    text
}
fn run() -> Result<()> {
    let Some(cfg) = Config::parse()? else {
        return Ok(());
    };
    let (language, words) = recognize(&cfg)?;
    let mut out = BufWriter::new(stdout().lock());
    match cfg.format.as_str() {
        "json" => {
            write!(out, "{{\"language\":\"{language}\",\"words\":[")?;
            for (i, w) in words.iter().enumerate() {
                if i > 0 {
                    out.write_all(b",")?;
                }
                let ms = |t: f32| ((t as f64) * 1000.).round() / 1000.;
                serde_json::to_writer(
                    &mut out,
                    &json!({"text":w.text,"start":ms(w.start),"end":ms(w.end),"join":w.join}),
                )?;
            }
            writeln!(out, "]}}")?;
        }
        "srt" => {
            let mut at = 0;
            let mut cue = 0;
            for (i, w) in words.iter().enumerate() {
                if i - at >= 5
                    || i + 1 == words.len()
                    || w.text.ends_with(['.', '!', '?'])
                    || words[i + 1].start - w.end > 0.6
                {
                    cue += 1;
                    writeln!(
                        out,
                        "{cue}\n{} --> {}\n{}\n",
                        stamp(words[at].start),
                        stamp(w.end),
                        phrase(&words[at..=i])
                    )?;
                    at = i + 1;
                }
            }
        }
        _ => writeln!(out, "{}", phrase(&words))?,
    }
    out.flush()?;
    Ok(())
}

fn main() {
    let result = std::thread::Builder::new()
        .stack_size(8 * 1024 * 1024)
        .spawn(run)
        .map_err(|e| e.to_string())
        .and_then(|task| {
            task.join()
                .map_err(|_| "Recognition failed".to_owned())?
                .map_err(|e| e.to_string())
        });
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
