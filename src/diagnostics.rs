//! Только технические события. Не пишем команды, stderr, имена файлов и ссылки.
mod network;
pub(crate) use network::network_report;

use std::{
    fs,
    io::{self, Write},
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

static LOCK: Mutex<()> = Mutex::new(());
static ACTIVE: AtomicBool = AtomicBool::new(false);
static FAILED: AtomicBool = AtomicBool::new(false);
const LIMIT: u64 = 512 * 1024;
const FILE: &str = "diagnostics.log";
const OLD: &str = "diagnostics.previous.log";

fn append(dir: &Path, line: &str) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let path = dir.join(FILE);
    if path.metadata().is_ok_and(|m| m.len() >= LIMIT) {
        fs::rename(&path, dir.join(OLD))?;
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    let entry = format!(
        "{} pid={} {:?} | {}\n",
        chrono::Local::now().format("%F %T%.3f %:z"),
        std::process::id(),
        std::thread::current().id(),
        line
    );
    file.write_all(entry.as_bytes())?;
    file.sync_all()
}

/// Window creation can fail before the normal logging session starts.
pub(crate) fn record_startup_failure(advice: &'static str) -> bool {
    if crate::store::NO_SAVE.load(Ordering::Relaxed) { return false; }
    let _guard=LOCK.lock().unwrap_or_else(|e| e.into_inner());
    append(&crate::store::app_dir().join("logs"),
        &format!("FastClipper {} | {advice}", crate::update::VERSION)).is_ok()
}

pub fn start() {
    ACTIVE.store(true, Ordering::Release);
    record(format_args!(
        "Запуск FastClipper {} | CPU потоков={} | GPU разрешён={}",
        crate::update::VERSION,
        std::thread::available_parallelism().map_or(0, usize::from),
        crate::ff::GPU_ON.load(Ordering::Relaxed)
    ));
}

/// Session messages still describe the user's operations. Strip credentials
/// before displaying them. Technical events never use these descriptions.
pub(crate) fn redact(text: &str) -> String {
    use std::sync::LazyLock;
    static SECRET: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r#"(?i)(\b(?:bearer|basic)\s+|\b(?:oauth|access_token|refresh_token|(?:fc_(?:tiktok|google)_)?client_secret|code_verifier|authorization_code|code|api[_-]?key|password|token|пароль|токен)["']?\s*[:=]\s*)(?:"[^"\r\n]*"|'[^'\r\n]*'|[^\s,;&<>"']+)"#).unwrap()
    });
    static URL: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r#"(?i)\b(?:https?|socks[45]h?|wss?|ftp|file)://[^\s<>"']+"#).unwrap()
    });
    static ACCOUNT: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r#"(?i)[^\s<>"'@]+@[\w.:_-]+"#).unwrap()
    });
    static PATH: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r#"(?i)(?:\b[a-z]:[\\/]|\\\\[^\\\s]+\\|/(?:home|users|mnt|tmp)/)[^\r\n"<>|]*"#).unwrap()
    });
    let text = URL.replace_all(text, "[ссылка]");
    let text = SECRET.replace_all(&text, |m: &regex::Captures<'_>| {
        // Preserve the closing delimiter of a redacted JSON field. Running
        // the display filter on an already sanitized log must be idempotent.
        let token = &m[0][m[1].len()..];
        let tail = &token[token.trim_end_matches('}').len()..];
        format!("{}[скрыто]{}", &m[1], tail)
    });
    let text = ACCOUNT.replace_all(&text, "[адрес]");
    PATH.replace_all(&text, "[путь]").into_owned()
}

#[test]
fn oauth_diagnostics_hide_the_code_verifier_and_token_fields() {
    let raw = r#"{"code":"fixture-code","code_verifier":"fixture-pkce","access_token":"fixture-grant","refresh_token":"fixture-refresh","client_secret":"fixture-secret"} FC_TIKTOK_CLIENT_SECRET=fixture-server"#;
    let clean = redact(raw);
    assert!(!clean.contains("fixture"));
    assert_eq!(clean.matches("[скрыто]").count(), 6);
    assert_eq!(redact(&clean), clean);
}

#[test]
fn technical_log_removes_synthetic_credentials() {
    let clean = redact("https://name:secret@host.test/abc?k=secret Bearer token123");
    assert_eq!(clean,"[ссылка] Bearer [скрыто]");
    let raw = r#"{"password":"first last"} ws://local:12/stream OAuth:x-secret test@secret.ru D:\Users\User Name\movie.mp4"#;
    let clean = redact(raw);
    for marker in ["first", "last", "local", "stream", "secret", "User", "movie"] {
        assert!(!clean.contains(marker), "{clean}");
    }
    assert_eq!(clean, redact(&clean));
    let safe = "Монтаж | фон=true баннеров=8 сцен=1 | код=Some(0)";
    assert_eq!(safe, redact(safe));
}

pub fn record(event: std::fmt::Arguments<'_>) {
    if !ACTIVE.load(Ordering::Acquire) || crate::store::NO_SAVE.load(Ordering::Relaxed) {
        return;
    }
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if append(&crate::store::app_dir().join("logs"), &redact(&event.to_string())).is_err() {
        FAILED.store(true, Ordering::Relaxed);
    }
}
pub fn failed() -> bool {
    FAILED.load(Ordering::Relaxed)
}

fn read_tail(dir: &Path) -> io::Result<String> {
    let mut bytes = match fs::read(dir.join(OLD)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => vec![],
        other => other?,
    };
    bytes.extend(fs::read(dir.join(FILE))?);
    let s = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<_> = s.lines().rev().take(180).collect();
    lines.reverse();
    // Include rotated, pre-upgrade files only through the same filter.
    Ok(redact(&lines.join("\n")))
}
pub fn recent() -> io::Result<String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    read_tail(&crate::store::app_dir().join("logs"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn survives_kill() {
        const KEY: &str = "FC_TEST_DIAG_CHILD_DIR";
        if let Some(dir) = std::env::var_os(KEY) {
            let path = Path::new(&dir);
            start();
            crate::export_progress::Progress::default().begin(crate::export_progress::Stage::Encode);
            fs::write(path.join("ready"), []).unwrap();
            std::thread::sleep(std::time::Duration::from_secs(30));
            return;
        }
        let dir = std::env::temp_dir().join(format!("fc-diag-{:016x}", rand::random::<u64>()));
        fs::create_dir(&dir).unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "diagnostics::tests::survives_kill"])
            .env(KEY, &dir)
            .env("APPDATA", &dir)
            .env("FC_PROFILE_DIR", dir.join("FastClipper"))
            .spawn()
            .unwrap();
        for _ in 0..500 {
            if dir.join("ready").exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(dir.join("ready").exists());
        let log_dir = dir.join("FastClipper").join("logs");
        append(&log_dir, "Restart").unwrap();
        let log = read_tail(&log_dir).unwrap();
        append(&log_dir, r"История проверки D:\Users\Synthetic Name\movie.mp4").unwrap();
        let exported = read_tail(&log_dir).unwrap();
        assert!(!exported.contains("Synthetic Name") && !exported.contains("movie.mp4"));
        let phase = format!("Экспорт | {}", crate::export_progress::Stage::Encode.title());
        assert!(log.find(&phase).is_some_and(|at| log[at..].contains("Restart")));
        for _ in 0..2 {
            fs::OpenOptions::new()
                .write(true)
                .open(log_dir.join(FILE))
                .unwrap()
                .set_len(LIMIT)
                .unwrap();
            append(&log_dir, "Rotate").unwrap();
            assert!(read_tail(&log_dir).unwrap().contains("Rotate"));
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
