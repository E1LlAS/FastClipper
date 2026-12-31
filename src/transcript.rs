//! Индекс речи записи и точная вырезка выбранного результата.
mod catalog;
mod semantic;
mod studio;
mod heat;
mod publication;
use publication::{Outcome, Retry};
pub use studio::Studio;
pub(crate) use catalog::voice_commands;
use crate::w::{GlassCombo as _, GlassUi as _};
use crate::audio::{Audio, Pos};
use crate::engine::{Engine, Event};
use crate::transfer::Progress;
use crate::store::{self, Clip, Config};
use crate::subs::{self, LANGS, MODELS};
use crate::w::{self, Kind, Pal};
use egui::{Context, Id, RichText};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, UNIX_EPOCH};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Source {
    Twitch(String),
    YouTube(String),
    FileOrUrl(String),
}

impl Source {
    fn local_file(&self) -> Option<&str> {
        match self {
            Self::FileOrUrl(s) if !s.starts_with("https://") && !s.starts_with("http://") => Some(s.as_str()),
            _ => None,
        }
    }

    fn home(&self) -> &'static str {
        match self {
            Self::Twitch(_) => "Клипы",
            Self::YouTube(_) => "YouTube",
            Self::FileOrUrl(_) => "Фильмы",
        }
    }

    fn page(&self) -> String {
        match self {
            Self::Twitch(id) => crate::twitch::vod_page(id),
            Self::YouTube(url) => url.clone(),
            Self::FileOrUrl(url) if self.local_file().is_none() => url.clone(),
            Self::FileOrUrl(_) => String::new(),
        }
    }

    pub(crate) fn cache_id(&self) -> Result<String, String> {
        Ok(SourceVersion::capture(self)?.key)
    }
}

const STALE_SOURCE: &str = "Исходная запись изменилась или недоступна. Обнови индекс или пересчитай карту.";

/// Remote identifiers retain the v1 layout. Local v1 entries had no file identity:
/// retain the entry and its preferences but ask for re-indexing rather than silently
/// attaching a transcript or activity map to a different file of identical length.
#[derive(Clone)]
struct SourceVersion {
    key: String,
    local: Option<store::OwnedMedia>,
}

impl SourceVersion {
    fn capture(source: &Source) -> Result<Self, String> {
        let mut local = None;
        let key = match source {
            Source::Twitch(id) => format!("vod:{id}"),
            Source::YouTube(url) => format!("youtube:{}", crate::yt_preview::video_id(url).unwrap_or(url)),
            Source::FileOrUrl(url) if source.local_file().is_none() => format!("url:{url}"),
            Source::FileOrUrl(file) => {
                let path = std::fs::canonicalize(file).map_err(|e| crate::tf!("Не удалось открыть файл записи: {e}"))?;
                match store::OwnedMedia::inspect(&path) {
                    Ok(item) => {
                        let key = item.cache_key();
                        local = Some(item);
                        key
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::Unsupported => {
                        // Some removable filesystems have no reliable file index.
                        let meta = path.metadata().map_err(|e| e.to_string())?;
                        if !meta.is_file() { return Err(crate::t("Для распознавания нужен файл записи.").into()); }
                        let stamp = |t: std::io::Result<std::time::SystemTime>| {
                            t.ok().and_then(|v| v.duration_since(UNIX_EPOCH).ok())
                                .map(|v| v.as_nanos()).unwrap_or_default()
                        };
                        format!("file2-weak:{}:{}:{}:{}", meta.len(), stamp(meta.created()), stamp(meta.modified()), path.display())
                    }
                    Err(err) => return Err(crate::tf!("Не удалось прочитать исходный файл: {err}")),
                }
            }
        };
        Ok(Self { key, local })
    }
    fn verify(&self, source: &Source) -> Result<(), String> {
        let current = Self::capture(source).map_err(|_| STALE_SOURCE.to_owned())?;
        if self.key != current.key || self.local != current.local {
            return Err(STALE_SOURCE.into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Word {
    t0: f64,
    t1: f64,
    text: String,
}

impl From<subs::Word> for Word {
    fn from(word: subs::Word) -> Self {
        Self { t0: word.t0, t1: word.t1, text: word.text }
    }
}

#[derive(Serialize, Deserialize)]
struct Transcript {
    duration: f64,
    words: Vec<Word>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Hit {
    first: usize,
    last: usize,
}

struct Index {
    transcript: Transcript,
    words: Vec<(String, usize)>,
}

impl Index {
    fn new(transcript: Transcript) -> Self {
        let words = transcript.words.iter().enumerate()
            .flat_map(|(i, word)| tokens(&word.text).into_iter().map(move |token| (token, i))).collect();
        Self { transcript, words }
    }

    fn search(&self, query: &str) -> Vec<Hit> {
        let query = tokens(query);
        if query.is_empty() || query.len() > self.words.len() {
            return Vec::new();
        }
        let mut hits = Vec::new();
        for window in self.words.windows(query.len()) {
            if window.iter().zip(&query).all(|((candidate, _), term)| candidate == term) {
                let hit = Hit { first: window[0].1, last: window[window.len() - 1].1 };
                if hits.last() != Some(&hit) {
                    hits.push(hit);
                }
            }
        }
        hits
    }

    fn moment(&self, hit: Hit) -> (f64, f64) {
        (self.transcript.words[hit.first].t0, self.transcript.words[hit.last].t1)
    }
}

fn tokens(value: &str) -> Vec<String> {
    value.split(|c: char| !c.is_alphanumeric()).filter(|s| !s.is_empty())
        .map(|s| s.to_lowercase().replace('ё', "е")).collect()
}

enum Finished {
    Text(Result<(Transcript, bool, SourceVersion, std::time::Duration), String>),
    Clip(Result<Box<Outcome>, String>),
}

const RESULTS_PER_PAGE: usize = 100;

pub struct Dialog {
    source: Source,
    title: String,
    cfg: Config,
    duration_hint: Option<f64>,
    video_bytes: Option<u64>,
    model: usize,
    lang: usize,
    query: String,
    index: Option<Index>,
    hits: Vec<Hit>,
    page: usize,
    selected: Option<Hit>,
    job: Option<mpsc::Receiver<Finished>>,
    progress: Arc<Mutex<Progress>>,
    version: u64,
    before: u32,
    after: u32,
    error: String,
    cached: bool,
    processing_time: Option<std::time::Duration>,
    saved: Option<Clip>,
    retry: Option<Retry>,
    source_version: Option<SourceVersion>,
    preview: Option<Audio>,
    preview_error: &'static str,
}

impl Dialog {
    pub fn new(source: Source, title: String, cfg: &Config) -> Self {
        Self {
            source,
            title,
            cfg: cfg.clone(),
            duration_hint: None,
            video_bytes: None,
            model: 0,
            lang: 0,
            query: String::new(),
            index: None,
            hits: Vec::new(),
            page: 0,
            selected: None,
            job: None,
            progress: Default::default(),
            version: 0,
            before: cfg.pre,
            after: cfg.post,
            error: String::new(),
            cached: false,
            processing_time: None,
            saved: None,
            retry: None,
            source_version: None,
            preview: None,
            preview_error: "",
        }
    }

    pub fn with_download_info(mut self, duration: Option<f64>, video_bytes: Option<u64>) -> Self {
        self.duration_hint = duration.filter(|t| t.is_finite() && *t > 0.);
        self.video_bytes = video_bytes;
        self
    }

    fn audio_download_hint(&self) -> Option<String> {
        if self.source.local_file().is_some() { return None; }
        // Это пример при указанном битрейте, а не размер видеозаписи.
        // Если у сервиса нет отдельного звука, FFmpeg читает общий поток.
        let seconds = self.duration_hint.unwrap_or(3600.);
        let unit = if self.duration_hint.is_some() { "" } else { crate::t(" за час") };
        if matches!(self.source, Source::Twitch(_)) {
            let size = crate::app::download_size((seconds * 128_000. / 8.).ceil() as u64);
            return Some(crate::tf!("Если звук доступен отдельно, при 128 кбит/с это ≈ {size}{unit}. Иначе для распознавания придётся загрузить поток с видео."));
        }
        let size = crate::app::audio_size_example(seconds);
        Some(crate::tf!("Если текст ещё не готов, понадобится звук{unit} {size}. Без отдельной звуковой дорожки загрузка будет больше."))
    }

    pub fn test_run(&mut self,eng:&Engine) {
        self.model=0;
        self.start_recognition(eng);
    }

    pub fn test_search(&mut self, phrase: &str) {
        self.query.clear();
        self.query.push_str(phrase);
        self.refresh_query();
    }

    fn refresh_query(&mut self) {
        self.version = self.version.wrapping_add(1);
        self.hits = self.index.as_ref().map(|index| index.search(&self.query)).unwrap_or_default();
        self.selected = match self.hits.as_slice() {
            [hit] => Some(*hit),
            _ => None,
        };
        self.page = 0;
        self.saved = None;
        self.preview = None;
        self.preview_error = "";
    }

    pub(crate) fn processing(&self) -> bool { self.job.is_some() }

    pub(crate) fn needs_retry(&self) -> bool { self.retry.is_some() }

    pub(crate) fn suspend_preview(&mut self) { self.preview = None; }

    pub(crate) fn poll_background(&mut self) -> bool {
        let pending = self.processing();
        self.collect_job();
        // Keep a recovered file reachable. A completed search is interactive.
        self.needs_retry() || pending && !self.processing()
            && (!self.error.is_empty() || self.saved.is_none())
    }

    fn collect_job(&mut self) {
        let Some(job) = &self.job else { return };
        match job.try_recv() {
            Ok(Finished::Text(Ok((text, cached, version, elapsed)))) => {
                self.processing_time = (!cached).then_some(elapsed);
                self.source_version=Some(version);
                self.index = Some(Index::new(text));
                self.cached = cached;
                self.refresh_query();
            }
            Ok(Finished::Clip(Ok(outcome))) => match *outcome {
                Outcome::Added(clip) => {
                    self.retry = None;
                    self.saved = Some(clip);
                }
                Outcome::Pending(retry) => self.retry = Some(retry),
            },
            Ok(Finished::Text(Err(err)) | Finished::Clip(Err(err))) => {
                if err==STALE_SOURCE {self.index=None;self.source_version=None;self.refresh_query();}
                self.error=err;
            }
            Err(mpsc::TryRecvError::Disconnected) => self.error = crate::t("Обработка записи прервалась.").into(),
            Err(mpsc::TryRecvError::Empty) => return,
        };
        self.job = None;
    }

    fn start_recognition(&mut self, eng: &Engine) {
        let source = self.source.clone();
        let title=self.title.clone();
        let (quality, model) = (MODELS[self.model].0, MODELS[self.model].1);
        let lang = LANGS[self.lang].0;
        let progress = self.progress.clone();
        let (tx, rx) = mpsc::channel();
        self.error.clear();
        self.saved = None;
        self.job = Some(rx);
        *progress.lock().unwrap() = Progress::stage(crate::t("Проверяю, готова ли расшифровка…"), 0.0);
        eng.start(move |e| {
            let report = |step: Progress| {
                *progress.lock().unwrap() = step.clone();
                e.emit(Event::Progress(step));
            };
            let result=SourceVersion::capture(&source).and_then(|version| {
                let path=cache_path_for_id(&crate::storage::transcripts(),&version.key,model,lang);
                let started = std::time::Instant::now();
                let (text,cached)=prepare_verified(&e,&source,&version,quality,lang,&path,&report)?;
                let elapsed = started.elapsed();
                version.verify(&source)?;
                let info=catalog::Info::new(source.clone(),title).enrich(&e.stop);
                version.verify(&source)?;
                if let Err(err)=catalog::register_verified(&info,&version,model,lang,&text){
                    e.log(crate::tf!("Поиск по всем записям · {err}"));
                }
                Ok((text,cached,version,elapsed))
            });
            if let Err(err) = &result {
                e.log(crate::tf!("Поиск по тексту: {err}"));
            }
            let _ = tx.send(Finished::Text(result));
        });
    }

    fn start_clip(&mut self, eng: &Engine) {
        self.preview = None;
        self.preview_error = "";
        let (Some(index), Some(hit)) = (&self.index, self.selected) else { return };
        let Some(version)=self.source_version.clone() else { return; };
        let (t0, t1) = index.moment(hit);
        let total = index.transcript.duration;
        let window = clip_window(t0, t1, total, self.before, self.after);
        let source = self.source.clone();
        let title: String = index.transcript.words[hit.first..=hit.last].iter().map(|w| w.text.as_str())
            .collect::<Vec<_>>().join(" ").chars().take(80).collect();
        let cfg = self.cfg.clone();
        let progress = self.progress.clone();
        let (tx, rx) = mpsc::channel();
        self.error.clear();
        self.saved = None;
        self.job = Some(rx);
        *progress.lock().unwrap() = Progress::stage(crate::t("Открываю исходную запись…"), 0.0);
        eng.start(move |e| {
            let report = |name: String, ratio: f64| {
                *progress.lock().unwrap() = Progress::stage(&name, ratio);
                e.progress(name, ratio);
            };
            let result = save_search_clip(&e, &source, &version, &cfg, window, t0, &title, &report).and_then(|mut c| {
                version.verify(&source)?;
                c.rest.insert("recording_duration".into(), total.into());
                Ok(Retry::new(c).register(&e))
            });
            if let Err(err) = &result {
                e.log(crate::tf!("Клип из текста: {err}"));
            }
            let _ = tx.send(Finished::Clip(result.map(Box::new)));
        });
    }
}


impl Dialog {
    fn poll_preview(&mut self, ctx: &Context) {
        let Some(preview) = &self.preview else { return };
        match preview.pos() {
            Pos::NoTrack => self.preview_error = crate::t("В записи нет звука."),
            Pos::NoDevice => self.preview_error = crate::t("Устройство вывода звука недоступно."),
            Pos::Done(_) => (),
            Pos::Waiting | Pos::At(_) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
        }
        self.preview = None;
    }

    fn listen(&mut self, from: f64, duration: f64, ctx: &Context) {
        let was_playing = self.preview.take().is_some();
        self.preview_error = "";
        if was_playing { return; }
        let Some(path) = self.source.local_file() else { return };
        if self.source_version.as_ref().is_none_or(|v|v.verify(&self.source).is_err()) {
            self.index=None;
            self.source_version=None;
            self.refresh_query();
            self.error=STALE_SOURCE.into();
            return;
        }
        let volume = Arc::new(std::sync::atomic::AtomicU32::new(1.0_f32.to_bits()));
        self.preview = Some(Audio::start_under(path, from, duration, volume, false, 1.0));
        ctx.request_repaint();
    }

    /// Возвращает false, когда окно можно закрыть.
    pub fn show(&mut self, ctx: &Context, p: &Pal, eng: &Engine) -> bool {
        self.collect_job();
        self.poll_preview(ctx);
        let working = self.job.is_some();
        let available = !working && !eng.is_busy();
        let (mut recognize, mut cut, mut close, mut retry) = (false, false, false, false);
        let mut listen = None;
        let modal = egui::Modal::new(Id::unique("transcript"))
            .backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(22))
            .show(ctx, |ui| {
                let area = ui.ctx().content_rect().size();
                ui.set_width((area.x - 64.0).clamp(240.0, 620.0));
                w::title(ui, p, crate::t("Поиск по тексту записи"), w::T_TITLE);
                ui.add(egui::Label::new(RichText::new(&self.title).color(p.muted)).truncate()).on_hover_text(&self.title);
                ui.add_space(w::GAP_S);
                if self.index.is_none() {
                    ui.add_enabled_ui(available, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            w::label(ui, p, crate::t("Модель"), w::T_TEXT, false);
                            w::speech_picker(ui, p, "index_model", &mut self.model);
                            egui::ComboBox::from_id_salt("index_language").selected_text(crate::t(LANGS[self.lang].0))
                                .width(130.0).show_combo(ui, |ui| {
                                    for (i, (name, _)) in LANGS.iter().enumerate() {
                                        ui.fc_value(&mut self.lang, i, crate::t(name));
                                    }
                                });
                        });
                        w::wrap(ui, p, crate::t("Речь распознаётся на компьютере. Подготовленный текст сохранится для следующих поисков."), w::T_HINT, true);
                        if let Some(hint) = self.audio_download_hint() {
                            w::wrap(ui, p, hint, w::T_HINT, true);
                        }
                    });
                } else {
                    if self.cached {
                        w::label(ui, p, crate::t("Загружена сохранённая расшифровка"), w::T_HINT, true);
                    } else if let Some(elapsed) = self.processing_time {
                        w::label(ui, p, crate::tf!("{} · подготовка текста за {}", MODELS[self.model].0, subs::elapsed(elapsed)), w::T_HINT, true);
                    }
                    if w::input_ex(ui, p, &mut self.query, "Слово или фраза", f32::INFINITY, false, !working).changed() {
                        self.refresh_query();
                    }
                    let summary = if tokens(&self.query).is_empty() {
                        crate::t("Введи слово или фразу.").into()
                    } else {
                        crate::tf!("Найдено: {}", self.hits.len())
                    };
                    w::label(ui, p, summary, w::T_HINT, true);
                    if let Some(index) = &self.index {
                        if index.transcript.words.is_empty() {
                            w::wrap(ui, p, crate::t("У этой записи не удалось распознать речь."), w::T_HINT, true);
                        }
                        if !self.hits.is_empty() {
                            let first = self.page * RESULTS_PER_PAGE;
                            let last = (first + RESULTS_PER_PAGE).min(self.hits.len());
                            w::modal_scroll((area.y - 390.0).clamp(90.0, 300.0)).id_salt(("transcript_hits", self.version, self.page)).show(ui, |ui| {
                                    for &hit in &self.hits[first..last] {
                                        let active = self.selected == Some(hit);
                                        let label = hit_label(index, hit, p, ui);
                                        let row = egui::Frame::new().fill(if active { p.sel } else { p.field })
                                            .corner_radius(8).inner_margin(8).show(ui, |ui| {
                                                ui.set_width(ui.available_width());
                                                ui.horizontal(|ui| {
                                                    ui.label(RichText::new(subs::stamp(index.moment(hit).0)).strong().color(p.text));
                                                    ui.add(egui::Label::new(label).wrap());
                                                });
                                            });
                                        let response = ui.interact(row.response.rect, ui.scope_id().with(("hit", hit.first, hit.last)), egui::Sense::click());
                                        if response.hovered() && !working {
                                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                            if !active {
                                                ui.painter().rect_stroke(response.rect, 8, egui::Stroke::new(1.0, p.muted), egui::StrokeKind::Inside);
                                            }
                                        }
                                        if response.clicked() && !working
                                            && !active {
                                            self.selected = Some(hit);
                                            self.saved = None;
                                            self.preview = None;
                                            self.preview_error = "";
                                            }
                                    }
                                });
                        }
                    }
                    let pages = self.hits.len().div_ceil(RESULTS_PER_PAGE);
                    if pages > 1 {
                        ui.horizontal_wrapped(|ui| {
                            let back = !working && self.page > 0;
                            let forward = !working && self.page + 1 < pages;
                            let previous = w::button_dim(ui, p, "Предыдущая", Kind::Soft, back, true).clicked() && back;
                            w::label(ui, p, crate::tf!("{} из {pages}", self.page + 1), w::T_HINT, true);
                            let next = w::button_dim(ui, p, "Следующая", Kind::Soft, forward, true).clicked() && forward;
                            if previous || next {
                                self.page = if previous { self.page - 1 } else { self.page + 1 };
                                self.selected = None;
                                self.saved = None;
                                self.preview = None;
                                self.preview_error = "";
                            }
                        });
                    }

                    if let (Some(index), Some(hit)) = (&self.index, self.selected) {
                        ui.add_space(w::GAP_S);
                        ui.add_enabled_ui(available, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                w::label(ui, p, crate::t("До фразы"), w::T_TEXT, false);
                                crate::w::number(ui,egui::DragValue::new(&mut self.before).range(0..=120).suffix(crate::t(" с")));
                                w::label(ui, p, crate::t("После фразы"), w::T_TEXT, false);
                                crate::w::number(ui,egui::DragValue::new(&mut self.after).range(0..=120).suffix(crate::t(" с")));
                            });
                        });
                        let (a, b) = index.moment(hit);
                        let (start, length) = clip_window(a, b, index.transcript.duration, self.before, self.after);
                        ui.horizontal_wrapped(|ui| {
                            let mut range = crate::tf!("Отрезок {} — {}", subs::stamp(start), subs::stamp(start + length));
                            if self.source.local_file().is_none() {
                                if let Some(bytes) = self.video_bytes {
                                    let size = (bytes as f64 * (length / index.transcript.duration).min(1.)).ceil() as u64;
                                    range += &crate::tf!(" · загрузка ≈ {}", crate::app::download_size(size));
                                } else {
                                    range += crate::t(" · размер загрузки неизвестен");
                                }
                            }
                            w::label(ui, p, range, w::T_HINT, true);
                            if self.source.local_file().is_some() {
                                let label = if self.preview.is_some() { crate::t("Остановить звук") } else { crate::t("Прослушать фразу") };
                                if w::button_dim(ui, p, label, Kind::Soft, available, true).clicked() && available {
                                    let from = (a - 0.18).max(0.0);
                                    let to = (b + 0.18).min(index.transcript.duration);
                                    listen = Some((from, (to - from).max(0.1)));
                                }
                            }
                        });
                        if !self.preview_error.is_empty() {
                            w::wrap(ui, p, self.preview_error, w::T_HINT, true);
                        }
                    }
                }
                if !self.error.is_empty() {
                    ui.add(egui::Label::new(RichText::new(&self.error).color(p.danger)).wrap());
                }
                let mut downloading = false;
                if working {
                    let step = self.progress.lock().unwrap().clone();
                    downloading = step.download.is_some();
                    crate::transfer::ui::panel(ui, p, &step);
                    ctx.request_repaint_after(Duration::from_millis(120));
                } else if eng.is_busy() {
                    w::label(ui, p, crate::t("Дождись завершения текущей задачи."), w::T_HINT, true);
                }
                if self.saved.is_some() {
                    w::label(ui, p, crate::t("Клип сохранён."), w::T_HINT, true);
                }
                if let Some(item)=&self.retry {
                    retry=item.ui(ui,p,available);
                }
                ui.add_space(w::GAP_S);
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), w::CTL_H), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if working {
                        let stop = if downloading {
                            crate::transfer::ui::cancel(ui, p, eng.stopped())
                        } else {
                            w::button(ui, p, "Остановить", Kind::Soft).clicked()
                        };
                        if stop {
                            eng.cancel();
                        }
                        return;
                    }
                    if let Some(clip) = &self.saved {
                        if w::button(ui, p, "Открыть в редакторе", Kind::Accent).clicked() {
                            eng.emit(Event::OpenEditor(clip.clone()));
                            close = true;
                        }
                    } else if self.retry.is_none() && self.index.is_none() {
                        recognize = w::button_dim(ui, p, "Подготовить текст", Kind::Accent, available, false).clicked() && available;
                    } else if self.retry.is_none() {
                        let enabled = available && self.selected.is_some();
                        cut = w::button_dim(ui, p, "Вырезать клип", Kind::Accent, enabled, false).clicked() && enabled;
                    }
                    if w::button(ui, p, "Закрыть", Kind::Soft).clicked() {
                        close = true;
                    }
                });
            });
        if let Some((from, duration)) = listen {
            self.listen(from, duration, ctx);
        }
        if recognize {
            self.start_recognition(eng);
        }
        if cut {
            self.start_clip(eng);
        }
        if retry && let Some(item)=self.retry.clone() {
            let (tx,rx)=mpsc::channel();
            self.job=Some(rx);
            *self.progress.lock().unwrap()=Progress::stage(crate::t("Обновляю библиотеку"),0.);
            eng.start(move |e|{let _=tx.send(Finished::Clip(Ok(Box::new(item.register(&e)))));});
        }
        !(close || (!working && modal.should_close()))
    }
}

fn hit_label(index: &Index, hit: Hit, p: &Pal, ui: &egui::Ui) -> egui::text::LayoutJob {
    let words = &index.transcript.words;
    let left = hit.first.saturating_sub(4);
    let right = (hit.last + 5).min(words.len());
    let mut label = egui::text::LayoutJob::default();
    for (i, word) in words.iter().enumerate().take(right).skip(left) {
        let matched = (hit.first..=hit.last).contains(&i);
        let style = egui::TextFormat {
            font_id: if matched { w::fb(w::T_TEXT) } else { w::f(w::T_TEXT) },
            color: if matched { p.text } else { p.muted },
            ..Default::default()
        };
        let mut text: String = word.text.chars().take(200).collect();
        if i==left && left>0 {text.insert(0,'…');}
        if i+1==right && right<words.len() && !text.ends_with(['.','!','?','…']) {text.push('…');}
        label.append(&text, if i == left { 0.0 } else { ui.spacing().item_spacing.x * 0.65 }, style);
    }
    label
}


struct Temporary(PathBuf);

impl Temporary {
    fn new() -> Result<Self, String> {
        let root = store::tmp_dir();
        std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
        let path = root.join(format!("transcript-{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&path).map_err(|e| e.to_string())?;
        Ok(Self(path))
    }
}

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn cache_path(root: &Path, source: &Source, model: &str, language: &str) -> Result<PathBuf, String> {
    Ok(cache_path_for_id(root, &source.cache_id()?, model, language))
}

fn cache_path_for_id(root: &Path, identity: &str, model: &str, language: &str) -> PathBuf {
    let hash = Sha256::digest(format!("v1\0{identity}\0{model}\0{language}").as_bytes());
    root.join(format!("{hash:x}.json"))
}

fn valid_cache(text: &Transcript) -> bool {
    text.duration.is_finite() && text.duration > 0.0 && text.words.iter()
        .all(|w| w.t0.is_finite() && w.t1.is_finite() && w.t0 >= 0.0 && w.t1 >= w.t0 && w.t1 <= text.duration + 0.1)
}

fn audio_source(eng: &Engine, source: &Source, work: &Path, known_duration: Option<f64>, report: &dyn Fn(Progress)) -> Result<PathBuf, String> {
    if let Some(path) = source.local_file() {
        return Ok(path.into());
    }
    let update = |data| report(Progress::downloading(crate::t("Скачиваю звук записи…"), data, 0.05, 0.15));
    let path = match source {
        Source::Twitch(id) => {
            update(Default::default());
            let streams = crate::twitch::vod_streams(id, 480)?;
            let (url, rate, audio_only) = match streams.audio {
                Some(url) => (url, streams.audio_bps, true),
                None => (streams.video.ok_or(crate::t("У записи нет доступного потока."))?, streams.video_bps, false),
            };
            if eng.stopped() { return Err(crate::t("Распознавание остановлено.").into()); }
            // A missing hint must not prevent FFmpeg from opening a usable source.
            let known = known_duration.filter(|s| s.is_finite() && *s > 0.);
            let playlist = if known.is_some() && rate > 0 {
                None
            } else if crate::kick::is_vod(id) {
                crate::kick::playlist(&url).ok()
            } else {
                crate::twitch::read_playlist(&crate::twitch::agent(), &url).ok()
                    .and_then(|(code, text)| (code == 200).then_some(text))
            };
            if eng.stopped() { return Err(crate::t("Распознавание остановлено.").into()); }
            let seconds = playlist.as_deref().and_then(|text| crate::full_recording::closed_hls_duration(text).ok()).or(known);
            let meter = crate::transfer::hls::Meter::new(seconds, rate, playlist.as_deref(), audio_only);
            let path = work.join("audio.mka");
            copy_audio(eng, &url, &path, meter, &update)?;
            path
        }
        Source::YouTube(url) | Source::FileOrUrl(url) => {
            crate::extra::ensure_ytdlp(&|label| report(Progress::stage(label, 0.03)))?;
            crate::extra::yt_audio(url, work, &eng.stop, update)?
        }
    };
    report(Progress::stage(crate::t("Проверяю звуковую дорожку…"), 0.2));
    Ok(path)
}

pub(crate) fn copy_audio(eng: &Engine, url: &str, path: &Path, mut meter: crate::transfer::hls::Meter,
              update: &dyn Fn(crate::transfer::Download)) -> Result<(), String> {
    update(meter.sample(0., None));
    let args = ["-rw_timeout", crate::ff::RW_TIMEOUT, "-user_agent", crate::ff::UA,
        "-i", url, "-map", "0:a:0", "-vn", "-c:a", "copy", &path.to_string_lossy()];
    let result = crate::ff::run_transfer(&args, &eng.stop, Duration::from_secs(8 * 60 * 60),
        &mut |seconds, size| update(meter.sample(seconds, size)));
    if !crate::ff::ok(&result) {
        return Err(crate::ff::err_text(&result));
    }
    Ok(())
}

#[cfg(test)]
fn prepare(eng: &Engine, source: &Source, quality: &str, lang: &str, cache: &Path, report: &dyn Fn(String, f64)) -> Result<(Transcript, bool), String> {
    prepare_verified(eng, source, &SourceVersion::capture(source)?, quality, lang, cache, &|step| report(step.line(), step.overall.into()))
}

fn prepare_verified(eng: &Engine, source: &Source, version:&SourceVersion, quality: &str, lang: &str, cache: &Path, update: &dyn Fn(Progress)) -> Result<(Transcript, bool), String> {
    let report = |label:String, f| update(Progress::stage(label, f));
    version.verify(source)?;
    if let Some(text) = store::read_json::<Transcript>(cache).filter(valid_cache) {
        report(crate::t("Расшифровка найдена").into(), 1.0);
        return Ok((text, true));
    }
    if eng.stopped() {
        return Err(crate::t("Распознавание остановлено.").into());
    }
    crate::ff::ensure_ffmpeg(&|label| report(label, 0.02))?;
    let work = Temporary::new()?;
    let path = audio_source(eng, source, &work.0, None, update)?;
    let path = path.to_string_lossy();
    let (duration, _, has_audio) = crate::ff::probe(&path);
    if !has_audio {
        return Err(crate::t("В записи нет звуковой дорожки.").into());
    }
    if !duration.is_finite() || duration < 0.05 {
        return Err(crate::t("Не удалось определить длительность записи.").into());
    }

    let words = subs::transcribe_range(&path,0.0,duration,quality,lang,&eng.stop,&|msg,progress|{
        report(msg,0.205+0.785*progress);
    })?.into_iter().map(Word::from).collect();
    let text = Transcript { duration, words };
    version.verify(source)?;
    if let Some(dir) = cache.parent() {
        match std::fs::create_dir_all(dir).and_then(|_| store::write_json(cache, &text)) {
            Ok(()) => crate::storage::remember(cache),
            Err(err) => eng.log(crate::tf!("Расшифровка готова, кэш не записан: {err}")),
        }
    }
    report(crate::t("Расшифровка готова").into(), 1.0);
    Ok((text, false))
}

fn clip_window(t0: f64, t1: f64, duration: f64, before: u32, after: u32) -> (f64, f64) {
    let start = (t0 - f64::from(before)).clamp(0.0, (duration - 0.05).max(0.0));
    let end = (t1 + f64::from(after)).clamp((start + 0.05).min(duration), duration);
    (start, end - start)
}

fn save_search_clip(
    eng: &Engine, source: &Source, version:&SourceVersion, cfg: &Config, window: (f64, f64), moment: f64, title: &str,
    report: &dyn Fn(String, f64),
) -> Result<Clip, String> {
    save_labeled_clip(eng,source,version,cfg,window,moment,title,"Поиск по тексту",None,report)
}

fn save_labeled_clip(eng:&Engine,source:&Source,version:&SourceVersion,cfg:&Config,window:(f64,f64),moment:f64,title:&str,
    origin:&str, track: Option<usize>, report:&dyn Fn(String,f64))->Result<Clip,String>{
    let (start, length) = window;
    let track = track.filter(|_| source.local_file().is_some());
    let (files, src, duration) = render_verified(eng, source, version, cfg, window, origin, true, track, report)?;
    let title = title.trim().to_owned();
    let mut clip = Clip {
        id: format!("{:016x}", rand::random::<u64>()),
        files,
        src,
        source: origin.into(),
        title: title.clone(),
        desc: title,
        duration,
        url: source.page(),
        rest: serde_json::Map::from_iter([
            ("source_offset".into(), start.into()),
            ("source_length".into(), length.into()),
            ("recording_quality".into(), cfg.quality.into()),
            ("source_path".into(), source.local_file().unwrap_or_default().into()),
            ("moment_offset".into(), (moment as u64).into()),
            ("moment_trigger".into(), origin.into()),
            ("movie".into(), (source.home() == "Фильмы").into()),
            ("home".into(), source.home().into()),
        ]),
        ..Default::default()
    };
    if source.local_file().is_some() {
        clip.remember_recording(&store::RecordingVersion::from_cache_id(&version.key));
    }
    clip.remember_source_audio(track);
    claim_search_outputs(&mut clip)?;

    report(crate::t("Добавляю видео в библиотеку").into(), 0.99);
    Ok(clip)
}

fn claim_search_outputs(clip:&mut Clip)->Result<(),String> {
    let files=clip.files.clone();
    let src=clip.src.clone();
    for file in files.iter().chain(std::iter::once(&src)) {
        clip.claim_created_file(Path::new(file)).map_err(|e|e.to_string())?;
    }
    for file in files {
        let path=Path::new(&file).with_extension("txt");
        if crate::store::write_description(&path,&clip.desc).is_ok() {
            clip.claim_created_file(&path).map_err(|e|e.to_string())?;
        }
    }
    Ok(())
}

#[test]
fn remove_transcript_files_preserves_input_and_existing_notes() {
    let dir=crate::live::SessionDir::new("search-owned").unwrap();
    let path=|name:&str|dir.0.join(name);
    for name in ["input.mp4","v.mp4","h.mp4","v.txt"] { std::fs::write(path(name),b"test").unwrap(); }
    let mut c=Clip{files:vec![path("v.mp4").display().to_string(),path("h.mp4").display().to_string()],
        src:path("h.mp4").display().to_string(),desc:"notes".into(),..Default::default()};
    c.rest.insert("source_path".into(),path("input.mp4").display().to_string().into());
    claim_search_outputs(&mut c).unwrap();
    crate::app::remove_clip_files(&c, |_|false);
    assert!(path("input.mp4").exists() && path("v.txt").exists());
    for name in ["v.mp4","h.mp4","h.txt"] { assert!(!path(name).exists()); }
}

/// Экспорт из исходной записи. Горизонтальный исходник остаётся доступен редактору.
pub(crate) fn render_section(
    eng: &Engine, source: &Source, cfg: &Config, window: (f64, f64), folder: &str,
    require_full_range: bool, track: Option<usize>, report: &dyn Fn(String, f64),
) -> Result<(Vec<String>, String, f64), String> {
    let version=SourceVersion::capture(source)?;
    render_verified(eng,source,&version,cfg,window,folder,require_full_range,track,report)
}

fn render_verified(
    eng:&Engine, source:&Source, version:&SourceVersion, cfg:&Config, window:(f64,f64), folder:&str,
    require_full_range:bool, track: Option<usize>, report:&dyn Fn(String,f64),
) -> Result<(Vec<String>,String,f64),String> {
    version.verify(source)?;
    let (start, length) = window;
    if !start.is_finite() || start < 0. || !length.is_finite() || length<=0. {
        return Err(crate::t("Проверь границы отрезка.").into());
    }
    crate::ff::ensure_ffmpeg(&|stage| report(stage, 0.01))?;
    let work = Temporary::new()?;
    let (media, trim_start) = if let Some(path) = source.local_file() {
        (path.to_string(), start)
    } else {
        match source {
            Source::Twitch(id) => {
                let (video, _) = crate::twitch::vod_urls(id, cfg.quality)?;
                (video.ok_or(crate::t("У записи нет доступного видео."))?, start)
            }
            Source::YouTube(url) | Source::FileOrUrl(url) => {
                report(crate::t("Скачиваю выбранный отрезок…").into(), 0.05);
                let path = crate::extra::cut_url(url, start, length, &work.0.join("moment.mp4"), cfg.quality, &eng.stop, true)?;
                (path.to_string_lossy().into_owned(), 0.0)
            }
        }
    };
    let vertical = matches!(cfg.format.as_str(), "vertical" | "both");
    let horiz = work.0.join("source.mp4");
    let vert = work.0.join("source_9x16.mp4");
    let mut gpu = cfg.gpu_encode;
    version.verify(source)?;
    crate::ff::slice_exact_on_track(&media, (trim_start, length), &horiz, vertical.then_some((&vert, cfg.vertical_mode.as_str())),
        &mut gpu, &eng.stop, track.filter(|_| source.local_file().is_some()),
        |v| report(crate::t("Сохраняю выбранный клип…").into(), 0.28 + 0.69 * v))?;
    if eng.stopped() {
        return Err(crate::t("Сохранение клипа остановлено.").into());
    }
    let duration = crate::ff::video_duration_hint(&horiz.to_string_lossy())
        .unwrap_or_else(|| crate::ff::media_duration(&horiz.to_string_lossy()));
    if !duration.is_finite() || duration <= 0.0 {
        return Err(crate::t("У сохранённого клипа нет кадров видео.").into());
    }
    let tolerance=(length*0.1).clamp(1.0/30.0,0.30);
    if require_full_range && duration + tolerance < length {
        return Err(crate::t("Исходная запись оказалась короче выбранного отрезка. Проверь её длительность.").into());
    }
    if vertical && require_full_range {
        let output=crate::ff::video_duration_hint(&vert.to_string_lossy())
            .unwrap_or_else(||crate::ff::media_duration(&vert.to_string_lossy()));
        if !output.is_finite() || output<=0. || output+tolerance<length {
            return Err(crate::t("Вертикальная версия оказалась короче выбранного отрезка.").into());
        }
    }
    version.verify(source)?;
    let tag = format!("{}_{:08x}", chrono::Local::now().format("%Y%m%d_%H%M%S"), rand::random::<u32>());
    let base = Engine::output_base(cfg, "Нарезки", folder, &tag);
    let horiz_out = if cfg.format == "vertical" {
        let originals = base.parent().unwrap_or(Path::new(".")).join("исходники");
        std::fs::create_dir_all(&originals).map_err(|e| e.to_string())?;
        originals.join(Path::new(&base).with_extension("mp4").file_name().ok_or(crate::t("У файла нет имени."))?)
    } else {
        base.with_extension("mp4")
    };
    let vert_out = base.with_file_name(format!("{}_9x16.mp4", base.file_name().unwrap_or_default().to_string_lossy()));
    let mut targets = vec![(&horiz, &horiz_out)];
    if vertical {
        targets.push((&vert, &vert_out));
    }
    // Stage both variants beside their destinations. A cancellation or a
    // replaced source never publishes an incomplete file under the final name.
    let mut staged = Vec::new();
    for (from, to) in targets {
        let temp=stage_clip(from,to,eng).map_err(|e|store::disk_hint(&e))?;
        staged.push((temp,to));
    }
    let mut written = Vec::<store::OwnedMedia>::new();
    for (temp,to) in staged {
        let result=version.verify(source).and_then(|_|{
            if eng.stopped() {return Err(crate::t("Сохранение клипа остановлено.").into());}
            temp.publish_new(to).map_err(|e|store::disk_hint(&e))
        });
        if let Err(err)=result {
            for output in written {
                let _=output.remove_owned();
            }
            return Err(err);
        }
        if let Ok(item)=store::OwnedMedia::inspect(to) {written.push(item);}
    }
    let src = horiz_out.to_string_lossy().into_owned();
    let mut files = Vec::new();
    if vertical {
        files.push(vert_out.to_string_lossy().into_owned());
    }
    if cfg.format != "vertical" {
        files.push(src.clone());
    }
    Ok((files, src, duration))
}

fn stage_clip(from: &Path,to:&Path,eng:&Engine)->std::io::Result<store::PendingFile>{
    use std::io::{Read,Write};
    let mut input = std::fs::File::open(from)?;
    let (tmp,mut output)=store::PendingFile::create(to,"clip")?;
    let mut buffer=vec![0u8;1024*1024];
    loop {
        if eng.stopped(){return Err(std::io::Error::from(std::io::ErrorKind::Interrupted));}
        let n=input.read(&mut buffer)?;
        if n==0{break;}
        output.write_all(&buffer[..n])?;
    }
    output.sync_all()?;
    Ok(tmp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires FFmpeg, a local speech model and FC_TRANSCRIPT_FIXTURE"]
    fn local_video_speech_search_cache_and_clip() {
        let media = PathBuf::from(std::env::var_os("FC_TRANSCRIPT_FIXTURE")
            .expect("Set FC_TRANSCRIPT_FIXTURE to a video with audible speech"));
        assert!(media.is_file(), "Fixture not found: {}", media.display());
        let phrase = std::env::var("FC_TRANSCRIPT_PHRASE").unwrap_or_else(|_| "красный автомобиль".into());
        let language = std::env::var("FC_TRANSCRIPT_LANG").unwrap_or_else(|_| "ru".into());
        let quality = std::env::var("FC_TRANSCRIPT_MODEL").unwrap_or_else(|_| MODELS[0].0.into());
        let lang = LANGS.iter().find(|lang| language == lang.0 || language == lang.1)
            .expect("FC_TRANSCRIPT_LANG must be ru, en, uk or auto").0;
        let model = MODELS.iter().find(|m| m.0 == subs::model_name(&quality))
            .expect("FC_TRANSCRIPT_MODEL must be TinyASR or Whisper").1;
        assert!(subs::ready(&quality), "Install the local speech model and tool before running this test");
        assert!(crate::ff::ffmpeg().is_some(), "FFmpeg must be installed before the test");

        let work = Temporary::new().unwrap();
        let cfg = Config {
            out_dir: work.0.to_string_lossy().into_owned(),
            format: "horizontal".into(),
            gpu_encode: false,
            ..Default::default()
        };
        let store = Arc::new(Mutex::new(store::Store { cfg: cfg.clone(), clips: Vec::new() }));
        let eng = Engine::new(store, crossbeam_channel::unbounded().0);
        let source = Source::FileOrUrl(media.to_string_lossy().into_owned());
        let cache = cache_path(&work.0.join("cache"), &source, model, lang).unwrap();
        let report = |stage: String, progress: f64| eprintln!("{progress:.2} {stage}");
        let (text, cached) = prepare(&eng, &source, &quality, lang, &cache, &report).unwrap();
        assert!(!cached && cache.is_file());
        assert!(valid_cache(&text));

        let (saved, cached) = prepare(&eng, &source, &quality, lang, &cache, &report).unwrap();
        assert!(cached);
        assert!((text.duration - saved.duration).abs() < 1e-8);
        assert_eq!(text.words.len(), saved.words.len());
        for (original, loaded) in text.words.iter().zip(&saved.words) {
            assert_eq!(original.text, loaded.text);
            assert!((original.t0 - loaded.t0).abs() < 1e-8);
            assert!((original.t1 - loaded.t1).abs() < 1e-8);
        }

        let index = Index::new(saved);
        let found = index.search(&phrase);
        assert!(!found.is_empty(), "could not find {phrase:?} in {:?}", index.transcript.words);
        let (begin, end) = index.moment(found[0]);
        assert!(begin >= 0.0 && begin < end && end <= index.transcript.duration + 0.1);
        let window = clip_window(begin, end, index.transcript.duration, 1, 1);
        let clip = save_search_clip(&eng, &source, &SourceVersion::capture(&source).unwrap(), &cfg, window, begin, &phrase, &report).unwrap();
        assert_eq!(clip.title, phrase);
        assert_eq!(clip.rest["source_offset"].as_f64(), Some(window.0));
        assert_eq!(clip.rest["moment_offset"].as_u64(), Some(begin as u64));
        let path = clip.file().expect("exported clip");
        let (duration, _, has_audio) = crate::ff::probe(path);
        assert!(has_audio);
        assert!((duration - window.1).abs() < 0.13, "clip duration={duration}, expected={}", window.1);
    }
    fn index() -> Index {
        Index::new(Transcript {
            duration: 10.0,
            words: ["Ну,", "всё,", "запись", "готова.", "Запись!"].into_iter().enumerate()
                .map(|(i, text)| Word { t0: i as f64, t1: i as f64 + 0.5, text: text.into() }).collect(),
        })
    }

    #[test]
    fn word_and_phrase_search_with_punctuation_and_yo() {
        let index = index();
        assert_eq!(index.search("ВСЕ запись"), vec![Hit { first: 1, last: 2 }]);
        assert_eq!(index.search("запись").len(), 2);
        assert!(index.search("пис").is_empty());
        assert!(index.search("??").is_empty());
        assert_eq!(index.moment(Hit { first: 1, last: 2 }), (1.0, 2.5));
    }

    #[test]
    fn search_keeps_matches_beyond_the_first_result_page() {
        let matches = 2 * RESULTS_PER_PAGE + 1;
        let index = Index::new(Transcript {
            duration: matches as f64,
            words: (0..matches).map(|i| Word { text: "клип".into(), t0: i as f64, t1: i as f64 + 0.5 }).collect(),
        });
        let hits = index.search("клип");
        assert_eq!(hits.len(), matches);
        assert_eq!(index.moment(hits[matches - 1]).0, (matches - 1) as f64);
    }

    #[test]
    fn clip_window_respects_start_and_end_of_recording() {
        assert_eq!(clip_window(1.0, 2.0, 10.0, 3, 5), (0.0, 7.0));
        assert_eq!(clip_window(7.5, 9.0, 10.0, 3, 5), (4.5, 5.5));
        assert_eq!(clip_window(5.0, 6.0, 10.0, 0, 0), (5.0, 1.0));
    }

    #[test]
    fn uploading_the_same_youtube_url_in_two_forms_reuses_the_identity() {
        let long = Source::YouTube("https://www.youtube.com/watch?v=abcdefghijk".into());
        let short = Source::YouTube("https://youtu.be/abcdefghijk".into());
        assert_eq!(long.cache_id().unwrap(), short.cache_id().unwrap());
    }
}

