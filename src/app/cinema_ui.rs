//! Раздел «Фильмы и сериалы» внутри «Видео» и тот же выбор
//! источника поверх редактора. Ответы принадлежат конкретному запросу.
use super::*;
use crate::cinema::{
    Binding, Episode, Number, Shelf, Title, catalog,
    import::{self, Batch},
    players::{self, Offer, Selection},
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
mod chapters;
mod preview;
mod qa;
mod widgets;
use widgets::*;

struct Job<T> {
    rx: Receiver<Result<T, String>>,
    stop: Arc<AtomicBool>,
}
impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
impl<T: Send + 'static> Job<T> {
    fn run(
        ctx: &egui::Context,
        work: impl FnOnce(&AtomicBool) -> Result<T, String> + Send + 'static,
    ) -> Self {
        let ctx = ctx.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (tx, rx) = crossbeam_channel::bounded(1);
        std::thread::spawn(move || {
            let r = work(&flag);
            if tx.send(r).is_ok() {
                ctx.request_repaint();
            }
        });
        Self { rx, stop }
    }
    fn take(job: &mut Option<Self>) -> Option<Result<T, String>> {
        let item = match job.as_ref()?.rx.try_recv() {
            Ok(item) => item,
            Err(crossbeam_channel::TryRecvError::Disconnected) => {
                Err("Загрузка прервалась. Попробуй ещё раз.".into())
            }
            _ => return None,
        };
        *job = None;
        Some(item)
    }
}

#[derive(Default)]
struct Covers {
    textures: HashMap<String, Option<egui::TextureHandle>>,
    jobs: HashMap<String, Job<egui::ColorImage>>,
}
impl Covers {
    fn show(&mut self, ui: &Ui, p: &Pal, t: &Title, r: Rect) {
        if !ui.is_rect_visible(r) {
            return;
        }
        if let Some(Some(handle)) = self.textures.get(&t.id) {
            egui::Image::new((handle.id(), r.size()))
                .corner_radius(10)
                .paint_at(ui, r);
            return;
        }
        let paint = ui.painter();
        paint.rect_filled(r, 10, p.soft);
        w::icon(
            ui,
            r.center(),
            '\u{e8c2}',
            (r.width() * 0.22).min(42.),
            p.muted,
        );
        if !self.textures.contains_key(&t.id)
            && self.jobs.len() < 4
            && !self.jobs.contains_key(&t.id)
            && !t.poster.is_empty()
        {
            let id = t.id.clone();
            self.jobs.insert(
                id.clone(),
                Job::run(ui.ctx(), move |_| {
                    catalog::poster(&id).ok_or_else(String::new)
                }),
            );
        }
    }
    fn poll(&mut self, ctx: &egui::Context) {
        self.jobs.retain(|id, j| {
            let image = match j.rx.try_recv() {
                Ok(Ok(im)) => {
                    Some(ctx.load_texture(format!("poster_{id}"), im, egui::TextureOptions::LINEAR))
                }
                Err(crossbeam_channel::TryRecvError::Empty) => return true,
                _ => None,
            };
            if self.textures.len() >= 80
                && let Some(old) = self.textures.keys().next().cloned()
            {
                self.textures.remove(&old);
            }
            self.textures.insert(id.clone(), image);
            false
        });
    }
}

#[derive(Default)]
pub(super) struct State {
    pub(super) visible: bool,
    query: String,
    submitted: String,
    results: Option<Vec<Title>>,
    search_job: Option<Job<Vec<Title>>>,
    details_job: Option<Job<Title>>,
    selected: Option<Title>,
    number: Number,
    pub(super) modal: bool,
    covers: Covers,
    error: String,
    source_error: String,
    offer: Option<Offer>,
    offer_job: Option<Job<Offer>>,
    switching_provider: bool,
    selection: Selection,
    parts: usize,
    minutes: u32,
    seconds: u32,
    preview: preview::Preview,
    sample: preview::Sample,
    quality: u32,
    list_open: bool,
    source_mode: usize,
    link: String,
    batch: Option<Batch>,
    scan: Option<Job<Batch>>,
    confirm_remove: bool,
    new_number: Option<Number>,
    chapter_source: String,
    chapter_job: Option<Job<Vec<chapters::Cue>>>,
    chapter_cues: Vec<chapters::Cue>,
    skip_chapters: bool,
    repeat_job: Option<Job<Vec<chapters::Cue>>>,
    repeat_cues: Vec<chapters::Cue>,
    repeat_note: String,
}
impl State {
    pub(super) fn finish_sample_frame(&mut self) {
        self.sample.finish_frame();
    }
    fn reset_source(&mut self) {
        self.sample=Default::default();
        self.offer = None;
        self.preview = Default::default();
        self.offer_job = None;
        self.switching_provider = false;
        self.selection = Selection::default();
        self.source_error.clear();
        self.link.clear();
        self.list_open = false;
        self.source_mode = 0;
        self.scan = None;
        self.batch = None;
        self.new_number = None;
        self.confirm_remove = false;
    }
    fn back(&mut self) {
        self.reset_source();
        self.selected = None;
        self.details_job = None;
        self.error.clear();
        self.modal = false;
    }
    pub(super) fn from_query(&mut self, ctx: &egui::Context, q: String) {
        if self.submitted != q && self.query.is_empty() && self.selected.is_none() {
            self.search(ctx, q);
        }
    }
    pub(super) fn search(&mut self, ctx: &egui::Context, q: String) {
        self.back();
        self.visible = true;
        self.query = q.trim().to_owned();
        self.submitted = self.query.clone();
        self.results = None;
        self.search_job = None;
        if self.query.is_empty() {
            return;
        }
        let input = self.query.clone();
        self.search_job = Some(Job::run(ctx, move |stop| catalog::search(&input, stop)));
    }
    fn select(&mut self, ctx: &egui::Context, title: Title, number: Number) {
        self.reset_source();
        self.parts = 0;
        self.minutes = 1;
        self.seconds = 30;
        self.search_job = None;
        self.details_job = None;
        self.error.clear();
        self.number = number;
        if !title.get(number).is_some_and(Episode::connected) && !title.id.starts_with("local-") {
            self.lookup(ctx, &title);
        }
        self.selected = Some(title);
    }
    fn choose(&mut self, ctx: &egui::Context, shelf: &Shelf, t: Title) {
        if let Some(t) = shelf.get(&t.id) {
            self.select(ctx, t.clone(), t.current());
        } else if !t.episodes.is_empty() {
            let n = t.current();
            self.select(ctx, t, n);
        } else {
            self.error.clear();
            self.details_job = Some(Job::run(ctx, move |_| catalog::details(t)));
        }
    }
    fn lookup(&mut self, ctx: &egui::Context, t: &Title) {
        self.sample=Default::default();
        self.list_open = true;
        self.offer = None;
        self.preview = Default::default();
        self.source_error.clear();
        self.offer_job = None;
        self.switching_provider = false;
        self.selection = Selection::default();
        if t.id.starts_with("local-") {
            self.source_mode = 1;
        }
        if self.source_mode != 0 {
            return;
        }
        let (id, kp, n, quality) = (t.id.clone(), t.kp.clone(), self.number, self.quality);
        self.offer_job = Some(Job::run(ctx, move |stop| {
            std::thread::sleep(Duration::from_millis(150));
            players::find(&id, &kp, n, quality, stop)
        }));
    }
    fn poll(&mut self, ctx: &egui::Context, shelf: &mut Shelf) {
        self.covers.poll(ctx);
        if let Some(r) = Job::take(&mut self.search_job) {
            match r {
                Ok(mut rows) if rows.len() == 1 && !rows[0].episodes.is_empty() => {
                    self.choose(ctx, shelf, rows.remove(0))
                }
                Ok(rows) => self.results = Some(rows),
                Err(e) => self.error = e,
            }
        }
        if let Some(r) = Job::take(&mut self.details_job) {
            match r {
                Ok(t) => {
                    if let Some(saved) = shelf.get(&t.id) {
                        let mut merged = saved.clone();
                        merged.merge_details(t);
                        shelf.update(merged.clone());
                        self.choose(ctx, shelf, merged);
                    } else {
                        self.choose(ctx, shelf, t);
                    }
                }
                Err(e) => self.error = e,
            }
        }
        if let Some(r) = Job::take(&mut self.offer_job) {
            let switched = std::mem::take(&mut self.switching_provider);
            match r {
                Ok(offer) => {
                    if let Some(t) = self.selected.as_mut() {
                        for &n in &offer.episodes {
                            t.ensure(n);
                        }
                        if switched {
                            self.preview = Default::default();
                            let voice = self.offer.as_ref().and_then(|old| old.voices.get(self.selection.voice));
                            self.selection.voice = offer.voice(voice.unwrap_or(&t.voice));
                            self.selection.range = self.selection.range.filter(|&(_,end)|end <= offer.duration+0.01);
                        } else {
                            self.selection.voice = offer.voice(&t.voice);
                        }
                        if !switched
                            && let Some(remote) = t.get(self.number).and_then(|e| e.online.as_ref())
                        {
                            self.selection.voice = offer.voice(&remote.voice);
                            self.selection.range = remote
                                .range
                                .filter(|&(_, end)| end <= offer.duration + 0.01);
                        }
                        self.offer = Some(offer);
                    }
                }
                Err(e) => self.source_error = e,
            }
        }
        if let Some(r) = Job::take(&mut self.scan) {
            match r {
                Ok(batch) => self.batch = Some(batch),
                Err(e) => self.error = e,
            }
        }
    }

    fn set_number(&mut self, ctx: &egui::Context, t: &Title, n: Number) {
        self.reset_source();
        self.number = n;
        if !t.get(n).is_some_and(Episode::connected) && !t.id.starts_with("local-") {
            self.lookup(ctx, t);
        }
    }
    fn scan_folder(&mut self, ctx: &egui::Context, root: PathBuf) {
        let s = self.number.season;
        self.error.clear();
        self.batch = None;
        self.scan = Some(Job::run(ctx, move |_| Batch::scan(&root, s)));
    }

    pub(super) fn editor_opened(&mut self, ed: &EditorUi) {
        if let Some(k) = ed.cinema_key()
            && let Some(t) = ed.shelf.get(&k.id)
        {
            self.reset_source();
            self.number = k.number;
            self.selected = Some(t.clone());
            self.visible = true;
        }
        self.modal = false;
    }
    pub(super) fn leaving_editor(&mut self, ed: &EditorUi) {
        if self.modal || ed.cinema_key().is_some() {
            self.editor_opened(ed);
        }
    }
    pub(super) fn page(&mut self, ui: &mut Ui, p: &Pal, ed: &mut EditorUi, eng: &Engine) {
        self.quality = eng.store.lock().unwrap().cfg.quality;
        self.poll(ui.ctx(), &mut ed.shelf);
        if let Some(err) = &ed.shelf.error {
            warning(ui, p, err);
        }
        if self.selected.is_some() {
            self.detail_page(ui, p, &mut ed.shelf, eng);
            return;
        }
        let mut go = false;
        let mut clear = false;
        let mut folder = false;
        let can_clear = !self.query.is_empty();
        let input = w::input_row(
            ui,
            p,
            &mut self.query,
            "Название, ссылка на Кинопоиск или IMDb",
            |ui| {
                folder = w::button(ui, p, "Из папки", Kind::Soft)
                    .on_hover_text("Определить сезоны и серии по именам файлов")
                    .clicked();
                let busy = self.search_job.is_some();
                go = w::button(ui, p, if busy { "Ищу…" } else { "Найти" }, Kind::Accent).clicked();
                if can_clear {
                    clear = w::button(ui, p, "✕", Kind::Soft)
                        .on_hover_text("Очистить поиск")
                        .clicked();
                }
            },
        );
        if input.changed() {
            self.search_job = None;
            self.details_job = None;
            self.error.clear();
            self.results = None;
        }
        if clear {
            self.search(ui.ctx(), String::new());
            input.request_focus();
        } else if go || input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            self.search(ui.ctx(), self.query.clone());
        }
        if folder
            && let Some(root) = rfd::FileDialog::new()
                .set_title("Папка с сериями")
                .pick_folder()
        {
            let name = root
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Сериал");
            let title = import::local(name, &root, true);
            let title = ed.shelf.get(&title.id).cloned().unwrap_or(title);
            let n = title.current();
            self.select(ui.ctx(), title, n);
            self.scan_folder(ui.ctx(), root);
            return;
        }
        ui.add_space(w::GAP_M);
        if !self.error.is_empty() {
            warning(ui, p, &self.error);
        }
        if self.details_job.is_some() || self.search_job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                w::label(
                    ui,
                    p,
                    if self.search_job.is_some() {
                        "Ищу фильмы и сериалы…"
                    } else {
                        "Открываю карточку…"
                    },
                    w::T_TEXT,
                    true,
                );
                if w::button(ui, p, "Отмена", Kind::Soft).clicked() {
                    self.search_job = None;
                    self.details_job = None;
                }
            });
            return;
        }
        if self.results.is_some() || !ed.shelf.titles.is_empty() {
            let saved = self.results.is_none();
            let items = self.results.as_deref().unwrap_or(&ed.shelf.titles);
            let mut selected = None;
            if items.is_empty() {
                w::empty(
                    ui,
                    p,
                    '\u{e721}',
                    "Ничего не нашлось",
                    "Попробуй оригинальное название или вставь ссылку на карточку.",
                );
                return;
            }
            ui.horizontal(|ui| {
                w::title(
                    ui,
                    p,
                    if saved {
                        "Моя кинотека"
                    } else {
                        "Результаты поиска"
                    },
                    w::T_TITLE,
                );
                w::label(ui, p, items.len().to_string(), w::T_TEXT, true);
                if !saved && !ed.shelf.titles.is_empty() {
                    clear = w::button(ui, p, "Моя кинотека", Kind::Soft).clicked();
                }
            });
            ui.add_space(w::GAP_S);
            egui::ScrollArea::vertical()
                .id_salt(("movies", saved, &self.submitted))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let cols = (ui.available_width() / 165.).floor().clamp(3., 9.) as usize;
                    let width = ((ui.available_width() - 12. * (cols - 1) as f32 - 2.)
                        / cols as f32)
                        .floor();
                    for row in items.chunks(cols) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.;
                            for t in row {
                                let shown = ed.shelf.get(&t.id).unwrap_or(t);
                                if self.covers.card(ui, p, shown, width) {
                                    selected = Some(shown.clone());
                                }
                            }
                        });
                        ui.add_space(w::GAP_S);
                    }
                });
            if clear {
                self.search(ui.ctx(), String::new());
            } else if let Some(t) = selected {
                self.choose(ui.ctx(), &ed.shelf, t);
            }
        } else {
            w::empty(
                ui,
                p,
                '\u{e8c2}',
                "Что будем монтировать?",
                "Введи название по-русски или по-английски. Если серии уже на компьютере, нажми «Из папки».",
            );
        }
    }

    fn detail_page(&mut self, ui: &mut Ui, p: &Pal, shelf: &mut Shelf, eng: &Engine) {
        let Some(mut t) = self.selected.take() else {
            return;
        };
        let mut close = false;
        let mut remove = false;
        ui.horizontal(|ui| {
            if w::button(
                ui,
                p,
                if self.results.is_some() {
                    "К результатам"
                } else {
                    "Назад"
                },
                Kind::Soft,
            )
            .clicked()
            {
                close = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if shelf.get(&t.id).is_some() {
                    if w::button(ui, p, "Из кинотеки", Kind::Soft)
                        .on_hover_text("Убрать карточку, сохранив файлы и черновики")
                        .clicked()
                    {
                        self.confirm_remove = true;
                    }
                } else if !t.id.starts_with("local-")
                    && w::button(ui, p, "В кинотеку", Kind::Soft).clicked()
                {
                    shelf.update(t.clone());
                }
                if t.series
                    && !t.id.starts_with("local-")
                    && self.details_job.is_none()
                    && w::button(ui, p, "Обновить серии", Kind::Soft).clicked()
                {
                    let mut request = t.clone();
                    request.episodes.clear();
                    self.details_job = Some(Job::run(ui.ctx(), move |_| catalog::details(request)));
                }
            });
        });
        if self.confirm_remove {
            ui.horizontal_wrapped(|ui| {
                w::label(
                    ui,
                    p,
                    "Убрать из кинотеки? Файлы и монтаж останутся.",
                    w::T_TEXT,
                    false,
                );
                if w::button(ui, p, "Отмена", Kind::Soft).clicked() {
                    self.confirm_remove = false;
                }
                if w::button(ui, p, "Убрать", Kind::Danger).clicked() {
                    remove = true;
                }
            });
        }
        if remove {
            shelf.forget(&t.id);
        }
        if close || remove {
            self.back();
            return;
        }
        ui.add_space(w::GAP_M);
        egui::ScrollArea::vertical()
            .id_salt(("movie", &t.id))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(ui.available_width() - 2.);
                self.covers.info(ui, p, &t);
                ui.add_space(w::GAP_S);
                ui.separator();
                ui.add_space(w::GAP_S);
                if self.details_job.is_some() {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        w::label(ui, p, "Обновляю список серий…", w::T_TEXT, true);
                    });
                } else {
                    self.source_panel(ui, p, shelf, &mut t, eng);
                }
            });
        self.selected = Some(t);
    }

    fn source_panel(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        shelf: &mut Shelf,
        t: &mut Title,
        eng: &Engine,
    ) {
        if !self.error.is_empty() {
            warning(ui, p, &self.error);
        }
        if self.scan.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                w::label(ui, p, "Сверяю номера серий…", w::T_TEXT, true);
            });
            return;
        }
        if self.batch.is_some() {
            self.preview_batch(ui, p, shelf, t);
            return;
        }
        if t.series {
            ui.horizontal_wrapped(|ui| {
                if let Some(n) = episode_picker(ui, p, t, self.number, false) {
                    self.set_number(ui.ctx(), t, n);
                }
                if w::button(ui, p, "Другая серия", Kind::Soft)
                    .on_hover_text("Указать номер, которого нет в списке")
                    .clicked()
                {
                    self.new_number = Some(Number {
                        episode: self.number.episode.saturating_add(1),
                        ..self.number
                    });
                }
            });
            if let Some(mut n) = self.new_number {
                ui.horizontal_wrapped(|ui| {
                    w::label(ui, p, "Сезон", w::T_TEXT, true);
                    crate::w::number(ui,egui::DragValue::new(&mut n.season).range(0..=999));
                    w::label(ui, p, "Серия", w::T_TEXT, true);
                    crate::w::number(ui,egui::DragValue::new(&mut n.episode).range(1..=9999));
                    self.new_number = Some(n);
                    if w::button(ui, p, "Выбрать", Kind::Soft).clicked() {
                        t.ensure(n);
                        self.set_number(ui.ctx(), t, n);
                    }
                    if w::button(ui, p, "Отмена", Kind::Soft).clicked() {
                        self.new_number = None;
                    }
                });
            }
            ui.add_space(w::GAP_S);
        }
        let busy = eng.is_busy();
        ui.horizontal_wrapped(|ui| {
            w::seg(
                ui,
                p,
                "film_action",
                &["Монтаж", "По 1 мин", "По 2 мин", "По 3 мин", "Своё время"],
                &mut self.parts,
            );
            if self.parts == 4 {
                crate::w::number(ui,
                    egui::DragValue::new(&mut self.minutes)
                        .range(0..=999)
                        .suffix(" мин"),
                );
                let min = if self.minutes == 0 { 1 } else { 0 };
                crate::w::number(ui,
                    egui::DragValue::new(&mut self.seconds)
                        .range(min..=59)
                        .suffix(" с"),
                );
            }
            if busy {
                w::label(
                    ui,
                    p,
                    "Дождись завершения обработки или нажми «Стоп».",
                    w::T_HINT,
                    true,
                );
            } else if self.parts > 0 {
                w::label(
                    ui,
                    p,
                    "Части появятся в «Видео → Исходные».",
                    w::T_HINT,
                    true,
                );
            }
        });
        ui.add_space(w::GAP_S);
        let seconds = part_seconds(self.parts, self.minutes, self.seconds);
        let connected = t.get(self.number).filter(|e| e.connected());
        if let Some(ep) = connected {
            let action = if seconds.is_some() {
                "Нарезать".into()
            } else if ep.position >= 1. {
                format!("В редактор с {}", fmt_len(ep.position))
            } else {
                "В редактор".to_owned()
            };
            ui.horizontal_wrapped(|ui| {
                if w::button_dim(ui, p, &action, Kind::Accent, !busy, false).clicked() {
                    open_source(eng, t, self.number, ep.source.clone(), seconds);
                }
                if w::button(
                    ui,
                    p,
                    if self.list_open {
                        "Скрыть варианты"
                    } else {
                        "Сменить источник"
                    },
                    Kind::Soft,
                )
                .clicked()
                {
                    if self.list_open {
                        self.reset_source();
                    } else {
                        self.lookup(ui.ctx(), t);
                    }
                }
                let caption = ep
                    .online
                    .as_ref()
                    .map(|o| o.label())
                    .unwrap_or_else(|| source_name(&ep.source));
                short(ui, p, &caption, ui.available_width().max(80.), false);
            });
            if !self.list_open {
                return;
            }
            ui.add_space(w::GAP_M);
        }
        let local = t.id.starts_with("local-");
        if local {
            self.list_open = true;
            self.source_mode = 1;
        }
        ui.horizontal_wrapped(|ui| {
            if !local
                && w::seg(
                    ui,
                    p,
                    "cinema_source",
                    &["Онлайн", "Ссылка"],
                    &mut self.source_mode,
                )
            {
                self.lookup(ui.ctx(), t);
            }
            if w::button_dim(
                ui,
                p,
                if seconds.is_some() {
                    "Нарезать файл"
                } else {
                    "Файл"
                },
                Kind::Soft,
                !busy,
                false,
            )
            .on_hover_text("Открыть файл без копирования")
            .clicked()
                && !busy
                && let Some(file) = rfd::FileDialog::new()
                    .set_title(t.label(self.number))
                    .add_filter("Видео", import::EXTENSIONS)
                    .pick_file()
            {
                open_source(
                    eng,
                    t,
                    self.number,
                    file.to_string_lossy().into_owned(),
                    seconds,
                );
            }
            if t.series
                && w::button_dim(ui, p, "Папка с сериями", Kind::Soft, !busy, false).clicked()
                && !busy
                && let Some(root) = rfd::FileDialog::new()
                    .set_title("Папка с сериями")
                    .pick_folder()
            {
                self.scan_folder(ui.ctx(), root);
            }
        });
        ui.add_space(w::GAP_M);
        if self.source_mode == 1 {
            let mut submit = false;
            let response =
                w::input_row(ui, p, &mut self.link, "Ссылка на видео", |ui| {
                    submit =
                        w::button_dim(ui, p, action_label(seconds), Kind::Accent, !busy, false)
                            .clicked();
                });
            if response.changed() {
                self.source_error.clear();
            }
            if !busy && (submit || response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)))
            {
                match video_link(&self.link) {
                    Ok(url) => open_source(eng, t, self.number, url, seconds),
                    Err(msg) => self.source_error = msg.to_owned(),
                }
            }
            w::wrap(ui, p, "По ссылке видео скачается целиком.", w::T_HINT, true);
        } else if self.offer_job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                w::label(
                    ui,
                    p,
                    if t.series {
                        "Ищу серию и озвучки…"
                    } else {
                        "Ищу фильм и озвучки…"
                    },
                    w::T_TEXT,
                    true,
                );
            });
        } else if let Some(offer) = &self.offer {
            let mut switch = false;
            if let Some(other) = offer.other_provider() {
                ui.add_enabled_ui(!busy, |ui| {
                    egui::ComboBox::from_id_salt(("cinema_provider", &t.id, self.number))
                        .selected_text(format!("Источник: {}", offer.provider.label()))
                        .show_combo(ui, |ui| {
                            ui.fc_choice(true, offer.provider.label()).on_hover_text("Текущий источник");
                            switch = ui.fc_choice(false, other.label()).clicked();
                        });
                });
            }
            let (go, alternative_help) = if switch {
                (false, false)
            } else {
                online_controls(ui, p, t, offer, &mut self.selection, &mut self.preview, seconds, busy)
            };
            if switch || alternative_help || go || busy {
                self.sample=Default::default();
            } else {
                self.sample.show(ui,p,eng,offer,self.selection);
            }
            if switch || (alternative_help && offer.other_provider().is_some()) {
                let (from, number, quality) = (offer.clone(), self.number, self.quality);
                self.switching_provider = true;
                self.source_error.clear();
                self.offer_job = Some(Job::run(ui.ctx(), move |stop| from.switch(number, quality, stop)));
            } else if alternative_help {
                if let Some(file) = rfd::FileDialog::new()
                    .set_title(t.label(self.number))
                    .add_filter("Видео", import::EXTENSIONS)
                    .pick_file()
                {
                    open_source(eng, t, self.number, file.to_string_lossy().into_owned(), seconds);
                }
            } else if go {
                open_online(eng, t, self.number, offer.clone(), self.selection, seconds);
            }
        } else if self.source_error.is_empty() {
            self.lookup(ui.ctx(), t);
        }
        if !self.source_error.is_empty() {
            warning(ui, p, &self.source_error);
            if self.source_mode == 0 && w::button(ui, p, "Повторить поиск", Kind::Soft).clicked()
            {
                self.lookup(ui.ctx(), t);
            }
        }
    }
    fn preview_batch(&mut self, ui: &mut Ui, p: &Pal, shelf: &mut Shelf, t: &mut Title) {
        let Some(batch) = self.batch.as_ref() else {
            return;
        };
        let available = |n: Number| !t.get(n).is_some_and(Episode::connected);
        let count = batch.files.iter().filter(|(n, _)| available(*n)).count();
        let first = batch
            .files
            .iter()
            .find(|(n, _)| available(*n))
            .map(|(n, _)| *n);
        w::title(ui, p, "Серии из папки", w::T_HEAD);
        let exists = batch.files.len() - count;
        w::wrap(
            ui,
            p,
            format!(
                "Новых серий — {count}. Уже добавлено — {exists}. Несколько вариантов — {}. Пропущено — {}.",
                batch.ambiguous, batch.skipped
            ),
            w::T_HINT,
            true,
        );
        if batch.limited {
            warning(
                ui,
                p,
                "В папке больше 10 000 элементов. Проверь остальные папки отдельно.",
            );
        }
        if count == 0 {
            w::wrap(
                ui,
                p,
                "Обозначь сезон и серию в имени файла, например S02E03.mkv. Файлы с одинаковым номером можно добавить вручную.",
                w::T_TEXT,
                true,
            );
        }
        ui.add_space(w::GAP_S);
        egui::ScrollArea::vertical()
            .id_salt("batch")
            .max_height(190.)
            .show_rows(ui, 25., batch.files.len(), |ui, range| {
                for (n, file) in &batch.files[range] {
                    ui.horizontal(|ui| {
                        w::label(ui, p, n.stamp(), w::T_TEXT, false);
                        if !available(*n) {
                            w::label(ui, p, "Уже есть", w::T_HINT, true);
                        }
                        short(ui, p, &source_name(file), ui.available_width() - 3., false);
                    });
                }
            });
        let mut apply = false;
        let mut cancel = false;
        ui.horizontal(|ui| {
            apply = w::button_dim(
                ui,
                p,
                &format!("Добавить ({count})"),
                Kind::Accent,
                count > 0,
                false,
            )
            .clicked();
            cancel = w::button(ui, p, "Отмена", Kind::Soft).clicked();
            w::label(ui, p, "Файлы останутся на месте.", w::T_HINT, true);
        });
        if apply
            && let Some(first) = first
            && let Some(batch) = self.batch.take()
        {
            batch.apply(t);
            shelf.update(t.clone());
            self.set_number(ui.ctx(), t, first);
        } else if cancel {
            self.batch = None;
        }
    }

    pub(super) fn toolbar(&mut self, ui: &mut Ui, p: &Pal, ed: &mut EditorUi, eng: &Engine) {
        if ed.e.path.is_empty() {
            return;
        }
        let current = ed.cinema_key();
        let multi = ed.voices.len() > 1;
        if current.is_none() && !multi {
            return;
        }
        let can_change = !eng.is_busy() && !ed.is_exporting() && !self.modal;
        if current.is_some() {
            if self.chapter_source != ed.e.path {
                self.chapter_source.clone_from(&ed.e.path);
                self.chapter_cues.clear();
                self.repeat_job = None;
                self.repeat_cues.clear();
                self.repeat_note.clear();
                let source = PathBuf::from(&self.chapter_source);
                self.chapter_job = Some(Job::run(ui.ctx(), move |stop| Ok(chapters::detect(&source, stop))));
            }
            if let Some(Ok(cues)) = Job::take(&mut self.chapter_job) {
                self.chapter_cues = cues;
            }
            if let Some(result) = Job::take(&mut self.repeat_job) {
                match result {
                    Ok(cues) => self.repeat_cues = cues,
                    Err(msg) => self.repeat_note = msg,
                }
            }
            if self.skip_chapters && can_change {
                ed.cinema_skip_preview(|pos, start, end| chapters::jump(&self.chapter_cues, pos, start, end));
            }
        }
        let mut requested = None;
        let mut sheet = false;
        ui.horizontal_wrapped(|ui| {
            if !can_change {
                ui.disable();
            }
            if let Some(key) = current.as_ref()
                && let Some(t) = ed.shelf.get(&key.id)
            {
                requested = episode_picker(ui, p, t, key.number, true);
                let caption = t
                    .get(key.number)
                    .and_then(|e| e.online.as_ref())
                    .map(|r| r.label())
                    .unwrap_or_default();
                if w::button(ui, p, "Источник", Kind::Soft)
                    .on_hover_text("Выбрать озвучку, отрывок, файл или ссылку")
                    .clicked()
                {
                    sheet = true;
                }
                if !multi && !caption.is_empty() && ui.available_width() > 100. {
                    short(ui, p, &caption, ui.available_width() - 5., false);
                }
            }
            if multi {
                w::label(ui, p, "Озвучка", w::T_TEXT, true);
                voice_picker(ui, ed);
            } else if current.is_some() {
                let reason = if ed.voices.is_empty() {
                    "В открытом файле не найдено звуковых дорожек."
                } else {
                    "В открытом файле только одна дорожка. Онлайн-загрузка сохраняет выбранную озвучку."
                };
                sheet |= w::feature_button_help(ui, p, "Озвучка", Kind::Soft,
                    Some((reason, "Открыть выбор источника"))).1;
            }
            if current.is_some() {
                let missing = if !self.chapter_cues.is_empty() {
                    None
                } else if self.chapter_job.is_some() {
                    Some(("Проверяю главы в открытом видео.", "Открыть выбор источника"))
                } else if self.repeat_job.is_some() {
                    Some(("Сравниваю локальные серии. Пропуск пока недоступен.", "Открыть выбор источника"))
                } else if !self.repeat_cues.is_empty() {
                    Some(("Сначала проверь предложенные повторы и подтверди пропуск.", "Открыть выбор источника"))
                } else {
                    Some(("Нет подписанных глав заставки или титров в открытом видео.", "Открыть выбор источника"))
                };
                if missing.is_none() {
                    ui.checkbox(&mut self.skip_chapters, "Пропуск заставок и титров")
                        .on_hover_text("Только при просмотре. Границы отрывка и экспорт не меняются.");
                } else {
                    sheet |= w::feature_button_help(ui, p, "Пропуск заставок и титров", Kind::Soft, missing).1;
                }
                if self.chapter_cues.is_empty() && self.chapter_job.is_none()
                    && let Some(key) = current.as_ref()
                    && let Some(title) = ed.shelf.get(&key.id).filter(|title| title.series)
                {
                    if self.repeat_job.is_some() {
                        ui.spinner();
                        sheet |= w::feature_button_help(ui, p, "Поиск повторов в сериях", Kind::Soft,
                            Some(("Сравнение локальных серий уже запущено.", "Открыть выбор источника"))).1;
                    } else if !self.repeat_cues.is_empty() {
                        for i in 0..self.repeat_cues.len() {
                            let cue = self.repeat_cues[i];
                            ui.label(format!("Повтор: {}–{}", fmt_offset(cue.start), fmt_offset(cue.end)));
                            if w::button(ui, p, "Проверить", Kind::Soft).clicked() {
                                ed.preview_cinema_cue(cue.start);
                            }
                        }
                        if w::button(ui, p, "Пропускать эти повторы", Kind::Soft).clicked() {
                            self.chapter_cues = std::mem::take(&mut self.repeat_cues);
                            self.skip_chapters = true;
                        }
                        if w::button(ui, p, "Оставить как есть", Kind::Soft).clicked() {
                            self.repeat_cues.clear();
                        }
                    } else {
                        if !self.repeat_note.is_empty() { ui.label(&self.repeat_note); }
                        let mut peers: Vec<_> = title.episodes.iter()
                            .filter(|e| e.number != key.number && e.number.season == key.number.season
                                && !e.source.is_empty() && !e.source.contains("://") && e.source != self.chapter_source)
                            .map(|e| (e.number.episode.abs_diff(key.number.episode), PathBuf::from(&e.source)))
                            .collect();
                        peers.sort_by_key(|(distance, _)| *distance);
                        let mut seen = std::collections::HashSet::new();
                        let peers: Vec<_> = peers.into_iter().map(|(_, p)| p)
                            .filter(|p| seen.insert(p.clone())).take(16).collect();
                        let missing = (peers.len() < 2).then_some((
                            "Подключи ещё две разные серии этого сезона как локальные файлы.",
                            "Открыть выбор источника",
                        ));
                        let (search, help) = w::feature_button_help(ui, p, "Поиск повторов в сериях", Kind::Soft, missing);
                        sheet |= help;
                        if missing.is_none() && search.clicked() {
                            let source = PathBuf::from(&self.chapter_source);
                            self.repeat_note.clear();
                            self.repeat_job = Some(Job::run(ui.ctx(), move |stop| chapters::find_repeats(&source, &peers, stop)));
                        }
                    }
                }
            }
        });
        if (sheet || requested.is_some())
            && can_change
            && let Some(key) = current
        {
            let n = requested.unwrap_or(key.number);
            ed.remember_episode(true);
            let Some(t) = ed.shelf.get(&key.id) else {
                return;
            };
            if !sheet
                && let Some(e) = t.get(n).filter(|e| {
                    e.connected()
                        && (e.source.starts_with("https://")
                            || e.source.starts_with("http://")
                            || Path::new(&e.source).is_file())
                })
            {
                open_source(eng, t, n, e.source.clone(), None);
            } else {
                let t = t.clone();
                ed.pause_for_source();
                self.quality = eng.store.lock().unwrap().cfg.quality;
                if t.get(n).is_some_and(Episode::connected) {
                    self.select(ui.ctx(), t.clone(), n);
                    self.lookup(ui.ctx(), &t);
                } else {
                    self.select(ui.ctx(), t, n);
                }
                self.modal = true;
            }
        }
    }
    pub(super) fn dialog(&mut self, ui: &mut Ui, p: &Pal, ed: &mut EditorUi, eng: &Engine) {
        if !self.modal {
            return;
        }
        self.poll(ui.ctx(), &mut ed.shelf);
        let Some(mut t) = self.selected.take() else {
            self.modal = false;
            return;
        };
        let area = ui.ctx().content_rect().size();
        let mut close = false;
        let dialog = egui::Modal::new(Id::unique("cinema_modal"))
            .backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(20))
            .show(ui.ctx(), |ui| {
                ui.set_width((area.x - 80.).clamp(330., 720.));
                // При загрузке окно низкое. После ответа плеера разрешаем ему вырасти.
                ui.set_max_height((area.y - 80.).max(200.));
                ui.horizontal(|ui| {
                    short(ui, p, &t.name, ui.available_width() - 122., true);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close = w::button(ui, p, "Закрыть", Kind::Soft).clicked()
                    });
                });
                ui.add_space(w::GAP_S);
                let space = (area.y - 145.).max(130.);
                egui::ScrollArea::vertical()
                    .id_salt(("sources", &t.id))
                    .min_scrolled_height(space.min(385.))
                    .max_height(space)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width() - 3.);
                        self.source_panel(ui, p, &mut ed.shelf, &mut t, eng);
                    });
            });
        self.selected = Some(t);
        if close || dialog.should_close() || eng.is_busy() {
            self.editor_opened(ed);
        }
    }
}

fn part_seconds(index: usize, minutes: u32, seconds: u32) -> Option<u32> {
    if index == 4 {
        return Some((minutes.min(999) * 60 + seconds.min(59)).max(1));
    }
    [None, Some(60), Some(120), Some(180)]
        .get(index)
        .copied()
        .flatten()
}

fn action_label(parts: Option<u32>) -> &'static str {
    if parts.is_some() {
        "Нарезать"
    } else {
        "В редактор"
    }
}

fn online_controls(
    ui: &mut Ui,
    p: &Pal,
    t: &Title,
    offer: &Offer,
    selection: &mut Selection,
    preview: &mut preview::Preview,
    parts: Option<u32>,
    busy: bool,
) -> (bool, bool) {
    let mut go = false;
    let mut help = false;
    w::glass_group(ui,p,w::panel(p),|ui| {
        if busy {
            ui.disable();
        }
        let width = ui.available_width();
        ui.set_width(width);
        let right = if selection.range.is_some() && width >= 780. {
            (width * 0.29).clamp(230., 300.)
        } else {
            0.
        };
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(if right > 0. {
                    width - right - w::GAP_L
                } else {
                    width
                });
                ui.horizontal_wrapped(|ui| {
                    w::title(ui, p, offer.provider.label(), w::T_HEAD);
                    w::label(
                        ui,
                        p,
                        format!(
                            "{}  ·  {} × {}",
                            fmt_len(offer.duration.round()),
                            offer.width,
                            offer.height
                        ),
                        w::T_TEXT,
                        true,
                    );
                    if offer.voices.len() > 1 {
                        ui.add_space(w::GAP_S);
                        w::label(ui, p, "Озвучка", w::T_TEXT, true);
                        egui::ComboBox::from_id_salt(("remote_voice", &t.id))
                            .width(200.)
                            .truncate()
                            .selected_text(
                                offer
                                    .voices
                                    .get(selection.voice)
                                    .map_or("Выбрать", String::as_str),
                            )
                            .show_combo(ui, |ui| {
                                for (i, v) in offer.voices.iter().enumerate() {
                                    ui.fc_value(
                                        &mut selection.voice,
                                        i,
                                        fit_text(ui.painter(), v, w::f(w::T_TEXT), 300., false),
                                    )
                                    .on_hover_text(v);
                                }
                            });
                    } else {
                        let reason = offer.voices.first().map_or_else(
                            || "Поставщик не указал отдельных озвучек для этой серии или фильма.".into(),
                            |voice| format!("Поставщик вернул только одну озвучку: {voice}."),
                        );
                        let action = if offer.other_provider().is_some() { "Проверить другой источник" }
                            else { "Выбрать локальный файл" };
                        help |= w::feature_button_help(ui, p, "Озвучка", Kind::Soft, Some((&reason, action))).1;
                    }
                });
                ui.add_space(w::GAP_S);
                ui.horizontal_wrapped(|ui| {
                    let mut mode = usize::from(selection.range.is_some());
                    if w::seg(
                        ui,
                        p,
                        "cinema_range",
                        &[
                            if t.series {
                                "Вся серия"
                            } else {
                                "Весь фильм"
                            },
                            "Отрывок",
                        ],
                        &mut mode,
                    ) {
                        selection.range = (mode == 1).then_some((0., 60_f64.min(offer.duration)));
                    }
                    if let Some((a, b)) = &mut selection.range {
                        w::label(ui, p, "С", w::T_TEXT, true);
                        let before = *b - *a;
                        let start = crate::w::number(ui,
                            w::time_field(a, 1)
                                .speed(0.25)
                                .range(0.0..=(offer.duration - 0.5).max(0.)),
                        );
                        if start.changed() && *a + 0.5 > *b {
                            *b = (*a + before.max(0.5)).min(offer.duration);
                        }
                        start.on_hover_text("Введи время, например 1:15:30");
                        w::label(ui, p, "до", w::T_TEXT, true);
                        crate::w::number(ui,
                            w::time_field(b, 1)
                                .speed(0.25)
                                .range((*a + 0.5).min(offer.duration)..=offer.duration),
                        );
                    }
                });
                if let Some(range) = &mut selection.range {
                    ui.add_space(w::GAP_S);
                    preview::scrub(ui, p, range, offer.duration);
                }
                ui.add_space(w::GAP_M);
                ui.horizontal_wrapped(|ui| {
                    let seconds = selection.range.map_or(offer.duration, |(a, b)| b - a);
                    let valid = seconds >= 0.5 && seconds.is_finite();
                    go = w::button_dim(
                        ui,
                        p,
                        action_label(parts),
                        Kind::Accent,
                        !busy && valid,
                        false,
                    )
                    .on_hover_text(if parts.is_some() {
                        "Скачать и разделить выбранное видео на клипы"
                    } else {
                        "Скачать выбранное видео с озвучкой и открыть в редакторе"
                    })
                    .clicked()
                        && valid
                        && !busy;
                    let mut amount = if selection.range.is_some() {
                        format!("Загрузится отрывок · {}", fmt_offset(seconds))
                    } else {
                        "Загрузится вся запись".into()
                    };
                    if let Some(len) = parts {
                        amount.push_str(&format!(
                            " · Частей: {}",
                            crate::engine::slice_count(seconds, len)
                        ));
                    }
                    if offer.bandwidth > 0 {
                        let mb = seconds * offer.bandwidth as f64 / 8_000_000.;
                        let size = if mb > 1000. {
                            format!("{:.1} ГБ", mb / 1000.)
                        } else {
                            format!("{:.0} МБ", mb.max(1.))
                        };
                        amount.push_str(&format!("  ·  ≈ {size}"));
                    }
                    w::label(ui, p, amount, w::T_HINT, true);
                });
            });
            if let Some((at, _)) = selection.range
                && right > 0.
            {
                preview.show(ui, p, offer, at, right);
            }
        });
        if let Some((at, _)) = selection.range {
            if right == 0. {
                ui.add_space(w::GAP_S);
                preview.show(ui, p, offer, at, width.min(260.));
            }
        } else {
            *preview = Default::default();
        }
    });
    (go, help && !busy)
}

fn open_online(
    eng: &Engine,
    t: &Title,
    n: Number,
    offer: Offer,
    selection: Selection,
    parts: Option<u32>,
) {
    if eng.is_busy() {
        return;
    }
    let title = t.clone();
    eng.start(move |engine| {
        let result = players::retrieve(&engine, &title, n, offer, selection).map(|mut c| {
            let source = c.src.clone();
            Binding {
                id: title.id.clone(),
                number: n,
            }
            .bind(&mut c, title.label(n));
            (c, Box::new(title), n, source)
        });
        if !engine.stopped() {
            finish_source(&engine, result, parts);
        }
    });
}

fn finish_source(
    engine: &Engine,
    result: Result<(Clip, Box<Title>, Number, String), String>,
    parts: Option<u32>,
) {
    if let (Ok((clip, _, _, _)), Some(seconds)) = (&result, parts) {
        let path = clip.src.clone();
        engine.emit(Event::CinemaParts(result));
        engine.slice_recording(RecordingSource::FileOrUrl(path), &engine.cfg(), seconds);
    } else {
        engine.emit(Event::CinemaReady(result));
    }
}

fn video_link(input: &str) -> Result<String, &'static str> {
    let s = input.trim();
    if catalog::title_link(s).is_some() {
        return Err("Это карточка. Для редактора нужна ссылка на само видео.");
    }
    let u = url::Url::parse(s).map_err(|_| "Вставь полную ссылку на видео.")?;
    if !matches!(u.scheme(), "http" | "https")
        || !u.has_host()
        || !u.username().is_empty()
        || u.password().is_some()
    {
        return Err("Нужна ссылка HTTP или HTTPS без логина и пароля.");
    }
    Ok(u.to_string())
}

fn open_source(eng: &Engine, t: &Title, n: Number, source: String, parts: Option<u32>) {
    if eng.is_busy() {
        return;
    }
    let cfg = eng.cfg();
    let title = t.clone();
    eng.start(move |engine| {
        let result = crate::full_recording::retrieve(
            &engine,
            RecordingSource::FileOrUrl(source.clone()),
            cfg,
        )
        .map(|mut c| {
            Binding {
                id: title.id.clone(),
                number: n,
            }
            .bind(&mut c, title.label(n));
            (c, Box::new(title), n, source)
        });
        if !engine.stopped() {
            finish_source(&engine, result, parts);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn failed_provider_switch_keeps_range_and_voice() {
        let (tx,rx)=crossbeam_channel::bounded(1);
        tx.send(Err("offline".to_owned())).unwrap();
        let mut state=State {
            switching_provider:true,
            selection: Selection {voice:3,range:Some((25.,85.))},
            offer_job:Some(Job{rx,stop:Default::default()}),
            ..Default::default()
        };
        state.poll(&egui::Context::default(),&mut Shelf::default());
        assert_eq!(state.source_error,"offline");
        assert!(!state.switching_provider);
        assert_eq!(state.selection.voice,3);
        assert_eq!(state.selection.range,Some((25.,85.)));
    }

    #[test]
    fn cinema_actions_keep_editor_and_preserve_last_part() {
        assert_eq!(action_label(part_seconds(0, 0, 0)), "В редактор");
        assert_eq!(part_seconds(4, 1, 25), Some(85));
        assert_eq!(part_seconds(4, 0, 0), Some(1));
        assert_eq!(crate::engine::slice_count(172., 85), 3);
        for (index, seconds) in [(1, 60), (2, 120), (3, 180)] {
            assert_eq!(part_seconds(index, 0, 0), Some(seconds));
            assert_eq!(
                crate::engine::slice_count(361., seconds),
                360 / seconds as usize + 1
            );
        }
    }

    #[test]
    #[ignore = "requires isolated APPDATA and 172s synthetic film.mp4"]
    fn film_file_smoke() {
        use crate::store::{Config, Store};
        let root = std::path::PathBuf::from(std::env::var_os("FC_FILM_TEST").unwrap());
        assert_eq!(crate::store::app_dir(), root.join("profile/FastClipper"));
        let mut cfg = Config::default();
        cfg.out_dir = root.join("out").display().to_string();
        cfg.format = "horizontal".into();
        cfg.gpu_encode = false;
        let store = std::sync::Arc::new(std::sync::Mutex::new(Store { cfg, clips: vec![] }));
        let (tx, rx) = crossbeam_channel::unbounded();
        let engine = Engine::new(store.clone(), tx);
        let title = Title {
            id: "local-test".into(),
            name: "Тест".into(),
            ..Default::default()
        };
        for parts in [None, part_seconds(4, 1, 25)] {
            open_source(
                &engine,
                &title,
                Number::FILM,
                root.join("film.mp4").display().to_string(),
                parts,
            );
            let mut ok = false;
            loop {
                match rx.recv_timeout(std::time::Duration::from_secs(60)).unwrap() {
                    Event::Busy(false) => break,
                    Event::CinemaReady(Ok((c, _, _, _))) => {
                        assert!(parts.is_none());
                        assert!((c.duration - 172.).abs() < 0.1);
                        ok = true;
                    }
                    Event::CinemaReady(Err(e)) => panic!("{e}"),
                    Event::SliceFinished(r) => {
                        assert_eq!(r.unwrap(), (3, 3));
                        ok = true;
                    }
                    _ => {}
                }
            }
            assert!(ok);
        }
        let lock = store.lock().unwrap();
        assert_eq!(lock.clips.len(), 3);
        for (c, d) in lock.clips.iter().zip([85., 85., 2.]) {
            assert!((c.duration - d).abs() < 0.1, "{}", c.duration);
        }
    }

    #[test]
    fn distinguishes_source_from_catalog() {
        for value in [
            "https://www.kinopoisk.ru/film/258687/",
            "file:///tmp/x",
            "plain text",
            "https://u:pw@example.com/",
        ] {
            assert!(video_link(value).is_err());
        }
        assert_eq!(
            video_link(" https://example.com/v.mp4 ").unwrap(),
            "https://example.com/v.mp4"
        );
    }
}
