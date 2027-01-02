//! Per-second evidence for recordings. Saved data contains aggregates only.
use super::{Events, Signals, Weights, yamnet};
use crate::{engine::Engine, extra, ff, live::marks, score, store, transcript::Source, twitch};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

pub const MAX_SECONDS: usize = 7 * 86400;
#[derive(Clone, Serialize, Deserialize)]
pub struct Chat {
    pub accepted: Vec<u32>,
    pub responses: Vec<u32>,
    messages: Vec<u32>,
    unique: Vec<u32>,
    covered: Vec<bool>,
}
impl Chat {
    // Only aggregate counters cross a restart. No names, chat text or cursors.
    pub(crate) fn valid_range(&self, n: usize) -> bool {
        self.accepted.len() == n && self.responses.len() == n && self.messages.len() == n
            && self.unique.len() == n && self.covered.len() == n
            && (0..n).all(|i| self.responses[i] <= self.accepted[i] && self.accepted[i] <= self.messages[i]
                && self.messages[i] <= 1_000_000 && self.unique[i] <= 7_000_000)
    }
    pub(crate) fn has_gaps(&self) -> bool { self.covered.contains(&false) }
    pub(crate) fn missing_range(n:usize) -> Self {
        let mut data=Self::new(n);
        data.covered.fill(false);
        data
    }
    pub(crate) fn append_range(&mut self, next: Chat) {
        self.accepted.extend(next.accepted);
        self.responses.extend(next.responses);
        self.messages.extend(next.messages);
        self.unique.extend(next.unique);
        self.covered.extend(next.covered);
    }
    fn new(n: usize) -> Self {
        Self {
            accepted: vec![0; n],
            responses: vec![0; n],
            messages: vec![0; n],
            unique: vec![0; n],
            covered: vec![true; n],
        }
    }
}
#[derive(Default)]
struct Users {
    active: VecDeque<(usize, String)>,
    counts: HashMap<String, u32>,
    next: usize,
    filter: score::ChatFilter,
}
impl Users {
    fn advance(&mut self, until: usize, chat: &mut Chat) {
        while self.next < until.min(chat.unique.len()) {
            if !chat.covered[self.next] {
                self.active.clear();
                self.counts.clear();
                self.filter = score::ChatFilter::default();
                self.next += 1;
                continue;
            }
            while self
                .active
                .front()
                .is_some_and(|(t, _)| *t + 7 <= self.next)
            {
                let (_, author) = self.active.pop_front().unwrap();
                if let Some(n) = self.counts.get_mut(&author) {
                    *n -= 1;
                    if *n == 0 {
                        self.counts.remove(&author);
                    }
                }
            }
            chat.unique[self.next] = self.counts.len() as u32;
            self.next += 1;
        }
    }
    fn push(&mut self, t: usize, author: String, reaction: bool, chat: &mut Chat) {
        if !chat.covered.get(t).copied().unwrap_or(false) {
            return;
        }
        self.advance(t, chat);
        chat.messages[t] += 1;
        if author.is_empty() {
            return;
        }
        if self.filter.accept(t as f64, &author) {
            chat.accepted[t] += 1;
            chat.responses[t] += u32::from(reaction);
        }
        *self.counts.entry(author.clone()).or_default() += 1;
        self.active.push_back((t, author));
    }
}
pub fn chat(
    id: &str,
    login: &str,
    n: usize,
    stop: &AtomicBool,
    step: impl Fn(f64) + Sync,
) -> Option<Chat> {
    read_chat_range(id, login, 0, n, stop, step)
}

pub(crate) fn read_chat_range(
    id: &str, login: &str, start: usize, n: usize, stop: &AtomicBool, step: impl Fn(f64) + Sync,
) -> Option<Chat> {
    if crate::channel_filter::blocked(login) || start.saturating_add(n) > MAX_SECONDS { return None; }
    // Seed the seven-second activity and ten-second anti-spam windows from the
    // preceding messages, then discard the overlap instead of counting twice.
    let overlap = start.min(10);
    let origin = start - overlap;
    let n = n + overlap;
    if crate::kick::is_vod(id) || n == 0 || n > MAX_SECONDS {
        return None;
    }
    // Two explicit nulls indicate globally unavailable history. Empty pages
    // and transient errors say nothing about later intervals.
    if [origin as u64, origin as u64 + n as u64 / 2]
        .into_iter()
        .all(|at| stop.load(Ordering::Acquire) || matches!(twitch::vod_chat_page(id, at), Ok(None)))
        || stop.load(Ordering::Acquire)
    {
        return None;
    }
    let emotes = twitch::user_info(login)
        .ok()
        .flatten()
        .map(|u| twitch::seventv_emotes(&u.id))
        .unwrap_or_default();
    let mut chat = Chat::new(n);
    let mut users = Users::default();
    let ranges: Vec<_> = (0..n as u64)
        .step_by(300)
        .map(|from| (from, (from + 300).min(n as u64)))
        .collect();
    let done = AtomicUsize::new(0);
    for group in ranges.chunks(16) {
        if stop.load(Ordering::Acquire) {
            return None;
        }
        let pages = extra::par_map(group, group.len().min(8), |&(a, b)| {
            let range = twitch::vod_chat_range(id, a + origin as u64, b + origin as u64, stop);
            let events = range
                .messages
                .into_iter()
                .filter(|(_, _, m)| !score::contains_link(m))
                .filter_map(|(t, user, text)| Some(((t as usize).checked_sub(origin)?, user, score::is_reaction(&text, &emotes))))
                .collect::<Vec<_>>();
            step((done.fetch_add(1, Ordering::Relaxed) + 1) as f64 / ranges.len() as f64);
            (range.gaps, events)
        });
        // par_map preserves stream order. Deduplication also spans adjacent pages.
        for (gaps, events) in pages {
            for (from, until) in gaps {
                let from = (from as usize).saturating_sub(origin).min(n);
                let until = (until as usize).saturating_sub(origin).min(n);
                if from < until { chat.covered[from..until].fill(false); }
            }
            for (t, user, reaction) in events {
                users.push(t, user, reaction, &mut chat);
            }
        }
    }
    users.advance(n, &mut chat);
    if overlap > 0 {
        chat.accepted.drain(..overlap);
        chat.responses.drain(..overlap);
        chat.messages.drain(..overlap);
        chat.unique.drain(..overlap);
        chat.covered.drain(..overlap);
    }
    (!stop.load(Ordering::Acquire) && chat.covered.iter().any(|&v| v)).then_some(chat)
}

#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize)]
pub struct Point {
    pub db: f32,
    pub events: Events,
    pub messages: u32,
    pub unique: u32,
    pub responses: u32,
    pub ratio: f32,
    pub share: f32,
    #[serde(default)]
    pub chat_missing: bool,
    #[serde(skip)]
    pub marks: u32,
    pub clips: u32,
    #[serde(skip)]
    pub command: bool,
    pub density: u8,
    pub repeats: u8,
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Layers {
    pub chat: bool,
    pub sound: bool,
    pub voice: bool,
    pub audience: bool,
}
impl Default for Layers {
    fn default() -> Self {
        Self {
            chat: true,
            sound: true,
            voice: true,
            audience: true,
        }
    }
}
impl Point {
    pub fn signals(self, l: Layers) -> Signals {
        Signals {
            db: if l.sound { self.db as f64 } else { 0. },
            ratio: if l.chat { self.ratio as f64 } else { 0. },
            users: if l.chat { self.unique } else { 0 },
            reactions: if l.chat { self.share as f64 } else { 0. },
            marks: if l.audience { self.marks } else { 0 },
            clips: if l.audience { self.clips } else { 0 },
            events: if l.voice {
                self.events
            } else {
                Events::default()
            },
            density: if l.sound { self.density } else { 0 },
            repeats: if l.sound { self.repeats } else { 0 },
            command: l.voice && self.command,
        }
    }
}
#[derive(Default, Serialize, Deserialize)]
pub struct Track {
    pub points: Vec<Point>,
    pub has_chat: bool,
    #[serde(default)]
    pub coverage_known: bool,
    pub has_audio: bool,
    pub has_model: bool,
    // A verified silent file can be reused with either detector. Absence of
    // measurements alone can also mean the user switched off audio analysis.
    #[serde(default)]
    pub no_audio_stream: bool,
    pub has_clips: bool,
    pub start: Option<u64>,
    pub login: String,
    pub warning: String,
}
impl Track {
    pub fn build(n: usize, levels: &[f64], events: &[Events], chat: Option<&Chat>) -> Self {
        let n = n.min(MAX_SECONDS);
        let mut points = vec![Point::default(); n];
        let signal = score::loud_over(levels, n);
        let mut prev: VecDeque<(usize, f32)> = VecDeque::new();
        for (t, p) in points.iter_mut().enumerate() {
            p.db = signal[t] as f32;
            if p.db > 0. {
                p.density = signal[t.saturating_sub(3)..(t + 4).min(n)]
                    .iter()
                    .filter(|&&v| v >= 5.)
                    .count() as u8;
            }
            if p.db >= 5. {
                while prev.front().is_some_and(|&(i, _)| t - i > 75) {
                    prev.pop_front();
                }
                p.repeats = prev
                    .iter()
                    .filter(|&&(i, v)| t - i >= 8 && (v - p.db).abs() < 3.)
                    .count()
                    .min(100) as u8;
                if prev.back().is_none_or(|&(i, _)| t - i >= 4) {
                    prev.push_back((t, p.db));
                }
            }
            if let Some(&e) = events.get(t) {
                p.events = e;
            }
        }
        if let Some(c) = chat {
            // A missing interval is not a quiet audience. Never use a gap
            // in the short reaction window or in the local baseline.
            let mut start = 0;
            for range in c.covered[..n].chunk_by(|a, b| a == b) {
                let end = start + range.len();
                if range[0] {
                    let (ratios, shares) = score::chat_signal(
                        &c.accepted[start..end],
                        &c.responses[start..end],
                        range.len(),
                    );
                    for (i, p) in points[start..end].iter_mut().enumerate() {
                        let t = start + i;
                        p.messages = c.messages[t];
                        p.unique = c.unique[(t + 3).min(end - 1)];
                        p.responses = c.responses[t.saturating_sub(3).max(start)..(t + 4).min(end)]
                            .iter()
                            .sum();
                        p.ratio = ratios[i] as f32;
                        p.share = shares[i] as f32;
                    }
                } else {
                    for p in &mut points[start..end] {
                        p.chat_missing = true;
                    }
                }
                start = end;
            }
        }
        Self {
            points,
            has_chat: chat.is_some(),
            coverage_known: true,
            has_audio: !levels.is_empty(),
            has_model: !events.is_empty(),
            ..Default::default()
        }
    }

    pub fn attach(&mut self, source: &Source, login: &str, read_viewers: bool) {
        self.login = login.to_owned();
        if let Source::Twitch(id) = source
            && !login.is_empty() && !crate::channel_filter::blocked(login)
        {
            self.start = twitch::recording_start(id);
            if !crate::kick::is_vod(id)
                && read_viewers
                && let Ok(offsets) = twitch::viewer_offsets(login, id)
            {
                self.has_clips = true;
                for t in offsets {
                    if let Some(row) = self.points.get_mut(t as usize) {
                        row.clips += 1;
                    }
                }
            }
        }
        self.overlay_marks(source, &marks::all());
    }
    pub fn overlay_marks(&mut self, source: &Source, marks: &[marks::Mark]) {
        for point in &mut self.points {
            point.marks = 0;
        }
        for m in marks {
            let at = match source {
                Source::YouTube(url)
                    if m.youtube_id.is_some()
                        && m.youtube_id.as_deref() == crate::yt_preview::video_id(url) =>
                {
                    m.offset()
                }
                Source::Twitch(_)
                    if !m.login.is_empty()
                        && m.login.eq_ignore_ascii_case(&self.login)
                        && self
                            .start
                            .zip(m.start)
                            .is_some_and(|(a, b)| a.abs_diff(b) <= 120) =>
                {
                    self.start.and_then(|s| m.at.checked_sub(s))
                }
                _ => None,
            };
            if let Some(point) = at.and_then(|t| self.points.get_mut(t as usize)) {
                point.marks = point.marks.max(m.viewers);
            }
        }
    }
    pub fn overlay_commands(&mut self, commands: &[f64]) {
        for p in &mut self.points {
            p.command = false;
        }
        for &t in commands {
            if t.is_finite()
                && t >= 0.
                && let Some(p) = self.points.get_mut(t as usize)
            {
                p.command = true;
            }
        }
    }
    pub(crate) fn overlay_source_commands(&mut self, source: &Source, track: Option<usize>) {
        // The text index has no stream identity. Never borrow commands from
        // a different track (typically game audio) for an explicit selection.
        if track.is_none() {
            self.overlay_commands(&crate::transcript::voice_commands(source));
        } else {
            self.overlay_commands(&[]);
        }
    }

    pub(crate) fn matches_audio_mode(&self, audio: bool, neural: bool) -> bool {
        if self.no_audio_stream {
            return audio && !self.has_audio && !self.has_model;
        }
        self.has_audio == audio && self.has_model == (audio && neural)
    }

    fn analysis_key(key: &str, track: Option<usize>, audio: bool, neural: bool) -> String {
        let Some(index) = track else { return key.to_owned(); };
        let mode = if !audio { "off" } else if neural { "yamnet" } else { "levels" };
        format!("analysis-v2:{index}:{mode}:{key}")
    }
    fn cache_file(key: &str) -> PathBuf {
        let id = Sha256::digest(key.as_bytes());
        crate::storage::cache()
            .join("activity")
            .join(format!("v1-{id:x}.json.gz"))
    }
    #[cfg(test)]
    pub fn save(&self, source: &Source) -> Result<(), String> {
        self.save_version(&source.cache_id()?, None)
    }
    pub(crate) fn save_version(&self, key: &str, track: Option<usize>) -> Result<(), String> {
        // A failed model run may still yield correct levels. Store those only
        // as levels so a later YAMNet run cannot replay the fallback as speech.
        let path = Self::cache_file(&Self::analysis_key(key, track, self.has_audio, self.has_model));
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        store::write_packed(&path, self).map_err(|e| e.to_string())
    }
    #[cfg(test)]
    pub fn load(source: &Source) -> Option<Self> {
        Self::load_version(source, &source.cache_id().ok()?, None, true, false)
    }
    pub(crate) fn load_version(source: &Source, key: &str, track: Option<usize>, audio: bool, neural: bool) -> Option<Self> {
        let path = Self::cache_file(&Self::analysis_key(key, track, audio, neural));
        if path.metadata().ok()?.len() > 300 * 1024 * 1024 {
            return None;
        }
        let mut data = store::read_packed::<Self>(&path, 300 * 1024 * 1024)?;
        if data.points.is_empty() || data.points.len() > MAX_SECONDS {
            return None;
        }
        data.overlay_marks(source, &marks::all());
        Some(data)
    }
    pub fn automatic_save(&mut self, engine: &Engine, source: &Source) {
        let Ok(key) = source.cache_id() else { return; };
        self.automatic_save_version(engine, source, &key, None);
    }
    pub fn automatic_save_version(&mut self, engine: &Engine, source: &Source, key: &str, track: Option<usize>) {
        if engine.stopped() {
            return;
        }
        self.overlay_source_commands(source, track);
        if self.has_chat && self.points.iter().any(|p| p.chat_missing) {
            engine.log(crate::t("История чата загружена частично. Пропуски отмечены на карте."));
        }
        if self.has_audio && !self.has_model && engine.cfg().live_for(&self.login).weights.neural {
            self.warning = crate::t("Анализ YAMNet не выполнен. Доступны измерения громкости.").into();
        }
        if !engine.stopped()
            && let Err(err) = self.save_version(key, track)
        {
            engine.log(crate::tf!("Карта активности не сохранена · {err}"));
        }
    }
    pub fn recorded(&self, t: usize) -> Signals {
        let mut s = self.points[t].signals(Layers::default());
        let mut strongest = s.ratio;
        let window=&self.points[t.saturating_sub(2)..(t + 4).min(self.points.len())];
        for row in window {
            if row.ratio as f64 > strongest {
                s.ratio = row.ratio as f64;
                s.reactions = row.share as f64;
                s.users = row.unique;
                strongest = s.ratio;
            }
            s.events.merge(row.events);
            s.marks = s.marks.max(row.marks);
            s.clips = s.clips.max(row.clips);
            s.command |= row.command;
        }
        // An isolated weak inhale can be part of a game effect. Do not
        // combine it with speech from a different second to fabricate a
        // stronger reaction. Keep repeated, voiced and strong inhalations.
        if (1..35).contains(&s.events.gasp)
            && s.events.effects >= s.events.gasp
            && s.events.effects >= 25
            && !window.iter().any(|r| r.events.gasp >= 20 && r.events.speech >= 35)
            && window.iter().filter(|r| r.events.gasp >= 20).take(2).count() < 2
        {
            s.events.gasp=0;
        }
        s
    }
    #[cfg(test)]
    pub fn peaks(&self, layers: Layers, weights: &Weights) -> Vec<(usize, i32)> {
        let scores = self
            .points
            .iter()
            .map(|p| p.signals(layers).rate(weights))
            .collect::<Vec<_>>();
        Self::peaks_from_scores(&scores)
    }
    pub fn peaks_from_scores(scores: &[i32]) -> Vec<(usize, i32)> {
        let mut candidates = Vec::new();
        for (i, &value) in scores.iter().enumerate() {
            if value < 18
                || i > 0 && scores[i - 1] >= value
                || scores.get(i + 1).is_some_and(|&n| n > value)
            {
                continue;
            }
            if let Some((t, last)) = candidates.last_mut()
                && i - *t < 8
            {
                if value > *last {
                    *t = i;
                    *last = value;
                }
            } else {
                candidates.push((i, value));
            }
        }
        candidates
    }
}

pub fn neural_scan(
    src: &str,
    engine: &Engine,
    w: &Weights,
    track: Option<usize>,
    step: &dyn Fn(usize),
) -> Option<(Vec<f64>, Vec<Events>)> {
    if !w.neural || !store::neural() || engine.stopped() {
        return None;
    }
    let result = yamnet::Model::open().and_then(|mut model| {
        engine.log(format!("YAMNet · {}", model.device()));
        model.scan_on_track(src, track.unwrap_or(0), &engine.stop, step)
    });
    match result {
        Ok(data) => Some(data),
        Err(e) => {
            if !engine.stopped() {
                engine.log(crate::tf!(
                    "YAMNet · {e} Анализирую громкость без классификации."
                ));
            }
            None
        }
    }
}
pub fn local_audio(
    src: &str,
    engine: &Engine,
    w: &Weights,
    track: Option<usize>,
    step: &dyn Fn(usize),
) -> (Vec<f64>, Vec<Events>) {
    if let Some(data) = neural_scan(src, engine, w, track, step) {
        return data;
    }
    (
        ff::levels_on_track(src, None, None, track, Some(&engine.stop), step),
        vec![],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn analysis_voice_keys_separate_streams_modes_and_legacy_maps() {
        let key = |i, audio, model| Track::analysis_key("file2:test", i, audio, model);
        assert_eq!(key(None, true, true), "file2:test");
        let keys = [
            key(None, true, false), key(Some(0), true, false), key(Some(1), true, false),
            key(Some(1), true, true), key(Some(1), false, false),
            Track::analysis_key("file2:changed", Some(1), true, false),
        ];
        assert_eq!(keys.iter().collect::<std::collections::HashSet<_>>().len(), keys.len());
    }

    #[test]
    fn local_activity_cache_respects_audio_and_detector_changes() {
        let mut map = Track::build(4, &[], &[], None);
        assert!(map.matches_audio_mode(false, true));
        assert!(!map.matches_audio_mode(true, false));
        map.no_audio_stream = true;
        assert!(map.matches_audio_mode(true, true));
        assert!(map.matches_audio_mode(true, false));
        assert!(!map.matches_audio_mode(false, false));
        let mut map = Track::build(4, &[-16., -9., -21., -13.], &[], None);
        assert!(map.matches_audio_mode(true, false));
        assert!(!map.matches_audio_mode(false, false));
        assert!(!map.matches_audio_mode(true, true));
        map.has_model = true;
        assert!(map.matches_audio_mode(true, true));
        assert!(!map.matches_audio_mode(true, false));
        assert!(!map.matches_audio_mode(false, true));
    }

    #[test]
    fn chat_windows_distinguish_messages_unique_people_and_reactions() {
        let mut c = Chat::new(15);
        let mut builder = Users::default();
        for (i, id) in [(0, "sam"), (0, "alex"), (1, "sam"), (2, "sam"), (9, "jane")] {
            builder.push(i, id.into(), true, &mut c);
        }
        builder.advance(15, &mut c);
        assert_eq!(c.messages.iter().sum::<u32>(), 5);
        assert_eq!(c.responses.iter().sum::<u32>(), 3);
        assert_eq!(c.unique[6], 2);
        assert_eq!(c.unique[7], 1);
        assert_eq!(c.unique[9], 1);
        let map = Track::build(15, &[], &[], Some(&c));
        assert!(map.has_chat && !map.has_audio);
        assert_eq!(map.points[3].unique, 2);
    }
    #[test]
    fn coverage_and_live_overlays_survive_only_where_valid() {
        let mut c = Chat::new(30);
        c.covered[7..14].fill(false);
        let mut users = Users::default();
        for t in [6, 8, 14] {
            for id in ["a", "b", "c"] {
                users.push(t, id.into(), true, &mut c);
            }
        }
        users.advance(30, &mut c);
        let mut map = Track::build(30, &[], &[], Some(&c));
        assert_eq!(map.points[6].responses, 3);
        assert_eq!(map.points[14].responses, 3);
        assert!(
            map.points[7..14]
                .iter()
                .all(|p| p.chat_missing && p.messages == 0 && p.unique == 0 && p.ratio == 0.)
        );
        assert!(!map.points[29].chat_missing && map.points[29].messages == 0);
        map.overlay_commands(&[6., 10.]);
        map.overlay_commands(&[28.]);
        assert!(!map.points[6].command && map.points[28].command);
        let mut value = serde_json::to_value(&map).unwrap();
        assert!(value["points"][28].get("command").is_none());
        value["points"][6]["command"] = true.into(); // Old v1 map
        let restored: Track = serde_json::from_value(value).unwrap();
        assert!(restored.coverage_known && restored.points[7].chat_missing);
        assert!(!restored.points.iter().any(|p| p.command));
    }
    #[test]
    fn bookmark_needs_a_matching_broadcast_and_layer() {
        let mut map = Track::build(100, &[], &[], None);
        map.login = "tester".into();
        map.start = Some(1000);
        let mark = marks::Mark {
            login: "tester".into(),
            at: 1030,
            start: Some(1000),
            youtube_id: None,
            title: "t".into(),
            viewers: 4,
            before: 20,
            after: 5,
            marker_only: true,
        };
        let source = Source::Twitch("123".into());
        map.overlay_marks(&source, std::slice::from_ref(&mark));
        assert_eq!(map.peaks(Layers::default(), &Weights::default())[0].0, 30);
        assert!(
            map.peaks(
                Layers {
                    audience: false,
                    ..Default::default()
                },
                &Weights::default()
            )
            .is_empty()
        );
        map.overlay_marks(
            &source,
            &[marks::Mark {
                start: Some(700),
                ..mark
            }],
        );
        assert!(map.peaks(Layers::default(), &Weights::default()).is_empty());
    }
}
