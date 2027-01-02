//! Single in-app DVR. The player cursor stays on a segment timestamp while the
//! buffer advances. A manual cut never follows the live edge behind the user's back.
use super::*;
use crate::live::replay::{Buffer, Span};
use crate::player::{FPS, Player};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const TAIL: f64 = 4.8;
const TICK: Duration = Duration::from_millis(25);
const STEP_HINT: Duration = Duration::from_millis(1400);

struct Probe {
    cancel: Arc<AtomicBool>,
    result: Receiver<((u32, u32), bool)>,
}

impl Drop for Probe {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}

#[derive(Clone, Copy)]
struct Scrub {
    span: Span,
    target: f64,
    play: bool,
}

#[derive(Debug, PartialEq)]
enum Resume {
    Live,
    Replay { at: f64, play: bool },
}

#[derive(Clone, Copy)]
enum Seek {
    Position { at: f64, play: bool },
    Frame(f64),
}

pub(super) struct LivePlayer {
    login: String,
    pub(super) pinned: bool,
    collapsed: bool,
    // None outside Chat. A true value means that Chat, rather than the
    // user, folded the player and should restore it on exit.
    chat_fold: Option<bool>,
    reader: crate::chat_lines::view::Reader,
    resume: bool,
    buffer: Option<Arc<Buffer>>,
    next: Option<Arc<Buffer>>,
    first: usize,
    player: Player,
    texture: Option<egui::TextureHandle>,
    media: Option<((u32, u32), bool)>,
    probe: Option<Probe>,
    sound: crate::clip_player::Sound,
    displayed: Option<f64>,
    stepped: bool,
    scrubbing: Option<Scrub>,
    follow: bool,
    paused: bool,
    opened: Instant,
    last_frame: Instant,
    last_preview: Option<(Instant, f64)>,
    error: Option<String>,
}

#[test]
fn pinned_stream_makes_room_for_chat_and_respects_manual_fold() {
    let mut live = LivePlayer::new("studio", true);
    live.make_room_for_chat(true);
    assert!(live.pinned && live.collapsed);
    live.make_room_for_chat(false);
    assert!(!live.collapsed);
    live.make_room_for_chat(true);
    live.toggle_fold();
    live.make_room_for_chat(true);
    assert!(!live.collapsed);
    live.toggle_fold();
    live.make_room_for_chat(false);
    assert!(live.collapsed);
    live.make_room_for_chat(true);
    live.make_room_for_chat(false);
    assert!(live.collapsed);
    live.toggle_fold();
    live.pinned = false;
    live.make_room_for_chat(true);
    assert!(!live.collapsed);
}

#[test]
fn folding_drops_only_the_live_cursor_that_can_expire_while_hidden() {
    for (playing, follow) in [(true, true), (true, false), (false, false)] {
        let mut live = LivePlayer::new("studio", true);
        live.player.playing = playing;
        live.follow = follow;
        live.paused = !playing;
        live.displayed = Some(12.);
        live.make_room_for_chat(true);
        live.make_room_for_chat(false);
        assert!(!live.collapsed && !live.player.playing);
        assert_eq!(
            (live.resume, live.follow, live.paused),
            (playing, follow, !playing)
        );
        assert_eq!(live.displayed, (!follow).then_some(12.));
    }
}

#[test]
fn live_frame_steps_show_milliseconds_in_both_directions_and_stay_paused() {
    let span = Span { from: 0., to: 65., first: 0, finished: false };
    let mut live = LivePlayer::new("studio", true);
    live.displayed = Some(60.);
    for (delta, stamp) in [
        (1., "1:00.033"), (1., "1:00.067"), (-1., "1:00.033"), (-1., "1:00.000"),
    ] {
        let at = live.prepare_seek(span, Seek::Frame(delta));
        assert!(live.paused && !live.follow);
        assert!(live.step_hint(Instant::now()).is_none(), "old frame still visible");
        // Simulate poll() receiving the new frame after a slow decode.
        live.last_frame += STEP_HINT;
        live.displayed = Some(at);
        assert_eq!(live.step_hint(live.last_frame), Some((stamp.to_owned(), STEP_HINT)));
        assert!(live.step_hint(live.last_frame + STEP_HINT).is_none());
    }
    let at = live.prepare_seek(span, Seek::Position { at: 45., play: false });
    live.displayed = Some(at);
    assert!(live.paused && live.step_hint(live.last_frame).is_none());
}

#[test]
fn rapid_live_steps_use_the_pending_target_and_stop_at_buffer_edges() {
    let span = Span { from: 12., to: 18., first: 3, finished: false };
    let mut live = LivePlayer::new("studio", true);
    live.paused = true;
    live.displayed = Some(span.from);
    assert_eq!(live.prepare_seek(span, Seek::Frame(-1.)), span.from);
    // play_live updates pos immediately, before the next decoded frame arrives.
    live.player.pos = span.from;
    live.player.pos = live.prepare_seek(span, Seek::Frame(1.));
    let second = live.prepare_seek(span, Seek::Frame(1.));
    assert!((second - span.from - 2. / FPS).abs() < 1e-8);
    live.displayed = Some(span.last_frame());
    assert_eq!(live.prepare_seek(span, Seek::Frame(1.)), span.last_frame());
    assert!(live.paused && !live.follow);
}

#[test]
fn unfolding_reissues_an_interrupted_rewind_and_paused_frame_step() {
    for play in [true, false] {
        let mut live = LivePlayer::new("studio", true);
        // seek() has dispatched a new decoder. The old texture is still up,
        // but poll() has not received a frame at the new position yet.
        live.media = Some(((160, 90), false));
        live.follow = false;
        live.paused = !play;
        live.player.playing = play;
        live.player.pos = 17.25;
        live.displayed = None;
        live.toggle_fold();
        assert!(live.collapsed && !live.player.playing);
        assert_eq!(live.take_resume(), None);
        live.toggle_fold();
        assert_eq!(live.take_resume(), Some(Resume::Replay { at: 17.25, play }));
        assert_eq!(live.take_resume(), None, "one request per unfold");
        assert!(live.displayed.is_none(), "a pending seek cannot be saved yet");
    }
}

#[test]
fn unfolding_cannot_substitute_a_newer_frame_for_an_expired_seek() {
    let shared = Arc::new(Mutex::new(Store { cfg: Default::default(), clips: vec![] }));
    let eng = Engine::new(shared, crossbeam_channel::unbounded().0);
    let info = twitch::UserInfo { login: "studio".into(), ..Default::default() };
    let session = eng.replay.attach(&info, None, Arc::new(crate::export_queue::testkit::temporary()));
    let b = &session.0;
    b.update(&[
        crate::live::Segment { index: 0, start: 0., end: 4. },
        crate::live::Segment { index: 1, start: 4., end: 8. },
    ], 1000.);
    let mut live = LivePlayer::new("studio", true);
    live.attach(b.clone());
    live.media = Some(((160, 90), false));
    live.follow = false;
    live.paused = true;
    live.player.pos = 3.25;
    live.make_room_for_chat(true);
    b.retire(0);
    live.make_room_for_chat(false);
    let span = live.poll(&eng, &egui::Context::default()).unwrap();
    assert_eq!(span.from, 4.);
    assert!(live.error.is_some() && live.displayed.is_none());
    assert_eq!(live.take_resume(), None);
}

#[test]
fn paused_live_chat_receives_late_messages_without_showing_future_ones() {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let p = w::palette("dark");
    w::apply_style(&ctx, &p);
    let hub = crate::live::replay::Hub::default();
    let info = twitch::UserInfo { login: "studio".into(), ..Default::default() };
    let session = hub.attach(&info, None, Arc::new(crate::export_queue::testkit::temporary()));
    let b = &session.0;
    b.update(&[crate::live::Segment { index: 0, start: 0., end: 20. }], 1000.);
    let mut live = LivePlayer::new("studio", false);
    live.attach(b.clone());
    live.follow = false;
    live.paused = true;
    live.displayed = Some(15.);
    live.reader.open = true;
    let render = |live: &mut LivePlayer| {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(280., 320.))),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| live.live_chat(ui, &p, b.span())).textures_delta.clear();
    };
    render(&mut live);
    assert!(live.reader.test_rows().is_empty());
    for (ms, text) in [(1_014_500, "late"), (1_015_100, "future")] {
        b.push_chat(1021., &twitch::LiveChatEvent {
            name: "Guest".into(), text: text.into(), sent_ms: Some(ms), ..Default::default()
        });
    }
    let clip = b.select(15., 30, b.span().unwrap()).unwrap();
    assert_eq!(clip.window.chat_lines.len(), 1);
    assert_eq!(clip.window.chat_lines[0].text, "late");
    render(&mut live);
    assert_eq!(live.reader.test_rows(), clip.window.chat_lines.as_slice());
    assert_eq!(live.displayed, Some(15.));
    assert!(live.paused);
}

#[test]
fn go_live_retries_after_a_failed_probe_or_interrupted_recording() {
    let mut live = LivePlayer::new("studio", false);
    live.follow = false;
    live.paused = true;
    live.error = Some("probe failed".into());
    live.player.ended = true;
    live.go_live(Span {
        from: 12.,
        to: 24.,
        first: 3,
        finished: false,
    });
    assert!(live.follow && !live.paused);
    assert!(live.error.is_none() && !live.player.ended);
    assert!(live.probe.is_none() && live.media.is_none());
}

fn live_position(span: Span) -> f64 {
    (span.to - TAIL).max(span.from)
}

fn clip_label(duration: f64, limit: u32, player: bool, compact: bool) -> String {
    if duration < 0.1 {
        return crate::t("Клип").into();
    }
    if duration < 1. {
        return crate::t("Клип · <1 с").into();
    }
    let seconds = (duration + 0.0001).floor() as u32;
    if seconds < limit {
        if player && compact {
            crate::tf!("Клип · {seconds}/{limit} с")
        } else if player {
            crate::tf!("Клип · {seconds} из {limit} с")
        } else {
            crate::tf!("Сохранить {seconds} из {limit} с")
        }
    } else if !player {
        crate::tf!("Сохранить последние {seconds} с")
    } else if compact {
        crate::tf!("Клип · {seconds} с")
    } else {
        crate::tf!("Сохранить {seconds} с")
    }
}

fn behind(seconds: f64) -> String {
    let n = seconds.max(0.).round() as u32;
    format!("−{}:{:02}", n / 60, n % 60)
}

impl App {
    #[cfg(debug_assertions)]
    pub(crate) fn test_live_frame(&self) -> bool {
        self.live_player.as_ref().is_some_and(|v| v.displayed.is_some() && v.error.is_none())
    }

    #[cfg(debug_assertions)]
    pub(crate) fn test_frame_step(&self) -> String {
        self.live_player.as_ref().map(|viewer| {
            let at = viewer.displayed.unwrap_or(-1.);
            let stamp = viewer.step_hint(Instant::now()).map(|x| x.0).unwrap_or_default();
            format!("step at={at:.6} paused={} stamp={stamp}", viewer.paused)
        }).unwrap_or_default()
    }

    #[cfg(debug_assertions)]
    pub(crate) fn test_live_chat(&self) -> String {
        self.live_player
            .as_ref()
            .map(|v| format!("{} · {:?}", v.reader.test_summary(), v.displayed))
            .unwrap_or_default()
    }

    pub(super) fn open_live_player(&mut self, login: &str) {
        if crate::channel_filter::blocked(login) {
            self.say_err(crate::channel_filter::message());
            return;
        }
        if self.live_player.as_ref().is_some_and(|v| v.login == login) {
            if let Some(v) = &mut self.live_player {
                v.pinned = false;
                v.collapsed = false;
            }
            return;
        }
        let pinned = self.live_player.as_ref().is_some_and(|v| v.pinned);
        self.live_player = Some(LivePlayer::new(login, pinned));
        self.eng.view_channel(Some(login));
    }

    pub(super) fn close_live_player(&mut self) {
        if self.live_player.take().is_some() {
            self.eng.view_channel(None);
        }
    }

    pub(super) fn live_player_frame(&mut self, ui: &mut Ui, p: &Pal) {
        let Some(mut view) = self.live_player.take() else {
            return;
        };
        let configured = self.cfg(|c| c.streamers.iter().any(|s| s.login == view.login));
        if configured && crate::youtube_live::can_watch(&view.login) && view.show(self, ui.ctx(), p) {
            self.live_player = Some(view);
        } else {
            self.eng.view_channel(None);
        }
    }

    pub(super) fn quick_replay(&mut self, ui: &mut Ui, p: &Pal, login: &str) {
        let buffer = self.eng.replay.get(login);
        let point = buffer.as_ref().and_then(|b| b.span().map(|s| (b, s, s.to)));
        ui.horizontal(|ui| {
            let width = ui.available_width();
            self.save_controls(ui, p, width, point, false);
        });
    }

    fn save_controls(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        width: f32,
        point: Option<(&Arc<Buffer>, Span, f64)>,
        playback: bool,
    ) {
        ui.spacing_mut().item_spacing.x = 4.;
        let minute = self.cfg(|cfg| cfg.replay_minute);
        let limit = if minute { 60 } else { 30 };
        let duration = point.map_or(0., |(_, span, at)| span.available(at, limit));
        let saving = self.eng.replay.saving();
        let here = saving
            && point.is_some_and(|(b, _, _)| self.eng.replay.saving_from(&b.info.login, playback));
        let enabled = !saving && duration >= 0.1;
        let label = if here {
            crate::t("Сохраняю…").into()
        } else if playback && width < 130. && duration >= 1. {
            // Reserve enough track length for fine volume adjustments in the
            // docked monitor. The tooltip also gives the requested length.
            let seconds = (duration + 0.0001).floor() as u32;
            crate::tf!("Клип · {seconds} с")
        } else {
            clip_label(duration, limit, playback, width < 156.)
        };
        let response = ui
            .add_enabled_ui(enabled, |ui| {
                let (r, hit) =
                    ui.allocate_exact_size(vec2(width - w::CTL_H - 4., w::CTL_H), Sense::click());
                w::paint_button(
                    ui,
                    p,
                    r,
                    &hit,
                    &label,
                    if playback { Kind::Accent } else { Kind::Soft },
                    enabled,
                );
                hit
            })
            .inner;
        #[cfg(debug_assertions)]
        crate::selftest::usability::track(
            ui.ctx(),
            if playback {
                "ux-live-save"
            } else {
                "ux-live-quick"
            },
            response.rect,
        );
        let seconds = if duration < 1. {
            "<1".to_owned()
        } else {
            ((duration + 0.0001).floor() as u32).to_string()
        };
        let hint = if playback {
            crate::tf!("Сохранить {seconds} из {limit} с до выбранного кадра на компьютере")
        } else {
            crate::tf!("Сохранить последние {seconds} из {limit} с эфира на компьютере")
        };
        let waiting = if here {
            crate::t("Сохраняю клип на компьютере…")
        } else if saving {
            crate::t("Предыдущий клип ещё сохраняется.")
        } else {
            crate::t("Дождись видео или выбери более поздний кадр.")
        };
        if response
            .on_hover_text(hint)
            .on_disabled_hover_text(waiting)
            .clicked()
            && let Some((buffer, span, at)) = point
        {
            match buffer.select(at, limit, span) {
                Some(selection) => {
                    if let Err(err) = self.eng.save_replay(selection, playback) {
                        self.say_err(err);
                    }
                }
                None => self.say_hint(crate::t(
                    "Эта часть эфира уже вышла из буфера. Выбери другой момент.",
                )),
            }
        }
        let (r, menu) = ui.allocate_exact_size(Vec2::splat(w::CTL_H), Sense::click());
        let title = crate::t("Длина клипа");
        w::paint_named_button_frame(ui, p, r, &menu, title, Kind::Soft, true);
        w::icon(
            ui,
            w::painted_rect(ui, p, &menu, r).center(),
            w::icon_for("Развернуть").unwrap_or_default(),
            16.,
            p.text,
        );
        #[cfg(debug_assertions)]
        if playback {
            crate::selftest::usability::track(ui.ctx(), "ux-live-length", r);
        }
        let menu = menu.on_hover_text(crate::tf!("Длина клипа · {limit} с"));
        egui::Popup::menu(&menu)
            .align(egui::RectAlign::BOTTOM_END)
            .show(|ui| {
                ui.set_min_width(124.);
                ui.spacing_mut().button_padding = vec2(10., 6.);
                w::title(ui, p, title, w::T_TEXT);
                for seconds in [30u32, 60] {
                    let text = crate::tf!("{seconds} с");
                    let option = ui.add_sized(
                        vec2(ui.available_width(), w::CTL_H),
                        egui::Button::selectable(seconds == limit, text),
                    );
                    if seconds == limit {
                        w::icon(
                            ui,
                            option.rect.right_center() - vec2(15., 0.),
                            w::icon_for("Готово").unwrap_or_default(),
                            16.,
                            p.text,
                        );
                    }
                    #[cfg(debug_assertions)]
                    if seconds == 60 {
                        crate::selftest::usability::track(ui.ctx(), "ux-live-minute", option.rect);
                    }
                    if option.clicked() {
                        self.set_cfg(|cfg| cfg.replay_minute = seconds == 60);
                        ui.close();
                    }
                }
            });
    }
}

impl LivePlayer {
    fn new(login: &str, pinned: bool) -> Self {
        Self {
            login: login.to_owned(),
            pinned,
            collapsed: false,
            chat_fold: None,
            reader: Default::default(),
            resume: false,
            buffer: None,
            next: None,
            first: 0,
            player: Default::default(),
            texture: None,
            media: None,
            probe: None,
            sound: Default::default(),
            displayed: None,
            stepped: false,
            scrubbing: None,
            follow: true,
            paused: false,
            opened: Instant::now(),
            last_frame: Instant::now(),
            last_preview: None,
            error: None,
        }
    }

    fn fold(&mut self) {
        self.collapsed = true;
        self.reader.reset();
        // A still-frame seek isn't playing, but stopping its decoder before
        // the first frame arrives also leaves a request to repeat on unfold.
        let awaiting_replay = !self.follow
            && self.media.is_some()
            && self.scrubbing.is_none()
            && self.displayed.is_none()
            && self.error.is_none();
        self.resume |= self.player.playing || awaiting_replay;
        if self.resume && self.follow && self.scrubbing.is_none() {
            // Resume at the live edge even if this frame expires while folded.
            self.displayed = None;
            self.texture = None;
        }
        self.player.stop();
    }

    fn toggle_fold(&mut self) {
        if self.chat_fold.is_some() {
            self.chat_fold = Some(false);
        }
        if self.collapsed {
            self.collapsed = false;
        } else {
            self.fold();
        }
    }

    fn make_room_for_chat(&mut self, editing: bool) {
        if self.pinned && editing {
            if self.chat_fold.is_none() {
                self.chat_fold = Some(!self.collapsed);
                if !self.collapsed {
                    self.fold();
                }
            }
        } else if self.chat_fold.take() == Some(true) {
            self.collapsed = false;
        }
    }

    fn probe(&mut self, ctx: &egui::Context, path: std::path::PathBuf) {
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let (tx, result) = crossbeam_channel::bounded(1);
        let ctx = ctx.clone();
        self.probe = Some(Probe { cancel, result });
        let _ = std::thread::Builder::new()
            .name("live-metadata".into())
            .spawn(move || {
                let (_, size, voices) =
                    crate::ff::editor_info_tracked(&path.to_string_lossy(), &stop);
                if !stop.load(Ordering::Acquire) {
                    let _ = tx.send((size, !voices.is_empty()));
                    ctx.request_repaint();
                }
            });
    }

    fn seek(&mut self, span: Span, at: f64, play: bool) {
        self.seek_to(span, Seek::Position { at, play });
    }

    fn prepare_seek(&mut self, span: Span, request: Seek) -> f64 {
        let (at, play) = match request {
            Seek::Position { at, play } => (at, play),
            Seek::Frame(delta) => {
                self.follow = false;
                (self.displayed.unwrap_or(self.player.pos) + delta / FPS, false)
            }
        };
        self.stepped = matches!(request, Seek::Frame(_));
        self.reader.reset();
        self.scrubbing = None;
        self.paused = !play;
        self.error = None;
        self.displayed = None;
        self.last_frame = Instant::now();
        at.clamp(span.from, span.last_frame())
    }

    fn seek_to(&mut self, span: Span, request: Seek) {
        let (Some(buffer), Some((size, has_audio))) = (self.buffer.clone(), self.media) else {
            return;
        };
        let at = self.prepare_seek(span, request);
        if let Some(feed) = buffer.feed(at) {
            self.player
                .play_live(feed, size, self.paused, has_audio && self.sound.enabled());
        } else {
            self.player.stop();
            self.error =
                Some(crate::t("Эта часть эфира уже вышла из буфера. Выбери другой момент.").into());
        }
    }

    fn go_live(&mut self, span: Span) {
        self.follow = true;
        if let Some(fresh) = self.next.take() {
            self.attach(fresh);
            return;
        }
        self.opened = Instant::now();
        if self.error.take().is_some() {
            // A failed probe leaves no media to seek. Allow poll to probe again.
            self.paused = false;
            self.player.ended = false;
            self.player.play_error = None;
        }
        self.seek(span, live_position(span), true);
    }

    fn attach(&mut self, buffer: Arc<Buffer>) {
        self.reader.reset();
        self.player.stop();
        self.player.ended = false;
        self.player.play_error = None;
        self.texture = None;
        self.buffer = Some(buffer);
        self.next = None;
        self.media = None;
        self.probe = None;
        self.error = None;
        self.displayed = None;
        self.stepped = false;
        self.scrubbing = None;
        self.last_preview = None;
        self.opened = Instant::now();
        self.paused = false;
        self.follow = true;
    }

    fn toggle(&mut self, span: Span) {
        if self.player.playing {
            self.paused = true;
            self.follow = false;
            if self.displayed.is_some() {
                self.player.stop();
            } else {
                self.seek(span, self.player.pos, false);
            }
        } else {
            let at = self
                .displayed
                .filter(|x| *x >= span.from && (!span.finished || *x < span.last_frame() - 0.01));
            if let Some(at) = at {
                self.seek(span, at, true);
            } else if span.finished {
                self.follow = false;
                self.seek(span, span.from, true);
            } else {
                self.go_live(span);
            }
        }
    }

    fn poll(&mut self, eng: &Engine, ctx: &egui::Context) -> Option<Span> {
        if let Some(fresh) = eng.replay.get(&self.login)
            && self
                .buffer
                .as_ref()
                .is_none_or(|old| !Arc::ptr_eq(old, &fresh))
            && fresh.span().is_some()
        {
            // Keep the selected frame and old session available across a reconnect.
            if self.buffer.is_none() || (self.follow && self.scrubbing.is_none()) {
                self.attach(fresh);
            } else {
                self.next = Some(fresh);
            }
        }
        let buffer = self.buffer.as_ref()?;
        let span = buffer.span()?;
        if self.first != span.first {
            self.first = span.first;
            self.player.stop();
            self.media = None;
            self.texture = None;
            self.displayed = None;
            self.scrubbing = None;
            self.probe = None;
            self.error = if !self.follow {
                self.paused = true;
                Some(crate::t("В записи был перерыв. Выбери момент заново.").into())
            } else {
                None
            };
        }
        if self.probe.is_none()
            && self.media.is_none()
            && self.error.is_none()
            && let Some(path) = buffer.probe_path()
        {
            self.probe(ctx, path);
        }
        if let Some(probe) = &self.probe {
            match probe.result.try_recv() {
                Ok((size, audio)) if size.0 > 0 && size.1 > 0 => {
                    self.probe = None;
                    self.media = Some((size, audio));
                    if self.follow {
                        self.go_live(span);
                    }
                }
                Ok(_) | Err(crossbeam_channel::TryRecvError::Disconnected) => {
                    self.probe = None;
                    self.error = Some(crate::t("Не удалось прочитать видео эфира.").into());
                }
                _ => {}
            }
        }
        if let Some(frame) = self.player.poll() {
            self.last_frame = Instant::now();
            self.displayed = Some(frame.pos);
            let image = egui::ColorImage::from_rgb([frame.w, frame.h], &frame.rgb);
            if let Some(tex) = &mut self.texture {
                tex.set(image, egui::TextureOptions::LINEAR);
            } else {
                self.texture =
                    Some(ctx.load_texture("live_preview", image, egui::TextureOptions::LINEAR));
            }
        }
        if let Some(reason) = self.player.play_error.take() {
            self.error = Some(reason);
        }
        if self.player.ended && self.error.is_none() && self.scrubbing.is_none() {
            self.paused = true;
            if !span.finished || self.displayed.is_none() {
                self.error = Some(crate::t("Воспроизведение прервалось.").into());
            }
        }
        // Do not silently clamp a still-pending seek to the oldest remaining frame.
        let cursor = self.displayed.or_else(|| {
            (self.resume && !self.follow && self.error.is_none()).then_some(self.player.pos)
        });
        if cursor.is_some_and(|at| at < span.from) && self.scrubbing.is_none() {
            self.player.stop();
            self.paused = true;
            self.follow = false;
            self.displayed = None;
            self.texture = None;
            self.error =
                Some(crate::t("Эта часть эфира уже вышла из буфера. Выбери другой момент.").into());
        }
        if self.player.playing || self.player.pending_frame() || self.scrubbing.is_some() {
            ctx.request_repaint_after(if self.last_frame.elapsed().as_secs() < 2 {
                TICK
            } else {
                Duration::from_millis(150)
            });
        }
        Some(span)
    }

    fn header(&mut self, ui: &mut Ui, p: &Pal, name: &str, can_read: bool) -> bool {
        let mut close = false;
        ui.horizontal(|ui| {
            let label = if self.pinned {
                "Открепить"
            } else {
                "Закрепить"
            };
            let fold_space = if self.pinned {
                w::CTL_H + 4. + ui.spacing().item_spacing.x
            } else {
                0.
            };
            let pin_space = if self.collapsed {
                0.
            } else {
                w::button_width(ui, label) + ui.spacing().item_spacing.x
            };
            let chat_space = if can_read {
                w::button_width(ui, "Чат") + ui.spacing().item_spacing.x
            } else {
                0.
            };
            let room = (ui.available_width()
                - chat_space
                - pin_space
                - fold_space
                - w::CTL_H
                - ui.spacing().item_spacing.x)
                .max(28.);
            let (r, drag) = ui.allocate_exact_size(vec2(room, w::CTL_H), Sense::hover());
            drag.on_hover_cursor(if ui.input(|i| i.pointer.primary_down()) {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
            let paint = ui.painter_at(r);
            let font = w::fb(w::T_HEAD);
            let text = fit_text(&paint, name, font.clone(), room - 29., false);
            w::paint_platform_hover(
                ui,
                Rect::from_center_size(r.left_center() + vec2(10., 0.), Vec2::splat(18.)),
                crate::kick::site(&self.login),
                ui.scope_id().with("site"),
                false,
            );
            paint.text(
                r.left_center() + vec2(25., 0.),
                Align2::LEFT_CENTER,
                text,
                font,
                p.text,
            );
            let hint = if self.pinned {
                crate::t("Развернуть плеер. При смене раздела он закроется.")
            } else {
                crate::t("Оставить мини-плеер поверх редактора и других разделов")
            };
            if self.pinned {
                let action = if self.collapsed {
                    "Развернуть"
                } else {
                    "Свернуть"
                };
                let fold = w::button_dim(ui, p, action, Kind::Soft, true, true);
                #[cfg(debug_assertions)]
                crate::selftest::usability::track(ui.ctx(), "ux-live-fold", fold.rect);
                if fold.clicked() {
                    self.toggle_fold();
                }
            }
            if can_read {
                self.reader.button(ui, p);
            }
            if !self.collapsed {
                let pin = w::button(ui, p, label, Kind::Soft);
                #[cfg(debug_assertions)]
                crate::selftest::usability::track(ui.ctx(), "ux-live-pin", pin.rect);
                if pin.on_hover_text(hint).clicked() {
                    self.pinned = !self.pinned;
                    self.reader.reset();
                }
            }
            let x = w::clear_button(ui, p, crate::t("Закрыть эфир"));
            #[cfg(debug_assertions)]
            crate::selftest::usability::track(ui.ctx(), "ux-live-close", x.rect);
            close = x.clicked();
        });
        close
    }

    fn step_hint(&self, now: Instant) -> Option<(String, Duration)> {
        if !self.stepped || !self.paused || self.scrubbing.is_some() {
            return None;
        }
        // Count from the decoded frame, not the click. The live edge keeps moving.
        let at = self.displayed?;
        let left = STEP_HINT.saturating_sub(now.saturating_duration_since(self.last_frame));
        if left.is_zero() {
            return None;
        }
        let ms = (at * 1000.).round() as u64;
        Some((format!("{}.{:03}", fmt_len((ms / 1000) as f64), ms % 1000), left))
    }

    fn video(&mut self, ui: &mut Ui, span: Option<Span>, height: f32, offline: bool) {
        let (r, hit) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
        ui.painter()
            .rect_filled(r, 9, Color32::from_rgb(10, 10, 13));
        if let Some(texture) = &self.texture {
            let size = texture.size_vec2();
            let scale = (r.width() / size.x).min(r.height() / size.y);
            let target = Rect::from_center_size(r.center(), size * scale);
            ui.painter().add(egui::Shape::from(
                egui::epaint::RectShape::filled(target, 8, Color32::WHITE)
                    .with_texture(texture.id(), Rect::from_min_max(pos2(0., 0.), pos2(1., 1.))),
            ));
        }
        let wait = if let Some(error) = self.error.as_deref() {
            Some(error)
        } else if self.texture.is_none() && offline && span.is_none() {
            Some(crate::t("Эфир завершён"))
        } else if self.texture.is_none() && self.opened.elapsed().as_secs() >= 15 {
            Some(crate::t("Жду данные эфира. Проверь подключение и FFmpeg."))
        } else if self.texture.is_none() {
            Some(crate::t("Подключаюсь к эфиру…"))
        } else if !self.paused
            && self.scrubbing.is_none()
            && self.last_frame.elapsed().as_secs() >= 2
        {
            Some(crate::t("Жду продолжения эфира…"))
        } else {
            None
        };
        if let Some(wait) = wait {
            if self.texture.is_some() {
                ui.painter()
                    .rect_filled(r, 9, Color32::from_black_alpha(172));
            }
            let text = if self.error.is_some() {
                format!("{wait}\n{}", crate::t("Нажми на видео, чтобы повторить."))
            } else {
                wait.to_owned()
            };
            let layout =
                ui.painter()
                    .layout(text, w::f(w::T_TEXT), Color32::WHITE, r.width() - 32.);
            ui.painter()
                .galley(r.center() - layout.size() * 0.5, layout, Color32::WHITE);
        } else if self.paused && !span.is_some_and(|s| s.finished && self.player.ended) {
            let center = r.left_top() + vec2(20., 20.);
            if let Some((stamp, left)) = self.step_hint(Instant::now()) {
                let text = ui.painter().layout_no_wrap(stamp, w::fb(w::T_HINT), Color32::WHITE);
                let badge = Rect::from_min_size(center - vec2(13., 13.), vec2(36. + text.size().x, 26.));
                let paint = ui.painter_at(r);
                paint.rect_filled(badge, 13, Color32::from_black_alpha(185));
                paint.galley(center + vec2(13., -text.size().y * 0.5), text, Color32::WHITE);
                ui.ctx().request_repaint_after(left);
            } else {
                ui.painter().circle_filled(center, 13., Color32::from_black_alpha(150));
            }
            w::icon(
                ui,
                center,
                w::icon_for("Пауза").unwrap_or_default(),
                15.,
                Color32::WHITE,
            );
        }
        if self.player.live_audio_error {
            ui.painter().text(
                r.left_bottom() + vec2(12., -8.),
                Align2::LEFT_BOTTOM,
                crate::t("Звук недоступен"),
                w::f(w::T_HINT),
                Color32::WHITE,
            );
        }
        if let Some(span) = span {
            let hint = if self.error.is_some() {
                crate::t("Повторить")
            } else if self.paused {
                crate::t("Смотреть")
            } else {
                crate::t("Пауза")
            };
            if hit
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text(hint)
                .clicked()
            {
                if self.error.is_some() {
                    self.go_live(span);
                } else {
                    self.toggle(span);
                }
            }
        }
    }

    fn timeline(&mut self, ui: &mut Ui, p: &Pal, span: Span, seconds: u32) {
        let range = self.scrubbing.map_or(span, |s| s.span);
        let mut cursor = self
            .scrubbing
            .map_or_else(|| self.displayed.unwrap_or(self.player.pos), |s| s.target)
            .clamp(range.from, range.last_frame());
        let delta = behind(range.to - cursor);
        let attached = self.follow
            && self.scrubbing.is_none()
            && !self.paused
            && !range.finished
            && self.player.playing
            && self.displayed.is_some()
            && self.error.is_none()
            && self.last_frame.elapsed().as_secs() < 2
            && range.to - cursor < 12.;
        let recording = range.finished && self.next.is_none();
        let label = if recording {
            crate::t("Запись")
        } else {
            crate::t("В эфире")
        };
        let ready = self.media.is_some();
        let right = w::button_width(ui, "К эфиру").max(84.);
        ui.horizontal(|ui| {
            let (r, time) = ui.allocate_exact_size(vec2(51., w::CTL_H), Sense::hover());
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                &delta,
                w::f(w::T_TEXT),
                p.muted,
            );
            time.on_hover_text(crate::tf!("До конца доступной записи · {delta}"));
            ui.spacing_mut().slider_width =
                (ui.available_width() - right - ui.spacing().item_spacing.x).max(30.);
            ui.visuals_mut().widgets.inactive.bg_fill = w::audio_slider_rail(p);
            let seek = ui
                .add_enabled_ui(ready, |ui| {
                    w::range_slider(
                        ui,
                        egui::Slider::new(&mut cursor, range.from..=range.last_frame())
                            .show_value(false)
                            .smart_aim(false)
                            .trailing_fill(false),
                        if ready && self.error.is_none() {
                            seconds as f32 / range.length() as f32
                        } else {
                            0.
                        },
                    )
                })
                .inner;
            #[cfg(debug_assertions)]
            crate::selftest::usability::track(ui.ctx(), "ux-live-scrub", seek.rect);
            let len = range.length().floor() as u32;
            let seek = seek.on_hover_text(crate::tf!("Можно перемотать до {len} с назад"));
            if seek.drag_started() || seek.changed() {
                if self.scrubbing.is_none() {
                    let play = !self.paused;
                    self.player.stop();
                    self.last_preview = None;
                    self.scrubbing = Some(Scrub {
                        span: range,
                        target: cursor,
                        play,
                    });
                }
                if let Some(s) = &mut self.scrubbing {
                    s.target = cursor;
                }
            }
            if let Some(s) = self.scrubbing {
                if !seek.dragged() {
                    self.follow = false;
                    self.last_preview = None;
                    self.seek(span, s.target, s.play);
                } else if !self.player.pending_frame()
                    && self.last_preview.is_none_or(|(time, t)| {
                        time.elapsed() >= Duration::from_millis(150)
                            && (t - s.target).abs() > 1. / FPS
                    })
                {
                    self.seek(span, s.target, false);
                    self.scrubbing = Some(s);
                    self.last_preview = Some((Instant::now(), s.target));
                }
            }
            if attached || recording {
                let (r, tag) = ui.allocate_exact_size(vec2(right, w::CTL_H), Sense::hover());
                let color = if recording { p.muted } else { p.text };
                let label_bounds = ui.painter().text(
                    r.right_center() - vec2(3., 0.),
                    Align2::RIGHT_CENTER,
                    label,
                    w::fb(w::T_TEXT),
                    color,
                );
                if attached {
                    ui.painter().circle_filled(
                        label_bounds.left_center() - vec2(11., 0.),
                        4.,
                        p.live,
                    );
                }
                tag.on_hover_text(if recording {
                    crate::t("Этот отрезок записи завершён. Можно перемотать и сохранить клип.")
                } else {
                    crate::t(
                        "Эфир идёт с небольшой задержкой. Шкала показывает уже записанное видео.",
                    )
                });
            } else {
                let edge = w::button_exact(ui, p, "К эфиру", Kind::Soft, right);
                #[cfg(debug_assertions)]
                crate::selftest::usability::track(ui.ctx(), "ux-live-edge", edge.rect);
                if edge.clicked() {
                    self.go_live(span);
                }
            }
        });
    }

    fn transport(&mut self, app: &mut App, ui: &mut Ui, p: &Pal, span: Span) {
        let ready = self.media.is_some();
        let tight = ui.available_width() < 294.;
        // At 294 pt leave 50 pt for the slider and a 42 pt rewind button.
        let compact = !tight && ui.available_width() < 324.;
        let steps = ui.available_width() >= 484.;
        let save_width = if tight {
            ui.available_width()
        } else if steps {
            178.
        } else if compact {
            114.
        } else {
            136.
        };
        ui.horizontal(|ui| {
            if compact {
                ui.spacing_mut().item_spacing.x = 4.;
            }
            let label = if self.paused {
                "Смотреть"
            } else {
                "Пауза"
            };
            let play = w::button_dim(ui, p, label, Kind::Soft, ready, true);
            #[cfg(debug_assertions)]
            crate::selftest::usability::track(ui.ctx(), "ux-live-pause", play.rect);
            if play.clicked() {
                self.toggle(span);
            }
            {
                let back = ui
                    .add_enabled_ui(ready, |ui| {
                        w::button_exact(ui, p, "−10 с", Kind::Soft, if compact { 42. } else { 52. })
                    })
                    .inner;
                #[cfg(debug_assertions)]
                crate::selftest::usability::track(ui.ctx(), "ux-live-back", back.rect);
                if back.on_hover_text(crate::t("Назад на 10 секунд")).clicked() {
                    let at = self.displayed.unwrap_or(self.player.pos);
                    self.follow = false;
                    self.seek(span, at - 10., !self.paused);
                }
            }
            if steps {
                for (arrow, delta, hint) in [
                    ("‹", -1., crate::t("На кадр назад")),
                    ("›", 1., crate::t("На кадр вперёд")),
                ] {
                    let at = self.displayed.unwrap_or(self.player.pos);
                    let enabled = ready
                        && if delta > 0. {
                            at < span.last_frame() - 0.001
                        } else {
                            at > span.from + 0.001
                        };
                    let step = ui
                        .add_enabled_ui(enabled, |ui| {
                            w::button_exact(ui, p, arrow, Kind::Soft, w::CTL_H)
                        })
                        .inner;
                    #[cfg(debug_assertions)]
                    crate::selftest::usability::track(
                        ui.ctx(), if delta > 0. { "ux-live-step" } else { "ux-live-previous" }, step.rect,
                    );
                    if step.on_hover_text(hint).clicked() {
                        self.seek_to(span, Seek::Frame(delta));
                    }
                }
            }
            let remaining = if tight {
                0.
            } else {
                save_width + ui.spacing().item_spacing.x
            };
            let volume_width =
                (ui.available_width() - remaining - w::CTL_H - 4. - ui.spacing().item_spacing.x)
                    .clamp(28., 110.);
            let audio = self.media.is_some_and(|(_, audio)| audio);
            let before = self.sound.enabled();
            self.sound
                .controls(ui, p, audio, volume_width, &mut self.player);
            if before != self.sound.enabled() && self.player.playing {
                let at = self.displayed.unwrap_or(self.player.pos);
                self.seek(span, at, true);
            }
            if !tight {
                ui.add_space((ui.available_width() - save_width).max(0.));
                self.save(app, ui, p, span, save_width);
            }
        });
        if tight {
            ui.horizontal(|ui| self.save(app, ui, p, span, save_width));
        }
    }

    fn save(&self, app: &mut App, ui: &mut Ui, p: &Pal, span: Span, width: f32) {
        let point = self
            .buffer
            .as_ref()
            .zip(self.displayed)
            .filter(|_| self.scrubbing.is_none() && self.error.is_none())
            .map(|(buffer, at)| (buffer, span, (at + 1. / FPS).min(span.to)));
        app.save_controls(ui, p, width, point, true);
    }

    fn take_resume(&mut self) -> Option<Resume> {
        if self.collapsed
            || !std::mem::take(&mut self.resume)
            || self.player.playing
            || self.error.is_some()
        {
            return None;
        }
        if self.follow {
            Some(Resume::Live)
        } else {
            Some(Resume::Replay {
                at: self.displayed.unwrap_or(self.player.pos),
                play: !self.paused,
            })
        }
    }

    fn show(&mut self, app: &mut App, ctx: &egui::Context, p: &Pal) -> bool {
        self.make_room_for_chat(app.tab == 1 && app.editor.editing_chat());
        let span = if self.collapsed {
            None
        } else {
            self.poll(&app.eng, ctx)
        };
        if let Some(s) = span && let Some(action) = self.take_resume() {
            match action {
                Resume::Live => self.go_live(s),
                Resume::Replay { at, play } => self.seek(s, at, play),
            }
        }
        let (offline, youtube_chat) = app
            .eng
            .status
            .lock()
            .unwrap()
            .get(&self.login)
            .map_or((false, None), |s| {
                let status = s.chat.filter(|_| s.live && s.rec && crate::youtube_live::is(&self.login));
                (!s.live, status)
            });
        let name = app
            .cfg(|c| {
                c.streamers
                    .iter()
                    .find(|s| s.login == self.login)
                    .map(|s| s.name.clone())
            })
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| crate::kick::slug(&self.login).to_owned());
        let screen = ctx.content_rect();
        let above_editor = self.pinned && app.tab == 1;
        let footer_busy = app.busy || (app.progress > 0.001 && app.progress < 0.999);
        let bounds = if self.collapsed {
            // Keep the progress meter and Stop usable even with a folded player.
            screen.shrink2(vec2(16., if footer_busy { 54. } else { 4. }))
        } else {
            screen.shrink2(vec2(10., if screen.height() > 440. { 51. } else { 7. }))
        };
        let base_width = (if self.collapsed {
            226.
        } else if above_editor {
            294.
        } else if self.pinned {
            (screen.width() * 0.29).clamp(340., 404.).round()
        } else {
            650.
        })
        .min(bounds.width() - 24.)
        .max(230.);
        // Keep the entire picture visible. The optional reading pane lives next to the
        // video and uses the existing chat buffer without starting another connection.
        let limit = bounds.width() - 24.;
        let can_read = !self.pinned && !self.collapsed && limit >= 560.;
        let chat = can_read && self.reader.open;
        let side = (limit * 0.30).clamp(222., 304.).round();
        let width = if chat {
            base_width.min(limit - side - 10.)
        } else {
            base_width
        };
        let total_width = if chat { width + 10. + side } else { width };
        let reserve = if width < 294. { 174. } else { 136. };
        // In the small editor leave the framing controls visible above the monitor.
        let video_space = if above_editor {
            bounds.bottom() - (screen.top() + 370.) - 8. - reserve
        } else {
            bounds.height() - reserve
        };
        let height = (width * 9. / 16.).min(video_space).max(74.).round();
        let size = if self.collapsed {
            vec2(width + 12., w::CTL_H + 12.)
        } else {
            vec2(total_width + 22., height + reserve)
        };
        let origin = if self.collapsed {
            bounds.max - size
        } else if above_editor {
            bounds.max - size - vec2(8., 8.)
        } else if self.pinned {
            pos2(
                bounds.right() - size.x - 8.,
                (bounds.top() + 116.)
                    .min(bounds.bottom() - size.y - 8.)
                    .max(bounds.top()),
            )
        } else {
            bounds.center() - size * 0.5
        };
        let mut close = false;
        let id = Id::unique((
            "live-player",
            chat,
            self.pinned,
            self.collapsed,
            above_editor,
            self.collapsed && footer_busy,
        ));
        let area = egui::Area::new(id)
            .order(egui::Order::Middle)
            .movable(true)
            .default_size(size)
            .constrain_to(bounds)
            .default_pos(origin);
        let frame = egui::Frame::new()
            .fill(p.card)
            .corner_radius(14)
            .inner_margin(if self.collapsed { 5 } else { 10 })
            .stroke(Stroke::new(1., p.border))
            .shadow(egui::epaint::Shadow {
                offset: [0, 5],
                blur: 24,
                spread: 1,
                color: Color32::from_black_alpha(72),
            });
        area.show(ctx, |ui| {
            frame.show(ui, |ui| {
                ui.set_width(total_width);
                ui.spacing_mut().item_spacing = vec2(6., 6.);
                let folded = self.collapsed;
                close = self.header(ui, p, &name, can_read);
                if folded || self.collapsed {
                    return;
                }
                if chat {
                    let h = height + 2. * (w::CTL_H + ui.spacing().item_spacing.y);
                    let (mut video, mut messages) = crate::chat_lines::view::columns(ui, h, side);
                    self.body(app, &mut video, p, span, height, offline);
                    if let Some(status) = youtube_chat {
                        w::label(&mut messages, p, status, w::T_HINT, true);
                    }
                    self.live_chat(&mut messages, p, span);
                } else {
                    self.body(app, ui, p, span, height, offline);
                }
            });
        });
        !close
    }

    fn live_chat(&mut self, ui: &mut Ui, p: &Pal, span: Option<Span>) {
        let clock = span
            .and(self.displayed)
            .filter(|_| self.scrubbing.is_none());
        let from = span.map_or(0., |s| s.from);
        let edge = span.map_or(0., |s| s.to);
        let buffer = self.buffer.as_deref();
        if self.paused && clock.is_some() && let Some(buffer) = buffer {
            self.reader.paused_live_source(buffer.chat_revision(), from);
        }
        let go = self.reader.show(
            ui,
            p,
            clock,
            from,
            |through| {
                buffer.map_or_else(Vec::new, |buffer| {
                    buffer.recent_chat(from, through, crate::chat_lines::view::Reader::LIMIT)
                })
            },
            |at| behind(edge - at),
        );
        if let (Some(at), Some(span)) = (go, span) {
            self.follow = false;
            self.seek(span, at, !self.paused);
        }
    }

    fn body(
        &mut self,
        app: &mut App,
        ui: &mut Ui,
        p: &Pal,
        span: Option<Span>,
        height: f32,
        offline: bool,
    ) {
        let width = ui.available_width();
        self.video(ui, span, height, offline);
        if let Some(span) = span {
            self.timeline(
                ui,
                p,
                span,
                if app.cfg(|c| c.replay_minute) { 60 } else { 30 },
            );
            self.transport(app, ui, p, span);
        } else {
            let (r, _) = ui.allocate_exact_size(vec2(width, 70.), Sense::hover());
            let label = if offline {
                crate::t("Когда канал снова выйдет в эфир, просмотр начнётся автоматически.")
            } else {
                crate::t("Перемотка станет доступна, когда запишутся первые секунды.")
            };
            let layout =
                ui.painter()
                    .layout(label.to_owned(), w::f(w::T_TEXT), p.muted, width - 24.);
            ui.painter()
                .galley(r.center() - layout.size() * 0.5, layout, p.muted);
        }
    }
}
