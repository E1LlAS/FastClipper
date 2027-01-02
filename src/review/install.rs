//! Atomic, per-profile installation. The public EXE contains pins and the model
//! manifests only. No global installation, elevated privileges or shared caches.
use super::portable;
use crate::{
    store,
    twitch::{self, R},
};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};
mod verified;
pub(crate) const VIDEO: &str = "ffmpeg-9.1";
pub(crate) const LINKS: &str = "yt-dlp-2026.12.12";
pub(crate) const UPSCALE: &str = "realesrgan-20220424";
pub(crate) const BGE: &str = "bge-m3";
pub(super) const BGE_MANIFEST: &str = "models/manifests/registry.ollama.ai/library/bge-m3/latest";
pub(crate) const QWEN: &str = "qwen3-vl-2b-instruct";
pub(crate) const SPEECH: &str = "speech-tools-b5907";
const SPEECH_PINS: &str = include_str!("speech.pins");
// The old, shared runtime is still used by 1.1.1. Verify its exact old
// inventory in place. New installs extract only the Whisper allowlist.
const OLD_SPEECH_PINS: &str = concat!(include_str!("speech-legacy-extra.pins"), include_str!("speech.pins"));
const MARKER: &str = ".fastclipper-package";
const HASH_ERROR: &str = "Не совпала контрольная сумма. Повтори загрузку.";
const FILE_ERROR: &str = "Не удалось записать файлы. Проверь место на диске и права на папку.";
const STOP: &str = "Загрузка остановлена.";
const RUNTIME_URL: &str =
    "https://github.com/ollama/ollama/releases/download/v0.40.25/ollama-windows-amd64.zip";
const SPEECH_URL: &str =
    "https://github.com/ggml-org/whisper.cpp/releases/download/b5907/whisper-bin-x64.zip";

pub(crate) fn is_pack(name: &str) -> bool {
    matches!(name, QWEN | SPEECH | VIDEO | LINKS | UPSCALE | BGE)
}
pub(crate) fn dir(tools: &Path, name: &str) -> PathBuf {
    match name {
        VIDEO | LINKS => tools.join("verified").join(name),
        _ => crate::storage::for_tools(tools).join(name),
    }
}
pub(super) fn path(name: &str) -> PathBuf {
    dir(&store::tools_dir(), name)
}
fn list(name: &str) -> &'static str {
    match name {
        QWEN => portable::PINS,
        VIDEO => include_str!("video.pins"),
        LINKS => include_str!("links.pins"),
        UPSCALE => include_str!("upscale.pins"),
        BGE => include_str!("bge.pins"),
        SPEECH => SPEECH_PINS,
        _ => "",
    }
}
fn installed_list(dir: &Path, name: &str) -> &'static str {
    if name == SPEECH && dir.join("runtime/parakeet-cli.exe").is_file() {
        OLD_SPEECH_PINS
    } else {
        list(name)
    }
}
fn pins(name: &str) -> impl Iterator<Item = (&'static str, &'static str, u64)> + use<> {
    parse_pins(list(name))
}
fn parse_pins(manifest: &'static str) -> impl Iterator<Item = (&'static str, &'static str, u64)> {
    manifest.lines().filter_map(|row| {
        let (hash, rest) = row.split_once(' ')?;
        let (size, path) = rest.split_once(' ')?;
        Some((path, hash, size.parse().ok()?))
    })
}
pub(crate) fn speech_download_bytes() -> u64 {
    verified::archive_bytes(SPEECH)
}

pub(crate) fn bytes(name: &str) -> u64 {
    pins(name).map(|(_, _, s)| s).sum()
}
fn manifest(name: &str) -> Option<&'static [u8]> {
    if name == BGE_MANIFEST {
        Some(include_bytes!("bge-v1.json"))
    } else if name.starts_with("models/manifests-v2/") {
        Some(include_bytes!("qwen-v2.json"))
    } else if name.starts_with("models/manifests/") {
        Some(include_bytes!("qwen-v1.json"))
    } else {
        None
    }
}
pub(crate) fn installed(tools: &Path, name: &str) -> Option<u64> {
    let d = dir(tools, name);
    if !is_pack(name) || !d.join(MARKER).is_file() {
        return None;
    }
    let ready = match name {
        QWEN => d.join("runtime/ollama.exe").is_file() && d.join(portable::MANIFEST).is_file(),
        SPEECH => d.join("runtime/whisper-cli.exe").is_file(),
        BGE => d.join("runtime/ollama.exe").is_file() && d.join(BGE_MANIFEST).is_file()
            && d.join("models/blobs/sha256-daec91ffb5dd0c27411bd71f29932917c49cf529a641d0168496c3a501e3062c").is_file(),
        VIDEO | LINKS | UPSCALE => pins(name).all(|(p, _, len)| {
            portable::regular(&d.join(p)).is_ok_and(|f| f.is_file() && f.len() == len)
        }),
        _ => false,
    };
    ready.then(|| parse_pins(installed_list(&d, name)).map(|(_, _, bytes)| bytes).sum())
}
pub(crate) fn video_digest(exe:&str) -> Option<&'static str> {
    pins(VIDEO).find(|(path,_,_)|path.strip_prefix("runtime/")==Some(exe)).map(|(_,h,_)|h)
}
pub(crate) fn package_for(exe: &str) -> Option<&'static str> {
    match exe {
        "ffmpeg.exe" | "ffplay.exe" | "ffprobe.exe" => Some(VIDEO),
        "yt-dlp.exe" => Some(LINKS),
        "whisper-cli.exe" => Some(SPEECH),
        "realesrgan-ncnn-vulkan.exe" => Some(UPSCALE),
        _ => None,
    }
}
pub(crate) fn tool(exe: &str) -> Option<PathBuf> {
    let name = package_for(exe)?;
    let root = path(name);
    let path = root.join("runtime").join(exe);
    (portable::regular(&root).is_ok_and(|m|m.is_dir())
        && portable::regular(&root.join(MARKER)).is_ok_and(|m|m.is_file() && m.len() == name.len() as u64)
        && portable::regular(&root.join("runtime")).is_ok_and(|m|m.is_dir())
        && portable::regular(&path).is_ok_and(|m|m.is_file())).then_some(path)
}
pub(crate) fn speech_tool(name: &str) -> Option<PathBuf> {
    if name != "whisper-cli.exe" {
        return None;
    }
    let root = path(SPEECH);
    (root.join(MARKER).is_file() && root.join("runtime").join(name).is_file())
        .then(|| root.join("runtime").join(name))
}
pub(crate) fn check_tool(p: &Path) -> R<()> {
    let root = path(SPEECH);
    if p.starts_with(&root) {
        portable::verify(&root, installed_list(&root, SPEECH), &AtomicBool::new(false))
            .map_err(|_| crate::t("Повреждены модули распознавания речи. Переустанови их в «Нейросетях»."))?;
    }
    Ok(())
}
fn check(stop: &AtomicBool) -> R<()> {
    if stop.load(Ordering::Acquire) {
        Err(STOP.into())
    } else {
        Ok(())
    }
}
fn transfer(
    mut reader: impl Read,
    mut file: impl Write,
    size: u64,
    digest: &str,
    stop: &AtomicBool,
    step: &dyn Fn(u64),
) -> R<()> {
    let mut sha = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut got = 0u64;
    let mut prev = 0;
    loop {
        check(stop)?;
        let n = reader
            .read(&mut buf)
            .map_err(|_| crate::t("Соединение прервано. Повтори загрузку."))?;
        if n == 0 {
            break;
        }
        got += n as u64;
        if got > size {
            return Err(HASH_ERROR.into());
        }
        sha.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|_| FILE_ERROR)?;
        if got - prev >= 2_000_000 || got == size {
            step(got);
            prev = got;
        }
    }
    if got != size || format!("{:x}", sha.finalize()) != digest {
        return Err(HASH_ERROR.into());
    }
    file.flush().map_err(|_| FILE_ERROR)?;
    check(stop)
}
fn download(
    url: &str,
    out: &Path,
    size: u64,
    hash: &str,
    stop: &AtomicBool,
    step: &dyn Fn(u64),
) -> R<()> {
    check(stop)?;
    let source = if url.contains("github.com/") {
        "GitHub"
    } else {
        "Ollama"
    };
    let r = verified::agent()
        .get(url)
        .call()
        .map_err(|_| crate::tf!("Нет соединения с {source}."))?;
    if !r.status().is_success() {
        return Err(crate::tf!("Сервер {source} ответил {}.", r.status().as_u16()));
    }
    let file = fs::File::create_new(out).map_err(|_| FILE_ERROR)?;
    transfer(r.into_body().into_reader(), file, size, hash, stop, step)
}
struct Stage(PathBuf);
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn unpack(
    root: &Path,
    archive: &Path,
    name: &str,
    stop: &AtomicBool,
    step: &dyn Fn(String),
) -> R<()> {
    let bad = crate::t("Повреждён архив модулей.");
    let mut zip =
        zip::ZipArchive::new(fs::File::open(archive).map_err(|_| bad)?).map_err(|_| bad)?;
    let mut extracted = 0;
    for (p, h, s) in pins(name) {
        let Some(rel) = p.strip_prefix("runtime/") else {
            continue;
        };
        let member = match name {
            SPEECH => format!("Release/{rel}"),
            VIDEO if rel == "LICENSE" => format!("ffmpeg-9.1-essentials_build/{rel}"),
            VIDEO => format!("ffmpeg-9.1-essentials_build/bin/{rel}"),
            _ => rel.to_owned(),
        };
        let mut item = zip.by_name(&member).map_err(|_| bad)?;
        if item.size() != s {
            return Err(bad.into());
        }
        // All output paths originate in the embedded allowlist, never the ZIP index.
        let out = root.join(p);
        fs::create_dir_all(out.parent().unwrap()).map_err(|_| FILE_ERROR)?;
        let file = fs::File::create_new(&out).map_err(|_| FILE_ERROR)?;
        transfer(&mut item, file, s, h, stop, &|n| {
            step(crate::tf!("Распаковка · {}", crate::transfer::size(extracted + n)))
        })?;
        extracted += s;
    }
    Ok(())
}
// Ollama writes these two derived files on the first inference. The package
// manifest covers the downloaded files only. Older installations can leave
// both entries behind even after the package marker has been removed.
const QWEN_CACHE: &[(&str, u64, &str)] = &[
    (
        "sha256-4dc7bc5863d7fc3ad784acf677f72f009ab5fd3758855f1996b678b621817190.json",
        767,
        "bec4ccd4c6c6cd5f236f20a8b856701ad79e0562c18b25f438e51a58c1d9f6ec",
    ),
    (
        "sha256-bd2179e37645d5435e0214e5399e5997408a7e9685ba527cbb60726e6a32fd99.json",
        6798,
        "92cc422be1f2b3a5fcfb0820a55d57506cb3e4ce958ddc51599b14def435a3af",
    ),
];

const BGE_CACHE: &[(&str,u64,&str)] = &[(
    "sha256-daec91ffb5dd0c27411bd71f29932917c49cf529a641d0168496c3a501e3062c.json",
    1161,
    "202e8c8cd5ac0678525af6222f983986fbf8812a210b2fc6ef654572308f00d2"
)];
fn clear_model_cache(root: &Path, entries: &[(&str, u64, &str)]) {
    let models = root.join("models");
    let cache = models.join("metadata");
    if ![root, &models, &cache]
        .iter()
        .all(|p| portable::regular(p).is_ok_and(|m| m.is_dir()))
        || root.join(MARKER).try_exists().unwrap_or(true)
    {
        return;
    }
    for &(name, size, hash) in entries {
        let file = cache.join(name);
        if !portable::regular(&file).is_ok_and(|m| m.is_file() && m.len() == size) {
            continue;
        }
        let _ = store::remove_matching(&file, |p| {
            portable::regular(p).is_ok_and(|m| m.is_file() && m.len() == size)
                && fs::read(p).is_ok_and(|data| format!("{:x}", Sha256::digest(data)) == hash)
        });
    }
    // Never recurse into an unknown folder or delete user-added files.
    for folder in [&cache, &models, root] {
        let _ = fs::remove_dir(folder);
    }
}

pub(crate) fn install(tools: &Path, name: &str, stop: &AtomicBool, step: &dyn Fn(String)) -> R<()> {
    install_report(tools, name, stop, step).map(|_| ())
}

/// A repaired video package returns the location of its preserved predecessor.
pub(crate) fn install_report(
    tools: &Path,
    name: &str,
    stop: &AtomicBool,
    step: &dyn Fn(String),
) -> R<Option<PathBuf>> {
    if !is_pack(name) {
        return Err(crate::t("Нет такой модели.").into());
    }
    check(stop)?;
    let target = if matches!(name, VIDEO | LINKS) {
        Some(crate::storage::tool_repair::Target::prepare(tools, name, MARKER, pins(name))?)
    } else {
        None
    };
    if installed(tools, name).is_some() {
        step(crate::t("Проверяю SHA-256").into());
        match verify_installed(tools, name, stop) {
            Ok(()) => return Ok(None),
            Err(reason) if target.is_none() => return Err(reason),
            // A damaged member can have the correct length. Only the two
            // owned, inventoried video packages can be replaced in place.
            Err(_) => check(stop)?,
        }
    }
    if name == QWEN && super::ollama::external_ready() {
        step("Модель уже есть в Ollama.".into());
        return Ok(None);
    }
    let dst = dir(tools, name);
    let parent = dst.parent().ok_or(FILE_ERROR)?;
    fs::create_dir_all(parent).map_err(|_| FILE_ERROR)?;
    if !portable::regular(parent)?.is_dir() {
        return Err(FILE_ERROR.into());
    }
    check(stop)?;
    if name == QWEN {
        clear_model_cache(&dst, QWEN_CACHE);
    } else if name == BGE {
        clear_model_cache(&dst, BGE_CACHE);
    }
    if target.is_none() && dst.try_exists().unwrap_or(true) {
        return Err(crate::t("Папка компонентов уже занята. Проверь файлы.").into());
    }
    // The compressed archive and unpacked runtime coexist until all files pass verification.
    let need = bytes(name).max(verified::archive_bytes(name) + pins(name)
        .filter(|(p,_,_)| p.starts_with("runtime/")).map(|(_,_,len)|len).sum::<u64>()) + 100_000_000;
    if twitch::download_space::available_on(parent)
        .map_err(|_| FILE_ERROR)?
        .is_some_and(|b| b < need)
    {
        return Err(crate::t("На диске недостаточно места для установки компонента.").into());
    }
    let stage = parent.join(format!(".fc-model-{:032x}", rand::random::<u128>()));
    fs::create_dir(&stage).map_err(|_| FILE_ERROR)?;
    let _guard = Stage(stage.clone());
    verified::runtime(&stage, name, stop, step)?;
    let model_total = pins(name).filter(|(p,_,_)|p.starts_with("models/blobs/"))
        .map(|(_,_,len)|len).sum::<u64>();
    let mut received = 0u64;
    for (p, hash, size) in pins(name).filter(|(p, _, _)| p.starts_with("models/")) {
        check(stop)?;
        let out = stage.join(p);
        fs::create_dir_all(out.parent().unwrap()).map_err(|_| FILE_ERROR)?;
        if let Some(data) = manifest(p) {
            transfer(data, fs::File::create_new(&out).map_err(|_| FILE_ERROR)?, size, hash, stop, &|_| {})?;
        } else if p.starts_with("models/blobs/") {
            let family = if name == BGE { "bge-m3" } else { "qwen3-vl" };
            let url = format!("https://registry.ollama.ai/v2/library/{family}/blobs/sha256:{hash}");
            download(&url, &out, size, hash, stop, &|n| {
                step(crate::transfer::file_progress(crate::t("Модель"), received + n, model_total))
            })?;
            received += size;
        }
    }
    step(crate::t("Проверяю комплект…").into());
    if let Some(target) = target {
        check(stop)?;
        fs::File::create_new(stage.join(MARKER))
            .and_then(|mut file| file.write_all(name.as_bytes()))
            .map_err(|_| FILE_ERROR)?;
        return target.publish(&stage, stop, || verify_at(&stage, name, stop));
    }
    portable::verify(&stage, list(name), stop).map_err(|_| HASH_ERROR)?;
    check(stop)?;
    fs::write(stage.join(MARKER), name.as_bytes()).map_err(|_| FILE_ERROR)?;
    if dst.try_exists().unwrap_or(true) {
        return Err(crate::t("Папка уже занята.").into());
    }
    check(stop)?;
    fs::rename(&stage, &dst).map_err(|_| FILE_ERROR)?;
    Ok(None)
}
/// Read-only verification of the private, pinned distribution. Never read or
/// launch a system installation to identify a local model version.
pub(crate) fn verify_installed(tools: &Path, name: &str, stop: &AtomicBool) -> R<()> {
    verify_at(&dir(tools, name), name, stop)
}

fn verify_at(d: &Path, name: &str, stop: &AtomicBool) -> R<()> {
    verify_at_reporting(d, name, stop, &|_, _| {})
}

pub(super) fn verify_at_reporting(
    d: &Path,
    name: &str,
    stop: &AtomicBool,
    progress: &dyn Fn(u64, u64),
) -> R<()> {
    if !is_pack(name)
        || !portable::regular(d.parent().ok_or(FILE_ERROR)?)?.is_dir()
        || !portable::regular(d)?.is_dir()
        || !portable::regular(&d.join(MARKER))?.is_file()
        || portable::regular(&d.join(MARKER))?.len() != name.len() as u64
        || fs::read(d.join(MARKER)).ok().as_deref() != Some(name.as_bytes())
    {
        return Err(crate::t("Не найден установленный FastClipper комплект.").into());
    }
    portable::verify_reporting(d, installed_list(d, name), stop, progress)?;
    check(stop)
}
pub(crate) fn remove(tools: &Path, name: &str, stop: &AtomicBool) -> R<()> {
    let d = dir(tools, name);
    if !is_pack(name) {
        return Err(crate::t("Не найден установленный FastClipper комплект.").into());
    }
    check(stop)?;
    // Hold each model file and its marker before validating the complete set.
    // The marker is last. Unknown files and shared runtimes are never listed.
    let mut files = Vec::new();
    let mut dirs = std::collections::BTreeSet::new();
    for (p, _, _) in parse_pins(installed_list(&d, name)) {
        let f = d.join(p);
        for parent in f.ancestors().skip(1).take_while(|p| *p != d) {
            dirs.insert(parent.to_owned());
        }
        files.push(f);
    }
    files.push(d.join(MARKER));
    store::remove_verified_group(&files, || verify_at(&d, name, stop))?;
    for folder in dirs.into_iter().rev() {
        let _ = fs::remove_dir(folder);
    }
    if name == QWEN {
        clear_model_cache(&d, QWEN_CACHE);
    } else if name == BGE {
        clear_model_cache(&d, BGE_CACHE);
    }
    let _ = fs::remove_dir(&d);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn whisper_install_is_standalone_and_accepts_only_known_legacy_files() {
        assert_eq!(parse_pins(OLD_SPEECH_PINS).map(|p| p.2).sum::<u64>(), 18_366_976);
        assert!(pins(SPEECH).any(|p| p.0.ends_with("whisper-cli.exe")));
        assert!(!pins(SPEECH).any(|p| p.0.contains("parakeet")));
        assert!(speech_tool("parakeet-cli.exe").is_none());
    }
    #[test]
    fn release_sizes_are_the_sum_of_pinned_files() {
        for (name, size) in [(SPEECH, 17_395_712), (QWEN, 3_356_706_901)] {
            assert_eq!(size, bytes(name));
            for (p, h, s) in pins(name) {
                if p.starts_with("models/manifests") {
                    let data = manifest(p).unwrap();
                    assert_eq!(data.len() as u64, s);
                    assert_eq!(format!("{:x}", Sha256::digest(data)), h);
                }
            }
        }
        assert_eq!(bytes("unknown"), 0);
    }
    #[test]
    fn bounded_component_copies_reject_cancelled_wrong_truncated_and_oversized_inputs() {
        let sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        for (data, stop, ok) in [
            ("abc", false, true),
            ("ab", false, false),
            ("abcd", false, false),
            ("def", false, false),
            ("abc", true, false),
        ] {
            let mut out = Vec::new();
            assert_eq!(
                transfer(
                    data.as_bytes(),
                    &mut out,
                    3,
                    sha,
                    &AtomicBool::new(stop),
                    &|_| {}
                )
                .is_ok(),
                ok
            );
            assert!(out.len() <= 3);
        }
    }
    #[test]
    fn qwen_reinstall_recovers_old_cache_and_preserves_unknown_files() {
        let work = crate::live::SessionDir::new("qwen-cache").unwrap();
        let root = dir(&work.0.join("tools"), QWEN);
        let cache = root.join("models/metadata");
        fs::create_dir_all(&cache).unwrap();
        let expected = [(
            "derived.json",
            3,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        )];
        let path = cache.join(expected[0].0);
        let extra = cache.join("other.json");
        fs::write(&path, "abc").unwrap();
        fs::write(root.join(MARKER), QWEN).unwrap();
        clear_model_cache(&root, &expected);
        assert!(path.exists());
        fs::remove_file(root.join(MARKER)).unwrap();
        fs::write(&path, "def").unwrap();
        fs::write(&extra, "abc").unwrap();
        clear_model_cache(&root, &expected);
        assert_eq!(fs::read(&path).unwrap(), b"def");
        fs::write(&path, "abc").unwrap();
        clear_model_cache(&root, &expected);
        assert!(!path.exists());
        assert_eq!(fs::read(&extra).unwrap(), b"abc");
        fs::remove_file(extra).unwrap();
        clear_model_cache(&root, &expected);
        assert!(!root.exists());
    }
    #[test]
    fn unregistered_or_third_party_folders_are_never_removed() {
        let work = crate::live::SessionDir::new("remove-user-pack").unwrap();
        let tools = work.0.join("tools");
        let p = dir(&tools, QWEN);
        fs::create_dir_all(&p).unwrap();
        let mine = p.join("keep.txt");
        fs::write(&mine, "user").unwrap();
        assert_eq!(installed(&tools, QWEN), None);
        assert!(remove(&tools, QWEN, &AtomicBool::new(false)).is_err());
        assert_eq!(fs::read_to_string(mine).unwrap(), "user");
    }
}
