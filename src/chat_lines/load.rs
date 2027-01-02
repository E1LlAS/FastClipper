//! Public, on-demand Lurkology replay. No watcher, account, persistent cache or day logs.
//! https://lurkology.com/developers/docs/reference
use super::ChatLine;
use crate::store::{Clip, twitch_recording_id};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

const MAX_LINES: usize = 400;
// In addition to the byte budget, cap decoded candidates and deduplication state.
const MAX_MESSAGES: usize = 32_768;
const MAX_PAGES: usize = 10;
const MAX_PAGE: usize = 4 * 1024 * 1024;
const MAX_TOTAL: usize = 8 * 1024 * 1024;
const WINDOW: f64 = 240.;
const API: &str = "https://api.lurkology.com/v1";
static RETRY_AFTER: Mutex<Option<Instant>> = Mutex::new(None);
type Result<T> = std::result::Result<T, String>;

fn missing() -> String {
    crate::t("У этого фрагмента нет привязки к чату.").into()
}
fn invalid() -> String {
    crate::t("Не удалось загрузить чат. Попробуй позже.").into()
}
fn limited() -> String {
    crate::t("Архив временно ограничил запросы. Попробуй позже.").into()
}
fn dense() -> String {
    crate::t("Слишком много сообщений. Выбери отрезок короче.").into()
}
fn unavailable() -> String {
    crate::t("Для этого отрезка нет архива чата.").into()
}

enum Source<'a> {
    Native(&'a str),
    Vod {
        id: String,
        base: f64,
    },
    Live {
        login: String,
        kick: bool,
        channel: Option<&'a str>,
        start_ms: i64,
    },
}

fn segment(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn video_id(value: &str, kick: bool) -> Option<String> {
    if let Some(id) = crate::kick::parse_vod_id(value) {
        return Some(id.rsplit_once(':')?.1.to_owned());
    }
    let url = url::Url::parse(value).ok()?;
    if kick
        || !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || !matches!(
            url.host_str(),
            Some("twitch.tv" | "www.twitch.tv" | "m.twitch.tv")
        )
    {
        return None;
    }
    twitch_recording_id(url.path().trim_end_matches('/').strip_prefix("/videos/")?)
        .map(str::to_owned)
}

fn source(c: &Clip) -> Option<Source<'_>> {
    if !c.chat_current()
        || crate::channel_filter::blocked(&c.login)
        || (c.url.contains('/') && crate::channel_filter::blocked(&c.url))
        || c.rest.get("recording_url").and_then(Value::as_str).is_some_and(crate::channel_filter::blocked)
        || c.edited()
        || c.is_compilation()
        || c.source == "OBS"
        || c.rest.contains_key("obs")
        || crate::youtube_live::is(&c.login)
        || c.home() == "YouTube"
    {
        return None;
    }
    let kick = crate::kick::is(&c.login);
    let base = c
        .rest
        .get("source_offset")
        .and_then(Value::as_f64)
        .filter(|s| (0.0..=u32::MAX as f64).contains(s));
    // Twitch supplies the start on the broadcast clock. A clip replay from
    // the archive may start a full clip early. Prefer the actual VOD window
    // when both pieces of metadata exist. Never adjust by a guessed duration.
    let restored =
        c.source == "Эфир" && c.rest.get("chat_native_clip").and_then(Value::as_bool) == Some(true);
    if restored || (c.source == "Клип зрителей" && !c.slug.is_empty()) {
        let slug = c
            .slug
            .strip_prefix(crate::kick::CLIP_PREFIX)
            .unwrap_or(&c.slug);
        if (kick || slug != c.slug) && !slug.starts_with("clip_") {
            return None;
        }
        if slug.len() < 4 || !segment(slug, 160) {
            return None;
        }
        if !restored && !kick && slug == c.slug
            && let Some(base) = base
            && let Some(id) = recording_id(c, false).filter(|id| twitch_recording_id(id).is_some())
        {
            return Some(Source::Vod { id, base });
        }
        return Some(Source::Native(slug));
    }
    if c.source == "Эфир" {
        let start_ms = match c.rest.get("chat_start_ms") {
            Some(ms) => ms.as_i64()?,
            // Older automatic captures already stored the file start relative
            // to the broadcast, independently of the triggering event.
            None => c
                .broadcast_start()?
                .checked_mul(1000)?
                .checked_add((base? * 1000.).round() as i64)?,
        };
        let login = crate::kick::slug(&c.login)
            .trim()
            .trim_start_matches('@')
            .to_ascii_lowercase();
        if !(1_000_000_000_000..=253_402_300_799_999).contains(&start_ms) || !segment(&login, 40) {
            return None;
        }
        let channel = c
            .rest
            .get("chat_channel_id")
            .and_then(Value::as_str)
            .and_then(twitch_recording_id);
        return Some(Source::Live {
            login,
            kick,
            channel,
            start_ms,
        });
    }
    Some(Source::Vod { id: recording_id(c, kick)?, base: base? })
}

fn recording_id(c: &Clip, kick: bool) -> Option<String> {
    c.rest
        .get("recording_id")
        .and_then(Value::as_str)
        .filter(|_| !kick)
        .and_then(twitch_recording_id)
        .map(str::to_owned)
        .or_else(|| {
            c.rest
                .get("recording_url")
                .and_then(Value::as_str)
                .into_iter()
                .chain([c.url.as_str()])
                .find_map(|s| video_id(s, kick))
        })
}

/// This runs while drawing the editor. It never resolves a channel or contacts the API.
pub(crate) fn available(clip: &Clip) -> bool {
    source(clip).is_some()
}

fn check(cancel: &AtomicBool, deadline: Instant) -> Result<()> {
    if cancel.load(Ordering::Acquire) {
        Err(crate::t("Загрузка отменена").into())
    } else if Instant::now() >= deadline {
        Err(invalid())
    } else {
        Ok(())
    }
}

fn cooldown() -> std::sync::MutexGuard<'static, Option<Instant>> {
    RETRY_AFTER.lock().unwrap_or_else(|e| e.into_inner())
}

fn check_status(code: u16, retry_after: Option<&str>, until: &mut Option<Instant>) -> Result<()> {
    match code {
        200 => Ok(()),
        404 | 410 => Err(unavailable()),
        429 => {
            // Lurkology documents Retry-After in seconds. A new click must also
            // respect an earlier response, even if a second worker got a shorter wait.
            let seconds = retry_after
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(60)
                .max(1);
            let wait = Instant::now() + Duration::from_secs(u64::from(seconds));
            *until = (*until).max(Some(wait));
            Err(limited())
        }
        _ => Err(invalid()),
    }
}

pub(crate) fn fetch(
    clip: &Clip,
    start: f64,
    end: f64,
    cancel: &AtomicBool,
) -> Result<Vec<ChatLine>> {
    let deadline = Instant::now() + Duration::from_secs(22);
    check(cancel, deadline)?;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .http_status_as_error(false)
        .user_agent(concat!("FastClipper/", env!("CARGO_PKG_VERSION")))
        .timeout_connect(Some(Duration::from_secs(4)))
        .timeout_per_read(Some(Duration::from_secs(5)))
        .build()
        .into();
    let mut budget = MAX_TOTAL;
    let lines = load(clip, start, end, |path| {
        check(cancel, deadline)?;
        if cooldown().is_some_and(|until| until > Instant::now()) {
            return Err(limited());
        }
        if budget == 0 {
            return Err(dense());
        }
        let timeout = deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_secs(9));
        let mut response = agent
            .get(format!("{API}/{path}").as_str())
            .config()
            .timeout_global(Some(timeout))
            .build()
            .header("Accept", "application/json")
            .call()
            .map_err(|_| invalid())?;
        check_status(
            response.status().as_u16(),
            response
                .headers()
                .get("retry-after")
                .and_then(|h| h.to_str().ok()),
            &mut cooldown(),
        )?;
        let mut body = response.body_mut().as_reader();
        let data = read_page(&mut body, budget.min(MAX_PAGE), cancel, deadline)?;
        budget -= data.len();
        serde_json::from_slice(&data).map_err(|_| invalid())
    });
    check(cancel, deadline)?;
    lines
}

fn read_page(
    reader: &mut impl Read,
    max: usize,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<Vec<u8>> {
    let mut buf = [0; 16 * 1024];
    let mut bytes = Vec::new();
    loop {
        check(cancel, deadline)?;
        let n = reader.read(&mut buf).map_err(|_| invalid())?;
        if n == 0 {
            return Ok(bytes);
        }
        if n > max - bytes.len() {
            return Err(dense());
        }
        bytes.extend_from_slice(&buf[..n]);
    }
}

fn encoded(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

fn resolve(login: &str, kick: bool, get: &mut impl FnMut(&str) -> Result<Value>) -> Result<String> {
    let (path, key) = if kick {
        // Kick's user ID (used by 7TV) is different from the numeric archive channel ID.
        (format!("kick-chat/{login}"), "channelId")
    } else {
        (format!("search/channel?q={login}&platform=twitch"), "id")
    };
    let row = get(&path)?;
    if !row["login"]
        .as_str()
        .is_some_and(|s| s.eq_ignore_ascii_case(login))
        || (!kick && row["platform"] != "twitch")
    {
        return Err(unavailable());
    }
    if let Some(id) = row[key].as_u64().filter(|&id| id > 0) {
        return Ok(id.to_string());
    }
    row[key]
        .as_str()
        .and_then(twitch_recording_id)
        .map(str::to_owned)
        .ok_or_else(unavailable)
}

fn color(value: &str) -> Option<[u8; 3]> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

struct Selection {
    start: f64,
    end: f64,
    scanned: usize,
    ids: HashSet<String>,
    anonymous: HashMap<(String, String), f64>,
    lines: Vec<ChatLine>,
}

impl Selection {
    fn append(&mut self, messages: &[Value], shift: f64, start_ms: Option<i64>) -> Result<bool> {
        if messages.len() > MAX_MESSAGES - self.scanned {
            return Err(dense());
        }
        self.scanned += messages.len();
        let mut reached_end = false;
        for msg in messages {
            let Some(time) = msg["offset"].as_f64().map(|t| t + shift).or_else(|| {
                let origin = start_ms?;
                let stamp =
                    chrono::DateTime::parse_from_rfc3339(msg["timestamp"].as_str()?).ok()?;
                Some((stamp.timestamp_micros() - origin * 1000) as f64 / 1_000_000.)
            }) else {
                continue;
            };
            // Cancel floating-point noise from subtracting a long VOD's fractional origin.
            let at = (time * 1_000_000.).round() / 1_000_000.;
            if at >= self.end {
                reached_end = true;
                continue;
            }
            if at < self.start {
                continue;
            }
            let name = ["displayName", "username", "login"]
                .iter()
                .filter_map(|&key| msg[key].as_str())
                .find(|s| !s.trim().is_empty());
            let Some(line) = ChatLine::new(
                at,
                name.unwrap_or_default(),
                msg["text"].as_str().unwrap_or_default(),
                msg["tags"]["color"].as_str().and_then(color),
            ) else {
                continue;
            };
            if let Some(id) = msg["id"]
                .as_str()
                .filter(|id| !id.is_empty() && id.len() <= 256)
            {
                if !self.ids.insert(id.to_owned()) {
                    continue;
                }
            } else {
                let key = (line.author.to_ascii_lowercase(), line.text.clone());
                if self
                    .anonymous
                    .get(&key)
                    .is_some_and(|t| (at - t).abs() < 0.05)
                {
                    continue;
                }
                self.anonymous.insert(key, at);
            }
            self.lines.push(line);
        }
        Ok(reached_end)
    }

    fn finish(mut self) -> Vec<ChatLine> {
        self.lines.sort_by(|a, b| a.at.total_cmp(&b.at));
        let count = self.lines.len();
        if count > MAX_LINES {
            // Sample across the whole time range. Reserve the last message
            // even when a burst shares exactly the same timestamp.
            let first = self.lines[0].at;
            let step = (self.lines[count - 1].at - first) / (MAX_LINES - 1) as f64;
            let (mut seen, mut kept) = (0, 0);
            self.lines.retain(|line| {
                let keep = count - seen == MAX_LINES - kept
                    || (kept < MAX_LINES - 1 && line.at >= first + kept as f64 * step);
                seen += 1;
                kept += usize::from(keep);
                keep
            });
        }
        self.lines
    }

    fn vod(
        &mut self,
        id: &str,
        base: f64,
        mut get: impl FnMut(&str) -> Result<Value>,
    ) -> Result<()> {
        let mut requested = (base + self.start).floor();
        let mut query = format!("offset={requested}");
        let mut cursors = HashSet::new();
        for _ in 0..MAX_PAGES {
            let page = get(&format!("vods/{id}/chat?{query}"))?;
            let messages = match messages(&page) {
                Err(_) if page["source"] == "" && !self.lines.is_empty() => break,
                other => other?,
            };
            // VOD comments normally use VOD time. A replay relative to the requested
            // page starts near zero, outside even the documented <1 s page overlap.
            let relative = page["source"] != "twitch"
                && requested > 1.
                && messages
                    .iter()
                    .filter_map(|m| m["offset"].as_f64())
                    .all(|t| t <= 120.)
                && messages
                    .iter()
                    .filter_map(|m| m["offset"].as_f64())
                    .any(|t| t >= 0. && t < requested - 1.);
            let shift = if relative { requested - base } else { -base };
            if self.append(messages, shift, None)? {
                break;
            }
            let next = page["next"].as_f64();
            if next.is_some_and(|t| t >= base + self.end) {
                break;
            }
            if let Some(cursor) = page["cursor"].as_str().filter(|s| !s.is_empty()) {
                if cursor.len() > 4096 || !cursors.insert(cursor.to_owned()) {
                    break;
                }
                // A cursor can accompany a page-relative replay. Its next
                // page starts at the advertised VOD offset, not the first one.
                if relative && let Some(offset) = next.filter(|&t| t > requested) {
                    requested = offset;
                }
                query = format!("cursor={}", encoded(cursor));
            } else if let Some(offset) = next.filter(|&t| t > requested) {
                requested = offset;
                query = format!("offset={offset}");
            } else {
                break;
            }
        }
        Ok(())
    }
}

fn messages(page: &Value) -> Result<&[Value]> {
    if page["source"] == ""
        && page["messages"].as_array().is_none_or(Vec::is_empty)
        && !page["next"].is_number()
        && !page["cursor"].is_string()
    {
        return Err(unavailable());
    }
    page["messages"]
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(invalid)
}

fn load(
    clip: &Clip,
    start: f64,
    end: f64,
    mut get: impl FnMut(&str) -> Result<Value>,
) -> Result<Vec<ChatLine>> {
    if !start.is_finite() || !end.is_finite() || !(0.0..=u32::MAX as f64).contains(&start) {
        return Err(missing());
    }
    let mut end = end.min(start + WINDOW);
    if clip.duration.is_finite() && clip.duration > 0. {
        end = end.min(clip.duration);
    }
    if end <= start {
        return Err(missing());
    }
    let mut result = Selection {
        start,
        end,
        scanned: 0,
        ids: HashSet::new(),
        anonymous: HashMap::new(),
        lines: Vec::new(),
    };
    match source(clip).ok_or_else(missing)? {
        Source::Native(slug) => {
            let page = get(&format!("clips/{slug}/chat"))?;
            result.append(messages(&page)?, 0., None)?;
        }
        Source::Vod { id, base } => result.vod(&id, base, get)?,
        Source::Live {
            login,
            kick,
            channel,
            start_ms,
        } => {
            let channel = match channel {
                Some(id) => id.to_owned(),
                None => resolve(&login, kick, &mut get)?,
            };
            let platform = if kick { "kick" } else { "twitch" };
            let from_ms = (start * 1000.).floor() as i64;
            let from = from_ms as f64 / 1000.;
            let utc = chrono::DateTime::from_timestamp_millis(start_ms + from_ms)
                .ok_or_else(missing)?
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            // A fractional request rounded down to milliseconds can need the
            // 241st second to cover the end of our 240-second selection.
            let duration = (end - from).ceil().clamp(1., 300.);
            let page = get(&format!(
                "chat/range?channel={channel}&login={login}&start={}&duration={duration}&platform={platform}",
                encoded(&utc)
            ))?;
            // The server includes up to a minute before the request. Never expose it.
            result.append(messages(&page)?, from, Some(start_ms))?;
        }
    }
    Ok(result.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn clip(source: &str) -> Clip {
        Clip {
            source: source.into(),
            duration: 300.,
            ..Default::default()
        }
    }

    fn line(id: &str, t: f64) -> Value {
        json!({"id":id,"text":"  Клип!  ","displayName":"Guest","offset":t,"tags":{"color":"#Ab730f"}})
    }

    #[test]
    fn native_uses_clip_time_preserves_case_and_filters_preroll() {
        let mut c = clip("Клип зрителей");
        c.rest.insert("source_offset".into(), 98.into());
        for (slug, path) in [
            ("My-Clip_11", "clips/My-Clip_11/chat"),
            ("kick:clip_Xyz123", "clips/clip_Xyz123/chat"),
        ] {
            c.slug = slug.into();
            let lines = load(&c, 1., 5., |q| {
                assert_eq!(q, path);
                Ok(json!({"messages":[line("a",-1.),line("b",0.),line("c",4.9),line("d",1.),line("e",5.)]}))
            })
            .unwrap();
            assert_eq!(lines.len(), 2);
            assert_eq!((lines[0].at, lines[1].at), (1., 4.9));
            assert_eq!(lines[0].color, Some([171, 115, 15]));
            assert!(!lines[0].manual);
            assert_eq!(lines[0].text, "Клип!");
        }
        for bad in ["#abcdef0", "#zzzzzz", "#ööö", "0xFF00FF", "#FFF", ""] {
            assert_eq!(color(bad), None);
        }
    }

    #[test]
    fn twitch_viewer_replay_uses_the_broadcast_clock_when_available() {
        let mut c = clip("Клип зрителей");
        c.login = "streamer".into();
        c.slug = "ValidCase".into();
        c.duration = 7.4;
        c.rest.insert("recording_id".into(), "321".into());
        c.rest.insert("source_offset".into(), 9484.into());
        // A clip-end clock used by an archive would put these earlier
        // messages at t=0. Only use the published broadcast start.
        let rows = load(&c, 0., 7.4, |path| {
            assert_eq!(path, "vods/321/chat?offset=9484");
            Ok(json!({"source":"bestlogs","messages":[
                line("wrong",9476.61),line("a",9484.101),line("b",9491.399),line("after",9491.4)
            ]}))
        }).unwrap();
        assert_eq!(rows.iter().map(|r| r.at).collect::<Vec<_>>(), [0.101, 7.399]);
        c.rest.remove("recording_id");
        c.rest.insert("recording_url".into(), "https://www.twitch.tv/videos/321".into());
        let rows = load(&c, 1.5, 5., |path| {
            assert_eq!(path, "vods/321/chat?offset=9485");
            Ok(json!({"source":"twitch","messages":[line("old",9484.5),line("picked",9485.5)]}))
        }).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].at, 1.5);
        c.rest.remove("source_offset");
        assert!(matches!(source(&c), Some(Source::Native("ValidCase"))));
        c.rest.insert("source_offset".into(), 9484.into());
        c.login = "streamer@kick".into();
        c.slug = "kick:clip_Kick".into();
        assert!(matches!(source(&c), Some(Source::Native("clip_Kick"))));
        c.login = "streamer".into();
        c.slug = "ValidCase".into();
        c.source = "Эфир".into();
        c.rest.insert("chat_native_clip".into(), true.into());
        assert!(matches!(source(&c), Some(Source::Native("ValidCase"))));
    }

    #[test]
    fn vod_pages_use_file_start_not_trim_or_event_and_drop_overlap() {
        let mut c = clip("Запись стрима");
        c.rest.insert("recording_id".into(), "123456789".into());
        c.rest.insert("source_offset".into(), 602.5.into());
        c.rest.insert("moment_offset".into(), 634.into());
        let mut pages = 0;
        let lines = load(&c, 5., 190., |q| {
            pages += 1;
            match q {
                "vods/123456789/chat?offset=607" => {
                    Ok(json!({"messages":[line("0",607.4),line("a",607.5),line("b",726.8)],"next":727}))
                }
                "vods/123456789/chat?offset=727" => {
                    Ok(json!({"messages":[line("b",726.8),line("c",730.),line("d",792.5)],"next":847}))
                }
                _ => panic!("unexpected page {q}"),
            }
        })
        .unwrap();
        assert_eq!(pages, 2);
        assert_eq!(
            lines.iter().map(|l| l.at).collect::<Vec<_>>(),
            [5., 124.3, 127.5]
        );
    }

    #[test]
    fn vod_cursor_is_opaque_and_repeat_stops() {
        let mut c = clip("Полная запись");
        c.url = "https://www.twitch.tv/videos/123456?time=1".into();
        c.rest.insert("source_offset".into(), 0.into());
        let mut calls = 0;
        let rows = load(&c, 44., 48., |q| {
            calls += 1;
            if calls == 1 {
                assert_eq!(q, "vods/123456/chat?offset=44");
            } else {
                assert_eq!(q, "vods/123456/chat?cursor=abc%2B%2F%3D%26foo");
            }
            Ok(json!({"source":"twitch","messages":[line("a",45.)],"next":45.,"cursor":"abc+/=&foo"}))
        })
        .unwrap();
        assert_eq!((calls, rows.len()), (2, 1));
    }

    #[test]
    fn kick_vod_url_and_page_relative_offset() {
        let mut c = clip("Нарезка");
        c.url = "https://kick.com/guest/videos/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".into();
        c.rest.insert("source_offset".into(), 422.into());
        let lines = load(&c, 20., 38., |q| {
            assert_eq!(
                q,
                "vods/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee/chat?offset=442"
            );
            Ok(json!({"source":"bestlogs","messages":[line("a",2.),line("b",18.)]}))
        })
        .unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].at, 22.);
    }

    #[test]
    fn kick_relative_cursor_advances_the_page_origin() {
        let mut c = clip("Нарезка");
        c.url = "https://kick.com/guest/videos/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee".into();
        c.rest.insert("source_offset".into(), 422.into());
        let lines = load(&c, 20., 160., |q| {
            if q.ends_with("offset=442") {
                return Ok(json!({"source":"bestlogs","messages":[line("a",2.)],"next":562,"cursor":"more"}));
            }
            assert!(q.ends_with("cursor=more"));
            Ok(json!({"source":"bestlogs","messages":[line("b",2.)]}))
        }).unwrap();
        assert_eq!(lines.iter().map(|l| l.at).collect::<Vec<_>>(), [22., 142.]);
    }

    #[test]
    fn manual_range_is_clip_local_with_or_without_channel_id() {
        let mut c = clip("Эфир");
        c.login = "Guest".into();
        c.rest
            .insert("chat_start_ms".into(), 1_700_000_000_000_i64.into());
        c.rest.insert("chat_channel_id".into(), "112233".into());
        let lines = load(&c, 2.25, 300., |q| {
            assert_eq!(q,"chat/range?channel=112233&login=guest&start=2023-11-14T22%3A13%3A22.250Z&duration=240&platform=twitch");
            Ok(json!({"messages":[line("a",-0.1),line("b",1.5),line("c",240.)]}))
        }).unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].at, 3.75);
        c.rest.remove("chat_channel_id");
        c.login = "Guest@kick".into();
        let lines = load(&c, 0., 30., |q| {
            if q == "kick-chat/guest" {
                return Ok(json!({"login":"Guest","channelId":"100","userId":"999"}));
            }
            assert!(q.starts_with("chat/range?channel=100&login=guest&"));
            assert!(q.ends_with("&duration=30&platform=kick"));
            Ok(json!({"messages":[line("a",0.)]}))
        })
        .unwrap();
        assert_eq!(lines.len(), 1);
        assert!(
            resolve("guest", false, &mut |q| {
                assert_eq!(q, "search/channel?q=guest&platform=twitch");
                Ok(json!({"platform":"twitch","login":"somebody","id":"100"}))
            })
            .is_err()
        );
    }

    #[test]
    fn older_automatic_live_uses_window_start_and_keeps_fractional_tail() {
        let mut c = clip("Эфир");
        c.login = "Guest".into();
        c.rest
            .insert("broadcast_start".into(), 1_700_000_000_i64.into());
        c.rest.insert("source_offset".into(), 10.25.into());
        c.rest.insert("moment_offset".into(), 39.into());
        let lines = load(&c, 2.2505, 242.2505, |q| {
            if q.starts_with("search/") {
                return Ok(json!({"login":"guest","platform":"twitch","id":123}));
            }
            assert_eq!(q, "chat/range?channel=123&login=guest&start=2023-11-14T22%3A13%3A32.500Z&duration=241&platform=twitch");
            Ok(json!({"messages":[
                line("before",0.),
                line("a",20.794),
                {"displayName":"", "username":"Guest2", "offset":21.227, "text":"gg"},
                {"login":"Guest3", "timestamp":"2023-11-14T22:13:55.251Z", "text":"wow"},
                line("last",240.0004), line("after",240.0005)
            ]}))
        }).unwrap();
        assert_eq!(
            lines.iter().map(|l| l.at).collect::<Vec<_>>(),
            [23.044, 23.477, 25.001, 242.2504]
        );
        assert_eq!(
            (lines[1].author.as_str(), lines[2].author.as_str()),
            ("Guest2", "Guest3")
        );
        c.rest.insert("obs".into(), true.into());
        assert!(!available(&c));
        c.rest.remove("obs");
        c.rest.remove("source_offset");
        assert!(!available(&c));
    }

    #[test]
    fn busy_recording_samples_both_pages_and_the_last_second() {
        let mut c = clip("Запись стрима");
        c.rest.insert("recording_id".into(), "321".into());
        c.rest.insert("source_offset".into(), 500.into());
        let mut calls = 0;
        let lines = load(&c, 0., 120., |q| {
            let first = if calls == 0 { 500 } else { 560 };
            assert_eq!(q, format!("vods/321/chat?offset={first}"));
            calls += 1;
            let messages: Vec<_> = (0..600)
                .map(|i| line(&format!("{first}-{i}"), first as f64 + i as f64 / 10.))
                .collect();
            Ok(json!({"source":"twitch","next":first+60,"messages":messages}))
        })
        .unwrap();
        assert_eq!(calls, 2);
        assert_eq!(lines.len(), MAX_LINES);
        assert_eq!((lines[0].at, lines.last().unwrap().at), (0., 119.9));
        assert!(
            lines
                .windows(2)
                .all(|p| p[0].at < p[1].at && p[1].at - p[0].at < 0.5)
        );
    }

    #[test]
    fn blocklist_archives_stop_before_resolving_ids_but_saved_text_is_local() {
        let mut c = clip("Клип зрителей");
        c.login = "Other".into();
        c.slug = "ValidCase".into();
        let row = crate::chat_lines::ChatLine::new(1., "ENZZAI", "whylollycry", None).unwrap();
        c.rest.insert("chat_lines".into(), json!([row]));
        assert!(available(&c));
        c.url = "https://twitch.tv/ENZZAI/clip/ValidCase".into();
        assert!(!available(&c));
        c.url.clear();
        c.login = "Whylollycry@kick".into();
        c.slug = "kick:clip_12345678".into();
        assert!(!available(&c));
        assert_eq!(crate::chat_lines::local(&c), vec![row]);
        let mut archived = clip("Нарезка");
        archived.rest.insert("source_offset".into(), 0.into());
        archived.rest.insert("recording_url".into(), json!("https://kick.com/ENZZAI/videos/aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"));
        assert!(!available(&archived));
        assert!(load(&archived, 0., 10., |_| panic!("unexpected request")).is_err());
    }

    #[test]
    fn rejects_invalid_origin_or_range_before_any_request() {
        let mut c = clip("Клип зрителей");
        for bad in [
            "../bad",
            "abc?x=3",
            "kick:clip_a#b",
            "https://evil.invalid",
            "a%2fb",
        ] {
            c.slug = bad.into();
            assert!(!available(&c));
        }
        c.slug = "ValidCase".into();
        for (a, b) in [
            (-1., 1.),
            (f64::NAN, 1.),
            (0., f64::INFINITY),
            (33., 33.),
            (8., 6.),
        ] {
            assert!(load(&c, a, b, |_| panic!("network")).is_err());
        }
        c.login = "yt:abc".into();
        assert!(!available(&c));
        let mut c = clip("Запись стрима");
        c.url = "https://twitch.tv.evil.invalid/videos/123456".into();
        c.rest.insert("source_offset".into(), 20.into());
        assert!(!available(&c));
        c.source = "Эфир".into();
        c.login = "guest?channel=bad".into();
        c.rest
            .insert("chat_start_ms".into(), 1_700_000_000_000_i64.into());
        assert!(!available(&c));
    }

    #[test]
    fn empty_vod_page_can_be_followed_by_chat_and_a_fractional_end_is_exclusive() {
        let mut c = clip("Запись стрима");
        c.rest.insert("recording_id".into(), "321".into());
        c.rest.insert("source_offset".into(), 502.1.into());
        let lines = load(&c, 0., 120.3, |q| match q {
            "vods/321/chat?offset=502" => Ok(json!({"source":"","messages":[],"next":622})),
            "vods/321/chat?offset=622" => Ok(json!({"messages":[line("a",622.3),line("b",622.4)]})),
            _ => panic!("unexpected page {q}"),
        })
        .unwrap();
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].at, 120.2);
    }

    #[test]
    fn rate_limit_is_not_retried_or_shortened_and_redirects_are_errors() {
        let mut until = None;
        let now = Instant::now();
        assert_eq!(check_status(429, Some("90"), &mut until), Err(limited()));
        assert!(until.unwrap() >= now + Duration::from_secs(90));
        let first = until;
        assert_eq!(check_status(429, Some("1"), &mut until), Err(limited()));
        assert_eq!(until, first);
        assert_eq!(check_status(404, None, &mut until), Err(unavailable()));
        assert_eq!(check_status(302, None, &mut until), Err(invalid()));
        assert_eq!(check_status(200, None, &mut until), Ok(()));
    }

    #[test]
    fn cancellation_size_and_count_are_bounded() {
        let mut c = clip("Клип зрителей");
        c.slug = "Example".into();
        let cancel = AtomicBool::new(true);
        assert!(fetch(&c, 0., 1., &cancel).is_err());
        let deadline = Instant::now() + Duration::from_secs(5);
        assert!(read_page(&mut &b"abcd"[..], 4, &cancel, deadline).is_err());
        cancel.store(false, Ordering::Release);
        assert!(read_page(&mut &b"abcd"[..], 3, &cancel, deadline).is_err());
        assert_eq!(
            read_page(&mut &b"abcd"[..], 4, &cancel, deadline).unwrap(),
            b"abcd"
        );
        let lines = load(&c, 0., 30., |_| {
            Ok(json!({"messages":(0..405).map(|i| line(&i.to_string(),1.)).collect::<Vec<_>>()}))
        })
        .unwrap();
        assert_eq!(lines.len(), MAX_LINES);
        let overflow = load(&c, 0., 30., |_| {
            Ok(json!({"messages":vec![Value::Null; MAX_MESSAGES + 1]}))
        });
        assert_eq!(overflow, Err(dense()));
    }
}
