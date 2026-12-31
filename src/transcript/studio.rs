//! Native recording workspace. Each background operation has its own cancellation
//! token. Switching panels or minimizing this window does not stop indexing.
use super::{
    LANGS, MODELS, Outcome, Retry, Source, SourceVersion,
    catalog::{self, Control, Entry, Info, Query, Results, State},
    heat::{self, Map},
};
use crate::{
    engine::{Engine, Event, RecordingSource},
    live::marks::{self, Mark},
    twitch,
    w::{self, GlassCombo as _, GlassUi as _, Kind, Pal},
};
use egui::{Context, Id, RichText, Ui};
use std::sync::{Arc, atomic::Ordering};
use std::time::Duration;

#[path = "studio_panels.rs"]
mod panels;

const HEAT: usize = 0;
const SEARCH: usize = 1;
const INDEX: usize = 2;
const MARKS: usize = 3;
const TABS: [&str; 4] = ["Тепловая карта", "Поиск", "Расшифровки", "Метки чата"];
enum Done {
    Catalog(Vec<Entry>, String),
    Results(Results),
    Map(heat::Analysis, Option<heat::Media>, f64, u32, u32),
    Media(heat::Media, f64, bool),
    Clip(Outcome, bool),
    Marks(Vec<Mark>),
}
struct Work {
    control: Arc<Control>,
    receiver: crossbeam_channel::Receiver<Result<Done, String>>,
    pausable: bool,
}
impl Work {
    fn request_stop(&self) {
        self.control.stop.store(true, Ordering::Release);
        self.control.pause.store(false, Ordering::Release);
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        self.request_stop();
    }
}
struct Cut {
    info: Info,
    version: SourceVersion,
    duration: f64,
    at: f64,
    start: f64,
    end: f64,
    score: i32,
    why: String,
    viewers: u32,
    origin: &'static str,
    title: String,
}
impl Cut {
    fn from_hit(hit: &catalog::Found, before: u32, after: u32) -> Self {
        let (start, len) = super::clip_window(hit.t0, hit.t1, hit.duration, before, after);
        Self {
            info: hit.info.clone(),
            version: hit.version.clone(),
            duration: hit.duration,
            at: hit.t0,
            start,
            end: start + len,
            score: 0,
            why: String::new(),
            viewers: 0,
            origin: "Поиск по тексту",
            title: hit.matched.chars().take(100).collect(),
        }
    }
    fn from_map(map: &Map) -> Self {
        let (score, why, viewers) = map.rating();
        Self {
            info: map.info.clone(),
            version: map.version.clone(),
            duration: map.duration,
            at: map.pos.clamp(map.start, map.end),
            start: map.start,
            end: map.end,
            score,
            why,
            viewers,
            origin: if map.analyzed {
                "Карта активности"
            } else {
                "Поиск по тексту"
            },
            title: format!("{} · {}", map.info.title, heat::timestamp(map.start)),
        }
    }
}

#[derive(Default)]
pub struct Studio {
    pub open: bool,
    tab: usize,
    work: Option<Work>,
    status: String,
    error: String,
    map: Option<Map>,
    results: Results,
    query: Query,
    entries: Vec<Entry>,
    marks: Vec<Mark>,
    retry: Vec<(Retry, bool)>,
    pending: Vec<Info>,
    known: Vec<Info>,
    language: usize,
    model: usize,
    fields: Option<(u32, u32)>,
    index_meta: Option<usize>,
}
impl Studio {
    pub(crate) fn paused(&self) -> bool {
        self.work.as_ref().is_some_and(|job| job.control.pause.load(Ordering::Acquire))
    }
    pub(crate) fn suspend_preview(&mut self) {
        if let Some(view) = self.map.as_mut() { view.unload(); }
    }
    pub(crate) fn background_poll(&mut self, ctx: &Context, eng: &Engine) -> bool {
        if !self.active() { return false; }
        self.poll(ctx, eng, false);
        !self.active() && (!self.error.is_empty() || self.open)
    }
    pub(crate) fn active(&self) -> bool {
        self.work.is_some()
    }
    pub(crate) fn download_title(&self) -> Option<String> {
        let step = self.work.as_ref()?.control.progress.lock().unwrap();
        step.download.map(|_|step.label.clone())
    }
    /// Called repeatedly while closing. The completion message is sent after
    /// the worker has finished writing files, including cancellation cleanup.
    pub(crate) fn prepare_close(&mut self, ctx: &Context, eng: &Engine) -> bool {
        self.close();
        if let Some(work) = &self.work {
            work.request_stop();
            self.poll(ctx, eng, true);
        }
        !self.active()
    }
    fn start(
        &mut self,
        engine: &Engine,
        label: &str,
        pausable: bool,
        run: impl FnOnce(&Engine, &Control) -> Result<Done, String> + Send + 'static,
    ) {
        if self.work.is_some() {
            return;
        }
        self.status.clear();
        self.error.clear();
        let control = Arc::new(Control::default());
        control.report(label.into(), 0.);
        let (tx, receiver) = crossbeam_channel::bounded(1);
        let mut local = engine.clone();
        local.stop = control.stop.clone();
        self.work = Some(Work {
            control: control.clone(),
            receiver,
            pausable,
        });
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            let result = run(&local, &control);
            if matches!(&result, Ok(Done::Map(..))) && !local.stopped() {
                crate::logo::milestones::analyzed(started.elapsed());
            }
            let _ = tx.send(result);
        });
    }
    fn poll(&mut self, ctx: &Context, eng: &Engine, closing: bool) {
        let Some(work) = self.work.as_ref() else {
            return;
        };
        let result = match work.receiver.try_recv() {
            Ok(answer) => answer,
            Err(crossbeam_channel::TryRecvError::Disconnected) => Err(crate::t("Обработка прервана.").into()),
            Err(crossbeam_channel::TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(150));
                return;
            }
        };
        self.work = None;
        match result {
            Err(e) => self.error = crate::diagnostics::redact(&e),
            Ok(Done::Catalog(entries, status)) => {
                self.entries = entries;
                self.index_meta = None;
                self.status = status;
                self.pending.retain(|info| {
                    !self
                        .entries
                        .iter()
                        .any(|e| e.info.source == info.source && e.state == State::Ready)
                });
            }
            Ok(Done::Results(results)) => {
                self.results = results;
            }
            Ok(Done::Map(data, media, at, before, after)) => {
                let mut map = Map::from_analysis(data, at, before, after);
                if self.open
                    && self.tab == HEAT
                    && let Some(media) = media
                    && let Err(error) = map.set_media(media, at, false) {
                    self.error = error;
                    }
                self.map = Some(map);
            }
            Ok(Done::Media(media, at, play)) => {
                if self.open
                    && self.tab == HEAT
                    && let Some(view) = self.map.as_mut()
                    && let Err(error) = view.set_media(media, at, play && !crate::performance::in_tray()) {
                    self.error = error;
                    }
            }
            Ok(Done::Clip(Outcome::Pending(item), edit)) => {
                self.retry.push((item, edit));
                self.error=crate::t("Видео готово, но запись в библиотеку не удалась. Повтори запись в окне поиска или карты.").into();
            }
            Ok(Done::Clip(Outcome::Added(clip), edit)) => {
                self.status = crate::t("Клип сохранён в библиотеке.").into();
                if edit && !closing {
                    self.close();
                    eng.emit(Event::OpenEditor(clip));
                }
            }
            Ok(Done::Marks(marks)) => self.marks = marks,
        }
        if !self.open && !self.error.is_empty() {
            eng.emit(Event::Say(self.error.clone()));
        }
    }
    fn close(&mut self) {
        if let Some(view) = self.map.as_mut() {
            view.unload();
        }
        self.open = false;
    }
    fn add(&mut self, item: Info) {
        if !self.pending.iter().any(|e| e.source == item.source) {
            self.pending.push(item);
        }
    }
    fn inspect(&mut self, engine: &Engine) {
        let known = self.known.clone();
        self.start(
            engine,
            crate::t("Проверяю сохранённые расшифровки"),
            true,
            move |e, task| {
                catalog::recover(known_sources(e, known), task);
                task.wait()?;
                let (entries, status) = catalog::inspect(task)?;
                Ok(Done::Catalog(entries, status))
            },
        );
    }
    fn find(&mut self, eng: &Engine, page: usize) {
        if self.work.is_some() {
            return;
        }
        self.query.page = page;
        let query = self.query.clone();
        let known = self.known.clone();
        self.results = Default::default();
        self.start(
            eng,
            crate::t("Ищу по расшифровкам"),
            true,
            move |e, task| {
                catalog::recover(known_sources(e, known), task);
                Ok(Done::Results(catalog::search(&query, task)?))
            },
        );
    }
    fn index(&mut self, eng: &Engine, sources: Vec<Info>) {
        let (model, lang) = (self.model, self.language);
        self.start(
            eng,
            crate::t("Подготавливаю расшифровки"),
            true,
            move |engine, task| {
                let label = catalog::index(engine, sources, model, lang, task)?;
                let (entries, status) = catalog::inspect(task)?;
                Ok(Done::Catalog(
                    entries,
                    if status.is_empty() {
                        label
                    } else {
                        format!("{label} · {status}")
                    },
                ))
            },
        );
    }
    fn change(&mut self, eng: &Engine, entry: Entry) {
        self.start(
            eng,
            crate::t("Обновляю расшифровки"),
            true,
            move |_, task| {
                catalog::check_date(&entry.info.date,crate::t("Дата записи"))?;
                entry.save()?;
                Ok(Done::Catalog(
                    catalog::inspect(task)?.0,
                    crate::t("Настройки записи сохранены.").into(),
                ))
            },
        );
        self.results = Default::default();
    }
    fn analyze(&mut self, eng: &Engine, info: Info, force: bool, at: f64) {
        if self.work.is_some() {
            self.open = true;
            return;
        }
        self.open = true;
        self.tab = HEAT;
        if let Some(old) = self.map.as_mut() {
            old.unload();
        }
        if self
            .map
            .as_ref()
            .is_some_and(|map| map.info.source != info.source || map.info.analysis_track != info.analysis_track)
        {
            self.map = None;
        }
        let cfg = eng.cfg();
        self.start(
            eng,
            crate::t("Открываю карту активности"),
            false,
            move |engine, task| {
                let data = heat::analyze(engine, info, force, task)?;
                let media = if data.info.source.local_file().is_some() {
                    let media =
                        heat::media(engine, &data.info, &data.version, 0., data.duration, task);
                    task.wait()?;
                    data.version.verify(&data.info.source)?;
                    media.ok()
                } else {
                    None
                };
                Ok(Done::Map(data, media, at, cfg.pre, cfg.post))
            },
        );
    }
    fn seek(&mut self, eng: &Engine, at: f64, play: bool) {
        let Some(view) = self.map.as_mut() else {
            return;
        };
        match view.seek(at, play) {
            Ok(true) => return,
            Err(error) => {
                self.error = error;
                return;
            }
            Ok(false) => {}
        }
        let info = view.info.clone();
        let version = view.version.clone();
        let at = view.pos;
        let until = view.play_until(at).min(at + 45.);
        self.start(
            eng,
            crate::t("Подготавливаю видео"),
            false,
            move |engine, task| {
                let media = heat::media(engine, &info, &version, at, until, task)?;
                Ok(Done::Media(media, at, play))
            },
        );
    }
    fn play(&mut self, eng: &Engine, cut: Cut) {
        self.map = Some(Map::empty(
            cut.info,
            cut.version,
            cut.duration,
            cut.at,
            cut.start,
            cut.end,
        ));
        self.tab = HEAT;
        self.seek(eng, (cut.at - 1.5).max(cut.start), true);
    }
    fn export(&mut self, eng: &Engine, cut: Cut, edit: bool) {
        if let Some(map) = self.map.as_mut() {
            map.stop();
        }
        self.start(
            eng,
            crate::t("Сохраняю выбранный отрезок"),
            false,
            move |engine, task| {
                task.wait()?;
                let cfg = engine.cfg();
                let mut c = super::save_labeled_clip(
                    engine,
                    &cut.info.source,
                    &cut.version,
                    &cfg,
                    (cut.start, cut.end - cut.start),
                    cut.at,
                    &cut.title,
                    cut.origin,
                    cut.info.analysis_track,
                    &|label, p| task.report(label, p),
                )?;
                c.login = cut.info.streamer;
                c.score = cut.score;
                c.why = cut.why;
                c.rest
                    .insert("recording_duration".into(), cut.duration.into());
                if cut.viewers > 0 {
                    c.rest.insert("viewer_mark".into(), true.into());
                    c.rest.insert("viewer_votes".into(), cut.viewers.into());
                }
                cut.version.verify(&cut.info.source)?;
                Ok(Done::Clip(Retry::new(c).register(engine), edit))
            },
        );
    }
    fn load_marks(&mut self, engine: &Engine) {
        self.start(
            engine,
            crate::t("Проверяю отметки зрителей"),
            false,
            |_, _| Ok(Done::Marks(marks::all())),
        );
    }
    fn locate_mark(&mut self, eng: &Engine, mark: Mark) {
        if let Some(old) = self.map.as_mut() {
            old.unload();
        }
        self.tab = HEAT;
        self.map = None;
        self.start(
            eng,
            crate::t("Сопоставляю метку с записью"),
            false,
            move |engine, task| {
                let (info, at) = resolve_mark(&mark, task)?;
                let data = heat::analyze(engine, info, false, task)?;
                if at >= data.duration {
                    return Err(crate::t("Метка за пределами доступной записи.").into());
                }
                Ok(Done::Map(data, None, at, mark.before, mark.after))
            },
        );
    }
    fn switch(&mut self, eng: &Engine, tab: usize) {
        self.open = true;
        if self.work.is_some() {
            return;
        }
        if let Some(old) = self.map.as_mut() {
            old.stop();
        }
        self.tab = tab;
        self.status.clear();
        self.error.clear();
        match tab {
            INDEX => self.inspect(eng),
            MARKS => self.load_marks(eng),
            SEARCH if !self.query.text.trim().is_empty() => self.find(eng, 0),
            _ => (),
        }
    }
    pub(crate) fn open_marks(&mut self, eng: &Engine) {
        self.switch(eng, MARKS);
    }
    pub fn marks_button(&mut self, ui: &mut Ui, p: &Pal, eng: &Engine) {
        if w::button(ui, p, "Метки чата", Kind::Soft)
            .on_hover_text(crate::t("Команды зрителей, сохранившие отметку или клип"))
            .clicked()
        {
            self.open_marks(eng);
        }
    }
    pub fn bar(&mut self, ui: &mut Ui, p: &Pal, eng: &Engine, vods: &[twitch::Vod]) {
        let mut submit = false;
        let mut index = false;
        let wide = ui.available_width() > 550.;
        let r = w::input_row(
            ui,
            p,
            &mut self.query.text,
            "Фраза во всех записях",
            |ui| {
                submit = w::button(ui, p, "Поиск", Kind::Soft).clicked();
                if wide {
                    index = w::button(ui, p, "Расшифровки", Kind::Soft)
                        .on_hover_text(crate::t("Добавить файлы и подготовить речь для поиска по всем записям"))
                        .clicked();
                }
            },
        );
        if !wide {
            index = w::button(ui, p, "Расшифровки", Kind::Soft)
                        .on_hover_text(crate::t("Добавить файлы и подготовить речь для поиска по всем записям"))
                        .clicked();
        }
        if submit || index || r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.known = vods.iter().map(Info::from_vod).collect();
            self.switch(eng, if index { INDEX } else { SEARCH });
        }
        if !self.open
            && let Some(work) = self.work.as_ref()
        {
            let step = work.control.progress.lock().unwrap().clone();
            self.open = if let Some(data) = step.download {
                crate::transfer::ui::collapsed(ui, p, &step.label, data)
            } else {
                ui.link(format!("{:.0}% · {}", step.overall * 100., step.label)).clicked()
            };
        }
        if !self.open
            && !self.retry.is_empty()
            && ui
                .link(crate::tf!("Ждут записи в библиотеку · {}", self.retry.len()))
                .clicked()
        {
            self.open = true;
        }
    }
    pub fn open_vod(&mut self, eng: &Engine, v: &twitch::Vod) {
        self.analyze(eng, Info::from_vod(v), false, 0.);
    }
    pub fn open_source(
        &mut self,
        eng: &Engine,
        source: RecordingSource,
        title: String,
        index: bool,
        track: Option<usize>,
    ) {
        let source = match source {
            RecordingSource::Twitch(id) => Source::Twitch(id),
            RecordingSource::YouTube(url) => Source::YouTube(url),
            RecordingSource::FileOrUrl(file) => Source::FileOrUrl(file),
        };
        let mut info = Info::new(source, title);
        if index {
            self.add(info);
            self.switch(eng, INDEX);
        } else {
            info.analysis_track = track.filter(|_| info.source.local_file().is_some());
            self.analyze(eng, info, false, 0.);
        }
    }
    pub fn show(&mut self, ui: &mut Ui, p: &Pal, eng: &Engine) -> bool {
        self.poll(ui.ctx(), eng, false);
        if !self.open {
            return false;
        }
        let mut close = false;
        let modal = egui::Modal::new(Id::unique("recording_activity"))
            .backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(w::GAP_L as i8))
            .show(ui.ctx(), |ui| {
                let area = ui.ctx().content_rect().size();
                ui.set_width((area.x - 64.).clamp(240., 850.));
                ui.horizontal(|ui| {
                    let mut tab = self.tab;
                    let label = if self.work.is_some() { "Свернуть" } else { "Закрыть" };
                    let room = ui.available_width() - w::button_width(ui, label) - ui.spacing().item_spacing.x;
                    ui.add_enabled_ui(self.work.is_none(), |ui| {
                        if room >= w::seg_width(ui, &TABS) {
                            w::seg(ui, p, "activity-tabs", &TABS, &mut tab);
                        } else {
                            choice(ui, "activity-pages", &TABS, &mut tab, room.clamp(80., 240.));
                        }
                    });
                    if self.tab != tab {
                        self.switch(eng, tab);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if w::button(ui, p, label, Kind::Soft).clicked() {
                            close = true;
                        }
                    });
                });
                let busy = self.work.is_some();
                w::modal_scroll((area.y - 132.).max(95.))
                    .id_salt(("activity_scroll", self.tab))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.add_space(w::GAP_S);
                        if let Some(job) = self.work.as_ref() {
                            let step = job.control.progress.lock().unwrap().clone();
                            crate::transfer::ui::panel(ui, p, &step);
                            ui.horizontal_wrapped(|ui| {
                                if job.pausable {
                                    let paused = job.control.pause.load(Ordering::Acquire);
                                    if w::button(
                                        ui,
                                        p,
                                        if paused {
                                            "Продолжить"
                                        } else {
                                            "Пауза"
                                        },
                                        Kind::Soft,
                                    )
                                    .clicked()
                                    {
                                        job.control.pause.store(!paused, Ordering::Release);
                                    }
                                    if paused {
                                        w::label(
                                            ui,
                                            p,
                                            crate::t("Пауза после текущего шага"),
                                            w::T_HINT,
                                            true,
                                        );
                                    }
                                }
                                let stop = if step.download.is_some() {
                                    crate::transfer::ui::cancel(ui, p, job.control.stop.load(Ordering::Acquire))
                                } else {
                                    w::button(ui, p, "Отменить", Kind::Soft).clicked()
                                };
                                if stop {
                                    job.request_stop();
                                }
                            });
                        }
                        if !self.error.is_empty() {
                            ui.label(RichText::new(&self.error).color(p.danger));
                        }
                        if !self.status.is_empty() {
                            w::wrap(ui, p, &self.status, w::T_HINT, false);
                        }
                        if let Some(i) = self.retry.iter().enumerate().position(|(i, (item, _))| {
                            ui.push_id(("retry-clip", i), |ui| item.ui(ui, p, !busy))
                                .inner
                        }) {
                            let (item, edit) = self.retry.remove(i);
                            self.start(
                                eng,
                                crate::t("Обновляю библиотеку"),
                                false,
                                move |engine, _| Ok(Done::Clip(item.register(engine), edit)),
                            );
                        }
                        let busy = self.active();
                        match self.tab {
                            HEAT => self.heat_panel(ui, p, eng, !busy),
                            SEARCH => self.search_panel(ui, p, eng, !busy),
                            INDEX => self.index_panel(ui, p, eng, !busy),
                            _ => self.marks_panel(ui, p, eng, !busy),
                        }
                    });
            });
        if close || modal.should_close() {
            self.close();
        }
        true
    }
    #[cfg(debug_assertions)]
    pub(crate) fn test_transfer(&mut self, step: Option<super::Progress>) {
        self.open = step.is_some();
        self.tab = HEAT;
        self.work = step.map(|step| {
            let control = Arc::new(Control::default());
            control.update(step);
            Work { control, receiver:crossbeam_channel::never(), pausable: false }
        });
    }

    pub fn test_page(&mut self, eng: &Engine, page: usize, file: String) {
        if page == HEAT {
            self.analyze(eng, Info::file(file.into()), true, 0.);
        } else {
            self.switch(eng, page);
        }
    }
}

fn choice(ui: &mut Ui, id: &str, items: &[&str], index: &mut usize, width: f32) {
    egui::ComboBox::from_id_salt(id)
        .selected_text(crate::t(items[*index]))
        .width(width)
        .truncate()
        .show_combo(ui, |ui| {
            for (i, &item) in items.iter().enumerate() {
                ui.fc_value(index, i, crate::t(item));
            }
        });
}
fn known_sources(eng: &Engine, mut known: Vec<Info>) -> Vec<Info> {
    let s = eng.store.lock().unwrap();
    for c in &s.clips {
        let source = if let Some(file) = c
            .rest
            .get("source_path")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        {
            Source::FileOrUrl(file.into())
        } else if let Some(id) = c
            .url
            .strip_prefix("https://www.twitch.tv/videos/")
            .map(|s| s.split(['?', '/', '#']).next().unwrap_or(""))
            .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit()))
        {
            Source::Twitch(id.into())
        } else if !cfg!(fc_creator) && crate::yt_preview::video_id(&c.url).is_some() {
            Source::YouTube(c.url.clone())
        } else {
            continue;
        };
        let title = if let Some(path) = source.local_file() {
            std::path::Path::new(path)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        } else {
            crate::tf!("Запись · {}", c.login)
        };
        known.push(Info {
            source,
            title,
            streamer: c.login.clone(),
            date: String::new(),
            analysis_track: c.source_audio_track(),
        });
    }
    #[cfg(fc_creator)]
    known.retain(|info| match &info.source {
        Source::YouTube(_) => false,
        Source::FileOrUrl(url) if info.source.local_file().is_none() =>
            crate::extra::web_import::extractor(url).is_ok(),
        _ => true,
    });
    known
}
fn resolve_mark(m: &Mark, task: &Control) -> Result<(Info, f64), String> {
    let offset = m
        .offset()
        .ok_or(crate::t("Время начала эфира неизвестно. Для этой метки доступно только время по часам."))?;
    if let Some(id) = &m.youtube_id {
        if cfg!(fc_creator) { return Err(crate::youtube_live::import_disabled().into()); }
        let url = format!("https://www.youtube.com/watch?v={id}");
        if crate::yt_preview::video_id(&url) != Some(id.as_str()) {
            return Err(crate::t("Адрес записи неизвестен.").into());
        }
        return Ok((
            Info::new(Source::YouTube(url), m.title.clone()),
            offset as f64,
        ));
    }
    let vods = twitch::list_vods(&m.login, 30)?;
    for v in vods {
        task.wait()?;
        if let Some(start) = twitch::recording_start(&v.id)
            && m.start.is_some_and(|s| s.abs_diff(start) <= 120)
            && m.at >= start
            && m.at - start < v.length
        {
            return Ok((Info::from_vod(&v), (m.at - start) as f64));
        }
    }
    Err(crate::t("Среди последних 30 записей нет подходящего эфира. Возможно, трансляция ещё идёт или запись недоступна.").into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn analysis_voice_survives_map_to_cut_but_never_leaks_into_text_index() {
        let mut info = Info::file(std::env::current_exe().unwrap());
        info.analysis_track = Some(1);
        let version = super::super::SourceVersion::capture(&info.source).unwrap();
        let map = Map::empty(info, version, 36., 24., 23., 26.);
        let cut = Cut::from_map(&map);
        assert_eq!(cut.info.analysis_track, Some(1));
        let entry = serde_json::to_value(&cut.info).unwrap();
        assert!(entry.get("analysis_track").is_none());
        assert_eq!(serde_json::from_value::<Info>(entry).unwrap().analysis_track, None);
    }

    #[test]
    fn closing_paused_index_waits_for_worker_acknowledgement() {
        let control = Arc::new(Control::default());
        control.pause.store(true, Ordering::Release);
        let (sender, receiver) = crossbeam_channel::bounded(1);
        let mut studio = Studio {
            open: true,
            work: Some(Work {
                control: control.clone(),
                receiver,
                pausable: true,
            }),
            ..Default::default()
        };
        let store = crate::store::Store {
            cfg: Default::default(),
            clips: vec![],
        };
        let engine = Engine::new(
            Arc::new(std::sync::Mutex::new(store)),
            crossbeam_channel::unbounded().0,
        );
        let ctx = Context::default();
        assert!(!studio.prepare_close(&ctx, &engine));
        assert!(!studio.open && studio.active());
        assert!(control.stop.load(Ordering::Acquire));
        assert!(!control.pause.load(Ordering::Acquire));
        assert!(control.wait().is_err());
        assert!(!studio.prepare_close(&ctx, &engine));
        assert!(
            sender
                .send(Ok(Done::Catalog(vec![], String::new())))
                .is_ok()
        );
        assert!(studio.prepare_close(&ctx, &engine));
        assert!(!studio.active());
    }
}
