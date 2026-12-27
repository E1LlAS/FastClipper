//! Invoked only by tools/signed-update.ps1 -SelfTest. The harness is built
//! with the first build's public key and counter. No local source can be
//! selected in a distributed FastClipper executable.
use super::*;
use crate::update;
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn package(dir: &Path, trust: Trust<'_>, expected: u64) -> (PathBuf, Envelope, Vec<u8>) {
    let exe = dir.join(manifest::FILE);
    let raw = fs::read(dir.join(manifest::NAME)).unwrap();
    let proof = Envelope::read(&raw, &trust.key).unwrap();
    let p = &proof.release;
    assert_eq!(p.version, VERSION);
    assert_eq!(p.build, expected);
    assert!(manifest::matches_image(&exe, VERSION, expected, &trust.key));
    verify(&exe, p);
    (exe, proof, raw)
}

fn verify(exe: &Path, p: &manifest::Payload) {
    update::verify_asset(exe, p.size, &p.sha256, b"MZ", manifest::MAX_EXE).unwrap();
}

#[test]
#[ignore = "requires two disposable, signed Windows builds and an isolated profile"]
fn replace_two_local_builds() {
    let trust = compiled().expect("build with the disposable public key");
    assert_eq!(trust.build, 1);
    let root = PathBuf::from(std::env::var_os("FC_PATCH_TEST_ROOT").unwrap());
    assert!(root.is_absolute());
    let dir = root.join("exercise");
    let ui = dir.join("ui");
    assert_eq!(store::app_dir(), dir.join("profile"));
    assert_eq!(std::env::var_os("FC_TEST").as_deref(), Some(ui.as_os_str()));
    assert!(std::env::var_os("FC_TEST_START").is_some());
    // Neither destination nor profile may pre-exist. Never reuse an install.
    fs::create_dir(&dir).unwrap();
    fs::create_dir(store::app_dir()).unwrap();
    fs::create_dir(&ui).unwrap();
    let (old, first, _) = package(&root.join("first"), trust, 1);
    let (new, second, raw) = package(&root.join("second"), trust, 2);
    let target = dir.join(manifest::FILE);
    fs::copy(&old, &target).unwrap();
    confirm_running(&target).unwrap();
    let p = &second.release;
    let url = asset_url(&format!("v{VERSION}"));
    let proof_url = format!(
        "https://github.com/{}/releases/download/v{VERSION}/{}",
        manifest::REPOSITORY,
        manifest::NAME
    );
    let feed = json!({
        "tag_name":format!("v{VERSION}"), "draft":false, "prerelease":false,
        "assets":[
            {"name":manifest::FILE,"browser_download_url":url,
             "size":p.size,"digest":format!("sha256:{}",p.sha256)},
            {"name":manifest::NAME,"browser_download_url":proof_url,"size":raw.len()}
        ]
    });
    assert!(update::release_from_metadata(&feed, VERSION).is_none());
    let rel = check_with(&feed, |address, count| {
        assert_eq!(address, proof_url);
        assert_eq!(count, raw.len() as u64);
        Some(raw.clone())
    })
    .unwrap()
    .unwrap();
    assert_eq!(rel.label(), format!("{VERSION} · сборка 2"));
    assert!(from_feed(&feed, Trust { build: 2, ..trust }, |_, _| Some(raw)).is_none());
    let stage = |source: &Path| {
        update::prepare_update(&rel, target.clone(), |address, dest, limit| {
            assert_eq!(address, url);
            assert_eq!(limit, p.size);
            assert!(dest.starts_with(&dir));
            fs::copy(source, dest)
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
    };
    // Different bytes are rejected before publishing the pending file.
    assert!(stage(&old).is_err());
    verify(&target, &first.release);
    // A changed file after download must fail the final check before launch.
    stage(&new).unwrap();
    let pending = update::PREPARED
        .lock()
        .unwrap()
        .as_ref()
        .unwrap()
        .stage
        .clone();
    let staged_exe = pending.join("FastClipper.next.exe");
    fs::OpenOptions::new()
        .write(true)
        .open(&staged_exe)
        .unwrap()
        .set_len(p.size - 1)
        .unwrap();
    assert!(update::apply_prepared(|_, _, _| panic!("changed file launched")).is_err());
    verify(&target, &first.release);
    fs::remove_file(staged_exe).unwrap();
    fs::remove_dir(pending).unwrap();
    // Failure after the swap must bring the original bytes back.
    stage(&new).unwrap();
    let mut attempted = false;
    assert!(
        update::apply_prepared(|exe, stage, _| {
            attempted = true;
            verify(exe, p);
            verify(&stage.join("FastClipper.previous.exe"), &first.release);
            Err("simulated launch failure".into())
        })
        .is_err()
    );
    assert!(attempted);
    verify(&target, &first.release);
    // A retry of exactly the same signed release is allowed. Exercise the
    // real first-frame handshake and wait for the offscreen tour to finish.
    stage(&new).unwrap();
    let mut launched = None;
    update::apply_prepared(|exe, stage, nonce| {
        verify(&stage.join("FastClipper.previous.exe"), &first.release);
        launched = Some(update::health_check(exe, stage, nonce)?);
        Ok(())
    })
    .unwrap();
    let mut child = launched.unwrap();
    let start = Instant::now();
    let result = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if start.elapsed() > Duration::from_secs(90) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("offscreen startup test did not finish");
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(result.success() && ui.join("log.txt").is_file());
    verify(&target, p);
    assert!(manifest::matches_image(&target, VERSION, 2, &trust.key));
    assert!(history().is_file());
    println!("FastClipper {VERSION} · 1 -> 2: verified, rolled back, retried and started");
}
