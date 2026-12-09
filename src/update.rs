//! Обновления из GitHub Releases. По умолчанию программа только узнаёт о новой версии и открывает страницу релиза:
//! скачать и поставить её сама она может, если человек включил это в настройках (тогда файл сверяется с суммой релиза).
use crate::twitch::{self, R};

/// Репозиторий, где выходят версии. Обновления берутся только отсюда.
pub const REPO: &str = "E1LlAS/FastClipper";
/// Версия для показа и сравнения. Если понадобится четвёртая цифра (мелкая правка), её дописывают здесь: Cargo четыре числа не принимает.
pub const VERSION: &str = concat!(env!("CARGO_PKG_VERSION"), ".1");
#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    /// Ссылка на FastClipper.exe в релизе, его размер и SHA-256 (как посчитал GitHub). Для обновления прямо из программы.
    pub url: String,
    pub size: u64,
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
    let asset = d["assets"].as_array().and_then(|a| a.iter().find(|x| x["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case("FastClipper.exe"))).cloned()).unwrap_or_default();
    let url = asset["browser_download_url"].as_str().unwrap_or_default().to_string();
    Ok(Some(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        // файл берём только со страниц релизов этого репозитория
        url: if url.starts_with(&format!("https://github.com/{REPO}/releases/download/")) { url } else { String::new() },
        size: asset["size"].as_u64().unwrap_or(0),
        sha256: asset["digest"].as_str().and_then(|x| x.strip_prefix("sha256:")).unwrap_or_default().to_lowercase(),
    }))
}

/// Обновление прямо из программы (включается в настройках): скачивает новую версию рядом и ставит её на место старой.
/// Работающий exe в Windows нельзя перезаписать, но можно переименовать: старый становится .old, новый встаёт на его имя.
/// Файл принимается, только если GitHub прислал его контрольную сумму и она совпала.
pub fn install(rel: &Release, progress: impl FnMut(f64)) -> R<()> {
    if rel.url.is_empty() || rel.sha256.len() != 64 {
        return Err("в релизе нет файла программы или его контрольной суммы".into());
    }
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let (new, old) = (me.with_extension("new"), me.with_extension("old"));
    let _ = std::fs::remove_file(&new);
    twitch::download(&rel.url, &new, None, progress)?;
    let bytes = std::fs::read(&new).unwrap_or_default();
    let sum = {
        use sha2::Digest;
        sha2::Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect::<String>()
    };
    if bytes.len() < 1_000_000 || (rel.size > 0 && bytes.len() as u64 != rel.size) || !bytes.starts_with(b"MZ") || sum != rel.sha256 {
        let _ = std::fs::remove_file(&new);
        return Err("скачанный файл не совпал с выложенным, обновление отменено".into());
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
    if let Ok(me) = std::env::current_exe() {
        let _ = std::process::Command::new(me).spawn();
    }
    std::process::exit(0)
}

/// Убирает файлы прошлого обновления. Вызывается при запуске.
pub fn cleanup() {
    if let Ok(me) = std::env::current_exe() {
        let _ = std::fs::remove_file(me.with_extension("old"));
        let _ = std::fs::remove_file(me.with_extension("new"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_order() {
        assert!(newer("v0.4.0", "0.3.5"));
        assert!(newer("0.3.5.1", "0.3.5"));
        assert!(newer("0.3.10", "0.3.9"));
        assert!(!newer("0.3.5", "0.3.5"));
        assert!(!newer("0.3.5", "0.3.5.1"));
        assert!(!newer("", "0.3.5"));
        assert!(!newer("не версия", "0.3.5"));
    }
}
