use super::*;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;

const FAKE: &str = "SYNTHETIC_TWITCH_FIXTURE_NEVER_VALID";
const REFRESH: &str = "SYNTHETIC_REFRESH_FIXTURE_NEVER_VALID";
const USER_ID: &str = "90735184942";

// A test-only index; clear bytes remain in test process memory and the
// fixture document receives a unique opaque byte just like a sealed record.
type Records = BTreeMap<u8, (PathBuf, Vec<u8>)>;
#[derive(Default)]
struct FixtureProtector {
    records: RefCell<Records>,
    locked: Cell<bool>,
    protect_denied: Cell<bool>,
    legacy_reader: Cell<bool>,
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
        let bytes = self.records.borrow().get(id).filter(|(root, _)| *root == target)
            .map(|(_, bytes)| bytes.clone()).ok_or_else(credential::unavailable)?;
        if self.legacy_reader.get() {
            #[derive(serde::Deserialize, serde::Serialize)]
            #[serde(deny_unknown_fields)]
            struct OldLogin { token: String, login: String, client: String }
            let old: OldLogin = serde_json::from_slice(&bytes).map_err(|_| credential::unavailable())?;
            return Ok(serde_json::to_vec(&old).unwrap());
        }
        Ok(bytes)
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
    credential::Login { token: FAKE.into(), login: "fake-login".into(), client: "fake-client".into(), ..Default::default() }
}
fn oauth_login() -> credential::Login {
    crate::twitch::TokenInfo {
        token: FAKE.into(),
        login: "fake-login".into(),
        client_id: "fake-client".into(),
        refresh_token: REFRESH.into(),
        user_id: USER_ID.into(),
        ..Default::default()
    }.into()
}
fn assert_oauth(cfg: &Config) {
    assert_eq!(cfg.token, FAKE);
    assert_eq!(cfg.token_login, "fake-login");
    assert_eq!(cfg.token_client, "fake-client");
    assert_eq!(cfg.token_refresh, REFRESH);
    assert_eq!(cfg.token_user_id, USER_ID);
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
    assert!(!source.contains(REFRESH) && !source.contains(USER_ID));
    let data = document(path);
    for key in ["token", "token_login", "token_client", "token_refresh", "token_user_id"] {
        assert!(data.get(key).is_none());
    }
    assert_eq!(data["twitch_credential"]["format"], "windows-dpapi-user-v1");
}

#[test]
fn twitch_oauth_pair_survives_reload_preferences_and_disconnects_together() {
    let root = Folder::new();
    let path = root.join("config.json");
    let p = FixtureProtector::default();
    let mut cfg = Config::default();
    cfg.set_twitch_at(&path, Some(oauth_login()), &p).unwrap();
    assert_oauth(&cfg);
    is_sealed(&path);
    let sealed = document(&path)["twitch_credential"].clone();
    let mut cfg = read(&path, &p);
    assert_oauth(&cfg);
    cfg.last_seen = 456;
    cfg.save_config(&path).unwrap();
    assert_eq!(document(&path)["twitch_credential"], sealed);
    assert_oauth(&read(&path, &p));

    cfg.set_twitch_at(&path, None, &p).unwrap();
    assert!(cfg.token.is_empty() && cfg.token_refresh.is_empty() && cfg.token_user_id.is_empty());
    let restored = read(&path, &p);
    assert!(restored.token.is_empty() && restored.token_refresh.is_empty() && restored.token_user_id.is_empty());
    assert_eq!(restored.last_seen, 456);
    assert!(document(&path).get("twitch_credential").is_none());
    assert_eq!(std::fs::read_dir(&root.0).unwrap().count(), 1);
}

#[test]
fn twitch_oauth_old_login_keeps_its_exact_shape_and_new_login_survives_a_locked_reader() {
    let old = serde_json::json!({"token":FAKE, "login":"fake-login", "client":"fake-client"});
    let legacy: credential::Login = serde_json::from_value(old.clone()).unwrap();
    assert!(legacy.refresh.is_empty() && legacy.user_id.is_empty());
    assert_eq!(serde_json::to_value(&legacy).unwrap(), old);

    let root = Folder::new();
    let path = root.join("config.json");
    let p = FixtureProtector::default();
    let mut cfg = Config::default();
    cfg.set_twitch_at(&path, Some(legacy), &p).unwrap();
    p.legacy_reader.set(true);
    let mut cfg = read(&path, &p);
    assert_eq!(cfg.token, FAKE);
    assert!(cfg.token_refresh.is_empty() && cfg.token_user_id.is_empty());

    // The old strict decoder cannot interpret additional protected fields.
    // Its locked-reader path must still preserve the original envelope.
    cfg.set_twitch_at(&path, Some(oauth_login()), &p).unwrap();
    let sealed = document(&path)["twitch_credential"].clone();
    let mut locked = read(&path, &p);
    assert!(locked.token.is_empty() && locked.token_refresh.is_empty() && locked.token_user_id.is_empty());
    assert!(locked.twitch_storage_notice().is_some());
    locked.theme = "light".into();
    locked.save_config(&path).unwrap();
    assert_eq!(document(&path)["twitch_credential"], sealed);
    p.legacy_reader.set(false);
    assert_oauth(&read(&path, &p));
}

#[test]
fn twitch_oauth_reserved_fields_cannot_escape_through_rest_or_incompatible_values() {
    let mut cfg = Config::default();
    for (key, value) in [("token_refresh", REFRESH), ("token_user_id", USER_ID)] {
        cfg.rest.insert(key.into(), value.into());
        cfg.incompatible.insert(key.into(), value.into());
    }
    cfg.rest.insert("unrelated_setting".into(), 17.into());
    for doc in [serde_json::to_value(&cfg).unwrap(), cfg.config_document().unwrap()] {
        assert!(doc.get("token_refresh").is_none() && doc.get("token_user_id").is_none());
        assert_eq!(doc["unrelated_setting"], 17);
    }
    cfg.token_refresh = REFRESH.into();
    cfg.token_user_id = USER_ID.into();
    assert!(cfg.config_document().is_err());
    let text = serde_json::to_string(&cfg).unwrap();
    assert!(!text.contains(REFRESH) && !text.contains(USER_ID));

    // Neither raw configuration nor legacy migration may attach an unverified
    // account ID or a second credential to the original access-only login.
    let root = Folder::new();
    let path = root.join("config.json");
    let mut raw = legacy_doc();
    raw["token_refresh"] = REFRESH.into();
    raw["token_user_id"] = USER_ID.into();
    let decoded = Config::decode(raw.clone(), &path);
    assert!(!decoded.rest.contains_key("token_refresh") && !decoded.rest.contains_key("token_user_id"));
    let migrated = Config::from_disk(raw, &path, &FixtureProtector::default());
    assert_eq!(migrated.token, FAKE);
    assert!(migrated.token_refresh.is_empty() && migrated.token_user_id.is_empty());
    is_sealed(&path);
}

#[test]
fn twitch_oauth_failed_rotation_keeps_the_previous_pair_in_memory_and_on_disk() {
    let root = Folder::new();
    let path = root.join("config.json");
    let p = FixtureProtector::default();
    let mut cfg = Config::default();
    cfg.set_twitch_at(&path, Some(oauth_login()), &p).unwrap();
    let previous = std::fs::read(&path).unwrap();
    let replacement = || credential::Login {
        token: "SYNTHETIC_REPLACEMENT_NEVER_VALID".into(),
        refresh: "SYNTHETIC_NEXT_REFRESH_NEVER_VALID".into(),
        user_id: "819276".into(),
        ..login()
    };
    p.protect_denied.set(true);
    assert!(cfg.set_twitch_at(&path, Some(replacement()), &p).is_err());
    p.protect_denied.set(false);
    let blocked = root.join("not-a-file");
    std::fs::create_dir(&blocked).unwrap();
    assert!(cfg.set_twitch_at(&blocked, Some(replacement()), &p).is_err());
    assert!(cfg.set_twitch_at(&blocked, None, &p).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), previous);
    assert_oauth(&cfg);
    assert_oauth(&read(&path, &p));
    cfg.set_twitch_at(&path, Some(replacement()), &p).unwrap();
    let updated = read(&path, &p);
    assert_eq!(updated.token, replacement().token);
    assert_eq!(updated.token_refresh, replacement().refresh);
    assert_eq!(updated.token_user_id, replacement().user_id);
    is_sealed(&path);
}

#[test]
fn twitch_oauth_invalid_refresh_or_user_id_never_replaces_a_saved_login() {
    let root = Folder::new();
    let path = root.join("config.json");
    let p = FixtureProtector::default();
    let mut cfg = Config::default();
    cfg.set_twitch_at(&path, Some(login()), &p).unwrap();
    let original = std::fs::read(&path).unwrap();
    for invalid in [
        credential::Login { refresh: format!("{REFRESH}\n"), ..oauth_login() },
        credential::Login { refresh: "x".repeat(8193), ..oauth_login() },
        credential::Login { user_id: format!("{USER_ID}\r"), ..oauth_login() },
        credential::Login { user_id: "1".repeat(65), ..oauth_login() },
        credential::Login { user_id: "user-1".into(), ..oauth_login() },
        credential::Login { user_id: String::new(), ..oauth_login() },
    ] {
        let err = cfg.set_twitch_at(&path, Some(invalid), &p).unwrap_err();
        assert!(!err.to_string().contains(REFRESH) && !err.to_string().contains(USER_ID));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert_eq!(cfg.token, FAKE);
        assert!(cfg.token_refresh.is_empty() && cfg.token_user_id.is_empty());
    }
}

#[test]
fn twitch_oauth_clip_opt_in_is_reset_on_first_login_and_account_switch_but_kept_on_refresh() {
    let root = Folder::new();
    let path = root.join("config.json");
    let p = FixtureProtector::default();
    let mut cfg = Config { twitch_clips: true, ..Default::default() };
    cfg.set_twitch_at(&path, Some(oauth_login()), &p).unwrap();
    assert!(!cfg.twitch_clips && !read(&path, &p).twitch_clips);
    cfg.twitch_clips = true;
    cfg.save_config(&path).unwrap();

    let refreshed = || credential::Login {
        token: "SYNTHETIC_ROTATED_ACCESS".into(),
        refresh: "SYNTHETIC_ROTATED_REFRESH".into(),
        login: "renamed-fixture".into(),
        ..oauth_login()
    };
    cfg.set_twitch_at(&path, Some(refreshed()), &p).unwrap();
    assert!(cfg.twitch_clips && read(&path, &p).twitch_clips);
    let other = || credential::Login { user_id: "87654".into(), ..refreshed() };
    let previous = std::fs::read(&path).unwrap();
    p.protect_denied.set(true);
    assert!(cfg.set_twitch_at(&path, Some(other()), &p).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), previous);
    assert!(cfg.twitch_clips && cfg.token_user_id == USER_ID);
    p.protect_denied.set(false);
    cfg.set_twitch_at(&path, Some(other()), &p).unwrap();
    let restored = read(&path, &p);
    assert!(!cfg.twitch_clips && !restored.twitch_clips);
    assert_eq!(restored.token_user_id, "87654");
}

#[test]
fn twitch_oauth_disconnect_clears_clip_opt_in_only_after_success() {
    let root = Folder::new();
    let path = root.join("config.json");
    let p = FixtureProtector::default();
    let mut cfg = Config::default();
    cfg.set_twitch_at(&path, Some(oauth_login()), &p).unwrap();
    cfg.twitch_clips = true;
    cfg.save_config(&path).unwrap();
    let blocked = root.join("blocked");
    std::fs::create_dir(&blocked).unwrap();
    assert!(cfg.set_twitch_at(&blocked, None, &p).is_err());
    assert!(cfg.twitch_clips && read(&path, &p).twitch_clips);
    cfg.set_twitch_at(&path, None, &p).unwrap();
    assert!(!cfg.twitch_clips && !read(&path, &p).twitch_clips);
}

#[test]
fn twitch_oauth_legacy_opt_in_is_preserved_until_a_new_verified_login() {
    let root = Folder::new();
    let path = root.join("config.json");
    let p = FixtureProtector::default();
    let mut raw = legacy_doc();
    raw["twitch_clips"] = true.into();
    let mut cfg = Config::from_disk(raw, &path, &p);
    assert!(cfg.twitch_clips && read(&path, &p).twitch_clips);
    assert!(cfg.token_user_id.is_empty());
    cfg.set_twitch_at(&path, Some(oauth_login()), &p).unwrap();
    assert!(!cfg.twitch_clips && !read(&path, &p).twitch_clips);
}

#[test]
fn twitch_oauth_profile_copy_rebinds_the_pair_without_exposing_either_secret() {
    let root = Folder::new();
    let old = root.join("TwitchClipper");
    let dest = root.join("FastClipper");
    std::fs::create_dir(&old).unwrap();
    let from = old.join("config.json");
    let to = dest.join("config.json");
    let p = FixtureProtector::default();
    Config::default().set_twitch_at(&from, Some(oauth_login()), &p).unwrap();
    let original = std::fs::read(&from).unwrap();
    p.protect_denied.set(true);
    assert!(prepare_profile_with(&old, &dest, &p).is_err());
    assert!(!dest.exists());
    assert_eq!(std::fs::read(&from).unwrap(), original);
    p.protect_denied.set(false);
    prepare_profile_with(&old, &dest, &p).unwrap();
    is_sealed(&from);
    is_sealed(&to);
    assert_ne!(document(&from)["twitch_credential"], document(&to)["twitch_credential"]);
    assert_oauth(&read(&from, &p));
    assert_oauth(&read(&to, &p));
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
    cfg.set_twitch_at(&from, Some(oauth_login()), &p).unwrap();
    is_sealed(&from);
    assert_oauth(&read(&from, &p));
    std::fs::copy(&from, &to).unwrap();
    let copied = read(&to, &p);
    assert!(copied.token.is_empty() && copied.token_refresh.is_empty() && copied.token_user_id.is_empty());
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
