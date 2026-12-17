//! Системный прокси Windows. Многие VPN-программы (Happ, v2rayN, Hiddify) по умолчанию не заворачивают
//! весь трафик, а только ставят прокси в настройках Windows: браузер через него ходит, а программа шла
//! мимо, и у человека «с VPN и без одинаково». Здесь читаем эту настройку и отдаём её через переменные
//! среды: их понимают и наши запросы, и curl, и ffmpeg, и yt-dlp.

/// Разбор строки ProxyServer: «хост:порт» или «http=хост:порт;https=хост:порт;socks=хост:порт».
pub fn parse(server: &str) -> Option<String> {
    let s = server.trim();
    if s.is_empty() {
        return None;
    }
    let ok = |hp: &str| !hp.is_empty() && hp.contains(':') && !hp.contains(char::is_whitespace);
    if !s.contains('=') {
        let hp = s.split("://").last().unwrap_or(s).trim_end_matches('/');
        return ok(hp).then(|| format!("http://{hp}"));
    }
    let find = |key: &str| s.split(';').filter_map(|p| p.trim().split_once('=')).find(|(k, _)| k.trim().eq_ignore_ascii_case(key)).map(|(_, v)| v.trim().split("://").last().unwrap_or("").trim_end_matches('/').to_string());
    if let Some(hp) = find("https").or_else(|| find("http")).filter(|hp| ok(hp)) {
        return Some(format!("http://{hp}"));
    }
    find("socks").filter(|hp| ok(hp)).map(|hp| format!("socks5://{hp}"))
}

#[cfg(windows)]
fn system() -> Option<String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ};
    let key = winreg::RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings", KEY_READ).ok()?;
    if key.get_value::<u32, _>("ProxyEnable").ok()? == 0 {
        return None;
    }
    parse(&key.get_value::<String, _>("ProxyServer").ok()?)
}

#[cfg(not(windows))]
fn system() -> Option<String> {
    None
}

const NAMES: &[&str] = &["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"];

pub(crate) fn configured() -> bool {
    NAMES.iter().any(|key| std::env::var_os(key).is_some_and(|v| !v.is_empty()))
}

/// Номер текущей настройки прокси: растёт при каждой смене. По нему twitch::agent пересобирает соединения.
pub static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// Адрес, который программа сама взяла из настроек Windows и держит в переменных среды.
static CURRENT: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn apply(url: Option<&str>) {
    // SAFETY: на Windows переменные среды меняются вызовом системы, который сам защищён от гонок;
    // программа собирается только под Windows
    unsafe {
        for n in NAMES {
            match url {
                Some(u) => std::env::set_var(n, u),
                None => std::env::remove_var(n),
            }
        }
        if url.is_some() && std::env::var_os("NO_PROXY").is_none() {
            std::env::set_var("NO_PROXY", "localhost,127.0.0.1,::1");
        }
    }
}

/// Вызывать первой строкой main, пока нет других потоков. Возвращает адрес прокси, если он включён.
pub fn init() -> Option<String> {
    // прокси задан переменной среды: это решение человека, настройки Windows тогда не читаем вовсе.
    // Заполняем им и остальные переменные, иначе ffmpeg (ему нужна HTTP_PROXY) шёл мимо
    if let Some(v) = NAMES.iter().find_map(|n| std::env::var(n).ok().filter(|v| !v.is_empty())) {
        unsafe {
            for n in NAMES {
                if std::env::var(n).map(|x| x.is_empty()).unwrap_or(true) {
                    std::env::set_var(n, &v);
                }
            }
        }
        return Some(v);
    }
    let url = system();
    if let Some(u) = &url {
        apply(Some(u));
    }
    *CURRENT.lock().unwrap() = url.clone();
    // VPN включают и выключают на ходу: раз в несколько секунд сверяемся с настройками Windows,
    // чтобы не просить человека перезапускать программу
    std::thread::spawn(|| loop {
        std::thread::sleep(std::time::Duration::from_secs(4));
        refresh();
    });
    url
}

/// Сверяет прокси с настройками Windows. true — настройка сменилась и уже применена.
pub fn refresh() -> bool {
    let now = system();
    let mut cur = CURRENT.lock().unwrap();
    if *cur == now {
        return false;
    }
    apply(now.as_deref());
    *cur = now;
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    true
}

#[cfg(test)]
mod tests {
    use super::parse;
    #[test]
    fn proxy_server_forms() {
        assert_eq!(parse("127.0.0.1:10808").as_deref(), Some("http://127.0.0.1:10808"));
        assert_eq!(parse("http://127.0.0.1:2080/").as_deref(), Some("http://127.0.0.1:2080"));
        assert_eq!(parse("http=127.0.0.1:1;https=127.0.0.1:2;socks=127.0.0.1:3").as_deref(), Some("http://127.0.0.1:2"));
        assert_eq!(parse("socks=127.0.0.1:1080").as_deref(), Some("socks5://127.0.0.1:1080"));
        assert_eq!(parse(""), None);
        assert_eq!(parse("мусор"), None);
    }
}
