//! Network sources only. A local file, a title, a clip creator and a chat
//! author do not identify the channel which broadcast a video.
use serde_json::Value;
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};
use url::Url;

const HANDLES: &[&str] = &["whylollycry", "enzzai"];
const ERROR: &str = "Не удалось открыть канал.";

// A saved YouTube stream or channel ID may be resolved only at first
// connection. Keep that result in memory so idle polling does not retry it.
static UNAVAILABLE: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

pub(crate) fn remember_youtube_id(key: &str) {
    if key
        .strip_prefix("yt:")
        .is_some_and(|id| !id.starts_with('@') && matches!(id.len(), 11 | 24))
    {
        UNAVAILABLE.lock().unwrap().insert(key.to_owned());
    }
}

pub(crate) fn message() -> &'static str {
    crate::t(ERROR)
}

pub(crate) fn is_error(reason: &str) -> bool {
    reason == ERROR || reason == crate::i18n::english_label(ERROR)
}

fn handle(name: &str) -> bool {
    let name = name.trim().trim_start_matches('@');
    HANDLES.iter().any(|nick| name.eq_ignore_ascii_case(nick))
}

/// Stored keys are bare logins, login@kick, kick:login:uuid, yt:@handle
/// or opaque YouTube IDs. An 11-character video ID is never a handle.
pub(crate) fn blocked(key: &str) -> bool {
    let key = key.trim();
    if key.contains('/') {
        return web(key).is_some_and(|(_, url)| blocked_url(&url));
    }
    if let Some(id) = key.strip_prefix("yt:") {
        return if id.starts_with('@') {
            handle(id)
        } else {
            UNAVAILABLE.lock().unwrap().contains(key)
        };
    }
    if let Some(id) = key.strip_prefix(crate::kick::CLIP_PREFIX) {
        return id.split_once(':').is_some_and(|(slug, _)| handle(slug));
    }
    let name = key.strip_suffix(crate::kick::SUFFIX).unwrap_or(key);
    handle(name)
}

pub(crate) fn check(key: &str) -> Result<(), String> {
    if blocked(key) {
        Err(message().into())
    } else {
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Site {
    Twitch,
    Kick,
    YouTube,
}

fn web(input: &str) -> Option<(Site, Url)> {
    let url = if input.contains("://") {
        Url::parse(input).ok()?
    } else {
        Url::parse(&format!("https://{input}")).ok()?
    };
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.trim_end_matches('.');
    let domain = |s: &str| host == s || host.strip_suffix(s).is_some_and(|p| p.ends_with('.'));
    let site = if domain("twitch.tv") {
        Site::Twitch
    } else if domain("kick.com") {
        Site::Kick
    } else if domain("youtube.com") || domain("youtube-nocookie.com") || domain("youtu.be") {
        Site::YouTube
    } else {
        return None;
    };
    Some((site, url))
}

fn profile_name(url: &Url) -> Option<String> {
    let mut parts = url.path().trim_matches('/').split('/');
    let first = crate::youtube_live::decode_path(parts.next()?)?;
    match first.as_str() {
        "c" | "user" => crate::youtube_live::decode_path(parts.next()?),
        _ => first.starts_with('@').then_some(first),
    }
}

fn blocked_url(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default().trim_end_matches('.');
    let mut segments = url.path().trim_matches('/').split('/');
    let first = segments.next().unwrap_or_default();
    let name = |s: &str| crate::youtube_live::decode_path(s).is_some_and(|s| handle(&s));
    match host {
        "twitch.tv" | "www.twitch.tv" | "m.twitch.tv" | "kick.com" | "www.kick.com"
        | "m.kick.com" => {
            if first == "popout" || first == "embed" {
                segments.next().is_some_and(name)
            } else {
                name(first)
            }
        }
        "player.twitch.tv" => url
            .query_pairs()
            .any(|(key, value)| key == "channel" && handle(&value)),
        "clips.twitch.tv" | "youtu.be" | "www.youtu.be" => false,
        _ => profile_name(url).is_some_and(|nick| handle(&nick)),
    }
}

/// Resolve the handle before falling back to a display name. Channel URLs
/// with UC... IDs and watch URLs carry no handle information.
pub(crate) fn youtube_owner<'a>(urls: impl IntoIterator<Item = &'a str>, fallback: &str) -> bool {
    let mut identified = false;
    for link in urls {
        let Some((Site::YouTube, url)) = web(link) else {
            continue;
        };
        if let Some(s) = profile_name(&url) {
            if handle(&s) {
                return true;
            }
            identified = true;
        }
    }
    !identified && handle(fallback)
}

/// yt-dlp returns flat search entries as well as complete video metadata.
pub(crate) fn youtube_entry(item: &Value) -> bool {
    let text = |k: &str| item[k].as_str().unwrap_or_default();
    let id = text("uploader_id");
    if handle(id) {
        return true;
    }
    let author = if text("channel").is_empty() {
        text("uploader")
    } else {
        text("channel")
    };
    youtube_owner(
        [text("uploader_url"), text("channel_url")],
        if id.starts_with('@') { "" } else { author },
    )
}

/// Handle URL imports that bypass the native player, including range
/// downloads from history. yt-dlp evaluates the filter after resolving the
/// owner, before opening a media stream. Exit 101 is a rejected entry.
pub(crate) fn download_filters(input: &str) -> Result<Vec<String>, String> {
    let Some((site, url)) = web(input) else {
        return Ok(Vec::new());
    };
    if blocked_url(&url) {
        return Err(message().into());
    }
    let names = HANDLES
        .iter()
        .map(|name| regex::escape(name))
        .collect::<Vec<_>>()
        .join("|");
    let exact = |field: &str| format!(r#"{field} !~=? "(?i)^@?(?:{names})$""#);
    let is_clip = url.host_str() == Some("clips.twitch.tv")
        || url
            .path()
            .split('/')
            .any(|s| matches!(s, "clip" | "clips") || s.starts_with("clip_"))
        || url
            .query_pairs()
            .any(|(k, _)| k == "clip" || k == "clip_id");
    if site == Site::YouTube {
        let base = "(?i)^https?://(?:[a-z0-9-]+[.])*youtube[.]com/(?:@|user/|c/)";
        let profile = |field: &str| format!(r#"{field} !~=? "{base}(?:{names})(?:[/?#]|$)""#);
        let owner = [
            exact("uploader_id"),
            profile("uploader_url"),
            profile("channel_url"),
        ]
        .join(" & ");
        // Repeated filters are alternatives. Only use the name if the
        // response has no handle. Do not reject an unrelated namesake.
        return Ok(vec![
            format!(r#"{owner} & uploader_id ~= "^@.+""#),
            format!(r#"{owner} & uploader_url ~= "{base}.+""#),
            format!(r#"{owner} & channel_url ~= "{base}.+""#),
            format!("{owner} & {} & {}", exact("channel"), exact("uploader")),
        ]);
    }
    let fields = if is_clip {
        // For a viewer clip, uploader is the viewer, not the broadcaster.
        vec![exact("channel"), exact("channel_id")]
    } else {
        vec![
            exact("channel"),
            exact("channel_id"),
            exact("uploader"),
            exact("uploader_id"),
        ]
    };
    Ok(vec![fields.join(" & ")])
}

#[cfg(test)]
mod tests;
