//! Обновления из GitHub Releases. По умолчанию программа только узнаёт о новой версии и открывает страницу релиза:
//! скачать и поставить её сама она может, если человек включил это в настройках (тогда файл сверяется с суммой релиза).
use crate::twitch::{self, R};
pub(crate) mod manifest;
mod signed;

/// Репозиторий, где выходят версии. Обновления берутся только отсюда.
pub const REPO: &str = manifest::REPOSITORY;
/// Версию приложения и ресурсов Windows задаёт build.rs.
pub const VERSION: &str = env!("FASTCLIPPER_VERSION");
const UPDATE_ASSET: &str = manifest::FILE;

fn asset_url(tag: &str) -> String {
    format!("https://github.com/{REPO}/releases/download/{tag}/{UPDATE_ASSET}")
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    /// Ссылка на FastClipper.exe в релизе, его размер и SHA-256 (как посчитал GitHub). Для обновления прямо из программы.
    pub url: String,
    pub size: u64,
    pub sha256: String,
    pub(crate) proof: Option<manifest::Envelope>,
}
impl Release {
    pub(crate) fn label(&self)->String {
        self.proof.as_ref().map_or_else(||self.version.clone(),
            |p|crate::tf!("{} · сборка {}",self.version,p.release.build))
    }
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
        return Err(crate::tf!("GitHub ответил {code}"));
    }
    let d: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if let Some(rel)=release_from_metadata(&d,VERSION){return Ok(Some(rel));}
    signed::check(&d)
}

fn release_from_metadata(d: &serde_json::Value, current: &str) -> Option<Release> {
    let tag = d["tag_name"].as_str().unwrap_or_default().to_string();
    if tag.is_empty() || !newer(&tag, current) {
        return None;
    }
    let asset = d["assets"].as_array()
        .and_then(|assets| assets.iter().find(|x| x["name"].as_str() == Some(UPDATE_ASSET)))
        .unwrap_or(&serde_json::Value::Null);
    let url = asset["browser_download_url"].as_str().unwrap_or_default().to_string();
    Some(Release {
        version: tag.trim_start_matches(['v', 'V']).to_string(),
        // файл берём только со страниц релизов этого репозитория
        url: if url == asset_url(&tag) { url } else { String::new() },
        size: asset["size"].as_u64().unwrap_or(0),
        sha256: asset["digest"].as_str().and_then(|x| x.strip_prefix("sha256:")).unwrap_or_default().to_lowercase(),
        proof:None,
    })
}

/// Validate an exact-size, bounded binary or archive without reading it all in
/// memory. Release assets without an authoritative digest are not installed.
pub(crate) fn verify_asset(path: &std::path::Path, size: u64, sha: &str, magic: &[u8], max: u64) -> R<()> {
    use sha2::Digest;
    use std::io::Read;
    if size == 0 || size > max || sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(crate::t("нет проверяемого размера или SHA-256").into());
    }
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() != size {
        return Err(crate::t("размер файла не совпал с опубликованным").into());
    }
    let mut input = file.take(size.saturating_add(1));
    let mut header = vec![0; magic.len()];
    input.read_exact(&mut header).map_err(|e| e.to_string())?;
    if header != magic { return Err(crate::t("неожиданный формат файла").into()); }
    let mut hash = sha2::Sha256::new();
    hash.update(&header);
    let count = std::io::copy(&mut input, &mut hash).map_err(|e| e.to_string())?;
    let actual = format!("{:x}", hash.finalize());
    if count + header.len() as u64 != size || !actual.eq_ignore_ascii_case(sha) {
        return Err(crate::t("контрольная сумма файла не совпала").into());
    }
    Ok(())
}

fn fetch_verified_url(
    url: &str, sha: &str, size: u64, target: &std::path::Path, magic: &[u8], max: u64,
    download: impl FnOnce(&str, &std::path::Path, u64) -> R<()>,
) -> R<()> {
    if size == 0 || size > max || sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(crate::t("нет проверяемого размера или SHA-256").into());
    }
    let (pending, handle) = crate::store::PendingFile::create(target, "fc-download").map_err(|e| e.to_string())?;
    drop(handle);
    download(url, pending.path(), size)?;
    verify_asset(pending.path(), size, sha, magic, max)?;
    pending.publish_new(target).map_err(|e| e.to_string())
}

const UPDATE_PREFIX: &str = ".fastclipper-update-";
const UPDATE_LIMIT: u64 = manifest::MAX_EXE;
const READY_ARG: &str = "--fc-update-ready-v1";

struct Prepared {
    _lock: std::fs::File,
    target: std::path::PathBuf,
    stage: std::path::PathBuf,
    nonce: String,
    release:Release,
    running:crate::store::OwnedMedia,
}
static PREPARED: std::sync::Mutex<Option<Prepared>> = std::sync::Mutex::new(None);
pub(crate) fn discard_prepared() {
    if let Some(p) = PREPARED.lock().unwrap_or_else(|e| e.into_inner()).take() {
        let next=p.stage.join("FastClipper.next.exe");
        if verify_asset(&next,p.release.size,&p.release.sha256,b"MZ",UPDATE_LIMIT).is_ok() {
            let _=std::fs::remove_file(next);
        }
        let _ = std::fs::remove_dir(p.stage);
    }
}
pub(crate) static RESTART_REQUESTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A verified artifact is staged without replacing the running program.
/// Only the real running executable and the bounded network transport are
/// exposed in production. Tests can exercise this flow on disposable copies.
pub fn install(rel: &Release, progress: impl FnMut(f64)) -> R<()> {
    let target = std::env::current_exe().map_err(|e| e.to_string())?;
    prepare_update(rel, target, |url, path, limit| {
        twitch::download_bounded(url, path, limit, progress)
    })
}

fn prepare_update(
    rel: &Release,
    target: std::path::PathBuf,
    download: impl FnOnce(&str, &std::path::Path, u64) -> R<()>,
) -> R<()> {
    let mut prepared = PREPARED.lock().unwrap_or_else(|e| e.into_inner());
    if prepared.is_some() { return Err(crate::t("обновление уже подготовлено").into()); }
    if !["v", "V", ""].iter().any(|prefix| rel.url == asset_url(&format!("{prefix}{}", rel.version)))
        || rel.size < manifest::MIN_EXE {
        return Err(crate::t("Релиз не поддерживает безопасное обновление. Скачай его вручную с официальной страницы.").into());
    }
    // One writer to this executable even if the application has different
    // portable profiles. Keep the lock inode stable across processes.
    let lock = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false)
        .open(target.with_extension("fc-update-lock")).map_err(|e| e.to_string())?;
    lock.try_lock().map_err(|e| crate::tf!("Не удалось заблокировать обновление: {e}"))?;
    signed::allow(rel,None)?;
    let running=crate::store::OwnedMedia::inspect(&target).map_err(|_|crate::t("Не удалось подтвердить текущий файл программы."))?;
    if rel.proof.is_some(){signed::confirm_running(&target)?;}
    let nonce = format!("{:016x}", rand::random::<u64>());
    let stage = target.with_file_name(format!("{UPDATE_PREFIX}{nonce}"));
    std::fs::create_dir(&stage).map_err(|e| e.to_string())?;
    let new = stage.join("FastClipper.next.exe");
    if let Err(e) = fetch_verified_url(&rel.url, &rel.sha256, rel.size, &new, b"MZ", UPDATE_LIMIT, download) {
        let _ = std::fs::remove_dir(&stage);
        return Err(e);
    }
    if let Err(reason)=signed::allow(rel,Some(&new)) {
        let _=std::fs::remove_file(&new);
        let _=std::fs::remove_dir(&stage);
        return Err(reason);
    }
    // Informational only. Never read an executable path or an expected digest from the profile.
    let attempt=match &rel.proof{
        Some(p)=>serde_json::json!({"version":rel.version,"build":p.release.build}),
        None=>serde_json::Value::String(rel.version.clone()),
    };
    if let Err(e)=crate::store::write_json(&crate::store::app_dir().join("update-attempt.json"),&attempt) {
        crate::diagnostics::record(format_args!("Не удалось записать состояние обновления | {:?}", e.kind()));
    }
    *prepared = Some(Prepared {_lock:lock,target,stage,nonce,release:rel.clone(),running});
    Ok(())
}

pub(crate) fn previous_attempt() -> Option<String> {
    let path=crate::store::app_dir().join("update-attempt.json");
    if path.metadata().ok()?.len()>128 {return None;}
    let value=crate::store::read_json::<serde_json::Value>(&path)?;
    let (v,build)=if let Some(version)=value.as_str(){(version,None)}
        else{(value["version"].as_str()?,Some(value["build"].as_u64()?))};
    if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit() || b==b'.') {return None;}
    let _=std::fs::remove_file(path);
    Some(if let Some(number)=build && v==VERSION {
        if signed::build().is_none_or(|current|current<number) {
            crate::tf!("Сборка {number} не установлена. Повтори обновление в настройках.")
        }else{crate::tf!("Запущена версия {VERSION} · сборка {}.",signed::build()?)}
    }else if newer(v,VERSION) {
        crate::tf!("Версия {v} не установлена. Запущена {VERSION}. Повтори обновление в настройках.")
    } else {crate::tf!("Запущена версия {VERSION}.")})
}

pub(crate) fn ready_marker(args: &[String]) -> Option<std::path::PathBuf> {
    let nonce = args.get(2).filter(|v| v.len() == 16 && v.bytes().all(|c| c.is_ascii_hexdigit()))?;
    if args.get(1).map(String::as_str) != Some(READY_ARG) { return None; }
    let exe = std::env::current_exe().ok()?;
    let stage = exe.with_file_name(format!("{UPDATE_PREFIX}{nonce}"));
    if !stage.symlink_metadata().is_ok_and(|m| m.is_dir()) || !stage.join("FastClipper.previous.exe").is_file() {
        return None;
    }
    Some(stage.join("ready"))
}

pub(crate) fn acknowledge_ready(marker: &std::path::Path) -> R<()> {
    std::fs::File::create_new(marker).and_then(|f| f.sync_all()).map_err(|e| e.to_string())
}

fn replace_and_check(
    target: &std::path::Path,
    stage: &std::path::Path,
    start_and_check: impl FnOnce() -> R<()>,
) -> R<()> {
    let backup = stage.join("FastClipper.previous.exe");
    let next = stage.join("FastClipper.next.exe");
    let rejected = stage.join("FastClipper.failed.exe");
    if backup.exists() || rejected.exists() { return Err(crate::t("Папка операции обновления уже использована.").into()); }
    std::fs::rename(target, &backup).map_err(|e|crate::tf!("Не удалось сохранить рабочую версию: {e}"))?;
    if let Err(e) = std::fs::rename(next, target) {
        return match std::fs::rename(&backup,target) {
            Ok(()) => Err(crate::tf!("Обновление не применено, рабочая версия возвращена: {e}")),
            Err(rollback) => Err(crate::tf!("Сбой обновления: {e}; сбой отката: {rollback}. Резерв: {}", backup.display())),
        };
    }
    if let Err(e) = start_and_check() {
        return match std::fs::rename(target, rejected).and_then(|()|std::fs::rename(&backup,target)) {
            Ok(()) => Err(crate::tf!("Новая версия не прошла проверку запуска. Рабочая версия возвращена: {e}")),
            Err(rollback) => Err(crate::tf!("Сбой запуска: {e}; сбой отката: {rollback}. Резерв: {}", backup.display())),
        };
    }
    // Keep an explicit recovery copy even after successful startup. Nothing
    // ever cleans unknown sibling .old/.new files from an ordinary launch.
    Ok(())
}

/// The first frame gets its own deadline. Once it appears, a separate
/// stability window applies even on a slow disk at the end of startup.
#[derive(Default)]
struct LaunchWindow(Option<std::time::Duration>);

impl LaunchWindow {
    fn check(&mut self, elapsed:std::time::Duration, marker:bool) -> Result<bool, &'static str> {
        use std::time::Duration;
        match self.0 {
            Some(_) if !marker => Err(crate::t("подтверждение запуска исчезло")),
            Some(at) => Ok(elapsed.saturating_sub(at) >= Duration::from_secs(2)),
            None if elapsed > Duration::from_secs(60) => Err(crate::t("не получено подтверждение от окна программы")),
            None => {
                if marker { self.0 = Some(elapsed); }
                Ok(false)
            }
        }
    }
}

fn health_check(target: &std::path::Path, stage: &std::path::Path, nonce: &str) -> R<std::process::Child> {
    use std::time::{Duration, Instant};
    let mut child = std::process::Command::new(target).arg(READY_ARG).arg(nonce)
        .spawn().map_err(|e| crate::tf!("Новая версия не запустилась: {e}"))?;
    let started = Instant::now();
    let mut launch = LaunchWindow::default();
    let marker = stage.join("ready");
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Err(crate::tf!("процесс завершился ({status})")),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(crate::tf!("не удалось проверить процесс: {e}"));
            }
            Ok(None) => {}
        }
        match launch.check(started.elapsed(), marker.is_file()) {
            Ok(true) => return Ok(child),
            Ok(false) => {}
            Err(reason) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(reason.into());
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Called after GUI shutdown has released the profile writer lock.
pub fn restart() -> R<()> {
    apply_prepared(|target, stage, nonce| health_check(target, stage, nonce).map(drop))
}

fn apply_prepared(
    start: impl FnOnce(&std::path::Path, &std::path::Path, &str) -> R<()>,
) -> R<()> {
    let prepared = PREPARED.lock().unwrap_or_else(|e| e.into_inner())
        .take().ok_or(crate::t("обновление не подготовлено"))?;
    let Prepared{target,stage,nonce,release,running,..} = &prepared;
    let next=stage.join("FastClipper.next.exe");
    verify_asset(&next, release.size, &release.sha256, b"MZ", UPDATE_LIMIT)?;
    signed::allow(release,Some(&next))?;
    if !running.still_owned().unwrap_or(false){return Err(crate::t("Файл программы уже изменён. Проверь обновления заново.").into());}
    replace_and_check(target,stage,||start(target,stage,nonce))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slow_first_frame_gets_two_full_seconds_before_approval() {
        use std::time::Duration as D;
        for start in [0, 29_500, 59_999, 60_000] {
            let mut probe = LaunchWindow::default();
            assert_eq!(probe.check(D::from_millis(start), true), Ok(false));
            assert_eq!(probe.check(D::from_millis(start+1999), true), Ok(false));
            assert_eq!(probe.check(D::from_millis(start+2000), true), Ok(true));
        }
    }

    #[test]
    fn missing_or_disappearing_launch_marker_times_out_or_fails() {
        use std::time::Duration as D;
        let mut probe=LaunchWindow::default();
        assert_eq!(probe.check(D::from_secs(59), false), Ok(false));
        assert!(probe.check(D::from_secs(61), false).is_err());
        assert!(probe.check(D::from_secs(61), true).is_err());
        let mut probe=LaunchWindow::default();
        assert_eq!(probe.check(D::from_secs(1), true), Ok(false));
        assert!(probe.check(D::from_secs(3), false).is_err());
    }

    #[test]
    fn updates_use_the_public_exe_and_its_own_digest() {
        let mut data = serde_json::json!({
            "tag_name":"v1.0.1",
            "assets":[
                {"name":"FastClipper.zip","size":12},
                {"name":"FastClipper-update-v1.exe","size":34},
                {"name":"FastClipper.exe","size":5000000,
                 "browser_download_url":format!("https://github.com/{REPO}/releases/download/v1.0.1/FastClipper.exe"),
                 "digest":format!("sha256:{}", "a".repeat(64))}
            ]
        });
        let rel = release_from_metadata(&data, "1.0.0").unwrap();
        assert_eq!(rel.url, asset_url("v1.0.1"));
        assert_eq!(rel.size, 5000000);
        assert_eq!(rel.sha256, "a".repeat(64));
        assert!(release_from_metadata(&data,"1.0.1").is_none());
        data["assets"][2]["browser_download_url"] = asset_url("v1.0.0").into();
        assert!(release_from_metadata(&data,"1.0.0").unwrap().url.is_empty());
        data["assets"].as_array_mut().unwrap().pop();
        assert!(release_from_metadata(&data,"1.0.0").unwrap().url.is_empty());
    }

    #[test]
    fn version_order() {
        assert!(newer("v1.0.1.1", "1.0.1"));
        assert!(!newer("v1.0.1", "1.0.1.1"));
        assert!(newer("v1.0.0", "0.9.1.1"));
        assert!(!newer("v0.9.1.1", "1.0.0"));
        assert!(newer("v0.4.0", "0.3.5"));
        assert!(newer("0.3.5.1", "0.3.5"));
        assert!(newer("0.3.10", "0.3.9"));
        assert!(!newer("0.3.5", "0.3.5"));
        assert!(!newer("0.3.5", "0.3.5.1"));
        assert!(!newer("", "0.3.5"));
        assert!(!newer("не версия", "0.3.5"));
    }
}

#[test]
fn update_accepts_only_matching_local_bytes() {
    use sha2::Digest;
    let input = b"MZ valid synthetic data";
    let p = std::env::temp_dir().join(format!("fc-verify-asset-{:016x}", rand::random::<u64>()));
    let mut file = std::fs::File::create_new(&p).unwrap();
    std::io::Write::write_all(&mut file, input).unwrap();
    drop(file);
    let digest = format!("{:x}", sha2::Sha256::digest(input));
    let size = input.len() as u64;
    assert!(verify_asset(&p,size,&digest,b"MZ",1000).is_ok());
    assert!(verify_asset(&p,size,&digest,b"PK",1000).is_err());
    assert!(verify_asset(&p,size + 1,&digest,b"MZ",1000).is_err());
    assert!(verify_asset(&p,size,&"0".repeat(64),b"MZ",1000).is_err());
    assert!(verify_asset(&p,size,&digest,b"MZ",10).is_err());
    std::fs::remove_file(p).unwrap();
}

#[test]
fn update_rolls_back_after_failed_start_without_touching_siblings() {
    let path=std::env::temp_dir().join(format!("fc-update-check-{:016x}",rand::random::<u64>()));
    let stage=path.join("stage");
    std::fs::create_dir_all(&stage).unwrap();
    let target=path.join("FastClipper.exe");
    std::fs::write(&target,b"working").unwrap();
    std::fs::write(target.with_extension("old"),b"unrelated").unwrap();
    std::fs::write(stage.join("FastClipper.next.exe"), b"verified fixture").unwrap();
    assert!(replace_and_check(&target,&stage,||Err("simulated launch failure".into())).is_err());
    assert_eq!(std::fs::read(&target).unwrap(),b"working");
    assert_eq!(std::fs::read(target.with_extension("old")).unwrap(),b"unrelated");
    assert_eq!(std::fs::read(stage.join("FastClipper.failed.exe")).unwrap(),b"verified fixture");
    std::fs::remove_dir_all(path).unwrap();
}
