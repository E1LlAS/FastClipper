//! Release URLs and lengths are immutable. Never execute an installer, read a
//! mutable "latest" feed, or fall back to unverified files from Downloads.
use super::*;
use std::time::Duration;

struct Archive {
    url: &'static str,
    bytes: u64,
    sha: &'static str,
}

fn archive(name: &str) -> Option<Archive> {
    let (url, bytes, sha) = match name {
        VIDEO => (
            "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-essentials_build.zip",
            119_467_219,
            "b9bbbb3acece000cbeec994f856649354e52c773807841e78908374b24d658fd",
        ),
        UPSCALE => (
            "https://github.com/xinntao/Real-ESRGAN/releases/download/v0.2.5.0/realesrgan-ncnn-vulkan-20220424-windows.zip",
            45_474_481,
            "abc02804e17982a3be33675e4d471e91ea374e65b70167abc09e31acb412802d",
        ),
        SPEECH => (
            SPEECH_URL,
            9_168_428,
            "ecca07b277d943e9b9f4712856a144b857271a6b333104e511e1988e80db582b",
        ),
        QWEN => (
            RUNTIME_URL,
            1_808_745_969,
            "200af8fb0c11526e1f35fff6302edd18908e571da77d30a228eeed49a73b0ec1",
        ),
        _ => return None,
    };
    Some(Archive { url, bytes, sha })
}
pub(super) fn archive_bytes(name: &str) -> u64 {
    match name {
        BGE => CORE.iter().map(|(start, end, _)| end - start + 1).sum(),
        _ => archive(name).map_or(0, |a| a.bytes),
    }
}
pub(super) fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .timeout_resolve(Some(Duration::from_secs(15)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(40)))
        .timeout_per_read(Some(Duration::from_secs(40)))
        .timeout_global(Some(Duration::from_secs(3600)))
        .http_status_as_error(false)
        .user_agent(crate::twitch::UA)
        .build()
        .into()
}

// Complete local ZIP records from Ollama v0.40.25 for Windows. The middle of
// the archive is two CUDA runtimes. BGE uses only the CPU and Vulkan files.
// Pin each HTTP range *and* every decompressed member. Reject servers ignoring
// Range before reading their response body (a 1.8 GB download would surprise users).
const CORE: [(u64, u64, &str); 2] = [
    (
        0,
        769,
        "31bb2e1865f635c75a60d4a5384b6f73da186a3a7e73e0af17e3ed32378ef437",
    ),
    (
        1_772_815_984,
        1_808_745_968,
        "011a3ac5a981836ba4fb1e8fbc2bb54eab7085257a166824366884e8f3dc459f",
    ),
];
fn core_archive(path: &Path, stop: &AtomicBool, step: &dyn Fn(String)) -> R<()> {
    let mut dst = fs::File::create_new(path).map_err(|_| FILE_ERROR)?;
    let total = archive_bytes(BGE);
    let mut received = 0;
    for (start, end, sha) in CORE {
        check(stop)?;
        let response = agent()
            .get(RUNTIME_URL)
            .header("Range", format!("bytes={start}-{end}"))
            .header("Accept-Encoding", "identity")
            .call()
            .map_err(|_| {
                crate::t(
                    "Не удалось подключиться к GitHub. Проверь соединение и повтори установку.",
                )
            })?;
        let expected = format!("bytes {start}-{end}/1808745969");
        if response.status().as_u16() != 206
            || response
                .headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok())
                != Some(expected.as_str())
        {
            return Err(crate::t("Сервер не выдал нужную часть архива Ollama. Попробуй другую сеть или повтори позже.").into());
        }
        transfer(
            response.into_body().into_reader(),
            &mut dst,
            end - start + 1,
            sha,
            stop,
            &|n| step(crate::transfer::file_progress(crate::t("Модуль поиска"), received + n, total)),
        )?;
        received += end - start + 1;
    }
    Ok(())
}
fn extract_core(reader: impl Read, stage: &Path, stop: &AtomicBool) -> R<()> {
    let mut reader = std::io::BufReader::new(reader);
    let mut wanted = pins(BGE)
        .filter_map(|(path, h, n)| {
            path.strip_prefix("runtime/")
                .map(|name| (name, (path, h, n)))
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    while let Some(mut item) =
        zip::read::read_zipfile_from_stream(&mut reader).map_err(|_| HASH_ERROR)?
    {
        check(stop)?;
        if item.is_dir() {
            continue;
        }
        let key = item.name().map_err(|_| HASH_ERROR)?;
        let (path, sha, size) = wanted.remove(key.as_ref()).ok_or(HASH_ERROR)?;
        if item.size() != size {
            return Err(HASH_ERROR.into());
        }
        let dest = stage.join(path);
        fs::create_dir_all(dest.parent().ok_or(FILE_ERROR)?).map_err(|_| FILE_ERROR)?;
        transfer(
            &mut item,
            fs::File::create_new(dest).map_err(|_| FILE_ERROR)?,
            size,
            sha,
            stop,
            &|_| {},
        )?;
    }
    if !wanted.is_empty() {
        return Err(HASH_ERROR.into());
    }
    check(stop)
}

pub(super) fn runtime(stage: &Path, name: &str, stop: &AtomicBool, step: &dyn Fn(String)) -> R<()> {
    step(crate::t("Подключаюсь к GitHub…").into());
    let path = stage.join("modules.zip");
    if name == LINKS {
        let (file, sha, len) = pins(LINKS).next().ok_or(HASH_ERROR)?;
        let out = stage.join(file);
        fs::create_dir_all(out.parent().ok_or(FILE_ERROR)?).map_err(|_| FILE_ERROR)?;
        return download(
            "https://github.com/yt-dlp/yt-dlp/releases/download/2026.12.12/yt-dlp.exe",
            &out,
            len,
            sha,
            stop,
            &|n| step(crate::transfer::file_progress(crate::t("Скачиваю"), n, len)),
        );
    }
    if name == BGE {
        core_archive(&path, stop, step)?;
        step(crate::t("Проверяю модуль поиска…").into());
        extract_core(fs::File::open(&path).map_err(|_| FILE_ERROR)?, stage, stop)?;
    } else {
        let a = archive(name).ok_or(HASH_ERROR)?;
        download(a.url, &path, a.bytes, a.sha, stop, &|n| {
            step(crate::transfer::file_progress(crate::t("Скачиваю"), n, a.bytes))
        })?;
        unpack(stage, &path, name, stop, step)?;
    }
    fs::remove_file(path).map_err(|_| FILE_ERROR)?;
    check(stop)
}

#[test]
fn large_runtime_uses_gb_and_distinguishes_the_final_chunk() {
    use crate::i18n::{self, Language};
    let total = archive_bytes(QWEN);
    let progress = |n| crate::transfer::file_progress(crate::t("Скачиваю"), n, total);
    assert_eq!(progress(500_000_000), "Скачиваю · 500 МБ из 1,81 ГБ · 27%");
    assert_eq!(progress(total - 2_000_000), "Скачиваю · Осталось 2 МБ · 99%");
    assert_eq!(progress(total - 1), "Скачиваю · Осталось < 0,1 МБ · 99%");
    assert_eq!(progress(total), "Скачиваю · 1,81 ГБ · 100%");
    i18n::set(Language::En);
    assert_eq!(progress(500_000_000), "Downloading · 500 MB of 1.81 GB · 27%");
    assert_eq!(progress(total - 1), "Downloading · < 0.1 MB left · 99%");
    assert_eq!(progress(total), "Downloading · 1.81 GB · 100%");
    i18n::set(Language::Ru);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fixed_windows_packages_have_closed_file_lists_and_consistent_digests() {
        for (name, count) in [(VIDEO, 4), (LINKS, 1), (UPSCALE, 4), (BGE, 47)] {
            let mut names = std::collections::BTreeSet::new();
            for (p, hash, n) in pins(name) {
                assert!(names.insert(p) && n > 0 && hash.len() == 64);
                assert!(hash.bytes().all(|c| c.is_ascii_hexdigit()));
                assert!(p.starts_with("runtime/") || p.starts_with("models/"));
                assert!(
                    p.split('/').all(|c| !c.is_empty()
                        && c != "."
                        && c != ".."
                        && !c.contains([':', '\\']))
                );
                if let Some(data) = manifest(p) {
                    assert_eq!(format!("{:x}", Sha256::digest(data)), hash);
                    assert_eq!(data.len() as u64, n);
                }
            }
            assert_eq!(names.len(), count);
        }
        assert_eq!(pins(LINKS).next().unwrap().1, crate::extra::YTDLP_SHA256);
        assert_eq!(archive_bytes(BGE), 35_930_755);
        assert!(pins(BGE).all(|(p, _, _)| !p.contains("/cuda_")));
        assert!(package_for("../ffmpeg.exe").is_none());
    }

    #[test]
    fn cancelled_or_incomplete_download_never_creates_a_ready_package() {
        let d = crate::live::SessionDir::new("tools-stop").unwrap();
        let root = d.0.join("tools");
        for name in [VIDEO, LINKS, SPEECH, UPSCALE, BGE] {
            let dst = dir(&root, name);
            assert!(install(&root, name, &AtomicBool::new(true), &|_| {}).is_err());
            assert!(!dst.exists());
            fs::create_dir_all(&dst).unwrap();
            fs::write(dst.join("keep.txt"), "mine").unwrap();
            assert!(install(&root, name, &AtomicBool::new(false), &|_| {}).is_err());
            assert_eq!(installed(&root, name), None);
            assert_eq!(fs::read_to_string(dst.join("keep.txt")).unwrap(), "mine");
        }
        assert!(extract_core(&b"truncated"[..], &d.0, &AtomicBool::new(false)).is_err());
    }

    #[test]
    #[ignore = "Downloads the pinned Qwen package in a disposable FC_TEST_PACKAGES profile only"]
    fn install_review_model_in_empty_windows_profile() {
        let base = PathBuf::from(std::env::var_os("FC_TEST_PACKAGES").unwrap());
        assert!(base.is_absolute() && base.join("synthetic-only.flag").is_file());
        assert!(std::env::var_os("FC_TEST").is_some());
        assert_eq!(store::app_dir(), base.join("profile"));
        let tools = store::tools_dir();
        let package = dir(&tools, QWEN);
        assert!(package.starts_with(base.join("profile")) && !package.exists());
        // This scenario exercises the bundled model, with no external Ollama.
        drop(std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 11434))
            .expect("Use a test host without another Ollama instance"));
        let stop = AtomicBool::new(false);
        let last = std::cell::RefCell::new(String::new());
        install(&tools, QWEN, &stop, &|message| {
            last.replace(message);
        })
        .unwrap_or_else(|e| panic!("Qwen at {}: {e}", last.borrow()));
        assert_eq!(installed(&tools, QWEN), Some(bytes(QWEN)));
        verify_installed(&tools, QWEN, &stop).unwrap();
        install(&tools, QWEN, &stop, &|message| {
            assert_eq!(message, crate::t("Проверяю SHA-256"));
        })
        .unwrap();
    }

    #[test]
    #[ignore = "Explicit download test. Requires a disposable profile with FC_TEST_PACKAGES set."]
    fn install_in_empty_windows_profile() {
        let base = PathBuf::from(std::env::var_os("FC_TEST_PACKAGES").unwrap());
        assert!(base.is_absolute() && base.join("synthetic-only.flag").is_file());
        assert_eq!(store::app_dir(), base.join("profile"));
        let tools = store::tools_dir();
        let stop = AtomicBool::new(false);
        for name in [VIDEO, LINKS, SPEECH, UPSCALE, BGE] {
            assert!(dir(&tools, name).starts_with(&base));
            let last = std::cell::RefCell::new(String::new());
            install(&tools, name, &stop, &|s| {
                last.replace(s);
            })
            .unwrap_or_else(|e| panic!("{name} at {}: {e}", last.borrow()));
            assert_eq!(installed(&tools, name), Some(bytes(name)));
            verify_installed(&tools, name, &stop).unwrap();
            install(&tools, name, &stop, &|msg| {
                assert_eq!(msg, crate::t("Проверяю SHA-256"))
            })
            .unwrap();
            eprintln!("Verified {name}");
            if name == VIDEO {
                crate::ff::refresh_path();
                for exe in [
                    crate::ff::ffmpeg(),
                    crate::ff::ffprobe(),
                    crate::ff::ffplay(),
                ] {
                    let exe = exe.unwrap();
                    assert!(exe.starts_with(&base));
                    let out = crate::ff::hide(std::process::Command::new(exe).arg("-version"))
                        .output()
                        .unwrap();
                    assert!(out.status.success());
                }
            }
        }
        assert!(crate::extra::ytdlp_path().starts_with(&base));
        assert!(crate::upscale::exe().unwrap().starts_with(&base));
        assert!(speech_tool("whisper-cli.exe").unwrap().starts_with(&base));
        store::set_neural(true, true);
        assert!(crate::review::EmbeddingSession::installed());
        let result = crate::edit::clip_review::semantic_subtitles(
            "Кошка спит на диване",
            &[
                "На улице идёт дождь".into(),
                "Кошка спит на диване".into(),
                "Экскурсия по заводу".into(),
            ],
        )
        .unwrap();
        assert_eq!(result.first(), Some(&1));
    }
}
