//! Explicit, offline version checks. The catalogue ships with the EXE. A
//! matching legacy file offers a side-by-side installation, never a repair.
use super::*;
use crate::edit::studio::models::{ALL, Model as EditorModel};
use crate::storage::model_versions::{self, EARLIER, Legacy, Revision};

const WHISPER: &str = "ggml-large-v3-turbo-q5_0.bin";

#[derive(Clone)]
pub(super) struct Offer {
    previous: Legacy,
    source: PathBuf,
    target: PathBuf,
    pub(super) next: Model,
}

fn absent(path: &Path) -> bool {
    matches!(path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
}

// No directory enumeration or network access. Only the exact catalogue
// basenames under managed local roots can be read. Hash the bytes unchanged.
fn matches(path: &Path, hash: &str, exact: Option<u64>, stop: &AtomicBool) -> bool {
    path.ancestors().all(local) && model_versions::matches(path, hash, exact, stop)
}

impl Offer {
    pub(super) fn check(&self, tools: &Path, stop: &AtomicBool) -> R<()> {
        check(stop)?;
        let old = self.previous;
        let root = model_versions::checked_root(tools)?;
        let valid_source = [root.as_path(), tools]
            .into_iter()
            .any(|base| self.source == base.join("whisper").join(old.file));
        if !valid_source
            || self.next.spec.name != WHISPER
            || self.target != self.next.spec.target(tools)
            || !self
                .target
                .ancestors()
                .skip(1)
                .all(|p| absent(p) || local(p))
            || !absent(&self.target)
            || !matches(&self.source, old.hash, Some(old.bytes), stop)
        {
            check(stop)?;
            return Err(crate::t("Состав моделей изменился. Проверь версии ещё раз.").into());
        }
        if crate::twitch::download_space::available_on(&root)
            .ok()
            .flatten()
            .is_some_and(|bytes| bytes < self.next.bytes)
        {
            return Err(
                crate::t("Недостаточно места для установки новой модели. Прежняя модель сохранена.").into(),
            );
        }
        check(stop)
    }
}

#[derive(Default)]
pub(super) struct Report {
    root: PathBuf,
    verified: Vec<Revision>,
    missing: Vec<Revision>,
    unknown: Vec<&'static str>,
    prior: Vec<Revision>,
    offer: Option<Offer>,
    checked_at: String,
    free: Option<u64>,
    expanded: bool,
    deferred: bool,
}

impl Report {
    fn record(&mut self, revision: Revision, ok: bool) {
        if ok {
            self.verified.push(revision);
        } else {
            self.unknown.push(revision.file);
        }
    }

    fn legacy(
        &mut self,
        tools: &Path,
        next: Model,
        versions: &[Legacy],
        stop: &AtomicBool,
    ) -> R<()> {
        let target = next.spec.target(tools);
        for &old in versions {
            for root in [&self.root, tools] {
                check(stop)?;
                let source = root.join("whisper").join(old.file);
                if absent(&source) {
                    continue;
                }
                if !matches(&source, old.hash, Some(old.bytes), stop) {
                    self.unknown.push(old.file);
                    continue;
                }
                self.prior.push(Revision::previous(old));
                if absent(&target) && self.offer.is_none() {
                    self.offer = Some(Offer {
                        previous: old,
                        source,
                        target: target.clone(),
                        next,
                    });
                }
                break;
            }
        }
        check(stop)
    }

    fn headline(&self) -> &'static str {
        if self.offer.is_some() {
            crate::t("Доступно обновление набора Whisper")
        } else if self.deferred {
            crate::t("Установка обновления отложена")
        } else if !self.unknown.is_empty() {
            crate::t("Есть неподтверждённые файлы")
        } else if self.verified.is_empty() && self.prior.is_empty() {
            crate::t("Модели FastClipper не установлены")
        } else {
            crate::t("Обновлений в этом каталоге нет")
        }
    }

    pub(super) fn display(&mut self, ui: &mut Ui, p: &Pal, free: Option<u64>) -> Option<Offer> {
        if self.root != store::models_dir() {
            w::wrap(
                ui,
                p,
                crate::t("Изменилась папка моделей. Проверь версии ещё раз."),
                w::T_HINT,
                true,
            );
            return None;
        }
        w::wrap(ui, p, self.headline(), w::T_TEXT, false);
        w::wrap(
            ui,
            p,
            crate::tf!(
                "Проверка {} · Совпадают с каталогом — {} · Прежних наборов — {} · Не подтверждены — {}",
                self.checked_at,
                self.verified.len(),
                self.prior.len(),
                self.unknown.len()
            ),
            w::T_HINT,
            true,
        );
        if let Some(update) = self.offer.clone() {
            let next = update.next;
            w::wrap(
                ui,
                p,
                crate::tf!(
                    "Прежний набор — {}. Для Whisper доступна {} ({}). Прежний файл останется на месте. Для распознавания нужен Whisper CLI.",
                    update.previous.version,
                    next.spec.label,
                    size(next.bytes)
                ),
                w::T_HINT,
                true,
            );
            let mut take = false;
            ui.horizontal_wrapped(|ui| {
                if !store::neural() {
                    w::label(ui, p, crate::t("Для установки включи нейросети"), w::T_HINT, true);
                } else if free.or(self.free).is_some_and(|f| f < next.bytes) {
                    w::label(ui, p, crate::t("Недостаточно места для установки"), w::T_HINT, true);
                } else if w::button(ui, p, "Установить рядом", Kind::Accent).clicked()
                {
                    take = true;
                }
                if w::button(ui, p, "Оставить как есть", Kind::Soft).clicked() {
                    self.deferred = true;
                    self.offer = None;
                }
            });
            if take {
                return Some(update);
            }
        }
        if !self.unknown.is_empty() {
            w::wrap(
                ui,
                p,
                crate::tf!(
                    "Не удалось подтвердить по SHA-256 · {}. Файлы сохранены.",
                    self.unknown.join(", ")
                ),
                w::T_HINT,
                false,
            );
        }
        if !self.verified.is_empty() || !self.prior.is_empty() || !self.missing.is_empty() {
            let label = if self.expanded {
                crate::t("Скрыть версии")
            } else {
                crate::t("Показать версии")
            };
            if w::button(ui, p, label, Kind::Ghost).clicked() {
                self.expanded = !self.expanded;
            }
            if self.expanded {
                Revision::group(ui, p, crate::t("Совпадают с каталогом"), &self.verified);
                Revision::group(ui, p, crate::t("В прежних выпусках FastClipper"), &self.prior);
                Revision::group(ui, p, crate::t("Нет в папке FastClipper"), &self.missing);
            }
        }
        None
    }
}

pub(super) fn scan(tools: &Path, progress: &Progress) -> R<Report> {
    check(&progress.stop)?;
    let mut report = Report {
        root: model_versions::checked_root(tools)?,
        ..Report::default()
    };
    let stop = &progress.stop;
    let step = |label: &str| -> R<()> {
        check(stop)?;
        if let Ok(mut text) = progress.current.lock() {
            *text = crate::tf!("Сверяю с каталогом · {label}");
        }
        Ok(())
    };
    for m in catalog() {
        let s = m.spec;
        step(s.label)?;
        let revision = Revision {
            label: if s.name == SPEECH {
                crate::t("Модуль Whisper b5907")
            } else {
                s.label
            },
            file: s.name,
            hash: s.hash,
        };
        if pack::is_pack(s.name) {
            let folder = pack::dir(tools, s.name);
            if !absent(&folder) {
                report.record(
                    revision,
                    folder.ancestors().all(local)
                        && pack::verify_installed(tools, s.name, stop).is_ok(),
                );
            } else {
                report.missing.push(revision);
            }
        } else {
            let path = s.target(tools);
            if !absent(&path) {
                let exact = matches!(s.name, WHISPER | FACE | subs::tiny::FILE).then_some(m.bytes);
                report.record(revision, matches(&path, s.hash, exact, stop));
            } else {
                report.missing.push(revision);
            }
            if s.name == WHISPER {
                report.legacy(tools, m, EARLIER, stop)?;
            }
        }
    }
    for model in ALL.iter().copied().chain([EditorModel::Yamnet]) {
        let path = report.root.join(model.file());
        let revision = Revision::editor(model);
        if !absent(&path) {
            step(model.label())?;
            report.record(
                revision,
                matches(&path, model.digest(), Some(model.size()), stop),
            );
        } else {
            report.missing.push(revision);
        }
    }
    check(stop)?;
    if model_versions::checked_root(tools)? != report.root {
        return Err(crate::t("Папка моделей изменилась во время проверки. Проверь версии ещё раз.").into());
    }
    if report.offer.is_some() {
        report.free = crate::twitch::download_space::available_on(&report.root)
            .ok()
            .flatten();
    }
    check(stop)?;
    report.checked_at = chrono::Local::now().format("%d.%m %H:%M").to_string();
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    const LEGACY: Legacy = Legacy {
        file: "ggml-base.bin",
        version: "Test",
        bytes: 3,
        hash: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    };
    fn whisper() -> Model {
        catalog()
            .into_iter()
            .find(|m| m.spec.name == WHISPER)
            .unwrap()
    }
    #[test]
    fn legacy_recognition_is_exact_and_install_is_always_side_by_side() {
        let d = crate::live::SessionDir::new("versions-legacy").unwrap();
        let tools = d.0.join("tools");
        let models = d.0.join("models");
        let target = whisper().spec.target(&tools);
        let source = tools.join("whisper").join(LEGACY.file);
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        let stop = AtomicBool::new(false);
        let run = || {
            let mut r = Report {
                root: models.clone(),
                ..Report::default()
            };
            r.legacy(&tools, whisper(), &[LEGACY], &stop).unwrap();
            r
        };
        fs::write(&source, b"abx").unwrap();
        assert!(run().offer.is_none());
        assert_eq!(run().unknown, vec![LEGACY.file]);
        assert_eq!(run().headline(), "Есть неподтверждённые файлы");
        fs::write(&source, b"abc").unwrap();
        let report = run();
        assert_eq!(report.headline(), "Доступно обновление набора Whisper");
        assert_eq!(report.prior, vec![Revision::previous(LEGACY)]);
        let update = report.offer.unwrap();
        assert_eq!(update.target, target);
        assert_ne!(update.target, source);
        assert!(update.check(&tools, &stop).is_ok());
        let mut unrelated = update.clone();
        unrelated.source = d.0.join(LEGACY.file);
        fs::write(&unrelated.source, b"abc").unwrap();
        assert!(unrelated.check(&tools, &stop).is_err());
        assert_eq!(fs::read(&unrelated.source).unwrap(), b"abc");
        fs::write(&source, b"xbc").unwrap();
        assert!(update.check(&tools, &stop).is_err());
        fs::write(&source, b"abc").unwrap();
        fs::write(&target, b"keep").unwrap();
        assert!(update.check(&tools, &stop).is_err());
        assert!(run().offer.is_none());
        assert_eq!(fs::read(&source).unwrap(), b"abc");
        assert_eq!(fs::read(&target).unwrap(), b"keep");
        fs::remove_file(&target).unwrap();
        fs::rename(&source, models.join("whisper").join(LEGACY.file)).unwrap();
        assert!(run().offer.is_some());
    }
    #[test]
    fn version_check_is_read_only_scoped_and_cancellable() {
        let d = crate::live::SessionDir::new("versions-current").unwrap();
        let tools = d.0.join("tools");
        let models = d.0.join("models");
        let p = Progress::default();
        let empty = scan(&tools, &p).unwrap();
        assert!(empty.verified.is_empty());
        assert_eq!(empty.missing.len(), catalog().len() + ALL.len() + 1);
        assert_eq!(empty.headline(), "Модели FastClipper не установлены");
        assert!(!models.exists() && !tools.exists());
        fs::create_dir_all(models.join("whisper")).unwrap();
        fs::write(
            models.join(FACE),
            include_bytes!("../../../../assets/ultraface-rfb640.onnx"),
        )
        .unwrap();
        fs::write(models.join("whisper").join(LEGACY.file), b"abc").unwrap();
        fs::write(models.join("custom.onnx"), b"keep").unwrap();
        let result = scan(&tools, &p).unwrap();
        assert_eq!(
            result.verified,
            vec![Revision::editor(EditorModel::UltraFace)]
        );
        assert_eq!(result.unknown, vec![LEGACY.file]);
        assert!(result.offer.is_none());
        assert!(
            !result
                .missing
                .contains(&Revision::editor(EditorModel::UltraFace))
        );
        assert!(
            result
                .missing
                .contains(&Revision::editor(EditorModel::Person))
        );
        let mut changed = fs::read(models.join(FACE)).unwrap();
        changed[42] ^= 1;
        fs::write(models.join(FACE), &changed).unwrap();
        let altered = scan(&tools, &p).unwrap();
        assert!(altered.unknown.contains(&FACE));
        assert!(altered.verified.is_empty() && altered.prior.is_empty() && altered.offer.is_none());
        assert_eq!(fs::read(models.join(FACE)).unwrap(), changed);
        p.stop.store(true, Relaxed);
        assert!(scan(&tools, &p).is_err());
        assert_eq!(fs::read(models.join("custom.onnx")).unwrap(), b"keep");
    }
}
