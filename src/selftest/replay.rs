//! Native off-screen playback of closed synthetic TS segments. The debug test
//! transport never starts a network watcher or touches the regular profile.
use super::{App, S};
use crate::{live, twitch::UserInfo};
use egui::{Context, Id};
use std::sync::Arc;

fn fixture(a: &mut App, ctx: &Context, log: &mut Vec<String>) {
    log.push(a.test_clip_thumbs());
    let root = std::path::PathBuf::from(std::env::var_os("FC_TEST").unwrap()).join("input");
    let info = UserInfo {
        login: "studio_fixture".into(),
        name: "Studio Fixture".into(),
        title: "Studio Fixture".into(),
        live: true,
        viewers: 12895,
        ..Default::default()
    };
    let dir = live::SessionDir::new("replay-test").unwrap();
    let mut segs = live::Segments::default();
    let chat_test = std::env::var("FC_TEST_USABILITY").as_deref() == Ok("chat");
    let origin = if chat_test { 1_700_000_000 } else { 10000 };
    let parts = segs.update(&root, origin as f64 + 100., false);
    assert!(parts.len() >= 5 && parts.len() <= 90);
    for seg in &parts {
        let path = live::segment(&root, seg.index);
        let dest = live::segment(&dir.0, seg.index);
        std::fs::copy(path, dest).unwrap();
    }
    let previous = a.eng.replay.get(&info.login).is_some();
    let session = Arc::new(a.eng.replay.attach(&info, Some(origin), dir));
    let end = if previous {
        parts.len().min(9)
    } else {
        parts.len().min(20)
    };
    session.0.update(&parts[..end], origin as f64);
    if chat_test {
        let start = origin as f64 + (session.0.span().unwrap().to - 30.).max(0.);
        for (i, (time, name, text)) in [
            (1.0, "alex", "Смотри направо"),
            (1.7, "Сова", "Он это как сделал?"),
            (2.5, "lisa", "Клип!"),
            (3.4, "Max", "Вот это тайминг"),
            (4.8, "Guest_12", "Кто-нибудь успел сохранить этот момент?"),
            (7.2, "viewer", "GG"),
            (8.3, "GreenTea", "Ещё раз покажи"),
            (9.5, "Фастик", "Уже в библиотеке"),
        ]
        .into_iter()
        .enumerate()
        {
            session.0.push_chat(
                start + time,
                &crate::twitch::LiveChatEvent {
                    name: name.into(),
                    text: text.into(),
                    color: Some([[183, 144, 255], [99, 229, 212], [255, 167, 90]][i % 3]),
                    ..Default::default()
                },
            );
        }
        for i in 0..28 {
            let time = start + 10.1 + i as f64 * 0.65;
            session.0.push_chat(
                time,
                &crate::twitch::LiveChatEvent {
                    name: format!("Viewer_{}",i+1),
                    text: match i % 5 {
                        0 => "Я отошёл буквально на минуту. Можно отмотать и посмотреть, что случилось?",
                        1 => "Теперь понятно",
                        2 => "Момент на повторе",
                        3 => "Кто-нибудь успел сохранить?",
                        _ => "Успел!",
                    }.into(),
                    color: Some([[183,144,255],[99,229,212],[255,167,90]][i%3]),
                    ..Default::default()
                },
            );
        }
    }
    a.eng.set_status(&info.login, |s| {
        s.live = true;
        s.rec = true;
        s.viewers = info.viewers;
    });
    log.push(format!("segments={end} previous={previous}"));
    ctx.data_mut(|d| d.insert_temp(Id::unique("replay-fixture"), session));
}

fn report(a: &mut App, _: &Context, log: &mut Vec<String>) {
    log.push(format!(
        "viewing={:?} saving={} clips={} {}",
        a.eng.replay.selected(),
        a.eng.replay.saving(),
        a.test_visible(),
        a.test_status()
    ));
}

pub(super) const PLAN: &[S] = &[
    S::Wait(0.55),
    S::Do(fixture),
    S::Wait(0.65),
    S::Shot("cards"),
    S::Tracked("ux-live-status", Some(true)),
    S::Tracked("ux-live-status", Some(false)),
    S::Wait(2.0),
    S::Do(report),
    S::Shot("playing"),
    S::Tracked("ux-live-pause", Some(true)),
    S::Tracked("ux-live-pause", Some(false)),
    S::Wait(0.32),
    S::Shot("paused"),
    S::Tracked("ux-live-back", Some(true)),
    S::Tracked("ux-live-back", Some(false)),
    S::Wait(0.7),
    S::WaitFrame(App::test_live_frame),
    S::Do(|a, _, log| log.push(a.test_frame_step())),
    S::Shot("back"),
    S::Tracked("ux-live-step", Some(true)),
    S::Tracked("ux-live-step", Some(false)),
    S::WaitFrame(App::test_live_frame),
    S::Do(|a, _, log| log.push(a.test_frame_step())),
    S::Shot("step"),
    S::Tracked("ux-live-step", Some(true)),
    S::Tracked("ux-live-step", Some(false)),
    S::WaitFrame(App::test_live_frame),
    S::Do(|a, _, log| log.push(a.test_frame_step())),
    S::Shot("step-twice"),
    S::Tracked("ux-live-previous", Some(true)),
    S::Tracked("ux-live-previous", Some(false)),
    S::WaitFrame(App::test_live_frame),
    S::Do(|a, _, log| log.push(a.test_frame_step())),
    S::Shot("step-return"),
    S::Tracked("ux-preview-volume", Some(true)),
    S::Tracked("ux-preview-volume", Some(false)),
    S::Wait(0.3),
    S::Shot("sound"),
    S::Tracked("ux-preview-volume", Some(true)),
    S::Tracked("ux-preview-volume", Some(false)),
    S::Tracked("ux-live-length", Some(true)),
    S::Tracked("ux-live-length", Some(false)),
    S::Wait(0.4),
    S::Shot("length"),
    S::Tracked("ux-live-minute", Some(true)),
    S::Tracked("ux-live-minute", Some(false)),
    S::Wait(0.4),
    S::Shot("minute"),
    S::Do(fixture),
    S::Wait(0.65),
    S::Shot("reconnect"),
    S::Tracked("ux-live-save", Some(true)),
    S::Tracked("ux-live-save", Some(false)),
    S::Wait(0.3),
    S::Shot("saving"),
    S::WaitReplay,
    S::Wait(0.7),
    S::Shot("saved"),
    S::Do(report),
    S::Tracked("ux-live-scrub", Some(true)),
    S::Tracked("ux-live-scrub", Some(false)),
    S::Wait(0.7),
    S::Shot("middle"),
    S::Tracked("ux-live-edge", Some(true)),
    S::Tracked("ux-live-edge", Some(false)),
    S::Wait(1.0),
    S::Shot("returned"),
    S::Tracked("ux-live-pin", Some(true)),
    S::Tracked("ux-live-pin", Some(false)),
    S::Wait(0.5),
    S::Shot("pinned"),
    S::Do(|a, _, _| {
        if a.test_visible() > 9 {
            a.test_open_first(a.now())
        } else {
            a.go_tab(1, a.now())
        }
    }),
    S::Wait(1.0),
    S::WaitEditor,
    S::Wait(0.7),
    S::Shot("editor"),
    S::Do(|a, _, _| a.editor.test_chat_panel(true)),
    S::Wait(0.5),
    S::Shot("chat-folded"),
    S::Do(|a, _, _| a.editor.survey_test(0)),
    S::Wait(0.65),
    S::Shot("chat-restored"),
    S::Tracked("ux-live-fold", Some(true)),
    S::Tracked("ux-live-fold", Some(false)),
    S::Wait(0.55),
    S::Shot("folded"),
    S::Do(|a, _, _| a.eng.emit(crate::engine::Event::Busy(true))),
    S::Wait(0.5),
    S::Shot("folded-busy"),
    S::Do(|a, _, _| a.eng.emit(crate::engine::Event::Busy(false))),
    S::Wait(0.5),
    S::Tracked("ux-live-fold", Some(true)),
    S::Tracked("ux-live-fold", Some(false)),
    S::Wait(0.7),
    S::Shot("expanded"),
    S::Tracked("ux-live-close", Some(true)),
    S::Tracked("ux-live-close", Some(false)),
    S::Wait(0.4),
    S::Do(report),
    S::Do(|a, _, _| a.go_tab(0, a.now())),
    S::Wait(0.6),
    S::Shot("closed"),
    S::Tracked("ux-live-quick", Some(true)),
    S::Tracked("ux-live-quick", Some(false)),
    S::Wait(0.4),
    S::WaitReplay,
    S::Wait(0.65),
    S::Shot("quick"),
    S::Do(report),
    S::Tracked("ux-live-open-saved", Some(true)),
    S::Tracked("ux-live-open-saved", Some(false)),
    S::Wait(0.8),
    S::WaitEditor,
    S::Wait(0.5),
    S::Shot("quick-editor"),
    S::Wait(0.3),
];

pub(super) const CHAT: &[S] = &[
    S::Wait(0.6),
    S::Do(fixture),
    S::Wait(0.8),
    S::Tracked("ux-live-quick", Some(true)),
    S::Tracked("ux-live-quick", Some(false)),
    S::Wait(0.35),
    S::WaitReplay,
    S::Wait(0.6),
    S::Do(report),
    S::Tracked("ux-live-open-saved", Some(true)),
    S::Tracked("ux-live-open-saved", Some(false)),
    S::Wait(0.35),
    S::WaitEditor,
    S::Wait(0.7),
    S::Do(|a, _, _| a.editor.test_chat_panel(false)),
    S::Wait(0.5),
    S::Shot("chat"),
    S::Tracked("ux-chat-second", Some(true)),
    S::Tracked("ux-chat-second", Some(false)),
    S::Wait(0.35),
    S::Tracked("ux-chat-first", Some(true)),
    S::Tracked("ux-chat-first", Some(false)),
    S::Wait(0.35),
    S::Tracked("ux-chat-third", Some(true)),
    S::Tracked("ux-chat-third", Some(false)),
    S::Wait(0.35),
    S::Shot("classic"),
    S::Tracked("ux-chat-bubble", Some(true)),
    S::Tracked("ux-chat-bubble", Some(false)),
    S::Wait(0.35),
    S::Shot("bubble"),
    S::Tracked("ux-chat-big", Some(true)),
    S::Tracked("ux-chat-big", Some(false)),
    S::Wait(0.35),
    S::Shot("big"),
    S::Do(|a, _, _| {
        a.editor.test_chat_panel(true);
        a.editor.seek_test(3.0);
    }),
    S::Wait(0.6),
    S::Tracked("ux-chat-nick", Some(true)),
    S::Tracked("ux-chat-nick", Some(false)),
    S::Wait(0.35),
    S::Type("Фастик"),
    S::Tracked("ux-chat-message", Some(true)),
    S::Tracked("ux-chat-message", Some(false)),
    S::Wait(0.35),
    S::Type("Уже сохранил!"),
    S::Wait(0.35),
    S::Shot("compose"),
    S::Tracked("ux-chat-add", Some(true)),
    S::Tracked("ux-chat-add", Some(false)),
    S::Wait(0.35),
    S::Wait(0.35),
    S::Shot("custom"),
    S::Do(|a, _, log| {
        let e = &a.editor.e;
        log.push(format!(
            "chat={:?}",
            e.texts
                .iter()
                .map(|t| (
                    t.at,
                    t.length,
                    t.chat.as_ref().map(|g| (
                        g.entries.len(),
                        g.style,
                        g.entries.iter().filter(|l| l.line.manual).count()
                    ))
                ))
                .collect::<Vec<_>>()
        ));
        a.editor.seek_test(9.);
    }),
    S::Wait(0.6),
    S::Shot("after"),
    S::Tracked("ux-chat-return", Some(true)),
    S::Tracked("ux-chat-return", Some(false)),
    S::Wait(0.45),
    S::Do(|a, _, log| log.push(format!("return_at={}", a.editor.test_chat_pos()))),
    S::Tracked("ux-chat-pencil", Some(true)),
    S::Tracked("ux-chat-pencil", Some(false)),
    S::Wait(0.45),
    S::Shot("edit"),
    S::Tracked("ux-chat-message", Some(true)),
    S::Tracked("ux-chat-message", Some(false)),
    S::Wait(0.25),
    S::Type("2"),
    S::Wait(0.25),
    S::Tracked("ux-chat-add", Some(true)),
    S::Tracked("ux-chat-add", Some(false)),
    S::Wait(0.45),
    S::Shot("edited"),
    S::Do(|a, _, log| {
        log.push(format!(
            "manual_edit={}",
            a.editor
                .e
                .texts
                .iter()
                .filter_map(|t| t.chat.as_ref())
                .flat_map(|g| &g.entries)
                .any(|l| l.line.manual && l.line.text.contains('2'))
        ))
    }),
    S::Tracked("ux-chat-remove", Some(true)),
    S::Tracked("ux-chat-remove", Some(false)),
    S::Wait(0.35),
    S::Do(|a, _, log| {
        log.push(format!(
            "remaining={}",
            a.editor
                .e
                .texts
                .iter()
                .filter_map(|t| t.chat.as_ref())
                .map(|g| g.entries.len())
                .sum::<usize>()
        ))
    }),
    S::Shot("removed"),
    S::Do(|a, _, _| a.editor.test_chat_panel(false)),
    S::Wait(0.3),
    S::Shot("selected"),
    S::Wait(0.35),
    S::Do(|a, _, _| {
        a.editor.seek_test(14.1);
        a.editor.play_test(0.);
    }),
    S::Wait(1.7),
    S::Shot("chat-running"),
    S::Do(|a, _, log| log.push(format!("following={}", a.editor.test_chat_sync()))),
    S::Tracked("ux-chat-auto", Some(true)),
    S::Tracked("ux-chat-auto", Some(false)),
    S::Wait(0.7),
    S::Shot("chat-free"),
    S::Do(|a, _, log| log.push(format!("manual_read={}", a.editor.test_chat_sync()))),
    S::Tracked("ux-chat-sync", Some(true)),
    S::Tracked("ux-chat-sync", Some(false)),
    S::Wait(1.3),
    S::Shot("chat-returned"),
    S::Do(|a, _, log| {
        log.push(format!("back_to_video={}", a.editor.test_chat_sync()));
        a.editor.stop_test();
        a.editor.seek_test(4.9);
    }),
    S::Wait(0.5),
    S::Shot("chat-back"),
    S::Tracked("ux-chat-query", Some(true)),
    S::Tracked("ux-chat-query", Some(false)),
    S::Wait(0.2),
    S::Type("Viewer_15"),
    S::Wait(0.45),
    S::Shot("chat-filter"),
    S::Tracked("ux-chat-sync", Some(true)),
    S::Tracked("ux-chat-sync", Some(false)),
    S::Wait(0.4),
    S::Do(|a, _, log| log.push(format!("search_reset={}", a.editor.test_chat_sync()))),
    S::Shot("chat-resume"),
    S::Wait(0.4),
    S::Do(|a, _, _| a.go_tab(0, a.now())),
    S::Wait(0.75),
    S::Tracked("ux-live-status", Some(true)),
    S::Tracked("ux-live-status", Some(false)),
    S::Wait(1.7),
    S::WaitFrame(App::test_live_frame),
    S::Tracked("ux-live-pause", Some(true)),
    S::Tracked("ux-live-pause", Some(false)),
    S::Wait(0.6),
    S::Tracked("ux-watch-chat", Some(true)),
    S::Tracked("ux-watch-chat", Some(false)),
    S::Wait(0.6),
    S::WaitFrame(App::test_live_frame),
    S::Do(|a, _, log| log.push(format!("paused {}", a.test_live_chat()))),
    S::Shot("stream-chat"),
    S::Tracked("ux-live-back", Some(true)),
    S::Tracked("ux-live-back", Some(false)),
    S::Wait(1.0),
    S::WaitFrame(App::test_live_frame),
    S::Do(|a, _, log| log.push(format!("rewound {}", a.test_live_chat()))),
    S::Shot("stream-earlier"),
    S::Tracked("ux-watch-reaction", Some(true)),
    S::Tracked("ux-watch-reaction", Some(false)),
    S::Wait(1.0),
    S::WaitFrame(App::test_live_frame),
    S::Do(|a, _, log| log.push(format!("message {}", a.test_live_chat()))),
    S::Shot("stream-reaction"),
    S::Tracked("ux-live-close", Some(true)),
    S::Tracked("ux-live-close", Some(false)),
    S::Wait(0.6),
    S::Do(|a, ctx, _| a.test_saved_chat_review(ctx)),
    S::Wait(1.3),
    S::WaitFrame(App::test_review_frame),
    S::Tracked("ux-watch-chat", Some(true)),
    S::Tracked("ux-watch-chat", Some(false)),
    S::Wait(0.7),
    S::Do(|a, _, _| {
        a.test_read_saved_messages(true);
    }),
    S::Wait(1.0),
    S::WaitFrame(App::test_review_frame),
    S::Do(|a, _, log| log.push(a.test_read_saved_messages(false))),
    S::Shot("review-chat"),
    S::Tracked("ux-watch-reaction", Some(true)),
    S::Tracked("ux-watch-reaction", Some(false)),
    S::Wait(1.0),
    S::WaitFrame(App::test_review_frame),
    S::Do(|a, _, log| log.push(a.test_read_saved_messages(false))),
    S::Shot("review-reaction"),
    S::Wait(0.35),
    S::Tracked("ux-chat-review-edit", Some(true)),
    S::Tracked("ux-chat-review-edit", Some(false)),
    S::Wait(0.5),
    S::WaitEditor,
    S::Wait(0.6),
    S::Do(|a, _, log| {
        log.push(format!(
            "handoff chat={} time={}",
            a.editor.editing_chat(),
            a.editor.test_chat_pos()
        ))
    }),
    S::Shot("review-editor-chat"),
    S::Wait(0.35),
    S::Tracked("ux-chat-back-review", Some(true)),
    S::Tracked("ux-chat-back-review", Some(false)),
    S::Wait(1.7),
    S::WaitFrame(App::test_review_frame),
    S::Do(|a, _, log| log.push(format!("back {}", a.test_read_saved_messages(false)))),
    S::Shot("review-return"),
    S::Wait(0.8),
    S::Do(|a, _, log| log.push(format!("still {}", a.test_read_saved_messages(false)))),
];
