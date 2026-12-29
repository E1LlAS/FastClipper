//! Same-version patches are opt-in at build time. An unsigned build still
//! uses the existing version upgrade path, never a same-version replacement.
use super::{
    Release, VERSION, asset_url,
    manifest::{self, Envelope},
};
use crate::{
    store,
    twitch::{self, R},
};
use std::io::Read;
use std::path::Path;

const PUBLIC: &str = match option_env!("FASTCLIPPER_UPDATE_PUBLIC_KEY") {
    Some(s) => s,
    None => "",
};
const BUILD: &str = match option_env!("FASTCLIPPER_BUILD_NUMBER") {
    Some(s) => s,
    None => "",
};
#[used]
static ID: [u8; manifest::stamp("", "", "").len()] = manifest::stamp(VERSION, BUILD, PUBLIC);
const INVALID: &str = "Не удалось подтвердить новую сборку. Текущая версия сохранена.";
const ROLLBACK: &str =
    "Эта сборка устарела или её содержимое изменилось. Текущая версия сохранена.";

#[derive(Clone, Copy)]
struct Trust<'a> {
    version: &'a str,
    build: u64,
    key: [u8; 32],
}
fn compiled() -> Option<Trust<'static>> {
    // Keep a single readable copy of the exact build stamp in the PE.
    std::hint::black_box(&ID);
    if !cfg!(all(target_os = "windows", target_arch = "x86_64"))
        || !manifest::canonical_version(VERSION)
    {
        return None;
    }
    Some(Trust {
        version: VERSION,
        build: manifest::number(BUILD)?,
        key: manifest::public(PUBLIC)?,
    })
}
pub(super) fn build() -> Option<u64> {
    compiled().map(|t| t.build)
}
pub(super) fn confirm_running(path: &Path) -> R<()> {
    let trust = compiled().ok_or(INVALID)?;
    if !manifest::matches_image(path, trust.version, trust.build, &trust.key) {
        return Err(INVALID.into());
    }
    Ok(())
}

fn unique<'a>(feed: &'a serde_json::Value, name: &str) -> Option<&'a serde_json::Value> {
    let mut matched = feed["assets"]
        .as_array()?
        .iter()
        .filter(|v| v["name"].as_str() == Some(name));
    let one = matched.next()?;
    matched.next().is_none().then_some(one)
}
fn read_url(url: &str, size: u64) -> Option<Vec<u8>> {
    let mut response = twitch::agent().get(url).call().ok()?;
    if response.status().as_u16() != 200 {
        return None;
    }
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(size + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}
fn from_feed(
    d: &serde_json::Value,
    trust: Trust<'_>,
    download: impl FnOnce(&str, u64) -> Option<Vec<u8>>,
) -> Option<Release> {
    let tag = format!("v{}", trust.version);
    if d["tag_name"].as_str() != Some(&tag)
        || d["prerelease"].as_bool().unwrap_or(false)
        || d["draft"].as_bool().unwrap_or(false)
    {
        return None;
    }
    let asset = unique(d, manifest::FILE)?;
    let proof = unique(d, manifest::NAME)?;
    let n = proof["size"].as_u64()?;
    let url = asset_url(&tag);
    let canonical = format!(
        "https://github.com/{}/releases/download/{tag}/{}",
        manifest::REPOSITORY,
        manifest::NAME
    );
    if !(1..=manifest::LIMIT).contains(&n)
        || proof["browser_download_url"].as_str() != Some(&canonical)
        || asset["browser_download_url"].as_str() != Some(&url)
    {
        return None;
    }
    let bytes = download(&canonical, n)?;
    if bytes.len() as u64 != n {
        return None;
    }
    let envelope = Envelope::read(&bytes, &trust.key)?;
    let release = Release {
        version: trust.version.into(),
        url,
        size: asset["size"].as_u64()?,
        sha256: asset["digest"]
            .as_str()?
            .strip_prefix("sha256:")?
            .to_ascii_lowercase(),
        proof: Some(envelope),
    };
    validate(&release, trust).ok()?;
    Some(release)
}
fn validate<'a>(release: &'a Release, trust: Trust<'_>) -> R<&'a Envelope> {
    let proof = release.proof.as_ref().ok_or(INVALID)?;
    let p = &proof.release;
    if !proof.authentic(&trust.key)
        || p.version != trust.version
        || p.version != release.version
        || p.sha256 != release.sha256
        || p.size != release.size
        || release.url != asset_url(&format!("v{}", p.version))
    {
        return Err(INVALID.into());
    }
    if p.build <= trust.build {
        return Err(ROLLBACK.into());
    }
    Ok(proof)
}
fn guard(release: &Release, trust: Trust<'_>, path: &Path, record: bool) -> R<()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let signed = validate(release, trust)?;
    let prior = match path.symlink_metadata() {
        Ok(meta) if meta.is_file() && meta.len() <= manifest::LIMIT => {
            let file = std::fs::File::open(path).map_err(|_| INVALID)?;
            let mut raw = Vec::new();
            file.take(manifest::LIMIT + 1)
                .read_to_end(&mut raw)
                .map_err(|_| INVALID)?;
            Some(Envelope::read(&raw, &trust.key).ok_or(INVALID)?)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        _ => return Err(INVALID.into()),
    };
    if let Some(seen) = prior {
        if seen.release.version != trust.version || seen.release.build > signed.release.build {
            return Err(ROLLBACK.into());
        }
        if seen.release.build == signed.release.build {
            return if seen.release == signed.release {
                Ok(())
            } else {
                Err(ROLLBACK.into())
            };
        }
    }
    if !record || store::NO_SAVE.load(std::sync::atomic::Ordering::Acquire) {
        return Err(INVALID.into());
    }
    store::write_json(path, signed)
        .map_err(|_| crate::t("Не удалось сохранить подтверждение сборки. Обновление отложено.").into())
}
fn history() -> std::path::PathBuf {
    store::app_dir().join(format!("update-highest-{VERSION}.json"))
}
pub(super) fn check(d: &serde_json::Value) -> R<Option<Release>> {
    check_with(d, read_url)
}
fn check_with(
    d: &serde_json::Value,
    download: impl FnOnce(&str, u64) -> Option<Vec<u8>>,
) -> R<Option<Release>> {
    let Some(t) = compiled() else { return Ok(None) };
    let Some(rel) = from_feed(d, t, download) else {
        return Ok(None);
    };
    guard(&rel, t, &history(), true)?;
    Ok(Some(rel))
}
pub(super) fn allow(rel: &Release, path: Option<&Path>) -> R<()> {
    if super::newer(&rel.version, VERSION) && rel.proof.is_none() {
        return Ok(());
    }
    let trust = compiled().ok_or(INVALID)?;
    guard(rel, trust, &history(), false)?;
    if let Some(exe) = path {
        let p = &rel.proof.as_ref().ok_or(INVALID)?.release;
        if !manifest::matches_image(exe, &p.version, p.build, &trust.key) {
            return Err(INVALID.into());
        }
    }
    Ok(())
}

#[cfg(all(test, target_os = "windows", target_arch = "x86_64"))]
#[path = "local_patch_test.rs"]
mod local_patch_test;

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use serde_json::json;

    fn ephemeral() -> Ed25519KeyPair {
        let bytes = Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).unwrap();
        Ed25519KeyPair::from_pkcs8(bytes.as_ref()).unwrap()
    }
    fn fixture(
        pair: &Ed25519KeyPair,
        version: &str,
        number: u64,
        digest: &str,
    ) -> (serde_json::Value, Vec<u8>) {
        let p = manifest::Payload {
            schema: manifest::SCHEMA.into(),
            version: version.into(),
            repository: manifest::REPOSITORY.into(),
            platform: manifest::PLATFORM.into(),
            build: number,
            size: 5_000_000,
            sha256: digest.repeat(64),
            asset: manifest::FILE.into(),
        };
        let sig = STANDARD.encode(pair.sign(&p.bytes().unwrap()).as_ref());
        let signed = Envelope {
            release: p.clone(),
            signature: sig,
        };
        let raw = serde_json::to_vec(&signed).unwrap();
        let data = json!({"tag_name":format!("v{version}"),"assets":[
            {"name":manifest::FILE,"browser_download_url":asset_url(&format!("v{version}")),
                "size":p.size,"digest":format!("sha256:{}",p.sha256)},
            {"name":manifest::NAME,"size":raw.len(),
                "browser_download_url":format!("https://github.com/{}/releases/download/v{version}/{}",manifest::REPOSITORY,manifest::NAME)}
        ]});
        (data, raw)
    }
    #[test]
    fn signed_update_same_version_needs_anchor_newer_counter_and_exact_assets() {
        let pair = ephemeral();
        let trust = Trust {
            version: "1.2.3",
            build: 21,
            key: pair.public_key().as_ref().try_into().unwrap(),
        };
        let (feed, bytes) = fixture(&pair, trust.version, 22, "a");
        let read = |data: &serde_json::Value, key: Trust<'_>| {
            from_feed(data, key, |_, _| Some(bytes.clone()))
        };
        let rel = read(&feed, trust).unwrap();
        assert_eq!(rel.label(), "1.2.3 · сборка 22");
        assert!(
            read(
                &feed,
                Trust {
                    key: [0; 32],
                    ..trust
                }
            )
            .is_none()
        );
        assert!(read(&feed, Trust { build: 22, ..trust }).is_none());
        assert!(read(&feed, Trust { build: 23, ..trust }).is_none());
        assert!(
            read(
                &feed,
                Trust {
                    version: "1.2.4",
                    ..trust
                }
            )
            .is_none()
        );
        assert!(
            read(
                &feed,
                Trust {
                    version: "1.2.2",
                    ..trust
                }
            )
            .is_none()
        );
        let mut bad = bytes.clone();
        let i = bad.len() - 5;
        bad[i] = if bad[i] == b'Z' { b'A' } else { b'Z' };
        assert!(from_feed(&feed, trust, |_, _| Some(bad)).is_none());
        let mut no = feed.clone();
        no["assets"].as_array_mut().unwrap().pop();
        assert!(from_feed(&no, trust, |_, _| panic!("missing manifest")).is_none());
        for (index, key, value) in [
            (0, "size", json!(6_000_000)),
            (0, "digest", json!(format!("sha256:{}", "b".repeat(64)))),
            (
                0,
                "browser_download_url",
                json!("https://example.invalid/FastClipper.exe"),
            ),
            (
                1,
                "browser_download_url",
                json!("https://example.invalid/FastClipper-update-v1.json"),
            ),
            (1, "size", json!(manifest::LIMIT + 1)),
            (1, "name", json!("Update.json")),
        ] {
            let mut changed = feed.clone();
            changed["assets"][index][key] = value;
            assert!(read(&changed, trust).is_none());
        }
        let mut repeated = feed.clone();
        repeated["assets"]
            .as_array_mut()
            .unwrap()
            .push(feed["assets"][1].clone());
        assert!(read(&repeated, trust).is_none());
        assert!(super::super::release_from_metadata(&feed, "1.2.3").is_none());
        assert!(
            super::super::release_from_metadata(&feed, "1.2.2")
                .unwrap()
                .proof
                .is_none()
        );
        let mut missing = rel.clone();
        missing.proof = None;
        assert!(validate(&missing, trust).is_err());
        assert!(
            allow(
                &Release {
                    version: VERSION.into(),
                    ..missing
                },
                None
            )
            .is_err()
        );
        assert!(
            allow(
                &Release {
                    version: format!("{VERSION}.1"),
                    proof: None,
                    ..rel
                },
                None
            )
            .is_ok()
        );
    }
    #[test]
    fn signed_update_high_water_rejects_replays_and_conflicting_rebuilds() {
        let pair = ephemeral();
        let trust = Trust {
            version: "1.2.3",
            build: 14,
            key: pair.public_key().as_ref().try_into().unwrap(),
        };
        let make = |n, d| {
            let (feed, raw) = fixture(&pair, trust.version, n, d);
            from_feed(&feed, trust, |_, _| Some(raw)).unwrap()
        };
        let newer = make(17, "a");
        let older = make(16, "b");
        let replaced = make(17, "c");
        let next = make(18, "d");
        let path = std::env::temp_dir().join(format!(
            "fc-highest-test-{:016x}.json",
            rand::random::<u64>()
        ));
        assert!(guard(&newer, trust, &path, false).is_err());
        guard(&newer, trust, &path, true).unwrap();
        guard(&newer, trust, &path, false).unwrap();
        assert!(guard(&older, trust, &path, true).is_err());
        assert!(guard(&replaced, trust, &path, true).is_err());
        guard(&next, trust, &path, true).unwrap();
        assert!(guard(&newer, trust, &path, false).is_err());
        std::fs::write(&path, b"broken").unwrap();
        assert!(guard(&next, trust, &path, true).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
