//! The UI queues intent. The host supplies live references only on dispatch,
//! once for the preview and again for the actual cleanup.
use super::*;
use crate::edit::studio::models::{ALL, Model};
use checked::Stamp;
use inventory::{CATEGORIES, Entry, Inventory, Protected};
use std::time::Instant;

struct VerifiedModel {
    model: Model,
    path: PathBuf,
    stamp: Stamp,
}
enum Confirmation {
    Cache(usize, Vec<Entry>),
    Model(VerifiedModel),
}
enum Job {
    Scan,
    Refresh,
    Move(PathBuf, bool),
    Review(usize, Arc<Inventory>),
    Purge(Vec<Entry>),
    Automatic(Limits),
    Verify(Model, bool),
    Remove(VerifiedModel),
    Install(Model),
}
enum Message {
    Info(String),
    Done(Box<Completion>),
}
struct Completion {
    result: R<(String, Option<Confirmation>)>,
    inventory: Option<Arc<Inventory>>,
}

pub(super) fn verified(path: &Path, size: u64, sum: &str, stop: &AtomicBool) -> R<Stamp> {
    let bad = crate::t("Файл не удалось подтвердить, он сохранён. Нажми «Показать файл», перенеси его в другую папку, затем нажми «Обновить список» и «Установить».");
    let (mut file, stamp) = checked::read(path).map_err(|_| bad)?;
    if stamp.size != size
        || checked::digest(&mut file, stop)? != sum
        || checked::stamp(&file).ok() != Some(stamp)
    {
        return Err(bad.into());
    }
    Ok(stamp)
}

fn run_job(
    job: Job,
    mut protected: Protected,
    stop: &AtomicBool,
    tx: &mpsc::Sender<Message>,
) -> R<(String, Option<Confirmation>)> {
    let mut state = roots::current();
    let info = |text| {
        let _ = tx.send(Message::Info(text));
    };
    checked::check(stop)?;
    if matches!(
        &job,
        Job::Move(_, false) | Job::Review(..) | Job::Purge(..) | Job::Automatic(..)
    ) {
        protected.include_catalog(&state, stop)?;
    }
    let note = match job {
        Job::Scan => String::new(),
        Job::Refresh => {
            let refreshed = roots::State::load(state.profile.clone(), Some(&state));
            if let Some(reason) = &refreshed.error {
                return Err(reason.clone());
            }
            let offline = refreshed.offline(true) || refreshed.offline(false);
            checked::check(stop)?;
            roots::set(refreshed);
            if offline {
                crate::t("Одна из выбранных папок недоступна. Пути сохранены.")
            } else {
                crate::t("Папки снова доступны.")
            }
            .to_owned()
        }
        Job::Move(base, models) => {
            info(crate::t("Сверяю папки и свободное место…").into());
            let mut last = None;
            let mut phase = String::new();
            transfer::relocate(
                &mut state,
                &base,
                models,
                &protected,
                stop,
                |stage, done, total| {
                    let now = Instant::now();
                    if stage != phase
                        || last.is_none_or(|t| now.duration_since(t) > Duration::from_millis(150))
                    {
                        last = Some(now);
                        phase = stage.into();
                        info(crate::tf!("{stage} · {} из {}", human(done), human(total)));
                    }
                },
                |updated| roots::set(updated.clone()),
            )?
        }
        Job::Review(i, rows) => {
            let plan = inventory::preview(&state, &rows.buckets[i].candidates, &protected, stop)?;
            if plan.is_empty() {
                return Err(
                    crate::t("Все файлы этой категории используются, изменились или не прошли проверку.").into(),
                );
            }
            return Ok((
                crate::t("Проверь список перед очисткой.").into(),
                Some(Confirmation::Cache(i, plan)),
            ));
        }
        Job::Purge(plan) => inventory::purge(&state, &plan, &protected, stop)?,
        Job::Automatic(limits) => {
            state.ready(false)?;
            let rows = Inventory::scan(&state, stop)?;
            let candidates = rows
                .buckets
                .into_iter()
                .flat_map(|bucket| bucket.candidates)
                .filter(|e| !protected.contains(&e.path))
                .collect();
            let expired = inventory::expired(candidates, &limits, SystemTime::now());
            let result = inventory::purge(&state, &expired, &protected, stop)?;
            crate::diagnostics::record(format_args!("Автоочистка | {result}"));
            result
        }
        Job::Verify(model, remove) => {
            state.ready(true)?;
            let path = state.root(true).join(model.file());
            if remove && protected.contains(&path) {
                return Err(crate::t("Модель используется проектом. Удаление недоступно.").into());
            }
            let stamp = verified(&path, model.size(), model.digest(), stop)?;
            let note = crate::tf!(
                "{} · размер и SHA-256 совпадают с текущей поставкой.",
                model.label()
            );
            return Ok((
                note,
                remove.then_some(Confirmation::Model(VerifiedModel { model, path, stamp })),
            ));
        }
        Job::Remove(VerifiedModel { model, path, stamp }) => {
            state.ready(true)?;
            if path != state.root(true).join(model.file())
                || protected.contains(&path)
                || stamp.size != model.size()
            {
                return Err(crate::t("Модель используется или папка изменилась. Удаление отменено.").into());
            }
            checked::remove(&path, stamp, model.digest(), stop)?;
            crate::tf!("{} удалена. Её можно установить заново.", model.label())
        }
        Job::Install(model) => {
            state.ready(true)?;
            let root = state.root(true);
            let path = root.join(model.file());
            if !checked::absent(&path) || protected.contains(&path) {
                return Err(crate::t("Путь занят или используется проектом. Существующий файл сохранён.").into());
            }
            if checked::absent(&root) {
                fs::create_dir(&root).map_err(|e| store::disk_hint(&e))?;
            }
            let _guard = checked::locked_directory(
                &root,
                checked::directory(&root).map_err(|e| store::disk_hint(&e))?,
            )?;
            let saved = model.download(stop, &info)?;
            if saved != path {
                return Err(crate::t("Папка моделей изменилась. Проверь установленный файл.").into());
            }
            verified(&path, model.size(), model.digest(), stop)?;
            crate::tf!("{} установлена и проверена.", model.label())
        }
    };
    Ok((note, None))
}

#[derive(Default)]
pub(crate) struct Panel {
    rx: Option<mpsc::Receiver<Message>>,
    stop: Arc<AtomicBool>,
    rows: Option<Arc<Inventory>>,
    status: String,
    confirm: Option<Confirmation>,
    pending: Option<Job>,
    auto: Option<Limits>,
    retry: Option<Instant>,
    exclusive: bool,
    inputs: [String; 2],
    initialized: bool,
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.stop();
    }
}
impl Panel {
    pub fn new(limits: Limits) -> Self {
        let auto = (limits.max_gb > 0 || limits.age > 0).then_some(limits);
        let mut panel = Self::default();
        panel.auto = auto;
        panel
    }
    pub fn active(&self) -> bool {
        self.rx.is_some() || self.pending.is_some()
    }
    pub fn exclusive(&self) -> bool {
        self.exclusive || self.pending.is_some()
    }
    pub(crate) fn status(&self) -> &str {
        if self.pending.is_some() {
            crate::t("Проверяю доступ к хранилищу…")
        } else if self.rx.is_some() && self.stop.load(Relaxed) {
            crate::t("Останавливаю операцию и проверяю файлы…")
        } else {
            &self.status
        }
    }
    pub fn stop(&mut self) {
        self.auto = None;
        self.pending = None;
        self.stop.store(true, Relaxed);
    }
    pub fn needs_paths(&self) -> bool {
        self.rx.is_none()
            && (self.pending.is_some()
                || self.auto.is_some() && self.retry.is_none_or(|t| t <= Instant::now()))
    }
    pub fn dispatch(&mut self, paths: R<Vec<String>>) {
        if !self.needs_paths() {
            return;
        }
        let paths = match paths {
            Ok(paths) => paths,
            Err(reason) => {
                if self.pending.take().is_none() {
                    self.retry = Some(Instant::now() + Duration::from_secs(5));
                }
                self.status = crate::tf!("Хранилище не изменено. {reason}");
                return;
            }
        };
        let job = self
            .pending
            .take()
            .or_else(|| self.auto.take().map(Job::Automatic));
        if let Some(job) = job {
            self.run(job, paths);
        }
    }
    fn request(&mut self, job: Job) {
        if self.active() {
            return;
        }
        self.confirm = None;
        // A delayed startup sweep must never run on a newly selected or
        // reconnected drive in response to an unrelated user action.
        self.auto = None;
        self.pending = Some(job);
    }
    fn run(&mut self, job: Job, paths: Vec<String>) {
        if self.rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.confirm = None;
        self.stop = Arc::new(AtomicBool::new(false));
        let stop = self.stop.clone();
        let exclusive = !matches!(&job, Job::Scan);
        let rescan = !matches!(&job, Job::Review(..) | Job::Verify(..) | Job::Automatic(..));
        self.exclusive = exclusive;
        self.status = crate::t("Проверяю файлы…").into();
        std::thread::spawn(move || {
            let result = (|| {
                let _guard = if exclusive {
                    Some(
                        roots::MUTATION
                            .try_lock()
                            .map_err(|_| crate::t("Хранилище уже используется. Повтори после завершения операции."))?,
                    )
                } else {
                    None
                };
                let protected = Protected::from_paths(paths, &stop)?;
                run_job(job, protected, &stop, &tx)
            })();
            let inventory = if rescan && !stop.load(Relaxed) {
                Inventory::scan(&roots::current(), &stop).ok()
            } else {
                None
            };
            let _ = tx.send(Message::Done(Box::new(Completion {
                result,
                inventory: inventory.map(Arc::new),
            })));
        });
    }
    pub fn tick(&mut self, ui: &egui::Ui) {
        if self.pending.is_some() {
            ui.ctx().request_repaint();
        }
        if let Some(t) = self.retry
            && self.auto.is_some()
        {
            ui.ctx()
                .request_repaint_after(t.saturating_duration_since(Instant::now()));
        }
        if let Some(rx) = &self.rx {
            loop {
                match rx.try_recv() {
                    Ok(Message::Info(text)) => self.status = text,
                    Ok(Message::Done(completion)) => {
                        let Completion { result, inventory } = *completion;
                        if let Some(rows) = inventory {
                            self.rows = Some(rows);
                        }
                        self.rx = None;
                        self.exclusive = false;
                        match result {
                            Ok((message, confirm)) => {
                                self.status = message;
                                self.confirm = confirm;
                            }
                            Err(message) => self.status = message,
                        }
                        break;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.rx = None;
                        self.exclusive = false;
                        self.status = crate::t("Операция прервана. Обнови список файлов.").into();
                        break;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                }
            }
            ui.ctx().request_repaint_after(Duration::from_millis(150));
        }
    }

    fn header(&mut self, ui: &mut egui::Ui, p: &w::Pal, active: bool, model_only: bool) {
        if !self.initialized && !self.active() {
            self.initialized = true;
            if self.rows.is_none() {
                self.run(Job::Scan, vec![]);
            }
        }
        let state = roots::current();
        if let Some(reason) = &state.error {
            w::wrap(ui, p, reason.clone(), w::T_HINT, true);
        }
        for model in [false, true] {
            if state.offline(model)
                && let Some(path) = state.selected.path(model)
            {
                w::wrap(
                    ui,
                    p,
                    crate::tf!(
                        "Диск недоступен. Сохранён путь {}. Временно используется {}.",
                        path.display(),
                        state.root(model).display()
                    ),
                    w::T_HINT,
                    true,
                );
            }
        }
        ui.horizontal_wrapped(|ui| {
            if self.active() {
                ui.spinner();
                if self.stop.load(Relaxed) {
                    w::label(ui, p, crate::t("Останавливаю и проверяю файлы…"), w::T_HINT, true);
                } else if w::button(ui, p, "Остановить", w::Kind::Soft).clicked() {
                    self.stop();
                }
            } else if !model_only || self.rows.is_none() || !self.status.is_empty() || state.error.is_some() || state.offline(true) {
                if w::button(ui, p, "Обновить список", w::Kind::Soft).clicked() {
                    self.run(Job::Scan, vec![]);
                }
                if !active && (!model_only || state.offline(true)) && w::button(ui, p, "Проверить диски", w::Kind::Soft).clicked() {
                    self.request(Job::Refresh);
                }
            }
        });
        if !self.status.is_empty() {
            w::wrap(ui, p, self.status.clone(), w::T_HINT, true);
        }
        if let Some(rows) = &self.rows
            && rows.skipped > 0
        {
            w::wrap(
                ui,
                p,
                crate::tf!(
                    "Недоступных файлов, папок или ссылок: {}. Объём показан частично.",
                    rows.skipped
                ),
                w::T_HINT,
                true,
            );
        }
        if active {
            w::wrap(
                ui,
                p,
                crate::t("Изменения доступны после завершения обработки."),
                w::T_HINT,
                true,
            );
        }
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        p: &w::Pal,
        limits: &mut Limits,
        active: bool,
        updates: impl FnOnce(&mut egui::Ui, bool),
    ) {
        self.header(ui, p, active, false);
        let busy = active || self.active();
        let label_width = (ui.available_width() * 0.39).min(w::FORM_LABEL);
        if let Some(rows) = self.rows.clone() {
            let total = rows
                .buckets
                .iter()
                .fold(0u64, |sum, b| sum.saturating_add(b.size));
            w::title(ui, p, crate::tf!("На диске · {}", human(total)), w::T_HEAD);
            for (i, label) in CATEGORIES.iter().enumerate() {
                let group = &rows.buckets[i];
                ui.push_id(i, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = w::GAP_L;
                        w::form_label(ui, p, label, label_width, false);
                        w::label(ui, p, human(group.size), w::T_TEXT, false);
                        if !busy && !group.candidates.is_empty() {
                            let room = ui.available_rect_before_wrap().width();
                            ui.add_space((room - w::button_width(ui, "Очистить") - 1.).max(0.));
                            if w::button(ui, p, "Очистить", w::Kind::Soft).clicked() {
                                self.request(Job::Review(i, rows.clone()));
                            }
                        }
                    })
                });
            }
        }
        if let Some(Confirmation::Cache(i, files)) = &self.confirm {
            let bytes = files.iter().fold(0u64, |sum, e| sum.saturating_add(e.stamp.size));
            w::wrap(
                ui,
                p,
                crate::tf!(
                    "{} · {} файлов · освободится до {}",
                    CATEGORIES[*i],
                    files.len(),
                    human(bytes)
                ),
                w::T_TEXT,
                false,
            );
            egui::ScrollArea::vertical()
                .id_salt("storage-preview")
                .max_height(146.)
                .show_rows(ui, 20., files.len(), |ui, range| {
                    for n in range {
                        let path = files[n].path.display().to_string();
                        ui.add(egui::Label::new(path.as_str()).truncate())
                            .on_hover_text(path);
                    }
                });
            ui.horizontal_wrapped(|ui| {
                if !busy
                    && w::button(ui, p, "Подтвердить очистку", w::Kind::Danger).clicked()
                    && let Some(Confirmation::Cache(_, files)) = self.confirm.take()
                {
                    self.request(Job::Purge(files));
                }
                if w::button(ui, p, "Отмена", w::Kind::Soft).clicked() {
                    self.confirm = None;
                }
            });
        }
        w::wrap(
            ui,
            p,
            crate::t("Очистка касается только проверенного кэша. Исходники, проекты, временные видео и неизвестные файлы сохраняются. Модели доступны в разделе «Нейросети»."),
            w::T_HINT,
            true,
        );
        ui.separator();
        let state = roots::current();
        w::title(ui, p, crate::t("Обновления моделей"), w::T_TEXT);
        w::wrap(
            ui,
            p,
            crate::tf!(
                "Сверка по SHA-256 с каталогом FastClipper {} без интернета. Для прежних наборов Whisper можно установить новую модель рядом.",
                env!("CARGO_PKG_VERSION")
            ),
            w::T_HINT,
            true,
        );
        updates(
            ui,
            self.exclusive() || state.offline(true) || state.error.is_some(),
        );
        ui.separator();
        w::title(ui, p, crate::t("Автоочистка при запуске"), w::T_TEXT);
        limits.age = limits.age.min(3);
        w::seg_fit(
            ui,
            p,
            "cache_age",
            &["Выключена", "7 дней", "14 дней", "30 дней"],
            &mut limits.age,
        );
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = w::GAP_L;
            w::form_label(ui, p, "Лимит кэша", label_width, false);
            w::slider_u32(ui, &mut limits.max_gb, 0, 100, crate::t(" ГБ"));
            w::label(ui, p, crate::t("0 — без ограничения"), w::T_HINT, true);
        });
        if self.auto.is_some() {
            self.auto = (limits.max_gb > 0 || limits.age > 0).then(|| limits.clone());
        }
        for (model, title) in [(false, crate::t("Перенести кэш")), (true, crate::t("Перенести модели"))]
        {
            ui.push_id(("storage-root", model), |ui| {
                ui.separator();
                w::title(
                    ui,
                    p,
                    if model {
                        crate::t("Папка моделей")
                    } else {
                        crate::t("Папка кэша")
                    },
                    w::T_TEXT,
                );
                w::wrap(ui, p, state.root(model).display().to_string(), w::T_HINT, true);
                let editable = !busy && !state.offline(model) && state.error.is_none();
                ui.horizontal_wrapped(|ui| {
                    let input = &mut self.inputs[usize::from(model)];
                    // Keep the Browse button aligned between the two paths even
                    // when only one destination has been entered.
                    let actions = w::button_width(ui, "Обзор…")
                        + w::button_width(ui, "Перенести кэш").max(w::button_width(ui, "Перенести модели"))
                        + ui.spacing().item_spacing.x * 2.;
                    let width = (ui.available_width() - actions - 1.).max(130.);
                    ui.allocate_ui_with_layout(
                        egui::vec2(width, w::CTL_H),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| w::input_ex(ui, p, input, "Папка назначения", width, false, editable),
                    );
                    if editable
                        && w::button(ui, p, "Обзор…", w::Kind::Soft).clicked()
                        && let Some(base) = rfd::FileDialog::new().pick_folder()
                    {
                        *input = base.to_string_lossy().to_string();
                    }
                    if editable
                        && !input.trim().is_empty()
                        && w::button(ui, p, title, w::Kind::Accent).clicked()
                    {
                        let base = PathBuf::from(input.trim().trim_matches('"'));
                        self.request(Job::Move(base, model));
                    }
                });
            });
        }
        w::wrap(
            ui,
            p,
            crate::t("В выбранной папке будет создан новый каталог. После сверки копии исходные модели и файлы проектов останутся на прежнем месте."),
            w::T_HINT,
            true,
        );
    }

    pub fn model_controls(&mut self, ui: &mut egui::Ui, p: &w::Pal, active: bool, enabled: bool) {
        if self.rows.is_none() {
            self.header(ui,p,active,true);
            return
        }
        let state = roots::current();
        let busy = active || self.active() || state.offline(true) || state.error.is_some();
        let Some(rows) = self.rows.clone() else { return };
        for &model in ALL {
            ui.push_id(model.file(), |ui| {
                let path = state.root(true).join(model.file());
                let installed = rows.models.get(&path);
                ui.add_space(w::GAP_XS);
                ui.separator();
                ui.add_space(w::GAP_XS);
                let action=match model {
                    Model::Person=>crate::t("Автокадрирование по человеку"),
                    Model::Portrait=>crate::t("Удаление фона вебки"),
                    Model::Voice=>crate::t("Отделение голоса"),
                    Model::Speaker=>crate::t("Цвет субтитров по голосу"),
                    Model::Yamnet=>crate::t("Распознавание звуков"),
                    Model::UltraFace=>crate::t("Поиск вебки на видеокарте"),
                };
                let line = ui.scope(|ui| {
                    w::model_heading(ui, p, action, model.label());
                    if let Some(file) = installed {
                        let same = file.size == model.size();
                        let label = if same { crate::t("На диске") } else { crate::t("Размер отличается") };
                        let detail = format!("{label} · {}", human(file.size));
                        w::model_details(ui, p, &detail, false, &["Удалить…", "Проверить", "Показать файл"], |ui| {
                            if same && !busy && w::button(ui, p, "Удалить…", w::Kind::Ghost).clicked() {
                                self.request(Job::Verify(model, true));
                            }
                            if !busy && w::button(ui, p, "Проверить", w::Kind::Soft).clicked() {
                                self.request(Job::Verify(model, false));
                            }
                            if w::button(ui, p, "Показать файл", w::Kind::Soft).clicked() {
                                crate::app::reveal(&path.to_string_lossy());
                            }
                        });
                    } else {
                        w::model_details(ui, p, &human(model.size()), false, &["Скачать"], |ui| {
                            let locked = if !enabled {
                                Some(crate::t("Сначала включи «Использовать нейросети»."))
                            } else if busy {
                                Some(crate::t("Дождись завершения текущей операции."))
                            } else { None };
                            if w::feature_button(ui, p, "Скачать", w::Kind::Soft, locked).clicked() {
                                self.request(Job::Install(model));
                            }
                        });
                    }
                });
                line.response.on_hover_text(model.description());
                if installed.is_some_and(|file| file.size != model.size()) {
                    if !busy && w::setup_link(ui, p, "Обновить список").clicked() {
                        self.run(Job::Scan, vec![]);
                    }
                    w::wrap(ui, p, crate::t("Нажми «Показать файл» и перемести его в другую папку. Затем обнови список и нажми «Скачать»."), w::T_HINT, true);
                }
                if let Some(Confirmation::Model(item)) = &self.confirm
                    && item.model == model
                {
                    w::wrap(
                        ui,
                        p,
                        crate::tf!(
                            "Удалить {} ({})? Файл проверен по SHA-256.",
                            item.path.display(),
                            human(item.stamp.size)
                        ),
                        w::T_TEXT,
                        false,
                    );
                    ui.horizontal_wrapped(|ui| {
                        if !busy
                            && w::button(ui, p, "Удалить модель", w::Kind::Danger).clicked()
                            && let Some(Confirmation::Model(item)) = self.confirm.take()
                        {
                            self.request(Job::Remove(item));
                        }
                        if w::button(ui, p, "Отмена", w::Kind::Soft).clicked() {
                            self.confirm = None;
                        }
                    });
                }
            });
        }
        if busy || !self.status.is_empty() || rows.skipped > 0 {
            self.header(ui, p, active, true);
        }
    }
}
