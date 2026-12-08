//! Обновление программы из GitHub Releases: проверка новой версии, скачивание и замена своего exe.
use crate::twitch::{self, R};
use std::path::PathBuf;

/// Репозиторий, где выходят версии. Обновления берутся только отсюда.
pub const REPO: &str = "E1LlAS/FastClipper";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// Имя файла программы в релизе.
const ASSET: &str = "FastClipper.exe";

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub size: u64,
    /// SHA-256 файла, как его посчитал GitHub (пусто, если GitHub его не прислал).
    pub sha256: String,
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

/// Последний релиз, если он новее этой программы и в нём есть FastClipper.exe. None — обновлений нет.
pub fn check() -> R<Option<Release>> {
    let d = twitch::get_json(&format!("https://api.github.com/repos/{REPO}/releases/latest"))?;
    let tag = d["tag_name"].as_str().unwrap_or_default().to_string();
    if tag.is_empty() || !newer(&tag, VERSION) {
        return Ok(None);
    }
    let asset = d["assets"].as_array().and_then(|a| a.iter().find(|x| x["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(ASSET))).cloned());
    let Some(a) = asset else { return Ok(None) };
    let url = a["browser_download_url"].as_str().unwrap_or_default().to_string();
    // файл берём только со страниц релизов этого репозитория
    if !url.starts_with(&format!("https://github.com/{REPO}/releases/download/")) {
        return Err("в релизе неожиданная ссылка на файл".into());
    }
    Ok(Some(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        url,
        size: a["size"].as_u64().unwrap_or(0),
        sha256: a["digest"].as_str().and_then(|x| x.strip_prefix("sha256:")).unwrap_or_default().to_lowercase(),
    }))
}

fn exe() -> R<PathBuf> {
    std::env::current_exe().map_err(|e| e.to_string())
}

/// Скачивает новую версию рядом с программой и ставит её на место старой.
/// Работающий exe в Windows нельзя перезаписать, но можно переименовать: старый становится .old, новый встаёт на его имя.
pub fn install(rel: &Release, progress: impl FnMut(f64)) -> R<()> {
    let me = exe()?;
    let new = me.with_extension("new");
    let old = me.with_extension("old");
    let _ = std::fs::remove_file(&new);
    twitch::download(&rel.url, &new, None, progress)?;
    let len = std::fs::metadata(&new).map(|m| m.len()).unwrap_or(0);
    let bytes = std::fs::read(&new).unwrap_or_default();
    let head: Vec<u8> = bytes.iter().take(2).copied().collect();
    let sum = {
        use sha2::Digest;
        sha2::Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    // файл целый и это программа Windows: размер и контрольная сумма как в релизе, начало «MZ»
    if len < 1_000_000 || (rel.size > 0 && len != rel.size) || head != b"MZ" || (!rel.sha256.is_empty() && sum != rel.sha256) {
        let _ = std::fs::remove_file(&new);
        return Err("скачанный файл повреждён, обновление отменено".into());
    }
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&me, &old).map_err(|e| format!("не получилось заменить программу ({e}). Возможно, она лежит в папке без права записи"))?;
    if let Err(e) = std::fs::rename(&new, &me) {
        // вернуть старую на место, чтобы программа не пропала
        let _ = std::fs::rename(&old, &me);
        return Err(format!("не получилось поставить новую версию ({e})"));
    }
    Ok(())
}

/// Запускает программу заново (уже новую) и закрывает эту.
pub fn restart() -> ! {
    if let Ok(me) = exe() {
        let _ = std::process::Command::new(me).spawn();
    }
    std::process::exit(0)
}

/// Убирает файлы прошлого обновления. Вызывается при запуске.
pub fn cleanup() {
    if let Ok(me) = exe() {
        let _ = std::fs::remove_file(me.with_extension("old"));
        let _ = std::fs::remove_file(me.with_extension("new"));
    }
}
