use super::*;
use crate::{
    edit::{Edit, VideoTrack},
    store::Clip,
};

fn line(at: f64) -> ChatLine {
    ChatLine::new(at, "Читатель", &format!("Кадр {at}"), None).unwrap()
}

fn label() -> Text {
    serde_json::from_str(
        r#"{"text":"слой","font":"Segoe UI Bold","size":56,"color":"Белый","x":0.5,"y":0.5}"#,
    )
    .unwrap()
}

#[test]
fn legacy_text_and_local_messages_round_trip_separately() {
    let plain = label();
    assert!(plain.chat.is_none());
    assert!(!serde_json::to_string(&plain).unwrap().contains("\"chat\""));
    let mut group = ChatGroup::default();
    let mut t = label();
    let mut item = line(3.2);
    item.manual = true;
    group.push(&mut t.at, 3.2, item);
    t.chat = Some(group);
    let restored: Text = serde_json::from_slice(&serde_json::to_vec(&t).unwrap()).unwrap();
    assert_eq!(restored.chat, t.chat);
    let mut edit = Edit {
        b: 10.,
        texts: vec![plain.clone(), t, plain],
        ..Default::default()
    };
    edit.track_order = vec![
        VideoTrack::Text(2),
        VideoTrack::Text(1),
        VideoTrack::Subs,
        VideoTrack::Text(0),
    ];
    let preset = edit.to_preset("test");
    assert_eq!(preset.texts.len(), 2);
    assert_eq!(
        preset.track_order,
        [VideoTrack::Text(1), VideoTrack::Subs, VideoTrack::Text(0)]
    );
    assert!(!serde_json::to_string(&preset).unwrap().contains("Читатель"));
    assert_eq!(edit.texts.len(), 3);
}

#[test]
fn order_and_deletion_keep_the_other_messages_at_their_frames() {
    let mut group = ChatGroup::default();
    let mut start = 0.;
    for s in [5., 2., 3.] {
        assert!(group.push(&mut start, s, line(s)));
    }
    assert!(!group.push(&mut start, 2., line(2.)));
    assert_eq!(start, 2.);
    assert_eq!(group.length(), 7.);
    let schedule = group.schedule(start, 20., &|s| s);
    assert_eq!(schedule.mask(1.999), None);
    assert_eq!(schedule.mask(2.), Some(1));
    assert_eq!(schedule.mask(3.), Some(3));
    assert_eq!(schedule.mask(5.), Some(7));
    assert_eq!(schedule.mask(6.), Some(6));
    assert_eq!(schedule.mask(7.), Some(4));
    assert_eq!(schedule.mask(9.), None);
    group.remove(&mut start, 0);
    assert_eq!(start, 3.);
    assert_eq!(group.at(start, 1), 5.);
    group.limit = 1;
    assert_eq!(group.schedule(start, 20., &|s| s).mask(5.1), Some(2));
    group.sequence = true;
    assert_eq!(group.at(start, 1), 4.5);
    assert_eq!(group.length(), 5.5);
}

#[test]
fn switching_from_sequence_after_removing_the_first_chat_line_restores_original_gaps() {
    let mut g = ChatGroup::default();
    let mut at = 0.;
    for time in [2., 5., 12.] {
        assert!(g.push(&mut at, time, line(time)));
    }
    g.sequence = true;
    at += 0.75;
    g.remove(&mut at, 0);
    assert_eq!(g.at(at, 0), 4.25);
    assert_eq!(g.at(at, 1), 5.75);
    g.sequence = false;
    assert_eq!(g.at(at, 0), 4.25);
    assert_eq!(g.at(at, 1), 11.25);
}

#[test]
fn clip_trim_holds_cuts_and_group_moves_share_the_video_clock() {
    let mut g = ChatGroup {
        seconds: 2.,
        ..Default::default()
    };
    let mut start = 0.;
    for at in [0., 3., 5., 8.] {
        g.push(&mut start, at, line(at));
    }
    let s = g.schedule(-1., 10., &|t| if t > 2. { t + 1. } else { t });
    assert_eq!(s.mask(0.5), Some(1));
    assert_eq!(s.mask(1.1), None);
    assert_eq!(s.mask(2.5), Some(2));
    assert_eq!(s.mask(4.99), Some(2));
    assert_eq!(s.mask(5.), Some(4));
    assert_eq!(s.mask(8.), Some(8));
    let cut = g.schedule(0., 10., &|t| t - (t - 3.).clamp(0., 2.));
    assert_eq!(cut.mask(3.), Some(4));
    assert_eq!(cut.mask(5.), None);
    assert_eq!(cut.mask(6.), Some(8));
}

#[test]
fn cleaned_inputs_respect_unicode_and_do_not_accept_invalid_times() {
    assert!(ChatLine::new(-1., "Alex", "x", None).is_none());
    assert!(ChatLine::new(f64::NAN, "Alex", "x", None).is_none());
    assert!(ChatLine::new(0., "  ", "x", None).is_none());
    assert!(ChatLine::new(0., "Alex", "\n\u{200b}", None).is_none());
    let a = ChatLine::new(0., " Alex\u{202e} ", " 1\n2\t3 ", None).unwrap();
    assert_eq!((a.author.as_str(), a.text.as_str()), ("Alex", "1 2 3"));
    let a = ChatLine::new(0., &"😆".repeat(90), &"👩‍💻".repeat(400), None).unwrap();
    assert_eq!(a.author.graphemes(true).count(), MAX_AUTHOR);
    assert_eq!(a.text.graphemes(true).count(), MAX_MESSAGE);
}

#[test]
fn capture_readback_is_sorted_scoped_and_never_promotes_a_mock_to_a_real_message() {
    let mut fake = line(2.);
    fake.manual = true;
    let mut clip = Clip {
        duration: 5.,
        ..Default::default()
    };
    clip.rest.insert(
        "chat_lines".into(),
        serde_json::json!([line(4.), line(5.), null, fake, line(1.)]),
    );
    assert_eq!(local(&clip), [line(1.), line(4.)]);
    assert!(local(&Clip::default()).is_empty());
}

#[test]
#[ignore = "Opt-in single public archive window, provided by the person running the test"]
fn archive_window_from_clip() {
    let c: Clip = serde_json::from_str(&std::env::var("FC_CHAT_TEST_CLIP").unwrap()).unwrap();
    let start = 0.;
    assert!(load::available(&c));
    let messages = load::fetch(
        &c,
        start,
        c.duration.min(240.),
        &std::sync::atomic::AtomicBool::new(false),
    )
    .unwrap();
    assert!(!messages.is_empty());
    assert!(messages.iter().all(|l| !l.manual
        && l.at >= start
        && l.at < c.duration
        && !l.text.is_empty()
        && !l.author.is_empty()));
    assert!(messages.windows(2).all(|pair| pair[0].at <= pair[1].at));
    // Compare the entire ordered transcript from two independent test runs
    // without printing or persisting any names or chat text.
    use sha2::{Digest, Sha256};
    let checksum = Sha256::digest(serde_json::to_vec(&messages).unwrap());
    println!("transcript checksum {checksum:x}");
    println!(
        "{} messages, timestamps {:?}",
        messages.len(),
        messages.iter().take(3).map(|m| m.at).collect::<Vec<_>>()
    );
}

#[test]
#[ignore = "Frame-accurate FFmpeg export of all three message styles"]
fn export_chat_overlay_frames() {
    use crate::ff;
    let temp = crate::live::SessionDir::new("chat_render").unwrap();
    let mut edit = Edit {
        mode: "frame".into(),
        size: (640, 360),
        dur: 7.2,
        b: 7.2,
        has_audio: false,
        ..Default::default()
    };
    for (i, style) in [ChatStyle::Classic, ChatStyle::Bubble, ChatStyle::Big]
        .into_iter()
        .enumerate()
    {
        let mut group = ChatGroup {
            style,
            seconds: 1.2,
            ..Default::default()
        };
        let mut t = label();
        let base = i as f64 * 2.4;
        let chat = ChatLine::new(
            base + 0.4,
            "Alex",
            "Кто-нибудь успел сохранить?",
            Some([123, 214, 255]),
        )
        .unwrap();
        let mut own = ChatLine::new(base + 1., "Фастик", "Уже в библиотеке!", None).unwrap();
        own.manual = true;
        group.push(&mut t.at, chat.at, chat);
        group.push(&mut t.at, own.at, own);
        t.length = Some(group.length());
        t.chat = Some(group);
        edit.texts.push(t);
    }
    let (graph, inputs, _) = edit.try_graph(&temp.0, &[]).unwrap();
    let mut args = vec![
        "-filter_complex_threads",
        "1",
        "-f",
        "lavfi",
        "-i",
        "color=c=0x202335:s=640x360:r=30:d=7.2",
    ];
    args.extend(inputs.iter().map(String::as_str));
    let out = temp.0.join("chat.mp4");
    args.extend([
        "-filter_complex",
        &graph,
        "-map",
        "[v]",
        "-an",
        "-pix_fmt",
        "yuv420p",
        "-c:v",
        "libx264",
        "-threads",
        "2",
        "-crf",
        "16",
        out.to_str().unwrap(),
    ]);
    let result = ff::run(&args);
    assert!(ff::ok(&result), "{}", ff::err_text(&result));
    let decode = ff::run(&[
        "-i",
        out.to_str().unwrap(),
        "-vf",
        "scale=320:180",
        "-pix_fmt",
        "gray",
        "-f",
        "rawvideo",
        "-",
    ]);
    assert!(ff::ok(&decode), "{}", ff::err_text(&decode));
    let levels: Vec<_> = decode
        .stdout
        .chunks_exact(320 * 180)
        .map(|p| p.iter().filter(|v| **v > 110).count())
        .collect();
    assert_eq!(levels.len(), 216);
    for (i, part) in levels.chunks_exact(72).enumerate() {
        for (frame, &lit) in part.iter().enumerate() {
            assert_eq!(
                lit > 15,
                (12..66).contains(&frame),
                "style {i}, frame {frame}: {lit}"
            );
        }
        assert!(
            part[36] > part[18] && part[36] > part[55],
            "style {i}, {}, {}, {}",
            part[18],
            part[36],
            part[55]
        );
    }
    if let Some(path) = std::env::var_os("FC_CHAT_DEMO") {
        std::fs::copy(out, path).unwrap();
    }
}

#[test]
fn the_end_of_the_preview_matches_the_last_frame_of_the_mp4() {
    let mut group = ChatGroup {
        sequence: true,
        ..Default::default()
    };
    let mut at = 0.;
    group.push(&mut at, 0., line(0.));
    group.push(&mut at, 1., line(1.));
    for (start, visible, late) in [(8.49, 1, true), (8.46, 3, false), (8.5, 1, false)] {
        let schedule = group.schedule(start, 10., &|s| s);
        let encoded = (0..300).fold(0u16, |mask, f| {
            mask | schedule.mask(f as f64 / 30.).unwrap_or_default()
        });
        assert_eq!(encoded, visible);
        assert_eq!(schedule.on_frames(10.), (encoded, late));
    }
}

#[test]
fn frames_report_only_visible_rows_when_many_viewers_post_at_once() {
    let mut g = ChatGroup {
        limit: 2,
        ..Default::default()
    };
    let mut at = 0.;
    for s in [0., 1., 2., 3., 4.] {
        g.push(&mut at, 1., line(s));
    }
    let schedule = g.schedule(at, 10., &|s| s);
    assert_eq!(schedule.on_frames(10.), (0b11000, false));
    g.sequence = true;
    let sequential = g.schedule(at, 10., &|s| s);
    assert_eq!(sequential.on_frames(10.), (0b11111, false));
}
