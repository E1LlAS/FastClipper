//! Share closed recorder segments between the single in-app player and manual
//! saves. The UI only takes short snapshots. No network URL reaches the player.
use super::{Segment, SessionDir, Window, segment};
use crate::{chat_lines::ChatLine, ff, twitch::{LiveChatEvent, UserInfo}};
use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::Duration;

#[derive(Default, Clone)]
pub(crate) struct Hub {
    channels: Arc<Mutex<HashMap<String, Weak<Buffer>>>>,
    viewing: Arc<Mutex<Option<String>>>,
    saving: Arc<Mutex<Option<(String, bool)>>>,
}

pub(crate) struct Saving(Hub);

impl Drop for Saving {
    fn drop(&mut self) {
        *self.0.saving.lock().unwrap() = None;
    }
}

impl Hub {
    pub fn saving(&self) -> bool {
        self.saving.lock().unwrap().is_some()
    }

    pub fn saving_from(&self, login: &str, player: bool) -> bool {
        self.saving
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|(l, p)| l == login && *p == player)
    }

    pub fn begin_save(&self, login: &str, player: bool) -> Option<Saving> {
        let mut current = self.saving.lock().unwrap();
        if current.is_some() {
            return None;
        }
        *current = Some((login.to_owned(), player));
        Some(Saving(self.clone()))
    }

    pub fn select(&self, login: Option<&str>) -> bool {
        let mut current = self.viewing.lock().unwrap();
        if current.as_deref() == login {
            return false;
        }
        *current = login.map(str::to_owned);
        true
    }

    pub fn selected(&self) -> Option<String> {
        self.viewing.lock().unwrap().clone()
    }

    pub fn get(&self, login: &str) -> Option<Arc<Buffer>> {
        self.channels.lock().unwrap().get(login)?.upgrade()
    }

    pub fn attach(&self, info: &UserInfo, start: Option<u64>, dir: Arc<SessionDir>) -> Session {
        let buffer = Arc::new(Buffer {
            info: info.clone(),
            start,
            dir,
            state: Default::default(),
            chat: Default::default(),
            changed: Condvar::new(),
        });
        let mut channels = self.channels.lock().unwrap();
        channels.retain(|_, b| b.strong_count() != 0);
        channels.insert(info.login.clone(), Arc::downgrade(&buffer));
        Session(buffer)
    }
}

/// A recording session is never reused, even if the same channel reconnects.
pub(crate) struct Session(pub Arc<Buffer>);

impl Session {
    pub fn finish(&self) {
        self.0.state.lock().unwrap().finished = true;
        self.0.changed.notify_all();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.finish();
    }
}

struct Part {
    seg: Segment,
    path: PathBuf,
}

impl Drop for Part {
    fn drop(&mut self) {
        // Only files created under this capture's private session directory.
        let _ = std::fs::remove_file(&self.path);
    }
}

#[derive(Default)]
struct Index {
    parts: VecDeque<Arc<Part>>,
    origin: f64,
    finished: bool,
    // At a missing segment, only the new contiguous tail is playable.
    first: usize,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Span {
    pub from: f64,
    pub to: f64,
    pub finished: bool,
    pub first: usize,
}

impl Span {
    pub fn length(self) -> f64 {
        self.to - self.from
    }
    pub fn last_frame(self) -> f64 {
        (self.to - 1. / crate::player::FPS).max(self.from)
    }
    pub fn available(self, at: f64, seconds: u32) -> f64 {
        if at.is_finite() && at >= self.from && at <= self.to + 0.001 {
            (at.min(self.to) - self.from).min(f64::from(seconds))
        } else {
            0.
        }
    }
}

impl Index {
    fn span(&self) -> Option<Span> {
        let first = self.parts.iter().find(|p| p.seg.index >= self.first)?;
        Some(Span {
            from: first.seg.start,
            to: self.parts.back()?.seg.end,
            first: self.first,
            finished: self.finished,
        })
    }
}

// Cover the four-minute replay plus a stalled segment. A busy room must
// also be bounded by count, irrespective of how quickly messages arrive.
const CHAT_SECONDS: f64 = 300.;
const CHAT_CAPACITY: usize = 16_384;
const CLIP_LINES: usize = 400;

#[derive(Default)]
struct ChatBuffer {
    lines: VecDeque<(f64, ChatLine)>,
    revision: u64,
}

impl ChatBuffer {
    fn trim(&mut self, now: f64) {
        while self.lines.front().is_some_and(|(t, _)| now - t > CHAT_SECONDS) {
            self.lines.pop_front();
        }
    }

    fn push(&mut self, received: f64, event: &LiveChatEvent) {
        if !received.is_finite() || event.name.trim().is_empty()
            || event.name.len() > 256 || event.text.len() > 16_384
        {
            return;
        }
        let Some(line) = ChatLine::new(0., &event.name, &event.text, event.color) else {
            return;
        };
        // A poll can deliver several seconds of messages at once. Ignore a
        // missing timestamp or an implausible difference with the local clock.
        let at = event.sent_ms.filter(|&ms| ms > 0).map(|ms| ms as f64 / 1000.)
            .filter(|t| (received - t).abs() <= 60.).unwrap_or(received);
        self.trim(received);
        if self.lines.len() == CHAT_CAPACITY {
            if self.lines.front().is_some_and(|(t, _)| *t > at) {
                return;
            }
            self.lines.pop_front();
        }
        if self.lines.back().is_some_and(|(t, _)| *t > at) {
            let pos = self.lines.partition_point(|(t, _)| *t <= at);
            self.lines.insert(pos, (at, line));
        } else {
            self.lines.push_back((at, line));
        }
        self.revision = self.revision.wrapping_add(1);
    }

    fn snapshot(&self, start: f64, len: f64) -> Vec<ChatLine> {
        let first = self.lines.partition_point(|(t, _)| *t < start);
        let end = self.lines.partition_point(|(t, _)| *t < start + len);
        let count = end.saturating_sub(first);
        // Include both ends of a busy interval instead of losing the climax.
        (0..count.min(CLIP_LINES)).map(|i| {
            let offset = if count > CLIP_LINES { i * (count - 1) / (CLIP_LINES - 1) } else { i };
            let (time, line) = &self.lines[first + offset];
            ChatLine { at: time - start, ..line.clone() }
        }).collect()
    }
}

pub(crate) struct Buffer {
    pub info: UserInfo,
    pub start: Option<u64>,
    pub dir: Arc<SessionDir>,
    state: Mutex<Index>,
    chat: Mutex<ChatBuffer>,
    changed: Condvar,
}

/// Held from the click until the writer has pinned the files. Trimming and
/// switching channels cannot delete any of the chosen segments in between.
pub(crate) struct Selection {
    pub window: Window,
    pub buffer: Arc<Buffer>,
    _parts: Vec<Arc<Part>>,
}

impl Selection {
    /// Borrow the entire selection, including its file leases. A worker
    /// capturing only window and buffer would release the parts before pin().
    pub fn pin(&self) -> Result<SessionDir, String> {
        self.window.pin(&self.buffer.dir.0)
    }
}

impl Buffer {
    pub fn push_chat(&self, received: f64, event: &LiveChatEvent) {
        self.chat.lock().unwrap().push(received, event);
    }

    pub fn chat_revision(&self) -> u64 {
        self.chat.lock().unwrap().revision
    }

    /// Latest messages in [from, through], oldest first, within the playable run.
    /// Arguments and returned timestamps use the same session clock as Span.
    pub fn recent_chat(&self, from: f64, through: f64, limit: usize) -> Vec<ChatLine> {
        if limit == 0 || !from.is_finite() || !through.is_finite() {
            return Vec::new();
        }
        let (origin, span) = {
            let state = self.state.lock().unwrap();
            let Some(span) = state.span() else { return Vec::new() };
            (state.origin, span)
        };
        let from = from.max(span.from);
        let through = through.min(span.to);
        if from > through || !origin.is_finite() {
            return Vec::new();
        }
        let chat = self.chat.lock().unwrap();
        // Compare in player time: adding a small cursor to Unix time can round it up.
        let end = chat.lines.partition_point(|(t, _)| *t - origin <= through);
        let first = chat.lines.partition_point(|(t, _)| *t - origin < from)
            .max(end.saturating_sub(limit));
        chat.lines.range(first..end)
            .map(|(t, line)| ChatLine { at: *t - origin, ..line.clone() })
            .collect()
    }

    pub fn attach_chat(&self, window: &mut Window) {
        window.chat_lines = self.chat.lock().unwrap().snapshot(window.start, window.len);
    }

    pub fn update(&self, added: &[Segment], origin: f64) {
        let Some(last) = added.last() else { return };
        let mut x = self.state.lock().unwrap();
        x.origin = origin;
        for &seg in added {
            if x.parts.back().is_none_or(|last| !seg.follows(&last.seg)) {
                x.first = seg.index;
            }
            x.parts.push_back(Arc::new(Part {
                seg,
                path: segment(&self.dir.0, seg.index),
            }));
        }
        drop(x);
        self.changed.notify_all();
        // A new segment can also refine the time origin or expire old messages.
        let mut chat = self.chat.lock().unwrap();
        chat.trim(origin + last.end);
        chat.revision = chat.revision.wrapping_add(1);
    }

    pub fn retire(&self, idx: usize) {
        let mut x = self.state.lock().unwrap();
        let retired = x.parts.pop_front_if(|p| p.seg.index == idx);
        drop(x);
        drop(retired);
    }

    pub fn span(&self) -> Option<Span> {
        self.state.lock().unwrap().span()
    }

    pub fn probe_path(&self) -> Option<PathBuf> {
        Some(self.state.lock().unwrap().parts.back()?.path.clone())
    }

    pub fn select(self: &Arc<Self>, at: f64, seconds: u32, shown: Span) -> Option<Selection> {
        if !matches!(seconds, 30 | 60) {
            return None;
        }
        let x = self.state.lock().unwrap();
        let span = x.span()?;
        if span.first != shown.first {
            return None;
        }
        let len = shown.available(at, seconds);
        if len < 0.1 || span.available(at, seconds) + 0.0001 < len {
            return None;
        }
        let end = at.min(shown.to);
        let from = end - len;
        let parts: Vec<_> = x
            .parts
            .iter()
            .filter(|part| {
                let seg = part.seg;
                seg.index >= span.first && seg.end > from && seg.start < end
            })
            .cloned()
            .collect();
        let seek = (from - parts.first()?.seg.start).max(0.);
        let mut window = Window {
            parts: parts.iter().map(|p| p.seg).collect(),
            seek,
            len,
            start: x.origin + from,
            chat_lines: Vec::new(),
        };
        drop(x);
        self.attach_chat(&mut window);
        Some(Selection {
            window,
            buffer: self.clone(),
            _parts: parts,
        })
    }

    pub fn feed(self: &Arc<Self>, at: f64) -> Option<Feed> {
        let x = self.state.lock().unwrap();
        let span = x.span()?;
        if !at.is_finite() || !(span.from..span.to).contains(&at) {
            return None;
        }
        let first = x
            .parts
            .iter()
            .find(|p| p.seg.index >= span.first && p.seg.end > at)?
            .clone();
        Some(Feed {
            at,
            buffer: self.clone(),
            first,
            epoch: span.first,
            stop: Default::default(),
        })
    }
}

/// Feed closed TS segments to FFmpeg without serving a local port, writing a
/// second copy, or spawning a new decoder at each four-second boundary.
#[derive(Clone)]
pub(crate) struct Feed {
    pub at: f64,
    buffer: Arc<Buffer>,
    first: Arc<Part>,
    epoch: usize,
    pub stop: Arc<AtomicBool>,
}

impl Feed {
    fn pump(&self, mut pipe: impl io::Write, once: bool) -> io::Result<()> {
        let mut part = self.first.clone();
        loop {
            if self.stop.load(Ordering::Acquire) {
                return Ok(());
            }
            io::copy(&mut std::fs::File::open(&part.path)?, &mut pipe)?;
            if once {
                return Ok(());
            }
            let next = part.seg.index + 1;
            let mut x = self.buffer.state.lock().unwrap();
            loop {
                if self.stop.load(Ordering::Acquire) || self.epoch != x.first {
                    return Ok(());
                }
                if let Some(last) = x.parts.back()
                    && last.seg.index >= next
                {
                    let Some(found) = x.parts.iter().find(|p| p.seg.index == next) else {
                        return Ok(());
                    };
                    part = found.clone();
                    break;
                }
                if x.finished {
                    return Ok(());
                }
                x = self
                    .buffer
                    .changed
                    .wait_timeout(x, Duration::from_millis(180))
                    .unwrap()
                    .0;
            }
        }
    }

    pub fn spawn_video(&self, output: &[&str], still: bool) -> io::Result<Child> {
        self.spawn(output, still, false)
    }

    pub fn spawn_audio(&self, rate: u32) -> io::Result<Child> {
        // FFmpeg normally normalizes a lone audio output to its first packet.
        // Mapping video to a null muxer keeps the common timeline (including
        // a late audio start) without decoding the picture a second time.
        self.spawn(
            &[
                "-map",
                "0:a:0",
                "-af",
                "aresample=async=1:first_pts=0",
                "-vn",
                "-ac",
                "2",
                "-ar",
                &rate.to_string(),
                "-f",
                "f32le",
                "-",
                "-map",
                "0:v:0",
                "-c:v",
                "copy",
                "-an",
                "-f",
                "null",
                "-",
            ],
            false,
            true,
        )
    }

    fn spawn(&self, output: &[&str], still: bool, audio: bool) -> io::Result<Child> {
        let mut c = ff::base_cmd();
        let offset = (self.at - self.first.seg.start).max(0.);
        c.args([
            "-nostdin",
            "-threads",
            "2",
            "-probesize",
            if audio { "4000000" } else { "1500000" },
            "-analyzeduration",
            if audio { "2200000" } else { "500000" },
            "-protocol_whitelist",
            "pipe",
            "-f",
            "mpegts",
            "-i",
            "pipe:0",
            "-ss",
            &format!("{offset:.6}"),
        ]);
        c.args(output)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = ff::spawn_owned(&mut c)?;
        let pipe = child.stdin.take().unwrap();
        let feeder = self.clone();
        if let Err(e) = std::thread::Builder::new()
            .name("live-input".into())
            .spawn(move || {
                let _ = feeder.pump(pipe, still);
            })
        {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok(child)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sample() -> (Hub, Session) {
        let path = std::env::temp_dir().join(format!("fc-replay-{:016x}", rand::random::<u64>()));
        fs::create_dir(&path).unwrap();
        let hub = Hub::default();
        let info = UserInfo {
            login: "studio".into(),
            ..Default::default()
        };
        let session = hub.attach(&info, Some(900), Arc::new(SessionDir(path)));
        (hub, session)
    }

    fn extend(buf: &Buffer, ids: std::ops::Range<usize>) {
        let parts: Vec<_> = ids
            .map(|index| {
                fs::write(segment(&buf.dir.0, index), [index as u8; 7]).unwrap();
                Segment {
                    index,
                    start: index as f64 * 4.,
                    end: (index + 1) as f64 * 4.,
                }
            })
            .collect();
        buf.update(&parts, 1000.);
    }

    fn message(sent_ms: i64, text: &str) -> LiveChatEvent {
        LiveChatEvent {
            author: "392349".into(),
            name: "Оля".into(),
            color: Some([10, 20, 30]),
            text: text.into(),
            sent_ms: Some(sent_ms),
            ..Default::default()
        }
    }

    #[test]
    #[ignore = "Opt-in read-only test on a public stream with active chat"]
    fn public_live_chat_enters_the_replay_buffer() {
        let login = std::env::var("FC_CHAT_TEST_CHANNEL").unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let online = Arc::new(AtomicBool::new(false));
        let (tx, rx) = std::sync::mpsc::sync_channel(4);
        let (_, session) = sample();
        let buffer = session.0.clone();
        let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
        crate::twitch::live_chat_events(login, stop.clone(), online.clone(), move |event| {
            let at = now();
            buffer.push_chat(at, &event);
            let _ = tx.try_send(at);
        });
        let seconds = std::env::var("FC_CHAT_TEST_WAIT_SECONDS").ok()
            .and_then(|value| value.parse::<u64>().ok()).unwrap_or(60).clamp(60, 180);
        let result=rx.recv_timeout(Duration::from_secs(seconds));
        let connected=online.load(Ordering::Acquire);
        stop.store(true,Ordering::Release);
        let at=match result {
            Ok(at) => at,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("No messages in {seconds}s, connected={connected}"),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => panic!("Chat reader ended before first message, connected={connected}"),
        };
        let lines=session.0.chat.lock().unwrap().snapshot(at-60.,120.);
        assert!(!lines.is_empty());
        assert!(lines.iter().all(|l| !l.author.is_empty() && !l.text.is_empty() && !l.manual && (0.0..120.).contains(&l.at)));
        // Do not write any participant data or messages to the test log.
        println!("{} live chat messages captured",lines.len());
    }

    #[test]
    fn recent_chat_limits_the_tail_at_the_displayed_frame_and_rewinds() {
        let (_, session) = sample();
        let b = &session.0;
        extend(b, 0..5);
        for (ms, text) in [
            (1_011_251, "future"), (1_011_250, "first"), (1_005_000, "middle"),
            (1_011_250, "second"), (1_003_000, "early"),
        ] {
            b.push_chat(1014., &message(ms, text));
        }
        let latest = b.recent_chat(0., 11.25, 3);
        assert_eq!(
            latest.iter().map(|l| (l.at, l.text.as_str())).collect::<Vec<_>>(),
            [(5., "middle"), (11.25, "first"), (11.25, "second")]
        );
        assert_eq!(latest[0].author, "Оля");
        assert_eq!(latest[0].color, Some([10, 20, 30]));
        assert_eq!(b.recent_chat(11.25, 11.25, 1)[0].text, "second");
        let rewound = b.recent_chat(3., 4., usize::MAX);
        assert_eq!(rewound.len(), 1);
        assert_eq!((rewound[0].at, rewound[0].text.as_str()), (3., "early"));
        assert_eq!(b.recent_chat(0., 11.25, 3), latest);
        assert!(b.recent_chat(0., 12., 0).is_empty());
        assert!(b.recent_chat(12., 3., 10).is_empty());
        assert!(b.recent_chat(f64::NAN, 12., 10).is_empty());
        assert!(b.recent_chat(0., f64::INFINITY, 10).is_empty());
    }

    #[test]
    fn recent_chat_excludes_gaps_retired_segments_and_unrecorded_video() {
        let (_, session) = sample();
        let b = &session.0;
        for at in [2., 12., 16., 21., 25.] {
            b.push_chat(1000. + at, &message(0, "test"));
        }
        let times = |from, through| b.recent_chat(from, through, 10)
            .into_iter().map(|l| l.at).collect::<Vec<_>>();
        assert!(times(0., 30.).is_empty());
        extend(b, 0..2);
        assert_eq!(times(0., 30.), [2.]);
        extend(b, 4..6);
        assert!(times(0., 15.).is_empty());
        assert_eq!(times(0., 30.), [16., 21.]);
        assert_eq!(times(17., 30.), [21.]);
        for idx in [0, 1, 4] {
            b.retire(idx);
        }
        assert_eq!(times(0., 30.), [21.]);
    }

    #[test]
    fn recent_chat_never_rounds_a_cursor_up_to_a_future_message() {
        let (_, session) = sample();
        let b = &session.0;
        let origin = 1_700_000_000.;
        b.update(&[Segment { index: 0, start: 0., end: 4. }], origin);
        b.push_chat(origin + 1., &message(0, "next"));
        assert!(b.recent_chat(0., 1. - 1e-8, 1).is_empty());
        assert_eq!(b.recent_chat(0., 1., 1)[0].at, 1.);
    }

    #[test]
    fn automatic_cut_chat_uses_only_the_contiguous_video_after_a_gap() {
        use crate::live::{Pending, Segments, Settings};

        let (_, session) = sample();
        let mut segments = Segments::default();
        segments.origin = Some(1000.);
        for (index, start) in [(0, 0.), (1, 8.)] {
            segments.closed.insert(index, Segment { index, start, end: start + 4. });
        }
        for (at, text) in [(1002., "before"), (1005., "gap"), (1009., "after")] {
            session.0.push_chat(at, &message(0, text));
        }
        let event = Pending::new(1009., "чат", None, &Settings::default());
        let mut cut = segments.window(&event).unwrap();
        session.0.attach_chat(&mut cut);
        assert_eq!((cut.start, cut.len), (1008., 4.));
        assert_eq!(cut.chat_lines.len(), 1);
        assert_eq!((cut.chat_lines[0].at, cut.chat_lines[0].text.as_str()), (1., "after"));
    }

    #[test]
    fn chat_overlapping_selections_use_half_open_source_intervals() {
        let (_, session) = sample();
        let b = &session.0;
        extend(b, 0..24);
        let span = b.span().unwrap();
        // A single poll can deliver messages out of order.
        b.push_chat(1061., &message(1_049_500, "оба"));
        b.push_chat(1061., &message(1_030_249, "до"));
        b.push_chat(1061., &message(1_030_250, "начало"));
        b.push_chat(1061., &message(1_060_250, "конец"));
        let mut hidden = message(1_050_200, "нет имени");
        hidden.name.clear();
        b.push_chat(1061., &hidden);
        let first = b.select(60.25, 30, span).unwrap().window.chat_lines;
        let second = b.select(75.25, 30, span).unwrap().window.chat_lines;
        assert_eq!(first.len(), 2);
        assert_eq!(second.len(), 2);
        assert_eq!((first[0].at, first[0].text.as_str()), (0., "начало"));
        assert_eq!((first[1].at, first[1].text.as_str()), (19.25, "оба"));
        assert_eq!((second[0].at, second[0].text.as_str()), (4.25, "оба"));
        assert_eq!((second[1].at, second[1].text.as_str()), (15., "конец"));
        assert_eq!(first[0].author, "Оля");
        assert_eq!(first[0].color, Some([10, 20, 30]));
        assert!(!first[0].manual);
    }

    #[test]
    fn chat_limits_count_age_and_samples_the_entire_cut() {
        let mut chat = ChatBuffer::default();
        let msg = message(0, "привет");
        for i in 0..=CHAT_CAPACITY {
            chat.push(1000. + i as f64 / 1024., &msg);
        }
        assert_eq!(chat.lines.len(), CHAT_CAPACITY);
        let selected = chat.snapshot(1000., 30.);
        assert_eq!(selected.len(), 400);
        assert_eq!(selected[0].at, 1. / 1024.);
        assert_eq!(selected.last().unwrap().at, CHAT_CAPACITY as f64 / 1024.);
        assert!(selected.windows(2).all(|pair| pair[0].at < pair[1].at));
        chat.push(1500., &msg);
        assert_eq!(chat.lines.len(), 1);
        assert!(chat.snapshot(1000., 30.).is_empty());
        assert_eq!(selected.len(), 400);
    }

    #[test]
    fn exact_cut_before_the_cursor_and_short_start() {
        let (_, session) = sample();
        let b = &session.0;
        assert!(b.span().is_none());
        extend(b, 0..24);
        let s = b.span().unwrap();
        let cut = b.select(70.75, 60, s).unwrap();
        assert_eq!(
            (cut.window.start, cut.window.seek, cut.window.len),
            (1010.75, 2.75, 60.)
        );
        assert_eq!(cut.window.parts.first().unwrap().index, 2);
        assert_eq!(cut.window.parts.last().unwrap().index, 17);
        let edge = b.select(s.to, 30, s).unwrap();
        assert_eq!((edge.window.start, edge.window.len), (1066., 30.));
        let short = b.select(8.5, 30, s).unwrap();
        assert_eq!((short.window.start, short.window.len), (1000., 8.5));
        assert!(b.select(1., 90, s).is_none());
        for pos in [0., -1., 97., f64::NAN, f64::INFINITY] {
            assert!(b.select(pos, 30, s).is_none());
        }
    }

    #[test]
    fn trim_cannot_shorten_a_visible_cut_or_delete_a_pinned_segment() {
        let (_, session) = sample();
        let b = &session.0;
        extend(b, 0..24);
        let shown = b.span().unwrap();
        let cut = b.select(62., 60, shown).unwrap();
        let first = segment(&b.dir.0, 0);
        b.retire(0);
        assert!(first.exists());
        assert!(b.select(62., 60, shown).is_none());
        assert!(b.select(64., 60, shown).is_some());
        assert_eq!(
            b.select(62., 60, b.span().unwrap()).unwrap().window.len,
            58.
        );
        let work = cut.window.pin(&b.dir.0).unwrap();
        drop(cut);
        assert!(!first.exists());
        assert_eq!(fs::read(work.0.join("part_0.ts")).unwrap(), [0; 7]);
        assert!(b.feed(3.).is_none());
    }

    #[test]
    fn gap_never_joins_two_time_ranges_and_reconnect_preserves_a_paused_cut() {
        let (hub, session) = sample();
        let old = session.0.clone();
        extend(&old, 0..3);
        let shown = old.span().unwrap();
        let feed = old.feed(4.).unwrap();
        extend(&old, 5..7);
        let mut bytes = Vec::new();
        feed.pump(&mut bytes, false).unwrap();
        assert_eq!(bytes, [1; 7]);
        assert!(old.select(28., 30, shown).is_none());
        assert!(old.feed(14.).is_none());
        let shown = old.span().unwrap();
        assert_eq!((shown.from, shown.to), (20., 28.));
        old.push_chat(1022., &message(0, "до переподключения"));
        drop(session);
        assert!(old.span().unwrap().finished);
        let (_, fresh) = sample();
        let session = hub.attach(&old.info, None, fresh.0.dir.clone());
        extend(&session.0, 0..4);
        assert!(Arc::ptr_eq(&hub.get("studio").unwrap(), &session.0));
        assert!(!Arc::ptr_eq(&old, &session.0));
        let paused = old.select(24., 30, shown).unwrap().window;
        assert_eq!(paused.start, 1020.);
        assert_eq!(paused.chat_lines[0].at, 2.);
        let next = session.0.span().unwrap();
        assert_eq!(next.to, 16.);
        assert!(session.0.chat.lock().unwrap().lines.is_empty());
        assert!(session.0.select(16., 30, next).unwrap().window.chat_lines.is_empty());
    }

    #[test]
    fn feed_follows_closed_files_until_end_or_cancel() {
        let (_, session) = sample();
        extend(&session.0, 0..1);
        let reader = session.0.feed(0.).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let task = std::thread::spawn(move || {
            let mut out = Vec::new();
            reader.pump(&mut out, false).unwrap();
            tx.send(out).unwrap();
        });
        extend(&session.0, 1..3);
        drop(session);
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(2)).unwrap(),
            [[0; 7], [1; 7], [2; 7]].concat()
        );
        task.join().unwrap();
        let (_, session) = sample();
        extend(&session.0, 0..2);
        let feed = session.0.feed(4.).unwrap();
        let mut out = Vec::new();
        feed.pump(&mut out, true).unwrap();
        assert_eq!(out, [1; 7]);
        feed.stop.store(true, Ordering::Release);
        feed.pump(&mut out, false).unwrap();
        assert_eq!(out, [1; 7]);
    }

    #[test]
    fn saving_belongs_to_a_single_button_and_only_one_channel_is_viewed() {
        let hub = Hub::default();
        assert!(hub.select(Some("channel")));
        assert!(!hub.select(Some("channel")));
        let guard = hub.begin_save("channel", true).unwrap();
        assert!(hub.saving_from("channel", true));
        assert!(!hub.saving_from("channel", false));
        assert!(!hub.saving_from("other", true));
        assert!(hub.begin_save("other", true).is_none());
        assert!(hub.select(Some("other")));
        assert_eq!(hub.selected().as_deref(), Some("other"));
        assert!(hub.select(None));
        assert!(hub.saving());
        drop(guard);
        assert!(!hub.saving());
    }
}
