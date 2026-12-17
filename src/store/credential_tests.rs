use super::*;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

const FAKE: &str = "SYNTHETIC_TWITCH_FIXTURE_NEVER_VALID";

// A test-only index; clear bytes remain in test process memory and the
// fixture document receives a unique opaque byte just like a sealed record.
type Records = BTreeMap<u8, (PathBuf, Vec<u8>)>;
#[derive(Default)]
struct FixtureProtector {
    records: RefCell<Records>,
    locked: Cell<bool>,
    protect_denied: Cell<bool>,
}
impl credential::Protector for FixtureProtector {
    fn protect(&self, profile: &Path, clear: &[u8]) -> io::Result<Vec<u8>> {
        if self.locked.get() || self.protect_denied.get() { return Err(credential::unavailable()); }
        let mut records = self.records.borrow_mut();
        let id = (records.len() + 1) as u8;
        records.insert(id, (credential::profile_binding_path(profile)?, clear.to_vec()));
        Ok(vec![id])
    }
    fn unprotect(&self, profile: &Path, sealed: &[u8]) -> io::Result<Vec<u8>> {
        if self.locked.get() { return Err(credential::unavailable()); }
        let [id] = sealed else { return Err(credential::unavailable()); };
        let target = credential::profile_binding_path(profile)?;
        self.records.borrow().get(id).filter(|(root, _)| *root == target)
            .map(|(_, bytes)| bytes.clone()).ok_or_else(credential::unavailable)
    }
}

struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("fc-credential-fixture-{:016x}", rand::random::<u64>()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn join(&self, name: &str) -> PathBuf { self.0.join(name) }
}
impl Drop for Folder {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); }
}

fn login() -> credential::Login {
    credential::Login { token: FAKE.into(), login: "fake-login".into(), client: "fake-client".into() }
}
fn legacy_doc() -> Value {
    serde_json::json!({"token":FAKE, "token_login":"fake-login", "token_client":"fake-client",
        "theme":"light", "streamer_sort":"legacy", "unknown":{"keep":true}})
}
fn document(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}
fn read(path: &Path, p: &impl credential::Protector) -> Config {
    Config::from_disk(document(path), path, p)
}
fn is_sealed(path: &Path) {
    let source = std::fs::read_to_string(path).unwrap();
    assert!(!source.contains(FAKE) && !source.contains("fake-login") && !source.contains("fake-client"));
    let data = document(path);
    for legacy in ["token", "token_login", "token_client"] { assert!(data.get(legacy).is_none()); }
    assert_eq!(data["twitch_credential"]["format"], "windows-dpapi-user-v1");
}

#[test]
fn legacy_config_round_trips_as_one_sealed_atomic_document_and_disconnects() {
    let root = Folder::new();
    let path = root.join("config.json");
    write_json(&path, &legacy_doc()).unwrap(); // synthetic input only
    let protector = FixtureProtector::default();
    let mut cfg = read(&path, &protector);
    assert_eq!(cfg.token, FAKE);
    assert_eq!(cfg.token_login, "fake-login");
    assert_eq!(cfg.token_client, "fake-client");
    assert_eq!(cfg.theme, "light");
    assert_eq!(cfg.incompatible["streamer_sort"], "legacy");
    assert_eq!(cfg.rest["unknown"]["keep"], true);
    is_sealed(&path);
    let sealed = document(&path)["twitch_credential"].clone();
    cfg.last_seen = 123;
    cfg.save_config(&path).unwrap();
    is_sealed(&path);
    assert_eq!(document(&path)["twitch_credential"], sealed);
    assert_eq!(read(&path, &protector).token, FAKE);
    cfg.set_twitch_at(&path, None, &protector).unwrap();
    let restored = read(&path, &protector);
    assert!(restored.token.is_empty() && restored.token_login.is_empty() && restored.token_client.is_empty());
    assert_eq!(restored.last_seen, 123);
    assert!(document(&path).get("twitch_credential").is_none());
    assert_eq!(std::fs::read_dir(&root.0).unwrap().count(), 1);
}

#[test]
fn new_credential_is_never_serialized_directly_and_no_plaintext_fallback_is_possible() {
    let root = Folder::new();
    let path = root.join("config.json");
    let mut cfg = Config {
        token: FAKE.into(), token_login: "fake-login".into(), token_client: "fake-client".into(),
        ..Default::default()
    };
    for key in ["token", "token_login", "token_client", "twitch_credential"] {
        cfg.rest.insert(key.into(), FAKE.into());
        cfg.incompatible.insert(key.into(), FAKE.into());
    }
    let raw = serde_json::to_string(&cfg).unwrap();
    assert!(!raw.contains(FAKE) && !raw.contains("fake-login") && !raw.contains("fake-client"));
    assert!(cfg.save_config(&path).is_err());
    assert!(!path.exists());
    let protector = FixtureProtector::default();
    cfg.set_twitch_at(&path, Some(login()), &protector).unwrap();
    is_sealed(&path);
    assert_eq!(read(&path, &protector).token, FAKE);
}

#[test]
fn locked_store_keeps_legacy_bytes_unmodified_and_retry_migrates() {
    let root = Folder::new();
    let path = root.join("config.json");
    write_json(&path, &legacy_doc()).unwrap(); // synthetic input only
    let source = std::fs::read(&path).unwrap();
    let protector = FixtureProtector::default();
    protector.locked.set(true);
    let mut cfg = read(&path, &protector);
    assert!(cfg.token.is_empty());
    assert!(cfg.twitch_storage_notice().is_some());
    assert!(cfg.set_twitch_at(&path, Some(login()), &protector).is_err());
    assert!(cfg.set_twitch_at(&path, None, &protector).is_err());
    assert!(cfg.save_config(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), source);
    protector.locked.set(false);
    assert_eq!(read(&path, &protector).token, FAKE);
    is_sealed(&path);
}

#[test]
fn protected_state_is_kept_across_locked_preferences_and_failed_connect_disconnect() {
    let root = Folder::new();
    let path = root.join("config.json");
    let protector = FixtureProtector::default();
    let mut cfg = Config::default();
    cfg.set_twitch_at(&path, Some(login()), &protector).unwrap();
    let sealed = document(&path)["twitch_credential"].clone();
    protector.locked.set(true);
    let mut cfg = read(&path, &protector);
    assert!(cfg.token.is_empty());
    assert!(cfg.twitch_storage_notice().is_some());
    cfg.theme = "light".into();
    cfg.save_config(&path).unwrap(); // Ordinary preferences can be saved without decrypting.
    assert_eq!(document(&path)["twitch_credential"], sealed);
    assert!(cfg.set_twitch_at(&path, Some(login()), &protector).is_err());
    assert_eq!(document(&path)["twitch_credential"], sealed);

    protector.locked.set(false);
    let mut cfg = read(&path, &protector);
    let unavailable_target = root.join("blocked.json");
    std::fs::create_dir(&unavailable_target).unwrap();
    assert!(cfg.set_twitch_at(&unavailable_target, None, &protector).is_err());
    assert!(cfg.set_twitch_at(&unavailable_target, Some(credential::Login {
        token: "SYNTHETIC_REPLACEMENT_NEVER_VALID".into(), ..login()
    }), &protector).is_err());
    assert_eq!(cfg.token, FAKE);
    assert_eq!(cfg.theme, "light");
    assert_eq!(document(&path)["twitch_credential"], sealed);
    is_sealed(&path);
}

#[test]
fn unknown_or_malformed_format_is_preserved_instead_of_discarded_or_copied_clear() {
    let root = Folder::new();
    let path = root.join("config.json");
    let protector = FixtureProtector::default();
    for invalid in [
        serde_json::json!({"twitch_credential":{"format":"future-v2", "data":"ade2"}, "theme":"light"}),
        serde_json::json!({"twitch_credential":{"format":"windows-dpapi-user-v1", "data":"invalid"}, "theme":"light"}),
        serde_json::json!({"token":{"old_scheme":"synthetic"}, "theme":"light"}),
    ] {
        write_json(&path, &invalid).unwrap(); // synthetic input only
        let cfg = read(&path, &protector);
        assert!(cfg.token.is_empty());
        assert_eq!(cfg.theme, "light");
        assert!(cfg.twitch_storage_notice().is_some());
        assert!(cfg.save_config(&path).is_err());
        assert_eq!(document(&path), invalid);
    }
}

#[test]
fn failed_legacy_copy_leaves_source_and_retry_seals_both_profiles_without_snapshot() {
    let root = Folder::new();
    let old = root.join("TwitchClipper");
    let dest = root.join("FastClipper");
    let old_cfg = old.join("config.json");
    std::fs::create_dir_all(old.join("drafts")).unwrap();
    std::fs::write(old.join("drafts/example.json"), "synthetic draft").unwrap();
    write_json(&old_cfg, &legacy_doc()).unwrap(); // synthetic input only
    std::fs::write(old.join("config.json.bak"), FAKE).unwrap();
    std::fs::write(old.join(".fc-config.tmp"), FAKE).unwrap();
    let raw = std::fs::read(&old_cfg).unwrap();
    let protector = FixtureProtector::default();
    protector.protect_denied.set(true);
    assert!(prepare_profile_with(&old, &dest, &protector).is_err());
    assert!(!dest.exists() && !old.join(MIGRATED_MARK).exists());
    assert_eq!(std::fs::read_dir(&root.0).unwrap().count(), 1);
    assert_eq!(std::fs::read(&old_cfg).unwrap(), raw);
    protector.protect_denied.set(false);
    prepare_profile_with(&old, &dest, &protector).unwrap();
    let dest_cfg = dest.join("config.json");
    is_sealed(&old_cfg);
    is_sealed(&dest_cfg);
    assert_eq!(read(&old_cfg, &protector).token, FAKE);
    assert_eq!(read(&dest_cfg, &protector).token, FAKE);
    assert_ne!(document(&old_cfg)["twitch_credential"], document(&dest_cfg)["twitch_credential"]);
    assert!(!dest.join("config.json.bak").exists());
    assert!(!dest.join(".fc-config.tmp").exists());
    assert!(old.join("config.json.bak").exists()); // don't silently destroy existing backups
    assert_eq!(std::fs::read(dest.join("drafts/example.json")).unwrap(), b"synthetic draft");
}

#[test]
fn copied_sealed_config_cannot_reuse_credentials_in_another_local_profile() {
    let root = Folder::new();
    let a = root.join("a");
    let b = root.join("b");
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    let from = a.join("config.json");
    let to = b.join("config.json");
    let p = FixtureProtector::default();
    Config::default().set_twitch_at(&from, Some(login()), &p).unwrap();
    std::fs::copy(&from, &to).unwrap();
    assert_eq!(read(&from, &p).token, FAKE);
    assert!(read(&to, &p).token.is_empty());
    assert!(read(&to, &p).twitch_storage_notice().is_some());
    is_sealed(&to);
}

#[test]
#[cfg(not(windows))]
fn native_platform_without_dpapi_disables_connection_and_keeps_source() {
    let root = Folder::new();
    let cfg = Config::default();
    assert!(!cfg.twitch_connect_available());
    let path = root.join("config.json");
    assert!(Config::default().set_twitch_at(&path, Some(login()), &credential::System).is_err());
    assert!(!path.exists());
    write_json(&path, &legacy_doc()).unwrap(); // synthetic input only
    let bytes = std::fs::read(&path).unwrap();
    let cfg = read(&path, &credential::System);
    assert!(!cfg.twitch_connect_available() && cfg.token.is_empty());
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

#[test]
#[cfg(windows)]
fn native_windows_dpapi_round_trips_randomized_and_profile_bound() {
    let root = Folder::new();
    let a = root.join("a");
    let b = root.join("b");
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    let from = a.join("config.json");
    let to = b.join("config.json");
    let p = credential::System;
    let mut cfg = Config::default();
    cfg.set_twitch_at(&from, Some(login()), &p).unwrap();
    is_sealed(&from);
    let first = document(&from)["twitch_credential"].clone();
    cfg.set_twitch_at(&from, Some(login()), &p).unwrap();
    assert_ne!(document(&from)["twitch_credential"], first);
    assert_eq!(read(&from, &p).token, FAKE);
    std::fs::copy(&from, &to).unwrap();
    assert!(read(&to, &p).token.is_empty());
}

#[test]
#[cfg(unix)]
fn legacy_config_links_are_not_copied_or_followed() {
    let root = Folder::new();
    let old = root.join("TwitchClipper");
    let dest = root.join("FastClipper");
    let borrowed = root.join("unrelated-fixture.json");
    std::fs::create_dir(&old).unwrap();
    // Generated fixture; no real user config or data.
    std::fs::write(&borrowed, b"opaque unrelated bytes").unwrap();
    std::os::unix::fs::symlink(&borrowed, old.join("config.json")).unwrap();
    assert!(prepare_profile_with(&old, &dest, &FixtureProtector::default()).is_err());
    assert!(!dest.exists() && !old.join(MIGRATED_MARK).exists());
    assert_eq!(std::fs::read(&borrowed).unwrap(), b"opaque unrelated bytes");
}

#[test]
#[cfg(windows)]
fn native_windows_dpapi_unseals_after_legacy_stage_rename() {
    let root = Folder::new();
    let old = root.join("TwitchClipper");
    let new = root.join("FastClipper");
    std::fs::create_dir(&old).unwrap();
    write_json(&old.join("config.json"), &legacy_doc()).unwrap(); // synthetic input only
    prepare_profile_with(&old, &new, &credential::System).unwrap();
    is_sealed(&new.join("config.json"));
    assert_eq!(read(&new.join("config.json"), &credential::System).token, FAKE);
    assert_eq!(read(&old.join("config.json"), &credential::System).token, FAKE);
}
