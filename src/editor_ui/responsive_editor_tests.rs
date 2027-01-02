use super::*;
use egui::{
    Event as Input, Modifiers, PointerButton, RawInput,
    epaint::{ClippedShape, Shape},
};

#[test]
fn subsecond_clock_distinguishes_the_export_boundary_and_a_single_frame() {
    assert_eq!(clock_time(1. / 30., 1. / 30.), "0:00.033");
    assert_eq!(clock_time(0.4999, 0.4999), "0:00.499");
    assert_eq!(clock_time(0.5, 0.5), "0:00.500");
    assert_eq!(clock_time(0.0, 0.5), "0:00.000");
    assert_eq!(clock_time(0.5, 120.), "0:00.5");
}

#[test]
fn older_drafts_remain_reachable_without_a_catalog_row_or_history() {
    let mut editor = test_editor();
    let make = || Draft {
        recording: None,
        source: None,
        edit: Edit {
            path: "D:/clips/session.mp4".into(),
            dur: 9.,
            a: 0.,
            b: 9.,
            markers: vec![5.],
            ..Default::default()
        },
        desc: String::new(),
        baseline: String::new(),
        position: 0.,
        sub_per: 2,
    };
    editor.drafts.clear();
    editor.drafts.insert("old".into(), make());
    editor.drafts.insert("listed".into(), make());
    let catalog = [Clip {
        id: "listed".into(),
        ..Default::default()
    }];
    super::projects::recover_missing_cards(&mut editor.drafts, &catalog);
    let mut cards = editor.recording_drafts();
    let detached = cards.next().unwrap();
    assert_eq!(detached.id, "old");
    assert_eq!(detached.title, "session");
    assert_eq!(detached.src, "D:/clips/session.mp4");
    assert!(cards.next().is_none());
    assert_eq!(editor.drafts["old"].edit.markers, [5.0]);
    assert!(editor.drafts["listed"].recording.is_none());
}

#[test]
fn successful_resets_are_reconciled_per_item_and_after_a_retry() {
    let mut editor = test_editor();
    editor.drafts.clear();
    editor.draft_result("done", Ok(()));
    editor.draft_result("locked", Err(std::io::ErrorKind::PermissionDenied.into()));
    assert_eq!(editor.take_removed_drafts(), ["done".to_owned()].into());
    editor.draft_result("locked", Ok(()));
    assert_eq!(editor.take_removed_drafts(), ["locked".to_owned()].into());
    assert!(editor.take_removed_drafts().is_empty());
}

#[test]
fn group_selection_keeps_old_queue_until_a_readable_clip_opens() {
    let d = crate::live::SessionDir::new("open-group").unwrap();
    let file = d.0.join("b.mp4");
    std::fs::write(&file, b"local video").unwrap();
    let mut editor = test_editor();
    let row = |id: &str| {
        let path = d.0.join(format!("{id}.mp4")).display().to_string();
        Clip {
            id: id.into(),
            src: path.clone(),
            files: vec![path],
            ..Default::default()
        }
    };
    editor.queue = vec![row("old")];
    let selection = vec![row("a"), row("b")];
    assert!(editor.group_start(&selection[..1]).is_none());
    let (clip, path) = editor.group_start(&selection).unwrap();
    assert_eq!(clip.id, "b");
    assert_eq!(std::path::Path::new(&path), file);
    assert_eq!(editor.queue[0].id, "old");
    assert!(editor.commit_queue(clip, Some(selection)));
    assert_eq!(editor.queue[0].id, "a");
    assert_eq!(editor.queue[1].id, "b");
}

#[test]
fn overlapping_imports_drag_without_jumping_or_resizing_other_cues() {
    let mut ed = test_editor();
    ed.e.subs = vec![
        Phrase {
            translation: None,
            speaker: 0,
            t0: 0.63,
            t1: 1.7,
            text: "A".into(),
        },
        Phrase {
            translation: None,
            speaker: 0,
            t0: 0.63,
            t1: 4.6,
            text: "B".into(),
        },
    ];
    ed.held_caption_rows = ed.caption_layout().freeze();
    ed.line_drag = Some(LineDrag::Sub(1, 0, 0.));
    ed.drag_sub(1, 0, 0.70);
    assert_eq!(ed.e.subs[1].t0, 0.70);
    assert!((ed.e.subs[1].t1 - 4.67).abs() < 1e-8);
    ed.line_drag = None;
    ed.drag_sub(0, 2, 1.9);
    assert_eq!(ed.e.subs[0].t1, 1.9);
    assert_eq!(ed.e.subs[1].t0, 0.70);
    ed.drag_sub(0, 1, 2.);
    assert!(ed.e.subs[0].t0 <= ed.e.subs[1].t0);
}

pub(super) fn test_editor() -> EditorUi {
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
    ed.e.dur = 10.;
    ed.e.b = 10.;
    ed.e.path = "responsive-editor-fixture.mp4".into();
    ed.e.size = (1920, 1080);
    ed.clip = Some(Clip {
        id: "responsive-editor-fixture".into(),
        title: "Тестовый клип".into(),
        ..Default::default()
    });
    ed.draft_baseline = draft_stamp(&ed.e, &ed.desc);
    ed
}

fn frame(ed: &mut EditorUi, width: f32, events: Vec<Input>) -> egui::FullOutput {
    let ctx = ed.ctx.clone();
    let p = w::palette("dark");
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 620.))),
        events,
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| ed.show(ui, &p, false));
    // Headless input test: render commands are inspected, no GPU painter owns the textures.
    out.textures_delta.clear();
    out
}

fn locate(shapes: &[ClippedShape], candidate: &str) -> Option<Pos2> {
    fn find(shape: &Shape, clip: Rect, candidate: &str) -> Option<Pos2> {
        match shape {
            Shape::Text(t) if t.galley.job.text.contains(candidate) => {
                let center = t.pos + t.galley.rect.center().to_vec2();
                clip.contains(center).then_some(center)
            }
            Shape::Vec(group) => group.iter().find_map(|s| find(s, clip, candidate)),
            _ => None,
        }
    }
    shapes.iter().find_map(|s| find(&s.shape, s.clip_rect, candidate))
}

fn click(ed: &mut EditorUi, width: f32, at: Pos2) -> egui::FullOutput {
    let button = |pressed| Input::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    frame(ed, width, vec![Input::PointerMoved(at), button(true)]);
    frame(ed, width, vec![Input::PointerMoved(at), button(false)])
}

#[test]
fn favorite_actions_are_fully_visible_after_opening_and_resizing() {
    for (width, keys) in [
        (1024., vec![]),
        (1360., vec!["frames"]),
        (1024., vec!["frames", "text", "captions", "media"]),
        (1360., vec!["text", "captions", "media", "image"]),
    ] {
        let mut ed = test_editor();
        let ctx = ed.ctx.clone();
        ed.store.lock().unwrap().cfg.editor_favorites =
            keys.into_iter().map(str::to_owned).collect();
        frame(&mut ed, width, vec![]);
        let trigger = w::test_button_rect(&ctx, "Избранные инструменты").unwrap();
        click(&mut ed, width, trigger.center());
        for w in [width, 1024., 1360.] {
            frame(&mut ed, w, vec![]);
            frame(&mut ed, w, vec![]);
            let rect = w::test_button_rect(&ctx, "Выбрать инструменты").unwrap();
            assert!(rect.height() >= crate::w::CTL_H - 0.5, "clipped at {w} {rect:?}");
            assert!(rect.left() >= 0. && rect.right() <= w, "outside {w} {rect:?}");
        }
        let choose = w::test_button_rect(&ctx, "Выбрать инструменты").unwrap();
        click(&mut ed, 1360., choose.center());
        frame(&mut ed, 1360., vec![]);
        assert!(w::test_button_rect(&ctx, "Готово").is_some());
        assert!(w::test_button_rect(&ctx, "Выбрать инструменты").is_none());
    }
}

#[test]
fn favorite_tools_add_remove_and_reopen_from_the_title_or_toolbar() {
    for width in [320., 680., 820., 1240.] {
        let mut ed = test_editor();
        let ctx = ed.ctx.clone();
        let target = |label: &str| {
            let rect = w::test_button_rect(&ctx, label).unwrap_or_else(|| panic!("missing {label} at {width}"));
            assert!(rect.left() >= 0. && rect.right() <= width && rect.width() >= 24., "{rect:?}");
            rect.center()
        };
        frame(&mut ed, width, vec![]);
        let history = ed.undo.len();
        click(&mut ed, width, target("Избранные инструменты"));
        frame(&mut ed, width, vec![]);
        click(&mut ed, width, target("Добавить «Рамки»"));
        assert_eq!(ed.store.lock().unwrap().cfg.editor_favorites, ["frames"]);
        assert!(ed.take_preferences_changed());
        assert!(!ed.take_preferences_changed());
        frame(&mut ed, width, vec![]);
        click(&mut ed, width, target("Убрать «Рамки» из избранного"));
        assert!(ed.store.lock().unwrap().cfg.editor_favorites.is_empty());
        assert!(ed.take_preferences_changed());
        assert_eq!(ed.undo.len(), history);
    }
}

#[test]
fn favorite_menu_activates_from_the_keyboard_and_escape_only_closes_the_menu() {
    let mut ed = test_editor();
    let ctx = ed.ctx.clone();
    let width = 1240.;
    ed.set_tracks_expanded(true);
    let key = |key| vec![Input::Key {
        key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE,
    }];
    frame(&mut ed, width, vec![]);
    let opener = ed.guide.buttons[0];
    ctx.memory_mut(|m| m.request_focus(opener));
    frame(&mut ed, width, key(egui::Key::Space));
    frame(&mut ed, width, vec![]);
    assert!(egui::Popup::is_any_open(&ctx));
    assert!(!ed.watching() && ed.store.lock().unwrap().cfg.editor_favorites.is_empty());
    frame(&mut ed, width, key(egui::Key::Enter));
    assert_eq!(ed.store.lock().unwrap().cfg.editor_favorites, ["frames"]);
    frame(&mut ed, width, key(egui::Key::Escape));
    frame(&mut ed, width, vec![]);
    assert!(!egui::Popup::is_any_open(&ctx));
    assert_eq!(ctx.memory(|m| m.focused()), Some(opener));
    assert!(ed.tracks_expanded);
}

#[test]
fn favorite_picker_reaches_another_tool_in_a_narrow_window_in_both_languages() {
    use crate::i18n::{self, Language};
    for language in [Language::Ru, Language::En] {
        i18n::set(language);
        let width = 320.;
        let mut ed = test_editor();
        let ctx = ed.ctx.clone();
        let press = |ed: &mut EditorUi, key: &str| {
            frame(ed, width, vec![]);
            let rect = w::test_button_rect(&ctx, key).unwrap_or_else(|| panic!("missing {key} in {language:?}"));
            assert!(rect.left() >= 0. && rect.right() <= width && rect.width() >= 24., "{rect:?}");
            click(ed, width, rect.center());
        };
        press(&mut ed, crate::t("Избранные инструменты"));
        press(&mut ed, "Выбрать инструменты");
        let picker = frame(&mut ed, width, vec![]);
        let item = locate(&picker.shapes, crate::t("Надписи")).expect("visible second checkbox");
        click(&mut ed, width, item);
        assert_eq!(ed.store.lock().unwrap().cfg.editor_favorites, ["text"]);
        press(&mut ed, "Готово");
        press(&mut ed, crate::t("Избранные инструменты"));
        press(&mut ed, crate::t("Надписи"));
        assert_eq!((ed.tool, ed.narrow_page), (1, 1));
        assert!(ed.e.texts.is_empty());
    }
    i18n::set(Language::Ru);
}

#[test]
fn chat_review_reveals_the_transcript_in_narrow_and_hidden_inspectors() {
    use crate::chat_lines::{ChatLine, ReadFrom};
    for (width, expanded) in [(700., false), (820., false), (1240., true), (1240., false)] {
        let mut ed = test_editor();
        let clip = ed.clip.as_mut().unwrap();
        let row = ChatLine::new(0., "Reader", "sync_probe", None).unwrap();
        clip.rest.insert("chat_lines".into(), serde_json::to_value([row]).unwrap());
        ed.chat = super::chat::Panel::open(clip);
        let original = draft_stamp(&ed.e, &ed.desc);
        for request in [ReadFrom::Current, ReadFrom::At(0.)] {
            ed.set_tool(1, 0.);
            ed.narrow_page = 0;
            ed.tracks_expanded = expanded;
            ed.tracks_sidebar_tab = 1;
            ed.tracks_sidebar = false;
            ed.output_options = true;
            ed.preview_mode(Some(0));
            ed.open_chat_view(request);
            assert!(ed.editing_chat() && ed.tracks_sidebar);
            assert_eq!((ed.tracks_sidebar_tab, ed.tracks_preview, ed.narrow_page), (0, 1, 1));
            assert_eq!(ed.narrow_tool_view, Some((CHAT_TOOL, 1)));
            assert_eq!(ed.large_preview, None);
            frame(&mut ed, width, vec![]);
            let out = frame(&mut ed, width, vec![]);
            assert!(locate(&out.shapes, "sync_probe").is_some(), "width {width}, expanded {expanded}");
            assert_eq!(draft_stamp(&ed.e, &ed.desc), original);
        }
    }
}

#[test]
fn favorite_nested_tool_reveals_the_existing_inspector_in_every_layout() {
    for width in [460., 820., 1240.] {
        let mut ed = test_editor();
        ed.store.lock().unwrap().cfg.editor_favorites = vec!["subtitle_style".into()];
        ed.narrow_page = 2;
        ed.tracks_sidebar_tab = 1;
        ed.tracks_sidebar = false;
        ed.output_options = true;
        ed.preview_mode(Some(0));
        let original = draft_stamp(&ed.e, &ed.desc);
        frame(&mut ed, width, vec![]);
        if width < EDITOR_REFLOW_WIDTH {
            let menu = w::test_button_rect(&ed.ctx, "Избранные инструменты").unwrap().center();
            click(&mut ed, width, menu);
            frame(&mut ed, width, vec![]);
        }
        let shortcut = w::test_button_rect(&ed.ctx, "Вид субтитров").unwrap().center();
        click(&mut ed, width, shortcut);
        frame(&mut ed, width, vec![]);
        assert_eq!(ed.tool, 2);
        assert!(ed.sub_style_open && !ed.output_options && ed.tracks_sidebar);
        assert_eq!(ed.tracks_sidebar_tab, 0);
        assert_eq!(ed.narrow_page, 1);
        assert_eq!(ed.large_preview, (width >= EDITOR_REFLOW_WIDTH).then_some(1));
        assert_eq!(original, draft_stamp(&ed.e, &ed.desc));
    }
}

#[test]
fn inspector_slider_and_caption_rows_stay_inside_their_panel() {
    let mut ed = test_editor();
    let p = w::palette("dark");
    let ctx = ed.ctx.clone();
    w::apply_style(&ctx, &p);
    ed.sub_style_open = true;
    ed.e.sub.plate = true;
    for (width, brightness) in [(240., -100), (280., 0), (344., 100)] {
        ed.e.look.bright = brightness;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 1400.))),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            ui.set_width(width);
            ed.tool_look(ui, &p);
            ed.sub_style(ui, &p);
            assert!(ui.min_rect().width() <= width + 1., "width {width}, {:?}", ui.min_rect());
        }).textures_delta.clear();
    }
}

#[test]
fn inspector_custom_colour_wheel_shares_the_last_row() {
    let ctx = egui::Context::default();
    let count = paint::COLORS.len() + 1;
    for width in [158., 170., 200., 208., 256.] {
        ctx.run_ui(RawInput::default(), |ui| {
            ui.set_width(width);
            ui.horizontal_wrapped(|ui| {
                tools::swatch_grid(ui, count);
                let mut row = 0.;
                for i in 0..count {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(28.), Sense::hover());
                    if i == count - 1 {
                        assert_eq!(r.top(), row, "orphan wheel at width {width}");
                    }
                    row = r.top();
                }
            });
        }).textures_delta.clear();
    }
}

#[test]
fn inline_board_has_one_view_local_history_and_safe_escape() {
    let mut ed = test_editor();
    ed.e.path.clear(); // Never address an actual decoder or a real file.
    ed.active_source =
        Some(serde_json::from_value(serde_json::json!({"sha256":vec![0u8;32],"bytes":20})).unwrap());
    ed.player.pos = 4.;
    ed.start_board();
    let original = ed.undo.len();
    let key = |key, modifiers| {
        vec![
            Input::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers,
            },
            Input::Key {
                key,
                physical_key: None,
                pressed: false,
                repeat: false,
                modifiers,
            },
        ]
    };
    for width in [320., 460., 680., 780., 980., 1240.] {
        let view = frame(&mut ed, width, vec![]);
        for name in ["Выйти", "Применить", "Ещё", "0:04.0 / 0:10.0"] {
            assert!(locate(&view.shapes, name).is_some(), "missing {name} at {width}");
        }
        for name in ["Экспорт", "Что получится", "Результат"] {
            assert!(locate(&view.shapes, name).is_none(), "stale {name} at {width}");
        }
        assert!(ed.ctx.memory(|m| m.top_modal_layer()).is_none());
    }
    frame(&mut ed, 680., key(egui::Key::S, Modifiers::NONE));
    assert!(ed.background_jobs_active());
    assert!(ed.export_request().is_none());
    frame(&mut ed, 680., key(egui::Key::Z, Modifiers::CTRL));
    assert!(!ed.background_jobs_active());
    frame(&mut ed, 680., key(egui::Key::Y, Modifiers::CTRL));
    assert!(ed.background_jobs_active());
    assert!(!ed.can_leave_board());
    let question = frame(&mut ed, 680., vec![]);
    assert!(locate(&question.shapes, "Продолжить монтаж").is_some());
    frame(&mut ed, 680., key(egui::Key::Escape, Modifiers::NONE));
    assert!(ed.on_board());
    let active = frame(&mut ed, 680., vec![]);
    assert!(locate(&active.shapes, "Продолжить монтаж").is_none());
    let at = locate(&active.shapes, "Выйти").unwrap();
    click(&mut ed, 680., at);
    let question = frame(&mut ed, 680., vec![]);
    let close = locate(&question.shapes, "Закрыть без сохранения").unwrap();
    click(&mut ed, 680., close);
    assert!(!ed.on_board());
    assert_eq!(ed.undo.len(), original);
}

#[test]
fn transport_preserves_trim_and_insert_labels_when_widened_in_both_languages() {
    use crate::i18n::{self, Language};
    for language in [Language::Ru, Language::En] {
        i18n::set(language);
        let mut ed = test_editor();
        ed.e.has_audio = true;
        // Include both sides of the old one-line breakpoint and a full HD window.
        for width in [1024., 1100., 1280., 1366., 1440., 1536., 1600., 1920., 1024.] {
            let view = frame(&mut ed, width, vec![]);
            let mut labels = Vec::new();
            for label in ["Начало здесь", "Конец здесь", "Разделить", "Вставить видео", "Звук", "Ещё"] {
                let at = locate(&view.shapes, crate::t(label))
                    .unwrap_or_else(|| panic!("missing {label} at {width}, {language:?}"));
                assert!(at.x >= 0. && at.x < width && at.y < 620., "{label} {at:?}");
                labels.push(at);
            }
            assert!(labels[0].x < labels[1].x && (labels[0].y - labels[1].y).abs() <= 1.);
            assert!(labels[2].x < labels[3].x && (labels[2].y - labels[3].y).abs() <= 1.);
        }
    }
    i18n::set(Language::Ru);
}

#[test]
fn editor_transport_always_has_clock_but_only_changed_output_has_summary() {
    let mut ed = test_editor();
    for width in [460., 680., 960., 1240.] {
        let view = frame(&mut ed, width, vec![]);
        assert!(
            locate(&view.shapes, "0:00.0 / 0:10.0").is_some(),
            "no timer at {width}"
        );
        assert!(locate(&view.shapes, "Сейчас ").is_none());
        assert!(locate(&view.shapes, "Итог ").is_none());
    }
    ed.e.speed = 2.;
    let view = frame(&mut ed, 1240., vec![]);
    assert!(locate(&view.shapes, "Итог ").is_some());
}

#[test]
fn narrow_editor_tabs_keep_clip_and_controls_accessible() {
    let mut ed = test_editor();
    let width = 680.;
    let first = frame(&mut ed, width, vec![]);
    assert!(locate(&first.shapes, "Экспорт MP4").is_some());
    assert_eq!(ed.narrow_page, 0);
    assert!(locate(&first.shapes, "Смотреть").is_some());
    let at = locate(&first.shapes, "Инструменты").expect("visible tools tab");
    let tools = click(&mut ed, width, at);
    assert_eq!(ed.narrow_page, 1);
    assert!(locate(&tools.shapes, "Рамки").is_some());
    let at = locate(&tools.shapes, "Итоговый кадр").expect("visible contextual result");
    let other = click(&mut ed, width, at);
    assert_eq!(ed.narrow_tool_view, Some((0, 1)));
    assert_eq!(ed.narrow_page, 1);
    let at = locate(&other.shapes, "Результат").expect("visible result tab");
    let result = click(&mut ed, width, at);
    assert_eq!(ed.narrow_page, 2);
    assert!(locate(&result.shapes, "Что получится").is_some());
    assert!(locate(&result.shapes, "Экспорт MP4").is_some());
    let wide = frame(&mut ed, 1240., vec![]);
    assert!(locate(&wide.shapes, "Что получится").is_some());
    assert!(locate(&wide.shapes, "Развернуть дорожки").is_none());
    let view = locate(&wide.shapes, "Вид").expect("visible view menu");
    click(&mut ed, 1240., view);
    let menu = frame(&mut ed, 1240., vec![]);
    assert!(locate(&menu.shapes, "Развернуть дорожки").is_some());
    click(&mut ed, 1240., view);
    let narrow_again = frame(&mut ed, width, vec![]);
    assert!(locate(&narrow_again.shapes, "Монтаж").is_some());
    assert_eq!(ed.narrow_page, 2);
    assert_eq!(ed.e.path, "responsive-editor-fixture.mp4");
    assert_eq!(ed.e.b, 10.);
}

#[test]
fn escape_dismisses_one_layer_at_a_time_in_the_full_editor() {
    let mut ed = test_editor();
    let width = 1360.;
    let key = |pressed| {
        vec![Input::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]
    };
    ed.toggle_cinema();
    frame(&mut ed, width, vec![]);
    assert!(ed.full_window());
    let id = egui::Id::unique("focused-note");
    let ctx = ed.ctx.clone();
    let mut text_frame = ctx.run_ui(RawInput::default(), |ui| {
        ui.add(egui::TextEdit::singleline(&mut String::new()).id(id))
            .request_focus();
    });
    text_frame.textures_delta.clear();
    assert!(ctx.text_edit_focused());
    ed.screen.text_focus = Some(id);
    frame(&mut ed, width, key(true));
    assert!(!ctx.text_edit_focused());
    assert!(ed.full_window(), "dismissing text must not also exit editing");
    frame(&mut ed, width, key(false));
    ed.preview_mode(Some(1));
    frame(&mut ed, width, key(true));
    assert!(ed.large_preview.is_none());
    assert!(
        ed.full_window(),
        "Esc in the enlarged monitor returns to both panels"
    );
    frame(&mut ed, width, key(false));
    frame(&mut ed, width, key(true));
    assert!(!ed.full_window());
}

#[test]
fn cut_duration_matches_the_applied_range_and_restore_survives_reflow() {
    use crate::i18n::{self, Language};
    for language in [Language::Ru, Language::En] {
        i18n::set(language);
        for width in [320., 680., 1178., 1360.] {
            let mut ed = test_editor();
            ed.e.a = 1.5;
            ed.e.b = 9.967;
            ed.player.pos = 8.53;
            let pending = ed.range_at(ed.player.pos, true);
            assert!((pending.t0 - 7.).abs() < 1e-6);
            assert!((pending.t1 - pending.t0 - 1.467).abs() < 1e-6);
            let end = ed.range_at(ed.e.b, true);
            assert!((end.t1 - end.t0 - 0.5).abs() < 1e-6);
            let view = frame(&mut ed, width, vec![]);
            let duration = w::time_label(1.467, 3);
            let cut = locate(&view.shapes, &duration).expect("duration without hover");
            let button = ed.ctx.read_response(ed.timeline_tools.keys[0].unwrap()).unwrap();
            assert!(button.rect.contains(cut) && button.rect.right() <= width);
            frame(&mut ed, width, vec![Input::PointerMoved(cut)]);
            assert!(ed.e.ranges.is_empty());
            click(&mut ed, width, cut);
            assert_eq!(ed.e.ranges.as_slice(), &[pending]);
            let view = frame(&mut ed, width, vec![]);
            let undo = locate(&view.shapes, crate::t("Вернуть кусок")).expect("restore after cut");
            click(&mut ed, width, undo);
            assert!(ed.e.ranges.is_empty() && ed.time_sel.is_none());
        }
    }
    i18n::set(Language::Ru);
}

#[test]
fn ruler_centres_the_ink_on_each_tick_and_keeps_both_ends_visible() {
    let mut ed = test_editor();
    let ctx = ed.ctx.clone();
    let p = w::palette("light");
    for width in [360., 704.] {
        for (zoom, start) in [(1., 0.), (2., 5.)] {
            ed.timeline_zoom = zoom;
            ed.timeline_start = start;
            let mut origin = Pos2::ZERO;
            let mut view = ctx.run_ui(RawInput::default(), |ui| {
                origin = ui.next_widget_position();
                ed.timeline_with_ruler(ui, &p, width, None);
            });
            view.textures_delta.clear();
            let mut ticks = Vec::new();
            let mut right = origin.x;
            for item in &view.shapes {
                let Shape::Text(line) = &item.shape else { continue };
                let ink = line.galley.mesh_bounds.translate(line.pos.to_vec2());
                if ink.center().y > origin.y + 12. { continue; }
                let Some(t) = w::parse_time(&line.galley.job.text) else { continue };
                let tick = origin.x + 8. + (width - 16.) * ((t - start) * zoom / ed.e.dur) as f32;
                assert!(ink.left() >= right && ink.right() <= origin.x + width, "{ink:?}");
                if t > start && t < ed.e.dur {
                    assert!((ink.center().x - tick).abs() <= 1., "time {t}: {ink:?}, tick {tick}");
                }
                right = ink.right() + w::GAP_XS - 0.5;
                ticks.push(t);
            }
            assert!(ticks.len() >= 3);
            assert_eq!(ticks.first(), Some(&start));
            assert_eq!(ticks.last(), Some(&ed.e.dur));
        }
    }
}

#[test]
fn compact_toolbar_keeps_primary_actions_and_keyboard_focus() {
    let mut ed = test_editor();
    ed.e.has_audio = true;
    let width = 680.;
    let key = |key| {
        vec![Input::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        }]
    };
    let base = frame(&mut ed, width, vec![]);
    for label in ["Смотреть", "Вырезать кусок", "Звук", "Ещё"] {
        assert!(locate(&base.shapes, label).is_some(), "missing visible {label}");
    }
    for label in ["Убрать звук", "Громкость клипа", "Найти паузы", "1.5×"]
    {
        assert!(
            locate(&base.shapes, label).is_none(),
            "{label} leaked out of groups"
        );
    }

    let ctx = ed.ctx.clone();
    let audio_key = ed.timeline_tools.keys[1].unwrap();
    ctx.memory_mut(|m| m.request_focus(audio_key));
    frame(&mut ed, width, key(egui::Key::Space));
    assert!(
        ed.timeline_tools.open == Some(TimelineGroup::Audio),
        "Space must open the focused group, not playback"
    );
    let audio_ui = frame(&mut ed, width, vec![]);
    let close_focus = ctx.memory(|m| m.focused());
    assert!(close_focus.is_some() && close_focus != Some(audio_key));
    assert!(locate(&audio_ui.shapes, "Громкость клипа").is_some());
    assert!(locate(&audio_ui.shapes, "Найти паузы").is_none());
    frame(&mut ed, width, key(egui::Key::Tab));
    assert_ne!(
        ctx.memory(|m| m.focused()),
        close_focus,
        "Tab must enter Audio controls"
    );
    let more = ed.timeline_tools.keys[2].unwrap();
    frame(&mut ed, width, key(egui::Key::Escape));
    frame(&mut ed, width, vec![]);
    assert!(ed.timeline_tools.open.is_none());
    assert_eq!(
        ctx.memory(|m| m.focused()),
        Some(audio_key),
        "Escape returns to the opener"
    );
    ctx.memory_mut(|m| m.request_focus(more));
    frame(&mut ed, width, key(egui::Key::Enter));
    let more_ui = frame(&mut ed, width, vec![]);
    assert!(ed.timeline_tools.open == Some(TimelineGroup::More));
    assert!(locate(&more_ui.shapes, "Найти паузы").is_some());
    let target = locate(&more_ui.shapes, "1.5×").expect("speed choice is visible in More");
    click(&mut ed, width, target);
    assert_eq!(ed.e.speed, 1.5);
    frame(&mut ed, width, key(egui::Key::Escape));
    let idle = frame(&mut ed, width, vec![]);
    let at = locate(&idle.shapes, "Звук").unwrap();
    click(&mut ed, width, at);
    let audio = frame(&mut ed, width, vec![]);
    let at = locate(&audio.shapes, "Убрать звук").unwrap();
    click(&mut ed, width, at);
    assert_eq!(ed.e.ranges.len(), 1);
    assert!(!ed.e.ranges[0].cut);
    assert!(ed.timeline_tools.open.is_none());
}

#[test]
fn closed_toolbar_processes_pause_search_and_only_review_can_add_ranges() {
    let mut ed = test_editor();
    ed.e.has_audio = true;
    let (tx, rx) = std::sync::mpsc::channel();
    ed.pause_scan = Some((ed.silence_key(), rx, Arc::new(AtomicBool::new(false))));
    tx.send(Ok(vec![(2.0, 3.0)])).unwrap();
    let width = 680.;
    let idle = frame(&mut ed, width, vec![]);
    assert!(ed.timeline_tools.open.is_none());
    assert!(ed.pause_scan.is_none() && ed.pause_review.is_some());
    assert!(ed.e.ranges.is_empty());
    click(&mut ed, width, locate(&idle.shapes, "Ещё").unwrap());
    let review = frame(&mut ed, width, vec![]);
    click(
        &mut ed,
        width,
        locate(&review.shapes, "Добавить вырезки: 1").unwrap(),
    );
    assert_eq!(ed.e.ranges.len(), 1);
    assert!(ed.e.ranges[0].cut);
}

#[test]
fn compact_actions_and_ruler_remain_visible_with_a_tall_track_stack() {
    let mut ed = test_editor();
    ed.timeline_zoom = 2.0;
    ed.e.banners = vec![ed.bn_next.clone(); 16];
    let viewport = Rect::from_min_size(Pos2::ZERO, vec2(735.0, 480.0));
    let ctx = ed.ctx.clone();
    let p = w::palette("dark");
    let mut out = ctx.run_ui(
        RawInput {
            screen_rect: Some(viewport),
            ..Default::default()
        },
        |ui| ed.show(ui, &p, false),
    );
    out.textures_delta.clear();
    for label in ["Смотреть", "Вырезать кусок", "Звук", "Ещё", "0:"] {
        assert!(
            locate(&out.shapes, label).is_some_and(|at| viewport.contains(at)),
            "{label} needs to stay visible"
        );
    }
    assert!(ed.timeline_tools.keys[..3].iter().all(Option::is_some));
}

#[test]
fn export_error_leaves_the_transport_visible_on_a_short_screen() {
    let mut ed = test_editor();
    ed.export_id = ed.clip.as_ref().unwrap().id.clone();
    ed.e.banners = vec![ed.bn_next.clone(); 4];
    ed.e.subs.push(Phrase { translation: None, speaker: 0, t0: 0., t1: 1., text: "Подпись".into() });
    let _ = ed.finish_export(Err("Нет добавленного аудио.".into()));
    let viewport = Rect::from_min_size(Pos2::ZERO, vec2(1036., 500.));
    let ctx = ed.ctx.clone();
    let p = w::palette("dark");
    let mut out = ctx.run_ui(RawInput {screen_rect: Some(viewport), ..Default::default()}, |ui| ed.show(ui, &p, false));
    out.textures_delta.clear();
    assert!(locate(&out.shapes, "Скопировать диагностику").is_some());
    let play = locate(&out.shapes, "Смотреть").expect("play button");
    assert!(play.y + w::CTL_H / 2. <= viewport.bottom() + 1., "{play:?}");
}

#[test]
fn medium_editor_keeps_timeline_and_inspector_side_by_side() {
    let mut ed = test_editor();
    let width = 820.;
    let first = frame(&mut ed, width, vec![]);
    let source = locate(&first.shapes, "Исходник").expect("preview toggle");
    let inspector = locate(&first.shapes, "Инструменты").expect("inspector toggle");
    assert!(inspector.x > source.x + 300.);
    assert!(locate(&first.shapes, "Экспорт MP4").is_some());
    // The middle arrangement discloses clip settings while the timeline stays put.
    let at = locate(&first.shapes, "Клип").expect("clip settings toggle");
    let output = click(&mut ed, width, at);
    assert_eq!(ed.tracks_sidebar_tab, 1);
    assert_eq!(ed.tracks_preview, 1);
    assert!(locate(&output.shapes, "Исходник").is_some());
    assert!(locate(&output.shapes, "Название и хештеги").is_some());
    ed.export_id = ed.clip.as_ref().unwrap().id.clone();
    let _ = ed.finish_export(Err("Не хватает места.".into()));
    for w in [1240., 820., 680.] {
        let failure = frame(&mut ed, w, vec![]);
        assert!(locate(&failure.shapes, "Экспорт не завершён").is_some());
        assert!(locate(&failure.shapes, "Скопировать диагностику").is_some());
    }
}

fn output_panel(ed: &mut EditorUi) -> egui::FullOutput {
    let ctx = ed.ctx.clone();
    let p = w::palette("dark");
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1800., 1000.))),
        ..Default::default()
    };
    let mut out = ctx.run_ui(input, |ui| ed.saved_block(ui, &p));
    out.textures_delta.clear();
    out
}

#[test]
fn failed_export_does_not_reveal_a_previous_revision_in_output_controls() {
    let temp = crate::live::SessionDir::new("editor-old-export").unwrap();
    let old = temp.0.join("old.mp4");
    std::fs::write(&old, b"previous").unwrap();
    let mut ed = test_editor();
    ed.last_saved = Some(old.display().to_string());
    ed.saved_ok = true;
    ed.export_id = "another-project".to_owned();
    ed.finish_export(Err("Нет места".into()));
    assert!(ed.just_exported());
    assert_eq!(ed.available_export().as_deref(), old.to_str());

    ed.export_id = ed.current_clip_id().unwrap().to_owned();
    ed.finish_export(Err("Нет места".into()));

    let view = output_panel(&mut ed);
    assert!(locate(&view.shapes, "Экспорт не завершён").is_some());
    assert!(locate(&view.shapes, "Папка экспорта:").is_none());
    assert!(ed.available_export().is_none());
    assert!(!ed.just_exported());

    ed.export_error = None;
    let view = output_panel(&mut ed);
    assert!(locate(&view.shapes, "Последний доступный экспорт").is_some());
    assert!(locate(&view.shapes, "Клип сохранён").is_none());
    assert_eq!(ed.available_export().as_deref(), old.to_str());
}

#[test]
fn output_controls_show_the_actual_custom_folder_and_drop_missing_exports() {
    let temp = crate::live::SessionDir::new("editor-export-dir").unwrap();
    let custom = temp.0.join("one-off-folder");
    std::fs::create_dir(&custom).unwrap();
    let file = custom.join("result.mov");
    std::fs::write(&file, b"custom").unwrap();
    let mut ed = test_editor();
    ed.store.lock().unwrap().cfg.edited_dir = temp.0.join("default-folder").display().to_string();
    ed.last_saved = Some(file.display().to_string());
    ed.saved_ok = true;
    let view = output_panel(&mut ed);
    let actual = format!("Папка экспорта: {}", custom.display());
    assert!(locate(&view.shapes, &actual).is_some());
    assert!(locate(&view.shapes, "default-folder").is_none());
    assert!(locate(&view.shapes, "Клип сохранён").is_some());
    assert_eq!(ed.available_export().as_deref(), file.to_str());

    std::fs::remove_file(file).unwrap();
    let view = output_panel(&mut ed);
    assert!(locate(&view.shapes, "Нет доступного экспорта").is_some());
    assert!(locate(&view.shapes, "Папка по умолчанию").is_some());
    assert!(locate(&view.shapes, &actual).is_none());
    assert!(ed.available_export().is_none());
    assert!(!ed.just_exported());
}

#[test]
fn missing_unregistered_output_never_falls_back_to_the_previous_export() {
    let temp = crate::live::SessionDir::new("editor-pending-output").unwrap();
    let old = temp.0.join("old.mp4");
    let new = temp.0.join("new.mp4");
    std::fs::write(&old, b"previous").unwrap();
    std::fs::write(&new, b"pending").unwrap();
    let mut ed = test_editor();
    ed.last_saved = Some(old.display().to_string());
    ed.export_error = Some(ExportProblem {
        clip_id: ed.current_clip_id().unwrap().to_owned(),
        detail: String::new(),
        pending_output: Some(new.display().to_string()),
        registration_failed: true,
    });
    let view = output_panel(&mut ed);
    assert!(locate(&view.shapes, "Видео создано, но не в библиотеке").is_some());
    assert_eq!(ed.available_export().as_deref(), new.to_str());

    std::fs::remove_file(new).unwrap();
    let view = output_panel(&mut ed);
    assert!(locate(&view.shapes, "Файл недоступен").is_some());
    assert!(locate(&view.shapes, "Папка экспорта:").is_none());
    assert!(ed.available_export().is_none());
    assert_eq!(ed.last_saved.as_deref(), old.to_str());
    assert!(old.is_file());
}

#[test]
fn header_reveals_current_export_in_wide_and_narrow_views() {
    let mut ed = test_editor();
    let temp = crate::live::SessionDir::new("editor-reveal").unwrap();
    let file = temp.0.join("Готовый клип.mkv");
    std::fs::write(&file, b"fixture").unwrap();
    let path = file.to_string_lossy().to_string();
    ed.clip.as_mut().unwrap().files = vec!["source.mp4".into()];
    assert!(ed.exported_file().is_none());
    ed.export_id = ed.clip.as_ref().unwrap().id.clone();
    let result = RenderedClip {
        clip: Clip {
            files: vec![path.clone()],
            source: "Редактор".into(),
            ..Default::default()
        },
        has_recovery_record: false,
        description_warning: None,
    };
    ed.finish_export_with(Ok(result), |_, c| Ok(c));
    assert_eq!(ed.exported_file(), Some(path.as_str()));
    for width in [680., 940., 1366.] {
        let view = frame(&mut ed, width, vec![]);
        assert!(locate(&view.shapes, "В папке").is_some());
        assert!(locate(&view.shapes, "Экспорт MP4").is_some());
    }
    std::fs::remove_file(&file).unwrap();
    let closed = frame(&mut ed, 680., vec![]);
    assert!(locate(&closed.shapes, "В папке").is_none());
    assert!(locate(&closed.shapes, "Экспорт MP4").is_some());
    std::fs::write(&file, b"restored").unwrap();
    ed.last_saved = Some(path);
    ed.finish_export_with(Err("Ошибка".into()), |_, c| Ok(c));
    assert!(ed.exported_file().is_none());
}

#[test]
fn rendered_file_without_catalog_commit_is_warning_not_ready() {
    let temp = crate::live::SessionDir::new("editor-catalog-warning").unwrap();
    let file = temp.0.join("rendered.mp4");
    std::fs::write(&file, b"local synthetic artifact").unwrap();
    let mut ed = test_editor();
    let id = ed.clip.as_ref().unwrap().id.clone();
    ed.export_id = id.clone();
    ed.saved_ok = true; // pre-existing green state must not survive the failure
    let artifact = |has_recovery_record| RenderedClip {
        clip: Clip {
            files: vec![file.to_string_lossy().into_owned()],
            ..Default::default()
        },
        has_recovery_record,
        description_warning: None,
    };
    let reject = |_: &Shared, _: Clip| Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
    let pending = ed.finish_export_with(Ok(artifact(true)), reject);
    assert!(matches!(pending, Notice::Warning(ref msg) if msg.contains("Запись восстановления есть")));
    assert!(!ed.just_exported() && !ed.saved_ids.contains(&id));
    let problem = ed.export_error.as_ref().unwrap();
    assert_eq!(problem.title(), "Видео создано, но не в библиотеке");
    assert_eq!(problem.pending_output.as_deref(), file.to_str());
    assert_eq!(ed.exported_file(), file.to_str());
    let view = frame(&mut ed, 820., vec![]);
    assert!(locate(&view.shapes, "Видео создано, но не в библиотеке").is_some());
    assert!(locate(&view.shapes, "Клип сохранён").is_none());
    let unknown = ed.finish_export_with(Ok(artifact(false)), reject);
    assert!(
        matches!(unknown, Notice::Warning(ref msg) if msg.contains("Автоматическое восстановление не подтверждено"))
    );
    assert!(file.is_file());
}

#[test]
fn header_can_cancel_export_with_sidebar_closed_and_stays_visible_in_large_preview() {
    let mut ed = test_editor();
    ed.tracks_expanded = true;
    ed.tracks_sidebar = false;
    let width = 1240.;
    let job = Arc::new(crate::export_progress::Progress::default());
    ed.export_id = ed.clip.as_ref().unwrap().id.clone();
    ed.exporting = Some(job.clone());
    let layout = frame(&mut ed, width, vec![]);
    let at = locate(&layout.shapes, "Остановить экспорт").expect("global stop");
    assert!(!job.cancelled());
    let stopping = click(&mut ed, width, at);
    assert!(job.cancelled());
    assert!(locate(&stopping.shapes, "Останавливаю").is_some());
    ed.exporting = None;
    ed.preview_mode(Some(1));
    for w in [1240., 680.] {
        let view = frame(&mut ed, w, vec![]);
        assert!(locate(&view.shapes, "К дорожкам").is_some());
        assert!(locate(&view.shapes, "Экспорт MP4").is_some());
    }
}
