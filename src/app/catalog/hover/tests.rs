use super::*;
use egui::{Event, Modifiers, PointerButton, RawInput};

fn media() -> Rect {
    Rect::from_min_size(pos2(20., 25.), vec2(288., 162.))
}

fn preview() -> HoverPreview {
    HoverPreview::new(Id::unique("test-clip"), media(), 0., 8.)
}

#[test]
fn short_clips_never_seek_past_the_preview_and_fast_passes_start_no_worker() {
    assert_eq!(offset(f64::NAN), 0.);
    assert_eq!(offset(0.5), 0.);
    assert_eq!(offset(5.1), 5.1 - 5.);
    assert_eq!(offset(100.), 5.);
    let ctx = egui::Context::default();
    let mut player = preview();
    assert!(
        player
            .frame(&ctx, &Clip::default(), DWELL - 0.001)
            .is_none()
    );
    assert!(player.decode.is_none() && player.sound.stream.is_none());
}

#[test]
fn one_muted_loop_uses_one_texture_and_never_opens_audio() {
    let ctx = egui::Context::default();
    let c = Clip::default();
    let mut player = preview();
    player.file = Some(String::from("no device or file needed"));
    player.frames = vec![egui::ColorImage::from_rgb([1, 1], &[0, 0, 0]); FRAMES];
    let id = player.frame(&ctx, &c, 1.).unwrap().id();
    for (time, index) in [(1., 16), (4.99, 79), (5., 0), (12., 32)] {
        assert_eq!(player.frame(&ctx, &c, time).unwrap().id(), id);
        assert_eq!(player.index, Some(index));
        assert_eq!(player.sound.volume(), 0.);
        assert!(player.sound.stream.is_none());
    }
}

#[test]
fn retiring_a_hover_cancels_the_job_and_silences_its_volume_handle() {
    let mut player = preview();
    let (tx, rx) = crossbeam_channel::bounded(1);
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    player.decode = Some(Decode {
        job: Some(task::Job {
            rx,
            stop: stop.clone(),
        }),
        rx: crossbeam_channel::bounded(1).1,
    });
    player.sound.set(0.8);
    let old = player.sound.level.clone();
    drop(player);
    assert!(stop.load(Ordering::Relaxed));
    assert!(tx.send(Ok("late reply".into())).is_err());
    assert_eq!(old.load(Ordering::Relaxed), 0);
    let new = preview();
    assert!(!Arc::ptr_eq(&old, &new.sound.level));
    assert_eq!(new.sound.volume(), 0.);
}

#[test]
fn row_controls_are_reachable_and_card_badges_have_their_own_space() {
    let screen = Rect::from_min_size(pos2(0., 0.), vec2(710., 410.));
    for top in [2., 148., 210., 370.] {
        let thumb = Rect::from_min_size(pos2(38., top), vec2(64., 36.));
        let panel = panel_rect(thumb, screen);
        assert!(screen.contains_rect(panel));
        assert!(panel.contains(thumb.right_center()));
        assert_eq!(thumb.right(), panel.left());
        let video = panel.with_min_y(panel.top() + PANEL_HEADING);
        assert!((video.width() / video.height() - 16. / 9.).abs() < 0.001);
        if top >= 210. {
            let controls = controls::bar_rect(video, 0., 0.);
            assert_eq!(controls.center().y, thumb.center().y);
        }
    }
    for width in [190., 225., 274., 392.] {
        let r = Rect::from_min_size(pos2(0., 0.), vec2(width, width * 9. / 16.));
        let bar = controls::bar_rect(r, 102., 65.);
        assert!(r.contains_rect(bar) && bar.width() >= 106.);
        assert!(bar.bottom() < r.bottom() - 35. || bar.left() > 102. && bar.right() < width - 65.);
    }
}

#[test]
fn hover_stops_for_background_windows_scrolling_popups_and_dialogs() {
    let ctx = egui::Context::default();
    let focused = || RawInput {
        focused: true,
        ..Default::default()
    };
    ctx.run_ui(
        RawInput {
            focused: false,
            ..Default::default()
        },
        |ui| {
            assert!(!available(ui));
        },
    )
    .textures_delta
    .clear();
    ctx.run_ui(focused(), |ui| {
        assert!(available(ui));
        ui.input_mut(|i| i.smooth_scroll_delta = vec2(0., 4.));
        assert!(!available(ui));
        ui.input_mut(|i| i.smooth_scroll_delta = Vec2::ZERO);
        egui::Popup::open_id(ui.ctx(), Id::unique("library-hover-menu"));
        assert!(!available(ui));
    })
    .textures_delta
    .clear();
    let ctx = egui::Context::default();
    ctx.run_ui(focused(), |ui| {
        egui::Modal::new(Id::unique("modal")).show(ui.ctx(), |ui| {
            ui.label("Test");
        });
    })
    .textures_delta
    .clear();
    ctx.run_ui(focused(), |ui| {
        assert!(!available(ui));
    })
    .textures_delta
    .clear();
}

#[test]
fn an_unavailable_track_does_not_turn_a_volume_click_into_card_selection() {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let mut player = preview();
    player.sound.unavailable = true;
    let pos = controls::bar_rect(media(), 0., 0.).left_center() + vec2(15., 0.);
    for pressed in [None, Some(true), Some(false)] {
        let mut events = vec![Event::PointerMoved(pos)];
        if let Some(pressed) = pressed {
            events.push(Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
        }
        let input = RawInput {
            focused: true,
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            let card = ui.interact(media(), Id::unique("card"), Sense::click());
            let controls = player.controls(ui, media(), 0., 0.);
            assert!(!card.clicked());
            assert_eq!(controls.clicked(), pressed == Some(false));
        })
        .textures_delta
        .clear();
    }
}

#[test]
fn volume_responds_only_to_explicit_controls_and_preserves_card_clicks() {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let mut player = preview();
    let mut draw = |mut events: Vec<Event>, modifiers: Modifiers| {
        let mut clicked = false;
        events.insert(0, Event::ModifiersChanged(modifiers));
        let input = RawInput {
            focused: true,
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            let card = ui.interact(media(), Id::unique("card"), Sense::click());
            let controls = player.controls(ui, media(), 0., 0.);
            let handled = controls.clicked() && !modifiers.command && !modifiers.shift;
            clicked = !handled && card.union(controls).clicked();
        })
        .textures_delta
        .clear();
        (player.sound.volume(), clicked)
    };
    let bar = controls::bar_rect(media(), 0., 0.);
    let icon = bar.left_center() + vec2(15., 0.);
    let midpoint = bar.center() - vec2(6., 0.);
    let end = bar.right_center() - vec2(48., 0.);
    let click = |pos, pressed, modifiers| {
        vec![
            Event::PointerMoved(pos),
            Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers,
            },
        ]
    };
    let normal = Modifiers::NONE;
    assert_eq!(
        draw(vec![Event::PointerMoved(midpoint)], normal),
        (0., false)
    );
    let number = bar.right_center() - vec2(15., 0.);
    draw(click(number, true, normal), normal);
    assert_eq!(draw(click(number, false, normal), normal), (0., false));
    for (pos, modifiers) in [
        (media().center(), normal),
        (icon, Modifiers::SHIFT),
        (midpoint, Modifiers::COMMAND),
    ] {
        draw(click(pos, true, modifiers), modifiers);
        assert_eq!(draw(click(pos, false, modifiers), modifiers), (0., true));
    }
    draw(click(midpoint, true, normal), normal);
    assert_eq!(draw(click(midpoint, false, normal), normal), (0.5, false));
    for (key, expected) in [
        (Key::ArrowRight, 0.55),
        (Key::ArrowLeft, 0.5),
        (Key::Home, 0.),
        (Key::End, 1.),
    ] {
        let events = [true, false].map(|pressed| Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers: normal,
        });
        assert_eq!(draw(events.into(), normal), (expected, false));
    }
    draw(click(midpoint, true, normal), normal);
    assert_eq!(draw(vec![Event::PointerMoved(end)], normal), (1., false));
    draw(click(end, false, normal), normal);
    for expected in [0., 1.] {
        draw(click(icon, true, normal), normal);
        assert_eq!(draw(click(icon, false, normal), normal), (expected, false));
    }
}
