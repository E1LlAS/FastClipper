use super::*;

fn editor() -> EditorUi {
    let mut ed = crate::editor_ui::censor_ui_tests::editor();
    ed.e.has_audio = false;
    ed.e.subs = vec![Phrase {
        speaker: 0,
        t0: 1.,
        t1: 2.,
        text: "Привет".into(),
        translation: None,
    }];
    ed.sub_sel = Some(0);
    ed.translation.probe.state = crate::review::Availability::Ready;
    ed
}

fn translated(ed: &mut EditorUi) {
    ed.e.caption_language = "en".into();
    ed.e.caption_mode = CaptionMode::Both;
    ed.e.subs[0].translation = Some(subs::Translation {
        source: "Привет".into(),
        text: "Hello".into(),
        language: "en".into(),
        manual: true,
    });
}

fn draw(
    ed: &mut EditorUi,
    size: Vec2,
    events: Vec<egui::Event>,
    mut panel: impl FnMut(&mut EditorUi, &mut Ui, &Pal),
) -> Vec<(String, Rect)> {
    let p = w::palette("glass_dark");
    let ctx = ed.ctx.clone();
    w::apply_style(&ctx, &p);
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        focused: true,
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| panel(ed, ui, &p));
    out.textures_delta.clear();
    out.shapes
        .iter()
        .filter_map(|s| {
            let egui::Shape::Text(t) = &s.shape else {
                return None;
            };
            Some((t.galley.text().to_owned(), t.visual_bounding_rect()))
        })
        .collect()
}

fn click(ed: &mut EditorUi, size: Vec2, pos: Pos2, panel: fn(&mut EditorUi, &mut Ui, &Pal)) {
    draw(ed, size, vec![egui::Event::PointerMoved(pos)], panel);
    for pressed in [true, false] {
        draw(
            ed,
            size,
            vec![egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: Default::default(),
            }],
            panel,
        );
    }
}

#[test]
fn translation_panel_manual_captions_offer_one_compact_action_without_audio() {
    let mut ed = editor();
    for has_text in [false, true] {
        ed.e.subs[0].text = if has_text { "Привет" } else { " " }.into();
        let labels = draw(&mut ed, vec2(320., 380.), vec![], |ed, ui, p| {
            ui.set_width(128.);
            ed.translation_controls(ui, p);
            assert!(ui.min_rect().height() <= w::CTL_H + 1.);
            assert!(ui.min_rect().width() <= 129.);
        });
        assert_eq!(
            labels
                .iter()
                .filter(|(s, _)| s == crate::t("Перевести…"))
                .count(),
            usize::from(has_text)
        );
    }
}

#[test]
fn translation_panel_language_change_warns_and_cancel_preserves_original_and_manual_translation() {
    let mut ed = editor();
    translated(&mut ed);
    ed.translation.open = true;
    ed.translation.target = 2;
    ed.translation.mode = CaptionMode::Translated;
    let before = ed.e.subs.clone();
    let size = vec2(354., 410.);
    let controls = |ed: &mut EditorUi, ui: &mut Ui, p: &Pal| ed.translation_controls(ui, p);
    for _ in 0..3 {
        draw(&mut ed, size, vec![], controls);
    }
    let labels = draw(&mut ed, size, vec![], controls);
    for key in [
        "Перевести на",
        "Українська",
        "На видео",
        "Смена языка заменит текущий перевод, включая ручные правки. Оригинал сохранится.",
    ] {
        assert!(
            labels.iter().any(|(s, _)| s == crate::t(key)),
            "{key}: {labels:?}"
        );
    }
    let cancel = w::test_button_rect(&ed.ctx, "Отмена").expect("visible cancel");
    assert!(Rect::from_min_size(Pos2::ZERO, size).contains_rect(cancel));
    click(&mut ed, size, cancel.center(), controls);
    assert!(!ed.translation.open);
    assert_eq!(ed.e.caption_language, "en");
    assert_eq!(ed.e.caption_mode, CaptionMode::Both);
    assert_eq!(ed.e.subs, before);
}

#[test]
fn translation_panel_original_is_default_and_translation_can_be_edited_separately() {
    let mut ed = editor();
    translated(&mut ed);
    let size = vec2(262., 370.);
    let target = |ed: &mut EditorUi, ui: &mut Ui, p: &Pal| {
        if ed.translation_target(ui, p, 0) {
            ed.translation_field(ui, p, 0);
        }
        assert!(ui.min_rect().width() <= 263.);
    };
    let before = draw(&mut ed, size, vec![], target);
    assert!(before.iter().any(|(s, _)| s == crate::t("Оригинал")));
    assert!(!before.iter().any(|(s, _)| s == "Hello"));
    let pos = before
        .iter()
        .find(|(s, _)| s == crate::t("English"))
        .expect("target language")
        .1
        .center();
    click(&mut ed, size, pos, target);
    let after = draw(&mut ed, size, vec![], target);
    let field = after
        .iter()
        .find(|(s, _)| s == "Hello")
        .expect("translation editor")
        .1;
    click(&mut ed, size, field.center(), target);
    for text in ["!", "?"] {
        draw(&mut ed, size, vec![egui::Event::Text(text.into())], target);
    }
    let cue = &ed.e.subs[0];
    assert_eq!(cue.text, "Привет");
    assert_eq!((cue.t0, cue.t1), (1., 2.));
    assert!(cue.translation.as_ref().unwrap().text.contains("!?"));
}

#[test]
fn translation_panel_new_beep_cannot_carry_unmasked_words_into_a_manual_edit() {
    let mut ed = editor();
    translated(&mut ed);
    ed.translation.editing_translation = true;
    let size = vec2(262., 370.);
    let target = |ed: &mut EditorUi, ui: &mut Ui, p: &Pal| {
        if ed.translation_target(ui, p, 0) {
            ed.translation_field(ui, p, 0);
        }
    };
    let visible = draw(&mut ed, size, vec![], target);
    assert!(visible.iter().any(|(s, _)| s == "Hello"));
    ed.e.a = 0.;
    ed.e.mask_subtitles = true;
    ed.e.ranges.push(edit::Range {
        t0: 1.1,
        t1: 1.6,
        cut: false,
        beep: 0.5,
        sound: Default::default(),
    });
    ed.e.remember_caption_word(subs::Word {
        t0: 1.2,
        t1: 1.4,
        text: "Привет".into(),
        alignment: None,
    });
    let masked = ed.e.caption_text(&ed.e.subs[0]).into_owned();
    assert_ne!(masked, "Привет");
    let hidden = draw(&mut ed, size, vec![], target);
    assert!(!hidden.iter().any(|(s, _)| s.contains("Hello")));
    assert!(
        hidden
            .iter()
            .any(|(s, _)| s == crate::t("Фраза изменилась. Проверь перевод."))
    );
    let field = hidden
        .iter()
        .find(|(s, _)| s == crate::t("Текст перевода"))
        .expect("empty edit")
        .1;
    click(&mut ed, size, field.center(), target);
    draw(&mut ed, size, vec![egui::Event::Text(".".into())], target);
    let saved = ed.e.subs[0].translation.as_ref().unwrap();
    assert_eq!(saved.source, masked);
    assert_eq!(saved.text, ".");
    assert!(saved.manual);
}

#[test]
fn translation_panel_failure_can_reopen_options_without_losing_manual_edits() {
    let mut ed = editor();
    translated(&mut ed);
    let before = ed.e.subs.clone();
    ed.translation.note = "Qwen unavailable".into();
    ed.translation.error = true;
    let size = vec2(262., 390.);
    let controls = |ed: &mut EditorUi, ui: &mut Ui, p: &Pal| ed.translation_controls(ui, p);
    let labels = draw(&mut ed, size, vec![], controls);
    assert!(labels.iter().any(|(s, _)| s == "Qwen unavailable"));
    let action = w::test_button_rect(&ed.ctx, "Перевести…").expect("retry action");
    assert!(action.right() <= size.x && action.width() <= 128.);
    click(&mut ed, size, action.center(), controls);
    assert!(ed.translation.open && !ed.translation.error && !ed.translating());
    assert_eq!(ed.translation.target, 1);
    assert_eq!(ed.translation.mode, CaptionMode::Both);
    for _ in 0..2 {
        draw(&mut ed, size, vec![], controls);
    }
    let dialog = draw(&mut ed, size, vec![], controls);
    for key in [
        "Сверху будет оригинал, снизу — перевод.",
        "Для неизменённых фраз ручные правки сохранятся.",
    ] {
        assert!(
            dialog.iter().any(|(s, _)| s == crate::t(key)),
            "{key}: {dialog:?}"
        );
    }
    assert_eq!(ed.e.subs, before);
}

#[test]
fn translation_panel_gap_link_clears_search_and_opens_first_stale_translation() {
    let mut ed = editor();
    translated(&mut ed);
    ed.e.subs.push(Phrase {
        speaker: 0,
        t0: 2.,
        t1: 3.,
        text: "Уже другая фраза".into(),
        translation: Some(subs::Translation {
            source: "Старая фраза".into(),
            text: "Old text".into(),
            language: "en".into(),
            manual: false,
        }),
    });
    ed.e.subs.push(Phrase {
        speaker: 0,
        t0: 3.,
        t1: 4.,
        text: "Новая".into(),
        translation: None,
    });
    ed.subtitle_query = "Привет".into();
    ed.semantic_matches = Some((7, vec![0]));
    let size = vec2(262., 370.);
    let controls = |ed: &mut EditorUi, ui: &mut Ui, p: &Pal| ed.translation_controls(ui, p);
    let n = 2;
    let label = crate::tf!("Без перевода · {n}");
    for mode in [
        CaptionMode::Original,
        CaptionMode::Translated,
        CaptionMode::Both,
    ] {
        ed.e.caption_mode = mode;
        let frame = draw(&mut ed, size, vec![], controls);
        assert_eq!(
            frame.iter().any(|(s, _)| s == &label),
            mode != CaptionMode::Original
        );
    }
    let frame = draw(&mut ed, size, vec![], controls);
    let pos = frame.iter().find(|(s, _)| s == &label).unwrap().1.center();
    click(&mut ed, size, pos, controls);
    assert!(ed.subtitle_query.is_empty() && ed.semantic_matches.is_none());
    assert_eq!(ed.sub_sel, Some(1));
    assert!(ed.scroll_tools && ed.translation.editing_translation);
    assert!(!ed.translating());
}

#[test]
fn translation_panel_disabled_neural_offers_settings_instead_of_qwen_retry() {
    let mut ed = editor();
    ed.translation.open = true;
    ed.translation.target = 1;
    ed.translation.mode = CaptionMode::Both;
    let size = vec2(332., 380.);
    let dialog = |ed: &mut EditorUi, ui: &mut Ui, p: &Pal| ed.translation_dialog(ui, p, false);
    for _ in 0..3 {
        draw(&mut ed, size, vec![], dialog);
    }
    let frame = draw(&mut ed, size, vec![], dialog);
    assert!(
        frame
            .iter()
            .any(|(s, _)| s == crate::t("Включи нейросети в «Настройки → Нейросети»."))
    );
    assert!(!frame.iter().any(|(s, _)| s == crate::t("Проверить снова")));
    let action = w::test_button_rect(&ed.ctx, "Включить нейросети").expect("enable AI action");
    click(&mut ed, size, action.center(), dialog);
    let nav = ed.ctx.data_mut(|d| {
        d.remove_temp::<crate::app::SettingsAnchor>(egui::Id::unique("dependency_settings_link"))
    });
    assert!(nav == Some(crate::app::SettingsAnchor::Review));
    assert!(!ed.translation.open && !ed.translating());
}

#[test]
fn translation_panel_progress_has_a_working_stop_button_without_running_a_model() {
    let mut ed = editor();
    ed.e.subs.push(Phrase {
        speaker: 0,
        t0: 2.,
        t1: 3.,
        text: "Ещё".into(),
        translation: None,
    });
    let before = ed.e.subs.clone();
    let (_sender, result) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    ed.translation.job = Some(Job {
        plan: Plan::new(&ed, "en", CaptionMode::Both),
        result,
        stop: stop.clone(),
        done: Arc::new(AtomicUsize::new(1)),
        ready: Arc::new(AtomicBool::new(true)),
        checked: Arc::new(AtomicUsize::new(100)),
    });
    let size = vec2(262., 370.);
    let controls = |ed: &mut EditorUi, ui: &mut Ui, p: &Pal| ed.translation_controls(ui, p);
    let labels = draw(&mut ed, size, vec![], controls);
    let (done, total) = (1, 2);
    let progress = crate::tf!("Переведено · {done} из {total}");
    assert!(labels.iter().any(|(s, _)| s == &progress));
    let button = w::test_button_rect(&ed.ctx, "Стоп").expect("visible stop action");
    click(&mut ed, size, button.center(), controls);
    assert!(stop.load(Ordering::Acquire) && !ed.translating());
    assert_eq!(ed.e.subs, before);
}

#[test]
fn translation_panel_count_tracks_gaps_refresh_and_direct_mode_change() {
    let mut ed = editor();
    translated(&mut ed);
    let mut machine = ed.e.subs[0].clone();
    machine.t0 = 4.;
    machine.t1 = 5.;
    machine.translation.as_mut().unwrap().manual = false;
    ed.e.subs.push(machine);
    ed.e.subs.push(Phrase {
        speaker: 0,
        t0: 6.,
        t1: 7.,
        text: "Дальше".into(),
        translation: None,
    });
    let size = vec2(376., 544.);
    let controls = |ed: &mut EditorUi, ui: &mut Ui, p: &Pal| ed.translation_controls(ui, p);
    ed.open_translation();
    for _ in 0..4 {
        draw(&mut ed, size, vec![], controls);
    }
    let labels = draw(&mut ed, size, vec![], controls);
    let n = 1;
    assert!(
        labels
            .iter()
            .any(|(s, _)| s == &crate::tf!("Фраз для перевода · {n}"))
    );
    let refresh = labels
        .iter()
        .find(|(s, _)| s == crate::t("Перевести заново"))
        .unwrap()
        .1
        .center();
    click(&mut ed, size, refresh, controls);
    let updated = draw(&mut ed, size, vec![], controls);
    let n = 2;
    assert!(
        updated
            .iter()
            .any(|(s, _)| s == &crate::tf!("Фраз для перевода · {n}"))
    );
    assert_eq!(Plan::new(&ed, "en", CaptionMode::Both).todo, [1, 2]);

    ed.e.subs.pop();
    ed.translation.refresh_all = false;
    ed.translation.mode = CaptionMode::Translated;
    let before = ed.e.subs.clone();
    let no_models = |ed: &mut EditorUi, ui: &mut Ui, p: &Pal| ed.translation_dialog(ui, p, false);
    for _ in 0..3 {
        draw(&mut ed, size, vec![], no_models);
    }
    let apply = w::test_button_rect(&ed.ctx, "Применить").unwrap().center();
    click(&mut ed, size, apply, no_models);
    assert!(!ed.translation.open && !ed.translating());
    assert_eq!(ed.e.caption_mode, CaptionMode::Translated);
    assert_eq!(ed.e.subs, before);
}

#[test]
fn translation_panel_rebuild_cancel_preserves_text_and_undo_state() {
    let mut ed = editor();
    translated(&mut ed);
    let size = vec2(336., 384.);
    ed.translation.confirm_rebuild = Some(1);
    let before = ed.e.subs.clone();
    let steps = ed.undo.len();
    let dialog = |ed: &mut EditorUi, ui: &mut Ui, p: &Pal| ed.rebuild_translation_dialog(ui, p);
    for _ in 0..4 {
        draw(&mut ed, size, vec![], dialog);
    }
    let cancel = w::test_button_rect(&ed.ctx, "Отмена").unwrap();
    let confirm = w::test_button_rect(&ed.ctx, "Пересобрать").unwrap();
    assert!(Rect::from_min_size(Pos2::ZERO, size).contains_rect(cancel.union(confirm)));
    assert!(!confirm.intersects(cancel));
    click(&mut ed, size, cancel.center(), dialog);
    assert_eq!(ed.translation.confirm_rebuild, None);
    assert_eq!(ed.e.subs, before);
    assert_eq!(ed.undo.len(), steps);
}

#[test]
fn translation_panel_loading_shows_model_then_translation_not_a_static_zero() {
    let mut ed = editor();
    let (_sender, result) = mpsc::channel();
    let ready = Arc::new(AtomicBool::new(false));
    let checked = Arc::new(AtomicUsize::new(0));
    ed.translation.job = Some(Job {
        plan: Plan::new(&ed, "en", CaptionMode::Both),
        result,
        stop: Arc::new(AtomicBool::new(false)),
        done: Arc::new(AtomicUsize::new(0)),
        ready: ready.clone(),
        checked: checked.clone(),
    });
    let size = vec2(256., 360.);
    let controls = |ed: &mut EditorUi, ui: &mut Ui, p: &Pal| ed.translation_controls(ui, p);
    for (started, percent, label) in [
        (false, 0, "Готовлю Qwen…"),
        (false, 43, "Проверяю Qwen · 43%"),
        (false, 100, "Запускаю Qwen…"),
        (true, 100, "Перевожу субтитры…"),
    ] {
        checked.store(percent, Ordering::Relaxed);
        ready.store(started, Ordering::Release);
        let labels = draw(&mut ed, size, vec![], controls);
        let text = labels
            .iter()
            .find(|(s, _)| s == crate::t(label))
            .expect(label)
            .1;
        let stop = w::test_button_rect(&ed.ctx, "Стоп").unwrap();
        assert!(stop.right() <= text.left() && text.right() <= size.x);
        assert!(
            labels
                .iter()
                .all(|(s, _)| !s.contains("0 из") && !s.contains("0 of"))
        );
    }
}

#[test]
fn caption_translation_compact_label_separates_languages_only() {
    let mut ed = editor();
    translated(&mut ed);
    let mut cue = ed.e.subs[0].clone();
    cue.text = "Ещё\r\nраз".into();
    let t = cue.translation.as_mut().unwrap();
    t.source = cue.text.clone();
    t.text = "Once\nmore".into();
    assert_eq!(ed.e.caption_label(&cue), "Ещё раз · Once more");
    assert_eq!(ed.e.visible_caption(&cue), "Ещё\r\nраз\nOnce\nmore");
    ed.e.caption_mode = CaptionMode::Translated;
    assert_eq!(ed.e.caption_label(&cue), "Once more");
    cue.text = "Теперь иначе".into();
    assert_eq!(ed.e.caption_label(&cue), "Теперь иначе");
}

#[test]
fn translation_panel_returning_from_setup_keeps_language_and_mode_without_starting_work() {
    let mut ed = editor();
    ed.translation.open = true;
    ed.translation.target = 2;
    ed.translation.mode = CaptionMode::Both;
    let size = vec2(332., 380.);
    let dialog = |ed: &mut EditorUi, ui: &mut Ui, p: &Pal| ed.translation_dialog(ui, p, false);
    for _ in 0..3 {
        draw(&mut ed, size, vec![], dialog);
    }
    let action = w::test_button_rect(&ed.ctx, "Включить нейросети").unwrap();
    click(&mut ed, size, action.center(), dialog);
    assert!(!ed.translation.open && !ed.translating());
    ed.open_translation();
    assert_eq!(ed.translation.target, 2);
    assert_eq!(ed.translation.mode, CaptionMode::Both);
    assert!(!ed.translating());
    ed.translation.open = false;
    ed.open_translation();
    assert_eq!(ed.translation.mode, CaptionMode::Translated);
}

#[test]
fn translation_panel_pending_job_warns_and_disables_speech_recognition() {
    let mut ed = editor();
    ed.e.has_audio = true;
    let (_sender, result) = mpsc::channel();
    ed.translation.job = Some(Job {
        plan: Plan::new(&ed, "en", CaptionMode::Both),
        result,
        stop: Arc::new(AtomicBool::new(false)),
        done: Arc::new(AtomicUsize::new(0)),
        ready: Arc::new(AtomicBool::new(false)),
        checked: Arc::new(AtomicUsize::new(0)),
    });
    let tools = |ed: &mut EditorUi, ui: &mut Ui, p: &Pal| ed.tool_subs(ui, p);
    let status = |ed: &EditorUi| {
        ed.ctx
            .data(|d| d.get_temp::<bool>(egui::Id::unique("caption_transcribe_enabled")))
    };
    let size = vec2(260., 940.);
    let labels = draw(&mut ed, size, vec![], tools);
    assert_eq!(status(&ed), Some(false));
    assert!(
        labels
            .iter()
            .any(|(s, _)| s == crate::t("Правки субтитров остановят перевод."))
    );
    assert!(ed.translating());
    ed.stop_translation();
    let idle = draw(&mut ed, size, vec![], tools);
    assert_eq!(status(&ed), Some(true));
    assert!(
        !idle
            .iter()
            .any(|(s, _)| s == crate::t("Правки субтитров остановят перевод."))
    );
}
