//! Exercise actual widgets in the isolated off-screen desktop test window.
//! Only synthetic clips are opened. The recording action opens a local
//! options dialog. The test stops there, before any transfer or analysis.
use super::S;
mod subtitles;
use egui::{Context, Id, Rect};

fn scene() -> &'static str {
    static SCENE: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        if std::env::var_os("FC_TEST").is_none_or(|s| s.is_empty())
            || std::env::var_os("FC_PROFILE_DIR").is_some()
        {
            return String::new();
        }
        std::env::var("FC_TEST_USABILITY").unwrap_or_default()
    });
    &SCENE
}

pub(super) fn plan() -> Option<&'static [S]> {
    match scene() {
        "links" => Some(LINKS),
        "projects" => Some(PROJECTS),
        "rating" => Some(RATING),
        "replay" => Some(super::replay::PLAN),
        "chat" => Some(super::replay::CHAT),
        "transfer" => Some(TRANSFER),
        "subtitles" => Some(subtitles::PLAN),
        _ => None,
    }
}

pub(crate) fn track(ctx: &Context, label: &str, rect: Rect) {
    static REVIEW: std::sync::LazyLock<bool> = std::sync::LazyLock::new(super::review::enabled);
    if *REVIEW {
        let key = match label {
            "Добавить запись" => "review-add",
            "Выделить в списке" => "review-apply",
            "Продолжить отбор" => "review-resume",
            "Итоги отбора" => "review-results",
            "Сбросить отбор" => "review-reset",
            "Сбросить" => "review-confirm-reset",
            "К отбору" => "review-return",
            s if s.starts_with("К отбору · ") || s.starts_with("Back to review · ") => "review-return",
            _ => return,
        };
        ctx.data_mut(|d| d.insert_temp(Id::unique(key), rect.center()));
        return;
    }
    if label == "ux-auto-clips" && std::env::var_os("FC_TEST_START").is_some() {
        ctx.data_mut(|d| d.insert_temp(Id::unique(label), rect.center()));
        return;
    }
    if scene().is_empty() {
        return;
    }
    if matches!(scene(),"replay" | "chat") && (label.starts_with("ux-live-") || label.starts_with("ux-chat-") || label.starts_with("ux-watch-") || label=="ux-preview-volume") {
        ctx.data_mut(|d| d.insert_temp(Id::unique(label), rect.center()));
        return;
    }
    let key = match label {
        "Скачать Whisper" | "Download Whisper" if scene()=="subtitles" => "ux-whisper",
        "Отмена" | "Cancel" if scene()=="subtitles" => "ux-cancel",
        "Перевести…" | "Translate…" if scene()=="subtitles" => "ux-translate",
        "Перевести" | "Translate" | "Настроить Qwen" | "Set up Qwen" if scene()=="subtitles" => "ux-translate-start",
        "Открыть клип" | "Open clip" if matches!(scene(),"replay" | "chat") => "ux-live-open-saved",
        "Свернуть панель стримеров" => "ux-collapse",
        "Свернуть" if scene() == "transfer" => "ux-meter-collapse",
        "Развернуть" if scene() == "transfer" => "ux-meter-expand",
        "Стоп" if scene() == "transfer" => "ux-meter-stop",
        "Стримеры" => "ux-expand",
        "Недавние проекты" | "Недавние" => "ux-recents",
        "Открыть" => "ux-open",
        "Продолжить монтаж" => "ux-resume",
        "ux-score" => "ux-score",
        "ux-favorites" => "ux-favorites",
        "Выбрать инструменты" => "ux-choose",
        "Добавить «Рамки»" => "ux-add-frame",
        "Открыть запись" => "ux-recording",
        "Режиссёр" => "ux-director",
        "Скрыть подсказку" => "ux-dismiss-tip",
        _ => return,
    };
    ctx.data_mut(|d| d.insert_temp(Id::unique(key), rect.center()));
}

fn state(a: &mut crate::app::App, _: &Context, log: &mut Vec<String>) {
    log.push(a.test_home_actions("state"));
}

fn clear(a: &mut crate::app::App, _: &Context, log: &mut Vec<String>) {
    log.push(a.test_home_actions("clear"));
}

const LINKS: &[S] = &[
    S::Wait(0.65),
    S::Shot("00-home"),
    S::Paste("https://clips.twitch.tv/DesignerLocalFixture"),
    S::Wait(0.36),
    S::Do(state),
    S::Shot("01-clip"),
    S::Do(clear),
    S::Wait(0.2),
    S::Paste("https://www.twitch.tv/videos/123456789?t=20s"),
    S::Wait(0.36),
    S::Do(state),
    S::Shot("02-vod"),
    S::Do(clear),
    S::Wait(0.2),
    S::Paste("https://kick.com/artist"),
    S::Wait(0.36),
    S::Do(state),
    S::Shot("03-channel"),
    S::Do(clear),
    S::Wait(0.2),
    S::Paste("https://youtube.com/shorts/DemoTest_01"),
    S::Wait(0.36),
    S::Do(state),
    S::Shot("04-shorts"),
    S::Do(clear),
    S::Wait(0.2),
    S::Paste("https://twitch.tv.not-a-source.invalid/artist"),
    S::Wait(0.36),
    S::Do(state),
    S::Shot("05-unrelated"),
    S::Do(clear),
    S::Wait(0.2),
    S::Paste("https://www.twitch.tv/videos/123456789?t=20s"),
    S::Wait(0.36),
    S::Tracked("ux-recording", Some(true)),
    S::Tracked("ux-recording", Some(false)),
    S::Wait(0.5),
    S::Do(state),
    S::Shot("06-recording-dialog"),
    S::Do(|_, ctx, _| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1024., 640.)));
    }),
    S::Wait(0.7),
    S::Shot("07-narrow-recording"),
];

const RATING: &[S] = &[
    S::Wait(0.65),
    S::Do(|a, _, log| log.push(a.test_clip_thumbs())),
    S::Wait(0.45),
    S::Shot("00-grid"),
    S::Tracked("ux-score", None),
    S::Wait(1.0),
    S::Shot("01-hint"),
    S::Tracked("ux-score", Some(true)),
    S::Tracked("ux-score", Some(false)),
    S::Wait(0.45),
    S::Shot("02-rating"),
    S::Do(state),
    S::Pointer(350., 70., Some(true)),
    S::Pointer(350., 70., Some(false)),
    S::Wait(0.3),
    S::Tracked("ux-collapse", Some(true)),
    S::Tracked("ux-collapse", Some(false)),
    S::Wait(0.7),
    S::Do(state),
    S::Shot("03-collapsed"),
    S::Tracked("ux-expand", Some(true)),
    S::Tracked("ux-expand", Some(false)),
    S::Wait(0.7),
    S::Do(state),
    S::Shot("04-expanded"),
    S::Do(|a, ctx, log| {
        log.push(a.test_home_actions("two"));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1024., 640.)));
    }),
    S::Wait(0.7),
    S::Shot("05-narrow-batch"),
    S::Do(|a, ctx, _| {
        a.test_language(true, 0);
        a.test_theme(ctx, "glass_dark");
    }),
    S::Wait(0.7),
    S::Shot("06-narrow-glass-en"),
];

// Drive the real footer and activity modal through the same counters as
// FFmpeg / yt-dlp. No media or external links are opened in this scene.
fn transfer(app:&mut crate::app::App, log:&mut Vec<String>, panel:bool, case:&str) {
    use crate::transfer::{Download, Progress, hls, ytdlp};
    let data = match case {
        "audio" => hls::Meter::new(Some(3600.),160_000,None,true).sample(900.,None),
        "video" => hls::Meter::new(Some(7200.),4_800_000,None,true).sample(432.,None),
        "waiting" => Download::default(),
        "unknown" => ytdlp::Meter::default().bytes("downloading 78400000 NA NA NA NA NA").unwrap(),
        "tiny" => ytdlp::Meter::default().bytes("downloading 99994500 100000000 NA NA NA NA").unwrap(),
        "large" => ytdlp::Meter::default().bytes("downloading 1250000000 5330000000 NA NA NA NA").unwrap(),
        "last" => ytdlp::Meter::default().bytes("downloading 4250000000 4336000000 NA NA NA NA").unwrap(),
        "boundary" => ytdlp::Meter::default().bytes("downloading 1000000000 2000000000 NA NA NA NA").unwrap(),
        "unknown-large" => ytdlp::Meter::default().bytes("downloading 1250000000 NA NA NA NA NA").unwrap(),
        _ => ytdlp::Meter::default().bytes("downloading 380000000 1000000000 NA NA NA NA").unwrap(),
    };
    let step = if panel { Progress::downloading(crate::t("Скачиваю звук записи…"),data,0.05,0.15) }
        else { Progress::downloading(crate::t("Скачиваю полную запись…"),data,0.05,0.88) };
    log.push(format!("{case} panel={panel} {}",step.line()));
    app.test_transfer(Some(step),panel);
}

const TRANSFER: &[S] = &[
    S::Wait(0.65),
    S::Do(|a,_,log| transfer(a,log,true,"audio")),S::Wait(0.5),S::Shot("01-audio"),
    S::Tracked("ux-meter-collapse",Some(true)), S::Tracked("ux-meter-collapse",Some(false)),
    S::Wait(0.46),S::Shot("01b-collapsed"),
    S::Tracked("ux-meter-expand",Some(true)), S::Tracked("ux-meter-expand",Some(false)),
    S::Wait(0.48),S::Shot("01c-expanded"),
    S::Tracked("ux-meter-stop",Some(true)), S::Tracked("ux-meter-stop",Some(false)),
    S::Wait(0.42),S::Shot("01d-stopping"),
    S::Do(|a,_,log| transfer(a,log,false,"video")),S::Wait(0.5),S::Shot("02-video"),
    S::Do(|a,_,log| transfer(a,log,false,"large")),S::Wait(0.48),S::Shot("02b-large"),
    S::Do(|a,_,log| transfer(a,log,false,"last")),S::Wait(0.48),S::Shot("02c-last"),
    S::Do(|a,_,log| transfer(a,log,false,"boundary")),S::Wait(0.48),S::Shot("02d-boundary"),
    S::Do(|a,_,log| transfer(a,log,false,"exact")),S::Wait(0.42),S::Shot("03-exact"),
    S::Do(|a,_,log| transfer(a,log,false,"waiting")),S::Wait(0.42),S::Shot("04-wait"),
    S::Do(|a,_,log| transfer(a,log,true,"unknown")),S::Wait(0.48),S::Shot("05-unknown"),
    S::Do(|a,_,log| transfer(a,log,true,"unknown-large")),S::Wait(0.48),S::Shot("05b-unknown-large"),
    S::Do(|a,ctx,log|{
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(540.,480.)));
        transfer(a,log,true,"audio");
    }),S::Wait(0.65),S::Shot("06-narrow"),
    S::Tracked("ux-meter-collapse",Some(true)), S::Tracked("ux-meter-collapse",Some(false)),
    S::Wait(0.48),S::Shot("06b-collapsed"),
    S::Tracked("ux-meter-expand",Some(true)), S::Tracked("ux-meter-expand",Some(false)),
    S::Wait(0.48),S::Shot("06c-expanded"),
    S::Tracked("ux-meter-stop",Some(true)), S::Tracked("ux-meter-stop",Some(false)),
    S::Wait(0.42),S::Shot("06d-stopping"),
    S::Do(|a,_,log| transfer(a,log,false,"video")),S::Wait(0.48),S::Shot("07-narrow"),
    S::Do(|a,_,log| transfer(a,log,false,"last")),S::Wait(0.48),S::Shot("07b-narrow-last"),
    S::Do(|a,ctx,log|{
        a.test_theme(ctx,"light");
        transfer(a,log,false,"tiny");
    }),S::Wait(0.48),S::Shot("08-tiny"),
    S::Do(|a,ctx,log|{
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1024.,640.)/ctx.pixels_per_point()));
        a.test_language(true,2);
        a.test_theme(ctx,"glass_dark");
        transfer(a,log,true,"audio");
    }),S::Wait(0.65),S::Shot("09-glass"),
    S::Do(|a,_,log| transfer(a,log,false,"exact")),S::Wait(0.48),S::Shot("10-glass"),
    S::Do(|a,_,log| transfer(a,log,false,"large")),S::Wait(0.48),S::Shot("10b-glass-gb"),
    S::Do(|a,_,log| transfer(a,log,false,"last")),S::Wait(0.48),S::Shot("10c-glass-last"),
    S::Do(|a,ctx,log|{
        a.test_language(false,2);
        a.test_theme(ctx,"ny_dark");
        transfer(a,log,false,"video");
    }),S::Wait(0.65),S::Shot("11-winter"),
    S::Do(|a,_,_| a.test_transfer(None,false)),S::Wait(0.62),S::Shot("12-finished"),
];

const PROJECTS: &[S] = &[
    S::Wait(0.65),
    S::Do(|a, _, log| log.push(a.test_clip_thumbs())),
    S::Wait(0.45),
    S::Do(|a, _, log| log.push(a.test_home_actions("two"))),
    S::Wait(0.5),
    S::Shot("01-selection"),
    S::Tracked("ux-open", Some(true)),
    S::Tracked("ux-open", Some(false)),
    S::Wait(0.6),
    S::WaitInput,
    S::WaitEditor,
    S::Wait(0.6),
    S::Do(state),
    S::Shot("02-editor"),
    S::Tracked("ux-favorites", Some(true)),
    S::Tracked("ux-favorites", Some(false)),
    S::Wait(0.48),
    S::Shot("03-favorites"),
    S::Tracked("ux-add-frame", Some(true)),
    S::Tracked("ux-add-frame", Some(false)),
    S::Wait(0.4),
    S::Shot("03b-favorites"),
    S::Tracked("ux-choose", Some(true)),
    S::Tracked("ux-choose", Some(false)),
    S::Wait(0.4),
    S::Shot("03c-options"),
    S::Pointer(40., 45., Some(true)),
    S::Pointer(40., 45., Some(false)),
    S::Wait(0.3),
    S::Do(|a, _, log| log.push(a.test_home_actions("edit"))),
    S::Wait(0.8),
    S::Do(state),
    S::Shot("04-resume"),
    S::Tracked("ux-recents", Some(true)),
    S::Tracked("ux-recents", Some(false)),
    S::Wait(0.5),
    S::Shot("05-recent-menu"),
    S::Pointer(350., 70., Some(true)),
    S::Pointer(350., 70., Some(false)),
    S::Wait(0.32),
    S::Tracked("ux-resume", Some(true)),
    S::Tracked("ux-resume", Some(false)),
    S::Wait(0.6),
    S::WaitInput,
    S::WaitEditor,
    S::Wait(0.5),
    S::Do(state),
    S::Shot("06-resumed"),
    S::Do(|_, ctx, _| {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(1024., 640.)));
    }),
    S::Wait(0.7),
    S::Tracked("ux-favorites", Some(true)),
    S::Tracked("ux-favorites", Some(false)),
    S::Wait(0.48),
    S::Shot("07-narrow"),
    S::Tracked("ux-choose", Some(true)),
    S::Tracked("ux-choose", Some(false)),
    S::Wait(0.5),
    S::Shot("08-narrow-picker"),
    S::Pointer(40., 45., Some(true)),
    S::Pointer(40., 45., Some(false)),
    S::Wait(0.35),
    S::Tracked("ux-director", Some(true)),
    S::Tracked("ux-director", Some(false)),
    S::Wait(0.55),
    S::Shot("09-hint"),
    S::Tracked("ux-dismiss-tip", Some(true)),
    S::Tracked("ux-dismiss-tip", Some(false)),
    S::Wait(0.35),
    S::Shot("10-dismissed"),
];
