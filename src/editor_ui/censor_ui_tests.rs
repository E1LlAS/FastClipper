use super::*;

pub(super) fn editor() -> EditorUi {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let store = Arc::new(std::sync::Mutex::new(store::Store {
        cfg: Default::default(),
        clips: vec![],
    }));
    let mut ed = EditorUi::new(
        store.clone(),
        Engine::new(store, crossbeam_channel::unbounded().0),
        ctx,
    );
    ed.e.dur = 3605.;
    ed.e.b = ed.e.dur;
    ed.e.has_audio = true;
    ed
}

#[test]
fn gate31_close_cannot_drop_active_transcription() {
    let mut ed = editor();
    ed.sub_busy = true;
    assert!(!ed.prepare_close(), "a pending transcript would be discarded");
    assert!(!ed.sub_stop.load(Ordering::Relaxed));
    ed.cancel_recognition();
    assert!(ed.prepare_close());
}

#[test]
fn gate31_layout_note_belongs_to_the_current_clip_and_crop() {
    let mut ed = editor();
    ed.e.path = "portrait.mp4".into();
    ed.e.mode = "frame".into();
    ed.e.size = (1080, 1920);
    let note = crate::t("Вертикальный ролик открыт в исходных пропорциях.");
    assert!(ed.is_layout_status(note));
    assert!(!ed.stale_layout_status(note));
    ed.e.size = (1920, 1080);
    assert!(ed.stale_layout_status(note));
    assert!(!ed.stale_layout_status("Проверяю исходник…"));
    ed.report_layout("Камера");
    ed.e.path = "other.mp4".into();
    assert!(ed.stale_layout_status("Камера"));
}

#[test]
fn disabled_or_uncertain_camera_search_keeps_one_view_without_stale_messages() {
    let mut ed = editor();
    let path = "test-no-camera";
    for mode in ["fill", "fit"] {
        {
            let mut store = ed.store.lock().unwrap();
            store.cfg.neural_enabled = false;
            store.cfg.vertical_mode = mode.into();
        }
        ed.e = Edit::from_probe(path, (24., (960, 540), vec![])).0;
        ed.prepare_auto_cam(path);
        assert!(ed.cam_job.is_none());
        assert_eq!(ed.e.mode, mode);
        ed.hist_stamp = stamp(&ed.e);
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(CamAnswer::Single(crate::camfind::Layout::Unknown))
            .unwrap();
        ed.cam_job = Some(CamJob {
            progress: None,
            path: path.into(),
            result: rx,
            requested: None,
            active: Arc::new(AtomicBool::new(true)),
            file: None,
        });
        ed.poll_cam();
        assert!(ed.cam_job.is_none() && ed.layout_status.is_none());
        assert_eq!(ed.e.mode, mode);
        EditorUi::set_cam_layout(&mut ed.e, &crate::camfind::Layout::NoCam, false);
        assert_eq!(ed.e.mode, mode);
        assert!(ed.undo.is_empty());
    }
    ed.e.mode = "split".into();
    ed.e.rects[0].weight = 32.;
    let before = stamp(&ed.e);
    ed.e.apply_layout(&crate::camfind::Layout::Unknown);
    assert_eq!(stamp(&ed.e), before);
    ed.report_layout("Камера");
    assert!(!ed.stale_layout_status("Камера"));
    ed.e.mode = "wide".into();
    assert!(ed.stale_layout_status("Камера"));
    assert!(!ed.stale_layout_status("Экспорт"));
}

#[test]
#[ignore = "requires isolated FC_PROFILE_DIR"]
fn cleanup_requires_persisted_draft() {
    let profile = std::env::var_os("FC_PROFILE_DIR").expect("isolated profile");
    assert_eq!(store::app_dir(), PathBuf::from(profile));
    let mut ed = editor();
    let id = format!("qa-{:016x}", rand::random::<u64>());
    let path = draft_path(&id);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::create_dir(&path).unwrap();
    assert!(ed.keep_during_cleanup(&id));
    ed.clip = Some(Clip {
        id: id.clone(),
        ..Default::default()
    });
    ed.desc = "unsaved".into();
    assert!(!ed.prepare_close());
    assert_eq!(ed.drafts[&id].desc, "unsaved");
    assert!(ed.exit_problem.is_some());
    std::fs::remove_dir(&path).unwrap();
    assert!(ed.prepare_close());
    assert_eq!(store::read_json::<Draft>(&path).unwrap().desc, "unsaved");
    std::fs::remove_file(path).unwrap();
}

#[test]
fn autosave_backoff_respects_new_edits_and_explicit_save() {
    let t = std::time::Instant::now();
    let mut backoff = None;
    for seconds in [3, 10, 30, 30] {
        let b = DraftBackoff::failed(backoff.as_ref(), t);
        assert_eq!(b.next.duration_since(t).as_secs(), seconds);
        backoff = Some(b);
    }
}
#[test]
#[ignore = "requires isolated FC_PROFILE_DIR"]
fn latest_draft_replaces_an_older_retry_once_and_forced_save_skips_delay() {
    assert_eq!(
        store::app_dir(),
        PathBuf::from(std::env::var_os("FC_PROFILE_DIR").unwrap())
    );
    let mut ed = editor();
    let id = format!("qa-{:016x}", rand::random::<u64>());
    let path = draft_path(&id);
    std::fs::create_dir_all(&path).unwrap();
    ed.clip = Some(Clip {
        id: id.clone(),
        ..Default::default()
    });
    ed.desc = "first".into();
    ed.remember_draft(true);
    assert_eq!(ed.draft_backoff[&id].failures, 1);
    std::fs::remove_dir(&path).unwrap();
    ed.desc = "latest".into();
    ed.remember_draft(false);
    assert_eq!(ed.drafts[&id].desc, "latest");
    assert!(!path.exists());
    ed.remember_draft(true);
    assert!(ed.draft_retry.is_empty() && ed.draft_backoff.is_empty());
    assert_eq!(store::read_json::<Draft>(&path).unwrap().desc, "latest");
}

#[test]
#[ignore = "requires isolated FC_PROFILE_DIR"]
fn unsaved_shelf_prevents_native_close_and_exports_an_independent_copy() {
    let home = PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated test profile"));
    assert!(std::env::var_os("FC_TEST").is_some() && home == store::app_dir());
    let target = home.join("cinema.json");
    let mut ed = editor();
    let dir = crate::export_queue::testkit::temporary();
    std::fs::create_dir(&target).unwrap();
    ed.shelf.update(crate::cinema::Title {
        id: "test".into(),
        name: "Серия 3".into(),
        ..Default::default()
    });
    assert!(ed.shelf.pending_save() && !ed.prepare_close() && ed.unsafe_to_cleanup());
    assert!(ed.allow_draft_exit(None).is_err());
    ed.allow_draft_exit(Some(&dir.0)).unwrap();
    let folder = std::fs::read_dir(&dir.0).unwrap().next().unwrap().unwrap().path();
    let backup = store::read_json::<Vec<crate::cinema::Title>>(&folder.join("library/cinema.json")).unwrap();
    assert_eq!(backup[0].name, "Серия 3");
    ed.shelf.titles[0].name = "Серия 4".into();
    assert!(
        !draft_close_frame(&mut ed, true),
        "a changed library cannot inherit permission"
    );
    ed.allow_draft_exit(Some(&dir.0)).unwrap();
    assert!(draft_close_frame(&mut ed, true));
    assert!(target.is_dir());
    ed.seal_exit();
    std::fs::remove_dir(&target).unwrap();
    ed.leave();
    assert!(
        !target.exists(),
        "on_exit must not touch the retained path after backup"
    );
    assert!(ed.prepare_close());
    assert_eq!(
        store::read_json::<Vec<crate::cinema::Title>>(&target).unwrap()[0].name,
        "Серия 4"
    );
}

fn draft_close_frame(ed: &mut EditorUi, prepare: bool) -> bool {
    let ctx = ed.ctx.clone();
    let mut input = egui::RawInput::default();
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .events
        .push(egui::ViewportEvent::Close);
    let mut answer = None;
    let mut output = ctx.run_ui(input, |_| {
        answer.get_or_insert_with(|| {
            if prepare {
                ed.prepare_close()
            } else {
                ed.take_draft_exit()
            }
        });
    });
    output.textures_delta.clear();
    answer.unwrap()
}

#[test]
fn draft_exit_does_not_make_an_empty_copy_for_failed_removal() {
    let dir = crate::export_queue::testkit::temporary();
    let mut ed = editor();
    ed.draft_retry.insert("old".into());
    ed.drafts.remove("old");
    ed.exit_problem = Some("Занят файл".into());
    assert!(ed.allow_draft_exit(Some(&dir.0)).is_err());
    assert!(std::fs::read_dir(&dir.0).unwrap().next().is_none());
    assert!(ed.draft_exit_once.is_none());
    assert!(ed.exit_problem.is_some());
    ed.allow_draft_exit(None).unwrap();
    assert!(
        !ed.take_draft_exit(),
        "other operations must not inherit permission"
    );
    ed.allow_draft_exit(None).unwrap();
    assert!(draft_close_frame(&mut ed, false));
    assert!(!draft_close_frame(&mut ed, false), "permission is single-use");
}

#[test]
fn draft_exit_needs_real_copies_and_the_same_state() {
    let dir = crate::export_queue::testkit::temporary();
    let mut ed = editor();
    ed.draft_retry.extend(["old".to_owned(), "changed".to_owned()]);
    ed.drafts.remove("old");
    ed.drafts.insert(
        "changed".into(),
        Draft {
            recording: None,
            source: None,
            edit: ed.e.clone(),
            desc: "сохранить".into(),
            baseline: String::new(),
            position: 0.,
            sub_per: 2,
        },
    );
    assert!(ed.allow_draft_exit(None).is_err(), "cannot discard live edits");
    assert!(ed.allow_draft_exit(Some(&dir.0.join("missing"))).is_err());
    assert!(ed.draft_exit_once.is_none());
    ed.allow_draft_exit(Some(&dir.0)).unwrap();
    let folder = std::fs::read_dir(&dir.0).unwrap().next().unwrap().unwrap().path();
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
    assert_eq!(
        store::read_json::<Draft>(&folder.join("changed.json"))
            .unwrap()
            .desc,
        "сохранить"
    );
    ed.drafts.get_mut("changed").unwrap().desc.push('!');
    assert!(!draft_close_frame(&mut ed, false));
    ed.allow_draft_exit(Some(&dir.0)).unwrap();
    ed.draft_retry.insert("another".into());
    assert!(!draft_close_frame(&mut ed, false));
    ed.clip = Some(Clip {
        id: "changed".into(),
        ..Default::default()
    });
    ed.desc = ed.drafts["changed"].desc.clone();
    ed.draft_last = draft_stamp(&ed.e, &ed.desc);
    ed.allow_draft_exit(Some(&dir.0)).unwrap();
    ed.desc.push('!');
    assert!(
        !draft_close_frame(&mut ed, false),
        "the editor changed after copying"
    );
    assert!(
        ed.allow_draft_exit(Some(&dir.0)).is_err(),
        "do not copy a stale snapshot"
    );
    ed.desc.pop();
    ed.allow_draft_exit(Some(&dir.0)).unwrap();
    assert!(draft_close_frame(&mut ed, false));
}

#[test]
#[ignore = "requires isolated FC_PROFILE_DIR"]
fn draft_exit_keeps_the_blocked_file_and_checks_later_requests() {
    let profile = std::env::var_os("FC_PROFILE_DIR").expect("isolated profile");
    assert_eq!(store::app_dir(), PathBuf::from(profile));
    let mut ed = editor();
    let id = format!("blocked-{:016x}", rand::random::<u64>());
    let path = draft_path(&id);
    std::fs::create_dir_all(&path).unwrap();
    ed.draft_retry.insert(id.clone());
    assert!(!ed.prepare_close());
    assert!(ed.exit_problem.is_some());
    ed.allow_draft_exit(None).unwrap();
    assert!(draft_close_frame(&mut ed, true));
    assert!(path.is_dir() && ed.draft_retry.contains(&id));
    assert!(!draft_close_frame(&mut ed, true));
    std::fs::remove_dir(path).unwrap();
}

fn signal(t: f64, volume: f32, sound: Sound) -> edit::Range {
    edit::Range {
        t0: t,
        t1: t + 0.25,
        cut: false,
        beep: volume,
        sound,
    }
}

#[test]
fn new_phrase_is_already_visible_at_an_unrounded_playhead() {
    let mut ed = editor();
    ed.e.a = 3.;
    ed.e.b = 26.;
    for at in [14.5167, 18.002, 21.335] {
        ed.player.pos = at;
        ed.add_sub_phrase();
        let cue =
            ed.e.sub_at(at)
                .expect("a new phrase must be visible on its first frame");
        assert_eq!(cue.t0, at);
        assert_eq!(cue.t1, at + 1.5);
        assert!(ed.e.sub_at(at - 0.00001).is_none());
        ed.add_sub_phrase();
    }
    assert_eq!(ed.e.subs.len(), 3);
}

#[test]
fn marker_only_edits_change_draft_and_support_undo_and_redo() {
    let mut ed = editor();
    ed.commit_step();
    let initial = draft_stamp(&ed.e, &ed.desc);
    let before = ed.undo.len();
    ed.toggle_marker();
    ed.commit_step();
    let marked = draft_stamp(&ed.e, &ed.desc);
    assert_ne!(initial, marked);
    assert_eq!(ed.e.markers.len(), 1);
    assert_eq!(ed.undo.len(), before + 1);
    ed.undo_step();
    assert_eq!(draft_stamp(&ed.e, &ed.desc), initial);
    assert!(ed.e.markers.is_empty());
    ed.redo_step();
    assert_eq!(draft_stamp(&ed.e, &ed.desc), marked);
    ed.toggle_marker();
    ed.commit_step();
    assert!(ed.e.markers.is_empty());
    ed.undo_step();
    assert_eq!(ed.e.markers.len(), 1);
    let saved = serde_json::to_string(&ed.e).unwrap();
    let restored: Edit = serde_json::from_str(&saved).unwrap();
    assert_eq!(restored.markers, ed.e.markers);
}

#[test]
fn preview_drag_and_reset_are_individually_undoable() {
    for mode in ["fill", "fit", "wide", "frame", "split"] {
        let mut ed = editor();
        ed.e.mode = mode.into();
        ed.e.default_rects();
        ed.commit_step();
        let n = ed.undo.len();
        let placed = Some([0.3, 0.65, 1.4]);
        ed.e.set_placement(0, Some([0.4, 0.6, 1.2]));
        ed.e.set_placement(0, placed);
        ed.commit_step();
        assert_eq!(ed.undo.len(), n + 1, "{mode}");
        ed.undo_step();
        assert_eq!(ed.e.placement(0), None, "{mode}");
        ed.redo_step();
        assert_eq!(ed.e.placement(0), placed, "{mode}");
        ed.e.set_placement(0, None);
        ed.undo_step();
        assert_eq!(ed.e.placement(0), placed, "{mode}");
        ed.redo_step();
        assert_eq!(ed.e.placement(0), None, "{mode}");
    }
}

#[test]
fn apply_to_all_preserves_levels_cuts_silence_and_undo() {
    let mut ed = editor();
    ed.e.ranges = vec![
        signal(3., 0.337, Sound::Double),
        signal(14., 0.82, Sound::Robot),
        signal(17., 0., Sound::Classic),
        edit::Range {
            cut: true,
            ..signal(39., 0., Sound::Low)
        },
    ];
    let before = ed.e.ranges.clone();
    ed.commit_step();
    ed.apply_beep_sound_to_all(Sound::Low);
    ed.commit_step();
    let mut expected = before.clone();
    expected[0].sound = Sound::Low;
    expected[1].sound = Sound::Low;
    assert_eq!(ed.e.ranges, expected);
    ed.undo_step();
    assert_eq!(ed.e.ranges, before);
    ed.redo_step();
    assert_eq!(ed.e.ranges, expected);
    let saved: Edit = serde_json::from_slice(&serde_json::to_vec(&ed.e).unwrap()).unwrap();
    assert_eq!(saved.ranges, expected);
}

#[test]
fn recheck_updates_signal_times_without_changing_captions() {
    let mut ed = editor();
    assert_eq!(subs::MODELS[ed.sub_quality].0, "TinyASR");
    ed.e.a = 10.;
    ed.e.b = 18.;
    let word = |at| subs::Word {
        alignment: None,
        t0: at,
        t1: at + 0.25,
        text: "shit".into(),
    };
    let file = std::env::temp_dir().join(format!("fc-censor-source-{:x}", rand::random::<u64>()));
    std::fs::write(&file, b"synthetic source").unwrap();
    ed.e.path = file.to_string_lossy().into_owned();
    ed.e.words = vec![word(11.)];
    ed.e.speech_origin = SpeechOrigin::capture(&ed.e);
    ed.e.subs = vec![Phrase {
        translation: None,
        speaker: 0,
        t0: 11.,
        t1: 12.8,
        text: "Моя фраза".into(),
    }];
    let original = ed.e.subs.clone();
    assert_eq!(ed.censor_count(), 1);
    let cache = ed.censor_matches.as_ref().unwrap();
    assert!(!cache.current(&ed.e, cache.revision.wrapping_add(1)));
    let job = ed.sub_stop.clone();
    ed.sub_request = Some(SpeechRequest {
        started: std::time::Instant::now(),
        model: subs::tiny::NAME,
        origin: SpeechOrigin::capture(&ed.e).unwrap(),
        captions: None,
    });
    ed.event(Event::Subs(Ok(vec![word(14.)]), job.clone(), true));
    assert_eq!(ed.e.subs, original);
    assert_eq!(ed.e.words, [word(11.)]);
    ed.e.b = 12.;
    assert_eq!(ed.censor_count(), 0);
    ed.e.b = 18.;
    assert_eq!(ed.censor_count(), 1);
    ed.beep_sound = Sound::Robot;
    ed.apply_suggested_beeps();
    assert_eq!(ed.e.ranges[0].sound, Sound::Robot);
    assert!((ed.e.ranges[0].t0 - 3.945).abs() < 1e-6);
    assert_eq!(ed.censor_count(), 0);
    ed.e.ranges[0].t0 = 5.;
    ed.e.ranges[0].t1 = 5.5;
    assert_eq!(ed.censor_count(), 1);
    ed.e.ranges.clear();
    ed.player.pos = 14.1;
    ed.add_beep();
    assert_eq!(ed.e.ranges[0].sound, Sound::Robot);
    assert!((ed.e.ranges[0].t1 - 4.325).abs() < 1e-6);
    ed.e.ranges.clear();
    ed.sub_request = Some(SpeechRequest {
        started: std::time::Instant::now(),
        model: subs::tiny::NAME,
        origin: SpeechOrigin::capture(&ed.e).unwrap(),
        captions: None,
    });
    ed.event(Event::Subs(Ok(vec![]), job, true));
    assert_eq!(ed.censor_count(), 0);
    assert_eq!(ed.e.subs, original);
    std::fs::remove_file(file).unwrap();
}

#[test]
fn recognition_does_not_cross_voice_trim_source_or_manual_edits() {
    let mut ed = editor();
    let file = std::env::temp_dir().join(format!("fc-audio-scope-{:x}", rand::random::<u64>()));
    std::fs::write(&file, b"synthetic editable audio source").unwrap();
    ed.e.path = file.to_string_lossy().into_owned();
    ed.e.a = 10.;
    ed.e.b = 18.;
    ed.e.audio_track = Some(0);
    ed.player.audio_track = Some(0);
    ed.e.words = vec![subs::Word {
        alignment: None,
        t0: 11.,
        t1: 11.4,
        text: "shit".into(),
    }];
    ed.e.speech_origin = SpeechOrigin::capture(&ed.e);
    ed.e.subs = vec![Phrase {
        translation: None,
        speaker: 0,
        t0: 11.,
        t1: 12.,
        text: "Ручная фраза".into(),
    }];
    ed.e.ranges = vec![signal(6., 0.4, Sound::Double)];
    ed.voices = vec![crate::cinema::Voice::default(), crate::cinema::Voice::default()];
    assert_eq!(ed.censor_count(), 1);
    let mut old_job = ed.sub_stop.clone();
    let request = |ed: &EditorUi| {
        Some(SpeechRequest {
            started: std::time::Instant::now(),
            model: subs::tiny::NAME,
            origin: SpeechOrigin::capture(&ed.e).unwrap(),
            captions: Some(ed.e.subs.clone()),
        })
    };
    ed.sub_request = request(&ed);
    ed.sub_busy = true;
    ed.select_voice(1);
    assert!(ed.is_stale_signal(&ed.e.ranges[0]));
    assert!(old_job.load(Ordering::Relaxed));
    assert_eq!(ed.censor_count(), 0);
    assert!(ed.speech_note().is_some());
    assert_eq!(ed.e.ranges.len(), 1);
    ed.event(Event::Subs(
        Ok(vec![subs::Word {
            alignment: None,
            t0: 11.,
            t1: 11.5,
            text: "Старый результат".into(),
        }]),
        old_job,
        true,
    ));
    assert_eq!(ed.e.subs[0].text, "Ручная фраза");
    old_job = ed.sub_stop.clone();
    ed.sub_request = request(&ed);
    ed.sub_busy = true;
    let signal_source_time = ed.e.a + ed.e.ranges[0].t0;
    ed.move_start(9.);
    assert_eq!(ed.e.a + ed.e.ranges[0].t0, signal_source_time);
    ed.event(Event::Subs(Ok(vec![]), old_job.clone(), false));
    assert_eq!(ed.e.words.len(), 1);
    assert!(ed.verified_words().is_empty());
    ed.sub_request = request(&ed);
    ed.sub_busy = true;
    ed.e.subs[0].text = "Новая ручная фраза".into();
    ed.event(Event::Subs(
        Ok(vec![subs::Word {
            alignment: None,
            t0: 12.,
            t1: 13.,
            text: "Подмена".into(),
        }]),
        old_job.clone(),
        false,
    ));
    assert_eq!(ed.e.subs[0].text, "Новая ручная фраза");
    ed.e.speech_origin = SpeechOrigin::capture(&ed.e);
    assert!(ed.is_stale_signal(&ed.e.ranges[0]));
    assert!(ed.speech_note().is_some());
    ed.sub_request = request(&ed);
    ed.sub_busy = true;
    std::fs::write(&file, b"different synthetic revision").unwrap();
    ed.event(Event::Subs(Ok(vec![]), old_job, false));
    assert!(ed.verified_words().is_empty());
    assert_eq!(ed.e.ranges.len(), 1);
    let serialized = serde_json::to_vec(&ed.e).unwrap();
    let reopened: Edit = serde_json::from_slice(&serialized).unwrap();
    assert!(reopened.speech_origin.is_some_and(|origin| !origin.covers(&ed.e)));
    std::fs::remove_file(file).unwrap();
}

#[test]
fn long_signal_fields_fit_narrow_sidebar_and_preserve_volume() {
    let mut ed = editor();
    let p = w::palette("dark");
    ed.e.ranges = vec![
        signal(3601.03, 0.337, Sound::Classic),
        signal(1.0, 0.2, Sound::Low),
    ];
    ed.select_beep(0);
    let original = ed.e.ranges.clone();
    for width in [286., 306., 326., 418.] {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 600.))),
            ..Default::default()
        };
        ed.ctx
            .clone()
            .run_ui(input, |ui| {
                ui.set_width(width);
                ed.tool_time(ui, &p);
                assert!(
                    ui.min_rect().width() <= width + 1.,
                    "width {width}, {:?}",
                    ui.min_rect()
                );
            })
            .textures_delta
            .clear();
        assert_eq!(ed.e.ranges, original);
    }
}
