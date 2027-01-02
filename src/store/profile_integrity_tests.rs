use super::*;
fn case() -> PathBuf {
    let path = std::env::temp_dir().join(format!("fc-profile-fixture-{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&path).unwrap();
    path
}

#[test]
fn one_writer_per_profile_different_profiles_independent_and_reopen_uses_fresh_data() {
    let root = case();
    let profile = root.join("one");
    let other_profile = root.join("two");
    let first = ProfileWriter::acquire_at(&profile).unwrap();
    assert_eq!(
        ProfileWriter::acquire_at(&profile).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
    let other = ProfileWriter::acquire_at(&other_profile).unwrap();
    std::fs::create_dir(&profile).unwrap();
    let path = profile.join("clips.json");
    write_json(
        &path,
        &vec![Clip {
            id: "first".into(),
            ..Default::default()
        }],
    )
    .unwrap();
    drop(first);
    let reopened = ProfileWriter::acquire_at(&profile).unwrap();
    assert_eq!(read_user_json::<Vec<Clip>>(&path).unwrap()[0].id, "first");
    drop(reopened);
    drop(other);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn migration_preserves_old_tree_and_marks_only_complete_copy() {
    let root = case();
    let old = root.join("TwitchClipper");
    let dir = root.join("FastClipper");
    std::fs::create_dir_all(old.join("drafts")).unwrap();
    std::fs::write(old.join("drafts/example.json"), "example draft").unwrap();
    std::fs::write(old.join("config.json"), r#"{"theme":"light"}"#).unwrap();
    let bad_parent = root.join("ordinary-file");
    std::fs::write(&bad_parent, b"cannot create child here").unwrap();
    assert!(prepare_profile(&old, &bad_parent.join("FastClipper")).is_err());
    assert!(!old.join(MIGRATED_MARK).exists());
    prepare_profile(&old, &dir).unwrap();
    assert_eq!(
        std::fs::read(dir.join("drafts/example.json")).unwrap(),
        b"example draft"
    );
    assert_eq!(
        std::fs::read(old.join("config.json")).unwrap(),
        br#"{"theme":"light"}"#
    );
    assert_eq!(
        read_user_json::<Value>(&dir.join("config.json")).unwrap()["theme"],
        "light"
    );
    assert!(old.join(MIGRATED_MARK).is_file());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn managed_assets_with_same_display_name_keep_both_original_versions() {
    let root = case();
    let a = root.join("first");
    let b = root.join("second");
    let out = root.join("managed");
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    let a = a.join("video.mp4");
    let b = b.join("video.mp4");
    std::fs::write(&a, b"old edit uses this file").unwrap();
    std::fs::write(&b, b"new edit uses the other copy").unwrap();
    let old = import_asset(&a, &out).unwrap();
    let new = import_asset(&b, &out).unwrap();
    assert_ne!(old, new);
    assert_eq!(std::fs::read(&old).unwrap(), b"old edit uses this file");
    assert_eq!(std::fs::read(&new).unwrap(), b"new edit uses the other copy");
    assert_eq!(import_asset(&b, &out).unwrap(), new);
    assert_eq!(std::fs::read_dir(&out).unwrap().count(), 2);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn published_media_is_recovered_once_without_consuming_a_draft() {
    let root = case();
    let file = root.join("output.mp4");
    let draft = root.join("draft.json");
    std::fs::write(&file, b"record of completed synthetic export").unwrap();
    std::fs::write(&draft, b"unsaved project").unwrap();
    let mut c = Clip {
        id: "0123456789abcdef".into(),
        source: "Редактор".into(),
        files: vec![file.to_string_lossy().into_owned()],
        ..Default::default()
    };
    c.claim_created_file(&file).unwrap();
    c.rest.insert("recording_id".into(), "9977".into());
    c.rest.insert(
        "recording_url".into(),
        "https://example.invalid/?key=private".into(),
    );
    c.rest.insert("broadcast_start".into(), 1798216700.into());
    create_publication(&root, &c).unwrap();
    let mut clips = Vec::new();
    recover_publications(&root, &mut clips).unwrap();
    assert_eq!(clips.len(), 1);
    assert_eq!(clips[0].rest["recording_id"], "9977");
    assert_eq!(
        clips[0].rest["recording_url"],
        "https://www.twitch.tv/videos/9977"
    );
    assert_eq!(clips[0].broadcast_start(), Some(1798216700));
    assert!(read_json::<Vec<Clip>>(&root.join("clips.json")).is_some());
    assert_eq!(std::fs::read(&draft).unwrap(), b"unsaved project");
    // Even a receipt left behind at the end of the last process is harmless.
    create_publication(&root, &c).unwrap();
    recover_publications(&root, &mut clips).unwrap();
    assert_eq!(clips.len(), 1);
    assert!(!receipt_path(&root, &c.id).unwrap().exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn search_map_and_obs_receipts_require_every_output_to_match() {
    let root = case();
    let mut clips = vec![];
    for (index, source) in ["Поиск по тексту", "Карта активности", "OBS"]
        .into_iter()
        .enumerate()
    {
        let horizontal = root.join(format!("{index}-horizontal.mp4"));
        let vertical = root.join(format!("{index}-vertical.mp4"));
        std::fs::write(&horizontal, b"horizontal").unwrap();
        std::fs::write(&vertical, b"vertical").unwrap();
        let mut c = Clip {
            id: format!("{index:016x}"),
            source: source.into(),
            files: vec![vertical.display().to_string()],
            src: horizontal.display().to_string(),
            ..Default::default()
        };
        c.claim_created_file(&vertical).unwrap();
        c.claim_created_file(&horizontal).unwrap();
        create_publication(&root, &c).unwrap();
        if source == "Карта активности" {
            std::fs::write(&horizontal, b"replaced").unwrap();
        }
    }
    recover_publications(&root, &mut clips).unwrap();
    assert_eq!(clips.len(), 2);
    assert!(
        clips
            .iter()
            .all(|c| c.source != "Карта активности" && c.intact_outputs())
    );
    recover_publications(&root, &mut clips).unwrap();
    assert_eq!(clips.len(), 2);
    assert!(receipt_path(&root, "0000000000000001").unwrap().exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn receipt_retries_are_idempotent_and_preserve_unrelated_files() {
    let root = case();
    let file = root.join("one.mp4");
    std::fs::write(&file, b"media").unwrap();
    let mut clip = Clip {
        id: "000000000000000c".into(),
        source: "OBS".into(),
        files: vec![file.to_string_lossy().into_owned()],
        ..Default::default()
    };
    clip.claim_created_file(&file).unwrap();
    create_publication(&root, &clip).unwrap();
    create_publication(&root, &clip).unwrap();
    let mut different = clip.clone();
    different.files = vec!["other.mp4".into()];
    assert!(create_publication(&root, &different).is_err());
    retire_publication(&root, &different).unwrap();
    let path = receipt_path(&root, &clip.id).unwrap();
    assert!(is_our_receipt(&path, &clip));
    retire_publication(&root, &clip).unwrap();
    assert!(!path.exists());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn prepared_export_recovers_description_after_atomic_rename_only() {
    let root = case();
    let file = root.join("preview.mp4");
    let (staged, mut handle) = PendingFile::create(&file, "mp4").unwrap();
    handle.write_all(b"verified synthetic result").unwrap();
    drop(handle);
    let mut clip = Clip {
        id: "000000000000000b".into(),
        source: "Редактор".into(),
        files: vec![file.to_string_lossy().into_owned()],
        desc: "Название\nФоновое видео\nАвтор".into(),
        ..Default::default()
    };
    clip.rest.insert("sidecar_pending".into(), true.into());
    clip.claim_staged_output(staged.path(), &file).unwrap();
    create_publication(&root, &clip).unwrap();
    let mut clips = vec![];
    recover_publications(&root, &mut clips).unwrap();
    assert!(clips.is_empty() && !file.with_extension("txt").exists());
    staged.publish_new(&file).unwrap();
    recover_publications(&root, &mut clips).unwrap();
    assert_eq!(clips.len(), 1);
    assert!(clips[0].intact_outputs() && !clips[0].sidecar_pending());
    assert_eq!(
        std::fs::read_to_string(file.with_extension("txt")).unwrap(),
        clip.desc
    );
    assert_eq!(clips[0].owned_media().len(), 2);
    recover_publications(&root, &mut clips).unwrap();
    assert_eq!(clips.len(), 1);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn recovery_never_claims_an_unrelated_video_or_description() {
    let root = case();
    let mut clips = vec![];
    for id in 0..2 {
        let video = root.join(format!("{id}.mov"));
        let (staged, mut handle) = PendingFile::create(&video, "mov").unwrap();
        handle.write_all(b"new").unwrap();
        drop(handle);
        let mut clip = Clip {
            id: format!("{id:016x}"),
            source: "Редактор".into(),
            files: vec![video.display().to_string()],
            desc: "My caption".into(),
            ..Default::default()
        };
        clip.rest.insert("sidecar_pending".into(), true.into());
        clip.claim_staged_output(staged.path(), &video).unwrap();
        create_publication(&root, &clip).unwrap();
        if id == 0 {
            std::fs::write(&video, b"different file").unwrap();
            assert!(staged.publish_new(&video).is_err());
        } else {
            staged.publish_new(&video).unwrap();
            std::fs::write(video.with_extension("txt"), b"customer notes").unwrap();
        }
    }
    recover_publications(&root, &mut clips).unwrap();
    assert_eq!(clips.len(), 1);
    assert_eq!(clips[0].id, "0000000000000001");
    assert!(clips[0].sidecar_pending());
    assert_eq!(clips[0].owned_media().len(), 1);
    assert_eq!(std::fs::read(root.join("1.txt")).unwrap(), b"customer notes");
    assert!(!root.join("0.txt").exists());
    assert_eq!(std::fs::read(root.join("0.mov")).unwrap(), b"different file");
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn recorder_receipts_recover_all_producers_without_private_links() {
    let root = case();
    let sources = [
        "Эфир",
        "Клип зрителей",
        "Запись стрима",
        "YouTube",
        "Фильм",
        "Нарезка",
        "Подборка",
        "OBS",
    ];
    for (i, source) in sources.iter().enumerate() {
        let path = root.join(format!("{i}.mp4"));
        std::fs::write(&path, b"recording").unwrap();
        let mut c = Clip {
            id: format!("{i:016x}"),
            source: source.to_string(),
            src: path.display().to_string(),
            title: "old".into(),
            files: vec![path.display().to_string()],
            edit_url: "https://example.org/edit/secret".into(),
            url: "https://example.org/vod?token=secret".into(),
            ..Default::default()
        };
        c.rest.insert("private_value".into(), "secret".into());
        c.claim_created_file(&path).unwrap();
        create_publication(&root, &c).unwrap();
        let raw = std::fs::read_to_string(receipt_path(&root, &c.id).unwrap()).unwrap();
        assert!(!raw.contains("secret"));
    }
    let mut store = Store {
        cfg: Config::default(),
        clips: vec![],
    };
    recover_publications(&root, &mut store.clips).unwrap();
    assert_eq!(store.clips.len(), sources.len());
    let mut again = store.clips[0].clone();
    store.clips[0].title = "manual".into();
    let catalog = root.join("clips.json");
    assert_eq!(
        store.add_clip_checked_at(again.clone(), &catalog).unwrap().title,
        "manual"
    );
    assert_eq!(store.clips.len(), sources.len());
    again.files = vec!["unrelated.mp4".into()];
    assert!(store.add_clip_checked_at(again, &catalog).is_err());
    assert_eq!(store.clips.len(), sources.len());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn restored_native_chat_replaces_only_the_stale_live_clock() {
    let root = case();
    let mut before = Clip {
        id: "local".into(),
        slug: "old_slug".into(),
        source: "Эфир".into(),
        ..Default::default()
    };
    for key in ["chat_lines", "chat_start_ms", "chat_channel_id", CHAT_REVISIONS] {
        before.rest.insert(key.into(), "old".into());
    }
    before.rest.insert("user_note".into(), "keep".into());
    let mut store = Store { cfg: Config::default(), clips: vec![before] };
    let mut after = Clip {
        id: "local".into(),
        source: "Эфир".into(),
        slug: "RecoveredClip".into(),
        ..Default::default()
    };
    after.rest.insert("chat_native_clip".into(), true.into());
    let actual = store.commit_restoration_at(after, &root.join("clips.json")).unwrap();
    assert_eq!(actual.slug, "RecoveredClip");
    assert_eq!(actual.rest["user_note"], "keep");
    assert_eq!(actual.rest["chat_native_clip"], true);
    for key in ["chat_lines", "chat_start_ms", "chat_channel_id", CHAT_REVISIONS] {
        assert!(!actual.rest.contains_key(key));
    }
    assert!(crate::chat_lines::load::available(&actual));
    assert_eq!(actual, store.clips[0]);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn restoration_rolls_back_both_new_and_existing_rows_on_failure() {
    let root = case();
    let site = root.join("unwritable");
    std::fs::create_dir(&site).unwrap();
    let old = Clip {
        id: "live".into(),
        title: "old".into(),
        src: "before.mp4".into(),
        ..Default::default()
    };
    let mut store = Store {
        cfg: Config::default(),
        clips: vec![old.clone()],
    };
    for id in ["live", "new"] {
        let change = Clip {
            id: id.into(),
            src: "after.mp4".into(),
            title: "new".into(),
            ..Default::default()
        };
        assert!(store.commit_restoration_at(change, &site).is_err());
        assert_eq!(store.clips, vec![old.clone()]);
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn checked_publication_rolls_back_catalog_on_failure_then_writes_retry() {
    let root = case();
    let blocked = root.join("not-a-directory");
    std::fs::write(&blocked, b"existing content").unwrap();
    let clip = || Clip {
        id: "new".into(),
        ..Default::default()
    };
    let mut store = Store {
        cfg: Config::default(),
        clips: vec![Clip {
            id: "old".into(),
            ..Default::default()
        }],
    };
    assert!(
        store
            .add_clip_checked_at(clip(), &blocked.join("clips.json"))
            .is_err()
    );
    assert_eq!(
        store.clips.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        ["old"]
    );
    assert_eq!(std::fs::read(&blocked).unwrap(), b"existing content");
    let catalog = root.join("clips.json");
    store.add_clip_checked_at(clip(), &catalog).unwrap();
    let on_disk: Vec<Clip> = read_user_json(&catalog).unwrap();
    assert_eq!(
        on_disk.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        ["new", "old"]
    );
    std::fs::remove_dir_all(root).unwrap();
}
