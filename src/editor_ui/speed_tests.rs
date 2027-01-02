use super::*;
#[test]
fn timeline_pointer_moves_and_resizes() {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let p = w::palette("dark");
    let store = Arc::new(std::sync::Mutex::new(store::Store {
        cfg: Default::default(),
        clips: vec![],
    }));
    let mut ed = EditorUi::new(
        store.clone(),
        Engine::new(store, crossbeam_channel::unbounded().0),
        ctx.clone(),
    );
    ed.e.dur = 10.0;
    ed.e.b = 10.0;
    ed.e.subs = vec![subs::Phrase {
        translation: None,
        speaker: 0,
        t0: 2.0,
        t1: 4.0,
        text: "Фраза".into(),
    }];
    ed.e.texts.push(Text {
        chat: None,
        text: "Тест".into(),
        font: String::new(),
        size: 50.0,
        color: "Белый".into(),
        x: 0.5,
        y: 0.5,
        anim: "Без анимации".into(),
        out: "Без анимации".into(),
        at: 1.0,
        length: None,
    });
    ed.e.banners.push(ed.bn_next.clone());
    ed.e.music = Some(edit::Music {
        path: "music.wav".into(),
        at: 1.0,
        from: 0.0,
        vol: 1.0,
        dur: 15.0,
        repeat: false,
        length: None,
    });
    ed.e.ranges = vec![edit::Range {
        t0: 4.0,
        t1: 6.0,
        cut: false,
        beep: 0.0,
        sound: Default::default(),
    }];
    ed.player.path = String::new();
    let frame = |ed: &mut EditorUi, events| {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(516.0, 220.0))),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| ed.timeline(ui, &p, 516.0))
            .textures_delta
            .clear();
    };
    let point = |t: f32, y: f32| pos2(8.0 + 50.0 * t, y);
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let drag = |ed: &mut EditorUi, y: f32, a: f32, b: f32| {
        let (start, end) = (point(a, y), point(b, y));
        frame(ed, vec![egui::Event::PointerMoved(start), button(start, true)]);
        frame(ed, vec![egui::Event::PointerMoved(end)]);
        let during = ed.timeline_position();
        frame(ed, vec![button(end, false)]);
        assert!(ed.line_drag.is_none());
        during
    };
    frame(&mut ed, vec![]);
    assert_eq!(drag(&mut ed, 14.0, 0.0, 7.0), 7.0);
    assert_eq!((ed.e.a, ed.e.b), (0.0, 10.0));
    drag(&mut ed, 116.0, 4.0, 5.0);
    assert_eq!(ed.e.subs[0].t1, 5.0);
    drag(&mut ed, 116.0, 2.0, 2.5);
    drag(&mut ed, 116.0, 3.0, 4.0);
    assert_eq!((ed.e.subs[0].t0, ed.e.subs[0].t1), (3.5, 6.0));
    drag(&mut ed, 58.0, 6.0, 4.0);
    assert_eq!(ed.e.banners[0].d, 3.0);
    drag(&mut ed, 85.0, 10.0, 8.0);
    assert_eq!(ed.e.texts[0].length, Some(7.0));
    drag(&mut ed, 150.0, 10.0, 7.0);
    assert_eq!(ed.e.music.as_ref().unwrap().length, Some(6.0));
    drag(&mut ed, 32.0, 4.0, 3.5);
    assert_eq!(ed.e.ranges[0].t0, 3.5);
    drag(&mut ed, 32.0, 0.0, 1.0);
    drag(&mut ed, 32.0, 10.0, 9.0);
    assert_eq!((ed.e.a, ed.e.b), (1.0, 9.0));
    ed.e.banners[0].pause = true;
    let here = drag(&mut ed, 14.0, 0.0, 3.0);
    assert!((here - 3.9).abs() < 0.001);
    assert!((ed.timeline_position() - here).abs() < 0.001);
    ed.e.a = 0.0;
    ed.e.b = 10.0;
    ed.e.banners[0].t = 9.5;
    ed.e.banners[0].d = 4.0;
    frame(&mut ed, vec![]);
    drag(&mut ed, 58.0, 9.5 / 1.4, 11.0 / 1.4);
    let bn = &ed.e.banners[0];
    assert!((bn.t - 9.9).abs() < 0.001 && (bn.t + bn.d - 13.5).abs() < 0.001);
    // Перенос обычного баннера через вставку в 5 с. Время на шкале 9 с,
    // в исходнике 4 с. При перетягивании за середину учитываем захват.
    ed.e.banners[0].t = 3.0;
    ed.e.banners[0].d = 5.0;
    let mut overlay = ed.bn_next.clone();
    overlay.t = 2.0;
    overlay.d = 1.0;
    overlay.pause = false;
    ed.e.banners.push(overlay);
    frame(&mut ed, vec![]);
    drag(&mut ed, 58.0, 2.5 / 1.5, 9.5 / 1.5);
    assert_eq!(ed.e.banners[1].t, 4.0);
    assert_eq!(ed.e.banners[1].t + ed.e.shift(1), 9.0);
    drag(&mut ed, 58.0, 10.0 / 1.5, 11.0 / 1.5);
    assert_eq!(ed.e.banners[1].d, 2.0);
    ed.e.banners[1].t = 2.0;
    ed.e.banners[1].d = 4.0;
    frame(&mut ed, vec![]);
    drag(&mut ed, 58.0, 2.0 / 1.5, 5.8 / 1.5);
    let overlay = &ed.e.banners[1];
    assert!(overlay.t > 2.9 && overlay.t < 3.0);
    assert!((overlay.t + ed.e.shift(1) + overlay.d - 6.0).abs() < 0.001);
    // Даже на одной вертикали с головкой должен нажиматься крестик.
    ed.e.banners.clear();
    ed.e.ranges = vec![edit::Range {
        t0: 4.9,
        t1: 5.1,
        cut: true,
        beep: 0.0,
        sound: Default::default(),
    }];
    ed.time_sel = Some(TimeSel::Range(0));
    ed.bn_hold = None;
    ed.player.pos = 5.0;
    frame(&mut ed, vec![]);
    drag(&mut ed, 8.0, 5.0, 5.0);
    assert!(ed.e.ranges.is_empty());
    assert_eq!(ed.player.pos, 5.0);
}

#[test]
fn narrow_editor_finishes_cut_drag_before_opening_the_inspector() {
    let mut ed = super::responsive_editor_tests::test_editor();
    ed.clip = None; // Never persist the synthetic edit as a project.
    ed.e.ranges = vec![edit::Range {
        t0: 3.,
        t1: 6.,
        cut: true,
        beep: 0.,
        sound: Default::default(),
    }];
    ed.hist_base = ed.e.clone();
    ed.hist_stamp = stamp(&ed.e);
    let ctx = ed.ctx.clone();
    let p = w::palette("dark");
    let frame = |ed: &mut EditorUi, events| {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(680., 620.))),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| ed.show(ui, &p, false)).textures_delta.clear();
    };
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(&mut ed, vec![]);
    frame(&mut ed, vec![]);
    let track = ctx.read_response(ed.track_selection.body.unwrap()).unwrap().rect;
    let at = |t: f32| pos2(track.left() + 8. + (track.width() - 16.) * t / 10., track.top() + 31.);
    // Both an unselected range and the already selected range can be resized.
    for (from, to) in [(6., 7.5), (7.5, 7.)] {
        let (start, end) = (at(from), at(to));
        frame(&mut ed, vec![egui::Event::PointerMoved(start), button(start, true)]);
        assert!(matches!(ed.line_drag, Some(LineDrag::Range(0, 2, _))));
        assert_eq!(ed.narrow_page, 0, "pointer down must keep the timeline visible");
        frame(&mut ed, vec![egui::Event::PointerMoved(end)]);
        frame(&mut ed, vec![button(end, false)]);
        assert!(ed.line_drag.is_none());
        assert_eq!((ed.e.ranges[0].t0, ed.e.ranges[0].t1), (3., f64::from(to)));
        assert_eq!(ed.narrow_page, 0);
    }

    // A real click must still take the user to the inspector after release.
    let body = at(4.);
    frame(&mut ed, vec![egui::Event::PointerMoved(body), button(body, true)]);
    assert_eq!(ed.narrow_page, 0);
    frame(&mut ed, vec![button(body, false)]);
    assert!(ed.line_drag.is_none());
    assert_eq!(ed.narrow_page, 1);

    // A quick click on the same item may arrive entirely in a single frame.
    ed.narrow_page = 0;
    frame(&mut ed, vec![]);
    assert_eq!(ed.narrow_page, 0);
    assert!(ed.time_sel == Some(TimeSel::Range(0)));
    frame(&mut ed, vec![egui::Event::PointerMoved(body), button(body, true), button(body, false)]);
    assert!(ed.line_drag.is_none());
    assert_eq!(ed.narrow_page, 1);
}

#[test]
fn short_blocks_have_separate_handles() {
    let items = [(15.0, 45.0), (45.0, 53.0), (53.0, 100.0)];
    for (x, mode) in [(41.0, 1), (49.0, 0), (57.0, 2)] {
        assert_eq!(lane_hit(&items, Some(1), x, 0.0, 100.0), Some((1, mode)));
    }
    assert_eq!(lane_hit(&items, Some(1), 48.0, 47.0, 100.0), Some((1, 0)));
    assert_eq!(lane_hit(&items, Some(1), 70.0, 0.0, 100.0), Some((2, 0)));
}

#[test]
fn speed_selection_and_custom_value() {
    assert_eq!(parse_speed("1,75×"), Some(1.75));
    assert_eq!(parse_speed("2.50"), Some(2.5));
    assert_eq!(parse_speed("NaN"), None);
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let p = w::palette("dark");
    let mut speed = 1.0;
    let mut frame = |width: f32, events| {
        let mut field = Rect::NOTHING;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(width, 70.0))),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            ui.horizontal(|ui| {
                let (resp, new) = speed_row(ui, &p, speed, width);
                field = resp.rect;
                speed = new;
            });
        })
        .textures_delta
        .clear();
        assert!(field.right() <= width, "width {width}, field {field:?}");
        (field, speed)
    };
    for width in [240.0, 285.0, 315.0, 380.0, 510.0] {
        frame(width, vec![]);
    }
    let (field, _) = frame(510.0, vec![]);
    let pointer = |pos, pressed| {
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ]
    };
    for (offset, expected) in [(25.0, 2.0), (68.0, 1.5), (118.0, 1.25), (162.0, 1.0)] {
        let pos = pos2(field.left() - offset, field.center().y);
        frame(510.0, pointer(pos, true));
        assert_eq!(frame(510.0, pointer(pos, false)).1, expected, "offset {offset}");
    }
    for (text, expected) in [("3,75", 3.75), ("9", 5.0), ("0.1", 0.5)] {
        let pos = field.center();
        frame(510.0, pointer(pos, true));
        frame(510.0, pointer(pos, false));
        frame(510.0, vec![egui::Event::Text(text.into())]);
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        assert_eq!(frame(510.0, vec![enter]).1, expected, "input {text}");
    }
}

#[test]
fn ruler_tab_focus_seeks_and_leaves_text_and_horizontal_shortcuts_alone() {
    use egui::{Event, Key, Modifiers};
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let p = w::palette("dark");
    let store = Arc::new(std::sync::Mutex::new(store::Store {
        cfg: Default::default(),
        clips: vec![],
    }));
    let mut ed = EditorUi::new(
        store.clone(),
        Engine::new(store, crossbeam_channel::unbounded().0),
        ctx.clone(),
    );
    // A missing local fixture keeps this a UI/transport test, with no network or renderer dependency.
    ed.player.path = std::env::temp_dir()
        .join("fastclipper-keyboard-missing-fixture.mp4")
        .to_string_lossy()
        .into_owned();
    ed.player.pos = 0.9;
    ed.e.dur = 10.0;
    ed.e.b = 10.0;
    ed.e.banners.push(edit::Banner {
        t: 1.0,
        d: 2.0,
        pause: true,
        ..ed.bn_next.clone()
    });
    let mut text = String::new();
    let mut field = None;
    let mut frame = |ed: &mut EditorUi, events| {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(616.0, 260.0))),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            ed.timeline(ui, &p, 616.0);
            field = Some(ui.text_edit_singleline(&mut text).id);
        });
        output.textures_delta.clear();
        let has_ring = output.shapes.iter().any(|clip| matches!(&clip.shape,
            egui::Shape::Rect(rect) if rect.stroke.width == 1.5 && rect.stroke.color == p.text && rect.rect.height() == 19.0
        ));
        (ctx.memory(|m| m.focused()), has_ring, field)
    };
    let key = |key, modifiers| Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    };
    let nearly = |a: f64, b: f64| assert!((a - b).abs() < 1e-8, "{a} != {b}");
    frame(&mut ed, vec![]);
    frame(&mut ed, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    nearly(ed.player.pos, 0.9);
    let (ruler, ring, _) = frame(&mut ed, vec![key(Key::Tab, Modifiers::NONE)]);
    assert!(
        ruler.is_some() && ring,
        "Tab should focus and visibly outline the ruler"
    );
    frame(&mut ed, vec![]);
    assert_eq!(
        frame(&mut ed, vec![key(Key::ArrowRight, Modifiers::NONE)]).0,
        ruler
    );
    nearly(ed.player.pos, 0.9 + 1.0 / crate::player::FPS);
    frame(&mut ed, vec![key(Key::ArrowRight, Modifiers::ALT)]);
    nearly(ed.player.pos, 0.9 + 1.0 / crate::player::FPS);
    frame(&mut ed, vec![key(Key::ArrowLeft, Modifiers::NONE)]);
    nearly(ed.player.pos, 0.9);
    frame(&mut ed, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    nearly(ed.player.pos, 0.9 + 1.0 / crate::player::FPS);
    frame(&mut ed, vec![key(Key::ArrowRight, Modifiers::SHIFT)]);
    nearly(ed.player.pos, 3.9 + 1.0 / crate::player::FPS);
    nearly(ed.timeline_position(), 5.9 + 1.0 / crate::player::FPS);
    assert!(ed.bn_hold.is_none());
    ed.timeline_zoom = 4.0;
    frame(&mut ed, vec![key(Key::End, Modifiers::NONE)]);
    nearly(ed.player.pos, 10.0);
    nearly(ed.timeline_start, 9.0);
    assert!(ed.bn_hold.is_none());
    frame(&mut ed, vec![key(Key::Home, Modifiers::NONE)]);
    nearly(ed.player.pos, 0.0);
    nearly(ed.timeline_start, 0.0);
    let mut moved_through_row = false;
    let mut reached_field = false;
    for _ in 0..10 {
        let (focus, ring, field) = frame(&mut ed, vec![key(Key::Tab, Modifiers::NONE)]);
        assert!(!ring);
        if focus == field {
            reached_field = true;
            break;
        }
        moved_through_row |= ed.track_selection.owner == focus && focus.is_some();
    }
    assert!(moved_through_row && reached_field);
    frame(&mut ed, vec![key(Key::ArrowRight, Modifiers::NONE)]);
    nearly(ed.player.pos, 0.0);
}

#[test]
fn long_recording_keeps_tiny_bodies_and_trim_separate() {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let p = w::palette("dark");
    let store = Arc::new(std::sync::Mutex::new(store::Store {
        cfg: Default::default(),
        clips: vec![],
    }));
    let mut ed = EditorUi::new(
        store.clone(),
        Engine::new(store, crossbeam_channel::unbounded().0),
        ctx.clone(),
    );
    ed.e.dur = 600.0;
    ed.e.b = 600.0;
    ed.e.subs = vec![subs::Phrase {
        translation: None,
        speaker: 0,
        t0: 120.0,
        t1: 120.5,
        text: "Слово".into(),
    }];
    ed.sub_sel = Some(0);
    ed.e.ranges = vec![
        edit::Range {
            t0: 0.0,
            t1: 0.5,
            cut: false,
            beep: 0.45,
            sound: Default::default(),
        },
        edit::Range {
            t0: 599.5,
            t1: 600.0,
            cut: false,
            beep: 0.45,
            sound: Default::default(),
        },
    ];
    let frame = |ed: &mut EditorUi, events| {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(616.0, 220.0))),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            ed.hotkeys(ui);
            ed.timeline(ui, &p, 616.0);
        });
        output.textures_delta.clear();
        output.platform_output.cursor_icon
    };
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let press = |ed: &mut EditorUi, x, y, cursor| {
        let pos = pos2(x, y);
        assert_eq!(
            frame(ed, vec![egui::Event::PointerMoved(pos)]),
            cursor,
            "hover at {pos:?}"
        );
        frame(ed, vec![button(pos, true)]);
        let drag = ed.line_drag;
        frame(ed, vec![button(pos, false)]);
        drag
    };
    use egui::CursorIcon::{Grab, ResizeHorizontal};
    frame(&mut ed, vec![]);
    // 1 секунда на пиксель. Каждые полсекунды занимают 6 видимых пикселей.
    assert!(matches!(
        press(&mut ed, 11., 34., Grab),
        Some(LineDrag::Range(0, 0, _))
    ));
    assert!(matches!(
        press(&mut ed, 11., 34., Grab),
        Some(LineDrag::Range(0, 0, _))
    ));
    assert!(matches!(
        press(&mut ed, 8., 25., ResizeHorizontal),
        Some(LineDrag::A(_))
    ));
    assert!(matches!(
        press(&mut ed, 605., 34., Grab),
        Some(LineDrag::Range(1, 0, _))
    ));
    assert!(matches!(
        press(&mut ed, 608., 25., ResizeHorizontal),
        Some(LineDrag::B(_))
    ));
    assert!(matches!(
        press(&mut ed, 124., 116., ResizeHorizontal),
        Some(LineDrag::Sub(0, 1, _))
    ));
    assert!(matches!(
        press(&mut ed, 138., 116., ResizeHorizontal),
        Some(LineDrag::Sub(0, 2, _))
    ));
    let middle = pos2(131., 116.);
    frame(
        &mut ed,
        vec![egui::Event::PointerMoved(middle), button(middle, true)],
    );
    assert!(matches!(ed.line_drag, Some(LineDrag::Sub(0, 0, _))));
    let plus = egui::Event::Key {
        key: egui::Key::Plus,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    };
    frame(&mut ed, vec![plus, egui::Event::PointerMoved(pos2(141., 116.))]);
    frame(&mut ed, vec![button(pos2(141., 116.), false)]);
    assert_eq!(ed.timeline_zoom, 1.0);
    assert_eq!((ed.e.subs[0].t0, ed.e.subs[0].t1), (130., 130.5));
}
