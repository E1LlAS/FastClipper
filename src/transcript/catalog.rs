//! Search catalogue. A stable source key tracks changes, a versioned key selects
//! the speech cache. Neither a deleted file nor a replaced file can return stale hits.
use super::{Hit, LANGS, MODELS, Source, Transcript, Word, cache_path, tokens, valid_cache};
use crate::{engine::Engine, store};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
pub const PAGE: usize = 40;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Info {
    pub source: Source,
    pub title: String,
    pub streamer: String,
    pub date: String,
    // Runtime selection for the map only. The text index is independent.
    #[serde(skip)]
    pub(super) analysis_track: Option<usize>,
}
impl Info {
    pub fn new(source: Source, title: String) -> Self {
        Self {
            source,
            title,
            streamer: String::new(),
            date: String::new(),
            analysis_track: None,
        }
    }
    pub fn file(file: PathBuf) -> Self {
        let title = file
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        Self::new(
            Source::FileOrUrl(file.to_string_lossy().into_owned()),
            title,
        )
    }
    pub fn from_vod(v: &crate::twitch::Vod) -> Self {
        Self {
            source: Source::Twitch(v.id.clone()),
            title: v.title.clone(),
            streamer: v.login.clone(),
            date: v.date.chars().take(10).collect(),
            analysis_track: None,
        }
    }
    pub fn site(&self) -> &'static str {
        match &self.source {
            Source::Twitch(id) if crate::kick::is_vod(id) => "Kick",
            Source::Twitch(_) => "Twitch",
            Source::YouTube(_) => "YouTube",
            Source::FileOrUrl(_) if self.source.local_file().is_some() => "Файл",
            Source::FileOrUrl(_) => "Ссылка",
        }
    }
    pub fn enrich(mut self, stop: &AtomicBool) -> Self {
        if stop.load(Ordering::Acquire) || !self.streamer.is_empty() && !self.date.is_empty() {
            return self;
        }
        match &self.source {
            Source::Twitch(id) => {
                if let Ok(Some(v)) = crate::twitch::vod_info(id) {
                    self = Self::from_vod(&v);
                }
            }
            Source::YouTube(url) => {
                if let Ok(v) = crate::extra::yt_info_with_stop(url, stop) {
                    self.streamer = v.channel;
                    if !v.title.trim().is_empty() {
                        self.title = v.title;
                    }
                    self.date = v.date;
                }
            }
            _ => (),
        }
        self
    }
    fn stable_id(&self) -> Result<String, String> {
        let id = match self.source.local_file() {
            Some(path) => format!(
                "path:{}",
                store::path_key(Path::new(path)).to_string_lossy()
            ),
            None => self.source.cache_id()?,
        };
        Ok(format!("{:x}", Sha256::digest(id.as_bytes())))
    }
    fn safe(&self) -> Result<Self, String> {
        let mut info = self.clone();
        if let Source::YouTube(url) = &self.source
            && let Some(id) = crate::yt_preview::video_id(url)
        {
            info.source = Source::YouTube(format!("https://www.youtube.com/watch?v={id}"));
            if &self.title == url {
                info.title = format!("YouTube · {id}");
            }
        }
        if let Source::FileOrUrl(url) = &info.source
            && info.source.local_file().is_none()
        {
            let parsed = url::Url::parse(url).map_err(|_| crate::t("Проверь адрес записи."))?;
            if !parsed.username().is_empty()
                || parsed.password().is_some()
                || parsed.query_pairs().any(|(key, _)| {
                    let key = key.to_lowercase();
                    [
                        "token", "key", "sig", "auth", "secret", "password", "session",
                    ]
                    .iter()
                    .any(|k| key.contains(k))
                })
            {
                return Err(crate::t("Временная или приватная ссылка не сохраняется в каталоге. Добавь локальный файл.").into());
            }
        }
        Ok(info)
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum State {
    #[default]
    Ready,
    Changed,
    Missing,
    Damaged,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub info: Info,
    pub duration: f64,
    pub language: String,
    pub model: String,
    pub lang: String,
    pub version: String,
    pub enabled: bool,
    pub words: usize,
    #[serde(skip)]
    pub state: State,
}
fn root() -> PathBuf {
    store::app_dir().join("speech-index").join("v1")
}
fn speech() -> PathBuf {
    crate::storage::transcripts()
}
fn location(info: &Info) -> Result<PathBuf, String> {
    Ok(root().join(format!("{}.json", info.stable_id()?)))
}
fn stem(cache: &Path) -> String {
    cache
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
impl Entry {
    fn source_state(&self) -> State {
        match cache_path(&speech(), &self.info.source, &self.model, &self.lang) {
            Ok(path) if stem(&path) != self.version => State::Changed,
            Ok(path) if !path.is_file() => State::Damaged,
            Ok(_) => State::Ready,
            Err(_) => State::Missing,
        }
    }
    fn transcript_file(&self) -> PathBuf {
        speech().join(format!("{}.json", self.version))
    }
    pub fn text(&self) -> Result<Transcript, String> {
        if self.source_state() != State::Ready {
            return Err(crate::t("Исходник изменился или недоступен. Обнови индекс.").into());
        }
        store::read_json::<Transcript>(&self.transcript_file())
            .filter(valid_cache)
            .ok_or(crate::t("Сохранённая расшифровка повреждена. Проверь индекс.").into())
    }
    fn refresh(&mut self, text: &Transcript) -> Result<bool, String> {
        let changed = ensure_postings(&self.index_file(), &self.transcript_file(), &text.words)?;
        let language = language(&self.lang, &text.words);
        if self.words != text.words.len()
            || self.duration != text.duration
            || self.language != language
        {
            self.words = text.words.len();
            self.duration = text.duration;
            self.language = language;
            self.save()?;
        }
        Ok(changed)
    }
    fn postings(&self) -> Option<Postings> {
        let path = self.index_file();
        let stamp = transcript_stamp(&self.transcript_file())?;
        if let Some(data) =
            read_postings(&path).filter(|p| p.stamp == Some(stamp) && p.valid(self.words))
        {
            return Some(data);
        }
        // A missing derivative does not invalidate a good transcript. Rebuild
        // locally, including when a file was damaged since the last inspection.
        let text = self.text().ok()?;
        let mut data = Postings::new(&text.words);
        data.stamp = Some(stamp);
        store::write_packed(&path, &data).ok()?;
        Some(data)
    }
    fn index_file(&self) -> PathBuf {
        speech()
            .join("index")
            .join(format!("{}.words.gz", self.version))
    }
    pub fn save(&self) -> Result<(), String> {
        store::write_json(&location(&self.info)?, self).map_err(|e| e.to_string())
    }
    pub fn valid(&self) -> bool {
        self.duration.is_finite()
            && self.duration > 0.
            && self.version.len() == 64
            && self.version.bytes().all(|b| b.is_ascii_hexdigit())
            && self.info.safe().is_ok()
    }
}
fn descriptors() -> Vec<Entry> {
    let mut entries = std::fs::read_dir(root())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|file| {
            if file.path().extension()?.to_str()? != "json"
                || file.metadata().ok()?.len() > 128 * 1024
            {
                return None;
            }
            let mut e = store::read_json::<Entry>(&file.path())?;
            if !e.valid() {
                return None;
            }
            e.state = e.source_state();
            Some(e)
        })
        .collect::<Vec<_>>();
    entries.sort_by(|a, b| {
        b.info
            .date
            .cmp(&a.info.date)
            .then_with(|| a.info.title.cmp(&b.info.title))
    });
    entries
}

/// Full verification runs on the background worker and visits saved entries
/// even if their source is no longer in the list of recently opened videos.
pub fn inspect(task: &Control) -> Result<(Vec<Entry>, String), String> {
    let mut entries = descriptors();
    let total = entries.len();
    let mut repaired = 0;
    let mut damaged = 0;
    for (i, e) in entries.iter_mut().enumerate() {
        task.wait()?;
        task.report(
            crate::tf!("Проверяю индекс · {} / {total}", i + 1),
            i as f64 / total as f64,
        );
        if e.state == State::Ready {
            match e.text().and_then(|text| e.refresh(&text)) {
                Ok(true) => repaired += 1,
                Ok(false) => {}
                Err(_) => e.state = State::Damaged,
            }
        }
        if e.state == State::Damaged {
            damaged += 1;
        }
    }
    task.wait()?;
    let status = if repaired > 0 || damaged > 0 {
        crate::tf!("Восстановлено из расшифровок {repaired} · требуют проверки {damaged}")
    } else {
        String::new()
    };
    Ok((entries, status))
}

fn transcript_stamp(path: &Path) -> Option<(u64, u64)> {
    let meta = path.metadata().ok()?;
    let nanos = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos();
    Some((meta.len(), nanos as u64))
}
fn read_postings(path: &Path) -> Option<Postings> {
    store::read_packed(path, 256 * 1024 * 1024)
}
fn ensure_postings(path: &Path, source: &Path, words: &[Word]) -> Result<bool, String> {
    let mut expected = Postings::new(words);
    expected.stamp = transcript_stamp(source);
    if read_postings(path).as_ref() == Some(&expected) {
        return Ok(false);
    }
    store::write_packed(path, &expected).map_err(|e| e.to_string())?;
    Ok(true)
}

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Postings {
    #[serde(default)]
    stamp: Option<(u64, u64)>,
    positions: HashMap<String, Vec<u32>>,
    word: Vec<u32>,
}
impl Postings {
    fn new(words: &[Word]) -> Self {
        let mut p = Self {
            stamp: None,
            positions: HashMap::new(),
            word: Vec::new(),
        };
        for (i, w) in words.iter().enumerate() {
            for term in tokens(&w.text) {
                p.positions
                    .entry(term)
                    .or_default()
                    .push(p.word.len() as u32);
                p.word.push(i as u32);
            }
        }
        p
    }
    fn valid(&self, words: usize) -> bool {
        if !self.word.is_sorted() || self.word.last().is_some_and(|&i| i as usize >= words) {
            return false;
        }
        let mut seen = vec![false; self.word.len()];
        for (term, indices) in &self.positions {
            if term.is_empty() || indices.is_empty() || !indices.is_sorted() {
                return false;
            }
            for &i in indices {
                let Some(slot) = seen.get_mut(i as usize) else {
                    return false;
                };
                if *slot {
                    return false;
                }
                *slot = true;
            }
        }
        seen.into_iter().all(|v| v)
    }
    fn find(&self, terms: &[String], partial: bool) -> Vec<Hit> {
        if terms.is_empty() || terms.len() > self.word.len() {
            return vec![];
        }
        let mut candidates = vec![];
        for (k, term) in terms.iter().enumerate() {
            let mut offsets = if partial {
                let mut v = self
                    .positions
                    .iter()
                    .filter(|(s, _)| s.contains(term))
                    .flat_map(|(_, v)| v.iter().copied())
                    .collect::<Vec<_>>();
                v.sort_unstable();
                v
            } else {
                let Some(v) = self.positions.get(term) else {
                    return vec![];
                };
                v.clone()
            };
            if k == 0 {
                std::mem::swap(&mut candidates, &mut offsets);
            } else {
                candidates.retain(|i| {
                    i.checked_add(k as u32)
                        .is_some_and(|target| offsets.binary_search(&target).is_ok())
                });
            }
            if candidates.is_empty() {
                return vec![];
            }
        }
        let mut hits = Vec::new();
        for pos in candidates {
            let i = pos as usize;
            if let (Some(a), Some(b)) = (self.word.get(i), self.word.get(i + terms.len() - 1))
                && b >= a
            {
                let hit = Hit {
                    first: *a as usize,
                    last: *b as usize,
                };
                if hits.last() != Some(&hit) {
                    hits.push(hit);
                }
            }
        }
        hits
    }
}
fn language(lang: &str, words: &[Word]) -> String {
    if let Some((_, code)) = LANGS
        .iter()
        .find(|&&(name, code)| name == lang || code == lang)
        && *code != "auto"
    {
        return (*code).into();
    }
    let (mut cy, mut en) = (0, 0);
    for c in words.iter().take(4000).flat_map(|w| w.text.chars()) {
        if matches!(c, 'А'..='я' | 'ё' | 'Ё') {
            cy += 1;
        } else if c.is_ascii_alphabetic() {
            en += 1;
        }
    }
    if cy >= 8 && cy > en * 2 {
        "ru".into()
    } else if en >= 8 && en > cy * 2 {
        "en".into()
    } else {
        "auto".into()
    }
}
#[cfg(test)]
pub fn register(info: &Info, model: &str, lang: &str, text: &Transcript) -> Result<Entry, String> {
    register_verified(info, &super::SourceVersion::capture(&info.source)?, model, lang, text)
}

pub(super) fn register_verified(info: &Info, version: &super::SourceVersion, model: &str, lang: &str, text: &Transcript) -> Result<Entry, String> {
    let mut info = info.safe()?;
    version.verify(&info.source)?;
    let cache = super::cache_path_for_id(&speech(), &version.key, model, lang);
    if !cache.is_file() {
        return Err(crate::t("Сначала сохрани расшифровку.").into());
    }
    std::fs::create_dir_all(root()).map_err(|e| e.to_string())?;
    let previous = store::read_json::<Entry>(&location(&info)?);
    if let Some(e) = &previous {
        if info.streamer.is_empty() {
            info.streamer = e.info.streamer.clone();
        }
        if info.date.is_empty() {
            info.date = e.info.date.clone();
        }
    }
    let entry = Entry {
        info,
        duration: text.duration,
        language: language(lang, &text.words),
        model: model.into(),
        lang: lang.into(),
        version: stem(&cache),
        enabled: previous.as_ref().is_none_or(|e| e.enabled),
        words: text.words.len(),
        state: State::Ready,
    };
    ensure_postings(&entry.index_file(), &cache, &text.words)?;
    version.verify(&entry.info.source)?;
    entry.save()?;
    Ok(entry)
}
pub fn existing(info: &Info) -> Option<Entry> {
    let entry = store::read_json::<Entry>(&location(info).ok()?)?;
    (entry.valid()
        && entry.info.stable_id().ok()? == info.stable_id().ok()?
        && entry.source_state() == State::Ready)
        .then_some(entry)
}
pub(crate) fn voice_commands(source: &Source) -> Vec<f64> {
    let info = Info::new(source.clone(), String::new());
    let Some(text) = existing(&info)
        .filter(|e| e.enabled)
        .and_then(|e| e.text().ok())
    else {
        return vec![];
    };
    let words = text
        .words
        .into_iter()
        .map(|w| crate::subs::Word {
            alignment: None,
            t0: w.t0,
            t1: w.t1,
            text: w.text,
        })
        .collect::<Vec<_>>();
    crate::live::commands::detect(&words)
        .into_iter()
        .map(|(at, _)| at)
        .collect()
}
fn cached(version: &super::SourceVersion) -> Option<(Transcript, &'static str, &'static str)> {
    // Existing transcripts from the retired fast model stay searchable.
    // Its data is read only, never used as a TinyASR cache hit.
    const PREVIOUS: &str = "ggml-parakeet-tdt-0.6b-v3-q8_0.bin";
    for model in MODELS.iter().map(|m| m.1).chain([PREVIOUS]) {
        for &(name, code) in LANGS {
            if model == PREVIOUS && code != "auto" { continue; }
            for lang in [name, code] {
                let file = super::cache_path_for_id(&speech(), &version.key, model, lang);
                if let Some(t) = store::read_json::<Transcript>(&file).filter(valid_cache) {
                    return Some((t, model, lang));
                }
            }
        }
    }
    None
}
pub fn recover(known: Vec<Info>, task: &Control) {
    // v1.0 stored only a hashed cache filename. Bind it only to an exact known source.
    if !speech().is_dir() {
        return;
    }
    let mut seen = HashSet::new();
    for info in known {
        if task.wait().is_err() {
            break;
        }
        let Ok(path) = location(&info) else {
            continue;
        };
        if path.exists() || !seen.insert(path) {
            continue;
        }
        let Ok(current) = super::SourceVersion::capture(&info.source) else { continue; };
        if let Some((text, model, lang)) = cached(&current) {
            let _ = register_verified(&info, &current, model, lang, &text);
        }
    }
}

#[derive(Default)]
pub struct Control {
    pub stop: Arc<AtomicBool>,
    pub pause: AtomicBool,
    pub progress: Mutex<super::Progress>,
}
impl Control {
    pub fn report(&self, label: String, ratio: f64) {
        self.update(super::Progress::stage(label, ratio));
    }
    pub fn update(&self, step: super::Progress) {
        *self.progress.lock().unwrap() = step;
    }
    pub fn wait(&self) -> Result<(), String> {
        while self.pause.load(Ordering::Acquire) && !self.stop.load(Ordering::Acquire) {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        if self.stop.load(Ordering::Acquire) {
            Err(crate::t("Остановлено.").into())
        } else {
            Ok(())
        }
    }
}
pub fn index(
    engine: &Engine,
    entries: Vec<Info>,
    model_index: usize,
    lang_index: usize,
    task: &Control,
) -> Result<String, String> {
    let mut local = engine.clone();
    local.stop = task.stop.clone();
    let (quality, model, _, _) = MODELS[model_index];
    let lang = LANGS[lang_index].0;
    let mut done = 0usize;
    let mut reused = 0usize;
    let mut errors = Vec::new();
    let total = entries.len();
    for (i, info) in entries.into_iter().enumerate() {
        task.wait()?;
        let report = |mut step: super::Progress| {
            step.label = format!("{} / {total} · {}", i + 1, step.label);
            step.overall = (i as f32 + step.overall) / total as f32;
            task.update(step);
            let _ = task.wait();
        };
        report(super::Progress::stage(crate::t("Проверяю индекс"), 0.));
        let result = (|| -> Result<(), String> {
            let info = info.safe()?;
            if let Some(mut entry) = existing(&info)
                && let Ok(text) = entry.text()
            {
                entry.refresh(&text)?;
                reused += 1;
                return Ok(());
            }
            let initial = super::SourceVersion::capture(&info.source)?;
            let (text, model, lang) = if let Some(cache) = cached(&initial) {
                reused += 1;
                cache
            } else {
                let file = super::cache_path_for_id(&speech(), &initial.key, model, lang);
                let (t, _) = super::prepare_verified(&local, &info.source, &initial, quality, lang, &file, &report)?;
                (t, model, lang)
            };
            task.wait()?;
            initial.verify(&info.source)?;
            let info = info.enrich(&task.stop);
            task.wait()?;
            register_verified(&info, &initial, model, lang, &text)?;
            Ok(())
        })();
        task.wait()?;
        match result {
            Ok(()) => done += 1,
            Err(e) => errors.push(format!("{} · {e}", info.title)),
        }
    }
    let detail = if errors.is_empty() {
        String::new()
    } else {
        crate::tf!(" · ошибок {}. {}", errors.len(), errors[0])
    };
    Ok(crate::tf!(
        "Готово {done} из {total} · из кэша {reused}{detail}"
    ))
}

pub const SOURCES: [&str; 6] = [
    "Все источники",
    "Twitch",
    "Kick",
    "YouTube",
    "Файл",
    "Ссылка",
];

#[test]
fn language_changes_the_source_label_without_changing_the_filter() {
    use crate::i18n::{self, Language};
    let file = Info::file("Сырой клип.mp4".into());
    let link = Info::new(Source::FileOrUrl("https://example.org/render".into()), String::new());
    i18n::set(Language::En);
    assert_eq!(file.site(), SOURCES[4]);
    assert_eq!(link.site(), SOURCES[5]);
    assert_eq!(crate::t(file.site()), "File");
    assert_eq!(crate::t(link.site()), "Link");
    assert_eq!(file.title, "Сырой клип");
    i18n::set(Language::Ru);
    assert_eq!(crate::t(file.site()), "Файл");
}

#[derive(Clone, Default)]
pub struct Query {
    pub text: String,
    pub streamer: String,
    pub since: String,
    pub until: String,
    pub site: usize,
    pub language: usize,
    pub mode: usize,
    pub page: usize,
}
pub(super) fn check_date(date:&str,label:&str) -> Result<(),String> {
    if date.is_empty() { return Ok(()) }
    let formatted=date.len()==10 && date.bytes().enumerate().all(|(i,b)|
        if matches!(i,4|7){b==b'-'}else{b.is_ascii_digit()});
    if !formatted {
        return Err(crate::tf!("{label} — введи год, месяц и день, например 2026-03-15."));
    }
    if chrono::NaiveDate::parse_from_str(date,"%Y-%m-%d").is_err() {
        return Err(crate::tf!("{label} — такой даты нет. Проверь месяц и число."));
    }
    Ok(())
}

#[test]
fn date_validation_distinguishes_calendar_and_input_errors(){
    assert!(check_date("", "Начало").is_ok());
    assert!(check_date("2024-02-29", "Начало").is_ok());
    assert!(check_date("2026-02-29","Начало").unwrap_err().contains("такой даты нет"));
    assert!(check_date("2026-99-99","Конец").unwrap_err().contains("Конец — такой даты нет"));
    assert!(check_date("29.02.2024","Начало").unwrap_err().contains("2026-03-15"));
}

impl Query {
    fn allow(&self, e: &Entry) -> bool {
        e.enabled
            && e.info
                .streamer
                .to_lowercase()
                .contains(&self.streamer.trim().to_lowercase())
            && (self.since.is_empty() || e.info.date >= self.since)
            && (self.until.is_empty() || !e.info.date.is_empty() && e.info.date <= self.until)
            && (self.site == 0 || e.info.site() == SOURCES[self.site])
            && (self.language == 0 || e.language == ["", "ru", "en", "auto"][self.language])
    }
    fn validate(&self) -> Result<(), String> {
        if self.text.trim().is_empty() {
            return Err(crate::t("Введи фразу.").into());
        }
        if self.text.chars().count() > 512 {
            return Err(crate::t("Сократи запрос до 512 символов.").into());
        }
        if self.site >= SOURCES.len() || self.language > 3 || self.mode > 2 {
            return Err(crate::t("Проверь параметры поиска.").into());
        }
        check_date(&self.since,crate::t("Дата начала"))?;
        check_date(&self.until,crate::t("Дата окончания"))?;
        if !self.until.is_empty() && self.since > self.until {
            return Err(crate::t("Дата начала позже конечной даты.").into());
        }
        Ok(())
    }
}
#[derive(Clone)]
pub struct Found {
    pub info: Info,
    pub version: super::SourceVersion,
    pub t0: f64,
    pub t1: f64,
    pub duration: f64,
    pub left: String,
    pub matched: String,
    pub right: String,
    pub similarity: Option<f32>,
}
impl Found {
    fn new(
        entry: &Entry,
        version: &super::SourceVersion,
        text: &Transcript,
        hit: Hit,
        similarity: Option<f32>,
    ) -> Option<Self> {
        let words = &text.words;
        let t0 = words.get(hit.first)?.t0;
        let t1 = words.get(hit.last)?.t1;
        let join = |slice: &[Word]| {
            slice
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ")
        };
        Some(Self {
            info: entry.info.clone(),
            version: version.clone(),
            t0,
            t1,
            duration: text.duration,
            left: join(&words[hit.first.saturating_sub(6)..hit.first]),
            matched: join(&words[hit.first..=hit.last]),
            right: join(&words[hit.last + 1..(hit.last + 7).min(words.len())]),
            similarity,
        })
    }
}
#[derive(Default)]
pub struct Results {
    pub total: usize,
    pub rows: Vec<Found>,
    pub stale: usize,
}
pub fn search(query: &Query, task: &Control) -> Result<Results, String> {
    query.validate()?;
    let terms = tokens(&query.text);
    if terms.is_empty() {
        return Err(crate::t("Нужны слова или цифры.").into());
    }
    let mut results = Results::default();
    let entries = descriptors()
        .into_iter()
        .filter(|e| query.allow(e))
        .collect::<Vec<_>>();
    let skip = query.page.saturating_mul(PAGE);
    let embedding = if query.mode == 2 {
        Some(super::semantic::Query::new(&query.text, task)?)
    } else {
        None
    };
    let mut ranked = Vec::new();
    for (i, e) in entries.iter().enumerate() {
        task.wait()?;
        task.report(
            crate::tf!("Поиск · {} / {}", i + 1, entries.len()),
            i as f64 / entries.len() as f64,
        );
        if e.state != State::Ready {
            results.stale += 1;
            continue;
        }
        let Ok(version) = super::SourceVersion::capture(&e.info.source) else {
            results.stale += 1;
            continue;
        };
        if let Some(embedding) = &embedding {
            let Ok(text) = e.text() else {
                results.stale += 1;
                continue;
            };
            let hits = embedding.find(&e.version, &text, task)?;
            for (hit, similarity) in hits {
                if let Some(r) = Found::new(e, &version, &text, hit, Some(similarity)) {
                    ranked.push(r);
                }
            }
        } else {
            let Some(postings) = e.postings() else {
                results.stale += 1;
                continue;
            };
            let hits = postings.find(&terms, query.mode == 1);
            if hits.is_empty() {
                continue;
            }
            let Ok(text) = e.text() else {
                results.stale += 1;
                continue;
            };
            let local_skip = skip.saturating_sub(results.total);
            results.total += hits.len();
            if results.rows.len() < PAGE && local_skip < hits.len() {
                for hit in hits
                    .into_iter()
                    .skip(local_skip)
                    .take(PAGE - results.rows.len())
                {
                    if let Some(found) = Found::new(e, &version, &text, hit, None) {
                        results.rows.push(found);
                    }
                }
            }
        }
    }
    if embedding.is_some() {
        ranked.sort_by(|a, b| b.similarity.unwrap().total_cmp(&a.similarity.unwrap()));
        results.total = ranked.len();
        results.rows = ranked.into_iter().skip(skip).take(PAGE).collect();
    }
    task.wait()?;
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn malformed_token_offsets_are_rejected() {
        let words = vec![Word {
            t0: 0.,
            t1: 1.,
            text: "первое второе".into(),
        }];
        let mut postings = Postings::new(&words);
        assert!(postings.valid(1));
        postings.positions.get_mut("второе").unwrap()[0] = 0;
        assert!(!postings.valid(1));
        let mut postings = Postings::new(&words);
        postings.word[1] = 7;
        assert!(!postings.valid(1));
    }

    #[test]
    fn a_truncated_index_is_repaired_from_existing_words() {
        let dir =
            std::env::temp_dir().join(format!("fc-postings-test-{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let src = dir.join("transcript.json");
        let index = dir.join("test.words.gz");
        let text = Transcript {
            duration: 15.,
            words: vec![Word {
                t0: 2.,
                t1: 3.,
                text: "Ура, найдено!".into(),
            }],
        };
        store::write_json(&src, &text).unwrap();
        assert!(ensure_postings(&index, &src, &text.words).unwrap());
        assert!(!ensure_postings(&index, &src, &text.words).unwrap());
        let len = index.metadata().unwrap().len();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&index)
            .unwrap()
            .set_len(len / 2)
            .unwrap();
        assert!(read_postings(&index).is_none());
        assert!(ensure_postings(&index, &src, &text.words).unwrap());
        let data = read_postings(&index).unwrap();
        assert!(data.valid(1));
        assert_eq!(
            data.find(&tokens("ура найдено"), false),
            [Hit { first: 0, last: 0 }]
        );
        std::fs::remove_file(index).unwrap();
        std::fs::remove_file(src).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    #[ignore = "requires an isolated FC_PROFILE_DIR and FC_TEST, writes synthetic catalogue entries"]
    fn verify_search_and_readd_repair_only_the_bad_recording() {
        let root = PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated profile"));
        assert!(
            std::env::var_os("FC_TEST").is_some()
                && root == store::app_dir()
                && speech().starts_with(&root)
        );
        let fixture = format!("QA{:016x}", rand::random::<u64>());
        let mut entries = vec![];
        std::fs::create_dir_all(speech()).unwrap();
        for i in 0..2 {
            let file = root.join(format!("{fixture}-{i}.mp4"));
            std::fs::write(&file, b"test source").unwrap();
            let mut info = Info::file(file);
            info.streamer = fixture.clone();
            let path = cache_path(&speech(), &info.source, "synthetic", "ru").unwrap();
            let text = Transcript {
                duration: 20.,
                words: vec![Word {
                    t0: 3.,
                    t1: 4.,
                    text: "Совпадение".into(),
                }],
            };
            store::write_json(&path, &text).unwrap();
            entries.push(register(&info, "synthetic", "ru", &text).unwrap());
        }
        let task = Control::default();
        let a = &entries[0];
        let b = &entries[1];
        std::fs::write(a.index_file(), b"truncated").unwrap();
        let (_, status) = inspect(&task).unwrap();
        assert!(status.contains("Восстановлено"));
        assert!(read_postings(&a.index_file()).unwrap().valid(1));
        std::fs::write(a.index_file(), b"truncated again").unwrap();
        register(&a.info, "synthetic", "ru", &a.text().unwrap()).unwrap();
        assert!(read_postings(&a.index_file()).unwrap().valid(1));
        std::fs::write(a.transcript_file(), b"broken").unwrap();
        let query = Query {
            text: "совпадение".into(),
            streamer: fixture,
            ..Default::default()
        };
        let results = search(&query, &task).unwrap();
        assert_eq!(
            (results.stale, results.total, results.rows.len()),
            (1, 1, 1)
        );
        assert_eq!(results.rows[0].info.source, b.info.source);
        std::fs::write(
            b.info.source.local_file().unwrap(),
            b"replacement recording",
        )
        .unwrap();
        assert!(
            results.rows[0]
                .version
                .verify(&results.rows[0].info.source)
                .is_err()
        );
        let results = search(&query, &task).unwrap();
        assert_eq!((results.stale, results.total), (2, 0));
    }
    #[test]
    #[ignore="requires isolated FC_PROFILE_DIR and FC_TEST"]
    fn disk_identity_survives_restart_and_rejects_a_same_size_replacement() {
        use crate::moments::track::Track;
        let root=PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated QA"));
        assert!(std::env::var_os("FC_TEST").is_some() && root==store::app_dir() && speech().starts_with(&root));
        std::fs::create_dir_all(speech()).unwrap();
        let path = root.join(format!("same-size-{:016x}.mp4", rand::random::<u64>()));
        std::fs::write(&path,b"first recording").unwrap();
        let timestamp=path.metadata().unwrap().modified().unwrap();
        let info=Info::file(path.clone());
        let before=super::super::SourceVersion::capture(&info.source).unwrap();
        let model=MODELS[0].1;
        let lang="auto";
        let cache=cache_path(&speech(),&info.source,model,lang).unwrap();
        let text=Transcript{duration:20.,words:vec![Word{t0:1.,t1:2.,text:"первая".into()}]};
        store::write_json(&cache,&text).unwrap();
        register(&info,model,lang,&text).unwrap();
        Track::build(20,&[],&[],None).save(&info.source).unwrap();
        assert!(cached(&before).is_some() && existing(&info).is_some() && Track::load(&info.source).is_some());
        std::fs::rename(&path,path.with_extension("prior")).unwrap();
        std::fs::write(&path,b"other recording").unwrap();
        std::fs::File::options().write(true).open(&path).unwrap().set_modified(timestamp).unwrap();
        let reopened=Info::file(path);
        let fresh=super::super::SourceVersion::capture(&reopened.source).unwrap();
        assert_ne!(before.key,fresh.key);
        assert!(existing(&reopened).is_none());
        assert!(cached(&fresh).is_none());
        assert!(Track::load(&reopened.source).is_none());
        assert!(register_verified(&reopened,&before,model,lang,&text).is_err());
        assert!(cache.is_file());
    }
    #[test]
    fn exact_partial_unicode_and_context() {
        let index = Transcript {
            duration: 10.,
            words: ["Вот", "всё,", "запись", "готова.", "Запись!"]
                .into_iter()
                .enumerate()
                .map(|(i, text)| Word {
                    t0: i as f64,
                    t1: i as f64 + 0.5,
                    text: text.into(),
                })
                .collect(),
        };
        let data = Postings::new(&index.words);
        assert_eq!(
            data.find(&tokens("все ЗАПИСЬ"), false),
            [Hit { first: 1, last: 2 }]
        );
        assert_eq!(data.find(&tokens("ПИС"), true).len(), 2);
        assert!(data.find(&tokens("ПИС"), false).is_empty());
        assert_eq!(data.find(&tokens("вот"), true).len(), 1);
    }
    #[test]
    fn a_long_broadcast_keeps_every_occurrence_and_timestamps() {
        let words = (0..60_000)
            .map(|i| Word {
                t0: i as f64,
                t1: i as f64 + 0.5,
                text: if i % 310 == 0 {
                    "Клип!".into()
                } else {
                    "слово".into()
                },
            })
            .collect::<Vec<_>>();
        let data = Postings::new(&words);
        let all = data.find(&tokens("клип"), false);
        assert!(all.len() > PAGE * 4);
        assert_eq!(all.last().unwrap().first, 59_830);
    }
    #[test]
    fn missing_dates_are_excluded_from_bounded_queries() {
        let e = Entry {
            info: Info::new(Source::Twitch("11111".into()), "test".into()),
            duration: 15.,
            language: "ru".into(),
            model: "m".into(),
            lang: "ru".into(),
            version: "0".repeat(64),
            enabled: true,
            words: 3,
            state: State::Ready,
        };
        let q = Query {
            text: "x".into(),
            until: "2026-02-28".into(),
            ..Default::default()
        };
        assert!(!q.allow(&e));
        assert!(
            Query {
                since: "2026-02-30".into(),
                ..q
            }
            .validate()
            .is_err()
        );
    }
}
