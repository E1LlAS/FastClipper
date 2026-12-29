//! Cleanup plans are frozen at preview. Confirmation checks the current
//! protected set, receipt, file ID, timestamps and contents again.
use super::*;
use checked::Stamp;
use roots::State;
use std::collections::{BTreeMap, HashSet};

pub(super) const CATEGORIES: [&str; 8] = [
    "Превью",
    "Распознанная речь",
    "Анализ видео",
    "Результаты нейросетей",
    "Временные видео",
    "Незавершённые операции",
    "Модели",
    "Инструменты",
];

#[derive(Default)]
pub(super) struct Protected(HashSet<PathBuf>);
impl Protected {
    pub fn from_paths(paths: Vec<String>, stop: &AtomicBool) -> R<Self> {
        let mut keys = HashSet::new();
        for path in paths {
            checked::check(stop)?;
            if path.trim().is_empty() || path.contains("://") {
                continue;
            }
            let path = Path::new(&path);
            keys.insert(store::path_key(path));
            keys.insert(lexical(path));
        }
        Ok(Self(keys))
    }
    pub fn contains(&self, path: &Path) -> bool {
        self.0.contains(&lexical(path)) || self.0.contains(&store::path_key(path))
    }

    // The persistent speech index refers to a transcript by its content
    // key. A closed editor or a collapsed index still depends on that file.
    pub fn include_catalog(&mut self, state: &State, stop: &AtomicBool) -> R<()> {
        #[derive(Deserialize)]
        struct Reference {
            version: String,
        }
        let root = state.profile.join("speech-index").join("v1");
        if checked::absent(&root) {
            return Ok(());
        }
        let invalid = crate::t("Не удалось проверить ссылки индекса речи. Очистка и перенос кэша отменены.");
        checked::directory(&root).map_err(|_| invalid)?;
        for item in fs::read_dir(&root).map_err(|_| invalid)? {
            checked::check(stop)?;
            let path = item.map_err(|_| invalid)?.path();
            if !path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("json")) {
                continue;
            }
            let (bytes, _) = checked::bytes(&path, 1024 * 1024).map_err(|_| invalid)?;
            let entry: Reference = serde_json::from_slice(&bytes).map_err(|_| invalid)?;
            if entry.version.len() != 64 || !entry.version.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(invalid.into());
            }
            let file = state.transcripts().join(format!("{}.json", entry.version));
            self.0.insert(lexical(&file));
            self.0.insert(store::path_key(&file));
        }
        Ok(())
    }
}
fn lexical(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
    #[cfg(windows)]
    return PathBuf::from(absolute.to_string_lossy().to_lowercase());
    #[cfg(not(windows))]
    return absolute;
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Proof {
    path: PathBuf,
    stamp: Stamp,
    pub sum: String,
}
impl Proof {
    fn new(path: &Path, stamp: Stamp, sum: String) -> Self {
        Self {
            path: store::path_key(path),
            stamp,
            sum,
        }
    }
    fn matches(&self, path: &Path, stamp: Stamp) -> bool {
        self.stamp == stamp
            && self.path == store::path_key(path)
            && self.sum.len() == 64
            && self.sum.bytes().all(|v| v.is_ascii_hexdigit())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Receipt {
    pub proof: Proof,
    sidecar: Stamp,
    hash: String,
}

fn receipt_path(state: &State, path: &Path) -> PathBuf {
    let name = format!(
        "{:x}.json",
        Sha256::digest(store::path_key(path).to_string_lossy().as_bytes())
    );
    // A v1 checksum cannot distinguish a user replacement with the same
    // contents. Preserve old cache files until a producer writes them again.
    state.profile.join("cache-owners").join("v2").join(name)
}

pub(super) fn receipt(state: &State, path: &Path, stamp: Stamp) -> Option<Receipt> {
    let key = receipt_path(state, path);
    if checked::absent(&key) {
        return None;
    }
    let (bytes, sidecar) = checked::bytes(&key, 128 * 1024).ok()?;
    let proof: Proof = serde_json::from_slice(&bytes).ok()?;
    if !proof.matches(path, stamp) {
        return None;
    }
    Some(Receipt {
        proof,
        sidecar,
        hash: format!("{:x}", Sha256::digest(bytes)),
    })
}

pub(super) fn classify(state: &State, path: &Path) -> usize {
    if path.starts_with(state.root(true)) {
        6
    } else if path.starts_with(state.profile.join("tools")) {
        7
    } else if path.starts_with(state.transcripts()) {
        1
    } else if path.starts_with(state.root(false).join("thumbs")) {
        0
    } else if path.starts_with(state.root(false).join("editor")) {
        3
    } else if path.starts_with(store::tmp_dir()) {
        if matches!(
            path.extension().and_then(|x| x.to_str()),
            Some("mp4" | "ts" | "mkv" | "webm" | "mov")
        ) {
            4
        } else {
            5
        }
    } else {
        2
    }
}

pub(super) fn cache_candidate(state: &State, path: &Path) -> bool {
    (path.starts_with(state.root(false)) || path.starts_with(state.transcripts()))
        && path.file_name().is_some_and(|n| n != ".fc-data")
        && matches!(classify(state, path), 0..=2)
}

pub(super) fn write_receipt(state: &State, path: &Path, stamp: Stamp, sum: String) -> R<Receipt> {
    if !cache_candidate(state, path) || !checked::plain(path) {
        return Err(crate::t("Путь кэша изменился.").into());
    }
    let key = receipt_path(state, path);
    let mut folder = state.profile.clone();
    for component in ["cache-owners", "v2"] {
        folder.push(component);
        if checked::absent(&folder)
            && let Err(e) = fs::create_dir(&folder)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(store::disk_hint(&e));
        }
        checked::directory(&folder).map_err(|e| store::disk_hint(&e))?;
    }
    // Never overwrite an unknown sidecar, directory or link.
    if !checked::absent(&key) {
        let (bytes, _) = checked::bytes(&key, 128 * 1024)?;
        if !serde_json::from_slice::<Proof>(&bytes).is_ok_and(|p| p.path == store::path_key(path)) {
            return Err(crate::t("Неизвестный файл подтверждения. Он оставлен без изменений.").into());
        }
    }
    let proof = Proof::new(path, stamp, sum);
    store::write_json(&key, &proof).map_err(|e| store::disk_hint(&e))?;
    receipt(state, path, stamp)
        .filter(|r| r.proof == proof)
        .ok_or(crate::t("Не удалось подтвердить запись кэша.").into())
}

pub(crate) fn remember(path: &Path) {
    // Writers never wait on a long move. A late write simply remains outside
    // the set eligible for cleanup until the producer publishes it again.
    let Ok(_lock) = roots::MUTATION.try_lock() else { return };
    let state = roots::current();
    if !cache_candidate(&state, path) || state.ready(false).is_err() {
        return;
    }
    let Ok((mut file, stamp)) = checked::read(path) else {
        return;
    };
    if let Ok(sum) = checked::digest(&mut file, &AtomicBool::new(false))
        && checked::stamp(&file).ok() == Some(stamp)
    {
        let _ = write_receipt(&state, path, stamp, sum);
    }
}

#[derive(Clone)]
pub(super) struct Entry {
    pub path: PathBuf,
    pub stamp: Stamp,
    pub receipt: Receipt,
}
#[derive(Default)]
pub(super) struct Bucket {
    pub size: u64,
    pub candidates: Vec<Entry>,
}
#[derive(Default)]
pub(super) struct Inventory {
    pub buckets: [Bucket; 8],
    pub models: BTreeMap<PathBuf, Stamp>,
    pub skipped: usize,
}

impl Inventory {
    pub fn scan(state: &State, stop: &AtomicBool) -> R<Self> {
        let mut inventory = Self::default();
        let cache = state.root(false);
        let mut dirs = vec![
            cache.clone(),
            state.root(true),
            state.profile.join("tools"),
            store::tmp_dir(),
        ];
        if !state.transcripts().starts_with(&cache) {
            dirs.push(state.transcripts());
        }
        let can_clean = state.ready(false).is_ok();
        for root in dirs {
            checked::check(stop)?;
            if checked::absent(&root) {
                continue;
            }
            let snapshot = checked::scan(&root, false, stop)?;
            inventory.skipped += snapshot.skipped;
            for (path, stamp) in snapshot.files {
                checked::check(stop)?;
                if path.file_name().is_some_and(|n| n == ".fc-data") {
                    continue;
                }
                let category = classify(state, &path);
                let bucket = &mut inventory.buckets[category];
                bucket.size = bucket.size.saturating_add(stamp.size);
                if category == 6 {
                    inventory.models.insert(path, stamp);
                } else if can_clean
                    && cache_candidate(state, &path)
                    && let Some(receipt) = receipt(state, &path, stamp)
                {
                    bucket.candidates.push(Entry { path, stamp, receipt });
                }
            }
        }
        Ok(inventory)
    }
}

pub(super) fn expired(mut files: Vec<Entry>, limit: &Limits, now: SystemTime) -> Vec<Entry> {
    files.sort_by_key(|e| e.stamp.modified);
    let age = [0, 7, 14, 30].get(limit.age).copied().unwrap_or(0);
    let mut total = files.iter().fold(0u64, |sum, e| sum.saturating_add(e.stamp.size));
    files.retain(|e| {
        let old = now.duration_since(e.stamp.modified).unwrap_or_default();
        let quota = limit.max_gb > 0 && total > u64::from(limit.max_gb) * 1_000_000_000;
        let delete =
            (quota || (age > 0 && old >= Duration::from_secs(age * 86400))) && old >= Duration::from_secs(86400);
        if delete {
            total = total.saturating_sub(e.stamp.size);
        }
        delete
    });
    files
}

fn authorized(state: &State, entry: &Entry, protected: &Protected) -> bool {
    cache_candidate(state, &entry.path)
        && !protected.contains(&entry.path)
        && receipt(state, &entry.path, entry.stamp).as_ref() == Some(&entry.receipt)
}

pub(super) fn preview(state: &State, files: &[Entry], protected: &Protected, stop: &AtomicBool) -> R<Vec<Entry>> {
    state.ready(false)?;
    let mut approved = Vec::new();
    for entry in files {
        checked::check(stop)?;
        if authorized(state, entry, protected)
            && let Ok((mut file, current)) = checked::read(&entry.path)
            && current == entry.stamp
            && checked::digest(&mut file, stop)? == entry.receipt.proof.sum
        {
            approved.push(entry.clone());
        }
    }
    Ok(approved)
}

pub(super) fn forget(state: &State, _path: &Path, receipt: &Receipt) {
    let key = receipt_path(state, &receipt.proof.path);
    let _ = checked::remove(&key, receipt.sidecar, &receipt.hash, &AtomicBool::new(false));
}

pub(super) fn purge(state: &State, entries: &[Entry], protected: &Protected, stop: &AtomicBool) -> R<String> {
    state.ready(false)?;
    let mut cleaned = 0u64;
    let mut removed = 0usize;
    for entry in entries {
        if stop.load(Relaxed) {
            break;
        }
        state.ready(false)?;
        if !authorized(state, entry, protected) {
            continue;
        }
        if checked::remove(&entry.path, entry.stamp, &entry.receipt.proof.sum, stop).is_ok() {
            forget(state, &entry.path, &entry.receipt);
            cleaned = cleaned.saturating_add(entry.stamp.size);
            removed += 1;
        }
    }
    let prefix = if stop.load(Relaxed) {
        crate::t("Остановлено. ")
    } else {
        ""
    };
    Ok(crate::tf!(
        "{prefix}Удалено файлов: {removed} из {}. Освобождено {}.",
        entries.len(),
        human(cleaned)
    ))
}
