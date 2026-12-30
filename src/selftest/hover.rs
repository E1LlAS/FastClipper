//! Debug-only walk through the real library. Seed library-fixture-{0,1}.mp4
//! (short local videos, quiet test audio) in FC_TEST/FastClipperProfile/home.
use super::S;
use egui::{Context, Id, Pos2, Rect};

pub(crate) fn active() -> bool {
    static ACTIVE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
        std::env::var_os("FC_TEST").is_some_and(|s| !s.is_empty())
            && std::env::var_os("FC_PROFILE_DIR").is_none()
            && std::env::var_os("FC_TEST_LIBRARY").is_some()
            && std::env::var("FC_TEST_LIBRARY_CARDS").as_deref() == Ok("ready")
            && std::env::var("FC_TEST_CLIP_HOVER").as_deref() == Ok("1")
    });
    *ACTIVE
}

fn track(ctx: &Context, name: &'static str, pos: Pos2) {
    ctx.data_mut(|d| d.insert_temp(Id::unique(name), pos));
}

pub(crate) fn thumbnail(ctx: &Context, clip: &str, media: Rect, popup: bool) {
    if !active() {
        return;
    }
    let target = match (clip, popup) {
        ("library-fixture-0", false) => "hover-first",
        ("library-fixture-1", false) => "hover-next",
        ("library-fixture-0", true) if media.width() < 70. => "hover-row",
        _ => return,
    };
    track(ctx, target, media.center());
}

pub(crate) fn controls(ctx: &Context, rail: Rect, speaker: Rect) {
    if !active() {
        return;
    }
    track(ctx, "hover-half", rail.center());
    track(
        ctx,
        "hover-quarter",
        rail.left_center().lerp(rail.right_center(), 0.25),
    );
    track(ctx, "hover-mute", speaker.center());
}

fn state(app: &mut crate::app::App, _: &Context, log: &mut Vec<String>) {
    log.push(format!(
        "{} {}",
        app.test_clip_hover_state(),
        app.test_library_state()
    ));
}

pub(super) const PLAN: &[S] = &[
    S::Wait(0.65),
    S::Do(|a, _, log| {
        a.test_library_filter(false, "");
        log.push(a.test_clip_thumbs());
    }),
    S::Wait(0.6),
    S::Tracked("hover-first", None),
    S::Wait(1.6),
    S::Do(state),
    S::Shot("01-muted"),
    S::Wait(0.35),
    S::Do(state),
    S::Shot("02-advanced"),
    S::Tracked("hover-half", Some(true)),
    S::Tracked("hover-half", Some(false)),
    S::Wait(0.7),
    S::Do(state),
    S::Shot("03-half"),
    S::Tracked("hover-half", Some(true)),
    S::Tracked("hover-quarter", None),
    S::Tracked("hover-quarter", Some(false)),
    S::Wait(0.3),
    S::Do(state),
    S::Shot("04-drag"),
    S::Tracked("hover-mute", Some(true)),
    S::Tracked("hover-mute", Some(false)),
    S::Wait(0.3),
    S::Do(state),
    S::Tracked("hover-mute", Some(true)),
    S::Tracked("hover-mute", Some(false)),
    S::Wait(0.65),
    S::Do(state),
    S::Tracked("hover-next", None),
    S::Wait(1.6),
    S::Do(state),
    S::Shot("05-next-muted"),
    S::Pointer(10., 10., None),
    S::Wait(0.2),
    S::Do(state),
    S::Do(|a, _, _| a.test_library_filter(true, "")),
    S::Wait(0.45),
    S::Tracked("hover-row", None),
    S::Wait(1.6),
    S::Do(state),
    S::Shot("06-row"),
    S::Tracked("hover-quarter", Some(true)),
    S::Tracked("hover-quarter", Some(false)),
    S::Wait(0.7),
    S::Do(state),
    S::Shot("07-row-volume"),
    S::Do(|a, _, _| a.go_tab(1, a.now())),
    S::Wait(0.25),
    S::Do(state),
];
