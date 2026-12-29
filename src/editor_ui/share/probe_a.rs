//! Offline regression scenarios. UI tests use in-memory creators only. The
//! queue test gets its own child process, empty profile and synthetic MP4.
use super::*;
use super::{accounts::Label, form::Creator, outbox::Outbox, panel::Section, schedule::When};

fn scheduled(clock: &str) -> When {
    let date = chrono::Local::now().date_naive() + chrono::Days::new(7);
    When {
        date: date.format("%d.%m.%Y").to_string(),
        clock: clock.into(),
        later: true,
    }
}

fn accounts_for(clip: &Clip) -> [Section; 2] {
    Platform::ALL.map(|site| {
        let mut section = Section::new(site, clip, Platform::YouTube);
        section.direct = true;
        let yt = site == Platform::YouTube;
        for i in 0..2 {
            // Equal stable IDs across sites and equal display names within
            // each site must not alias account data or time overrides.
            let name = "Канал QA".to_string();
            let id = format!("offline-{i}");
            let key = section.add(Label {
                site,
                id: id.clone(),
                name: name.clone(),
            });
            let row = &mut section.targets[key];
            let visibility = if yt { "private" } else { "SELF_ONLY" };
            row.form.select(Some(Creator {
                id,
                name,
                max_seconds: 180,
                allowed: [true; 3],
                privacy: vec![visibility.into()],
            }));
            row.checked = true;
            row.form.controls.privacy = visibility.into();
            row.form.controls.for_kids = yt.then_some(false);
            row.form.controls.accepted = true;
        }
        section.select_editor();
        section
    })
}

#[test]
fn editing_and_discarding_an_account_time_preserves_the_shared_schedule() {
    let mut sections = accounts_for(&Clip::default());
    let mut common = When::default();
    let row = &mut sections[0].targets[1];
    row.toggle_time(&common);
    assert_eq!(row.when(&common).due(0), Ok(None));
    row.toggle_time(&common);
    assert!(row.editing_time.is_none() && row.own_time.is_none());
    common = scheduled("15:15");
    row.toggle_time(&common);
    row.apply_time(&common, 0).unwrap();
    assert!(
        row.own_time.is_none(),
        "unchanged times must keep following the common time"
    );

    row.toggle_time(&common);
    row.editing_time.as_mut().unwrap().clock = "25:61".into();
    assert!(row.apply_time(&common, 0).is_err());
    assert_eq!(row.when(&common), &common);
    row.editing_time.as_mut().unwrap().clock = "11:00".into();
    row.apply_time(&common, 0).unwrap();
    common.clock = "16:30".into();
    for (i, section) in sections.iter().enumerate() {
        for (j, t) in section.targets.iter().enumerate() {
            let expected = if (i, j) == (0, 1) { "11:00" } else { "16:30" };
            assert_eq!(t.when(&common).clock, expected);
        }
    }
}

fn dialog() -> Dialog {
    let clip = Clip {
        title: "Тест".into(),
        ..Default::default()
    };
    Dialog {
        sections: accounts_for(&clip),
        clip,
        project: None,
        edit: None,
        closed: false,
        preview: Default::default(),
        common: scheduled("15:15"),
        connect: None,
        notice: None,
        problem: None,
        confirming: false,
        return_to: None,
        accepted: false,
        sent: 0,
        media: None,
        export: None,
        preparing: None,
        connect_requested: None,
    }
}

#[test]
fn profile_failure_and_deselection_leave_the_other_profiles_editable() {
    let mut d = dialog();
    let ctx = egui::Context::default();
    let (a, rx) = crossbeam_channel::bounded(1);
    let (b, ry) = crossbeam_channel::bounded(1);
    d.sections[0].targets[0].form.select(None);
    d.sections[0].targets[0].loading = Some(rx);
    d.sections[0].targets[1].loading = Some(ry);
    assert!(d.busy());
    let other = d.sections[1].targets[0].form.clone();
    a.send(Err("Нет связи".into())).unwrap();
    d.sections[0].targets[1].set_checked(false, &ctx);
    assert!(b.send(Ok(Creator::default())).is_err());
    d.tick(&ctx);
    assert!(!d.busy());
    assert_eq!(d.sections[0].targets[0].error.as_deref(), Some("Нет связи"));
    assert!(d.sections[0].targets[1].form.account.is_none());
    assert_eq!(d.sections[1].targets[0].form, other);
    assert_eq!(d.count(), 3);
    d.sections[0].targets[0].set_checked(false, &ctx);
    d.sections[0].select_editor();
    assert_eq!(d.sections[0].focus, None);
    assert_eq!(d.sections[1].focus, Some(0));
}

#[test]
fn disconnecting_one_of_two_like_named_channels_preserves_the_other_targets() {
    let mut d = dialog();
    let ctx = egui::Context::default();
    let names = d.sections[0].display_names();
    assert_ne!(names[0], names[1]);
    d.sections[0].targets[1].own_time = Some(scheduled("16:00"));
    let retained = d.sections[0].targets[1].form.clone();
    let other_site = d.sections[1].targets[0].form.clone();
    for outcome in [Err("Не удалось отключить профиль".to_owned()), Ok(())]
    {
        let failed = outcome.is_err();
        let (sender, receiver) = crossbeam_channel::bounded(1);
        d.sections[0].disconnecting = Some(("offline-0".into(), receiver));
        assert!(d.busy());
        sender.send(outcome).unwrap();
        d.tick(&ctx);
        assert!(!d.busy());
        assert_eq!(d.sections[0].error.is_some(), failed);
        assert_eq!(d.count(), if failed { 4 } else { 3 });
    }
    let section = &d.sections[0];
    assert_eq!(section.focus, Some(0));
    assert_eq!(section.targets[0].form, retained);
    assert_eq!(section.targets[0].when(&d.common).clock, "16:00");
    assert_eq!(d.sections[1].targets[0].form, other_site);
}

/// Locate controls by their actual painted label, without tying the test to a
/// specific window origin, font width, padding or internal widget ID.
pub(super) fn frame(
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    mut draw: impl FnMut(&mut Ui),
) -> Vec<(String, Rect)> {
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(1360., 860.));
    let input = egui::RawInput {
        screen_rect: Some(screen),
        events,
        focused: true,
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| draw(ui));
    output.textures_delta.clear();
    output
        .shapes
        .into_iter()
        .filter_map(|s| {
            let egui::Shape::Text(t) = s.shape else {
                return None;
            };
            let r = t.galley.rect.translate(t.pos.to_vec2());
            s.clip_rect
                .intersect(screen)
                .contains(r.center())
                .then(|| (t.galley.job.text.clone(), r))
        })
        .collect()
}

pub(super) fn press(ctx: &egui::Context, pos: Pos2, mut draw: impl FnMut(&mut Ui)) {
    for pressed in [true, false] {
        let events = vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ];
        frame(ctx, events, &mut draw);
    }
}

fn click(ctx: &egui::Context, label: &str, nth: usize, mut draw: impl FnMut(&mut Ui)) {
    for _ in 0..3 {
        frame(ctx, vec![], &mut draw);
    }
    let labels = frame(ctx, vec![], &mut draw);
    let (_, rect) = labels
        .iter()
        .filter(|(s, _)| s == label)
        .nth(nth)
        .unwrap_or_else(|| panic!("missing visible label {label:?} #{nth} in {labels:?}"));
    press(ctx, rect.center(), draw);
}

#[test]
fn clicking_row_time_in_the_real_dialog_only_edits_that_account() {
    let ctx = egui::Context::default();
    let p = w::palette("dark");
    w::setup_fonts(&ctx);
    w::apply_style(&ctx, &p);
    let mut d = dialog();
    let mut outbox = Outbox::default();
    let common = d.common.text();
    let select = |d: &mut Dialog, outbox: &mut Outbox, name: &str, nth| {
        click(&ctx, name, nth, |_| d.show(&ctx, &p, outbox));
    };
    select(&mut d, &mut outbox, &common, 1);
    assert!(d.sections[0].targets[0].editing_time.is_none());
    assert!(d.sections[0].targets[1].editing_time.is_some());
    assert_eq!(d.sections[0].focus, Some(1));
    let target = &mut d.sections[0].targets[1];
    let draft = target.editing_time.as_mut().unwrap();
    draft.clock = "18:45".into();
    let preview = draft.text();
    let visible = frame(&ctx, vec![], |_| d.show(&ctx, &p, &mut outbox));
    assert!(visible.iter().any(|(s, _)| s == &preview));
    assert!(visible.iter().any(|(s, _)| s.contains("не сохранено")));
    assert!(d.sections[0].targets[1].time_actions_visible);
    assert_eq!(d.sections[0].targets[1].when(&d.common).text(), common);
    select(&mut d, &mut outbox, "Сейчас", 0);
    assert_eq!(d.sections[0].targets[1].when(&d.common).due(0), Ok(None));
    assert_eq!(d.sections[0].targets[0].when(&d.common).text(), common);
    assert_eq!(d.sections[1].targets[1].when(&d.common).text(), common);
    select(&mut d, &mut outbox, "Сейчас", 0);
    select(&mut d, &mut outbox, "Как у всех", 0);
    assert!(d.sections[0].targets[1].own_time.is_none());
    assert_eq!(d.count(), 4);
    assert!(!d.closed && !d.busy() && !d.confirming);
    d.sections[0].targets[1].set_checked(false, &ctx);
    select(&mut d, &mut outbox, &common, 1);
    assert_eq!(d.count(), 3);
    assert!(d.sections[0].targets[1].editing_time.is_some());
    select(&mut d, &mut outbox, "Отмена", 0);
    assert!(d.sections[0].targets[1].editing_time.is_none());
    assert!(d.sections[0].targets[1].own_time.is_none());
    assert_eq!(d.count(), 3);
    select(&mut d, &mut outbox, &common, 0);
    select(&mut d, &mut outbox, "YouTube Shorts", 0);
    assert!(!d.sections[0].expanded);
    assert!(
        d.sections[0]
            .targets
            .iter()
            .all(|t| t.editing_time.is_none())
    );
}

#[cfg(windows)]
fn exercise_entry_points(ed: &mut EditorUi, path: &str, p: &Pal) -> Box<Dialog> {
    let source = PreparedMedia::read(path, true, &AtomicBool::new(false)).unwrap();
    ed.active_source = Some(source.source().clone());
    ed.e = source.opened;
    ed.e.output.format = store::ExportFormat::Mkv;
    ed.store.lock().unwrap().cfg.gpu_encode = false;
    let draft = Clip {
        id: "saved-project".into(),
        source: "Файл".into(),
        src: path.into(),
        files: vec![path.into()],
        ..Default::default()
    };
    ed.drafts.insert(
        draft.id.clone(),
        Draft {
            recording: Some(draft.clone()),
            source: ed.active_source.clone(),
            edit: ed.e.clone(),
            desc: "Сохранённый проект".into(),
            baseline: String::new(),
            position: 0.,
            sub_per: 2,
        },
    );
    ed.clip = Some(Clip {
        id: "open-project".into(),
        ..draft.clone()
    });
    ed.desc = "Открытый проект".into();
    let ctx = ed.ctx.clone();
    let base = Rect::from_min_size(pos2(80., 50.), vec2(430., 180.));
    let open = |ed: &mut EditorUi, clip: &Clip, card: bool| {
        let mut draw = |ui: &mut Ui| {
            ed.library_share_button(ui, p, clip, 0, base, card);
        };
        for _ in 0..3 {
            frame(&ctx, vec![], &mut draw);
        }
        let pos = if card {
            base.right_top() + vec2(-26., 26.)
        } else {
            base.right_center() - vec2(14., 0.)
        };
        press(&ctx, pos, &mut draw);
        assert!(!egui::Popup::is_any_open(&ctx));
    };
    let check_draft = |ed: &mut EditorUi, id: &str, description: &str| {
        assert!(ed.export_check.is_none(), "must not open an export modal");
        let dialog = ed.share.dialog.take().expect("one press opens Share");
        assert!(dialog.sections[1].expanded && !dialog.sections[0].expanded);
        assert!(!dialog.confirming);
        let export = dialog.export.as_ref().expect("draft has embedded export");
        let request = &export.preflight.request;
        assert!(!request.paired);
        assert_eq!(request.clip.id, id);
        assert_eq!(request.description, description);
        assert_eq!(request.edit.output.format, store::ExportFormat::Mp4);
    };
    open(ed, &draft, false);
    check_draft(ed, &draft.id, "Сохранённый проект");

    // Click the actual toolbar arrow rather than invoking the request directly.
    let mut draw = |ui: &mut Ui| ed.editor_share_button(ui, p);
    frame(&ctx, vec![], &mut draw);
    let arrow = w::test_button_rect(&ctx, crate::t("Поделиться клипом")).unwrap();
    press(&ctx, arrow.center(), &mut draw);
    assert!(!egui::Popup::is_any_open(&ctx));
    check_draft(ed, "open-project", "Открытый проект");
    assert_eq!(ed.e.output.format, store::ExportFormat::Mkv);

    let mut ready = Clip {
        id: "rendered".into(),
        source: "Редактор".into(),
        title: "Тест".into(),
        files: vec![path.into()],
        ..Default::default()
    };
    ready
        .rest
        .insert("project_id".into(), draft.id.clone().into());
    ed.store.lock().unwrap().clips.push(ready.clone());
    ed.last_saved = Some(path.into());
    ed.saved_ok = true;
    ed.draft_last = draft_stamp(&ed.e, &ed.desc);
    assert_eq!(ed.ready_in_editor().unwrap().id, ready.id);
    ed.export_error = Some(ExportProblem {
        clip_id: draft.id.clone(),
        detail: "Другой проект не экспортирован".into(),
        pending_output: None,
        registration_failed: false,
    });
    assert_eq!(
        ed.ready_in_editor()
            .expect("unrelated failure blocked a ready clip")
            .id,
        ready.id
    );
    ed.export_error.as_mut().unwrap().clip_id = "open-project".into();
    assert!(
        ed.ready_in_editor().is_none(),
        "failed export of this project must block reuse"
    );
    ed.export_error = None;
    ed.desc.push('!');
    assert!(
        ed.ready_in_editor().is_none(),
        "unsaved changes must never share the previous export"
    );
    open(ed, &ready, true);
    assert!(ed.export_check.is_none());
    let mut d = ed
        .share
        .dialog
        .take()
        .expect("finished clip must open preview");
    assert_eq!(d.clip.id, ready.id);
    assert_eq!(d.project.as_ref().unwrap().id, draft.id);
    assert!(d.export.is_none(), "ready MP4 must not be re-exported");
    assert!(d.sections[1].expanded && !d.sections[0].expanded);
    assert_eq!(d.count(), 0);
    let deadline = Instant::now() + Duration::from_secs(20);
    while !d.preview.ready() {
        d.tick(&ctx);
        assert!(d.problem.is_none(), "preview failed: {:?}", d.problem);
        assert!(
            Instant::now() < deadline,
            "timed out waiting for a real preview frame"
        );
        std::thread::park_timeout(Duration::from_millis(10));
    }
    d
}

#[cfg(windows)]
fn exercise_playback(d: &mut Dialog, ctx: &egui::Context, p: &Pal, q: &mut Outbox) {
    let wait = |d: &mut Dialog, q: &mut Outbox, done: fn(&Dialog) -> bool| {
        let deadline = Instant::now() + Duration::from_secs(12);
        while !done(d) {
            let player = &d.preview.player;
            assert!(
                (player.playing || player.pending_frame()) && Instant::now() < deadline,
                "preview stalled at {} s, ended={}",
                player.pos,
                player.ended
            );
            std::thread::park_timeout(Duration::from_millis(12));
            frame(ctx, vec![], |_| d.show(ctx, p, q));
        }
    };
    for _ in 0..3 {
        frame(ctx, vec![], |_| d.show(ctx, p, q));
    }
    let (play, slider) = d.preview.test_controls.unwrap();
    press(ctx, play.center(), |_| d.show(ctx, p, q));
    wait(d, q, |d| d.preview.player.pos >= 0.15);
    assert!(d.preview.player.playing);

    // Picking the current frame should pause, painting the clock must not.
    let pick = w::test_button_rect(ctx, crate::t("Кадр на обложку")).unwrap();
    press(ctx, pick.center(), |_| d.show(ctx, p, q));
    let cover = d.preview.cover.as_ref().unwrap().ms;
    assert!(cover > 0 && !d.preview.player.playing);
    press(ctx, slider.center(), |_| d.show(ctx, p, q));
    wait(d, q, |d| d.preview.ready());
    assert!((0.9..1.1).contains(&d.preview.player.pos));
    press(ctx, play.center(), |_| d.show(ctx, p, q));
    wait(d, q, |d| d.preview.player.ended);
    assert!(d.preview.player.pos > 1.8);

    // The same button restarts from the beginning and manually pauses again.
    press(ctx, play.center(), |_| d.show(ctx, p, q));
    assert!(d.preview.player.playing && d.preview.player.pos < 0.1);
    wait(d, q, |d| d.preview.player.pos >= 0.15);
    press(ctx, play.center(), |_| d.show(ctx, p, q));
    assert!(!d.preview.player.playing && !d.preview.player.ended);
    assert_eq!(d.preview.cover.as_ref().unwrap().ms, cover);
}

#[cfg(windows)]
fn submit_offline(ed: &mut EditorUi, profile: &Path, p: &Pal) {
    let path = profile.join("offline.mp4");
    let path = path.to_str().unwrap();
    crate::ff::ensure_ffmpeg(&|_| {}).unwrap();
    let movie = crate::ff::run(&[
        "-f",
        "lavfi",
        "-i",
        "color=c=blue:s=360x640:r=30:d=2",
        "-c:v",
        "libx264",
        path,
    ]);
    assert!(
        movie.status.success(),
        "{}",
        String::from_utf8_lossy(&movie.stderr)
    );
    let mut d = exercise_entry_points(ed, path, p);
    let ctx = &ed.ctx;
    let q = &mut ed.share.outbox;
    d.sections = accounts_for(&d.clip);
    exercise_playback(&mut d, ctx, p, q);
    // Two real JPEGs in this queue exceed the 64 KiB limit of the separate
    // account document. The queue must survive a restart at that size.
    let mut pattern = 42u32;
    let rgb = (0..360 * 640 * 3)
        .map(|_| {
            pattern = pattern.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (pattern >> 24) as u8
        })
        .collect::<Vec<_>>();
    let cover = media::Cover::new(360, 640, &rgb, 500).unwrap();
    assert!(cover.jpeg.len() > 65_536);
    d.preview.cover = Some(cover);
    d.common = scheduled("15:15");
    d.sections[0].targets[1].own_time = Some(scheduled("11:00"));
    d.sections[1].targets[0].form.controls.accepted = false;
    let common = d.common.due(0).unwrap().unwrap();
    let earlier = d.sections[0].targets[1]
        .when(&d.common)
        .due(0)
        .unwrap()
        .unwrap();
    assert!(earlier > auth::now() as i64 + 86400 && earlier < common);
    d.sections[1].expanded = false;
    // A changed but uncommitted time survives collapsing the section. The
    // footer returns to the exact row even if its committed value was "Now".
    d.sections[0].targets[1].own_time = Some(When::default());
    click(ctx, "Сейчас", 0, |_| d.show(ctx, p, q));
    d.sections[0].targets[1].editing_time = Some(scheduled("11:00"));
    let visible = frame(ctx, vec![], |_| d.show(ctx, p, q));
    assert!(
        visible
            .iter()
            .any(|(s, _)| s.contains("чтобы сохранить время"))
    );
    assert!(!visible.iter().any(|(s, _)| s == "К правке"));
    click(ctx, "YouTube Shorts", 0, |_| d.show(ctx, p, q));
    assert!(!d.sections[0].expanded);
    assert_eq!(
        d.sections[0].targets[1].editing_time,
        Some(scheduled("11:00"))
    );
    assert!(!d.sections[0].targets[1].when(&d.common).later);
    let controls = frame(ctx, vec![], |_| d.show(ctx, p, q));
    assert!(!controls.iter().any(|(s, _)| s == "Проверить"));
    click(ctx, "К правке", 0, |_| d.show(ctx, p, q));
    assert!(d.sections[0].expanded && d.sections[0].focus == Some(1));
    click(ctx, "Готово", 0, |_| d.show(ctx, p, q));
    assert_eq!(d.sections[0].targets[1].own_time, Some(scheduled("11:00")));
    assert!(d.sections[0].targets[1].editing_time.is_none());
    click(ctx, "TikTok  2", 0, |_| d.show(ctx, p, q));
    assert!(d.sections[1].expanded);
    assert_eq!(d.count(), 4);
    click(ctx, "Проверить", 0, |_| d.show(ctx, p, q));
    assert!(d.confirming);
    let rows = frame(ctx, vec![], |_| d.show(ctx, p, q));
    assert!(rows.iter().any(|(s, _)| s.contains("Пропускаем 1")));
    assert!(rows.iter().any(|(s, _)| s.contains("Подтверди согласие")));
    // The first two review rows are TikTok, followed by both YouTube channels.
    d.sections[0].focus = Some(0);
    click(ctx, "Изменить", 3, |_| d.show(ctx, p, q));
    assert_eq!(d.sections[0].focus, Some(1));
    assert!(!d.confirming && !d.accepted);
    assert_eq!(d.count(), 4);
    click(ctx, "Проверить", 0, |_| d.show(ctx, p, q));
    assert!(d.confirming && !d.accepted);
    d.send(ctx, q);
    assert!(
        !history_path().exists(),
        "review by itself must leave no jobs"
    );
    click(ctx, "Аккаунты и время проверены", 0, |_| d.show(ctx, p, q));
    assert!(d.accepted);
    click(ctx, "Запланировать", 0, |_| d.show(ctx, p, q));
    assert_eq!(
        d.sent, 3,
        "queue error: {:?}",
        d.sections[0].targets[0].error
    );
    assert!(std::fs::metadata(history_path()).unwrap().len() > 65_536);
    assert!(!d.confirming && !d.accepted && !q.active());
    assert_eq!(d.count(), 1);
    let failed = &d.sections[1].targets[0];
    assert!(failed.checked && failed.job.is_none() && failed.error.is_some());
    assert_eq!(d.sections[1].focus, Some(0));
    d.common.clock = "17:15".into();
    let mut receipts = vec![];
    for (i, j, expected) in [(0, 0, common), (0, 1, earlier), (1, 1, common)] {
        let t = &d.sections[i].targets[j];
        let id = t.job.unwrap();
        assert_eq!(t.when(&d.common).due(0), Ok(Some(expected)));
        assert!(
            matches!(q.status(id), Some((outbox::Phase::Waiting, _, Some(ts))) if ts == expected)
        );
        assert!(q.uses(t.label.site, &t.label.id));
        receipts.push((id, expected));
    }
    // A duplicate and a corrected account in the same batch must produce
    // different results, and the previous schedule must survive unchanged.
    let duplicate = d.sections[0].targets[0].form.clone();
    let mut corrected = d.sections[1].targets[0].form.clone();
    corrected.controls.accepted = true;
    let later = d.common.due(0).unwrap().unwrap();
    let answers = q.submit(
        ctx,
        d.media.as_ref().unwrap(),
        vec![(duplicate, Some(later)), (corrected, Some(later))],
        None,
    );
    assert!(answers[0].is_err());
    receipts.push((*answers[1].as_ref().unwrap(), later));
    std::fs::write(
        profile.join("expected.json"),
        serde_json::to_vec(&receipts).unwrap(),
    )
    .unwrap();
}

#[cfg(windows)]
#[test]
#[ignore = "requires installed local FFmpeg on PATH, uses three isolated offline processes"]
fn offline_entry_review_queue_and_restart() {
    // Separate OS processes avoid global environment mutations in a parallel
    // test runner. Each stage also proves that the preceding one hit disk.
    let root = |id: u64| std::env::temp_dir().join(format!("fc-share-offline-{id:016x}"));
    let Ok(id) = std::env::var("FC_SHARE_PROBE_ID") else {
        let id = rand::random::<u64>();
        let profile = root(id);
        std::fs::create_dir(&profile).unwrap();
        let _cleanup = crate::live::SessionDir(profile.clone());
        for stage in ["submit", "restore", "verify"] {
            let mut command = std::process::Command::new(std::env::current_exe().unwrap());
            let output = crate::ff::hide(&mut command)
                .args([
                    "--exact",
                    "editor_ui::share::probe_a::offline_entry_review_queue_and_restart",
                    "--ignored",
                    "--nocapture",
                ])
                .env("FC_PROFILE_DIR", &profile)
                .env("FC_TEST", &profile)
                .env("FC_SHARE_PROBE_ID", id.to_string())
                .env("FC_SHARE_PROBE_STAGE", stage)
                .output()
                .unwrap();
            assert!(
                output.status.success() && profile.join(stage).is_file(),
                "offline stage {stage}: {}\n{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
        return;
    };
    let profile = root(id.parse().unwrap());
    assert_eq!(store::app_dir(), profile);
    assert_eq!(std::env::var_os("FC_TEST").unwrap(), profile.as_os_str());
    assert!(!account_path().exists());
    let mut ed = super::super::censor_ui_tests::editor();
    let p = w::palette("dark");
    w::apply_style(&ed.ctx, &p);
    let stage = std::env::var("FC_SHARE_PROBE_STAGE").unwrap();
    if stage == "submit" {
        assert!(!history_path().exists());
        submit_offline(&mut ed, &profile, &p);
    } else {
        let receipts: Vec<(u64, i64)> =
            serde_json::from_slice(&std::fs::read(profile.join("expected.json")).unwrap()).unwrap();
        assert_eq!(receipts.len(), 4);
        ed.start_publications();
        assert!(ed.has_pending_posts());
        let q = &ed.share.outbox;
        assert!(!q.active());
        for (i, &(id, expected)) in receipts.iter().enumerate() {
            let (phase, _, time) = q.status(id).unwrap();
            assert_eq!(time, Some(expected));
            if stage == "verify" && i == 1 {
                assert!(matches!(phase, outbox::Phase::Cancelled));
            } else {
                assert!(matches!(phase, outbox::Phase::Waiting));
            }
        }
        if stage == "restore" {
            let ctx = ed.ctx.clone();
            click(&ctx, "Отменить", 0, |ui| {
                ed.publications_panel(ui, &p)
            });
            assert!(!ed.share.outbox.uses(Platform::YouTube, "offline-1"));
            assert!(ed.share.outbox.uses(Platform::TikTok, "offline-1"));
        }
    }
    assert!(!account_path().exists());
    std::fs::write(profile.join(stage), b"ok").unwrap();
}
