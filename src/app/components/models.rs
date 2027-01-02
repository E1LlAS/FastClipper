use super::*;
use crate::review::install::{self as pack, QWEN, SPEECH};
mod speech;
#[cfg(test)]
mod ui_tests;
mod versions;

enum Completion {
    Message(String, bool),
    Catalogue(R<Box<versions::Report>>),
}

pub(super) const FACE: &str = "ultraface-rfb640-8f4c6592.onnx";
#[derive(Clone, Copy)]
struct Model {
    spec: Spec,
    use_for: &'static str,
    bytes: u64,
}
pub(super) fn tiny_spec() -> Spec {
    Spec {
        name: subs::tiny::FILE,
        label: "TinyASR · RU / EN / UK",
        hash: subs::tiny::SHA256,
        url: "",
    }
}
fn catalog() -> Vec<Model> {
    let mut list = Vec::new();
    for mut spec in specs().into_iter().filter(|s| s.model()) {
        let (label, use_for, bytes) = match spec.name {
            "nudenet-320n-ir9.onnx" => (
                "NudeNet 320n · IR9",
                crate::t("Размытие 18+ во всех режимах · CPU / GPU"),
                12_000_000,
            ),
            "nudenet-640m-ir9.onnx" => (
                "NudeNet 640m · IR9",
                crate::t("Точное и строгое размытие вместе с 320n · CPU / GPU"),
                103_538_690,
            ),
            subs::tiny::FILE => (
                spec.label,
                crate::t("По умолчанию для клипов, субтитров, расшифровок и команд"),
                subs::tiny::BYTES,
            ),
            "ggml-large-v3-turbo-q5_0.bin" => (
                "Whisper large-v3-turbo · Q5_0",
                crate::t("Для шумных записей · нужен модуль Whisper"),
                subs::WHISPER_BYTES,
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
        use_for: crate::t("Поиск вебки · DirectX · копируется из приложения без скачивания"),
        bytes: 1_588_012,
    });
    for (name, label, use_for) in [
        (
            SPEECH,
            "Whisper CLI",
            crate::t("Нужен только для распознавания через Whisper"),
        ),
        (
            pack::BGE,
            "BGE-M3",
            crate::t("Поиск по фразам и расшифровкам на компьютере"),
        ),
        (
            pack::UPSCALE,
            "Real-ESRGAN AnimeVideo v3",
            crate::t("Увеличение вдвое · нужна видеокарта с Vulkan"),
        ),
        (
            QWEN,
            "Qwen3‑VL 2B Instruct",
            crate::t("Оценка клипов и перевод субтитров · модель 1,93 ГБ и локальная Ollama 1,43 ГБ"),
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
    // Keep the two speech choices together at the top of the list.
    list.sort_by_key(|m| match m.spec.name {
        subs::tiny::FILE => 0,
        "ggml-large-v3-turbo-q5_0.bin" => 1,
        SPEECH => 2,
        pack::BGE => 3,
        FACE => 4,
        "nudenet-320n-ir9.onnx" => 5,
        "nudenet-640m-ir9.onnx" => 6,
        pack::UPSCALE => 7,
        QWEN => 8,
        _ => 9,
    });
    list
}
/// One explicit install covers both required files on an empty profile.
/// A partial installation keeps both rows so only the missing part is offered.
fn whisper_bundle(models: &[Model], root: &Path) -> Option<Model> {
    let runtime = models.iter().find(|m| m.spec.name == SPEECH)?;
    let weights = models.iter().find(|m| m.spec.name == subs::MODELS[1].1)?;
    (installed(root, runtime.spec).is_none() && installed(root, weights.spec).is_none())
        .then_some(*runtime)
}

pub(in crate::app) fn size(bytes: u64) -> String {
    if bytes == 0 {
        return crate::t("0 МБ").into();
    }
    let formatted = if bytes >= 1_000_000_000 {
        crate::tf!("{:.2} ГБ", bytes as f64 / 1e9)
    } else {
        crate::tf!("{:.1} МБ", bytes as f64 / 1e6)
    };
    if crate::i18n::english() {
        formatted
    } else {
        formatted.replace('.', ",")
    }
}

/// All entry points use the function as the primary text. Right aligned
/// names may move to their own line, never overlap or push the action away.
fn feature(name: &str) -> &'static str {
    match name {
        subs::tiny::FILE => crate::t("Распознавание речи"),
        "ggml-large-v3-turbo-q5_0.bin" => crate::t("Речь на шумных записях"),
        SPEECH => crate::t("Модуль распознавания речи"),
        FACE => crate::t("Поиск вебки на видеокарте"),
        "nudenet-320n-ir9.onnx" => crate::t("Размытие 18+"),
        "nudenet-640m-ir9.onnx" => crate::t("Точное размытие 18+"),
        QWEN => crate::t("Оценка клипов и перевод субтитров"),
        pack::BGE => crate::t("Поиск по смыслу"),
        pack::UPSCALE => crate::t("Увеличение чёткости ×2"),
        _ => crate::t("Распознавание речи"),
    }
}

fn model_line(ui: &mut Ui, p: &Pal, spec: Spec, status: &str, action: impl FnOnce(&mut Ui)) {
    w::model_heading(ui, p, feature(spec.name), spec.label);
    let speech = spec.name == subs::tiny::FILE || spec.name == subs::MODELS[1].1;
    let widest = ["Установить", "Скачать", "Удалить…"]
        .into_iter()
        .max_by(|a, b| w::button_width(ui, a).total_cmp(&w::button_width(ui, b)))
        .unwrap();
    w::model_details(ui, p, status, speech, &[widest], action);
}

#[cfg(test)]
#[test]
fn caption_translation_setup_names_both_uses_of_qwen_in_both_languages() {
    use crate::i18n::{self, Language};
    for (lang, words) in [(Language::Ru, ["оцен", "перевод", "субтитр"]),
                            (Language::En, ["scor", "translat", "caption"])] {
        i18n::set(lang);
        let m = catalog().into_iter().find(|m| m.spec.name == QWEN).unwrap();
        for text in [feature(QWEN), m.use_for] {
            let lower = text.to_lowercase();
            assert!(words.iter().all(|word| lower.contains(word)), "{text}");
        }
    }
}

#[cfg(test)]
#[test]
fn feature_names_and_models_hold_opposite_edges_without_overlap() {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let p = w::palette("dark");
    w::apply_style(&ctx, &p);
    for language in [crate::i18n::Language::En, crate::i18n::Language::Ru] {
        crate::i18n::set(language);
        for width in [820., 548., 280.] {
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(width);
                for m in catalog() {
                    let bounds = ui.available_rect_before_wrap();
                    let (left, right) =
                        w::model_heading(ui, &p, feature(m.spec.name), m.spec.label);
                    assert!(
                        (bounds.left() - left.left()).abs() < 1.1
                            && (bounds.right() - right.right()).abs() < 1.1,
                        "{width}: {} {bounds:?} {left:?} {right:?}",
                        m.spec.label
                    );
                    assert!(
                        !left.intersects(right),
                        "{width}: {} {left:?} {right:?}",
                        m.spec.label
                    );
                }
            });
            out.textures_delta.clear();
        }
    }
}

#[cfg(test)]
#[test]
fn model_actions_hold_their_column_in_welcome_and_settings() {
    use crate::i18n::{self, Language};
    let rows = [
        Model {
            spec: tiny_spec(),
            use_for: "",
            bytes: 0,
        },
        Model {
            spec: Spec {
                label: "Whisper large-v3-turbo · Q5_0",
                name: "test",
                ..tiny_spec()
            },
            use_for: "",
            bytes: 0,
        },
    ];
    for language in [Language::En, Language::Ru] {
        i18n::set(language);
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let p = w::palette("dark");
        w::apply_style(&ctx, &p);
        for width in [760., 548., 280.] {
            let mut right = 0.;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width + 32., 640.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(width);
                    right = ui.available_rect_before_wrap().right();
                    for (row, status) in rows
                        .iter()
                        .zip(["≈ 25 MB", crate::t("Уже в Ollama · 1,93 ГБ")])
                    {
                        model_line(ui, &p, row.spec, status, |ui| {
                            w::button(ui, &p, "Установить", Kind::Soft);
                        });
                    }
                },
            );
            out.textures_delta.clear();
            let actions = w::test_button_rects(&ctx, "Установить");
            assert_eq!(actions.len(), 2, "{width}: {actions:?}");
            assert!(
                actions
                    .iter()
                    .all(|rect| (rect.right() - right).abs() <= 1.),
                "{width}: {actions:?}"
            );
        }
    }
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
        return Err(crate::t("Нет локальной копии").into());
    }
    let before = path.metadata().map_err(err)?;
    inspect(s, &path, stop, true)?;
    check(stop)?;
    let now = path.metadata().map_err(err)?;
    if !allowed(root, &path)
        || before.len() != now.len()
        || before.modified().map_err(err)? != now.modified().map_err(err)?
    {
        return Err(crate::t("Файл изменился").into());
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
    failed: bool,
    deleting: bool,
    pub(in crate::app) external_qwen: bool,
    external_search: bool,
    external_upscale: bool,
    pub(in crate::app) stop_reviews: bool,
    speech_on_enable: bool,
    // Preserve the clicked row while both parts of a speech install are fetched.
    origin: Option<&'static str>,
    speech_info: Option<(usize, std::time::Instant, speech::SpeechInstallInfo)>,
}
impl Manager {
    fn poll(&mut self) -> bool {
        let Some((_, rx)) = &self.job else {
            return false;
        };
        match rx.try_recv() {
            Ok(Completion::Message(msg, failed)) => {
                self.failed = failed;
                self.message = msg;
            }
            Ok(Completion::Catalogue(Ok(report))) => self.versions = Some(*report),
            Ok(Completion::Catalogue(Err(e))) => { self.message = e; self.failed = true; }
            Err(mpsc::TryRecvError::Disconnected) => {
                self.failed = true;
                self.message = crate::t("Операция прервана").into()
            }
            Err(mpsc::TryRecvError::Empty) => return false,
        }
        self.job = None;
        self.speech_info = None;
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
                        crate::t("Останавливаю…")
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
    fn summary_feedback(&mut self, ui: &mut Ui, p: &Pal) {
        // A single-model job already owns the progress and result in its row.
        if self.origin.is_none() && !self.busy(ui, p) && !self.message.is_empty() {
            w::wrap(ui, p, &self.message, w::T_HINT, false);
        }
    }

    fn bundle_fits(&mut self, free: Option<u64>, needed: u64) -> bool {
        if free.is_some_and(|bytes| bytes < needed) {
            self.origin = None;
            self.version_action = false;
            self.message = crate::t("Недостаточно места на диске").into();
            return false;
        }
        true
    }

    fn scan(&mut self, ctx: egui::Context) {
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(Progress::default());
        self.job = Some((progress.clone(), rx));
        self.message.clear();
        self.confirm.clear();
        self.versions = None;
        self.origin = None;
        self.scanning = true;
        self.version_action = true;
        std::thread::spawn(move || {
            let result = versions::scan(&store::tools_dir(), &progress);
            let _ = tx.send(Completion::Catalogue(result.map(Box::new)));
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
        self.origin = None;
        self.deleting = delete;
        self.version_action = upgrade.is_some();
        self.stop_reviews = delete;
        self.confirm.clear();
        std::thread::spawn(move || {
            let root = store::tools_dir();
            if let Some(update) = upgrade
                && let Err(e) = update.check(&root, &progress.stop)
            {
                let _ = tx.send(Completion::Message(e, true));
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
                        *text =
                            crate::tf!("{} из {} · {} · {msg}", index + 1, items.len(), s.label);
                    }
                };
                step(crate::t("Проверка").into());
                let result = if delete {
                    remove(&root, s, &progress.stop)
                } else if pack::is_pack(s.name) {
                    pack::install(&root, s.name, &progress.stop, &step)
                } else {
                    let row = Row::new(s, &root, &progress);
                    if row.installed {
                        Ok(())
                    } else if row.repair {
                        Err(crate::t("Файл повреждён. Восстанови в разделе «Программа».").into())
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
                crate::t("Остановлено · завершено")
            } else if delete {
                crate::t("Удалено")
            } else {
                crate::t("Установлено")
            };
            let _ = tx.send(Completion::Message(crate::tf!(
                "{action} {ok} из {}. {}",
                items.len(),
                errors.join(" · ")
            ), !errors.is_empty()));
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
    /// Install only the local speech resource before live watchers first start.
    /// No network and no replacement of existing files, including unrecognized ones.
    pub(in crate::app) fn startup(root: &Path, cfg: &mut store::Config) -> Self {
        let mut panel = Self::default();
        if cfg.tinyasr_setup_done {
            return panel;
        }
        let spec = tiny_spec();
        if spec.target(root).symlink_metadata().is_ok() {
            cfg.tinyasr_setup_done = true;
        } else if !cfg.neural_enabled {
            panel.models.speech_on_enable = true;
        } else if subs::tiny::available() {
            let progress = Progress::default();
            let row = Row::new(spec, root, &progress);
            if !row.installed && !row.repair {
                match install_tracked(root, &row, &progress.stop, &|_| {}, &|| false) {
                    Ok(_) => cfg.tinyasr_setup_done = true,
                    Err(error) => {
                        panel.models.origin = Some(spec.name);
                        panel.models.message = crate::tf!("Не удалось установить TinyASR. {error}");
                    }
                }
            } else {
                cfg.tinyasr_setup_done = true;
            }
        }
        panel
    }

    pub(in crate::app) fn first_speech_enable(&mut self, ui: &Ui) -> bool {
        if self.models.speech_on_enable && !self.tasks() {
            self.models.speech_on_enable = false;
            return subs::tiny::available() && self.model_install(ui, Some(subs::tiny::FILE));
        }
        false
    }

    pub(in crate::app) fn take_model_failure(&mut self) -> Option<String> {
        std::mem::take(&mut self.models.failed).then(|| self.models.message.clone())
    }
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
    pub(in crate::app) fn extra_sources(&mut self, search: bool, upscale: bool) {
        self.models.external_search = search;
        self.models.external_upscale = upscale;
    }
    fn external(&self, name: &str) -> bool {
        match name {
            QWEN => self.models.external_qwen,
            pack::BGE => self.models.external_search,
            pack::UPSCALE => self.models.external_upscale,
            _ => false,
        }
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
            .filter(|s| !self.external(s.name))
            .filter(|s| installed(&root, *s).is_none())
            .collect::<Vec<_>>();
        if !todo.is_empty() {
            let origin = only.map(|_| todo[0].name);
            self.start_models(ui, todo, false);
            self.models.origin = origin;
        }
        true
    }
    pub(in crate::app) fn models_ui(&mut self, ui: &mut Ui, p: &Pal, enabled: bool) {
        self.progress_ui(ui, p, true);
        self.model_rows(ui, p, enabled, |_| true);
    }

    pub(in crate::app) fn speech_models_ui(&mut self, ui: &mut Ui, p: &Pal, enabled: bool) {
        self.progress_ui(ui, p, true);
        self.models.summary_feedback(ui, p);
        if self.models.origin.is_some_and(|name| {
            !matches!(name, subs::tiny::FILE | SPEECH) && name != subs::MODELS[1].1
        }) {
            self.models.busy(ui, p);
        }
        self.model_rows(ui, p, enabled, |name| {
            name == subs::tiny::FILE || name == subs::MODELS[1].1 || name == SPEECH
        });
    }

    pub(in crate::app) fn speech_and_search(&mut self, ui: &mut Ui, p: &Pal, enabled: bool) {
        self.model_rows(ui, p, enabled, |name| {
            name == subs::tiny::FILE
                || name == subs::MODELS[1].1
                || name == SPEECH
                || name == pack::BGE
        });
    }
    pub(in crate::app) fn picture_models(&mut self, ui: &mut Ui, p: &Pal, enabled: bool) {
        self.model_rows(ui, p, enabled, |name| {
            name == FACE || name.starts_with("nudenet-") || name == pack::UPSCALE
        });
    }
    pub(in crate::app) fn rating_model(&mut self, ui: &mut Ui, p: &Pal, enabled: bool) {
        self.model_rows(ui, p, enabled, |name| name == QWEN);
    }
    fn model_rows(&mut self, ui: &mut Ui, p: &Pal, enabled: bool, show: impl Fn(&str) -> bool) {
        let root = store::tools_dir();
        let busy = self.tasks();
        let mut first = true;
        let mut action = None;
        let models = catalog();
        let bundle = whisper_bundle(&models, &root);
        for m in models {
            let spec = m.spec;
            if !show(spec.name) || (spec.name == SPEECH && bundle.is_some()) {
                continue;
            }
            let companion = bundle.filter(|_| spec.name == subs::MODELS[1].1);
            let disk = installed(&root, spec);
            if !first {
                ui.add_space(w::GAP_XS);
                ui.separator();
                ui.add_space(w::GAP_XS);
            }
            first = false;
            ui.push_id(spec.name, |ui| {
                let external = self.external(spec.name) && disk.is_none();
                let status = if external {
                    if spec.name==pack::UPSCALE {crate::t("Подключено с компьютера").to_owned()}else{crate::t("Подключено через Ollama").to_owned()}
                } else if let Some(len) = disk {
                    let state = if len.abs_diff(m.bytes) > m.bytes / 5 {
                        crate::t("Проверь файл")
                    } else {
                        crate::t("На диске")
                    };
                    format!("{state} · {}", size(len))
                } else {
                    let total=m.bytes+companion.map_or(0,|extra|extra.bytes);
                    match spec.name {
                        subs::tiny::FILE | FACE => crate::tf!("Без интернета · {}",size(total)),
                        pack::BGE => crate::t("1,19 ГБ · после установки 1,26 ГБ").into(),
                        pack::UPSCALE => crate::t("46 МБ · нужен Vulkan").into(),
                        SPEECH => crate::t("9,2 МБ").into(),
                        QWEN => crate::t("3,74 ГБ · после установки 3,36 ГБ").into(),
                        "ggml-large-v3-turbo-q5_0.bin" if companion.is_some() => crate::t("583 МБ вместе с модулем речи").into(),
                        _ => size(total),
                    }
                };
                let from_row = self.models.origin == Some(spec.name)
                    || (self.models.origin == Some(SPEECH) && companion.is_some());
                let operation = self.models.job.as_ref().filter(|_| from_row).map(|(progress,_)| progress.clone());
                let detail = operation.as_ref().map(|progress| {
                    if progress.stop.load(Relaxed) { return crate::t("Останавливаю…").to_owned(); }
                    progress.current.lock().ok()
                        .filter(|text| !text.is_empty()).map(|text|text.clone())
                        .unwrap_or_else(||crate::t("Подготовка…").to_owned())
                });
                let line=ui.scope(|ui|model_line(ui, p, spec, detail.as_deref().unwrap_or(&status), |ui| {
                    if let Some(progress) = &operation {
                        if !self.models.deleting && !progress.stop.load(Relaxed)
                            && w::button(ui,p,"Остановить",Kind::Soft).clicked() {
                            progress.stop.store(true,Relaxed);
                        }
                        ui.spinner();
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
                        return;
                    }
                    if external {return;}
                    let locked = if busy {
                        Some(crate::t("Дождись завершения текущей операции."))
                    } else if disk.is_none() && !enabled {
                        Some(crate::t("Сначала включи «Использовать нейросети»."))
                    } else {None};
                    if disk.is_some() {
                        if w::feature_button(ui, p, "Удалить…", Kind::Ghost, locked)
                            .on_hover_text(crate::tf!("Удалить {}", spec.label)).clicked() {
                            self.models.all = false;
                            self.models.confirm = vec![spec];
                        }
                    } else if w::feature_button(ui, p, if matches!(spec.name,subs::tiny::FILE|FACE) {"Установить"}else{"Скачать"}, Kind::Soft, locked).clicked() {
                        let group = if let Some(extra) = companion { vec![extra.spec, spec] } else { vec![spec] };
                        action = Some((spec.name, group));
                    }
                }));
                line.response.on_hover_text(m.use_for);
                if from_row && !busy && !self.models.message.is_empty() {
                    w::wrap(ui,p,&self.models.message,w::T_HINT,true);
                }
                if spec.name==subs::tiny::FILE && !subs::tiny::available(){
                    w::wrap(ui,p,crate::t("Положи speech-tools/tinyasr-cli.exe рядом с FastClipper и нажми «Установить»."),w::T_HINT,true);
                }
                if !self.models.all
                    && self.models.confirm.len() == 1
                    && self.models.confirm[0].name == spec.name
                    && !busy
                {
                    self.confirm_models(ui, p);
                }
            });
        }
        if let Some((origin, items)) = action {
            self.start_models(ui, items, false);
            self.models.origin = Some(origin);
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
            crate::tf!(
                "Удалить {names} ({})? Клипы и исходники сохранятся.",
                size(bytes)
            ),
            w::T_TEXT,
            false,
        );
        ui.horizontal_wrapped(|ui| {
            if w::button(ui, p, "Да, удалить", Kind::Danger).clicked() {
                let row = (!self.models.all).then(|| self.models.confirm[0].name);
                self.start_models(ui, self.models.confirm.clone(), true);
                self.models.origin = row;
            }
            if w::button(ui, p, "Отмена", Kind::Soft).clicked() {
                self.models.confirm.clear();
            }
        });
    }
    pub(in crate::app) fn model_summary(&mut self, ui: &mut Ui, p: &Pal, enabled: bool) {
        let root = store::tools_dir();
        let mut added = vec![];
        let mut missing = vec![];
        let mut disk = 0;
        let mut left = 0;
        for m in catalog() {
            if self.external(m.spec.name) && installed(&root, m.spec).is_none() {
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
        w::wrap(
            ui,
            p,
            crate::t(
                "В комплект входят речь, поиск, изображение и оценка клипов. Инструменты звука и монтажа устанавливаются отдельно.",
            ),
            w::T_HINT,
            true,
        );
        w::wrap(
            ui,
            p,
            crate::tf!(
                "Компоненты · {} из {} · На диске {} · Для остальных нужно ≈ {}",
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
                crate::tf!("Свободно на диске · {}", size(bytes)),
                w::T_HINT,
                true,
            );
        }
        self.models.summary_feedback(ui, p);
        if self.tasks() {
            return;
        }
        if !enabled && !missing.is_empty() {
            w::wrap(
                ui,
                p,
                crate::t("Чтобы установить модели, включи «Использовать нейросети»."),
                w::T_HINT,
                true,
            );
        }
        let mut scan = false;
        ui.horizontal_wrapped(|ui| {
            if enabled
                && !missing.is_empty()
                && w::button(ui, p, "Установить комплект", Kind::Soft).clicked()
                && self.models.bundle_fits(free, left)
            {
                self.start_models(ui, missing, false);
            }
            scan = w::button(ui, p, "Проверить версии", Kind::Soft)
                .on_hover_text(crate::t(
                    "Сверить локальные файлы с каталогом этой версии FastClipper. Без скачивания.",
                ))
                .clicked();
            if !added.is_empty() && w::button(ui, p, "Удалить комплект…", Kind::Ghost).clicked()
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
                crate::tf!("Встроенный каталог FastClipper {}", env!("CARGO_PKG_VERSION")),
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
                crate::t(
                    "Проверь доступ к папке моделей и дождись завершения операций с хранилищем.",
                )
            } else {
                crate::t("Дождись завершения поиска компонентов.")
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
        if let Some(report) = &mut self.models.versions
            && let Some(offer) = report.display(ui, p, free)
        {
            self.rows.clear();
            self.summary.clear();
            self.models
                .run(ui.ctx().clone(), vec![offer.next.spec], false, Some(offer));
            ui.ctx().request_repaint();
        }
    }
}
#[test]
fn bundle_feedback_keeps_cancellation_and_errors_beside_the_bundle() {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let pal = w::palette("light");
    w::apply_style(&ctx, &pal);
    let (tx, rx) = mpsc::channel();
    let mut manager = Manager::default();
    manager.job = Some((Arc::new(Progress::default()), rx));
    manager.origin = Some(FACE);
    let draw = |manager: &mut Manager| {
        ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.set_width(300.);
            manager.summary_feedback(ui, &pal);
        })
    };
    draw(&mut manager).textures_delta.clear();
    assert!(w::test_button_rect(&ctx, "Остановить").is_none());
    manager.origin = None;
    draw(&mut manager).textures_delta.clear();
    assert_eq!(w::test_button_rects(&ctx, "Остановить").len(), 1);
    tx.send(Completion::Message("done".into(), false)).unwrap();
    assert!(manager.poll());
    manager.origin = Some(FACE);
    assert!(!manager.bundle_fits(Some(10), 11));
    assert!(manager.origin.is_none());
    let mut out = draw(&mut manager);
    out.textures_delta.clear();
    assert_eq!(out.shapes.iter().filter(|s| matches!(&s.shape,
        egui::Shape::Text(t) if t.galley.text() == crate::t("Недостаточно места на диске")
    )).count(), 1);
    assert!(manager.bundle_fits(Some(11), 11) && manager.bundle_fits(None, 11));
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
    assert_eq!(items.len(), 9);
    assert_eq!(size(items.iter().map(|m| m.bytes).sum()), "5,38 ГБ");
    let tiny = items
        .iter()
        .find(|m| m.spec.name == subs::tiny::FILE)
        .unwrap();
    assert_eq!(size(tiny.bytes), "46,2 МБ");
    assert_eq!(tiny.spec.hash.len(), 64);
    assert!(tiny.spec.model() && !pack::is_pack(tiny.spec.name));
    assert!(!store::Config::default().neural_enabled);
}
#[test]
fn whisper_groups_only_a_fresh_install() {
    let d = crate::live::SessionDir::new("speech-pair").unwrap();
    let root = d.0.join("tools");
    let models = catalog();
    assert_eq!(whisper_bundle(&models, &root).unwrap().spec.name, SPEECH);
    let weights = models
        .iter()
        .find(|m| m.spec.name == subs::MODELS[1].1)
        .unwrap();
    let path = weights.spec.target(&root);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, b"existing").unwrap();
    assert!(whisper_bundle(&models, &root).is_none());
    fs::remove_file(&path).unwrap();
    let package = pack::dir(&root, SPEECH);
    fs::create_dir_all(package.join("runtime")).unwrap();
    fs::write(package.join(".fastclipper-package"), b"marker").unwrap();
    fs::write(package.join("runtime/whisper-cli.exe"), b"runtime").unwrap();
    assert!(whisper_bundle(&models, &root).is_none());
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

#[test]
#[ignore = "Requires the standalone TinyASR installer or its local sibling executable"]
fn tiny_local_install_remove_reinstall() {
    let dir = crate::live::SessionDir::new("tiny-installer").unwrap();
    let root = dir.0.join("tools");
    let spec = tiny_spec();
    let progress = Progress::default();
    let stop = &progress.stop;
    let install = || {
        let row = Row::new(spec, &root, &progress);
        assert!(!row.installed);
        install_tracked(&root, &row, stop, &|_| {}, &|| false).unwrap();
    };
    let mut cfg = store::Config {
        model_setup_started: true,
        ..Default::default()
    };
    let panel = Panel::startup(&root, &mut cfg);
    assert!(!cfg.tinyasr_setup_done && !spec.target(&root).exists());
    assert!(panel.models.speech_on_enable);
    cfg.neural_enabled = true;
    let panel = Panel::startup(&root, &mut cfg);
    assert!(cfg.tinyasr_setup_done, "{}", panel.models.message);
    assert!(!cfg.live.accurate);
    assert_eq!(installed(&root, spec), Some(subs::tiny::BYTES));
    let path = spec.target(&root);
    assert!(crate::subs::verified_cached_model(&path));
    let neighbour = path.with_file_name("manual.exe");
    fs::write(&neighbour, b"keep").unwrap();
    remove(&root, spec, stop).unwrap();
    assert!(!path.exists());
    let saved = serde_json::to_string(&cfg).unwrap();
    let mut reopened: store::Config = serde_json::from_str(&saved).unwrap();
    let panel = Panel::startup(&root, &mut reopened);
    assert!(!panel.models.speech_on_enable);
    assert!(!path.exists(), "explicit removal must survive restart");
    install();
    assert!(crate::subs::verified_cached_model(&path));
    fs::write(&path, b"unrecognized").unwrap();
    cfg.tinyasr_setup_done = false;
    let _ = Panel::startup(&root, &mut cfg);
    assert!(cfg.tinyasr_setup_done);
    assert!(remove(&root, spec, stop).is_err());
    assert_eq!(fs::read(path).unwrap(), b"unrecognized");
    assert_eq!(fs::read(neighbour).unwrap(), b"keep");
}
