use super::*;

fn editor() -> EditorUi {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let shared = Arc::new(std::sync::Mutex::new(store::Store {
        cfg: Default::default(),
        clips: vec![],
    }));
    let mut ed = EditorUi::new(
        shared.clone(),
        Engine::new(shared, crossbeam_channel::unbounded().0),
        ctx,
    );
    ed.e.dur = 30.;
    ed.e.a = 2.;
    ed.e.b = 26.;
    ed.player.pos = 10.;
    ed.chat = Panel::open(&Clip::default());
    ed.set_tool(CHAT_TOOL, 0.);
    ed
}

#[test]
fn audit_reopening_restored_original_refreshes_chat_without_resetting_work() {
    let temp = crate::live::SessionDir::new("active-original").unwrap();
    let path = temp.0.join("clip.mp4");
    let saved = temp.0.join("original.mp4");
    std::fs::write(&path, b"editor fixture").unwrap();
    let name = path.to_str().unwrap();
    let mut clip = Clip {
        id: format!("fixture-{:016x}", rand::random::<u64>()),
        src: name.into(),
        files: vec![name.into()],
        login: "fixture".into(),
        source: "Эфир".into(),
        duration: 20.9,
        ..Default::default()
    };
    clip.rest
        .insert("chat_start_ms".into(), 1_700_000_000_123_i64.into());
    clip.rest.insert(
        "chat_lines".into(),
        serde_json::json!([
            {"at":5.5,"author":"Nick","text":"Original"}
        ]),
    );
    clip.claim_created_file(&path).unwrap();
    let original = clip.video_revision().unwrap().to_owned();
    let mut ed = editor();
    {
        let mut store = ed.store.lock().unwrap();
        store.cfg.format = "horizontal".into();
        store.cfg.out_dir = temp.0.to_string_lossy().into_owned();
    }
    // Same name and digest, different file identity. Opening the original
    // again should keep the active edit but restore the verified feed.
    std::fs::rename(&path, &saved).unwrap();
    std::fs::copy(&saved, &path).unwrap();
    let copy = PreparedMedia::fixture(name);
    assert!(clip.refresh_video(&copy.media_revision().unwrap(), copy.duration()));
    ed.load_prepared(&clip, copy, false).unwrap();
    assert!(ed.chat.lines().is_empty() && !ed.chat.archive_available);
    ed.stop_player();
    ed.e.a = 1.;
    ed.desc = "Мой монтаж".into();
    ed.chat.nickname = "Я".into();
    ed.chat.message = "Не закончил".into();
    let other = temp.0.join("copy.mp4");
    std::fs::rename(&path, &other).unwrap();
    std::fs::rename(&saved, &path).unwrap();
    assert!(clip.refresh_video(&original, 20.9));
    let restored = PreparedMedia::fixture(name);
    assert!(ed.active_source.as_ref() == Some(restored.source()));
    ed.load_prepared(&clip, restored, false).unwrap();
    assert_eq!(ed.chat.lines().len(), 1);
    assert_eq!(ed.chat.lines()[0].text, "Original");
    assert!(ed.chat.archive_available && ed.clip.as_ref().unwrap().chat_current());
    assert_eq!(ed.chat.mode, 1);
    ed.stop_player();
    // Check the reverse transition, including a real pending request handle.
    let (_tx, response) = std::sync::mpsc::sync_channel(1);
    let cancel = Arc::new(AtomicBool::new(false));
    ed.chat.pending = Some(Request {
        cancel: cancel.clone(),
        response,
        range: (0., 10.),
    });
    std::fs::rename(&path, &saved).unwrap();
    std::fs::rename(&other, &path).unwrap();
    let copy = PreparedMedia::fixture(name);
    assert!(clip.refresh_video(&copy.media_revision().unwrap(), copy.duration()));
    ed.load_prepared(&clip, copy, false).unwrap();
    assert!(ed.chat.lines().is_empty() && !ed.chat.archive_available);
    assert!(cancel.load(Ordering::Relaxed));
    assert_eq!(ed.desc, "Мой монтаж");
    assert_eq!(ed.e.a, 1.);
    assert_eq!(ed.chat.nickname, "Я");
    assert_eq!(ed.chat.message, "Не закончил");
    ed.stop_player();
}

#[test]
fn own_line_works_offline_reopens_in_place_and_can_be_undone() {
    let mut ed = editor();
    assert_eq!(ed.chat.mode, 1);
    assert!(!ed.save_own_line());
    ed.chat.nickname = "Фастик".into();
    ed.chat.message = "Мой текст".into();
    assert!(ed.save_own_line());
    assert_eq!(ed.chat_layer(), Some(0));
    let t = &ed.e.texts[0];
    assert_eq!(t.at, 8.);
    let original = t.chat.as_ref().unwrap().entries[0].line.clone();
    assert!(original.manual);
    assert!(ed.chat.message.is_empty() && ed.chat.lines().is_empty() && ed.chat.pending.is_none());
    ed.chat.begin_edit(0, 0, original.clone());
    ed.chat.nickname = "Я".into();
    ed.chat.message = "Поправка".into();
    ed.player.pos = 18.;
    assert!(ed.save_own_line());
    let t = &ed.e.texts[0];
    assert_eq!(t.at, 8.);
    let g = t.chat.as_ref().unwrap();
    assert_eq!(g.entries[0].line.at, 10.);
    assert_eq!(g.entries[0].line.author, "Я");
    assert_eq!(g.entries[0].line.text, "Поправка");
    ed.undo_step();
    assert_eq!(
        ed.e.texts[0].chat.as_ref().unwrap().entries[0].line,
        original
    );
    ed.redo_step();
    assert_eq!(
        ed.e.texts[0].chat.as_ref().unwrap().entries[0].line.text,
        "Поправка"
    );
    ed.select_text(0);
    ed.remove_chat_line(0);
    assert!(ed.e.texts.is_empty());
}

#[test]
fn switching_tools_and_drafts_never_converts_a_message_to_an_ordinary_label() {
    let mut ed = editor();
    ed.text_input = "Заголовок".into();
    ed.add_text_at_cursor();
    ed.set_tool(CHAT_TOOL, 0.);
    assert!(ed.chat_layer().is_none());
    assert!(!ed.add_line(ChatLine::new(1., "A", "x", None).unwrap()));
    assert!(ed.add_line(ChatLine::new(14., "A", "x", None).unwrap()));
    assert!(ed.add_line(ChatLine::new(5., "B", "y", None).unwrap()));
    ed.chat.nickname = "A".into();
    ed.chat.message = "ручная".into();
    assert!(ed.save_own_line());
    assert_eq!(ed.chat_layer(), Some(1));
    let t = &ed.e.texts[1];
    let g = t.chat.as_ref().unwrap();
    assert_eq!(g.entries.len(), 3);
    assert_eq!(t.at, 3.);
    assert_eq!(t.length, Some(13.));
    assert_eq!(g.entries[1].delay, 5.);
    assert!(g.entries[1].line.manual);
    ed.set_tool(1, 0.);
    assert!(ed.e.layer.is_none());
    assert_eq!(ed.e.texts[0].text, "Заголовок");
    ed.select_text(1);
    assert!(ed.editing_chat());
    ed.select_text(0);
    assert!(!ed.editing_chat());
    assert_eq!(ed.text_input, "Заголовок");
}

#[test]
fn cancelling_or_switching_clip_detaches_stale_archive_results() {
    let mut ed = editor();
    let (tx, response) = std::sync::mpsc::sync_channel(1);
    let cancel = Arc::new(AtomicBool::new(false));
    ed.chat.pending = Some(Request {
        cancel: cancel.clone(),
        response,
        range: (0., 5.),
    });
    ed.chat = Panel::open(&Clip::default());
    assert!(cancel.load(Ordering::Relaxed));
    assert!(tx.send(Ok(vec![])).is_err());
    ed.chat.poll();
    assert!(ed.chat.lines().is_empty());
    assert_eq!(Panel::range(0., 900., 892.), (660., 900.));
    assert_eq!(Panel::range(10., 900., 150.), (30., 270.));
    assert_eq!(Panel::range(10., 100., 1.), (10., 100.));
}

#[test]
fn pencil_keeps_unsent_text_and_author_after_cancel_switch_and_save() {
    let mut ed = editor();
    ed.chat.nickname = "Author".into();
    ed.chat.message = "In the video".into();
    assert!(ed.save_own_line());
    let saved = ed.e.texts[0].chat.as_ref().unwrap().entries[0].line.clone();
    ed.chat.nickname = "Draft".into();
    ed.chat.message = "Half typed".into();
    ed.chat.begin_edit(0, 0, saved.clone());
    ed.chat.nickname = "Discard this".into();
    ed.chat.finish_edit();
    assert_eq!(ed.chat.nickname, "Draft");
    assert_eq!(ed.chat.message, "Half typed");
    ed.chat.begin_edit(0, 0, saved.clone());
    ed.chat.begin_edit(0, 0, saved);
    ed.chat.nickname = "Corrected".into();
    ed.chat.message = "Changed".into();
    assert!(ed.save_own_line());
    assert_eq!(ed.chat.nickname, "Draft");
    assert_eq!(ed.chat.message, "Half typed");
    assert_eq!(
        ed.e.texts[0].chat.as_ref().unwrap().entries[0].line.author,
        "Corrected"
    );
    assert!(ed.save_own_line());
    assert_eq!(
        ed.e.texts[0].chat.as_ref().unwrap().entries[1].line.author,
        "Draft"
    );
    assert!(ed.chat.message.is_empty());
}

#[test]
fn multiple_chat_groups_restore_the_active_group_on_undo_and_choose_the_visible_one_on_open() {
    let mut ed = editor();
    assert!(ed.add_line(ChatLine::new(4., "first", "one", None).unwrap()));
    ed.e.layer = None;
    ed.chat.new_group = true;
    assert!(ed.add_line(ChatLine::new(16., "second", "two", None).unwrap()));
    ed.select_text(0);
    assert!(ed.add_line(ChatLine::new(5., "first", "three", None).unwrap()));
    ed.undo_step();
    assert_eq!(ed.chat_layer(), Some(0));
    ed.redo_step();
    assert_eq!(ed.chat_layer(), Some(0));
    ed.e.layer = None;
    ed.player.pos = 5.1;
    ed.set_tool(CHAT_TOOL, 0.);
    assert_eq!(ed.chat_layer(), Some(0));
    ed.e.layer = None;
    ed.player.pos = 16.1;
    ed.set_tool(CHAT_TOOL, 0.);
    assert_eq!(ed.chat_layer(), Some(1));
}

#[test]
fn add_button_uses_the_same_trim_and_sequence_clock_as_the_video() {
    let mut ed = editor();
    ed.player.pos = 1.;
    ed.chat.nickname = "Viewer".into();
    ed.chat.message = "A".into();
    assert_eq!(ed.own_display_time(), 2.);
    assert!(ed.save_own_line());
    let t = &mut ed.e.texts[0];
    assert_eq!(t.at, 0.);
    t.chat.as_mut().unwrap().sequence = true;
    ed.player.pos = 18.;
    assert_eq!(ed.own_display_time(), 3.5);
    ed.chat.message = "B".into();
    assert!(ed.save_own_line());
    let t = &ed.e.texts[0];
    assert_eq!(ed.e.a + t.chat.as_ref().unwrap().at(t.at, 1), 3.5);
    ed.chat.new_group = true;
    ed.e.layer = None;
    ed.player.pos = 29.;
    assert!((ed.own_display_time() - (26. - 1. / 30.)).abs() < 1e-8);
}

type Snapshot = (Rect, f32, usize, Option<usize>);

struct Transcript {
    ed: EditorUi,
    pal: Pal,
    width: f32,
    height: f32,
    time: f64,
}

impl Transcript {
    fn new(width: f32, height: f32, theme: &str) -> Self {
        let mut ed = editor();
        let pal = w::palette(theme);
        w::apply_style(&ed.ctx, &pal);
        ed.chat.mode = 0;
        ed.chat.live = (0..60)
            .map(|i| {
                let text = if i == 18 {
                    "Кто-нибудь успел сохранить этот момент, пока я смотрел в другую сторону?"
                } else {
                    "Привет!"
                };
                ChatLine::new(0.5 * i as f64, &format!("user{i}"), text, None).unwrap()
            })
            .collect();
        Self {
            ed,
            pal,
            width,
            height,
            time: 0.,
        }
    }
    fn draw(
        &mut self,
        sec: f64,
        playing: bool,
        events: Vec<egui::Event>,
        wheel: f32,
    ) -> Option<Snapshot> {
        let ctx = self.ed.ctx.clone();
        let key = egui::Id::unique("chat_probe");
        ctx.data_mut(|d| d.remove::<Snapshot>(key));
        self.time += 0.18;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(self.width, self.height),
            )),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            if wheel != 0. {
                ui.input_mut(|input| input.smooth_scroll_delta = vec2(0., wheel));
            }
            self.ed.feed_at(ui, &self.pal, self.height, sec, playing);
        });
        out.textures_delta.clear();
        ctx.data(|d| d.get_temp::<Snapshot>(key))
    }
    fn frame(&mut self, sec: f64, playing: bool) -> Snapshot {
        self.draw(sec, playing, vec![], 0.);
        self.draw(sec, playing, vec![], 0.)
            .expect("visible transcript")
    }
    fn click_sync(&mut self, sec: f64) {
        let key = egui::Id::unique("chat_resume");
        let rect = self.ed.ctx.data(|d| d.get_temp::<Rect>(key)).unwrap();
        assert!(
            rect.right() <= self.width + 1.,
            "{rect:?} in width {}",
            self.width
        );
        let pos = rect.center();
        for pressed in [true, false] {
            self.draw(
                sec,
                true,
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                0.,
            );
        }
    }
}

#[test]
fn narrow_chat_hints_distinguish_seeking_from_adding_and_removing() {
    let mut t = Transcript::new(255., 190., "light");
    t.ed.chat.live = vec![ChatLine::new(4., "Guest", "Клип!", None).unwrap()];
    let ctx = t.ed.ctx.clone();
    ctx.global_style_mut(|s| {
        s.interaction.tooltip_delay = 0.;
        s.interaction.show_tooltips_only_when_still = false;
    });
    let top = t.frame(8., false).0.min;
    let time = top + vec2(22., 16.);
    let body = top + vec2(95., 16.);
    let hover = |t: &mut Transcript, pos, label: &str| {
        t.draw(8., false, vec![egui::Event::PointerMoved(pos)], 0.);
        t.draw(8., false, vec![], 0.);
        t.time += 0.18;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(t.width, t.height))),
            time: Some(t.time),
            ..Default::default()
        };
        let out = ctx.run_ui(input, |ui| t.ed.feed_at(ui, &t.pal, t.height, 8., false));
        assert!(out.shapes.iter().any(|s| matches!(&s.shape,
            egui::Shape::Text(text) if text.galley.text() == crate::t(label)
        )), "missing hint {label}");
    };
    let click = |t: &mut Transcript, pos| {
        for pressed in [true, false] {
            t.draw(8., false, vec![egui::Event::PointerButton {
                pos, pressed, button: egui::PointerButton::Primary, modifiers: egui::Modifiers::NONE,
            }], 0.);
        }
    };
    hover(&mut t, time, "Перейти к этому моменту видео");
    click(&mut t, time);
    hover(&mut t, body, "Добавить в кадр");
    assert!(t.ed.e.texts.is_empty());
    click(&mut t, body);
    hover(&mut t, body, "Убрать из кадра");
    assert_eq!(t.ed.e.texts.len(), 1);
    click(&mut t, body);
    assert!(t.ed.e.texts.is_empty());
}

#[test]
fn sync_chat_uses_the_source_clock_and_never_anticipates_a_message() {
    let mut t = Transcript::new(335., 195., "dark");
    assert!(t.draw(1.9, true, vec![], 0.).is_none());
    let first = t.frame(2., true);
    assert_eq!((first.2, first.3), (1, Some(4)));
    assert_eq!(t.frame(2.49999, true).2, 1);
    assert_eq!(t.frame(2.5, true).2, 2);
    let at = t.frame(19.2, true);
    assert_eq!((at.2, at.3), (35, Some(38)));
    assert!(at.1 > 800., "{at:?}");
    let freeze = t.frame(19.2, false);
    assert_eq!(freeze.2, 48);
    assert_eq!(freeze.3, Some(38));
    assert!((freeze.1 - at.1).abs() < 0.5);
    let back = t.frame(3.2, false);
    assert_eq!((back.1, back.2, back.3), (0., 48, Some(6)));
    let end = t.frame(26., true);
    assert_eq!((end.2, end.3), (48, Some(51)));
    assert!(
        t.ed.e.texts.is_empty(),
        "Reading must not add anything to the clip"
    );
    assert!(t.ed.chat.follow.enabled(""));
}

#[test]
fn sync_chat_wheel_detaches_only_this_list_then_one_click_catches_up() {
    for (width, height, theme) in [
        (255., 151., "light"),
        (300., 185., "ny_dark"),
        (475., 257., "dark"),
        (315., 195., "glass_light"),
    ] {
        let mut t = Transcript::new(width, height, theme);
        let at = t.frame(16.1, true);
        let pointer = |p| vec![egui::Event::PointerMoved(p)];
        t.draw(16.1, true, pointer(pos2(4., 4.)), 65.);
        assert!(t.ed.chat.follow.enabled(""));
        let off = t.draw(16.1, true, pointer(at.0.center()), 65.).unwrap();
        assert!(
            off.1 < at.1 - 1.,
            "wheel did not reach {theme}: {off:?} {at:?}"
        );
        assert!(!t.ed.chat.follow.enabled(""), "{theme}");
        let hold = t.frame(20.1, true);
        assert!(
            (hold.1 - off.1).abs() <= 1.,
            "interrupted reading {theme}: {off:?} {hold:?}"
        );
        assert_eq!(hold.2, 48);
        t.click_sync(20.1);
        let catch = t.frame(20.1, true);
        assert!(t.ed.chat.follow.enabled(""), "{theme}");
        assert_eq!(catch.2, 37);
        assert_eq!(catch.3, Some(40));
        assert!(catch.1 > at.1 + 50.);
        assert!(t.ed.e.texts.is_empty());
    }
}

#[test]
fn sync_chat_filter_keeps_results_across_seeks_and_clears_on_return() {
    let mut t = Transcript::new(265., 155., "light");
    t.frame(17., true);
    t.ed.chat.query = "USER18".into();
    let x = t.frame(3., true);
    assert_eq!((x.1, x.2, x.3), (0., 1, None));
    let y = t.frame(21., true);
    assert_eq!((y.1, y.2, y.3), (0., 1, Some(18)));
    t.ed.chat.query = "СОХРАНИТЬ".into();
    assert_eq!(t.frame(3., true).2, 1);
    t.click_sync(4.);
    assert!(t.ed.chat.query.is_empty());
    assert_eq!(t.frame(4., true).3, Some(8));
    t.ed.e.a = 4.5;
    t.ed.e.b = 8.5;
    assert_eq!(t.frame(5., true).2, 2);
    assert_eq!(t.frame(5., false).2, 8);
}

#[test]
fn sync_chat_handles_dense_equal_times_and_archive_replacement() {
    let mut t = Transcript::new(380., 196., "dark");
    t.ed.chat.live = (0..400)
        .map(|i| ChatLine::new(3. + (i / 8) as f64 * 0.25, "Зритель", "Проверка", None).unwrap())
        .collect();
    let crowd = t.frame(14., true);
    assert_eq!((crowd.2, crowd.3), (360, Some(359)));
    assert!(crowd.1 > 10000.);
    assert_eq!(t.frame(3., true).2, 8);
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    t.ed.chat.pending = Some(Request {
        cancel: Default::default(),
        response: rx,
        range: (6., 10.),
    });
    t.ed.chat.query = "Зритель".into();
    tx.send(Ok(vec![
        ChatLine::new(7.5, "Сова", "Реплика из архива", None).unwrap(),
    ]))
    .unwrap();
    t.ed.chat.poll();
    assert!(t.ed.chat.query.is_empty());
    assert!(t.draw(5., true, vec![], 0.).is_none());
    assert_eq!(t.frame(8., true).2, 1);
    assert!(t.draw(12., true, vec![], 0.).is_none());
    assert!(
        t.ed.chat.pending.is_none(),
        "No silent archive requests on seek"
    );
    assert!(t.ed.e.texts.is_empty());
}

#[test]
fn sync_chat_context_command_requires_a_readable_source() {
    let ed = editor();
    let mut clip = Clip {
        id: "qa-one".into(),
        duration: 30.,
        source: "Файл".into(),
        ..Default::default()
    };
    assert_eq!(ed.chat_entry(&clip), None);
    clip.source = "Запись".into();
    clip.rest.insert("recording_id".into(), "1234567890".into());
    clip.rest.insert("source_offset".into(), 5.0.into());
    assert_eq!(ed.chat_entry(&clip), Some(chat_lines::ReadFrom::Archive));
    clip.login = "yt:test".into();
    assert_eq!(ed.chat_entry(&clip), None);
    let msg = ChatLine::new(1.25, "user", "ok", None).unwrap();
    clip.rest
        .insert("chat_lines".into(), serde_json::to_value([msg]).unwrap());
    assert_eq!(ed.chat_entry(&clip), Some(chat_lines::ReadFrom::Current));
    clip.source = "Редактор".into();
    assert_eq!(ed.chat_entry(&clip), None);
}

#[test]
fn archive_menu_intent_is_request_only_and_reuses_the_current_interval() {
    use chat_lines::ReadFrom;
    let mut ed = editor();
    let mut clip = Clip {
        id: "archive-menu".into(),
        duration: 30.,
        source: "Запись".into(),
        ..Default::default()
    };
    clip.rest.insert("recording_id".into(), "1234567890".into());
    clip.rest.insert("source_offset".into(), 5.0.into());
    let saved = serde_json::to_value(&clip).unwrap();
    clip.open_chat = ed.chat_entry(&clip);
    assert_eq!(clip.open_chat, Some(ReadFrom::Archive));
    assert_eq!(serde_json::to_value(&clip).unwrap(), saved);
    let mut restored: Clip = serde_json::from_value(saved).unwrap();
    restored.rest.insert("_fc_open_chat".into(), true.into());
    assert!(chat_lines::take_chat_view(&mut restored).is_none());
    let intent = chat_lines::take_chat_view(&mut clip).unwrap();
    assert!(chat_lines::take_chat_view(&mut clip).is_none());
    ed.chat = Panel::open(&clip);
    ed.clip = Some(clip);
    let row = ChatLine::new(9., "user", "ok", None).unwrap();
    ed.chat.archive = Some(((0., 20.), vec![row.clone()]));
    let cancel = Arc::new(AtomicBool::new(false));
    ed.chat.pending = Some(Request {
        response: std::sync::mpsc::channel().1,
        cancel: cancel.clone(),
        range: (20., 30.),
    });
    let before = draft_stamp(&ed.e, &ed.desc);
    ed.open_chat_view(intent);
    assert!(cancel.load(Ordering::Relaxed) && ed.chat.pending.is_none());
    assert!(ed.chat.archive_active && ed.chat.lines() == [row]);
    assert!(ed.editing_chat() && ed.chat.mode == 0);
    assert_eq!(ed.player.now_pos(), 10.);
    assert_eq!(before, draft_stamp(&ed.e, &ed.desc));
}

#[test]
fn sync_chat_review_cue_is_one_shot_does_not_change_the_edit_or_open_a_network_request() {
    let mut t = Transcript::new(380., 196., "dark");
    // Without a source, Player::seek correctly ignores the request. A synthetic
    // path is enough to observe its target without waiting for a media decoder.
    t.ed.player.path = std::env::temp_dir()
        .join("fc-test-clock-no-media.mp4")
        .to_string_lossy()
        .into_owned();
    let mut clip = Clip {
        duration: 30.,
        ..Default::default()
    };
    clip.rest.insert(
        "chat_lines".into(),
        serde_json::to_value(&t.ed.chat.live).unwrap(),
    );
    let original = clip.clone();
    let mut request = clip.clone();
    chat_lines::open_with_chat(&mut request, Some(11.5));
    assert!(chat_lines::take_chat_view(&mut clip).is_none());
    let before = draft_stamp(&t.ed.e, &t.ed.desc);
    t.ed.set_tool(1, 0.);
    t.ed.chat.query = "old".into();
    t.ed.chat.archive_active = true;
    t.ed.chat.archive = Some(((0., 30.), vec![]));
    let cancel = Arc::new(AtomicBool::new(false));
    t.ed.chat.pending = Some(Request {
        response: std::sync::mpsc::channel().1,
        cancel: cancel.clone(),
        range: (0., 30.),
    });
    let view = chat_lines::take_chat_view(&mut request).unwrap();
    t.ed.open_chat_view(view);
    assert!(t.ed.editing_chat() && t.ed.chat.query.is_empty());
    assert_eq!(t.ed.chat.mode, 0);
    assert!(t.ed.chat.pending.is_none());
    assert_eq!(t.ed.player.now_pos(), 11.5);
    assert!(!t.ed.chat.archive_active && !t.ed.chat.lines().is_empty());
    assert!(cancel.load(Ordering::Relaxed) && t.ed.chat.archive.is_some());
    assert_eq!(request.rest, original.rest);
    assert!(chat_lines::take_chat_view(&mut request).is_none());
    assert_eq!(before, draft_stamp(&t.ed.e, &t.ed.desc));
    chat_lines::open_with_chat(&mut request, None);
    t.ed.open_chat_view(chat_lines::take_chat_view(&mut request).unwrap());
    assert_eq!(t.ed.player.now_pos(), 11.5);
    t.ed.open_chat_view(chat_lines::ReadFrom::At(1.));
    assert_eq!(t.ed.player.now_pos(), t.ed.e.a);
    t.ed.open_chat_view(chat_lines::ReadFrom::At(30.));
    assert!(t.ed.player.now_pos() < t.ed.e.b);
    assert_eq!(before, draft_stamp(&t.ed.e, &t.ed.desc));
}
