//! Повторная вырезка из записи, без перезаписи первого клипа и черновика.
use crate::app::fmt_offset;
use crate::engine::{Engine, Event};
use crate::history::{self, Source};
use crate::store::{Clip, Config};
use crate::transcript::{self, Source as Recording};
use crate::w::{self, Kind, Pal};
use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq)]
struct Range {
    start: f64,
    end: f64,
}

impl Range {
    fn length(self) -> f64 {
        self.end - self.start
    }

    fn extend(self, before: f64, after: f64, total: Option<f64>) -> Self {
        let start = (self.start - before.max(0.0)).max(0.0);
        let end = (self.end + after.max(0.0)).min(total.unwrap_or(f64::INFINITY).max(self.end));
        Self { start, end }
    }

    fn label(self) -> String {
        let time = |s: f64| fmt_offset((s * 100.0).round() / 100.0);
        format!(
            "{} – {}   ·   {}",
            time(self.start),
            time(self.end),
            time(self.length())
        )
    }
}

fn original(clip: &Clip) -> Option<(Source, Range)> {
    if clip.edited()
        || clip.is_full_recording()
        || matches!(clip.source.as_str(), "Эфир" | "Клип зрителей" | "Подборка")
    {
        return None;
    }
    let source = Source::from_clip(clip)?;
    let (start, length) = match &source {
        Source::Local(_, a, n) | Source::Section(_, a, n) | Source::TwitchVod(_, a, n) => (*a, *n),
        Source::Direct(_) => return None,
    };
    (start + length).is_finite().then_some((
        source,
        Range {
            start,
            end: start + length,
        },
    ))
}

pub fn available(clip: &Clip) -> bool {
    original(clip).is_some()
}

fn duration(source: &Source, stop: &AtomicBool) -> Option<f64> {
    let v = match source {
        Source::Local(path, ..) => crate::ff::video_duration_stoppable(path, stop),
        Source::TwitchVod(id, ..) => crate::twitch::vod_info(id).ok()??.length as f64,
        Source::Section(url, ..) => crate::extra::yt_info_with_stop(url, stop).ok()?.length as f64,
        Source::Direct(_) => return None,
    };
    (v.is_finite() && v > 0.0).then_some(v)
}

fn output_config(clip: &Clip, mut cfg: Config) -> Config {
    if let Some(q) = clip.rest.get("recording_quality").and_then(|v| v.as_u64()) {
        cfg.quality = q as u32;
    }
    let vertical = clip.files.iter().any(|f| f.ends_with("_9x16.mp4"));
    cfg.format = if vertical && clip.files.len() > 1 {
        "both"
    } else if vertical {
        "vertical"
    } else {
        "horizontal"
    }
    .into();
    cfg
}

// VOD lookup uses the updated source_offset. Any local messages are instead
// relative to the old file, so only prepending footage moves them.
fn rebase_chat(old: &Clip, clip: &mut Clip, before: f64) {
    if before <= 0. {
        return;
    }
    if clip.rest.remove("chat_lines").is_some() {
        let mut lines = crate::chat_lines::local(old);
        for line in &mut lines {
            line.at += before;
        }
        lines.retain(|line| line.at < clip.duration);
        if !lines.is_empty() && let Ok(value) = serde_json::to_value(lines) {
            clip.rest.insert("chat_lines".into(), value);
        }
    }
    if let Some(ms) = clip.rest.remove("chat_start_ms") {
        if let Some(start) = ms.as_i64().and_then(|t| t.checked_sub((before * 1000.).round() as i64))
            .filter(|&t| t > 0) {
            clip.rest.insert("chat_start_ms".into(), start.into());
        } else {
            clip.rest.remove("chat_channel_id");
        }
    }
}

fn recut(
    e: &Engine,
    old: &Clip,
    cfg: &Config,
    range: Range,
    total: Option<f64>,
) -> Result<Clip, String> {
    let (source, initial) = original(old).ok_or(crate::t("Для этого клипа нет исходной записи."))?;
    if range.start < 0.0
        || range.start > initial.start
        || range.end < initial.end
        || range.length() <= initial.length() + 0.001
        || !range.length().is_finite()
    {
        return Err(crate::t("Добавь время в начало или конец клипа.").into());
    }
    let origin = if let Source::Local(path, ..) = &source {
        Some((old.check_recording(path)?, path.clone()))
    } else {
        None
    };
    let recording = match source {
        Source::Local(path, ..) => {
            if !Path::new(&path).is_file() {
                return Err(
                    crate::t("Исходная запись перемещена или удалена. Верни файл на прежнее место.").into(),
                );
            }
            Recording::FileOrUrl(path)
        }
        Source::TwitchVod(id, ..) => Recording::Twitch(id),
        Source::Section(url, ..) => Recording::FileOrUrl(url),
        Source::Direct(_) => return Err(crate::t("Нужна запись, из которой вырезан клип.").into()),
    };
    e.progress(crate::t("Открываю исходную запись…"), 0.01);
    let (files, src, duration) = transcript::render_section(
        e,
        &recording,
        cfg,
        (range.start, range.length()),
        "Новые границы",
        true,
        old.source_audio_track(),
        &|stage, p| e.progress(stage, p),
    )?;
    let mut clip=old.clone();
    clip.clear_ownership();
    // A longer clip needs an independent review, even if the peak is the same.
    clip.neural_review = None;
    if let Some((version, path)) = origin {
        version.verify(&path)?;
        clip.remember_recording(&version);
    }
    clip.id = format!("{:016x}", rand::random::<u64>());
    clip.created.clear();
    clip.files = files;
    clip.src = src;
    clip.duration = duration;
    clip.title = format!(
        "{} · Границы {}–{}",
        old.title.split(" · Границы ").next().unwrap_or_default(),
        fmt_offset(range.start),
        fmt_offset(range.end)
    );
    // Копия остаётся частью нарезки без оценки, но не попадает в очередь исходной серии.
    if old.is_slice() {
        clip.rest
            .insert("slice_batch".into(), clip.id.clone().into());
    }
    clip.rest.remove("download_bytes");
    rebase_chat(old, &mut clip, initial.start - range.start);
    clip.rest.insert("source_offset".into(), range.start.into());
    clip.rest
        .insert("source_length".into(), range.length().into());
    clip.rest
        .insert("recording_quality".into(), cfg.quality.into());
    if let Some(total) = total {
        clip.rest.insert("recording_duration".into(), total.into());
    }
    for path in clip.files.clone().into_iter().chain(std::iter::once(clip.src.clone())) {
        if !path.is_empty(){clip.claim_created_file(std::path::Path::new(&path)).map_err(|e|e.to_string())?;}
    }
    for path in clip.files.clone(){
        use std::io::Write;
        let txt=std::path::Path::new(&path).with_extension("txt");
        if let Ok(mut f)=std::fs::File::create_new(&txt)
            && f.write_all(clip.desc.as_bytes()).and_then(|_|f.sync_all()).is_ok(){
            drop(f);
            let _=clip.claim_created_file(&txt);
            }
    }
    Ok(clip)
}

enum Probe {
    Duration(Option<f64>),
    Size(Option<u64>),
}

pub struct Dialog {
    recording: crate::store::RecordingCheck,
    clip: Clip,
    cfg: Config,
    initial: Range,
    before: f64,
    after: f64,
    total: Option<f64>,
    local: bool,
    bytes: Option<u64>,
    waiting: bool,
    started: Instant,
    stop: Arc<AtomicBool>,
    rx: mpsc::Receiver<Probe>,
}

impl Drop for Dialog {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl Dialog {
    pub fn new(mut clip: Clip, config: Config) -> Option<Self> {
        let (source, initial) = original(&clip)?;
        let recording = clip.check_for_dialog(&source);
        let cfg = output_config(&clip, config);
        let quality = cfg.quality;
        let total = clip
            .rest
            .get("recording_duration")
            .and_then(|v| v.as_f64())
            .filter(|s| *s > 0.0);
        let local = matches!(source, Source::Local(..));
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        if total.is_none() || !local {
            let flag = stop.clone();
            std::thread::spawn(move || {
                if total.is_none() {
                    let _ = tx.send(Probe::Duration(duration(&source, &flag)));
                }
                if !local && !flag.load(Ordering::Acquire) {
                    let n = source.estimate(quality, &flag).map(|(n, _)| n);
                    let _ = tx.send(Probe::Size(n));
                }
            });
        }
        Some(Self {
            recording,
            clip,
            cfg,
            initial,
            before: 0.0,
            after: 0.0,
            total,
            local,
            bytes: None,
            waiting: total.is_none() || !local,
            started: Instant::now(),
            stop,
            rx,
        })
    }

    fn start(&self, eng: &Engine, range: Range) {
        let (old, cfg, total) = (self.clip.clone(), self.cfg.clone(), self.total);
        eng.start(move |e| {
            let result = recut(&e, &old, &cfg, range, total);
            e.progress("", 0.0);
            match result {
                Ok(c) => {
                    let message = crate::tf!("Копия сохранена · {}", fmt_offset(c.duration));
                    match e.add_clip(c) {
                        Ok(_) => e.emit(Event::Say(message)),
                        Err(error)=> {e.log(&error);e.emit(Event::Say(error));}
                    }
                }
                Err(err) if !e.stopped() => {
                    e.log(&err);
                    e.emit(Event::Say(err));
                }
                Err(_) => {}
            }
        });
    }

    pub fn show(&mut self, ctx: &egui::Context, p: &Pal, eng: &Engine) -> bool {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Probe::Duration(total) => {
                    self.total = total;
                    if self.local {
                        self.waiting = false;
                    }
                }
                Probe::Size(n) => {
                    self.bytes = n;
                    self.waiting = false;
                }
            }
        }
        if self.waiting {
            self.waiting = self.started.elapsed() < Duration::from_secs(12);
            ctx.request_repaint_after(Duration::from_millis(150));
        }
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::unique("extend_clip"))
            .backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(22))
            .show(ctx, |ui| {
                ui.set_width((ctx.content_rect().width() - 64.0).clamp(280.0, 438.0));
                w::title(ui, p, crate::t("Изменить границы"), w::T_TITLE);
                ui.add(
                    egui::Label::new(egui::RichText::new(&self.clip.title).color(p.muted))
                        .truncate(),
                )
                .on_hover_text(&self.clip.title);
                ui.add_space(w::GAP_M);
                let tail = self
                    .total
                    .map(|t| (t - self.initial.end).max(0.0))
                    .unwrap_or(86400.0);
                self.after = self.after.min(tail);
                for (label, v, limit) in [
                    (crate::t("Добавить в начало"), &mut self.before, self.initial.start),
                    (crate::t("Добавить в конец"), &mut self.after, tail),
                ] {
                    ui.horizontal(|ui| {
                        w::form_label(ui, p, label, 148.0, false);
                        if limit < 0.001 {
                            ui.colored_label(p.muted, crate::t("Край записи"));
                        } else {
                            w::stepper(ui, p, v, 1.0, 0.0, limit, 2, crate::t(" с"));
                        }
                    });
                }
                ui.add_space(w::GAP_S);
                w::line(ui, p);
                ui.add_space(w::GAP_S);
                let range = self.initial.extend(self.before, self.after, self.total);
                for (label, span, muted) in [(crate::t("Было"), self.initial, true), (crate::t("Станет"), range, false)]
                {
                    ui.horizontal(|ui| {
                        w::form_label(ui, p, label, 78.0, muted);
                        ui.colored_label(if muted { p.muted } else { p.text }, span.label());
                    });
                }
                ui.add_space(w::GAP_S);
                let info = if self.local {
                    crate::t("Исходная запись на компьютере. Скачивать ничего не нужно.").into()
                } else if let Some(size) = self.bytes {
                    let bytes =
                        (size as f64 * range.length() / self.initial.length()).ceil() as u64;
                    crate::tf!(
                        "Для нового отрезка скачается примерно {}.",
                        history::bytes(bytes)
                    )
                } else if self.waiting {
                    crate::t("Уточняю объём загрузки…").into()
                } else {
                    crate::t("Потребуется загрузка отрезка. Сервис не сообщил размер.").into()
                };
                if let Some(warning) = self.recording.notice() {
                    w::wrap(ui, p, warning, w::T_TEXT, false);
                } else {
                    w::wrap(ui, p, info, w::T_HINT, true);
                }
                w::wrap(
                    ui,
                    p,
                    crate::t("Копия будет без монтажа. Текущий клип и его правки сохранятся."),
                    w::T_HINT,
                    true,
                );
                ui.add_space(w::GAP_M);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let can_save = self.recording.allowed() && range.length() > self.initial.length() + 0.001 && !eng.is_busy();
                    if w::button_dim(ui, p, "Сохранить копию", Kind::Accent, can_save, false)
                        .clicked()
                        && can_save
                    {
                        self.start(eng, range);
                        close = true;
                    }
                    if w::button(ui, p, "Отмена", Kind::Soft).clicked() {
                        close = true;
                    }
                });
            });
        !close && !modal.should_close()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn sample() -> Clip {
        Clip {
            id: "original".into(),
            source: "Нарезка".into(),
            title: "Тест".into(),
            duration: 2.5,
            rest: serde_json::Map::from_iter([
                ("source_path".into(), "fixture.mp4".into()),
                ("source_offset".into(), 2.25.into()),
                ("source_length".into(), 2.5.into()),
                ("recording_duration".into(), 8.0.into()),
                ("slice_batch".into(), "batch".into()),
                ("moment_offset".into(), 3.into()),
            ]),
            ..Default::default()
        }
    }

    #[test]
    fn extending_the_head_rebases_chat_once_while_extending_the_tail_preserves_it() {
        let mut old = sample();
        old.rest.insert("chat_lines".into(), serde_json::json!([
            {"at":1.25, "text":"gg", "author":"Nick"}
        ]));
        old.rest.insert("chat_start_ms".into(), 1_700_000_000_500_i64.into());
        let mut first = old.clone();
        first.duration = 4.;
        rebase_chat(&old, &mut first, 1.5);
        assert_eq!(crate::chat_lines::local(&old)[0].at, 1.25);
        assert_eq!(crate::chat_lines::local(&first)[0].at, 2.75);
        assert_eq!(first.rest["chat_start_ms"], 1_699_999_999_000_i64);
        let mut second = first.clone();
        second.duration = 6.;
        rebase_chat(&first, &mut second, 0.);
        assert_eq!(second.rest, first.rest);
    }

    fn engine(cfg: &Config) -> Engine {
        let store = crate::store::Store {
            cfg: cfg.clone(),
            clips: vec![],
        };
        Engine::new(
            Arc::new(Mutex::new(store)),
            crossbeam_channel::unbounded().0,
        )
    }

    #[test]
    #[ignore = "FC_TEST_VOICE isolated local recording"]
    fn analysis_voice_restores_and_extends_twice() {
        let path = std::env::var("FC_TEST_VOICE").unwrap();
        assert!(std::env::var_os("FC_PROFILE_DIR").is_some() && crate::ff::ffmpeg().is_some());
        let index = crate::ff::editor_info(&path).2.iter().position(|v| v.title.contains("Микрофон")).unwrap();
        let dir = crate::live::SessionDir::new("voice-recut").unwrap();
        let cfg = Config { out_dir: dir.0.to_string_lossy().into_owned(), format: "horizontal".into(), gpu_encode: false, ..Default::default() };
        let e = engine(&cfg);
        let mut c = sample();
        c.rest.insert("source_path".into(), path.into());
        c.rest.insert("source_offset".into(), 23.into());
        c.rest.insert("recording_duration".into(), 36.into());
        c.remember_source_audio(Some(index));
        let first = crate::history::restore_voice_fixture(&e, c).unwrap();
        let second = recut(&e, &first, &cfg, Range { start: 22., end: 26. }, Some(36.)).unwrap();
        let third = recut(&e, &second, &cfg, Range { start: 21., end: 27. }, Some(36.)).unwrap();
        for cut in [first, second, third] {
            assert_eq!(cut.source_audio_track(), Some(index));
            assert_eq!(crate::ff::editor_info(&cut.src).2.len(), 1);
            let levels = crate::ff::levels_on_track(&cut.src, None, None, Some(0), None, |_| {});
            assert!(levels.iter().any(|&v| v > -40.));
            eprintln!("source={index} output=0 length={} levels={levels:?}", cut.duration);
        }
    }

    #[test]
    fn keeps_subsecond_offsets_and_never_extends_beyond_footage() {
        let (_, span) = original(&sample()).unwrap();
        assert_eq!(
            span.extend(0.5, 0.0, None),
            Range {
                start: 1.75,
                end: 4.75
            }
        );
        assert_eq!(
            span.extend(0.0, 3.0, None),
            Range {
                start: 2.25,
                end: 7.75
            }
        );
        assert_eq!(
            span.extend(30.0, 30.0, Some(8.0)),
            Range {
                start: 0.0,
                end: 8.0
            }
        );
        assert_eq!(span.extend(-1.0, 0.0, Some(4.0)), span);
        let mut c = sample();
        c.rest.remove("source_path");
        assert!(!available(&c));
        c.url = "https://www.twitch.tv/videos/123456".into();
        assert!(matches!(original(&c), Some((Source::TwitchVod(..), _))));
        c.url = "https://kick.com/streamer/videos/12345678-1234-1234-1234-123456789012".into();
        assert!(
            matches!(original(&c), Some((Source::TwitchVod(id, ..), _)) if crate::kick::is_vod(&id))
        );
        c.url = "https://www.youtube.com/watch?v=abcdefghijk".into();
        assert!(matches!(original(&c), Some((Source::Section(..), _))));
        for label in ["Эфир", "Клип зрителей", "Редактор", "Подборка"]
        {
            c.source = label.into();
            assert!(!available(&c));
        }
    }

    #[test]
    fn dialog_renders_and_clamps_to_available_tail() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let palette = w::palette("dark");
        let cfg = Config::default();
        let e = engine(&cfg);
        let mut c = sample();
        c.title = "Длинное название ".repeat(20);
        let mut d = Dialog::new(c, cfg).unwrap();
        d.after = 30.0;
        for width in [460.0, 1024.0] {
            d.before = 0.0;
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 560.0));
            let frame = |d: &mut Dialog, events| {
                let input = egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |_| {
                    assert!(d.show(&ctx, &palette, &e));
                });
                out.textures_delta.clear();
                out.shapes
                    .into_iter()
                    .filter_map(|item| {
                        let egui::epaint::Shape::Text(t) = item.shape else {
                            return None;
                        };
                        let r = t.visual_bounding_rect();
                        (item.clip_rect.expand(1.).contains_rect(r)
                            && r.right() <= width
                            && r.left() >= 0.0)
                            .then(|| (t.galley.text().to_owned(), r.center()))
                    })
                    .collect::<Vec<_>>()
            };
            for _ in 0..3 {
                frame(&mut d, vec![]);
            }
            let texts = frame(&mut d, vec![]);
            for label in [
                "Добавить в начало",
                "Добавить в конец",
                "Сохранить копию",
                "Было",
                "Станет",
            ] {
                assert!(
                    texts.iter().any(|(t, _)| t == label),
                    "missing {label} at {width}: {texts:?}"
                );
            }
            assert_eq!(d.after, 3.25);
            let click = |d: &mut Dialog, pos| {
                frame(d, vec![egui::Event::PointerMoved(pos)]);
                for pressed in [true, false] {
                    frame(
                        d,
                        vec![egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        }],
                    );
                }
            };
            let plus = w::test_button_rects(&ctx, "+");
            assert_eq!(plus.len(), 2, "stepper buttons at {width}: {plus:?}");
            let plus_in_row = |label: &str| {
                let y = texts.iter().find(|(t, _)| t == label).unwrap().1.y;
                plus.iter()
                    .find(|r| screen.contains_rect(**r) && r.y_range().contains(y))
                    .unwrap_or_else(|| panic!("missing + for {label} at {width}: {plus:?}"))
                    .center()
            };
            let pos = plus_in_row("Добавить в начало");
            assert!(pos.y < plus_in_row("Добавить в конец").y);
            click(&mut d, pos);
            assert_eq!(d.before, 1.0);
            assert_eq!(d.after, 3.25);
            let texts = frame(&mut d, vec![]);
            let number = texts.iter().find(|(t, _)| t == "1.00 с").unwrap().1;
            click(&mut d, number);
            frame(&mut d, vec![egui::Event::Text("1,75".to_string())]);
            frame(
                &mut d,
                vec![egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }],
            );
            frame(&mut d, vec![]);
            assert_eq!(d.before, 1.75);
        }
    }

    #[test]
    #[ignore = "Uses local FFmpeg to render an audio/video recording, clip and two copies"]
    fn renders_original_range_twice_without_overwriting() {
        use crate::ff;
        let temp = crate::live::SessionDir::new("test_extend").unwrap();
        let path = temp.0.join("recording.mp4").to_string_lossy().into_owned();
        let result = ff::run(&[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=320x180:r=24:d=8",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=660:duration=8",
            "-c:v",
            "libx264",
            "-c:a",
            "aac",
            &path,
        ]);
        assert!(ff::ok(&result), "{}", ff::err_text(&result));
        let cfg = Config {
            out_dir: temp.0.to_string_lossy().into_owned(),
            format: "horizontal".into(),
            gpu_encode: false,
            ..Default::default()
        };
        let e = engine(&cfg);
        let mut c = sample();
        c.rest.insert("source_path".into(), path.clone().into());
        let (source, span) = original(&c).unwrap();
        let full = duration(&source, &e.stop).unwrap();
        assert!((full - 8.0).abs() < 0.08);
        let old = temp.0.join("first.mp4");
        assert!(ff::ok(&ff::cut_exact(
            &path,
            span.start,
            span.length(),
            &old,
            &e.stop
        )));
        c.src = old.to_string_lossy().into_owned();
        c.files = vec![c.src.clone()];
        let snapshot = std::fs::read(&old).unwrap();
        let first = recut(&e, &c, &cfg, span.extend(1.0, 1.5, Some(full)), Some(full)).unwrap();
        assert_ne!(first.id, c.id);
        assert_ne!(first.src, c.src);
        assert!(first.is_slice());
        assert_ne!(first.rest["slice_batch"], c.rest["slice_batch"]);
        assert_eq!(first.rest["moment_offset"], 3);
        assert!(ff::probe(&first.src).2);
        let (_, mid) = original(&first).unwrap();
        assert_eq!(
            mid,
            Range {
                start: 1.25,
                end: 6.25
            }
        );
        assert!((first.duration - 5.0).abs() < 0.08);
        let longer = recut(
            &e,
            &first,
            &cfg,
            mid.extend(100.0, 100.0, Some(full)),
            Some(full),
        )
        .unwrap();
        assert!((longer.duration - 8.0).abs() < 0.08);
        assert_ne!(first.src, longer.src);
        assert!(longer.owned_media().iter().all(|asset|!first.owned_media().iter().any(|old|old.path==asset.path)));
        assert!(longer.owned_media().iter().any(|asset|Path::new(&asset.path)==Path::new(&longer.src).canonicalize().unwrap() && asset.still_owned().unwrap()));
        assert!(Path::new(&first.src).is_file() && ff::probe(&longer.src).2);
        assert_eq!(std::fs::read(&old).unwrap(), snapshot);
        println!(
            "Saved {:.3}s -> {:.3}s -> {:.3}s, audio present, original intact",
            c.duration, first.duration, longer.duration
        );
        assert!(recut(&e, &c, &cfg, span, Some(full)).is_err());
        let mut missing = c.clone();
        missing.rest.insert(
            "source_path".into(),
            temp.0
                .join("gone.mp4")
                .to_string_lossy()
                .into_owned()
                .into(),
        );
        assert!(recut(&e, &missing, &cfg, mid, Some(full)).is_err());
    }
}
