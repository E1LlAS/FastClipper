use super::*;
use crate::review::install::{self as pack, QWEN, SPEECH};
mod versions;

enum Completion {
    Message(String),
    Catalogue(R<versions::Report>),
}

pub(super) const FACE: &str = "ultraface-rfb640-8f4c6592.onnx";
#[derive(Clone, Copy)]
struct Model {
    spec: Spec,
    use_for: &'static str,
    bytes: u64,
}
fn catalog() -> Vec<Model> {
    let mut list = Vec::new();
    for mut spec in specs().into_iter().filter(|s| s.model()) {
        let (label, use_for, bytes) = match spec.name {
            "nudenet-320n-ir9.onnx" => (
                "NudeNet 320n · IR9",
                "Размытие 18+ во всех режимах · CPU / GPU",
                12_000_000,
            ),
            "nudenet-640m-ir9.onnx" => (
                "NudeNet 640m · IR9",
                "Точное и строгое размытие вместе с 320n · CPU / GPU",
                103_538_690,
            ),
            name if name.contains("parakeet") => (
                "Parakeet TDT 0.6B v3 · Q8_0",
                "Быстрая расшифровка, субтитры и команды · нужен Parakeet CLI",
                670_000_000,
            ),
            "ggml-large-v3-turbo-q5_0.bin" => (
                "Whisper large-v3-turbo · Q5_0",
                "Точная расшифровка, субтитры и команды · нужен Whisper CLI",
                574_041_195,
            ),
            _ => continue,
        };
        spec.label = label;
        list.push(Model {
            spec,
            use_for,
            bytes,
        });
    }
    list.push(Model {
        spec: Spec {
            name: FACE,
            label: "UltraFace RFB 640",
            hash: "8f4c659275977e7a3bfbfa339a9c769ad793df50f9c0baa8c14b11baa1646430",
            url: "",
        },
        use_for: "Поиск вебки · DirectX · копируется из приложения без скачивания",
        bytes: 1_588_012,
    });
    for (name, label, use_for) in [
        (
            SPEECH,
            "Модули речи",
            "Запускают Whisper и Parakeet на этом ПК",
        ),
        (
            QWEN,
            "Qwen3‑VL 2B Instruct",
            "Оценка клипов · 1,93 ГБ модель и 1,43 ГБ локальная Ollama",
        ),
    ] {
        list.push(Model {
            spec: Spec {
                name,
                label,
                hash: "",
                url: "",
            },
            bytes: pack::bytes(name),
            use_for,
        });
    }
    // A small built-in model is available first, then speech and the heavier downloads.
    list.sort_by_key(|m| match m.spec.name {
        FACE => 0,
        SPEECH => 1,
        "nudenet-320n-ir9.onnx" => 2,
        "ggml-large-v3-turbo-q5_0.bin" => 3,
        "nudenet-640m-ir9.onnx" => 4,
        QWEN => 5,
        _ => 6,
    });
    list
}
fn size(bytes: u64) -> String {
    if bytes == 0 {
        return "0 МБ".into();
    }
    if bytes >= 1_000_000_000 {
        format!("{:.2} ГБ", bytes as f64 / 1e9)
    } else {
        format!("{:.1} МБ", bytes as f64 / 1e6)
    }
    .replace('.', ",")
}
fn allowed(root: &Path, path: &Path) -> bool {
    let Some(app) = root.parent() else {
        return false;
    };
    let Some(parent) = path.parent() else {
        return false;
    };
    [app, &crate::storage::for_tools(root), parent]
        .iter()
        .all(|d| super::super::uninstall_plain_dir(d))
        && local(path)
        && path.is_file()
}
fn installed(root: &Path, s: Spec) -> Option<u64> {
    if pack::is_pack(s.name) {
        return pack::installed(root, s.name);
    }
    let path = s.target(root);
    if !allowed(root, &path) {
        return None;
    }
    fs::metadata(path).ok().map(|m| m.len())
}
fn remove(root: &Path, s: Spec, stop: &AtomicBool) -> R<()> {
    if pack::is_pack(s.name) {
        return pack::remove(root, s.name, stop);
    }
    let path = s.target(root);
    if !allowed(root, &path) {
        return Err("Нет локальной копии".into());
    }
    let before = path.metadata().map_err(err)?;
    inspect(s, &path, stop, true)?;
    check(stop)?;
    let now = path.metadata().map_err(err)?;
    if !allowed(root, &path)
        || before.len() != now.len()
        || before.modified().map_err(err)? != now.modified().map_err(err)?
    {
        return Err("Файл изменился".into());
    }
    fs::remove_file(path).map_err(err)
}
#[derive(Default)]
pub(super) struct Manager {
    pub(super) confirm: Vec<Spec>,
    all: bool,
    job: Option<(Arc<Progress>, mpsc::Receiver<Completion>)>,
    scanning: bool,
    version_action: bool,
    versions: Option<versions::Report>,
    message: String,
    deleting: bool,
    pub(in crate::app) external_qwen: bool,
    pub(in crate::app) stop_reviews: bool,
}
impl Manager {
    fn poll(&mut self) -> bool {
        let Some((_, rx)) = &self.job else {
            return false;
        };
        match rx.try_recv() {
            Ok(Completion::Message(msg)) => self.message = msg,
            Ok(Completion::Catalogue(Ok(report))) => self.versions = Some(report),
            Ok(Completion::Catalogue(Err(e))) => self.message = e,
            Err(mpsc::TryRecvError::Disconnected) => self.message = "Операция прервана".into(),
            Err(mpsc::TryRecvError::Empty) => return false,
        }
        self.job = None;
        self.deleting = false;
        // A read-only catalogue check must not change the setup flag, stop
        // clip scoring or force another Ollama connection attempt.
        !std::mem::take(&mut self.scanning)
    }
    pub(super) fn busy(&mut self, ui: &mut Ui, p: &Pal) -> bool {
        let Some((progress, _)) = &self.job else {
            return false;
        };
        ui.horizontal_wrapped(|ui| {
            ui.spinner();
            if let Ok(msg) = progress.current.lock() {
                w::wrap(
                    ui,
                    p,
                    if progress.stop.load(Relaxed) {
                        "Останавливаю…"
                    } else {
                        msg.as_str()
                    },
                    w::T_HINT,
                    true,
                );
            }
            if !self.deleting
                && !progress.stop.load(Relaxed)
                && w::button(ui, p, "Остановить", Kind::Soft).clicked()
            {
                progress.stop.store(true, Relaxed);
            }
        });
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(180));
        true
    }
    fn scan(&mut self, ctx: egui::Context) {
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(Progress::default());
        self.job = Some((progress.clone(), rx));
        self.message.clear();
        self.confirm.clear();
        self.versions = None;
        self.scanning = true;
        self.version_action = true;
        std::thread::spawn(move || {
            let result = versions::scan(&store::tools_dir(), &progress);
            let _ = tx.send(Completion::Catalogue(result));
            ctx.request_repaint();
        });
    }
    fn run(
        &mut self,
        ctx: egui::Context,
        items: Vec<Spec>,
        delete: bool,
        upgrade: Option<versions::Offer>,
    ) {
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(Progress::default());
        self.job = Some((progress.clone(), rx));
        self.message.clear();
        self.versions = None;
        self.deleting = delete;
        self.version_action = upgrade.is_some();
        self.stop_reviews = delete;
        self.confirm.clear();
        std::thread::spawn(move || {
            let root = store::tools_dir();
            if let Some(update) = upgrade
                && let Err(e) = update.check(&root, &progress.stop)
            {
                let _ = tx.send(Completion::Message(e));
                ctx.request_repaint();
                return;
            }
            let mut ok = 0;
            let mut errors = vec![];
            for (index, s) in items.iter().copied().enumerate() {
                if progress.stop.load(Relaxed) {
                    break;
                }
                let step = |msg: String| {
                    if let Ok(mut text) = progress.current.lock() {
                        *text = format!("{} из {} · {} · {msg}", index + 1, items.len(), s.label);
                    }
                };
                step("Проверка".into());
                let result = if delete {
                    remove(&root, s, &progress.stop)
                } else if pack::is_pack(s.name) {
                    pack::install(&root, s.name, &progress.stop, &step)
                } else {
                    let row = Row::new(s, &root, &progress);
                    if row.installed {
                        Ok(())
                    } else if row.repair {
                        Err("Файл повреждён. Восстанови в разделе «Программа».".into())
                    } else {
                        install_tracked(&root, &row, &progress.stop, &step, &|| false).map(|_| ())
                    }
                };
                match result {
                    Ok(()) => ok += 1,
                    Err(e) => errors.push(format!("{} — {e}", s.label)),
                }
            }
            let action = if progress.stop.load(Relaxed) {
                "Остановлено · завершено"
            } else if delete {
                "Удалено"
            } else {
                "Установлено"
            };
            let _ = tx.send(Completion::Message(format!(
                "{action} {ok} из {}. {}",
                items.len(),
                errors.join(" · ")
            )));
            ctx.request_repaint();
        });
    }
}
impl Drop for Manager {
    fn drop(&mut self) {
        if let Some((p, _)) = &self.job {
            p.stop.store(true, Relaxed);
        }
    }
}
impl Panel {
    pub(in crate::app) fn model_poll(&mut self) -> bool {
        self.models.poll()
    }
    pub(in crate::app) fn model_active(&self) -> bool {
        self.models.job.is_some()
    }
    pub(in crate::app) fn model_progress(&mut self, ui: &mut Ui, p: &Pal) -> bool {
        self.models.busy(ui, p)
    }
    pub(in crate::app) fn stopping(&self) -> bool {
        !self.models.scanning
            && self
                .models
                .job
                .as_ref()
                .is_some_and(|(p, _)| p.stop.load(Relaxed))
    }
    pub(in crate::app) fn stop_download(&mut self) {
        if let Some((p, _)) = &self.models.job
            && !self.models.deleting
            && !self.models.scanning
        {
            p.stop.store(true, Relaxed);
        }
    }
    pub(in crate::app) fn managed_delete_started(&mut self) -> bool {
        std::mem::take(&mut self.models.stop_reviews)
    }
    pub(in crate::app) fn external_rating(&mut self, available: bool) {
        self.models.external_qwen = available;
    }
    pub(in crate::app) fn model_install(&mut self, ui: &Ui, only: Option<&str>) -> bool {
        if self.job.is_some() || self.model_active() {
            return false;
        }
        let root = store::tools_dir();
        let todo = catalog()
            .into_iter()
            .map(|m| m.spec)
            .filter(|s| only.is_none_or(|name| name == s.name))
            .filter(|s| !(s.name == QWEN && self.models.external_qwen))
            .filter(|s| installed(&root, *s).is_none())
            .collect::<Vec<_>>();
        if !todo.is_empty() {
            self.start_models(ui, todo, false);
        }
        true
    }
    pub(in crate::app) fn models_ui(&mut self, ui: &mut Ui, p: &Pal) {
        let root = store::tools_dir();
        self.progress_ui(ui, p, true);
        let busy = self.job.is_some() || self.models.job.is_some();
        if !self.models.message.is_empty() {
            w::wrap(ui, p, &self.models.message, w::T_HINT, true);
        }
        let mut action = None;
        for m in catalog() {
            let spec = m.spec;
            let disk = installed(&root, spec);
            ui.separator();
            ui.push_id(spec.name, |ui| {
                ui.horizontal_wrapped(|ui| {
                    w::title(ui, p, spec.label, w::T_TEXT);
                    if self.models.external_qwen && spec.name == QWEN && disk.is_none() {
                        w::label(ui, p, "Уже в Ollama · 1,93 ГБ", w::T_HINT, true);
                    } else if let Some(len) = disk {
                        let status = if len.abs_diff(m.bytes) > m.bytes / 5 {
                            "Проверь файл"
                        } else {
                            "На диске"
                        };
                        w::label(ui, p, format!("{status} · {}", size(len)), w::T_HINT, true);
                        if !busy
                            && w::button_sized(ui, p, "✕", Kind::Ghost, 32.)
                                .on_hover_text(format!("Удалить {}", spec.label))
                                .clicked()
                        {
                            self.models.all = false;
                            self.models.confirm = vec![spec];
                        }
                    } else {
                        w::label(ui, p, format!("≈ {}", size(m.bytes)), w::T_HINT, true);
                        if !busy && w::button(ui, p, "Установить", Kind::Soft).clicked() {
                            action = Some(vec![spec]);
                        }
                    }
                });
                let desc = if spec.name == QWEN && self.models.external_qwen && disk.is_none() {
                    "Внешняя модель. FastClipper не удаляет файлы общей Ollama."
                } else {
                    m.use_for
                };
                w::wrap(ui, p, desc, w::T_HINT, true);
                if !self.models.all
                    && self.models.confirm.len() == 1
                    && self.models.confirm[0].name == spec.name
                    && !busy
                {
                    self.confirm_models(ui, p);
                }
            });
        }
        if let Some(items) = action {
            self.start_models(ui, items, false);
        }
    }
    fn start_models(&mut self, ui: &Ui, items: Vec<Spec>, delete: bool) {
        self.rows.clear();
        self.summary.clear();
        self.models.run(ui.ctx().clone(), items, delete, None);
        ui.ctx().request_repaint();
    }
    fn confirm_models(&mut self, ui: &mut Ui, p: &Pal) {
        let items = &self.models.confirm;
        let bytes = items
            .iter()
            .filter_map(|s| installed(&store::tools_dir(), *s))
            .sum();
        let names = items.iter().map(|s| s.label).collect::<Vec<_>>().join(", ");
        w::wrap(
            ui,
            p,
            format!(
                "Удалить {names} ({})? Клипы и исходники сохранятся.",
                size(bytes)
            ),
            w::T_TEXT,
            false,
        );
        ui.horizontal_wrapped(|ui| {
            if w::button(ui, p, "Да, удалить", Kind::Danger).clicked() {
                self.start_models(ui, self.models.confirm.clone(), true);
            }
            if w::button(ui, p, "Отмена", Kind::Soft).clicked() {
                self.models.confirm.clear();
            }
        });
    }
    pub(in crate::app) fn model_summary(&mut self, ui: &mut Ui, p: &Pal) {
        let root = store::tools_dir();
        let mut added = vec![];
        let mut missing = vec![];
        let mut disk = 0;
        let mut left = 0;
        for m in catalog() {
            if self.models.external_qwen
                && m.spec.name == QWEN
                && installed(&root, m.spec).is_none()
            {
                continue;
            }
            if let Some(bytes) = installed(&root, m.spec) {
                disk += bytes;
                added.push(m.spec);
            } else {
                left += m.bytes;
                missing.push(m.spec);
            }
        }
        w::title(
            ui,
            p,
            format!("Общий размер моделей FastClipper · ≈ {}", size(disk + left)),
            w::T_HEAD,
        );
        w::wrap(
            ui,
            p,
            format!(
                "Установлено {} из {} · Занято {} · Осталось установить ≈ {}",
                added.len(),
                added.len() + missing.len(),
                size(disk),
                size(left)
            ),
            w::T_TEXT,
            false,
        );
        let free = crate::twitch::download_space::available_on(&store::models_dir())
            .ok()
            .flatten();
        if let Some(bytes) = free {
            w::label(
                ui,
                p,
                format!("Свободно на диске · {}", size(bytes)),
                w::T_HINT,
                true,
            );
        }
        if self.job.is_some() || self.models.busy(ui, p) {
            return;
        }
        let mut scan = false;
        ui.horizontal_wrapped(|ui| {
            if !missing.is_empty() && w::button(ui, p, "Установить все", Kind::Accent).clicked()
            {
                if free.is_some_and(|v| v < left) {
                    self.models.message = "Недостаточно места на диске".into();
                } else {
                    self.start_models(ui, missing, false);
                }
            }
            scan = w::button(ui, p, "Проверить версии", Kind::Soft)
                .on_hover_text(
                    "Сверить локальные файлы с каталогом этой версии FastClipper. Без скачивания.",
                )
                .clicked();
            if !added.is_empty() && w::button(ui, p, "Удалить все", Kind::Danger).clicked()
            {
                self.models.all = true;
                self.models.confirm = added;
            }
        });
        if scan {
            self.models.scan(ui.ctx().clone());
            ui.ctx().request_repaint();
            return;
        }
        if self.models.versions.is_some() {
            w::label(
                ui,
                p,
                concat!("Встроенный каталог FastClipper ", env!("CARGO_PKG_VERSION")),
                w::T_HINT,
                true,
            );
            self.version_report(ui, p, free);
        }
        if self.models.all && !self.models.confirm.is_empty() {
            self.confirm_models(ui, p);
        }
    }

    // Both settings pages use the same worker, cancellation flag and last
    // report. Rendering these controls must not touch the model files or disk.
    pub(in crate::app) fn model_updates(&mut self, ui: &mut Ui, p: &Pal, locked: bool) {
        if self.models.busy(ui, p) {
            return;
        }
        if locked || self.job.is_some() {
            let hint = if locked {
                "Проверь доступ к папке моделей и дождись завершения операций с хранилищем."
            } else {
                "Дождись завершения поиска компонентов."
            };
            w::wrap(ui, p, hint, w::T_HINT, true);
            return;
        }
        if self.models.version_action && !self.models.message.is_empty() {
            w::wrap(ui, p, &self.models.message, w::T_HINT, false);
        }
        if w::button(ui, p, "Проверить обновления моделей", Kind::Soft).clicked()
        {
            self.models.scan(ui.ctx().clone());
            ui.ctx().request_repaint();
            return;
        }
        self.version_report(ui, p, None);
    }

    fn version_report(&mut self, ui: &mut Ui, p: &Pal, free: Option<u64>) {
        if let Some(report) = &mut self.models.versions {
            if let Some(offer) = report.display(ui, p, free) {
                self.rows.clear();
                self.summary.clear();
                self.models
                    .run(ui.ctx().clone(), vec![offer.next.spec], false, Some(offer));
                ui.ctx().request_repaint();
            }
        }
    }
}
#[test]
fn storage_updates_are_read_only_until_requested() {
    fn has_button(shape: &egui::Shape) -> bool {
        match shape {
            egui::Shape::Text(t) => t.galley.text().contains("Проверить обновления моделей"),
            egui::Shape::Vec(group) => group.iter().any(has_button),
            _ => false,
        }
    }
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let palette = w::palette("dark");
    let mut panel = Panel::default();
    for locked in [false, true, false] {
        let mut frame = ctx.run_ui(egui::RawInput::default(), |ui| {
            panel.model_updates(ui, &palette, locked);
        });
        let button = frame.shapes.iter().any(|entry| has_button(&entry.shape));
        frame.textures_delta.clear();
        assert_eq!(button, !locked);
        assert!(!panel.tasks() && panel.models.versions.is_none() && !panel.models.scanning);
    }
}

#[test]
fn catalog_counts_shared_models_once() {
    let items = catalog();
    let names: HashSet<_> = items.iter().map(|m| m.spec.name).collect();
    assert_eq!(names.len(), items.len());
    assert_eq!(items.len(), 7);
    assert_eq!(size(items.iter().map(|m| m.bytes).sum()), "4,74 ГБ");
    assert!(!store::Config::default().neural_enabled);
}
#[test]
fn model_lifecycle_is_local_and_selective() {
    let d = crate::live::SessionDir::new("model-manager").unwrap();
    let root = d.0.join("tools");
    let s = catalog()
        .into_iter()
        .find(|m| m.spec.name == FACE)
        .unwrap()
        .spec;
    let progress = Progress::default();
    let row = Row::new(s, &root, &progress);
    install_tracked(&root, &row, &progress.stop, &|_| {}, &|| false).unwrap();
    assert_eq!(installed(&root, s), Some(1_588_012));
    let other = d.0.join("models/keep.mp4");
    fs::write(&other, b"keep").unwrap();
    assert!(remove(&root, s, &AtomicBool::new(true)).is_err());
    remove(&root, s, &progress.stop).unwrap();
    assert_eq!(installed(&root, s), None);
    fs::write(s.target(&root), b"foreign").unwrap();
    assert!(remove(&root, s, &progress.stop).is_err());
    assert_eq!(fs::read(s.target(&root)).unwrap(), b"foreign");
    assert_eq!(fs::read(other).unwrap(), b"keep");
}
