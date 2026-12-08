//! Обновления из GitHub Releases: программа только узнаёт о новой версии. Скачивает её человек сам, через браузер:
//! когда программа качала exe и подменяла им себя, Защитник Windows принимал её за загрузчик вирусов.
use crate::twitch::{self, R};

/// Репозиторий, где выходят версии. Обновления берутся только отсюда.
pub const REPO: &str = "E1LlAS/FastClipper";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
}

/// Числа версии: "v0.2.1" -> [0, 2, 1]. Всё, что не число, отбрасывается.
fn parts(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches(['v', 'V']).split(['.', '-', '+']).map_while(|p| p.parse::<u64>().ok()).collect()
}

/// Версия a новее версии b.
pub fn newer(a: &str, b: &str) -> bool {
    let (x, y) = (parts(a), parts(b));
    if x.is_empty() {
        return false;
    }
    for i in 0..x.len().max(y.len()) {
        let (p, q) = (x.get(i).copied().unwrap_or(0), y.get(i).copied().unwrap_or(0));
        if p != q {
            return p > q;
        }
    }
    false
}

/// Последний релиз, если он новее этой программы. None — обновлений нет.
pub fn check() -> R<Option<Release>> {
    // код ответа проверяем сами: при лимите GitHub (403) приходит JSON без версии, и это не «обновлений нет»
    let (code, text) = twitch::get_text(&format!("https://api.github.com/repos/{REPO}/releases/latest"))?;
    if code != 200 {
        return Err(format!("GitHub ответил {code}"));
    }
    let d: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let tag = d["tag_name"].as_str().unwrap_or_default().to_string();
    if tag.is_empty() || !newer(&tag, VERSION) {
        return Ok(None);
    }
    Ok(Some(Release { version: tag.trim_start_matches(['v', 'V']).to_string() }))
}

/// Убирает файлы, оставшиеся от прежнего способа обновления (до 0.3.2 программа заменяла свой файл сама).
pub fn cleanup() {
    if let Ok(me) = std::env::current_exe() {
        let _ = std::fs::remove_file(me.with_extension("old"));
        let _ = std::fs::remove_file(me.with_extension("new"));
    }
}
