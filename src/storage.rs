//! Storage operations are serialized. The host refreshes protected paths on
//! demand, and the worker verifies file identity again at the point of use.
use crate::{store, w};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, RwLock,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, SystemTime},
};

mod checked;
mod inventory;
pub(crate) mod model_versions;
mod panel;
mod render_work;
mod roots;
#[cfg(test)]
mod tests;
pub(crate) mod tool_repair;
mod transfer;

pub(crate) use inventory::remember;
pub(crate) use panel::Panel;
pub(crate) use render_work::RenderWork;
pub(crate) use roots::{cache, for_tools, init, models, transcripts};

type R<T> = Result<T, String>;

/// Used by the separate live-analysis model controls. Keep the approved
/// catalogue, path, size and digest bound together for that route too.
pub(crate) fn remove_verified_model(path: &Path, size: u64, digest: &str) -> Result<(), String> {
    use crate::edit::studio::models::{ALL, Model};
    let _guard = roots::MUTATION
        .try_lock()
        .map_err(|_| crate::t("Дождись завершения операции с хранилищем."))?;
    let state = roots::current();
    state.ready(true)?;
    let allowed = ALL
        .iter()
        .copied()
        .chain([Model::Yamnet, Model::UltraFace])
        .any(|m| state.root(true).join(m.file()) == path && size == m.size() && digest == m.digest());
    if !allowed {
        return Err(crate::t("Путь или версия модели не совпали с поставкой. Файл сохранён.").into());
    }
    let stop = AtomicBool::new(false);
    let stamp = panel::verified(path, size, digest, &stop)?;
    checked::remove(path, stamp, digest, &stop)
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq, Eq)]
#[serde(default)]
pub(crate) struct Limits {
    age: usize,
    max_gb: u32,
}

fn human(bytes: u64) -> String {
    let size: String = if bytes == 0 {
        crate::t("0 Б").into()
    } else if bytes < 1_000_000 {
        crate::tf!("{:.1} КБ", bytes as f64 / 1e3)
    } else if bytes < 1_000_000_000 {
        crate::tf!("{:.1} МБ", bytes as f64 / 1e6)
    } else {
        crate::tf!("{:.2} ГБ", bytes as f64 / 1e9)
    };
    if crate::i18n::english() { size } else { size.replace('.', ",") }
}
