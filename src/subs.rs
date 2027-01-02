//! Распознавание речи на компьютере. TinyASR поставляется отдельной программой
//! с собственными весами. Для Whisper нужны whisper.cpp и файл модели.
pub(crate) mod tiny;
pub(crate) mod speakers;

use crate::ff;
use crate::store::tools_dir;
use crate::twitch::{self, R};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// Index 0 replaces the old fast backend. The persisted live switch remains
/// backwards compatible: false selects TinyASR, true selects Whisper.
pub(crate) const WHISPER: &str = "Whisper";
pub(crate) const WHISPER_BYTES: u64 = 574_041_195;
pub const MODELS: &[(&str, &str, u32, &str)] = &[
    (tiny::NAME, tiny::FILE, 46, "tinyasr"),
    (WHISPER, "ggml-large-v3-turbo-q5_0.bin", 574, "large.v3.turbo"),
];
pub const LANGS: &[(&str, &str)] = &[
    ("Русский", "ru"), ("English", "en"), ("Українська", "uk"), ("Сам определи", "auto"),
];

// Older CLI invocations and test fixtures used the names of the modes.
pub(crate) fn model_name(value: &str) -> &str {
    match value {
        "Быстро" => tiny::NAME,
        "Точнее" => WHISPER,
        name => name,
    }
}

/// Background work takes one pass. Whisper is a fallback if the user
/// removed TinyASR or is running an older installation without it.
pub(crate) fn available_model() -> Option<&'static str> {
    if tiny::installed() {
        Some(tiny::NAME)
    } else {
        ready(WHISPER).then_some(WHISPER)
    }
}

pub(crate) fn elapsed(duration: std::time::Duration) -> String {
    let tenths = (duration.as_secs_f64()*10.).round() as u64;
    match tenths {
        0 => crate::t("менее 0,1 с").into(),
        1..=599 => crate::tf!("{},{} с", tenths/10, tenths%10),
        _ => {
            let secs = (tenths + 5)/10;
            crate::tf!("{} мин {:02} с", secs / 60, secs % 60)
        }
    }
}

fn speech_language(lang: &str) -> &'static str {
    LANGS.iter()
        .find(|&&(label, code)| lang == label || lang == code)
        .map(|&(_, code)| code)
        .unwrap_or("ru")
}

#[test]
fn accepts_both_internal_codes_and_menu_labels() {
    for &(label, code) in LANGS {
        assert_eq!(speech_language(label), code);
        assert_eq!(speech_language(code), code);
    }
    assert_eq!(speech_language("unknown"), "ru");
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Word {
    pub t0: f64,
    pub t1: f64,
    pub text: String,
    /// Смещения только для автоматической замены звука. Метки текста остаются исходными.
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub(crate) alignment: Option<crate::censor::Alignment>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Translation {
    pub source: String,
    pub text: String,
    pub language: String,
    #[serde(default)]
    pub manual: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Phrase {
    /// Local voice within this edit. Zero inherits the caption style.
    #[serde(default, skip_serializing_if = "no_speaker")]
    pub(crate) speaker: u8,
    pub t0: f64,
    pub t1: f64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation: Option<Translation>,
}

// Draft baselines and queued export stamps include the debug representation.
// Preserve the exact old shape for a cue that has never been translated.
impl std::fmt::Debug for Phrase {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut cue = f.debug_struct("Phrase");
        cue.field("speaker", &self.speaker)
            .field("t0", &self.t0)
            .field("t1", &self.t1)
            .field("text", &self.text);
        if let Some(translation) = &self.translation {
            cue.field("translation", translation);
        }
        cue.finish()
    }
}

fn no_speaker(value: &u8) -> bool { *value == 0 }

static LOCK: Mutex<()> = Mutex::new(());

fn whisper_dir() -> PathBuf {
    crate::store::models_dir().join("whisper")
}

fn trusted_cli(name: &str) -> Option<PathBuf> {
    ff::first_executable([ff::imported(name), ff::exe_dir().join("speech-tools").join(name), tools_dir().join("manual").join("speech-tools").join(name)])
        .or_else(|| ff::which(name)).or_else(||crate::review::install::speech_tool(name).filter(|p|ff::executable(p)))
}

pub(crate) fn whisper_cli_available() -> bool {
    trusted_cli("whisper-cli.exe").is_some()
}

fn whisper_cli() -> R<PathBuf> {
    let path = trusted_cli("whisper-cli.exe")
        .ok_or(crate::t("Установи модуль Whisper в «Настройки → Нейросети»."))?;
    crate::review::install::check_tool(&path)?;
    Ok(path)
}

pub fn model_path(quality: &str) -> PathBuf {
    if model_name(quality) == WHISPER {
        whisper_dir().join(MODELS[1].1)
    } else {
        crate::store::models_dir().join(tiny::FILE)
    }
}

pub fn have_model(quality: &str) -> bool {
    match model_name(quality) {
        tiny::NAME => tiny::installed(),
        // The CLI verifies SHA-256 before use. Don't enable a partial manual copy in the UI.
        WHISPER => model_path(WHISPER).metadata().is_ok_and(|m| m.is_file() && m.len() == WHISPER_BYTES),
        _ => false,
    }
}

/// Страница с архивами моделей и инструкцией, как поставить модель вручную.
pub fn models_page() -> String {
    format!("https://github.com/{}/releases/tag/models", crate::update::REPO)
}

/// Контрольные суммы моделей: файл с запасного адреса принимается, только если совпал с настоящим.
pub(crate) const MODEL_SHA: &[(&str, &str)] = &[
    ("ggml-large-v3-turbo-q5_0.bin", "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2"),
];

fn file_sha256(p: &Path) -> Option<String> {
    use sha2::Digest;
    let mut f = std::fs::File::open(p).ok()?;
    let mut h = sha2::Sha256::new();
    std::io::copy(&mut f, &mut h).ok()?;
    Some(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Only pinned cached models are eligible for optional uninstall cleanup.
/// Manual executables, other files and unknown model revisions are retained.
pub(crate) fn verified_cached_model(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name|name.to_str()) else { return false; };
    if name == tiny::FILE {
        return file_sha256(path).as_deref() == Some(tiny::SHA256);
    }
    let Some((_, digest)) = MODEL_SHA.iter().find(|(file,_)| *file == name) else { return false; };
    file_sha256(path).as_deref() == Some(*digest)
}

fn checked_model(p:&Path) -> R<PathBuf> {
    static CACHE:Mutex<Vec<crate::store::OwnedMedia>>=Mutex::new(Vec::new());
    let mut cache=CACHE.lock().unwrap_or_else(|e|e.into_inner());
    let stamp=crate::store::OwnedMedia::inspect(p).map_err(|e|e.to_string())?;
    if cache.iter().any(|c|c.path==stamp.path && c.still_owned().unwrap_or(false)) {
        return Ok(p.to_owned());
    }
    cache.retain(|c|c.path!=stamp.path);
    if !verified_cached_model(p) || !stamp.still_owned().unwrap_or(false) {
        return Err(crate::tf!("Модель не прошла проверку SHA-256. Перемести {} в другую папку и повтори загрузку.",p.display()));
    }
    cache.push(stamp);
    Ok(p.to_owned())
}

#[test]
fn reject_truncated_local_model() {
    let dir=crate::live::SessionDir::new("short-model").unwrap();
    let p=dir.0.join(MODEL_SHA[0].0);
    std::fs::write(&p,b"incomplete").unwrap();
    assert!(checked_model(&p).is_err());
}

fn ensure_model(quality: &str, _stop: &AtomicBool, _step: &dyn Fn(String)) -> R<PathBuf> {
    let p = model_path(quality);
    if p.is_file() {
        return checked_model(&p);
    }
    Err(crate::tf!("Установи {quality} в «Настройки → Нейросети»."))
}

pub(crate) fn download_model(quality:&str,p:PathBuf,stop:&AtomicBool,step:&dyn Fn(String))->R<PathBuf> {
    std::fs::create_dir_all(p.parent().ok_or(crate::t("Нет папки"))?).map_err(|e|e.to_string())?;
    let file = MODELS.iter().find(|m| m.0 == model_name(quality) && m.1.ends_with(".bin"))
        .ok_or(crate::t("Эта модель не загружается из сети."))?.1;
    let repo = "ggerganov/whisper.cpp";
    // Hugging Face у части провайдеров закрыт: тогда берём копию из релизов этого репозитория.
    // Общедоступное зеркало hf-mirror.com не годится: оно само пересылает на huggingface.co
    // на GitHub модель лежит архивом с говорящим именем: его же человек может скачать и поставить руками
    let pack = "model-accurate_only-if-download-fails.zip";
    let sources = [
        ("Hugging Face", format!("https://huggingface.co/{repo}/resolve/main/{file}")),
        ("GitHub", format!("https://github.com/{}/releases/download/models/{pack}", crate::update::REPO)),
    ];
    let want = MODEL_SHA.iter().find(|m| m.0 == file).map(|m| m.1);
    let tmp=p.with_extension(format!("{:032x}.download",rand::random::<u128>()));
    let mut errs: Vec<String> = vec![];
    for (i, (name, url)) in sources.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            return Err("остановлено".into());
        }
        step(format!("Источник · {name}"));
        let zipped = url.ends_with(".zip");
        let got = if zipped { tmp.with_extension("zip") } else { tmp.clone() };
        let mut r = twitch::fetch_model(url,&got,stop,step);
        if zipped && r.is_ok() {
            // из архива нужен один файл модели
            step("Распаковываю модель…".into());
            r = (|| -> R<()> {
                let f = std::fs::File::open(&got).map_err(|e| e.to_string())?;
                let mut z = zip::ZipArchive::new(f).map_err(|e| e.to_string())?;
                let mut inner = z.by_name(file).map_err(|_| crate::t("в архиве нет файла модели").to_string())?;
                let mut out = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
                std::io::copy(&mut inner, &mut out).map_err(|e| e.to_string())?;
                Ok(())
            })();
        }
        if zipped {
            let _ = std::fs::remove_file(&got);
        }
        match r {
            Ok(()) => {
                step("Проверяю скачанную модель…".into());
                // с первого адреса файл берём как есть только если сумма неизвестна; с запасных без суммы не берём вовсе
                let ok = match want {
                    Some(w) => file_sha256(&tmp).as_deref() == Some(w),
                    None => i == 0,
                };
                if ok {
                    let published=crate::store::publish_created(&tmp,&p);
                    let _=std::fs::remove_file(&tmp);
                    if let Err(e)=published
                        && !verified_cached_model(&p){return Err(e.to_string());}
                    return Ok(p);
                }
                let _ = std::fs::remove_file(&tmp);
                errs.push(crate::tf!("{name}: файл скачался, но не совпал с настоящим"));
            }
            Err(e) if e == "остановлено" => {
                let _ = std::fs::remove_file(&tmp);
                return Err(e);
            }
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                // подробности про curl и совет повторяются у каждого адреса: в общий текст идёт только суть
                let short = e.split("; через curl").next().unwrap_or(&e).trim_start_matches("нет связи с сервером ").to_string();
                errs.push(format!("{name}: {short}"));
            }
        }
    }
    Err(crate::tf!("модель не скачалась ни с Hugging Face, ни с GitHub ({}). {}. Модель можно поставить вручную: кнопка ниже откроет страницу с архивом и инструкцией", errs.join("; "), twitch::net_hint()))
}

/// Готовы ли программа распознавания и модель (без докачки).
pub fn ready(quality: &str) -> bool {
    match model_name(quality) {
        tiny::NAME => tiny::installed(),
        WHISPER => have_model(WHISPER) && whisper_cli_available(),
        _ => false,
    }
}

/// One source interval and its processing context. Both backends must use the
/// same time base, language choice and cancellation signal.
struct SpeechWindow<'a> {
    wav: &'a Path,
    start: f64,
    end: f64,
    language: &'a str,
    live_levels: Option<&'a [f64]>,
    stop: &'a AtomicBool,
    step: &'a dyn Fn(String),
}

enum Recognizer {
    Tiny(PathBuf),
    Whisper { cli: PathBuf, model: PathBuf },
}

impl Recognizer {
    fn open(quality: &str, stop: &AtomicBool, step: &dyn Fn(String)) -> R<Self> {
        crate::store::require_neural()?;
        if stop.load(Ordering::Acquire) { return Err("остановлено".into()); }
        match model_name(quality) {
            tiny::NAME if tiny::installed() => Ok(Self::Tiny(model_path(tiny::NAME))),
            tiny::NAME => Err(crate::t("Установи TinyASR в «Настройки → Нейросети».").into()),
            WHISPER => Ok(Self::Whisper {
                model: ensure_model(WHISPER, stop, step)?,
                cli: whisper_cli()?,
            }),
            _ => Err(crate::t("Неизвестная модель речи.").into()),
        }
    }

    fn listen(&self, window: SpeechWindow<'_>) -> R<Vec<Word>> {
        let threads = crate::performance::ai_threads() as usize;
        let live = window.live_levels.is_some();
        match self {
            Self::Tiny(cli) => tiny::transcribe(cli, threads.min(if live { 3 } else { 16 }), window),
            Self::Whisper { cli, model } => {
                let threads = if live { threads.min(8) } else { threads };
                whisper_words(cli, model, threads, window)
            }
        }
    }
}

/// То же, что `transcribe`, но если модель сейчас занята другим клипом – сразу ошибка, без ожидания.
/// Для эфира: клип на Twitch ждать нельзя.
pub fn transcribe_now(path: &str, a: f64, b: f64, quality: &str, lang: &str, stop: &AtomicBool) -> R<Vec<Word>> {
    let _ai = crate::performance::try_ai(stop)?;
    let g = LOCK.try_lock().map_err(|_| crate::t("распознавание занято"))?;
    transcribe_locked(g, path, a, b, quality, lang, stop, &|_| {}, None)
}

pub fn transcribe(path: &str, a: f64, b: f64, quality: &str, lang: &str, stop: &AtomicBool, step: &dyn Fn(String)) -> R<Vec<Word>> {
    let _ai = crate::performance::acquire_ai(stop)?;
    let g = speech_lock(&LOCK,stop)?;
    transcribe_locked(g, path, a, b, quality, lang, stop, step, None)
}

/// Читаем длинные записи порциями. На стыке сохраняем слово в той части,
/// в которой оказалась его середина. Все метки остаются на шкале исходника.
pub fn transcribe_range(path: &str, start: f64, end: f64, quality: &str, lang: &str, stop: &AtomicBool,
    report: &dyn Fn(String, f64)) -> R<Vec<Word>> {
    transcribe_track(path, start, end, quality, lang, stop, report, None)
}

#[allow(clippy::too_many_arguments)]
pub fn transcribe_track(path: &str, start: f64, end: f64, quality: &str, lang: &str, stop: &AtomicBool,
    report: &dyn Fn(String, f64), track: Option<usize>) -> R<Vec<Word>> {
    crate::store::require_neural()?;
    let span = end - start;
    if span <= 0.0 || !span.is_finite() { return Err(crate::t("Не задан отрезок для распознавания.").into()); }
    let mut words = Vec::new();
    const CHUNK:f64 = 180.0;
    let parts = (span / CHUNK).ceil() as usize;
    for i in 0..parts {
        if stop.load(Ordering::Relaxed) { return Err(crate::t("Распознавание остановлено.").into()); }
        let base = start + i as f64 * CHUNK;
        let edge = (base + CHUNK).min(end);
        let progress = (base-start)/span;
        let from = (base - 1.5).max(start);
        let to = (edge + 1.5).min(end);
        let step = |detail:String| {
            let msg=if parts>1 { crate::tf!("Часть {} из {parts} · {detail}",i+1) } else { detail };
            report(msg,progress);
        };
        step(crate::t("Распознаю речь…").into());
        let text = {
            let _ai = crate::performance::acquire_ai(stop)?;
            transcribe_locked(speech_lock(&LOCK,stop)?,path,from,to,quality,lang,stop,&step,track)?
        };
        words.extend(text.into_iter().filter(|w| {
            let middle=(w.t0+w.t1)*0.5;
            middle>=base && (middle<edge || (i+1==parts && middle<=edge))
        }));
    }
    if stop.load(Ordering::Relaxed) {return Err(crate::t("Распознавание остановлено.").into());}
    words.sort_by(|a,b|a.t0.total_cmp(&b.t0));
    Ok(words)
}

#[allow(clippy::too_many_arguments)]
fn transcribe_locked(_g: std::sync::MutexGuard<'_, ()>, path: &str, a: f64, b: f64, quality: &str, lang: &str, stop: &AtomicBool, step: &dyn Fn(String), track: Option<usize>) -> R<Vec<Word>> {
    let engine = Recognizer::open(quality, stop, step)?;
    if stop.load(Ordering::Relaxed) {
        return Err("остановлено".into());
    }
    step("Достаю звук из клипа…".into());
    let session = crate::live::SessionDir::new("speech")?;
    let work = &session.0;
    let wav = work.join("speech.wav");
    let mut args = vec!["-ss".into(), format!("{a:.2}"), "-t".into(), format!("{:.2}", (b - a).max(0.5)), "-i".into(), path.to_owned()];
    if let Some(n) = track { args.extend(["-map".into(), format!("0:a:{n}")]); }
    args.extend(["-vn", "-ac", "1", "-ar", "16000", "-c:a", "pcm_s16le"].map(String::from));
    args.push(wav.to_string_lossy().into_owned());
    let r = ff::run_stoppable(&args, stop, std::time::Duration::from_secs(3600));
    if stop.load(Ordering::Relaxed) {
        return Err("остановлено".into());
    }
    if !ff::ok(&r) || std::fs::metadata(&wav).map(|m| m.len()).unwrap_or(0) < 2000 {
        return Err(crate::t("в этом клипе нет звука").into());
    }
    step(crate::t("Распознаю речь…").into());
    engine.listen(SpeechWindow {
        wav: &wav, start: a, end: b, language: speech_language(lang),
        live_levels: None, stop, step,
    })
}

// Every entry point takes the shared permit before the speech-specific
// lock. Reversing this order can deadlock a nested editor operation.
fn speech_lock<'a>(lock:&'a Mutex<()>, stop:&AtomicBool) -> R<std::sync::MutexGuard<'a,()>> {
    loop {
        if stop.load(Ordering::Acquire) {return Err("остановлено".into());}
        crate::store::require_neural()?;
        match lock.try_lock() {
            Ok(held) => return Ok(held),
            Err(std::sync::TryLockError::Poisoned(err)) => return Ok(err.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(std::time::Duration::from_millis(80)),
        }
    }
}

fn cpu_switch(help:&str)->Option<&'static str> {
    if help.split_ascii_whitespace().any(|token|token.trim_end_matches(',')=="--no-gpu") {Some("--no-gpu")}
    else if help.split_ascii_whitespace().any(|token|token.trim_end_matches(',')=="-ng") {Some("-ng")}
    else {None}
}
#[test]
fn speech_only_passes_an_advertised_cpu_switch() {
    assert_eq!(cpu_switch(" -ng, --no-gpu disable acceleration"),Some("--no-gpu"));
    assert_eq!(cpu_switch(" -ng, disable acceleration"),Some("-ng"));
    assert_eq!(cpu_switch(" --no-gpu-layers"),None);
    assert_eq!(cpu_switch(""),None);
}
fn speech_run(
    cli:&Path, args:&[String], help:&str, wav:&Path, capture_stdout:bool,
    slow:&str, stop:&AtomicBool, step:&dyn Fn(String)
)->R<String> {
    let cpu = cpu_switch(help);
    let mut gpu = crate::store::neural_gpu();
    let log = wav.with_extension("log");
    loop {
        if stop.load(Ordering::Acquire) {return Err("остановлено".into());}
        crate::store::require_neural()?;
        let mut c = Command::new(cli);
        // A temporary tray budget is reversible. Keep a configured low
        // priority, but let the budget own the temporary priority change.
        if crate::performance::in_tray() && !crate::performance::background() && !crate::performance::gaming() {
            ff::hide(&mut c);
        } else {
            ff::ai_priority(&mut c);
        }
        c.current_dir(cli.parent().unwrap_or(Path::new("."))).args(args);
        if !gpu && let Some(switch) = cpu {c.arg(switch);}
        let stderr = std::fs::File::create(&log).map_err(|e|e.to_string())?;
        let stdout = if capture_stdout {Stdio::from(stderr.try_clone().map_err(|e|e.to_string())?)} else {Stdio::null()};
        c.stdin(Stdio::null()).stdout(stdout).stderr(stderr);
        let mut child = crate::ff::spawn_owned(&mut c).map_err(|e|crate::tf!("программа распознавания не запустилась ({e})"))?;
        let (t0, mut shown) = (std::time::Instant::now(), 0u64);
        #[cfg(windows)]
        let mut budget = ff::scheduling::Background::default();
        let status = loop {
            #[cfg(windows)]
            budget.update(&child, crate::performance::in_tray());
            let sec = t0.elapsed().as_secs();
            if sec != shown {
                shown = sec;
                step(crate::tf!("Распознаю речь… {sec} с.{slow}"));
            }
            if stop.load(Ordering::Acquire) || !crate::store::neural() {
                let _ = child.kill();
                let _ = child.wait();
                return Err("остановлено".into());
            }
            if let Some(st) = poll_speech(&mut child)? {break st;}
            std::thread::sleep(std::time::Duration::from_millis(150));
        };
        if status.success() && !capture_stdout {return Ok(String::new());}
        let text = String::from_utf8_lossy(&std::fs::read(&log).unwrap_or_default()).into_owned();
        if status.success() {return Ok(text);}
        let diagnostic = text.to_ascii_lowercase();
        if gpu && cpu.is_some() && ["gpu","cuda","vulkan","directml","opencl","hipblas"]
            .iter().any(|tag|diagnostic.contains(tag)) {
            gpu = false;
            step("Видеокарта не справилась. Повторяю распознавание на CPU…".into());
            continue;
        }
        let last = text.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("");
        return Err(crate::tf!("распознавание не получилось ({last})"));
    }
}

fn poll_speech(child: &mut std::process::Child) -> R<Option<std::process::ExitStatus>> {
    child.try_wait().map_err(|error| {
        let _ = child.kill();
        let _ = child.wait();
        crate::tf!("не удалось проверить процесс распознавания ({error})")
    })
}

fn whisper_words(cli: &Path, model: &Path, threads: usize, window: SpeechWindow<'_>) -> R<Vec<Word>> {
    let SpeechWindow { wav, start: a, end: b, language: code, live_levels, stop, step } = window;
    let out = wav.with_file_name("words");
    let help = cli_help(cli);
    // точная привязка слов ко времени есть только в свежих сборках whisper.cpp и не работает вместе с flash attention
    let dtw = help.contains("--dtw") && help.contains("--no-flash-attn") && help.contains("--output-json-full");
    let mut args: Vec<String> = ["-m", &model.to_string_lossy(), "-f", &wav.to_string_lossy(), "-l", code, "-t", &threads.to_string(), "-ml", "1", "-sow", "-of", &out.to_string_lossy(), "-np", "-mc", "0"]
        .iter()
        .map(|x| x.to_string())
        .collect();
    if live_levels.is_some() && help.contains("--audio-ctx") {
        // Whisper кодирует 50 позиций в секунду. Не обрабатываем 30 секунд тишины для коротких фрагментов.
        let context=(((b-a)*50.).ceil() as usize + 64).clamp(256,1500);
        args.extend(["-ac".to_owned(),context.to_string()]);
        args.extend(["-bs","1","-bo","1","-nf"].map(String::from));
    }
    if dtw {
        args.extend(["-ojf", "-nfa", "-dtw", MODELS[1].3].map(String::from));
    } else {
        args.push("-oj".into());
    }
    let slow = crate::t(" Whisper может обрабатывать звук дольше самого отрезка.");
    speech_run(cli,&args,&help,wav,false,slow,stop,step)?;
    let text = std::fs::read(out.with_extension("json")).map_err(|e| crate::tf!("распознавание ничего не вернуло ({e})"))?;
    let offline_levels;
    let env = match live_levels {
        Some(levels) => levels,
        None => {
            offline_levels = envelope(wav);
            &offline_levels
        }
    };
    // внутри слов модель режет текст на куски не по буквам: у отдельных кусков бывает битая кодировка, у целых слов — нет
    let d: Value = serde_json::from_str(&String::from_utf8_lossy(&text)).map_err(|e| e.to_string())?;
    let mut words = vec![];
    let mut prev_end = 0.0f64;
    for s in d["transcription"].as_array().cloned().unwrap_or_default() {
        let t = s["text"].as_str().unwrap_or("").trim().to_string();
        if t.is_empty() || t.starts_with('[') || t.starts_with('(') {
            continue;
        }
        let mut f = s["offsets"]["from"].as_f64().unwrap_or(0.0) / 1000.0;
        let mut to = s["offsets"]["to"].as_f64().unwrap_or(0.0) / 1000.0;
        // точное время: у каждого куска слова известен момент, когда он договорён
        let ends: Vec<(f64, usize)> = s["tokens"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| {
                let txt = k["text"].as_str().unwrap_or("");
                let letters = txt.chars().filter(|c| c.is_alphanumeric() || *c == '\u{FFFD}').count();
                let at = k["t_dtw"].as_f64().unwrap_or(-1.0);
                (!txt.starts_with("[_") && letters > 0 && at >= 0.0).then_some((at / 100.0, letters))
            })
            .collect();
        if let (Some(first), Some(last)) = (ends.first(), ends.last()) {
            to = last.0 + 0.10;
            // начало слова: после паузы — по длине первого куска, в слитной речи — сразу за прошлым словом
            let guess = first.0 - (first.1 as f64 * 0.055).clamp(0.06, 0.5);
            f = guess.max(prev_end).min(to - 0.06).max(0.0);
        }
        if to < f + 0.06 {
            to = f + 0.06;
        }
        prev_end = to;
        words.push(Word { alignment: None, t0: ((a + f) * 100.0).round() / 100.0, t1: ((a + to) * 100.0).round() / 100.0, text: t });
    }
    drop_ghosts(&mut words, b);
    snap_onsets(&mut words, env, a);
    tidy(&mut words, b);
    if dtw && live_levels.is_none() && !stop.load(Ordering::Relaxed) {
        crate::censor::align(&mut words, wav, a);
    }
    Ok(words)
}

/// Распознавание звука эфира идёт отдельно от субтитров. Для всех эфиров
/// одновременно запускаем не больше одного процесса с моделью.
#[allow(clippy::too_many_arguments)]
pub(crate) fn stream_words(
    wav: &Path, levels: &[f64], start: f64, end: f64, accurate: bool, stop: &AtomicBool,
    started: impl FnOnce(), report: impl Fn(String),
) -> R<Vec<Word>> {
    static LIVE: Mutex<()> = Mutex::new(());
    let engine = Recognizer::open(MODELS[accurate as usize].0, stop, &report)?;
    // Подготовка модели не должна задерживать эфиры с уже установленной моделью.
    let _ai = crate::performance::acquire_ai(stop)?;
    let _slot = speech_lock(&LIVE, stop)?;
    if stop.load(Ordering::Acquire) { return Err("остановлено".into()); }
    started();
    engine.listen(SpeechWindow {
        wav, start, end, language: "ru", live_levels: Some(levels), stop, step: &|_| {},
    })
}

/// Приводит слова в порядок для любой модели: без тире диалога в начале, не длиннее разумного,
/// не наезжают друг на друга и не выходят за конец отрезка.
fn tidy(words: &mut Vec<Word>, end: f64) {
    for w in words.iter_mut() {
        w.text = w.text.trim_start_matches(['-', '–', '—']).trim().to_string();
        // слово не тянется секундами: у модели так выходит на паузе перед ним, настоящее место — в конце
        if w.t1 - w.t0 > 1.5 {
            w.t0 = w.t1 - 1.2;
        }
    }
    words.retain(|w| w.text.chars().any(|c| c.is_alphanumeric()) && w.t0 < end - 0.05);
    for i in 0..words.len() {
        if i > 0 {
            let p0 = words[i - 1].t0;
            if words[i].t0 < p0 + 0.06 {
                words[i].t0 = p0 + 0.06;
            }
            if words[i - 1].t1 > words[i].t0 {
                words[i - 1].t1 = words[i].t0;
            }
        }
        let w = &mut words[i];
        w.t1 = w.t1.min(end).max(w.t0 + 0.06);
        w.t0 = (w.t0 * 100.0).round() / 100.0;
        w.t1 = (w.t1 * 100.0).round() / 100.0;
    }
}

/// Громкость звука каждые 20 мс в дБ (wav 16 кГц, моно, 16 бит), слегка сглаженная.
pub(crate) fn envelope(wav: &Path) -> Vec<f64> {
    let Ok(bytes) = std::fs::read(wav) else { return vec![] };
    // данные начинаются после блока «data» и его длины
    let start = bytes.windows(4).position(|w| w == b"data").map(|p| p + 8).unwrap_or(44);
    if start >= bytes.len() {
        return vec![];
    }
    let s: Vec<f64> = bytes[start..].as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes([c[0], c[1]]) as f64 / 32768.0).collect();
    let hop = 320;
    let raw: Vec<f64> = s.chunks(hop).map(|c| 10.0 * (c.iter().map(|x| x * x).sum::<f64>() / c.len().max(1) as f64 + 1e-10).log10()).collect();
    (0..raw.len()).map(|i| {
        let lo = i.saturating_sub(1);
        let hi = (i + 2).min(raw.len());
        raw[lo..hi].iter().sum::<f64>() / (hi - lo) as f64
    }).collect()
}

/// Модель ставит начало фразы на 0,2–0,6 с позже, чем слово реально зазвучало.
/// Начало каждой фразы (слово после паузы) подтягивается к ближайшему резкому подъёму громкости перед ним.
fn snap_onsets(words: &mut [Word], e: &[f64], a: f64) {
    if e.len() < 10 || words.is_empty() {
        return;
    }
    let step = 0.02;
    let idx = |t: f64| (((t - a) / step).round().max(0.0) as usize).min(e.len() - 1);
    let mut prev_end = a;
    for i in 0..words.len() {
        let t0 = words[i].t0;
        let starts_phrase = i == 0 || t0 - words[i - 1].t1 > 0.2;
        if starts_phrase {
            let lo = idx((t0 - 0.6).max(prev_end + 0.02)).max(3);
            let hi = idx(t0 + 0.1);
            let mut best: Option<(f64, usize)> = None;
            for j in lo..=hi.min(e.len() - 1) {
                let rise = e[j] - e[j - 3];
                if e[j] > -55.0 && rise >= 8.0 && best.is_none_or(|b| rise > b.0) {
                    best = Some((rise, j));
                }
            }
            if let Some((_, j)) = best {
                // подъём громкости начинается чуть раньше самой крутой точки
                let onset = a + (j.saturating_sub(2)) as f64 * step;
                if onset < t0 && onset < words[i].t1 - 0.08 {
                    words[i].t0 = (onset * 100.0).round() / 100.0;
                }
            }
        }
        prev_end = words[i].t1;
    }
}

/// Справка whisper-cli: по ней видно, какие ключи понимает скачанная сборка.
fn cli_help(cli: &Path) -> String {
    static HELP: Mutex<Option<(PathBuf, String)>> = Mutex::new(None);
    let mut g = HELP.lock().unwrap();
    if let Some((p, h)) = g.as_ref()
        && p == cli {
        return h.clone();
        }
    let mut c = Command::new(cli);
    ff::hide(&mut c);
    c.current_dir(cli.parent().unwrap_or(Path::new("."))).arg("-h").stdin(Stdio::null());
    let h = c.output().map(|o| format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr))).unwrap_or_default();
    *g = Some((cli.to_path_buf(), h.clone()));
    h
}

/// Убирает текст, который модель выдумывает на тишине и музыке: подписи авторов субтитров и прощания.
fn drop_ghosts(words: &mut Vec<Word>, end: f64) {
    let norm = |w: &Word| w.text.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    // эти фразы в живой речи стримера не встречаются: убираем где угодно
    const ANYWHERE: &[&[&str]] = &[
        &["субтитры", "сделал", "dimatorzok"],
        &["субтитры", "создавал", "dimatorzok"],
        &["субтитры", "делал", "dimatorzok"],
        &["субтитры", "подогнал", "dimatorzok"],
        &["редактор", "субтитров"],
        &["корректор", "аегорова"],
        &["subtitles", "by", "the", "amaraorg", "community"],
    ];
    // эти бывают и настоящими: убираем только в самом конце, где модель дописывает их на тишине
    const AT_END: &[&[&str]] = &[&["продолжение", "следует"], &["спасибо", "за", "просмотр"], &["thanks", "for", "watching"], &["thank", "you", "for", "watching"]];
    let mut i = 0;
    while i < words.len() {
        let hit = ANYWHERE.iter().find(|p| i + p.len() <= words.len() && p.iter().enumerate().all(|(k, x)| norm(&words[i + k]) == *x));
        match hit {
            Some(p) => {
                // вместе с именами после «редактор субтитров»: до конца предложения
                let mut end = i + p.len();
                if p[0] == "редактор" || p[0] == "корректор" {
                    while end < words.len() && end < i + 5 && !ends_sentence(&words[end - 1].text) {
                        end += 1;
                    }
                }
                words.drain(i..end);
            }
            None => i += 1,
        }
    }
    for p in AT_END {
        let n = words.len();
        if n >= p.len() && p.iter().enumerate().all(|(k, x)| norm(&words[n - p.len() + k]) == *x) {
            // настоящее прощание идёт следом за речью, выдуманное — после долгой паузы или одно на весь отрезок
            // …или в последние полторы секунды отрезка: там модель дописывает прощание поверх обрыва звука
            let alone = n == p.len() || words[n - p.len()].t0 - words[n - p.len() - 1].t1 > 2.0 || (words[n - p.len()].t0 > end - 1.5 && words[n - p.len()].t0 - words[n - p.len() - 1].t1 > 0.5);
            if alone {
                words.truncate(n - p.len());
            }
        }
    }
}

fn ends_sentence(s: &str) -> bool {
    s.ends_with(['.', '!', '?', '…'])
}

/// Собирает слова во фразы по per слов. Фраза кончается раньше на паузе, конце предложения или запятой.
/// Название клипа по речи: самая содержательная фраза из сказанного. Слова-паразиты не считаются,
/// громкость не важна. None – если сказано слишком мало.
pub fn title_from(words: &[Word]) -> Option<String> {
    const FILLER: &[&str] = &[
        "ну", "а", "и", "э", "эм", "ээ", "мм", "вот", "короче", "типа", "блин", "как", "бы", "это", "так", "да", "нет", "ой", "ах", "о", "же", "уже", "там", "тут", "щас", "сейчас", "просто", "вообще", "кстати",
    ];
    let clean = |w: &str| w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
    // фразы: по знакам конца предложения и по паузам в речи
    let mut sents: Vec<Vec<&Word>> = vec![];
    let mut cur: Vec<&Word> = vec![];
    for (i, w) in words.iter().enumerate() {
        if let Some(prev) = i.checked_sub(1).map(|j| &words[j])
            && w.t0 - prev.t1 > 0.7 && !cur.is_empty() {
            sents.push(std::mem::take(&mut cur));
            }
        cur.push(w);
        if w.text.trim_end().ends_with(['.', '!', '?', '…']) {
            sents.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        sents.push(cur);
    }
    let meaningful = |s: &[&Word]| s.iter().filter(|w| {
        let c = clean(&w.text);
        c.chars().count() > 2 && !FILLER.contains(&c.as_str())
    }).count();
    let best = sents
        .iter()
        .filter(|s| meaningful(s) >= 2)
        // лучше всего фраза в 3–10 слов: длинные режутся, короткие мало говорят
        .max_by_key(|s| {
            let n = s.len();
            let fit = if (3..=10).contains(&n) { 3 } else if n < 3 { 1 } else { 2 };
            (fit, meaningful(s))
        })?;
    let mut out = String::new();
    for w in best.iter() {
        let t = w.text.trim();
        if t.is_empty() {
            continue;
        }
        if out.chars().count() + t.chars().count() + 1 > 60 {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(t);
    }
    // хвост без висящих предлогов и союзов («…одним из») и без точки: у названий её не ставят
    const TAIL: &[&str] = &["из", "в", "во", "на", "с", "со", "и", "а", "но", "к", "ко", "по", "о", "об", "у", "за", "от", "до", "для", "что", "чтобы", "как", "или", "не"];
    let mut ws: Vec<&str> = out.split(' ').collect();
    while ws.len() > 2 && TAIL.contains(&clean(ws[ws.len() - 1]).as_str()) {
        ws.pop();
    }
    let out = ws.join(" ");
    let out = out.trim_end_matches([',', ';', ':', '-', '–', ' ', '.']).trim().to_string();
    if out.chars().filter(|c| c.is_alphanumeric()).count() < 4 {
        return None;
    }
    let mut ch = out.chars();
    let first = ch.next()?;
    Some(first.to_uppercase().collect::<String>() + ch.as_str())
}

pub fn chunk(words: &[Word], per: usize) -> Vec<Phrase> {
    chunk_with_voices(words,per,&[])
}

/// Keep hand-corrected voice boundaries when the user changes words per line.
/// Fresh recognition deliberately starts with no reference to the old audio.
pub(crate) fn chunk_with_voices(words:&[Word],per:usize,old:&[Phrase])->Vec<Phrase>{
    let gap = 0.7;
    let mut speaker=0;
    let mut out: Vec<Phrase> = vec![];
    let mut cur: Vec<&Word> = vec![];
    let close = |cur: &mut Vec<&Word>, out: &mut Vec<Phrase>, speaker:u8| {
        if cur.is_empty() {
            return;
        }
        let text = cur.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
        let text = text.trim_end_matches(['.', ',', ';', ':']).trim().to_string();
        if !text.is_empty() {
            out.push(Phrase { translation: None, speaker, t0: cur[0].t0, t1: cur[cur.len() - 1].t1, text });
        }
        cur.clear();
    };
    for w in words {
        let middle=(w.t0+w.t1)*0.5;
        let voice=old.partition_point(|p|p.t0<=middle).checked_sub(1)
            .and_then(|i|old.get(i)).filter(|p|p.t1>middle)
            .map_or(0,|p|p.speaker);
        if let Some(last) = cur.last() {
            // последнее слово предложения не остаётся одно на отдельной фразе: «как он не / умер»
            // при одном слове во фразе правило не действует: там каждое слово и так отдельно
            let orphan = per >= 2 && cur.len() <= per && ends_sentence(&w.text) && w.t0 - last.t1 <= gap && !ends_sentence(&last.text);
            if voice!=speaker || (cur.len() >= per && !orphan) || w.t0 - last.t1 > gap || ends_sentence(&last.text) || (cur.len() >= 2 && last.text.ends_with(',') && !orphan) {
                close(&mut cur, &mut out, speaker);
            }
        }
        speaker=voice;
        cur.push(w);
    }
    close(&mut cur, &mut out, speaker);
    // фраза висит до следующей, если пауза короткая; после длинной паузы ещё полсекунды;
    // и не меньше 0,8 с, чтобы её успели прочитать, а не мелькнула
    let n = out.len();
    for i in 0..n {
        let next = if i + 1 < n { out[i + 1].t0 } else { f64::INFINITY };
        let gap = next - out[i].t1;
        let mut t1 = if gap < 1.2 { next } else { out[i].t1 + 0.5 };
        t1 = t1.max((out[i].t0 + 0.8).min(next));
        out[i].t1 = (t1.min(next) * 100.0).round() / 100.0;
    }
    out
}

#[test]
fn changing_words_per_phrase_keeps_voice_changes_and_manual_corrections() {
    let words=(0..4).map(|i|Word{t0:i as f64,t1:i as f64+0.9,text:format!("word{i}"),alignment:None}).collect::<Vec<_>>();
    let mut old=chunk(&words,2);
    old[0].speaker=2;
    old[1].speaker=1;
    let many=chunk_with_voices(&words,5,&old);
    assert_eq!(many,old);
    let one=chunk_with_voices(&words,1,&old);
    assert_eq!(one.iter().map(|p|p.speaker).collect::<Vec<_>>(),[2,2,1,1]);
    assert!(chunk(&words,5).iter().all(|p|p.speaker==0));
}

pub fn stamp(sec: f64) -> String {
    let s = sec.max(0.0);
    format!("{}:{:05.2}", (s as u64) / 60, s % 60.0)
}

#[test]
fn legacy_fast_and_precise_voice_modes_choose_the_correct_engine() {
    assert_eq!(model_name("Быстро"), MODELS[0].0);
    assert_eq!(model_name("Точнее"), MODELS[1].0);
    assert_eq!(model_path("Быстро").file_name().unwrap(), tiny::FILE);
    assert_eq!(model_path(WHISPER).file_name().unwrap(), MODELS[1].1);
    assert!(!ready("unknown"));
    assert!(Recognizer::open("unknown", &AtomicBool::new(false), &|_|{}).is_err());
}

#[cfg(test)]
mod title_tests {
    use super::*;
    fn w(t0: f64, text: &str) -> Word {
        Word { alignment: None, t0, t1: t0 + 0.3, text: text.into() }
    }

    #[test]
    fn picks_meaningful_phrase() {
        let words = vec![w(0.0, "ну"), w(0.3, "короче"), w(0.6, "вот."), w(2.0, "я"), w(2.3, "взяла"), w(2.6, "аегис"), w(2.9, "прямо"), w(3.2, "из-под"), w(3.5, "носа!"), w(5.0, "да")];
        assert_eq!(title_from(&words).as_deref(), Some("Я взяла аегис прямо из-под носа!"));
    }

    #[test]
    fn too_little_speech() {
        assert_eq!(title_from(&[w(0.0, "ну"), w(0.3, "да")]), None);
        let t = title_from(&[w(0.0, "удивить"), w(0.3, "своим"), w(0.6, "талантом"), w(0.9, "одним"), w(1.2, "из")]);
        assert_eq!(t.as_deref(), Some("Удивить своим талантом одним"));
        let t = title_from(&[w(0.0, "я"), w(0.3, "удивлен,"), w(0.6, "он"), w(0.9, "купил"), w(1.2, "коврик.")]);
        assert_eq!(t.as_deref(), Some("Я удивлен, он купил коврик"));
        assert_eq!(title_from(&[]), None);
    }
}
