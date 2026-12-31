use crate::twitch::{UserInfo, R};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

const PREFIX: &str = "yt:";
const HOME: &str = "https://www.youtube.com";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);
const STATUS_TTL: Duration = Duration::from_secs(5);

pub fn is(login: &str) -> bool {
    login.starts_with(PREFIX)
}

/// Stored YouTube identifiers remain valid metadata, even in publishing builds.
pub(crate) fn can_watch(login: &str) -> bool {
    !cfg!(fc_creator) || !is(login)
}

pub(crate) fn import_disabled() -> &'static str {
    crate::t("Импорт с YouTube недоступен. Открой видео с компьютера.")
}

pub fn slug(login: &str) -> &str {
    login.strip_prefix(PREFIX).unwrap_or(login).trim_start_matches('@')
}

pub fn show(login: &str) -> String {
    format!("{} · YouTube", slug(login))
}

fn id_chars(value: &str) -> bool {
    value.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn video_id(value: &str) -> bool {
    value.len() == 11 && id_chars(value)
}

fn channel_id(value: &str) -> bool {
    value.len() == 24 && value.starts_with("UC") && id_chars(value)
}

fn handle(value: &str) -> bool {
    value.strip_prefix('@').is_some_and(|handle| {
        (3..=30).contains(&handle.chars().count())
            && handle.chars().all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
    })
}

fn decode_path(value: &str) -> Option<String> {
    let mut bytes = value.bytes();
    let mut decoded = Vec::with_capacity(value.len());
    while let Some(c) = bytes.next() {
        let c = if c == b'%' {
            let high = char::from(bytes.next()?).to_digit(16)?;
            let low = char::from(bytes.next()?).to_digit(16)?;
            (high * 16 + low) as u8
        } else {
            c
        };
        decoded.push(c);
    }
    String::from_utf8(decoded).ok()
}

pub fn parse_login(text: &str) -> Option<String> {
    let text = text.trim();
    if let Some(target) = text.strip_prefix(PREFIX) {
        return (handle(target) || channel_id(target) || video_id(target)).then(|| text.to_string());
    }
    let text = text.strip_prefix("https://").or_else(|| text.strip_prefix("http://")).unwrap_or(text);
    let (host, rest) = text.split_once('/')?;
    let rest = rest.split('#').next()?;
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut segments = path.trim_end_matches('/').split('/');
    let first = segments.next()?;
    let host = host.to_ascii_lowercase();
    let target = match host.as_str() {
        "youtu.be" if video_id(first) && segments.next().is_none() => first.to_string(),
        "youtube.com" | "www.youtube.com" | "m.youtube.com" => {
            match first {
                "watch" if segments.next().is_none() => query.split('&')
                    .find_map(|pair| pair.strip_prefix("v=").filter(|id| video_id(id)))?.to_string(),
                "live" => segments.next().filter(|id| video_id(id) && segments.next().is_none())?.to_string(),
                "channel" => segments.next().filter(|id| channel_id(id))?.to_string(),
                _ => {
                    let first = decode_path(first)?;
                    if !handle(&first) { return None; }
                    first
                }
            }
        }
        _ => return None,
    };
    Some(format!("{PREFIX}{target}"))
}

pub fn channel_url(login: &str) -> String {
    let target = login.strip_prefix(PREFIX).unwrap_or_default();
    if video_id(target) {
        format!("{HOME}/watch?v={target}")
    } else if channel_id(target) {
        format!("{HOME}/channel/{target}")
    } else if handle(target) {
        let encoded = crate::twitch::query(&[("h", target.trim_start_matches('@'))]);
        format!("{HOME}/@{}", encoded.trim_start_matches("h="))
    } else {
        HOME.to_string()
    }
}

fn live_page(login: &str) -> String {
    let page = channel_url(login);
    if video_id(slug(login)) && !login.starts_with("yt:@") { page } else { format!("{page}/live") }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(REQUEST_TIMEOUT))
        .http_status_as_error(false)
        .user_agent(crate::twitch::UA)
        .build().into()
}

fn get_page(agent: &ureq::Agent, url: &str) -> R<Option<String>> {
    let mut response = agent.get(url).header("Accept-Language", "en-US,en;q=0.9").call()
        .map_err(|_| crate::t("Не удалось подключиться к YouTube").to_string())?;
    match response.status().as_u16() {
        200 => {
            let text = response.body_mut().with_config().limit(8 * 1024 * 1024).read_to_string()
                .map_err(|_| crate::t("Не удалось прочитать ответ YouTube").to_string())?;
            if text.contains("action=\"https://consent.youtube.com/") {
                return Err(crate::t("YouTube запросил подтверждение доступа в браузере").into());
            }
            Ok(Some(text))
        }
        404 | 410 => Ok(None),
        401 | 403 => Err(crate::t("Доступ к публичной странице YouTube отклонён").into()),
        code => Err(crate::tf!("Запрос к YouTube завершился ошибкой ({code})")),
    }
}

fn script_json<T: for<'a> Deserialize<'a>>(page: &str, marker: &str) -> Option<T> {
    page.match_indices(marker).find_map(|(offset, _)| {
        let rest = page[offset + marker.len()..].trim_start();
        let mut deserializer = serde_json::Deserializer::from_str(rest);
        T::deserialize(&mut deserializer).ok()
    })
}

fn initial_json(page: &str, name: &str) -> Option<Value> {
    [
        format!("{name} ="),
        format!("window[\"{name}\"] ="),
        format!("window['{name}'] ="),
    ].iter().find_map(|marker| script_json(page, marker))
}
fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().filter(|text| !text.is_empty())
}

fn start_timestamp(value: &Value) -> Option<u64> {
    let timestamp = value.as_str()?;
    chrono::DateTime::parse_from_rfc3339(timestamp).ok()?.timestamp().try_into().ok()
}

#[derive(Clone)]
struct Status {
    user: UserInfo,
    start: Option<u64>,
    hls: Option<String>,
}

fn read_status(login: &str, page: &str) -> R<Option<Status>> {
    let player: Option<Value> = initial_json(page, "ytInitialPlayerResponse");
    let Some(player) = player else {
        if let Some(data) = initial_json(page, "ytInitialData")
            && let Some(name) = data.pointer("/metadata/channelMetadataRenderer/title").and_then(nonempty) {
            return Ok(Some(Status {
                user: UserInfo { login: login.into(), name: name.into(), ..Default::default() },
                start: None,
                hls: None,
            }));
            }
        return Err(crate::t("YouTube не вернул статус общедоступного эфира").into());
    };

    let status = player["playabilityStatus"]["status"].as_str().unwrap_or_default();
    match status {
        "OK" | "LIVE_STREAM_OFFLINE" => {}
        "LOGIN_REQUIRED" | "AGE_CHECK_REQUIRED" | "CONTENT_CHECK_REQUIRED" => {
            return Err(crate::t("Для просмотра этого эфира YouTube требуется вход или подтверждение").into());
        }
        "UNPLAYABLE" | "ERROR" => return Err(crate::t("Эфир недоступен на YouTube").into()),
        _ => return Err(crate::t("YouTube вернул неизвестный статус эфира").into()),
    }

    let details = &player["videoDetails"];
    let renderer = &player["microformat"]["playerMicroformatRenderer"];
    let broadcast = &renderer["liveBroadcastDetails"];
    let hls = player["streamingData"]["hlsManifestUrl"].as_str()
        .and_then(media_uri).map(|uri| uri.to_string());
    let live = status == "OK"
        && (broadcast["isLiveNow"].as_bool() == Some(true)
            || details["isLive"].as_bool() == Some(true)
            || (details["isLiveContent"].as_bool() == Some(true)
                && broadcast["endTimestamp"].is_null() && hls.is_some()));
    let name = nonempty(&details["author"])
        .or_else(|| nonempty(&renderer["ownerChannelName"]))
        .unwrap_or_else(|| slug(login));
    let id = nonempty(&details["videoId"]).filter(|id| video_id(id)).unwrap_or_default();

    Ok(Some(Status {
        user: UserInfo {
            started_at: start_timestamp(&broadcast["startTimestamp"]),
            id: id.into(),
            login: login.into(),
            name: name.into(),
            live,
            title: nonempty(&details["title"]).unwrap_or_default().into(),
            viewers: details["viewCount"].as_str().and_then(|v| v.parse().ok()).unwrap_or_default(),
            game: nonempty(&renderer["category"]).unwrap_or_default().into(),
        },
        start: start_timestamp(&broadcast["startTimestamp"]),
        hls,
    }))
}

fn status(login: &str) -> R<Option<Status>> {
    // All live reads, including HLS, the yt-dlp fallback and chat, start here.
    if cfg!(fc_creator) { return Err(import_disabled().into()); }
    static CACHE: LazyLock<Mutex<HashMap<String, (Instant, Status)>>> = LazyLock::new(Default::default);
    let login = parse_login(login).ok_or(crate::t("Некорректная ссылка на канал или эфир YouTube"))?;
    {
        let cache = CACHE.lock().unwrap();
        if let Some((updated, value)) = cache.get(&login)
            && updated.elapsed() < STATUS_TTL {
            return Ok(Some(value.clone()));
            }
    }
    let Some(page) = get_page(&agent(), &live_page(&login))? else { return Ok(None); };
    let value = read_status(&login, &page)?;
    if let Some(value) = &value {
        let mut cache = CACHE.lock().unwrap();
        cache.retain(|_, (updated, _)| updated.elapsed() < STATUS_TTL);
        cache.insert(login, (Instant::now(), value.clone()));
    }
    Ok(value)
}

pub fn user_info(login: &str) -> R<Option<UserInfo>> {
    Ok(status(login)?.map(|status| status.user))
}

pub fn stream_start(login: &str) -> R<Option<u64>> {
    Ok(status(login)?.and_then(|status| status.start))
}

fn media_uri(value: &str) -> Option<ureq::http::Uri> {
    let uri = value.parse::<ureq::http::Uri>().ok()?;
    let host = uri.host()?.to_ascii_lowercase();
    (uri.scheme_str() == Some("https") && (host == "googlevideo.com" || host.ends_with(".googlevideo.com")))
        .then_some(uri)
}

#[derive(Default)]
struct Stream {
    video: Option<String>,
    audio: Option<String>,
    height: u32,
}

fn select_height(streams: Vec<Stream>, max_h: u32) -> Option<Stream> {
    let max_h = if max_h == 0 { u32::MAX } else { max_h };
    streams.into_iter().max_by_key(|s| {
        if s.height <= max_h { (true, s.height) } else { (false, u32::MAX - s.height) }
    })
}

pub(crate) fn attributes(mut line: &str) -> impl Iterator<Item = (&str, &str)> {
    std::iter::from_fn(move || {
        let (key, value) = line.split_once('=')?;
        let (value, rest) = if let Some(quoted) = value.strip_prefix('"') {
            let (value, rest) = quoted.split_once('"')?;
            (value, rest.trim_start_matches(','))
        } else {
            value.split_once(',').unwrap_or((value, ""))
        };
        line = rest;
        Some((key, value))
    })
}

fn hls_choice(playlist: &str, max_h: u32) -> Option<Stream> {
    let mut streams = Vec::new();
    let mut audio = HashMap::new();
    for line in playlist.lines().filter_map(|line| line.strip_prefix("#EXT-X-MEDIA:")) {
        let attrs: HashMap<_, _> = attributes(line).collect();
        if attrs.get("TYPE") == Some(&"AUDIO")
            && let (Some(group), Some(uri)) = (attrs.get("GROUP-ID"), attrs.get("URI").and_then(|v| media_uri(v))) {
            if attrs.get("DEFAULT") == Some(&"YES") {
                audio.insert(*group, uri.to_string());
            } else {
                audio.entry(*group).or_insert_with(|| uri.to_string());
            }
            }
    }
    let mut variant = None;
    for line in playlist.lines().map(str::trim).filter(|line| !line.is_empty()) {
        if let Some(info) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            variant = Some(info);
        } else if !line.starts_with('#') {
            let Some(info) = variant.take() else { continue; };
            let Some(uri) = media_uri(line) else { continue; };
            let attrs: HashMap<_, _> = attributes(info).collect();
            let height = attrs.get("RESOLUTION").and_then(|r| r.split_once('x'))
                .and_then(|(_, h)| h.parse::<u32>().ok()).unwrap_or_default();
            if height == 0 { continue; }
            let separate = attrs.get("AUDIO").and_then(|group| audio.get(group)).cloned();
            streams.push(Stream { video: Some(uri.to_string()), audio: separate, height });
        }
    }
    select_height(streams, max_h)
}

fn ytdlp_streams(page: &str, max_h: u32) -> R<Option<Stream>> {
    // The usual public watch page is already verified. Only use the existing
    // extractor as a fallback for streams using a different HLS response layout.
    let binary = crate::extra::ensure_ytdlp(&|_| {})?;
    let mut command = Command::new(binary);
    crate::ff::hide(&mut command);
    let mut child = crate::ff::spawn_owned(command.args([
        "--ignore-config", "--no-cache-dir", "--no-plugin-dirs", "--no-playlist",
        "--simulate", "--dump-single-json", "--socket-timeout", "6",
        "--retries", "0", "--extractor-retries", "0", "--", page
    ]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()))
        .map_err(|_| crate::t("Не удалось запустить yt-dlp для просмотра эфира").to_string())?;
    let stdout = child.stdout.take().ok_or(crate::t("Не удалось прочитать ответ yt-dlp"))?;
    let reader = std::thread::spawn(move || {
        let mut output = Vec::new();
        stdout.take(8 * 1024 * 1024).read_to_end(&mut output).map(|_| output)
    });
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(exit)) if exit.success() => break,
            Ok(Some(_)) => return Ok(None),
            Ok(None) if started.elapsed() < Duration::from_secs(18) => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(crate::t("Истекло время ожидания плейлиста YouTube").into());
            }
        }
    }
    let output = reader.join().map_err(|_| crate::t("Не удалось прочитать ответ yt-dlp"))?
        .map_err(|_| crate::t("Не удалось прочитать ответ yt-dlp"))?;
    let value: Value = serde_json::from_slice(&output).map_err(|_| crate::t("yt-dlp вернул неожиданный ответ"))?;
    Ok(choose_formats(&value, max_h))
}

fn choose_formats(value: &Value, max_h: u32) -> Option<Stream> {
    if value["live_status"].as_str() != Some("is_live") { return None; }
    let formats = value["formats"].as_array()?;
    let public_hls = |f: &Value| {
        if !matches!(f["protocol"].as_str(), Some("m3u8" | "m3u8_native")) || f["has_drm"].as_bool() == Some(true) {
            return None;
        }
        f["url"].as_str().and_then(media_uri).map(|uri| uri.to_string())
    };
    let audio = formats.iter().rev()
        .filter(|f| f["vcodec"].as_str() == Some("none") && f["acodec"].as_str() != Some("none"))
        .find_map(public_hls);
    let streams = formats.iter().filter_map(|f| {
        let height = f["height"].as_u64().and_then(|v| u32::try_from(v).ok())?;
        let video = if height > 0 { public_hls(f)? } else { return None; };
        let attached = nonempty(&f["acodec"]).is_some_and(|c| c != "none");
        let separate = if attached { None } else { Some(audio.clone()?) };
        Some(Stream { video: Some(video), audio: separate, height })
    }).collect();
    select_height(streams, max_h)
}

pub fn live_urls(login: &str, max_h: u32) -> R<(Option<String>, Option<String>)> {
    let status = status(login)?.ok_or(crate::t("Эфир YouTube не найден"))?;
    if !status.user.live { return Err(crate::t("Эфир YouTube сейчас не идёт").into()); }
    if let Some(master) = status.hls.as_deref()
        && let Some(playlist) = get_page(&agent(), master)? {
        if let Some(chosen) = hls_choice(&playlist, max_h) {
            return Ok((chosen.video, chosen.audio));
        }
        if playlist.starts_with("#EXTM3U") {
            return Ok((Some(master.to_string()), None));
        }
        }
    let link = if video_id(&status.user.id) {
        format!("{HOME}/watch?v={}", status.user.id)
    } else {
        live_page(login)
    };
    let selected = ytdlp_streams(&link, max_h)?.ok_or(crate::t("YouTube не предоставил публичный HLS-поток для записи"))?;
    Ok((selected.video, selected.audio))
}


fn initial_chat(page: &str) -> R<Option<(String, Value, Option<String>)>> {
    let Some(data) = initial_json(page, "ytInitialData") else {
        return Err(crate::t("YouTube не предоставил общедоступный чат").into());
    };
    let renderer = data.pointer("/contents/liveChatRenderer").unwrap_or(&Value::Null);
    if !renderer.is_object() { return Ok(None); }
    let live_tab = renderer.pointer("/header/liveChatHeaderRenderer/viewSelector/sortFilterSubMenuRenderer/subMenuItems")
        .and_then(Value::as_array).and_then(|tabs| tabs.iter().find(|tab| tab["title"] == "Live chat"))
        .and_then(|tab| tab.pointer("/continuation/reloadContinuationData/continuation")).and_then(nonempty);
    let Some(token) = live_tab.or_else(|| chat_cursor(renderer).map(|(token, _)| token)) else {
        return Ok(None);
    };
    let context = script_json::<Value>(page, "\"INNERTUBE_CONTEXT\":")
        .filter(|context| context["client"].is_object()).ok_or(crate::t("YouTube не предоставил данные публичного чата"))?;
    let key = script_json::<String>(page, "\"INNERTUBE_API_KEY\":");
    Ok(Some((token.to_string(), context, key)))
}

fn chat_cursor(renderer: &Value) -> Option<(&str, u64)> {
    let continuations = renderer["continuations"].as_array()?;
    continuations.iter().find_map(|value| {
        ["timedContinuationData", "invalidationContinuationData", "reloadContinuationData"]
            .iter().find_map(|key| {
                let data = &value[*key];
                let token = nonempty(&data["continuation"])?;
                let millis = data["timeoutMs"].as_u64().unwrap_or(1_000).clamp(1_000, 30_000);
                Some((token, millis))
            })
    })
}

fn chat_message(action: &Value) -> Option<(&str, &str, String, bool)> {
    let item = action.pointer("/addChatItemAction/item")?;
    let row = item.get("liveChatTextMessageRenderer")
        .or_else(|| item.get("liveChatPaidMessageRenderer"))
        .or_else(|| item.get("liveChatMembershipItemRenderer"))?;
    let id = nonempty(&row["id"])?;
    // Public display names are mutable and may be shared by unrelated accounts.
    // Keep anonymous messages for activity but don't let a display name cast a vote.
    let author = nonempty(&row["authorExternalChannelId"]).unwrap_or_default();
    let message: String = row["message"]["runs"].as_array()?.iter()
        .filter_map(|run| run["text"].as_str().or_else(|| run.pointer("/emoji/shortcuts/0").and_then(Value::as_str)))
        .collect();
    let moderator=row["authorBadges"].as_array().is_some_and(|badges| badges.iter().any(|badge|{
        matches!(badge.pointer("/liveChatAuthorBadgeRenderer/icon/iconType").and_then(Value::as_str),
            Some("MODERATOR"|"OWNER"))
    }));
    (!message.trim().is_empty()).then_some((id, author, message, moderator))
}

fn wait_chat(stop: &AtomicBool, millis: u64) {
    let until = Instant::now() + Duration::from_millis(millis);
    while !stop.load(Ordering::Relaxed) {
        let delay = until.saturating_duration_since(Instant::now());
        if delay.is_zero() { break; }
        std::thread::sleep(delay.min(Duration::from_millis(100)));
    }
}

pub fn public_chat(login: &str, stop: &AtomicBool, on_message: impl Fn(&str, &str, bool)) -> R<()> {
    if stop.load(Ordering::Relaxed) { return Ok(()); }
    let Some(status) = status(login)? else { return Ok(()); };
    if !status.user.live || !video_id(&status.user.id) || stop.load(Ordering::Relaxed) { return Ok(()); }
    let agent = agent();
    let Some(page) = get_page(&agent, &format!("{HOME}/live_chat?v={}&hl=en", status.user.id))?
    else { return Ok(()); };
    let Some((mut token, context, key)) = initial_chat(&page)? else { return Ok(()); };
    let mut endpoint = format!("{HOME}/youtubei/v1/live_chat/get_live_chat?prettyPrint=false");
    if let Some(key) = key.filter(|value| id_chars(value)) {
        endpoint.push_str("&key=");
        endpoint.push_str(&key);
    }

    let mut seen = HashSet::new();
    let mut order = VecDeque::new();
    let mut skip_history = true;
    while !stop.load(Ordering::Relaxed) {
        let mut response = agent.post(&endpoint)
            .header("Origin", HOME)
            .send_json(json!({"context": &context, "continuation": &token}))
            .map_err(|_| crate::t("Потеряно соединение с чатом YouTube").to_string())?;
        match response.status().as_u16() {
            200 => {}
            404 | 410 => return Ok(()),
            401 | 403 => return Err(crate::t("Доступ к публичному чату YouTube отклонён").into()),
            code => return Err(crate::tf!("Запрос к чату YouTube завершился ошибкой ({code})")),
        }
        let data = response.body_mut().read_json::<Value>()
            .map_err(|_| crate::t("YouTube вернул неожиданный ответ чата").to_string())?;
        let Some(chat) = data.pointer("/continuationContents/liveChatContinuation") else {
            if let Some(error) = data.get("error") {
                return Err(crate::tf!("YouTube сообщил об ошибке чата ({})", error["code"].as_u64().unwrap_or_default()));
            }
            return Ok(());
        };
        if let Some(actions) = chat["actions"].as_array() {
            for (id, author, message, moderator) in actions.iter().filter_map(chat_message) {
                if stop.load(Ordering::Relaxed) { return Ok(()); }
                if !seen.insert(id.to_string()) { continue; }
                order.push_back(id.to_string());
                if !skip_history { on_message(author, &message, moderator); }
                if order.len() > 2_048
                    && let Some(old) = order.pop_front() { seen.remove(&old); }
            }
        }
        skip_history = false;
        let Some((next, timeout)) = chat_cursor(chat) else { return Ok(()); };
        token = next.to_string();
        wait_chat(stop, timeout);
    }
    Ok(())
}

pub fn live_chat(login: String, stop: Arc<AtomicBool>, on_message: impl Fn(&str, &str, bool) + Send + 'static) {
    if cfg!(fc_creator) { return; }
    std::thread::spawn(move || {
        // A temporary network error shouldn't disable chat for the remainder of an active stream.
        // Leave the loop after normal completion or an access restriction.
        while !stop.load(Ordering::Relaxed) {
            match public_chat(&login, &stop, &on_message) {
                Err(error) if error == "Потеряно соединение с чатом YouTube"
                    || error == "Не удалось подключиться к YouTube" => wait_chat(&stop, 5_000),
                _ => break,
            }
        }
    });
}

#[cfg(test)]
pub(crate) fn assert_public_sample(video: &str, audio: Option<&str>) {
    let mut args = vec!["-nostdin", "-rw_timeout", "8000000", "-user_agent", crate::twitch::UA, "-i", video];
    let audio_map = if let Some(audio) = audio {
        args.extend(["-rw_timeout", "8000000", "-user_agent", crate::twitch::UA, "-i", audio]);
        "1:a:0"
    } else {
        "0:a:0"
    };
    args.extend([
        "-map", "0:v:0", "-map", audio_map, "-c", "copy", "-t", "4",
        "-abort_on", "empty_output_stream", "-f", "null", "-", "-progress", "pipe:2",
    ]);
    let result = crate::ff::run_stoppable(&args, &AtomicBool::new(false), Duration::from_secs(30));
    assert!(result.status.success(), "ffmpeg не получил видео и звук публичного потока");
    let completed = String::from_utf8_lossy(&result.stderr).lines()
        .filter_map(|line| line.strip_prefix("out_time_us="))
        .filter_map(|value| value.parse::<u64>().ok())
        .any(|micros| micros >= 3_000_000);
    assert!(completed, "ffmpeg получил меньше трёх секунд публичного потока");
}
#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "AbCd0123456";

    #[cfg(fc_creator)]
    #[test]
    fn creator_blocks_all_live_entry_points_and_preserves_channel_ids() {
        let login = "yt:@Example";
        assert!(is(login));
        assert!(!can_watch(login));
        assert!(can_watch("example") && can_watch("example@kick"));
        assert_eq!(user_info(login).unwrap_err(), import_disabled());
        assert_eq!(stream_start(login).unwrap_err(), import_disabled());
        assert_eq!(live_urls(login, 720).unwrap_err(), import_disabled());
        assert_eq!(public_chat(login, &AtomicBool::new(false), |_, _, _| panic!()).unwrap_err(), import_disabled());
    }

    #[cfg(not(fc_creator))]
    #[test]
    #[ignore = "требуются рабочий интернет, действующий публичный эфир Cornell Bird Cams и ffmpeg"]
    fn public_youtube_live_sample() {
        let login = "yt:x10vL6_47Dw";
        let user = user_info(login).expect("проверить публичный статус YouTube").expect("публичный эфир найден");
        assert!(user.live, "публичный эфир завершён");
        let (video, audio) = live_urls(login, 480).expect("получить публичные HLS-дорожки YouTube");
        assert_public_sample(&video.expect("получить видео"), audio.as_deref());
    }

    #[cfg(not(fc_creator))]
    #[test]
    #[ignore = "нужна действующая трансляция с открытым чатом YouTube, ID можно передать в FC_TEST_YOUTUBE_CHAT_ID"]
    fn public_youtube_chat_cursor() {
        // A live feed can stay online with chat turned off (e.g. bird cameras).
        let id = std::env::var("FC_TEST_YOUTUBE_CHAT_ID").unwrap_or_else(|_| "gjYTAQ42Mrc".into());
        assert!(video_id(&id), "expected a public YouTube video ID");
        let page = get_page(&agent(), &format!("{HOME}/live_chat?v={id}&hl=en"))
            .expect("открыть публичный чат YouTube").expect("чат существует");
        let (token, _, _) = initial_chat(&page).expect("прочитать публичный чат").expect("чат открыт для чтения");
        assert!(!token.is_empty());
    }
    #[test]
    fn gate31_live_feed_without_chat_skips_listening() {
        let page = r#"var ytInitialData = {"contents":{"messageRenderer":{"text":{"simpleText":"Chat is disabled."}}}};"#;
        assert!(initial_chat(page).unwrap().is_none());
    }

    #[test]
    fn resolves_only_supported_youtube_urls() {
        for url in [
            format!("{HOME}/watch?v={ID}&other=1"),
            format!("{HOME}/live/{ID}?ref=abc"),
            format!("https://youtu.be/{ID}?ref=abc"),
        ] {
            assert_eq!(parse_login(&url).unwrap(), format!("yt:{ID}"));
        }
        assert_eq!(parse_login("www.youtube.com/@MyChannel/live").unwrap(), "yt:@MyChannel");
        assert_eq!(parse_login("www.youtube.com/@%D1%82%D0%B5%D1%81%D1%82").unwrap(), "yt:@тест");
        assert_eq!(channel_url("yt:@my-handle"), format!("{HOME}/@my-handle"));
        assert_eq!(channel_url(&format!("yt:{ID}")), format!("{HOME}/watch?v={ID}"));
        assert!(parse_login("https://youtube.com.example.org/@testing").is_none());
        assert!(parse_login("https://youtube.com/live/abcdef").is_none());
        assert!(parse_login("@NotAnExplicitPlatform").is_none());
    }

    #[test]
    fn extracts_live_start_and_does_not_count_completed_or_upcoming_as_live() {
        let mut player = json!({
            "playabilityStatus": {"status": "OK"},
            "videoDetails": {"videoId": ID, "title": "test; title", "author": "sample", "isLiveContent": true},
            "streamingData": {"hlsManifestUrl": "https://test.googlevideo.com/manifest"},
            "microformat": {"playerMicroformatRenderer": {"liveBroadcastDetails": {
                "isLiveNow": true, "startTimestamp": "2026-12-01T22:00:00-03:00"
            }}}
        });
        let parse = |player: &Value| read_status("yt:@test", &format!("<script>var ytInitialPlayerResponse = {player};</script>"));
        let live = parse(&player).unwrap().unwrap();
        assert_eq!(live.user.id, ID);
        assert!(live.user.live);
        assert_eq!(live.start, Some(1_796_173_200));
        player["microformat"]["playerMicroformatRenderer"]["liveBroadcastDetails"]["isLiveNow"] = json!(false);
        player["microformat"]["playerMicroformatRenderer"]["liveBroadcastDetails"]["endTimestamp"] = json!("2026-12-02T03:00:00Z");
        assert!(!parse(&player).unwrap().unwrap().user.live);
        player["playabilityStatus"]["status"] = json!("LIVE_STREAM_OFFLINE");
        assert!(!parse(&player).unwrap().unwrap().user.live);
        player["playabilityStatus"]["status"] = json!("LOGIN_REQUIRED");
        assert!(parse(&player).is_err());
    }

    #[test]
    fn hls_selects_quality_and_preserves_a_separate_audio_track() {
        let master = r#"#EXTM3U
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="sound",URI="https://test.googlevideo.com/audio.m3u8",DEFAULT=YES
#EXT-X-STREAM-INF:BANDWIDTH=200000,RESOLUTION=640x360,CODECS="avc1.4d001f,mp4a.40.2"
https://test.googlevideo.com/360.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=2000000,RESOLUTION=1280x720,CODECS="avc1.4d001f",AUDIO="sound"
https://test.googlevideo.com/720.m3u8
"#;
        let small = hls_choice(master, 500).unwrap();
        assert_eq!(small.height, 360);
        assert!(small.audio.is_none());
        let big = hls_choice(master, 720).unwrap();
        assert_eq!(big.height, 720);
        assert!(big.audio.unwrap().ends_with("audio.m3u8"));
        assert!(media_uri("https://googlevideo.com.example.org/video").is_none());
    }

    #[test]
    fn chat_reads_only_message_text_and_stops_without_a_cursor() {
        let action = json!({"addChatItemAction": {"item": {"liveChatTextMessageRenderer": {
            "id": "message-1", "authorName": {"simpleText": "secret username"},
            "message": {"runs": [{"text": "клип"}, {"emoji": {"shortcuts": ["🥳"]}}]}
        }}}});
        assert_eq!(chat_message(&action), Some(("message-1", "", "клип🥳".into(),false)));
        let mut identified = action.clone();
        identified["addChatItemAction"]["item"]["liveChatTextMessageRenderer"]["authorExternalChannelId"] = json!("UC122");
        assert_eq!(chat_message(&identified).unwrap().1, "UC122");
        assert!(chat_cursor(&json!({"actions": [action]})).is_none());
        assert_eq!(chat_cursor(&json!({ "continuations": [{
            "timedContinuationData": {"continuation": "next", "timeoutMs": 50000}
        }]})), Some(("next", 30_000)));
    }
}
