use super::*;
use inventory::{Entry, Protected};
use roots::State;

fn sandbox() -> (crate::live::SessionDir, State) {
    let dir = crate::export_queue::testkit::temporary();
    let profile = dir.0.join("profile");
    fs::create_dir(&profile).unwrap();
    let state = State::load(profile, None);
    state.ready(false).unwrap();
    (dir, state)
}

fn owned(state: &State, name: &str, bytes: &[u8]) -> Entry {
    let path = state.root(false).join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, bytes).unwrap();
    let stamp = checked::read(&path).unwrap().1;
    let sum = format!("{:x}", Sha256::digest(bytes));
    let receipt = inventory::write_receipt(state, &path, stamp, sum).unwrap();
    Entry { path, stamp, receipt }
}

fn transfer_to(state: &mut State, base: &Path, model: bool, protected: &Protected) -> R<String> {
    transfer::relocate(
        state,
        base,
        model,
        protected,
        &AtomicBool::new(false),
        |_, _, _| {},
        |_| {},
    )
}

#[test]
fn age_and_quota_retain_recent_or_unowned() {
    let (_dir, state) = sandbox();
    let now = SystemTime::now();
    let mut files = vec![];
    for (i, days) in [0u64, 3, 9].into_iter().enumerate() {
        let mut file = owned(&state, &format!("{i}.bin"), b"synthetic");
        file.stamp.size = 1_100_000_000;
        file.stamp.modified = now - Duration::from_secs(days * 86400);
        files.push(file);
    }
    assert!(inventory::expired(files.clone(), &Limits::default(), now).is_empty());
    assert_eq!(
        inventory::expired(files.clone(), &Limits { age: 1, max_gb: 0 }, now).len(),
        1
    );
    assert_eq!(inventory::expired(files, &Limits { age: 0, max_gb: 1 }, now).len(), 2);
}

#[test]
fn unclaimed_path_is_protected() {
    let (_dir, state) = sandbox();
    let mut entry = owned(&state, "thumbs/test.jpg", b"cache");
    let unknown = state.root(false).join("thumbs/user.jpg");
    fs::write(&unknown, b"cache").unwrap();
    entry.path = unknown.clone();
    entry.stamp = checked::read(&unknown).unwrap().1;
    let stop = AtomicBool::new(false);
    assert!(
        inventory::preview(&state, &[entry.clone()], &Protected::default(), &stop)
            .unwrap()
            .is_empty()
    );
    inventory::purge(&state, &[entry], &Protected::default(), &stop).unwrap();
    assert_eq!(fs::read(&unknown).unwrap(), b"cache");
}

#[test]
fn cleanup_rechecks_protected_paths_and_file_identity_after_preview() {
    let (_dir, state) = sandbox();
    let stop = AtomicBool::new(false);
    let entries = vec![
        owned(&state, "thumbs/first.jpg", b"same"),
        owned(&state, "second.bin", b"same"),
        owned(&state, "third.bin", b"same"),
        owned(&state, "fourth.bin", b"same"),
    ];
    let guard = |i: usize| Protected::from_paths(vec![entries[i].path.display().to_string()], &stop).unwrap();
    let plan = inventory::preview(&state, &entries, &guard(0), &stop).unwrap();
    assert_eq!(plan.len(), 3);
    let third = &entries[2].path;
    fs::rename(third, state.profile.join("backup")).unwrap();
    fs::write(third, b"same").unwrap();
    inventory::purge(&state, &plan, &guard(1), &stop).unwrap();
    for file in &entries[..3] {
        assert_eq!(fs::read(&file.path).unwrap(), b"same");
    }
    assert!(checked::absent(&entries[3].path));
}

#[test]
fn disconnected_root_survives_change_of_other_folder_and_rejects_replaced_disk() {
    for model in [true, false] {
        let (dir, mut state) = sandbox();
        let base = dir.0.join("volume");
        fs::create_dir(&base).unwrap();
        transfer_to(&mut state, &base, model, &Protected::default()).unwrap();
        let original = state.root(model);
        let offline = dir.0.join("offline");
        fs::rename(&original, &offline).unwrap();
        let mut reboot = State::load(state.profile.clone(), None);
        assert!(reboot.offline(model));
        assert_ne!(reboot.root(model), original);
        assert!(reboot.ready(model).is_err());
        transfer_to(&mut reboot, &base, !model, &Protected::default()).unwrap();
        assert_eq!(reboot.selected.path(model), Some(original.as_path()));
        assert!(reboot.offline(model));
        fs::create_dir(&original).unwrap();
        fs::copy(offline.join(".fc-data"), original.join(".fc-data")).unwrap();
        fs::write(original.join("personal"), b"untouched").unwrap();
        let impostor = State::load(state.profile.clone(), None);
        assert!(impostor.offline(model));
        assert!(impostor.ready(model).is_err());
        assert_eq!(fs::read(original.join("personal")).unwrap(), b"untouched");
        fs::rename(&original, dir.0.join("unrelated")).unwrap();
        fs::rename(&offline, &original).unwrap();
        let reconnected = State::load(state.profile.clone(), Some(&reboot));
        assert_eq!(reconnected.root(model), original);
        assert!(reconnected.ready(model).is_ok());
        assert!(reconnected.ready(!model).is_ok());
    }
}

#[test]
fn transfer_keeps_protected_and_unclaimed_files_but_retires_confirmed_cache() {
    let (dir, mut state) = sandbox();
    let base = dir.0.join("volume");
    fs::create_dir(&base).unwrap();
    let first = owned(&state, "thumbs/first.jpg", b"preview");
    let second = owned(&state, "analysis.bin", b"derived");
    let unknown = state.root(false).join("family.mp4");
    fs::write(&unknown, b"unknown").unwrap();
    fs::create_dir_all(state.transcripts().join("sub")).unwrap();
    let transcript = state.transcripts().join("sub/example.txt");
    fs::write(&transcript, b"subtitles").unwrap();
    let protected =
        Protected::from_paths(vec![first.path.display().to_string()], &AtomicBool::new(false)).unwrap();
    transfer_to(&mut state, &base, false, &protected).unwrap();
    assert_eq!(fs::read(first.path).unwrap(), b"preview");
    assert!(checked::absent(&second.path));
    assert_eq!(fs::read(unknown).unwrap(), b"unknown");
    assert_eq!(fs::read(&transcript).unwrap(), b"subtitles");
    assert_eq!(
        fs::read(state.transcripts().join("sub/example.txt")).unwrap(),
        b"subtitles"
    );
    assert_eq!(fs::read(state.root(false).join("analysis.bin")).unwrap(), b"derived");
    assert_eq!(
        fs::read(state.root(false).join("thumbs/first.jpg")).unwrap(),
        b"preview"
    );
}

#[test]
fn interrupted_large_copy_removes_only_its_own_staging_files() {
    let (dir, mut state) = sandbox();
    let base = dir.0.join("volume");
    fs::create_dir(&base).unwrap();
    fs::write(base.join("foreign"), b"personal").unwrap();
    let original = state.root(false);
    fs::create_dir(&original).unwrap();
    fs::write(original.join("a"), b"completed copy").unwrap();
    let contents = vec![81u8; 800_000];
    fs::write(original.join("b"), &contents).unwrap();
    let stop = AtomicBool::new(false);
    let result = transfer::relocate(
        &mut state,
        &base,
        false,
        &Protected::default(),
        &stop,
        |_, n, _| {
            if n > 256 * 1024 {
                stop.store(true, Relaxed);
            }
        },
        |_| panic!("published interrupted copy"),
    );
    assert!(result.is_err() && stop.load(Relaxed));
    assert_eq!(state.root(false), original);
    assert_eq!(fs::read(original.join("b")).unwrap(), contents);
    assert_eq!(fs::read(base.join("foreign")).unwrap(), b"personal");
    assert_eq!(fs::read_dir(&base).unwrap().count(), 1);
}

#[test]
fn new_source_file_during_verification_aborts_transfer() {
    let (dir, mut state) = sandbox();
    let base = dir.0.join("volume");
    fs::create_dir(&base).unwrap();
    let first = owned(&state, "existing.bin", b"ok");
    let late = state.root(false).join("late.bin");
    let result = transfer::relocate(
        &mut state,
        &base,
        false,
        &Protected::default(),
        &AtomicBool::new(false),
        |phase, _, _| {
            if phase == "Проверка копии" {
                fs::write(&late, b"new index").unwrap();
            }
        },
        |_| panic!("partial transfer"),
    );
    assert!(result.is_err());
    assert_eq!(fs::read(first.path).unwrap(), b"ok");
    assert_eq!(fs::read(late).unwrap(), b"new index");
    assert_eq!(fs::read_dir(&base).unwrap().count(), 0);
}

#[test]
fn nested_destination_unreadable_manifest_and_hardlinks_are_rejected() {
    let (dir, mut state) = sandbox();
    let target = state.transcripts().join("inside");
    fs::create_dir_all(&target).unwrap();
    assert!(transfer_to(&mut state, &target, false, &Protected::default()).is_err());
    let source = owned(&state, "source", b"test");
    let alias = state.root(false).join("alias");
    fs::hard_link(&source.path, &alias).unwrap();
    assert!(checked::scan(&state.root(false), true, &AtomicBool::new(false)).is_err());
    assert!(transfer_to(&mut state, &dir.0, false, &Protected::default()).is_err());
    assert_eq!(fs::read(alias).unwrap(), b"test");
    let config = state.profile.join("resource-folders.json");
    fs::write(&config, b"{").unwrap();
    let mut broken = State::load(state.profile.clone(), None);
    assert!(broken.error.is_some());
    assert!(transfer_to(&mut broken, &dir.0, true, &Protected::default()).is_err());
    assert_eq!(fs::read(config).unwrap(), b"{");
}

#[cfg(windows)]
#[test]
fn locked_subtree_aborts_strict_copy_without_switching_roots() {
    use std::os::windows::fs::OpenOptionsExt;
    let (dir, mut state) = sandbox();
    let base = dir.0.join("volume");
    fs::create_dir(&base).unwrap();
    let old = state.root(false);
    let entry = owned(&state, "nested/locked", b"busy");
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&entry.path)
        .unwrap();
    assert!(checked::scan(&old, false, &AtomicBool::new(false)).unwrap().skipped > 0);
    assert!(transfer_to(&mut state, &base, false, &Protected::default()).is_err());
    assert_eq!(state.root(false), old);
    assert_eq!(fs::read_dir(&base).unwrap().count(), 0);
    drop(lock);
    assert_eq!(fs::read(&entry.path).unwrap(), b"busy");
}

#[test]
fn model_size_name_and_replacement_are_insufficient_for_removal() {
    let (dir, _state) = sandbox();
    let file = dir.0.join("modnet.onnx");
    let stop = AtomicBool::new(false);
    let digest = format!("{:x}", Sha256::digest(b"verified"));
    fs::write(&file, b"personaL").unwrap();
    assert!(panel::verified(&file, 8, &digest, &stop).is_err());
    assert_eq!(fs::read(&file).unwrap(), b"personaL");
    fs::write(&file, b"verified").unwrap();
    let approved = panel::verified(&file, 8, &digest, &stop).unwrap();
    fs::rename(&file, dir.0.join("old.onnx")).unwrap();
    fs::write(&file, b"verified").unwrap();
    assert!(checked::remove(&file, approved, &digest, &stop).is_err());
    assert_eq!(fs::read(&file).unwrap(), b"verified");
}

#[test]
fn no_automatic_cleanup_by_default() {
    let panel = Panel::new(Limits::default());
    assert!(!panel.needs_paths());
}

#[test]
fn persistent_speech_index_keeps_its_transcript_and_refuses_an_unreadable_catalog() {
    let (_dir, state) = sandbox();
    let stop = AtomicBool::new(false);
    let mut protected = Protected::default();
    let root = state.profile.join("speech-index/v1");
    fs::create_dir_all(&root).unwrap();
    let version = "f".repeat(64);
    let file = state.transcripts().join(format!("{version}.json"));
    fs::create_dir_all(state.transcripts()).unwrap();
    fs::write(&file, b"transcript").unwrap();
    let index = root.join("speech.json");
    store::write_json(&index, &serde_json::json!({"version":version,"enabled":false})).unwrap();
    protected.include_catalog(&state, &stop).unwrap();
    assert!(protected.contains(&file));
    fs::write(index, b"bad").unwrap();
    assert!(Protected::default().include_catalog(&state, &stop).is_err());
}

#[test]
fn unread_queue_never_starts_automatic_maintenance() {
    let mut panel = Panel::new(Limits { age: 1, max_gb: 1 });
    assert!(panel.needs_paths());
    panel.dispatch(Err("Журнал экспорта заблокирован.".into()));
    assert!(!panel.active() && !panel.exclusive());
    assert!(panel.status().contains("заблокирован"));
    assert!(
        !panel.needs_paths(),
        "waiting for a retry must not copy paths every frame"
    );
    panel.stop();
    assert!(!panel.needs_paths());
}

#[cfg(any(windows, unix))]
#[test]
fn a_replaced_parent_link_cannot_bypass_file_identity_or_authorize_a_move() {
    let (dir, mut state) = sandbox();
    let entry = owned(&state, "thumbs/linked.jpg", b"keep");
    let parent = entry.path.parent().unwrap();
    let moved = dir.0.join("detached");
    fs::rename(parent, &moved).unwrap();
    #[cfg(windows)]
    let link = std::os::windows::fs::symlink_dir(&moved, parent);
    #[cfg(unix)]
    let link = std::os::unix::fs::symlink(&moved, parent);
    if let Err(e) = link {
        // Windows without developer mode may disallow constructing the
        // fixture. Hard-link coverage above does not need this privilege.
        if e.kind() == io::ErrorKind::PermissionDenied || e.raw_os_error() == Some(1314) {
            return;
        }
        panic!("cannot create test link: {e}");
    }
    let stop = AtomicBool::new(false);
    assert!(!checked::plain(&entry.path));
    assert!(checked::remove(&entry.path, entry.stamp, &entry.receipt.proof.sum, &stop).is_err());
    assert!(transfer_to(&mut state, &dir.0, false, &Protected::default()).is_err());
    assert_eq!(fs::read(moved.join("linked.jpg")).unwrap(), b"keep");
}

#[test]
fn rollback_leaves_a_file_modified_after_staging_untouched() {
    let (dir, mut state) = sandbox();
    let base = dir.0.join("volume");
    fs::create_dir(&base).unwrap();
    let entry = owned(&state, "entry", b"test");
    let mut changed = None;
    let result = transfer::relocate(
        &mut state,
        &base,
        false,
        &Protected::default(),
        &AtomicBool::new(false),
        |phase, _, _| {
            if phase == "Проверка копии" {
                let path = fs::read_dir(&base)
                    .unwrap()
                    .next()
                    .unwrap()
                    .unwrap()
                    .path()
                    .join("entry");
                fs::write(&path, b"user").unwrap();
                changed = Some(path);
            }
        },
        |_| panic!("published modified tree"),
    );
    assert!(result.is_err());
    assert_eq!(fs::read(changed.unwrap()).unwrap(), b"user");
    assert_eq!(fs::read(entry.path).unwrap(), b"test");
}
