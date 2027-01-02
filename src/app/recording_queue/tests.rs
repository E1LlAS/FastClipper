use super::*;
use crate::engine::Destination;
use std::fs;
use std::sync::{Arc, Mutex};

fn plan(id: &str) -> RecordingPlan {
    RecordingPlan::new(
        RecordingSource::Twitch(id.into()),
        id,
        &store::Config::default(),
        None,
        None,
        None,
        false,
    )
    .unwrap()
}
#[test]
fn clearing_recent_recordings_dismisses_rejected_retry_but_keeps_live_warnings() {
    let mut q = RecordingQueue::default();
    q.history.push_front(Receipt {
        plan: plan("384901726511"), saved: 1, issue: Some("stopped".into()),
        recovery: Recovery::Continue(491),
    });
    q.error = q.retry(Some(0)).unwrap_err();
    assert!(q.visible() && q.needs_attention() && q.active() == 0);
    q.clear_history();
    assert!(!q.visible() && !q.needs_attention() && !q.background_warning());

    q.enqueue(plan("384901726512")).unwrap();
    assert!(q.wait_for_video_tools());
    q.clear_history();
    assert!(q.paused && q.needs_attention() && q.error.contains("FFmpeg"));
}

#[test]
fn recording_without_ffmpeg_shows_setup_action_and_keeps_waiting_plan() {
    isolated_app(|mut app, _| {
        app.video_tools = video_tools::VideoTools::missing_for_test();
        app.export_panel.recordings = RecordingQueue::default();
        app.ask_recording(RecordingSource::Twitch("384901726513".into()), "test".into(), None);
        let dialog = app.recording_dlg.take().unwrap();
        app.queue_recording(&dialog, None).unwrap();
        let queue = &app.export_panel.recordings;
        assert!(app.export_panel.open && queue.paused && queue.waiting.len() == 1);
        assert!(matches!(app.toast.as_ref().and_then(|t| t.action.as_ref()), Some(ToastAction::VideoTools)));
        assert!(!app.eng.is_busy());
    });
}

#[test]
fn missing_tools_hold_the_recording_and_show_how_to_continue() {
    let mut q = RecordingQueue::default();
    assert!(!q.wait_for_video_tools());
    q.enqueue(plan("12345")).unwrap();
    assert!(q.wait_for_video_tools());
    assert!(q.paused && q.needs_attention() && !q.work_pending());
    assert!(q.error.contains("FFmpeg"));
    assert_eq!(q.active(), 1);
    q.interrupted = Some(plan("98765"));
    q.error = "pending recovery".into();
    assert!(!q.wait_for_video_tools());
    assert_eq!(q.error, "pending recovery");
}

fn engine(cfg: store::Config) -> (Engine, Receiver<Event>) {
    let (tx, rx) = crossbeam_channel::unbounded();
    (
        Engine::new(
            Arc::new(Mutex::new(store::Store {
                cfg,
                clips: Vec::new(),
            })),
            tx,
        ),
        rx,
    )
}
fn pretend_running(q: &mut RecordingQueue) -> crossbeam_channel::Sender<ClipReport> {
    let (send, result) = crossbeam_channel::bounded(1);
    let plan = q.waiting.pop_front().unwrap();
    q.running = Some(Running {
        plan,
        result,
        stop: false,
    });
    send
}

#[test]
fn unsaved_work_stays_protected_even_when_paused() {
    let mut q = RecordingQueue::default();
    q.enqueue(plan("6570")).unwrap();
    q.pause_after_current();
    assert_eq!(q.next_hint(false).matches('→').count(), 2);
    assert!(!q.next_hint(true).contains('→'));
    q.warning = "Not saved".into();
    assert!(q.blocks_exit() && q.needs_attention());
    q.remove(0);
    assert!(!q.blocks_exit());
}

#[test]
fn same_source_once_reorder_pause_and_remove() {
    let mut q = RecordingQueue::default();
    assert!(!q.visible());
    q.enqueue(plan("6570")).unwrap();
    q.enqueue(plan("6571")).unwrap();
    q.enqueue(plan("6572")).unwrap();
    assert!(q.enqueue(plan("6570")).is_err());
    assert_eq!(q.active(), 3);
    q.move_to(1, 0);
    q.move_to(0, usize::MAX);
    assert_eq!(q.waiting[0].title(), "6571");
    assert!(q.blocks_exit());
    q.pause_after_current();
    assert!(!q.blocks_exit());
    let (e, _rx) = engine(Default::default());
    assert!(q.tick(&e, true).is_none());
    assert!(q.running.is_none());
    for _ in 0..3 {
        q.remove(0);
    }
    assert!(!q.visible() && !q.paused);
    q.enqueue(plan("6570")).unwrap();
    assert!(q.tick(&e, false).is_none());
    assert!(q.running.is_none());
}

#[test]
fn receipt_only_advances_owner_and_stop_pauses_the_rest() {
    let mut q = RecordingQueue::default();
    let (e, _rx) = engine(Default::default());
    q.enqueue(plan("901")).unwrap();
    q.enqueue(plan("902")).unwrap();
    let send = pretend_running(&mut q);
    assert!(!e.is_busy() && q.tick(&e, true).is_none());
    assert!(q.enqueue(plan("901")).is_err());
    let report = ClipReport {
        destination: Destination::Clips,
        saved: 2,
        planned: Some(5),
        outcome: Outcome::Stopped,
    };
    send.send(report).unwrap();
    assert_eq!(q.tick(&e, true).unwrap().outcome, Outcome::Stopped);
    assert!(q.paused && q.needs_attention());
    assert_eq!(q.history[0].saved, 2);
    assert!(q.tick(&e, true).is_none());
    assert_eq!(q.waiting[0].title(), "902");
    assert!(!q.blocks_exit());
    q.retry(Some(0)).unwrap();
    assert!(q.paused && q.history.is_empty());
    assert_eq!(q.waiting[1].title(), "901");
}

#[test]
fn failure_and_a_lost_channel_leave_the_next_job_eligible() {
    let (e, _rx) = engine(Default::default());
    for disconnect in [true, false] {
        let mut q = RecordingQueue::default();
        q.enqueue(plan("100")).unwrap();
        q.enqueue(plan("101")).unwrap();
        let send = pretend_running(&mut q);
        if !disconnect {
            send.send(
                q.running
                    .as_ref()
                    .unwrap()
                    .plan
                    .empty_report("no file".into()),
            )
            .unwrap();
        }
        drop(send);
        let receipt = q.tick(&e, true).unwrap();
        assert!(matches!(receipt.outcome, Outcome::Failed(_)));
        assert!(q.needs_attention() && !q.paused && q.running.is_none());
        assert_eq!(q.waiting[0].title(), "101");
        q.retry(Some(0)).unwrap();
        assert_eq!(q.active(), 2);
        assert!(q.history.is_empty());
    }
}

#[cfg(windows)]
#[test]
fn gate31_lost_checkpoint_must_not_silently_restart_a_recording() {
    let mut q = RecordingQueue::default();
    q.enqueue(plan("394831010001")).unwrap();
    q.interrupted = Some(plan("394831010002"));
    q.paused = true;
    // The user clicked Continue, but the checkpoint has gone missing.
    assert!(q.retry(None).is_err());
    assert!(q.paused && q.interrupted.is_some());
    assert_eq!(q.waiting.len(), 1);
    // On the next click the UI explicitly offers to start over.
    q.retry(None).unwrap();
    assert_eq!(q.waiting[0].title(), "394831010002");
    assert_eq!(q.waiting.len(), 2);
}

#[test]
fn restart_requires_an_explicit_choice_and_retains_order() {
    let root = store::tmp_dir().join(format!("recording-list-{:016x}", rand::random::<u64>()));
    fs::create_dir_all(&root).unwrap();
    let path = root.join("jobs.bin");
    let mut q = RecordingQueue::load(path.clone());
    for i in 0..4 {
        q.enqueue(plan(&(856541230 + i).to_string())).unwrap();
    }
    let _send = pretend_running(&mut q);
    q.move_to(1, 2);
    assert!(q.warning.is_empty(), "{}", q.warning);
    let (e, _rx) = engine(Default::default());
    let mut after = RecordingQueue::load(path.clone());
    assert!(after.paused && after.tick(&e, true).is_none() && !after.blocks_exit());
    assert_eq!(after.interrupted.as_ref().unwrap().title(), "856541230");
    assert_eq!(after.active(), 4);
    assert_eq!(after.waiting[1].title(), "856541233");
    assert!(after.enqueue(plan("856541230")).is_err());
    after.retry(None).unwrap();
    assert!(after.interrupted.is_none() && !after.paused);
    assert_eq!(after.waiting.front().unwrap().title(), "856541230");
    let waiting = RecordingQueue::load(path.clone());
    assert!(waiting.paused && waiting.interrupted.is_none());
    assert_eq!(waiting.active(), 4);
    fs::remove_file(path).unwrap();
    fs::remove_dir(root).unwrap();
}

#[test]
fn job_keeps_only_the_intended_snapshot_and_never_uses_a_url_as_title() {
    let cfg = store::Config {
        out_dir: "sensitive_dest".into(),
        ..Default::default()
    };
    let p = RecordingPlan::new(
        RecordingSource::Twitch("34567".into()),
        "https://example.invalid/?access=unlisted",
        &cfg,
        Some(12),
        Some(2),
        None,
        false,
    )
    .unwrap();
    assert!(p.split());
    let s = serde_json::to_string(&p).unwrap();
    assert!(!s.contains("sensitive_dest") && !s.contains("unlisted"));
    assert!(
        RecordingPlan::new(
            RecordingSource::Twitch("34567".into()),
            "",
            &cfg,
            Some(0),
            None,
            None,
            false
        )
        .is_err()
    );
    assert!(
        RecordingPlan::new(
            RecordingSource::Twitch("34567".into()),
            "",
            &cfg,
            None,
            Some(4096),
            None,
            false
        )
        .is_err()
    );
}

#[test]
#[ignore = "Requires isolated FC_PROFILE_DIR and a short local FC_TEST_QUEUE_VIDEO with audio"]
fn native_three_local_jobs_survive_missing_middle_source() {
    let profile = PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated profile"));
    assert!(profile.is_absolute() && profile == store::app_dir());
    let input = PathBuf::from(std::env::var_os("FC_TEST_QUEUE_VIDEO").unwrap());
    let root = profile.join(format!("queue-{:016x}", rand::random::<u64>()));
    fs::create_dir(&root).unwrap();
    let journal = root.join("queue.bin");
    let cfg = store::Config {
        out_dir: root.to_string_lossy().into_owned(),
        format: "horizontal".into(),
        use_audio: true,
        neural_enabled: false,
        neural_cpu: true,
        gpu_encode: false,
        rate_clips: false,
        vod_top: 1,
        ..Default::default()
    };
    let (e, rx) = engine(cfg.clone());
    let mut q = RecordingQueue::load(journal.clone());
    for name in ["Первый", "Пропавший", "Последний"] {
        let path = root.join(format!("{name}.mp4"));
        fs::copy(&input, &path).unwrap();
        q.enqueue(
            RecordingPlan::new(
                RecordingSource::FileOrUrl(path.to_string_lossy().into_owned()),
                name,
                &cfg,
                Some(3),
                None,
                None,
                false,
            )
            .unwrap(),
        )
        .unwrap();
    }
    assert_eq!(q.local_files().count(), 3);
    fs::remove_file(root.join("Пропавший.mp4")).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    let mut receipts = Vec::new();
    while q.active() > 0 || e.is_busy() {
        assert!(std::time::Instant::now() < deadline, "{}", q.summary());
        if let Some(report) = q.tick(&e, true) {
            eprintln!("{:?} {}", report, q.history[0].plan.title());
            receipts.push(report);
        }
        for msg in rx.try_iter() {
            assert!(!matches!(msg, Event::ClipJobFinished(_)));
        }
        std::thread::sleep(std::time::Duration::from_millis(12));
    }
    assert_eq!(receipts.len(), 3);
    assert!(matches!(receipts[1].outcome, Outcome::Failed(_)));
    for i in [0, 2] {
        assert_eq!(receipts[i].outcome, Outcome::Complete);
        assert!(receipts[i].saved > 0);
    }
    assert_eq!(q.history[0].plan.title(), "Последний");
    assert!(q.warning.is_empty(), "{}", q.warning);
    assert!(!RecordingQueue::load(journal).visible());
}

#[test]
#[ignore = "Uses a disposable FC_TEST profile, FFmpeg and two local video fixtures"]
fn minimized_native_window_keeps_analyzing_and_starts_the_next_job_without_ui() {
    drive_two_local_jobs(false);
}

#[test]
#[ignore = "Uses a disposable FC_TEST profile, FFmpeg and two local video fixtures"]
fn tray_drains_both_recordings_without_running_the_ui_or_cancelling_the_engine() {
    drive_two_local_jobs(true);
}

fn drive_two_local_jobs(tray: bool) {
    let dir = PathBuf::from(std::env::var_os("FC_TEST").expect("isolated test mode"));
    assert!(dir.is_absolute() && store::app_dir() == dir.join("profile"));
    assert!(!store::app_dir().join("config.json").exists());
    let ctx = egui::Context::default();
    let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while !app.video_tools.available() {
        ctx.run_ui(Default::default(), |ui| app.video_tools_tick(ui, 0.))
            .textures_delta
            .clear();
        assert!(std::time::Instant::now() < limit && !app.video_tools.missing());
        std::thread::sleep(std::time::Duration::from_millis(12));
    }
    let cfg = store::Config {
        out_dir: store::app_dir().join("films").to_string_lossy().to_string(),
        format: "horizontal".into(),
        use_audio: true,
        neural_enabled: false,
        gpu_encode: false,
        rate_clips: false,
        smart_selection: false,
        min_score: 0,
        pre: 3,
        post: 6,
        vod_top: 2,
        ..Default::default()
    };
    app.store.lock().unwrap().cfg = cfg.clone();
    for (name, file, seconds) in [
        ("Голоса", "FC_TEST_BATCH_VIDEO", None),
        ("Нарезка", "FC_TEST_QUEUE_VIDEO", Some(3)),
    ] {
        let src = RecordingSource::FileOrUrl(std::env::var(file).unwrap());
        let plan = RecordingPlan::new(src, name, &cfg, seconds, None, None, false).unwrap();
        app.export_panel.recordings.enqueue(plan).unwrap();
    }
    let mut input = egui::RawInput::default();
    input
        .viewports
        .get_mut(&egui::ViewportId::ROOT)
        .unwrap()
        .minimized = Some(true);
    if tray {
        assert_eq!(app.tray_status(), crate::tray::Status::Running(crate::tray::Task::Recording));
        app.enter_tray(&ctx);
    }
    while app.export_panel.recordings.active() > 0 || app.eng.is_busy() {
        assert!(
            std::time::Instant::now() < limit,
            "{}",
            app.export_panel.recordings.summary()
        );
        let _ = ctx.run_logic(&input, |c| {
            assert_eq!(c.input(|i| i.viewport().visible()), Some(false));
            if tray {
                let status = app.tray_tick(c);
                assert_ne!(status, crate::tray::Status::Attention, "{}", app.status);
                assert!(!app.closing_after_jobs());
                assert!(!app.eng.stopped());
            } else {
                app.background_jobs(c);
            }
        });
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    let q = &app.export_panel.recordings;
    for r in &q.history {
        eprintln!("{} saved={} issue={:?}", r.plan.title(), r.saved, r.issue);
    }
    assert_eq!(q.history.len(), 2);
    assert_eq!(q.history[0].plan.title(), "Нарезка");
    assert_eq!(q.history[0].saved, 2);
    assert!(!q.needs_attention() && !q.blocks_exit());
    assert_eq!(
        app.rx
            .try_iter()
            .filter(|e| matches!(e, Event::ClipJobFinished(_)))
            .count(),
        if tray { 0 } else { 2 }
    );
    if tray {
        // Video receipts can arrive before title recognition or scoring has
        // saved its result. These are workers too, not a reason to exit early.
        let mut last = None;
        loop {
            let status = app.tray_tick(&ctx);
            if last != Some(status) {
                eprintln!("after video: {status:?} titles={} ratings={} editor={:?} activity={}",
                    app.eng.titles_running(), app.eng.reviews.snapshot().running,
                    app.editor.tray_task(), app.activity.active());
                last = Some(status);
            }
            if status == crate::tray::Status::Idle { break; }
            assert_eq!(status, crate::tray::Status::Running(crate::tray::Task::Analysis));
            assert!(app.eng.titles_running() || app.eng.reviews.snapshot().running
                || app.tray_status() == crate::tray::Status::Idle);
            assert!(std::time::Instant::now() < limit, "analysis did not finish");
            std::thread::sleep(std::time::Duration::from_millis(45));
        }
        assert!(!app.eng.titles_running() && !app.eng.reviews.snapshot().running);
        app.leave_tray(&ctx, true);
        assert!(app.export_panel.open && !app.closing_after_jobs());
    }
    app.begin_exit();
    app.eng.stop_all();
}

#[test]
#[ignore = "Requires a fresh FC_TEST/profile, FFmpeg and local FC_TEST_BATCH_VIDEO / FC_TEST_QUEUE_VIDEO"]
fn gate31_add_while_running() {
    use std::collections::HashSet;
    use std::time::{Duration, Instant};

    let dir = PathBuf::from(std::env::var_os("FC_TEST").expect("isolated test mode"));
    let profile = dir.join("profile");
    assert!(dir.is_absolute() && store::app_dir() == profile);
    assert!(!profile.join("config.json").exists());
    let fixture = |key: &str| {
        let file = std::env::var(key).unwrap();
        let path = Path::new(&file);
        assert!(path.is_absolute() && path.is_file(), "{key}: {file}");
        let version = store::RecordingVersion::capture(&file).unwrap();
        (file, version)
    };
    let (first, original) = fixture("FC_TEST_BATCH_VIDEO");
    let (second, other) = fixture("FC_TEST_QUEUE_VIDEO");
    assert_ne!(original, other);

    let ctx = egui::Context::default();
    let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
    let limit = Instant::now() + Duration::from_secs(120);
    while !app.video_tools.available() {
        ctx.run_ui(Default::default(), |ui| app.video_tools_tick(ui, 0.))
            .textures_delta
            .clear();
        assert!(Instant::now() < limit && !app.video_tools.missing());
        std::thread::sleep(Duration::from_millis(12));
    }
    assert!(!app.export_panel.recordings.visible());
    assert!(app.store.lock().unwrap().clips.is_empty());
    app.store.lock().unwrap().cfg = store::Config {
        out_dir: profile.join("films").to_string_lossy().into_owned(),
        format: "horizontal".into(),
        use_audio: true,
        neural_enabled: false,
        gpu_encode: false,
        rate_clips: false,
        speech_title: false,
        smart_selection: false,
        min_score: 0,
        pre: 3,
        post: 6,
        vod_top: 2,
        ..Default::default()
    };

    app.ask_recording(
        RecordingSource::FileOrUrl(first.clone()),
        "Голоса".into(),
        None,
    );
    app.recording_dlg.as_mut().unwrap().mode = 0;
    while app.recording_dlg.as_ref().unwrap().probe.is_some() {
        assert!(Instant::now() < limit, "first recording metadata");
        app.events(app.now());
        std::thread::sleep(Duration::from_millis(12));
    }
    let dialog = app.recording_dlg.take().unwrap();
    app.queue_recording(&dialog, dialog.analysis_track())
        .unwrap();
    let running = app
        .export_panel
        .recordings
        .running
        .as_ref()
        .expect("first job");
    assert_eq!(running.plan.local_file(), Some(first.as_str()));
    assert!(!running.plan.split() && app.eng.is_busy());
    let first_result = running.result.clone();

    app.ask_recording(
        RecordingSource::FileOrUrl(second.clone()),
        "Нарезка".into(),
        None,
    );
    let dialog = app.recording_dlg.as_mut().unwrap();
    dialog.mode = 1;
    dialog.seconds = 3;
    // Click the actual modal action. A visible but disabled button must fail too.
    let frame = |app: &mut App, events| {
        let pal = app.pal;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1024., 640.),
            )),
            focused: true,
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| app.recording_window(ui, &pal))
            .textures_delta
            .clear();
    };
    frame(&mut app, vec![]);
    frame(&mut app, vec![]);
    let pos = w::test_button_rect(&ctx, "В очередь")
        .expect("queue action")
        .center();
    frame(&mut app, vec![egui::Event::PointerMoved(pos)]);
    for pressed in [true, false] {
        assert!(
            app.eng.is_busy() && first_result.is_empty(),
            "first job already finished"
        );
        frame(
            &mut app,
            vec![egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: Default::default(),
            }],
        );
    }
    assert!(
        app.recording_dlg.is_none(),
        "queue action did not submit the dialog"
    );
    let q = &app.export_panel.recordings;
    let running = q.running.as_ref().expect("first job was displaced");
    assert!(running.result.same_channel(&first_result));
    assert!(!running.stop && !app.eng.stopped() && !q.paused);
    assert_eq!(q.active(), 2);
    assert!(q.history.is_empty() && q.waiting.len() == 1 && q.waiting[0].split());
    assert_eq!(q.waiting[0].local_file(), Some(second.as_str()));

    let mut saved = Vec::new();
    while app.export_panel.recordings.active() > 0 || app.eng.is_busy() {
        assert!(
            Instant::now() < limit,
            "{}",
            app.export_panel.recordings.summary()
        );
        if let Some(report) = app.poll_recording_queue() {
            let q = &app.export_panel.recordings;
            let expected = [first.as_str(), second.as_str()][saved.len()];
            assert_eq!(q.history[0].plan.local_file(), Some(expected));
            assert_eq!(report.outcome, Outcome::Complete, "{report:?}");
            assert_eq!(report.destination, Destination::Video);
            assert_eq!(q.history[0].saved, report.saved);
            if saved.is_empty() {
                assert_eq!(report.planned, None);
                assert_eq!(q.waiting.len(), 1);
            } else {
                assert_eq!((report.planned, report.saved), (Some(2), 2));
            }
            saved.push(report.saved);
        }
        std::thread::sleep(Duration::from_millis(12));
    }
    let q = &app.export_panel.recordings;
    assert_eq!((saved.len(), q.history.len()), (2, 2));
    assert!(!q.needs_attention() && !q.blocks_exit() && !app.eng.stopped());
    let mut added = 0;
    for event in app.rx.try_iter() {
        match event {
            Event::ClipAdded => added += 1,
            Event::ClipJobFinished(_) => panic!("duplicate completion outside the recording queue"),
            _ => {}
        }
    }
    {
        let store = app.store.lock().unwrap();
        let mut ids = HashSet::new();
        let mut paths = HashSet::new();
        let mut moments = HashSet::new();
        let mut offsets = Vec::new();
        assert_eq!(added, store.clips.len());
        assert_eq!(store.clips.len(), saved[0] + saved[1]);
        for clip in &store.clips {
            assert!(ids.insert(&clip.id) && paths.insert(&clip.src));
            assert!(clip.intact_outputs(), "missing output: {}", clip.src);
            let source = clip.rest["source_path"].as_str().unwrap();
            if clip.is_slice() {
                assert_eq!(source, second);
                offsets.push(clip.rest["source_offset"].as_f64().unwrap());
            } else {
                assert_eq!(source, first);
                assert!(moments.insert(clip.rest["moment_offset"].as_u64().unwrap()));
            }
        }
        // A flat fixture can legitimately have no highlights. Every reported
        // highlight still needs its own catalog entry and intact output.
        assert_eq!(moments.len(), saved[0]);
        offsets.sort_by(f64::total_cmp);
        assert_eq!(offsets, [0., 3.]);
    }
    original.verify(&first).unwrap();
    other.verify(&second).unwrap();
    app.begin_exit();
    app.eng.stop_all();
}

#[test]
fn gate31_queue_parser_accepts_recordings_without_subscribing_or_searching() {
    assert!(matches!(
        video::queue_source("twitch.tv/videos/987654321"),
        Ok(RecordingSource::Twitch(id)) if id == "987654321"
    ));
    #[cfg(not(fc_creator))]
    assert!(matches!(
        video::queue_source("https://youtu.be/ABCD1234xyz?t=2"),
        Ok(RecordingSource::YouTube(url)) if url == "https://www.youtube.com/watch?v=ABCD1234xyz"
    ));
    for input in [
        "",
        "какой-то эфир",
        "https://twitch.tv/somecreator",
        r"C:\does-not-exist\gone.mp4",
        "https://t.me/never/open",
        "ftp://example.org/video.mp4",
    ] {
        assert!(video::queue_source(input).is_err(), "{input}");
    }
}

#[test]
#[ignore = "Uses an isolated FC_TEST profile and FC_TEST_QUEUE_VIDEO"]
fn gate31_recording_picker_preserves_pause_and_returns_to_queue() {
    let dir = PathBuf::from(std::env::var_os("FC_TEST").expect("isolated test mode"));
    assert!(dir.is_absolute() && store::app_dir() == dir.join("profile"));
    let file = std::env::var("FC_TEST_QUEUE_VIDEO").unwrap();
    assert!(Path::new(&file).is_file());
    let ctx = egui::Context::default();
    let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
    let tab = app.tab;
    let q = &mut app.export_panel.recordings;
    assert!(!q.visible());
    app.export_panel.focus_recordings();
    let frame = |app: &mut App, events| {
        let pal = app.pal;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(880., 560.),
            )),
            focused: true,
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            app.recording_window(ui, &pal);
            assert!(!app.export_panel.show(&ctx, &pal, &app.eng.exports));
            app.handle_recording_picker();
        })
        .textures_delta
        .clear();
    };
    let click = |app: &mut App, name: &str| {
        for _ in 0..4 {
            frame(app, vec![]);
        }
        let pos = w::test_button_rect(&ctx, name)
            .unwrap_or_else(|| panic!("missing {name}"))
            .center();
        frame(app, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                app,
                vec![egui::Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: Default::default(),
                }],
            );
        }
    };
    click(&mut app, "Добавить запись");
    assert!(app.export_panel.recordings.picker.is_some());
    click(&mut app, "Свернуть");
    assert!(app.export_panel.recordings.picker.is_none() && app.export_panel.open);
    let q = &mut app.export_panel.recordings;
    q.enqueue(plan("394831010765")).unwrap();
    q.pause_after_current();
    for confirm in [false, true] {
        click(&mut app, "Добавить запись");
        frame(&mut app, vec![]);
        frame(&mut app, vec![egui::Event::Paste(format!("\"{file}\""))]);
        click(&mut app, "Далее");
        let d = app
            .recording_dlg
            .as_mut()
            .expect("pasted a local recording");
        assert!(d.from_queue && d.mode == 0 && !app.export_panel.open);
        d.mode = 1;
        click(
            &mut app,
            if confirm {
                "В очередь"
            } else {
                "Отмена"
            },
        );
        assert!(app.recording_dlg.is_none() && app.export_panel.open);
        assert!(app.export_panel.recordings.paused);
        assert_eq!(
            app.export_panel.recordings.active(),
            1 + usize::from(confirm)
        );
        assert_eq!(app.tab, tab);
    }
    let q = &app.export_panel.recordings;
    assert_eq!(q.waiting[0].title(), "394831010765");
    assert_eq!(q.waiting[1].local_file(), Some(file.as_str()));
    assert!(q.running.is_none());
}
