//! Relocation is staged in a fresh directory. Commit follows strict rescan
//! and checksum verification. Rollback operates only on this run's files.
use super::*;
use checked::{Identity, Snapshot, Stamp};
use inventory::{Protected, Receipt};
use roots::State;
use std::io::Read;

struct Tree {
    root: PathBuf,
    prefix: PathBuf,
    snapshot: Snapshot,
}
struct Copy {
    path: PathBuf,
    id: Identity,
    sum: String,
    original: Option<(PathBuf, Stamp, Receipt)>,
}
#[derive(Default)]
struct Stage {
    dirs: Vec<(PathBuf, Identity)>,
    files: Vec<Copy>,
    committed: bool,
}

impl Drop for Stage {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        let Some((dest, id)) = self.dirs.first() else { return };
        if checked::directory(dest).ok() != Some(*id) {
            return;
        }
        for copy in self.files.iter().rev() {
            if let Ok((file, stamp)) = checked::read(&copy.path)
                && stamp.id == copy.id
            {
                drop(file);
                let _ = checked::remove(&copy.path, stamp, &copy.sum, &AtomicBool::new(false));
            }
        }
        for (dir, id) in self.dirs.iter().rev() {
            checked::remove_empty(dir, *id);
        }
    }
}

impl Stage {
    fn mkdir(&mut self, path: &Path) -> R<()> {
        if !path.parent().is_some_and(checked::plain) || !checked::local(path) {
            return Err(crate::t("Проверь путь переноса. Ссылки не поддерживаются.").into());
        }
        fs::create_dir(path).map_err(|e| store::disk_hint(&e))?;
        let id = checked::directory(path).map_err(|e| store::disk_hint(&e))?;
        self.dirs.push((path.into(), id));
        Ok(())
    }

    fn write_marker(&mut self, profile: &Path, path: &Path) -> R<()> {
        let text = roots::marker(profile);
        let mut out = checked::Output::create(path)?;
        out.file.write_all(text.as_bytes()).map_err(|e| store::disk_hint(&e))?;
        let id = out.finish()?;
        self.files.push(Copy {
            path: path.into(),
            id,
            sum: format!("{:x}", Sha256::digest(text.as_bytes())),
            original: None,
        });
        Ok(())
    }

    fn copy(
        &mut self,
        source: &Path,
        stamp: Stamp,
        target: PathBuf,
        receipt: Option<Receipt>,
        stop: &AtomicBool,
        mut progress: impl FnMut(u64),
    ) -> R<()> {
        let (mut input, initial) = checked::read(source).map_err(|e| store::disk_hint(&e))?;
        if initial != stamp {
            return Err(crate::t("Исходный файл изменился до копирования.").into());
        }
        let mut out = checked::Output::create(&target)?;
        let mut hash = Sha256::new();
        let mut buf = vec![0; 256 * 1024];
        let mut written = 0u64;
        loop {
            checked::check(stop)?;
            let n = input.read(&mut buf).map_err(|e| store::disk_hint(&e))?;
            if n == 0 {
                break;
            }
            out.file.write_all(&buf[..n]).map_err(|e| store::disk_hint(&e))?;
            hash.update(&buf[..n]);
            written += n as u64;
            progress(written);
        }
        if written != stamp.size || checked::stamp(&input).ok() != Some(stamp) {
            return Err(crate::t("Исходный файл изменился во время копирования.").into());
        }
        let sum = format!("{:x}", hash.finalize());
        let original = receipt
            .filter(|r| r.proof.sum == sum)
            .map(|r| (source.to_owned(), stamp, r));
        let id = out.finish()?;
        self.files.push(Copy {
            path: target,
            id,
            sum,
            original,
        });
        Ok(())
    }

    fn verify(&self, stop: &AtomicBool) -> R<()> {
        let Some((root, _)) = self.dirs.first() else {
            return Err(crate::t("Папка назначения не создана.").into());
        };
        let all = checked::scan(root, true, stop)?;
        if self.dirs.len() != all.dirs.len()
            || self.files.len() != all.files.len()
            || self.dirs.iter().any(|(path, id)| all.dirs.get(path) != Some(id))
        {
            return Err(crate::t("Содержимое папки назначения изменилось.").into());
        }
        for copy in &self.files {
            checked::check(stop)?;
            let (mut file, stamp) = checked::read(&copy.path).map_err(|e| store::disk_hint(&e))?;
            if stamp.id != copy.id
                || all.files.get(&copy.path) != Some(&stamp)
                || checked::digest(&mut file, stop)? != copy.sum
            {
                return Err(crate::t("Контрольная сумма копии не совпала. Исходная папка сохранена.").into());
            }
        }
        Ok(())
    }
}

fn snapshot(path: &Path, stop: &AtomicBool) -> R<Snapshot> {
    if checked::absent(path) && path.parent().is_some_and(checked::plain) {
        return Ok(Snapshot::default());
    }
    checked::scan(path, true, stop)
}

fn source_trees(state: &State, models: bool, stop: &AtomicBool) -> R<Vec<Tree>> {
    state.ready(models)?;
    let root = state.root(models);
    let primary = snapshot(&root, stop)?;
    let mut trees = vec![Tree {
        root: root.clone(),
        prefix: PathBuf::new(),
        snapshot: primary,
    }];
    let transcripts = state.transcripts();
    if !models && !transcripts.starts_with(&root) {
        let second = snapshot(&transcripts, stop)?;
        if !second.dirs.is_empty() && !checked::absent(&root.join("transcripts")) {
            return Err(crate::t("Обнаружены две папки расшифровок. Проверь их перед переносом.").into());
        }
        trees.push(Tree {
            root: transcripts,
            prefix: "transcripts".into(),
            snapshot: second,
        });
    }
    Ok(trees)
}

fn destination(state: &State, base: &Path, models: bool) -> R<PathBuf> {
    if checked::directory(base).is_err() {
        return Err(crate::t("Выбери существующую локальную папку без ссылок.").into());
    }
    let id = rand::random::<u64>();
    let path = base.join(format!(
        "FastClipper-{}-{id:016x}",
        if models { "Models" } else { "Cache" }
    ));
    let key = store::path_key(base);
    let target = key.join(path.file_name().unwrap());
    for reserved in state.reserved() {
        let old = store::path_key(&reserved);
        if key.starts_with(&old) || old.starts_with(&target) {
            return Err(crate::t("Выбери папку вне профиля, кэша, расшифровок, временных файлов и моделей.").into());
        }
    }
    Ok(path)
}

fn retire(before: &State, state: &State, copy: &Copy, protected: &Protected, stop: &AtomicBool) -> bool {
    let Some((source, old, receipt)) = &copy.original else {
        return false;
    };
    if protected.contains(source) || protected.contains(&copy.path) || state.ready(false).is_err() {
        return false;
    }
    let Ok((mut file, stamp)) = checked::read(&copy.path) else {
        return false;
    };
    if stamp.id != copy.id
        || checked::digest(&mut file, stop).as_ref().ok() != Some(&copy.sum)
        || inventory::write_receipt(state, &copy.path, stamp, copy.sum.clone()).is_err()
        || inventory::receipt(state, source, *old).as_ref() != Some(receipt)
    {
        return false;
    }
    if before.check_root(false).is_err()
        || state.ready(false).is_err()
        || checked::remove(source, *old, &copy.sum, stop).is_err()
    {
        return false;
    }
    inventory::forget(state, source, receipt);
    true
}

pub(super) fn relocate(
    state: &mut State,
    base: &Path,
    models: bool,
    protected: &Protected,
    stop: &AtomicBool,
    mut progress: impl FnMut(&str, u64, u64),
    publish: impl FnOnce(&State),
) -> R<String> {
    checked::check(stop)?;
    let dest = destination(state, base, models)?;
    let base_id = checked::directory(base).map_err(|e| store::disk_hint(&e))?;
    let _base = checked::locked_directory(base, base_id)?;
    let trees = source_trees(state, models, stop)?;
    let mut total = trees
        .iter()
        .flat_map(|t| t.snapshot.files.values())
        .fold(0u64, |sum, s| sum.saturating_add(s.size));
    if let Some(selected) = state.selected.path(models)
        && let Some(marker) = trees[0].snapshot.files.get(&selected.join(".fc-data"))
    {
        total = total.saturating_sub(marker.size);
    }
    if let Some(free) = crate::twitch::download_space::available_on(base).map_err(|e| store::disk_hint(&e))?
        && free < total.saturating_add(1024 * 1024)
    {
        return Err(crate::tf!(
            "Для переноса требуется {}. Свободно {}.",
            human(total),
            human(free)
        ));
    }
    checked::check(stop)?;
    let mut stage = Stage::default();
    stage.mkdir(&dest)?;
    stage.write_marker(&state.profile, &dest.join(".fc-data"))?;
    let seal = roots::anchor(&dest, &state.profile)?;
    let mut done = 0u64;
    for tree in &trees {
        let target = dest.join(&tree.prefix);
        for directory in tree.snapshot.dirs.keys() {
            checked::check(stop)?;
            let relative = directory
                .strip_prefix(&tree.root)
                .map_err(|_| crate::t("Папка источника изменилась."))?;
            if relative.as_os_str().is_empty() && tree.prefix.as_os_str().is_empty() {
                continue;
            }
            stage.mkdir(&target.join(relative))?;
        }
        for (source, stamp) in &tree.snapshot.files {
            checked::check(stop)?;
            if source == &tree.root.join(".fc-data") && state.selected.path(models) == Some(tree.root.as_path()) {
                continue;
            }
            let relative = source.strip_prefix(&tree.root).map_err(|_| crate::t("Путь к файлу изменился."))?;
            let proof = if !models && inventory::cache_candidate(state, source) {
                inventory::receipt(state, source, *stamp)
            } else {
                None
            };
            stage.copy(source, *stamp, target.join(relative), proof, stop, |n| {
                progress(crate::t("Копирование"), done + n, total)
            })?;
            done += stamp.size;
        }
    }
    progress(crate::t("Проверка копии"), done, total);
    stage.verify(stop)?;
    for tree in &trees {
        if snapshot(&tree.root, stop)? != tree.snapshot {
            return Err(crate::t("Исходная папка изменилась во время переноса. Повтори после завершения обработки.").into());
        }
    }
    progress(crate::t("Сохранение настроек"), done, total);
    checked::check(stop)?;
    let before = state.clone();
    if let Err(error) = state.save(models, dest.clone(), seal) {
        // If the final flush failed after an atomic rename, the manifest may
        // already point at this tree. Never roll back an ambiguous commit.
        if before.check_manifest().is_err() {
            stage.committed = true;
            return Err(crate::tf!(
                "{error} Копия оставлена в {}. Проверь диск перед повтором.",
                dest.display()
            ));
        }
        return Err(error);
    }
    stage.committed = true;
    publish(state);
    if models {
        return Ok(crate::t("Папка моделей изменена. Исходные модели оставлены как резервная копия.").into());
    }
    // Cleanup is optional after commit. If either drive changes, retain the
    // old files. Cancel during this phase leaves the verified copy in use.
    let mut retired = 0;
    progress(crate::t("Копия сохранена. Проверяю старый кэш"), done, total);
    for copy in &stage.files {
        if stop.load(Relaxed) || before.check_root(false).is_err() {
            break;
        }
        if retire(&before, state, copy, protected, stop) {
            retired += 1;
        }
    }
    let stopped = if stop.load(Relaxed) {
        crate::t(" Очистка старого кэша остановлена.")
    } else {
        ""
    };
    Ok(crate::tf!(
        "Кэш перенесён.{stopped} Удалено проверенных исходных копий: {retired}. Защищённые и неизвестные файлы оставлены на месте."
    ))
}
