use super::*;

#[test]
fn queue_blocks_unread_deletion_and_keeps_paused_and_failed_sources() {
    use crate::export_queue::{Queue, testkit};
    let dir = testkit::temporary();
    let root = dir.0.join("queue");
    let request = testkit::request(&dir.0, "queued");
    let source = std::path::PathBuf::from(&request.edit.path);
    std::fs::write(&source, b"synthetic owned media").unwrap();
    let mut clip = request.clip.clone();
    clip.claim_created_file(&source).unwrap();
    let clips = [clip];
    let requested = HashSet::from(["queued".to_string()]);
    // Both deletion backends receive a spy. No file removal is attempted.
    let (_, baseline) = remove_requested_media(&clips, &requested, &HashSet::new(), |_| Ok(true));
    assert_eq!(baseline.deleted, 1);
    assert_eq!(
        uninstall_clip_outputs_with("", &clips, &UninstallOriginals::from_clips(clips.iter()), |_| Ok(
            true
        ))
        .deleted,
        1
    );
    let attempt = |queue: &Queue| -> Result<(usize, usize), String> {
        let paths = queue.try_protected_paths()?;
        let keep = paths.iter().map(|p| store::path_key(Path::new(p))).collect();
        let (_, library) =
            remove_requested_media(&clips, &requested, &keep, |_| panic!("deleted queued media"));
        let mut originals = UninstallOriginals::from_clips(clips.iter());
        for path in &paths {
            originals.protect_file(Path::new(path));
        }
        let cleanup = uninstall_clip_outputs_with("", &clips, &originals, |_| {
            panic!("removed queued media during cleanup")
        });
        Ok((library.kept, cleanup.kept))
    };
    assert!(attempt(&Queue::default()).is_err());
    let (queue, thread) = testkit::held_queue(&root);
    let tickets = queue.submit(vec![request]).unwrap();
    testkit::settle(&queue);
    assert!(tickets[0].poll().unwrap().is_ok());
    drop(queue);
    thread.join().unwrap();
    let index = root.join("index.json");
    let mut state: serde_json::Value = store::read_json(&index).unwrap();
    for status in ["Failed", "Paused"] {
        state["jobs"][0]["status"] = status.into();
        store::write_json(&index, &state).unwrap();
        let (queue, thread) = testkit::held_queue(&root);
        queue.pause_all(true);
        testkit::settle(&queue);
        assert_eq!(attempt(&queue).unwrap(), (1, 1));
        drop(queue);
        thread.join().unwrap();
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&index)
            .unwrap();
        let (queue, thread) = testkit::held_queue(&root);
        queue.pause_all(true);
        testkit::settle(&queue);
        assert!(attempt(&queue).is_err());
        drop(queue);
        thread.join().unwrap();
        drop(lock);
        assert_eq!(std::fs::read(&source).unwrap(), b"synthetic owned media");
    }
    std::fs::write(&index, b"{").unwrap();
    let (queue, thread) = testkit::held_queue(&root);
    queue.pause_all(true);
    testkit::settle(&queue);
    assert!(attempt(&queue).is_err());
    assert_eq!(std::fs::read(&source).unwrap(), b"synthetic owned media");
    drop(queue);
    thread.join().unwrap();
}
use std::fs;

#[test]
fn uninstall_keeps_unlisted_files_in_owned_output() {
    let tmp = crate::live::SessionDir::new("uninstall-unlisted").unwrap();
    let root = tmp.0.join("FastClipper");
    fs::create_dir(&root).unwrap();
    store::mark_own(&root);
    let folder = root.join("Клипы");
    fs::create_dir(&folder).unwrap();
    let clip_path = folder.join("clip.mp4");
    let source = folder.join("original.mkv");
    fs::write(&clip_path, "clip").unwrap();
    fs::write(clip_path.with_extension("txt"), "description").unwrap();
    fs::write(&source, "original").unwrap();
    fs::write(source.with_extension("txt"), "notes").unwrap();
    let mut clip = Clip {
        files: vec![clip_path.to_string_lossy().into_owned()],
        ..Default::default()
    };
    clip.claim_created_file(&clip_path).unwrap();
    clip.claim_created_file(&clip_path.with_extension("txt")).unwrap();
    let clips = [clip];
    let originals = UninstallOriginals::from_clips(&clips);

    uninstall_clip_outputs(root.to_str().unwrap(), &clips, &originals);

    assert!(!clip_path.exists());
    assert!(!clip_path.with_extension("txt").exists());
    assert_eq!(fs::read_to_string(&source).unwrap(), "original");
    assert_eq!(fs::read_to_string(source.with_extension("txt")).unwrap(), "notes");
    assert!(root.join(store::OWN_MARK).is_file());
}

#[test]
fn uninstall_media_failure_preserves_root_and_leaves_retryable_files() {
    let tmp = crate::live::SessionDir::new("uninstall-retry").unwrap();
    let root = tmp.0.join("FastClipper");
    fs::create_dir(&root).unwrap();
    store::mark_own(&root);
    let folder = root.join("Клипы");
    fs::create_dir(&folder).unwrap();
    let keep = folder.join("busy.mp4");
    let gone = folder.join("ready.mp4");
    fs::write(&keep, b"busy synthetic").unwrap();
    fs::write(&gone, b"ready synthetic").unwrap();
    let mut clip = Clip {
        files: vec![keep.display().to_string(), gone.display().to_string()],
        ..Default::default()
    };
    for path in [&keep, &gone] {
        clip.claim_created_file(path).unwrap();
    }
    let clips = [clip];
    let originals = UninstallOriginals::from_clips(&clips);
    let attempt = uninstall_clip_outputs_with(root.to_str().unwrap(), &clips, &originals, |asset| {
        if store::path_key(Path::new(&asset.path)) == store::path_key(&keep) {
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        }
        asset.remove_owned()
    });
    assert_eq!((attempt.deleted, attempt.failed), (1, 1));
    assert!(root.join(store::OWN_MARK).is_file() && keep.is_file() && !gone.exists());
    let retry = uninstall_clip_outputs(root.to_str().unwrap(), &clips, &originals);
    assert_eq!((retry.deleted, retry.failed), (1, 0));
    assert!(!keep.exists());
}

#[test]
fn uninstall_partial_failure_and_retry_keep_shared_catalog_media() {
    let tmp = crate::live::SessionDir::new("uninstall-shared-and-busy").unwrap();
    let root = tmp.0.join("FastClipper");
    fs::create_dir(&root).unwrap();
    store::mark_own(&root);
    let write = |name| {
        let path = root.join(name);
        fs::write(&path, name).unwrap();
        path
    };
    let shared = write("shared.mp4");
    let removed = write("private.mp4");
    let busy = write("busy.mp4");
    let other = write("unregistered.txt");
    let mut a = Clip {
        id: "creator".into(),
        files: vec![shared.display().to_string(), removed.display().to_string()],
        ..Default::default()
    };
    let mut b = Clip {
        id: "dependent".into(),
        src: shared.display().to_string(),
        files: vec![busy.display().to_string()],
        ..Default::default()
    };
    for path in [&shared, &removed] {
        a.claim_created_file(path).unwrap();
    }
    b.claim_created_file(&busy).unwrap();
    let clips = [a, b];
    let keep = UninstallOriginals::from_clips(&clips);
    let first = uninstall_clip_outputs_with(root.to_str().unwrap(), &clips, &keep, |asset| {
        if store::path_key(Path::new(&asset.path)) == store::path_key(&busy) {
            return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        }
        asset.remove_owned()
    });
    assert_eq!((first.deleted, first.failed), (1, 1));
    assert!(shared.is_file() && busy.is_file() && other.is_file() && !removed.exists());
    let retry = uninstall_clip_outputs(root.to_str().unwrap(), &clips, &keep);
    assert_eq!((retry.deleted, retry.failed), (1, 0));
    assert!(shared.is_file() && other.is_file() && !busy.exists());
}

#[test]
fn uninstall_settings_and_models_keep_portable_outputs_and_unknown_files() {
    let tmp = crate::live::SessionDir::new("uninstall-portable").unwrap();
    let profile = tmp.0.join("profile");
    let portable = profile.join("home/Videos/FastClipper");
    let models = profile.join("tools/whisper");
    fs::create_dir_all(&portable).unwrap();
    fs::create_dir_all(&models).unwrap();
    let config = profile.join("config.json");
    let templates = profile.join("presets.json");
    let catalog = profile.join("clips.json");
    let keep_movie = portable.join("created.mp4");
    let keep_note = portable.join("created.txt");
    let unregistered = profile.join("personal.txt");
    let manual_tool = profile.join("tools/ffmpeg.exe");
    fs::create_dir_all(profile.join("models")).unwrap();
    let known_model = profile.join("models").join(crate::subs::tiny::FILE);
    let locked_model = models.join(crate::subs::MODELS[1].1);
    for (file, bytes) in [
        (&config, r#"{"theme":"dark","out_dir":"fixture","streamers":[]}"#),
        (&templates, r#"{"list":[]}"#),
        (&catalog, "[]"),
        (&keep_movie, "movie"),
        (&keep_note, "note"),
        (&unregistered, "personal"),
        (&manual_tool, "manual"),
        (&known_model, "verified"),
        (&locked_model, "clip asset"),
    ] {
        fs::write(file, bytes).unwrap();
    }
    let mut clip = Clip {
        id: "portable".into(),
        files: vec![
            keep_movie.display().to_string(),
            locked_model.display().to_string(),
        ],
        ..Default::default()
    };
    clip.claim_created_file(&keep_movie).unwrap();
    clip.claim_created_file(&keep_note).unwrap();
    let mut keep = UninstallOriginals::from_clips([&clip]);
    keep.protect_clip_media(&clip);
    keep.protect_tree(&portable);
    // Settings + models, no clips selected. The verifier is injected so
    // this only uses tiny local files, not downloaded model weights.
    let result = uninstall_profile_entries(&profile, true, true, &keep, |_| true);
    assert_eq!((result.deleted, result.failed), (3, 0));
    assert!(!config.exists() && !templates.exists() && !known_model.exists());
    for path in [
        &catalog,
        &keep_movie,
        &keep_note,
        &unregistered,
        &manual_tool,
        &locked_model,
    ] {
        assert!(path.is_file(), "{path:?}");
    }

    // Custom output directories in both model locations and unknown
    // content at a reserved name are deliberately left untouched.
    fs::write(&known_model, b"custom output").unwrap();
    fs::write(&config, br#"{"personal":"not a FastClipper config"}"#).unwrap();
    keep.protect_tree(&models);
    keep.protect_tree(known_model.parent().unwrap());
    let result = uninstall_profile_entries(&profile, true, true, &keep, |_| true);
    assert_eq!((result.deleted, result.failed), (0, 0));
    assert_eq!(fs::read(&known_model).unwrap(), b"custom output");
    assert_eq!(fs::read(&locked_model).unwrap(), b"clip asset");
    assert!(config.is_file());
}

#[test]
fn uninstall_keeps_referenced_original_and_notes() {
    let tmp = crate::live::SessionDir::new("uninstall-original").unwrap();
    let root = tmp.0.join("FastClipper");
    fs::create_dir(&root).unwrap();
    store::mark_own(&root);
    let source = tmp.0.join("original.mov");
    fs::write(&source, "original").unwrap();
    fs::write(source.with_extension("txt"), "notes").unwrap();
    let original = source.to_string_lossy().into_owned();
    let clip = Clip {
        files: vec![original.clone()],
        ..Default::default()
    };
    let history_clip = Clip {
        rest: serde_json::Map::from_iter([("source_path".into(), original.into())]),
        ..Default::default()
    };
    let originals = UninstallOriginals::from_clips([&clip, &history_clip]);

    uninstall_clip_outputs(root.to_str().unwrap(), &[clip], &originals);
    assert!(!root.exists());
    assert_eq!(fs::read_to_string(&source).unwrap(), "original");
    assert_eq!(fs::read_to_string(source.with_extension("txt")).unwrap(), "notes");
}
