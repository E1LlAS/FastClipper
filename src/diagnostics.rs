//! Только технические события. Не пишем команды, stderr, имена файлов и ссылки.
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

pub fn start() {
    ACTIVE.store(true, Ordering::Release);
    record(format_args!(
        "Запуск FastClipper {} | CPU потоков={} | GPU разрешён={}",
        crate::update::VERSION,
        std::thread::available_parallelism().map_or(0, usize::from),
        crate::ff::GPU_ON.load(Ordering::Relaxed)
    ));
}

/// Remove common URI credentials and query strings before detailed logs are
/// shown, copied or written. Only redact recognized shapes; never add secrets.
pub(crate) fn redact(text: &str) -> String {
    static URI: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?i)\b(?:https?|socks5h?)://[^\s<>"']+"#).unwrap()
    });
    let text = URI.replace_all(text, |c: &regex::Captures| {
        let original = &c[0];
        let (scheme, tail) = original.split_once("://").unwrap();
        let authority_end = tail.find(['/', '?', '#']).unwrap_or(tail.len());
        let (authority, path) = tail.split_at(authority_end);
        let host = authority.rsplit('@').next().unwrap_or("");
        let path = path.split(['?', '#']).next().unwrap_or("");
        format!("{scheme}://{host}{path}")
    });
    static TOKEN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?i)(bearer\s+|oauth:|access_token[=:]\s*)[^\s,;&<>"']+"#).unwrap()
    });
    TOKEN.replace_all(&text, "${1}[скрыто]").into_owned()
}

#[test]
fn technical_log_removes_synthetic_credentials() {
    let clean = redact("https://name:secret@host.test/abc?k=secret Bearer token123");
    assert_eq!(clean,"https://host.test/abc Bearer [скрыто]");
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
    Ok(lines.join("\n"))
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
        assert!(read_tail(&log_dir).unwrap().contains("Сохраняю видео"));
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
