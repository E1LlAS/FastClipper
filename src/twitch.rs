//! Доступ к Twitch без ключей: статус эфира, плейлисты, готовые клипы, записи, чат.
pub(crate) mod oauth;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const CLIENT_ID: &str = "kimne78kx3ncx6brgo4mv6wki5h1ko";
pub const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36";

pub type R<T> = Result<T, String>;
pub(crate) const NO_PLAYBACK: &str = "Twitch не выдал доступ к видео. Проверь, открывается ли оно без входа в аккаунт.";
const GQL_FORBIDDEN: &str = "Twitch отказал в доступе (HTTP 403).";
const GQL_UNAUTHORIZED: &str = "Twitch требует авторизацию (HTTP 401).";

fn playback_error(reason: String) -> String {
    if crate::channel_filter::is_error(&reason) { return reason; }
    match reason.as_str() {
        GQL_FORBIDDEN | GQL_UNAUTHORIZED | NO_PLAYBACK => reason,
        _ => crate::t("Не удалось получить ответ от Twitch. Проверь соединение.").into(),
    }
}

/// Соединения собираются заново, когда меняется прокси в настройках Windows (VPN включили или выключили
/// на ходу): агент запоминает прокси в момент создания.
fn cached(slot: &'static std::sync::Mutex<Option<(u64, ureq::Agent)>>, make: fn() -> ureq::Agent) -> ureq::Agent {
    let generation = crate::proxy::GENERATION.load(Ordering::SeqCst);
    let mut g = slot.lock().unwrap();
    match g.as_ref() {
        Some((n, a)) if *n == generation => a.clone(),
        _ => {
            let a = make();
            *g = Some((generation, a.clone()));
            a
        }
    }
}

pub fn agent() -> ureq::Agent {
    static A: std::sync::Mutex<Option<(u64, ureq::Agent)>> = std::sync::Mutex::new(None);
    cached(&A, || ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(30))).http_status_as_error(false).user_agent(UA).build().into())
}

/// Агент для долгих скачиваний: без общего ограничения времени, только на соединение и чтение.
pub fn agent_long() -> ureq::Agent {
    static A: std::sync::Mutex<Option<(u64, ureq::Agent)>> = std::sync::Mutex::new(None);
    cached(&A, || ureq::Agent::config_builder().timeout_connect(Some(Duration::from_secs(20))).timeout_per_read(Some(Duration::from_secs(60))).http_status_as_error(false).user_agent(UA).build().into())
}

pub(crate) fn model_agent() -> ureq::Agent {
    static A: std::sync::Mutex<Option<(u64, ureq::Agent)>> = std::sync::Mutex::new(None);
    cached(&A, || ureq::Agent::config_builder()
        .timeout_resolve(Some(Duration::from_secs(15)))
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .timeout_global(Some(Duration::from_secs(3600)))
        .http_status_as_error(false).user_agent(UA).build().into())
}

pub fn get_json(url: &str) -> R<Value> {
    let mut r = agent().get(url).call().map_err(|e| e.to_string())?;
    r.body_mut().read_json::<Value>().map_err(|e| e.to_string())
}

pub fn get_text(url: &str) -> R<(u16, String)> {
    let mut r = agent().get(url).call().map_err(|e| e.to_string())?;
    let code = r.status().as_u16();
    let t = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
    Ok((code, t))
}

pub fn gql(query: &str, vars: Value) -> R<Value> {
    gql_limited(query, vars, 3, 30)
}

fn gql_limited(query: &str, vars: Value, attempts: u64, seconds: u64) -> R<Value> {
    let body = json!({"query": query, "variables": vars});
    let mut last = String::new();
    for attempt in 0..attempts {
        let res = agent().post("https://gql.twitch.tv/gql").header("Client-ID", CLIENT_ID)
            .config().timeout_global(Some(Duration::from_secs(seconds))).build().send_json(&body);
        match res {
            Ok(r) if r.status().as_u16() == 401 => return Err(GQL_UNAUTHORIZED.into()),
            Ok(r) if r.status().as_u16() == 403 => return Err(GQL_FORBIDDEN.into()),
            Ok(r) if !r.status().is_success() => last = format!("HTTP {}", r.status().as_u16()),
            Ok(mut r) => match r.body_mut().read_json::<Value>() {
                Ok(mut d) => {
                    if d.get("data").is_none_or(|x| x.is_null())
                        && let Some(e) = d.get("errors").and_then(|e| e.get(0)) {
                        return Err(e.get("message").and_then(|m| m.as_str()).unwrap_or(crate::t("ошибка Twitch")).to_string());
                        }
                    return Ok(d.get_mut("data").map(Value::take).unwrap_or(Value::Null));
                }
                Err(e) => last = e.to_string(),
            },
            Err(e) => last = e.to_string(),
        }
        if attempt + 1 < attempts { std::thread::sleep(Duration::from_secs(1 + attempt)); }
    }
    Err(crate::tf!("Twitch не отвечает: {last}"))
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn n(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(|x| x.as_u64().or_else(|| x.as_f64().map(|f| f as u64))).unwrap_or(0)
}

/// Логин из ника или ссылки twitch.tv/ник.
pub fn parse_login(text: &str) -> Option<String> {
    if let Some(yt) = crate::youtube_live::parse_login(text) {
        return (!cfg!(fc_creator)).then_some(yt);
    }
    if let Some(k) = crate::kick::parse_login(text) {
        return Some(k);
    }
    let t = text.trim();
    let t = regex::Regex::new(r"twitch\.tv/([A-Za-z0-9_]+)").unwrap().captures(t).map(|m| m[1].to_string()).unwrap_or(t.to_string());
    let t = t.trim_start_matches('@').to_lowercase();
    regex::Regex::new(r"^[a-z0-9_]{2,25}$").unwrap().is_match(&t).then_some(t)
}

#[derive(Clone, Debug, Default)]
pub struct UserInfo {
    pub started_at: Option<u64>,
    pub id: String,
    pub login: String,
    pub name: String,
    pub live: bool,
    pub title: String,
    pub viewers: u64,
    pub game: String,
}

pub fn user_info(login: &str) -> R<Option<UserInfo>> {
    crate::channel_filter::check(login)?;
    if crate::youtube_live::is(login) { return crate::youtube_live::user_info(login); }
    if crate::kick::is(login) {
        return crate::kick::user_info(login);
    }
    let q = "query($login:String!){user(login:$login){id login displayName stream{id title viewersCount createdAt game{name}}}}";
    let d = gql(q, json!({"login": login}))?;
    let u = &d["user"];
    if u.is_null() {
        return Ok(None);
    }
    crate::channel_filter::check(&s(u, "login"))?;
    let st = &u["stream"];
    Ok(Some(UserInfo {
        started_at: timestamp(&s(st,"createdAt")),
        id: s(u, "id"),
        login: s(u, "login"),
        name: s(u, "displayName"),
        live: !st.is_null(),
        title: s(st, "title"),
        viewers: n(st, "viewersCount"),
        game: s(&st["game"], "name"),
    }))
}

fn token(login: Option<&str>, vod: Option<&str>) -> R<(String, String)> {
    let q = r#"query($login:String!,$isLive:Boolean!,$vodID:ID!,$isVod:Boolean!,$playerType:String!){
      streamPlaybackAccessToken(channelName:$login,params:{platform:"web",playerBackend:"mediaplayer",playerType:$playerType})@include(if:$isLive){value signature}
      video(id:$vodID)@include(if:$isVod){owner{login}}
      videoPlaybackAccessToken(id:$vodID,params:{platform:"web",playerBackend:"mediaplayer",playerType:$playerType})@include(if:$isVod){value signature}}"#;
    let d = gql(q, json!({"login": login.unwrap_or(""), "isLive": login.is_some(), "vodID": vod.unwrap_or(""), "isVod": vod.is_some(), "playerType": "embed"}))?;
    if vod.is_some() { check_video_owner(&d["video"])?; }
    let t = if d["streamPlaybackAccessToken"].is_object() { &d["streamPlaybackAccessToken"] } else { &d["videoPlaybackAccessToken"] };
    if !t.is_object() || ["value","signature"].iter().any(|k| t[*k].as_str().is_none_or(|v|v.trim().is_empty())) {
        return Err(NO_PLAYBACK.into());
    }
    Ok((s(t, "value"), s(t, "signature")))
}

fn enc(v: &str) -> String {
    let mut o = String::new();
    for b in v.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            o.push(b as char);
        } else {
            o.push_str(&format!("%{b:02X}"));
        }
    }
    o
}

pub fn query(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&")
}

type Variant = (String, u32, String, u64);

// Each request must use a fresh, normally issued token. Do not retry a
// second refusal or propagate a signed URL, an HTTP body or a GQL error.
fn twitch_playlist(
    mut master: impl FnMut() -> R<String>,
    mut read: impl FnMut(&str) -> R<(u16,String)>,
) -> R<Vec<Variant>> {
    for attempt in 0..=1 {
        let url = master().map_err(playback_error)?;
        let (code, body) = read(&url).map_err(|_| crate::t("Не удалось получить плейлист Twitch. Проверь соединение."))?;
        match code {
            200 => {
                let choices = parse_variants(&url, &body)?;
                if choices.is_empty() {
                    return Err(crate::t("Twitch вернул пустой плейлист.").into());
                }
                return Ok(choices);
            }
            403 if attempt == 0 => {
                crate::diagnostics::record(format_args!("Twitch · плейлист HTTP 403, повторный запрос доступа"));
            }
            403 => return Err(crate::t("Twitch повторно отказал в доступе к плейлисту (HTTP 403). Проверь, открывается ли видео на Twitch.").into()),
            _ => return Err(crate::tf!("Плейлист Twitch недоступен (HTTP {code}).")),
        }
    }
    unreachable!()
}

fn playback(login: Option<&str>, vod: Option<&str>, path: &str) -> R<Vec<Variant>> {
    twitch_playlist(|| {
        let (v, sig) = token(login, vod)?;
        let nonce = rnd();
        let mut params = vec![("sig", sig.as_str()), ("token", v.as_str()), ("allow_source", "true"), ("allow_audio_only", "true"), ("player", "twitchweb"), ("p", nonce.as_str())];
        if login.is_some() { params.push(("fast_bread","true")); }
        Ok(format!("https://usher.ttvnw.net/{path}.m3u8?{}", query(&params)))
    }, |url| read_playlist(&agent(), url))
}

pub(crate) fn read_playlist(http: &ureq::Agent, url: &str) -> R<(u16, String)> {
    let mut response = http.get(url).call().map_err(|_| crate::t("нет связи"))?;
    let code = response.status().as_u16();
    // A refusal is valid even when it has no readable body.
    let body = if code == 200 {
        response.body_mut().with_config().limit(8 * 1024 * 1024)
            .read_to_string().map_err(|_| crate::t("плейлист не прочитан"))?
    } else { String::new() };
    Ok((code, body))
}

#[test]
fn recording_playlist_renews_once_and_redacts_failures() {
    let mut generation = 0;
    let mut reads = 0;
    let choices = twitch_playlist(|| {
        generation += 1;
        Ok(format!("https://test.invalid/{generation}/index.m3u8?token=test-only"))
    }, |url| {
        reads += 1;
        assert!(url.contains(&format!("/{reads}/")));
        Ok(if reads == 1 { (403,"test-only".into()) }
           else { (200,"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=400,RESOLUTION=1280x720\nchild.m3u8".into()) })
    }).unwrap();
    assert_eq!((reads,generation),(2,2));
    assert_eq!(choices[0].2,"https://test.invalid/2/child.m3u8");
    for (code,expected) in [(403,2),(401,1),(404,1),(503,1)] {
        let mut attempts=0;
        let error=twitch_playlist(|| {attempts+=1;Ok("https://test.invalid/?token=test-only".into())}, |_|Ok((code,"test-only".into()))).unwrap_err();
        assert_eq!(attempts,expected);
        assert!(error.contains(&code.to_string())&&!error.contains("test-only"));
    }
    let error=twitch_playlist(||Ok("ignored".into()), |_|Err("https://test.invalid/?token=test-only".into())).unwrap_err();
    assert!(!error.contains("test-only"));
}

fn variants(master: &str) -> R<Vec<Variant>> {
    let (code, text) = get_text(master)?;
    if code != 200 {
        return Err(crate::tf!("плейлист недоступен ({code})"));
    }
    parse_variants(master, &text)
}

fn parse_variants(master: &str, text: &str) -> R<Vec<Variant>> {
    let base = url::Url::parse(master).map_err(|_| crate::t("Некорректный адрес плейлиста."))?;
    let mut pending = false;
    let re_name = regex::Regex::new(r#"NAME="([^"]+)""#).unwrap();
    let re_res = regex::Regex::new(r"RESOLUTION=\d+x(\d+)").unwrap();
    let re_rate = regex::Regex::new(r"(?:[:,])\s*BANDWIDTH=(\d+)").unwrap();
    let re_average = regex::Regex::new(r"(?:[:,])\s*AVERAGE-BANDWIDTH=(\d+)").unwrap();
    let mut bandwidth = 0;
    let re_vid = regex::Regex::new(r#"VIDEO="([^"]+)""#).unwrap();
    let (mut out, mut name, mut height) = (vec![], None::<String>, 0u32);
    for line in text.lines().map(str::trim) {
        if line.starts_with("#EXT-X-MEDIA") {
            name = re_name.captures(line).map(|m| m[1].to_string());
        } else if line.starts_with("#EXT-X-STREAM-INF") {
            pending = true;
            // An advertised peak can substantially overstate a long VOD's size.
            bandwidth = [&re_average, &re_rate].iter().find_map(|re|
                re.captures(line)?.get(1)?.as_str().parse::<u64>().ok().filter(|v| *v > 0)
            ).unwrap_or(0);
            height = re_res.captures(line).and_then(|m| m[1].parse().ok()).unwrap_or(0);
            if name.is_none() {
                name = re_vid.captures(line).map(|m| m[1].to_string());
            }
        } else if pending && !line.is_empty() && !line.starts_with('#') {
            pending = false;
            if let Ok(uri) = base.join(line)
                && matches!(uri.scheme(), "http" | "https") {
                out.push((name.take().unwrap_or_default(), height, uri.into(), bandwidth));
                }
            name = None;
            bandwidth = 0;
            height = 0;
        }
    }
    Ok(out)
}

fn pick(v: Vec<Variant>, max_h: u32) -> (Option<String>, Option<String>) {
    let mut video: Vec<_> = v.iter().filter(|x| x.1 > 0).cloned().collect();
    let audio = v.iter().find(|x| x.1 == 0 || x.0.to_lowercase().contains("audio")).map(|x| x.2.clone());
    video.sort_by(|a, b| b.1.cmp(&a.1));
    let best = video.iter().find(|x| x.1 <= max_h).or(video.last()).map(|x| x.2.clone());
    (best, audio)
}

#[test]
fn relative_and_absolute_stream_playlists() {
    let playlist = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080\nhttps://cdn.example/hi.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=1100000,RESOLUTION=854x480\n../low/index.m3u8?q=2\n#EXTINF:2\nhttps://cdn.example/part.ts";
    let v = parse_variants("https://cdn.example/video/stream/master.m3u8", playlist).unwrap();
    assert_eq!(v.len(), 2);
    assert_eq!(v[1].3, 1100000);
    assert_eq!(pick(v, 720).0.as_deref(), Some("https://cdn.example/video/low/index.m3u8?q=2"));
}

fn rnd() -> String {
    (100000 + rand::random::<u32>() % 900000).to_string()
}

/// Ссылки на эфир: (видео, только звук).
pub fn live_urls(login: &str, max_h: u32) -> R<(Option<String>, Option<String>)> {
    crate::channel_filter::check(login)?;
    if crate::youtube_live::is(login) { return crate::youtube_live::live_urls(login,max_h); }
    if crate::kick::is(login) {
        return Ok(pick(variants(&crate::kick::live_master(login)?)?, max_h));
    }
    Ok(pick(playback(Some(login), None, &format!("api/channel/hls/{login}"))?, max_h))
}

/// Ссылки на запись стрима: (видео, только звук).
pub fn vod_urls(vod: &str, max_h: u32) -> R<(Option<String>, Option<String>)> {
    Ok(pick(vod_variants(vod)?, max_h))
}

#[derive(Default)]
pub(crate) struct VodStreams {
    pub video: Option<String>,
    pub audio: Option<String>,
    pub video_bps: u64,
    pub audio_bps: u64,
}

fn select_streams(variants: Vec<Variant>, max_h: u32) -> VodStreams {
    let (video, audio) = pick(variants.clone(), max_h);
    let rate = |url: &Option<String>| variants.iter()
        .find(|v| Some(&v.2) == url.as_ref() && v.3 > 0).map_or(0, |v| v.3);
    VodStreams { video_bps: rate(&video), audio_bps: rate(&audio), video, audio }
}

/// Keep sizes and signed URLs tied to the same selection and issuance.
pub(crate) fn vod_streams(vod: &str, max_h: u32) -> R<VodStreams> {
    Ok(select_streams(vod_variants(vod)?, max_h))
}

pub fn vod_bandwidth(vod: &str, max_h: u32) -> Option<u64> {
    let bps = vod_streams(vod, max_h).ok()?.video_bps;
    (bps > 0).then_some(bps)
}

#[test]
fn vod_estimates_prefer_the_declared_average_and_fall_back_to_peak() {
    let input = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=4000000,AVERAGE-BANDWIDTH=2800000,RESOLUTION=1280x720\nhi\n#EXT-X-STREAM-INF:AVERAGE-BANDWIDTH=0,BANDWIDTH=128000,VIDEO=\"audio_only\"\na\n";
    let streams = select_streams(parse_variants("https://cdn.example/x", input).unwrap(), 720);
    assert_eq!((streams.video_bps, streams.audio_bps), (2_800_000, 128_000));
}

#[test]
fn selected_audio_and_video_keep_their_own_bandwidth() {
    let input = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=6100000,RESOLUTION=1920x1080\nhi\n#EXT-X-STREAM-INF:BANDWIDTH=1250000,RESOLUTION=852x480\nlo\n#EXT-X-STREAM-INF:BANDWIDTH=128000,VIDEO=\"audio_only\"\na\n";
    let streams = select_streams(parse_variants("https://cdn.example/x", input).unwrap(), 720);
    assert_eq!(streams.audio.as_deref(), Some("https://cdn.example/a"));
    assert_eq!(streams.video.as_deref(), Some("https://cdn.example/lo"));
    assert_eq!((streams.video_bps, streams.audio_bps), (1_250_000, 128_000));
}

fn vod_variants(vod: &str) -> R<Vec<Variant>> {
    if crate::kick::is_vod(vod) {
        let master=crate::kick::vod_master(vod)?;
        let mut choices=parse_variants(&master,&crate::kick::playlist(&master)?)?;
        if !choices.iter().any(|v| v.1>0) { choices.push((String::new(),1,master,0)); }
        return Ok(choices);
    }
    playback(None, Some(vod), &format!("vod/{vod}"))
}

#[derive(Clone, Debug, Default)]
pub struct Vod {
    pub cover: String,
    pub id: String,
    pub title: String,
    pub length: u64,
    pub date: String,
    pub views: u64,
    pub game: String,
    pub login: String,
    pub name: String,
}

pub(crate) fn has_catalog(login: &str) -> bool {
    !crate::youtube_live::is(login) && !crate::channel_filter::blocked(login)
}

pub fn list_vods(login: &str, count: u32) -> R<Vec<Vod>> {
    crate::channel_filter::check(login)?;
    if crate::kick::is(login) {
        return crate::kick::list_vods(login,count);
    }
    let q = "query($login:String!,$n:Int!){user(login:$login){videos(first:$n,type:ARCHIVE,sort:TIME){edges{node{id title lengthSeconds publishedAt viewCount game{name}}}}}}";
    let with_cover=q.replace("lengthSeconds publishedAt","lengthSeconds previewThumbnailURL(width:640,height:360) publishedAt");
    let variables=json!({"login":login,"n":count});
    let d=match gql_limited(&with_cover,variables.clone(),1,15) {
        Ok(data) if data["user"]["videos"]["edges"].is_array()=>data,
        _=>gql(q,variables)?,
    };
    let mut out = vec![];
    for e in d["user"]["videos"]["edges"].as_array().cloned().unwrap_or_default() {
        let x = &e["node"];
        out.push(Vod {
            cover:s(x,"previewThumbnailURL"),
            id: s(x, "id"),
            title: s(x, "title"),
            length: n(x, "lengthSeconds"),
            date: s(x, "publishedAt").chars().take(10).collect(),
            views: n(x, "viewCount"),
            game: s(&x["game"], "name"),
            login: login.into(),
            name: login.into(),
        });
    }
    Ok(out)
}

pub fn vod_page(id:&str) -> String {
    crate::kick::vod_web_url(id).unwrap_or_else(||format!("https://www.twitch.tv/videos/{id}"))
}

#[test]
fn blocklist_checks_broadcaster_and_vod_owner_not_creator() {
    let error = crate::channel_filter::message();
    let clip = json!({"broadcaster":{"login":"ENZzAI"},"creator":{"login":"viewer"}});
    assert_eq!(clip_owner(&clip).unwrap_err(), error);
    let other = json!({"broadcaster":{"login":"other"},"creator":{"login":"ENZZAI"}});
    assert_eq!(clip_owner(&other).unwrap(), "other");
    let video = json!({"owner":{"login":"WHYLOLLYCRY"}});
    assert_eq!(check_video_owner(&video).unwrap_err(), error);
    let denied = twitch_playlist(|| Err(error.to_owned()), |_| panic!("unexpected playlist"));
    assert_eq!(denied.err().as_deref(), Some(error));
}

fn check_video_owner(video: &Value) -> R<()> {
    crate::channel_filter::check(video["owner"]["login"].as_str().unwrap_or_default())
}

pub fn vod_info(id: &str) -> R<Option<Vod>> {
    if crate::kick::is_vod(id) { return crate::kick::vod_info(id); }
    let q = "query($id:ID!){video(id:$id){id title lengthSeconds publishedAt owner{login displayName}}}";
    let d = gql(q, json!({"id": id})).map_err(playback_error)?;
    let v = &d["video"];
    if v.is_null() {
        return Ok(None);
    }
    check_video_owner(v)?;
    Ok(Some(Vod {
        id: s(v, "id"),
        title: s(v, "title"),
        length: n(v, "lengthSeconds"),
        date: s(v, "publishedAt").chars().take(10).collect(),
        login: s(&v["owner"], "login"),
        name: s(&v["owner"], "displayName"),
        ..Default::default()
    }))
}

/// Keep only offsets linked by the platform to this exact VOD. Titles and dates
/// alone are not sufficient to attach a viewer clip to a recording.
pub(crate) fn viewer_offsets(login:&str,id:&str)->R<Vec<u64>>{
    crate::channel_filter::check(login)?;
    let query="query($login:String!){user(login:$login){clips(first:100,criteria:{period:LAST_MONTH,sort:VIEWS_DESC}){edges{node{video{id} videoOffsetSeconds}}}}}";
    let d=gql_limited(query,json!({"login":login}),1,10)?;
    let edges=d["user"]["clips"]["edges"].as_array().ok_or(crate::t("Клипы зрителей недоступны"))?;
    Ok(edges.iter().filter_map(|edge|{
        let clip=&edge["node"];
        if clip["video"]["id"].as_str()!=Some(id){return None;}
        clip["videoOffsetSeconds"].as_u64()
    }).collect())
}

pub(crate) fn recording_start(id:&str)->Option<u64>{
    if crate::kick::is_vod(id){return timestamp(&crate::kick::vod_info(id).ok()??.date);}
    let query="query($id:ID!){video(id:$id){createdAt owner{login}}}";
    let d=gql_limited(query,json!({"id":id}),1,8).ok()?;
    check_video_owner(&d["video"]).ok()?;
    timestamp(d["video"]["createdAt"].as_str()?)
}

pub fn timestamp(s: &str) -> Option<u64> {
    let seconds=chrono::DateTime::parse_from_rfc3339(s).map(|d|d.timestamp()).or_else(|_|{
        chrono::NaiveDateTime::parse_from_str(s,"%Y-%m-%d %H:%M:%S").map(|d|d.and_utc().timestamp())
    }).ok()?;
    u64::try_from(seconds).ok()
}

#[derive(Clone, Debug, Default)]
pub struct TopClip {
    pub recording_id: Option<String>,
    pub offset: Option<u64>,
    pub slug: String,
    pub title: String,
    pub views: u64,
    pub duration: f64,
    pub created: String,
    pub url: String,
    pub game: String,
    pub stream_title: String,
}

/// Самые просматриваемые клипы зрителей. period: LAST_DAY, LAST_WEEK, LAST_MONTH, ALL_TIME.
pub fn top_clips(login: &str, period: &str, count: u32) -> R<Vec<TopClip>> {
    crate::channel_filter::check(login)?;
    if crate::kick::is(login) {
        return crate::kick::top_clips(login, period, count);
    }
    let q = "query($login:String!,$n:Int!,$p:ClipsPeriod!){user(login:$login){clips(first:$n,criteria:{period:$p,sort:VIEWS_DESC}){edges{node{slug title viewCount durationSeconds video{id} videoOffsetSeconds createdAt url game{name} broadcast{title}}}}}}";
    let d = gql(q, json!({"login": login, "n": count, "p": period}))?;
    Ok(d["user"]["clips"]["edges"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|e| {
            let x = &e["node"];
            TopClip {
                recording_id: x["video"]["id"].as_str().map(str::to_owned),
                offset: x["videoOffsetSeconds"].as_u64(),
                slug: s(x, "slug"),
                title: s(x, "title"),
                views: n(x, "viewCount"),
                duration: x["durationSeconds"].as_f64().unwrap_or(0.0),
                created: s(x, "createdAt"),
                url: s(x, "url"),
                game: s(&x["game"], "name"),
                stream_title: s(&x["broadcast"], "title"),
            }
        })
        .collect())
}

/// Слаг клипа из ссылки: clips.twitch.tv/Слаг, twitch.tv/ник/clip/Слаг или сам слаг.
pub fn parse_clip_slug(text: &str) -> Option<String> {
    if let Some(k) = crate::kick::parse_clip_slug(text) {
        return Some(k);
    }
    if text.contains("kick.com") {
        return None;
    }
    let t = text.trim();
    // clips.twitch.tv/embed?clip=Слаг
    if let Some(m) = regex::Regex::new(r"[?&]clip=([A-Za-z0-9_-]{4,})").unwrap().captures(t) {
        return Some(m[1].to_string());
    }
    let re = regex::Regex::new(r"(?:clips\.twitch\.tv/|twitch\.tv/(?:[A-Za-z0-9_]+/)?clip/)([A-Za-z0-9_-]{4,})").unwrap();
    if let Some(m) = re.captures(t)
        && &m[1] != "embed" {
        return Some(m[1].to_string());
        }
    (!t.contains('/') && !t.contains(' ') && regex::Regex::new(r"^[A-Za-z0-9_-]{8,}$").unwrap().is_match(t)).then(|| t.to_string())
}

/// Один клип по слагу: (данные клипа, логин стримера). None — клипа нет.
pub fn clip_info(slug: &str) -> R<Option<(TopClip, String)>> {
    if slug.starts_with(crate::kick::CLIP_PREFIX) {
        return crate::kick::clip_info(slug);
    }
    let q = "query($slug:ID!){clip(slug:$slug){slug title viewCount durationSeconds video{id} videoOffsetSeconds createdAt url game{name} broadcast{title} broadcaster{login}}}";
    let d = gql(q, json!({"slug": slug}))?;
    let x = &d["clip"];
    if x.is_null() {
        return Ok(None);
    }
    let login = clip_owner(x)?;
    Ok(Some((
        TopClip {
            recording_id: x["video"]["id"].as_str().map(str::to_owned),
            offset: x["videoOffsetSeconds"].as_u64(),
            slug: s(x, "slug"),
            title: s(x, "title"),
            views: n(x, "viewCount"),
            duration: x["durationSeconds"].as_f64().unwrap_or(0.0),
            created: s(x, "createdAt"),
            url: s(x, "url"),
            game: s(&x["game"], "name"),
            stream_title: s(&x["broadcast"], "title"),
        },
        if login.is_empty() { "twitch".into() } else { login },
    )))
}

fn clip_owner(clip: &Value) -> R<String> {
    let login = s(&clip["broadcaster"], "login");
    crate::channel_filter::check(&login)?;
    Ok(login)
}

pub fn clip_download_url(slug: &str) -> R<String> {
    clip_download_url_q(slug, 0)
}

/// То же, но не выше `max_h` пикселей по высоте (0 – лучшее). Если ниже ничего нет, берётся самое низкое.
pub fn clip_download_url_q(slug: &str, max_h: u32) -> R<String> {
    if slug.starts_with(crate::kick::CLIP_PREFIX) {
        return crate::kick::clip_download_url(slug);
    }
    let q = r#"query($slug:ID!){clip(slug:$slug){broadcaster{login} playbackAccessToken(params:{platform:"web",playerBackend:"mediaplayer",playerType:"site"}){signature value} videoQualities{quality sourceURL}}}"#;
    let d = gql(q, json!({"slug": slug}))?;
    let c = &d["clip"];
    clip_owner(c)?;
    let mut q: Vec<Value> = c["videoQualities"].as_array().cloned().unwrap_or_default();
    if q.is_empty() {
        return Err(crate::t("клип недоступен").into());
    }
    let num = |v: &Value| s(v, "quality").chars().filter(|c| c.is_ascii_digit()).collect::<String>().parse::<u32>().unwrap_or(0);
    q.sort_by(|a, b| num(b).cmp(&num(a)));
    let pick = if max_h == 0 { 0 } else { q.iter().position(|v| num(v) <= max_h).unwrap_or(q.len() - 1) };
    let t = &c["playbackAccessToken"];
    Ok(format!("{}?{}", s(&q[pick], "sourceURL"), query(&[("sig", &s(t, "signature")), ("token", &s(t, "value"))])))
}

pub(crate) mod download_space;

/// Strictly bounded download for verified release assets (no media/HLS
/// dispatch and no alternate transport with a different size limit).
pub(crate) fn download_bounded(url: &str, path: &std::path::Path, limit: u64, mut progress: impl FnMut(f64)) -> R<()> {
    download_space::budget(path, Some(limit), limit)?;
    let response = agent_long().get(url).call().map_err(|_| crate::t("не удалось получить артефакт релиза"))?;
    if !response.status().is_success() {
        return Err(crate::tf!("сервер релиза ответил {}", response.status().as_u16()));
    }
    let mut reader = response.into_body().into_reader().take(limit.saturating_add(1));
    let mut file = std::fs::OpenOptions::new().write(true).truncate(true).open(path).map_err(|e|e.to_string())?;
    let mut count = 0u64;
    let mut bytes = [0; 65536];
    let start = Instant::now();
    loop {
        if start.elapsed() > Duration::from_secs(30 * 60) { return Err(crate::t("скачивание прервано по времени").into()); }
        let n = reader.read(&mut bytes).map_err(|_| crate::t("ошибка чтения артефакта релиза"))?;
        if n == 0 { break; }
        count += n as u64;
        if count > limit { return Err(crate::t("артефакт релиза превысил опубликованный размер").into()); }
        file.write_all(&bytes[..n]).map_err(|e|e.to_string())?;
        progress(count as f64 / limit as f64);
    }
    if count != limit { return Err(crate::t("файл скачался не целиком").into()); }
    file.sync_all().map_err(|e|crate::store::disk_hint(&e))
}

/// Скачивает файл по ссылке. progress(доля) вызывается по ходу.
pub fn download(url: &str, path: &std::path::Path, stop: Option<&AtomicBool>, mut progress: impl FnMut(f64)) -> R<()> {
    // клипы Kick лежат плейлистом, а не одним файлом
    if url.split('?').next().is_some_and(|u| u.ends_with(".m3u8")) {
        return crate::kick::download_hls(url, path, stop, progress);
    }
    download_file(url,path,stop,false,|got,total| {
        if total > 0 { progress(got as f64 / total as f64); }
    })
}

pub(crate) fn fetch_model(url:&str,path:&std::path::Path,stop:&AtomicBool,step:&dyn Fn(String))->R<()> {
    step(crate::tf!("Подключаюсь к {}",host_of(url)));
    download_file(url,path,Some(stop),true,|got,total| {
        step(crate::transfer::file_progress(crate::t("Скачиваю"), got, total));
    })
}

#[test]
fn model_transfer_progress_and_cancel() {
    let dir = crate::live::SessionDir::new("model-progress").unwrap();
    for (with_length, cancel) in [(true,false),(false,false),(true,true)] {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/fixture",listener.local_addr().unwrap());
        let target = dir.0.join(format!("{with_length}-{cancel}.bin"));
        let peer = std::thread::spawn(move || {
            let (mut socket,_) = listener.accept().unwrap();
            let mut request = [0;4096];
            let _ = socket.read(&mut request).unwrap();
            let size = if with_length {"Content-Length: 1048576\r\n"} else {""};
            write!(socket,"HTTP/1.1 200 OK\r\n{size}Connection: close\r\n\r\n").unwrap();
            socket.write_all(&[1;4096]).unwrap();
            std::thread::sleep(Duration::from_millis(240));
            let _ = socket.write_all(&vec![2;1048576-4096]);
        });
        let stop = AtomicBool::new(false);
        let got = AtomicBool::new(false);
        let result=fetch_model(&url,&target,&stop,&|s|{
            if s.contains("МБ") {
                assert_eq!(s.contains('%'),with_length);
                got.store(true,Ordering::Relaxed);
                stop.store(cancel,Ordering::Relaxed);
            }
        });
        peer.join().unwrap();
        assert!(got.load(Ordering::Relaxed),"length={with_length} cancel={cancel}: {result:?}");
        assert_eq!(result.is_ok(),!cancel,"{result:?}");
        assert_eq!(target.exists(),!cancel);
    }
}

fn download_file(url:&str,path:&std::path::Path,stop:Option<&AtomicBool>,model:bool,mut report:impl FnMut(u64,u64))->R<()> {
    if stop.is_some_and(|s|s.load(Ordering::Relaxed)) {return Err("остановлено".into())}
    // FC_DL_CURL: проверка запасного пути без поломки сети
    if std::env::var_os("FC_DL_CURL").is_some() {
        return download_curl(url, path, stop, model, &mut report);
    }
    let agent = if model {model_agent()} else {agent_long()};
    let mut request = agent.get(url);
    if url.starts_with("https://upload.wikimedia.org/") {
        request = request.header("User-Agent", concat!("FastClipper/", env!("FASTCLIPPER_VERSION"), " (https://github.com/E1LlAS/FastClipper)"));
    }
    let r = match request.call() {
        Ok(r) => r,
        // не соединились вовсе: у части людей программу не пускает антивирус или провайдер, а системный curl проходит
        Err(e) => return download_curl(url, path, stop, model, &mut report).map_err(|c| no_link(url, &e.to_string(), &c)),
    };
    if !r.status().is_success() {
        return Err(crate::tf!("сервер ответил {}", r.status().as_u16()));
    }
    let total: u64 = r.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).unwrap_or(0);
    let budget = download_space::budget(path, (total > 0).then_some(total), MEDIA_LIMIT)?;
    let mut rd = r.into_body().into_reader();
    // Only this operation's temporary output is removed on failure.
    let (pending, handle) = crate::store::PendingFile::create(path, "fc-part").map_err(|e| crate::store::disk_hint(&e))?;
    (|| -> R<()> {
        let mut f = handle;
        let mut buf = vec![0u8; 1 << 16];
        let mut got = 0u64;
        let mut reported = 0u64;
        let mut last = Instant::now();
        let start = last;
        loop {
            if start.elapsed() > Duration::from_secs(12 * 60 * 60) { return Err(crate::t("скачивание превысило лимит по времени").into()); }
            if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
                return Err("остановлено".into());
            }
            let k = rd.read(&mut buf).map_err(|e| e.to_string())?;
            if k == 0 {
                break;
            }
            got += k as u64;
            if got > budget || (total > 0 && got > total) { return Err(crate::t("Скачивание остановлено: файл больше доступного лимита.").into()); }
            f.write_all(&buf[..k]).map_err(|e| crate::store::disk_hint(&e))?;
            // The first chunk can already be buffered by the time the
            // destination opens. Never lose cancellation on a fast download.
            if (model && reported==0) || last.elapsed() > Duration::from_millis(150) {
                last = Instant::now();
                reported=got;
                report(got,total);
            }
        }
        if model && got>reported {report(got,total);}
        if stop.is_some_and(|s|s.load(Ordering::Relaxed)) {return Err("остановлено".into())}
        if total > 0 && got != total {
            return Err(crate::t("файл скачался не целиком").into());
        }
        f.sync_all().map_err(|e| crate::store::disk_hint(&e))
    })()?;
    std::fs::rename(pending.path(), path).map_err(|e| crate::tf!("Не удалось сохранить загрузку. {}", crate::store::disk_hint(&e)))?;
    if !model { report(1,1); }
    Ok(())
}

/// Адрес сервера из ссылки, для сообщений об ошибке.
fn host_of(url: &str) -> &str {
    url.split("://").nth(1).unwrap_or(url).split(['/', '?', ':']).next().unwrap_or("")
}

/// Понятная причина, когда до сервера с файлом не достучались ни сами, ни через curl.
fn no_link(url: &str, own: &str, curl: &str) -> String {
    if curl == "остановлено" {
        return curl.into();
    }
    // включён прокси: чаще всего VPN-программу закрыли, а прокси в настройках Windows остался
    let via = ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"].iter().find_map(|n| std::env::var(n).ok().filter(|v| !v.is_empty()));
    let hint = match via {
        Some(p) => crate::tf!("Программа идёт через прокси {}: проверь, что VPN-программа запущена, или выключи прокси в настройках Windows", p.rsplit('@').next().unwrap_or("")),
        None => crate::t("Похоже, его не пускает провайдер, антивирус или фаервол — попробуй VPN").to_string(),
    };
    crate::tf!("нет связи с сервером {}: {own}; через curl тоже нет: {curl}. {hint}", host_of(url))
}

/// Что посоветовать человеку, когда сервер недоступен: зависит от того, идёт ли программа через прокси.
pub fn net_hint() -> String {
    match ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"].iter().find_map(|n| std::env::var(n).ok().filter(|v| !v.is_empty())) {
        Some(p) => crate::tf!("Программа идёт через прокси {}: проверь, что VPN-программа запущена, или выключи прокси в настройках Windows", p.rsplit('@').next().unwrap_or("")),
        None => crate::t("Похоже, его не пускает провайдер, антивирус или фаервол — попробуй VPN").to_string(),
    }
}

/// Запасной путь скачивания: curl из состава Windows. Доли прогресса не даёт.
const MEDIA_LIMIT: u64 = 128 * 1024 * 1024 * 1024;

fn download_curl(url: &str, path: &std::path::Path, stop: Option<&AtomicBool>,model:bool, report:&mut dyn FnMut(u64,u64)) -> R<()> {
    if stop.is_some_and(|s|s.load(Ordering::Relaxed)) {return Err("остановлено".into())}
    let budget = download_space::budget(path, None, MEDIA_LIMIT)?;
    let (pending, handle) = crate::store::PendingFile::create(path, "fc-part").map_err(|e| crate::store::disk_hint(&e))?;
    drop(handle);
    let mut cmd = std::process::Command::new(crate::kick::curl_exe());
    cmd.args(["-sS", "-f", "-L", "--connect-timeout", "20", "--max-time", if model {"3600"} else {"43200"}, "--max-filesize"])
        .arg(budget.to_string()).args(["--speed-limit", "1", "--speed-time", if model {"30"} else {"60"}, "-A", UA, "-o"])
        .arg(pending.path()).arg(url);
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
    let mut child = crate::ff::spawn_owned(crate::ff::hide(&mut cmd)).map_err(|e| crate::tf!("curl не запустился ({e})"))?;
    let status = loop {
        if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("остановлено".into());
        }
        let bytes=pending.path().metadata().map_or(0,|m|m.len());
        if model { report(bytes,0); }
        if bytes > budget {
            let _ = child.kill();
            let _ = child.wait();
            return Err(crate::t("Скачивание остановлено: файл больше доступного лимита.").into());
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => std::thread::sleep(Duration::from_millis(150)),
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e.to_string());
            }
        }
    };
    if !status.success() {
        let mut err = String::new();
        if let Some(mut e) = child.stderr.take() {
            let _ = e.read_to_string(&mut err);
        }
        let err = err.trim().trim_start_matches("curl: ").to_string();
        return Err(if err.is_empty() { crate::tf!("код {}", status.code().unwrap_or(-1)) } else { err });
    }
    if pending.path().metadata().map_err(|e| crate::store::disk_hint(&e))?.len() > budget {
        return Err(crate::t("Скачивание остановлено: файл больше доступного лимита.").into());
    }
    std::fs::rename(pending.path(), path).map_err(|e| crate::tf!("Не удалось сохранить загрузку. {}", crate::store::disk_hint(&e)))
}

// ---------- чат записи ----------

type ChatMessage = (u64, String, String);

struct ChatPage {
    messages: Vec<ChatMessage>,
    cursor: Option<String>,
    done: bool,
}
pub(crate) struct ChatRange {
    pub messages: Vec<ChatMessage>,
    /// Half-open intervals with incomplete history, including truncated seconds.
    pub gaps: Vec<(u64, u64)>,
}

fn chat_page(id: &str, offset: u64, cursor: Option<&str>) -> R<Option<ChatPage>> {
    // Публичный доступ иногда разрешает только переход по времени.
    let q = "query($id:ID!,$off:Int,$after:Cursor){video(id:$id){owner{login} comments(contentOffsetSeconds:$off,after:$after){edges{cursor node{contentOffsetSeconds commenter{id login} message{fragments{text}}}} pageInfo{hasNextPage}}}}";
    let vars = match cursor {
        Some(after) => json!({"id": id, "after": after}),
        None => json!({"id": id, "off": offset}),
    };
    let d = gql_limited(q, vars, 2, 8)?;
    check_video_owner(&d["video"])?;
    let comments = &d["video"]["comments"];
    if comments.is_null() {
        return Ok(None);
    }
    let edges = comments["edges"].as_array().ok_or(crate::t("Не удалось прочитать страницу чата"))?;
    let done = !comments["pageInfo"]["hasNextPage"].as_bool().ok_or(crate::t("Статус истории чата неизвестен"))?;
    let mut messages = Vec::with_capacity(edges.len());
    for e in edges {
        let x = &e["node"];
        let text: String = x["message"]["fragments"].as_array().into_iter().flatten()
            .filter_map(|p| p["text"].as_str()).collect();
        let user = &x["commenter"];
        let author = user["id"].as_str().filter(|v| !v.is_empty()).or_else(|| user["login"].as_str()).unwrap_or_default();
        let at=x["contentOffsetSeconds"].as_u64().ok_or(crate::t("Нет времени сообщения чата"))?;
        messages.push((at, author.to_owned(), text));
    }
    let cursor = edges.last().and_then(|e| e["cursor"].as_str())
        .filter(|s| !s.is_empty()).map(str::to_owned);
    Ok(Some(ChatPage { messages, cursor, done }))
}

pub fn vod_chat_page(id: &str, offset: u64) -> R<Option<Vec<ChatMessage>>> {
    Ok(chat_page(id, offset, None)?.map(|p| p.messages))
}

/// Сообщения чата записи на отрезке [start, end).
pub fn vod_chat_range(id: &str, start: u64, end: u64, stop: &AtomicBool) -> ChatRange {
    let mut offset_only = false;
    read_chat_range(start, end, stop, |off, cursor| {
        let result = chat_page(id, off, cursor);
        if cursor.is_some() && !matches!(&result, Ok(Some(_))) {
            offset_only = true;
        }
        result.map(|page| page.map(|mut p| {
            if offset_only { p.cursor = None; }
            p
        }))
    })
}

fn read_chat_range(start: u64, end: u64, stop: &AtomicBool,
    mut fetch: impl FnMut(u64, Option<&str>) -> R<Option<ChatPage>>) -> ChatRange {
    let mut out = vec![];
    let mut gaps = vec![];
    let mut off = start;
    let mut cursor: Option<String> = None;
    let mut tried = HashSet::new();
    while off < end && !stop.load(Ordering::Relaxed) {
        let page = match fetch(off, cursor.as_deref()) {
            Ok(Some(p)) if !p.messages.is_empty() => p,
            Ok(Some(p)) if p.done => break,
            _ if cursor.is_some() => {
                gaps.push((off,off+1));
                off += 1;
                cursor = None;
                tried.clear();
                continue;
            }
            _ => { gaps.push((off,end)); break; }
        };
        let last = page.messages.iter().map(|x| x.0).max().unwrap();
        if last < off && cursor.is_none() { gaps.push((off,end)); break; }
        out.extend(page.messages.into_iter().filter(|(t, _, _)| *t >= start && *t < end));
        if page.done || last >= end { break; }
        // В одной секунде может быть больше одной страницы. Если Twitch
        // повторяет курсор или не даёт его использовать, движемся по времени.
        if last == off && tried.len() < 128
            && let Some(next) = page.cursor.filter(|c| tried.insert(c.clone())) {
            cursor = Some(next);
            continue;
            }
        if last <= off { gaps.push((off,off+1)); }
        off = last.max(off + 1);
        cursor = None;
        tried.clear();
    }
    // Соседние страницы перекрываются. Убираем дубликаты внутри секунды
    // без копии всех текстов и с сохранением порядка реакций.
    out.sort_by_key(|x| x.0);
    let mut keep = Vec::with_capacity(out.len());
    let mut seen = HashSet::new();
    for group in out.chunk_by(|a, b| a.0 == b.0) {
        seen.clear();
        keep.extend(group.iter().map(|msg| seen.insert(msg)));
    }
    let mut keep = keep.into_iter();
    out.retain(|_| keep.next().unwrap());
    ChatRange { messages:out, gaps }
}

// ---------- смайлики 7TV ----------

pub fn seventv_emotes(user_id: &str) -> HashSet<String> {
    let (site, user_id) = match user_id.strip_prefix(crate::kick::CLIP_PREFIX) {
        Some(id) => ("kick", id),
        None => ("twitch", user_id),
    };
    let mut names = HashSet::new();
    for (url, path) in [
        (format!("https://7tv.io/v3/users/{site}/{user_id}"), vec!["emote_set", "emotes"]),
        ("https://7tv.io/v3/emote-sets/global".to_string(), vec!["emotes"]),
    ] {
        if let Ok(mut d) = get_json(&url) {
            for k in path {
                d = d.get(k).cloned().unwrap_or(Value::Null);
            }
            for e in d.as_array().cloned().unwrap_or_default() {
                let nm = s(&e, "name");
                if !nm.is_empty() {
                    names.insert(nm);
                }
            }
        }
    }
    names
}

// ---------- живой чат ----------

/// Keep the stable voting identity separate from the public name shown in a clip.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct LiveChatEvent {
    pub author: String,
    pub name: String,
    pub text: String,
    pub moderator: bool,
    pub color: Option<[u8; 3]>,
    pub sent_ms: Option<i64>,
}

pub(crate) fn chat_color(value: &str) -> Option<[u8; 3]> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|c| c.is_ascii_hexdigit()) { return None; }
    let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}

/// Анонимное чтение чата в отдельном потоке. on_message вызывается на каждое сообщение.
pub fn live_chat(login: String, stop: Arc<AtomicBool>, on_message: impl Fn(&str) + Send + 'static) {
    live_chat_status(login,stop,Default::default(),on_message);
}

pub fn live_chat_status(login: String, stop: Arc<AtomicBool>, online:Arc<AtomicBool>, on_message: impl Fn(&str) + Send + 'static) {
    let start=Instant::now();
    let filter=std::cell::RefCell::new(crate::score::ChatFilter::default());
    live_chat_events(login,stop,online,move |msg| {
        if !crate::score::contains_link(&msg.text) && filter.borrow_mut().accept(start.elapsed().as_secs_f64(),&msg.author) {
            on_message(&msg.text);
        }
    });
}

pub(crate) fn live_chat_events(login:String, stop:Arc<AtomicBool>, online:Arc<AtomicBool>,
    on_message:impl Fn(LiveChatEvent) + Send + 'static) {
    if crate::channel_filter::blocked(&login) {
        online.store(false, Ordering::Release);
        return;
    }
    if crate::youtube_live::is(&login) {
        return crate::youtube_live::live_chat(login, stop, online, on_message);
    }
    if crate::kick::is(&login) {
        return crate::kick::live_chat(login, stop, online, on_message);
    }
    std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            if crate::proxy::configured(){std::thread::sleep(Duration::from_millis(450)); continue;}
            let _ = chat_loop(&login, &stop, &online, &on_message);
            online.store(false,Ordering::Release);
            for _ in 0..50 {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    });
}

fn chat_loop(login: &str, stop: &AtomicBool, online:&AtomicBool, on_message: &impl Fn(LiveChatEvent)) -> std::io::Result<()> {
    if login.is_empty() || login.len() > 25 || !login.bytes().all(|b|b.is_ascii_alphanumeric() || b == b'_') {
        return Err(std::io::Error::other(crate::t("Некорректное имя канала Twitch")));
    }
    if crate::proxy::configured() {
        return Err(std::io::Error::other(crate::t("IRC Twitch не поддерживает прокси; прямое соединение отключено")));
    }
    let tcp = TcpStream::connect(("irc.chat.twitch.tv", 6697))?;
    tcp.set_read_timeout(Some(Duration::from_secs(1)))?;
    let conn = native_tls::TlsConnector::new().map_err(std::io::Error::other)?;
    let mut tls = conn.connect("irc.chat.twitch.tv", tcp).map_err(std::io::Error::other)?;
    let nick = format!("justinfan{}", 10000 + rand::random::<u32>() % 89999);
    tls.write_all(format!("CAP REQ :twitch.tv/tags twitch.tv/commands\r\nNICK {nick}\r\nJOIN #{login}\r\n").as_bytes())?;
    let mut rd = BufReader::new(tls);
    let mut last = Instant::now();
    let mut line = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        let remaining=(64 * 1024usize).saturating_sub(line.len());
        if remaining == 0 {return Err(std::io::Error::other(crate::t("Слишком длинная строка чата Twitch")));}
        match std::io::Read::by_ref(&mut rd).take(remaining as u64).read_until(b'\n', &mut line) {
            Ok(0) => return Ok(()),
            Ok(_) => {
                if !line.ends_with(b"\n"){return Err(std::io::Error::other(crate::t("Неполная строка чата Twitch")));}
                last = Instant::now();
                let l = String::from_utf8_lossy(&line).trim_end().to_string();
                line.clear();
                if l.contains(" 366 ") || l.contains(" PRIVMSG #") || l.contains(" JOIN #") {
                    online.store(true,Ordering::Release);
                }
                if l.starts_with("PING") {
                    rd.get_mut().write_all(b"PONG :tmi.twitch.tv\r\n")?;
                } else if let Some(msg) = irc_message(&l,login) {
                    on_message(msg);
                }
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                if last.elapsed() > Duration::from_secs(400) {
                    return Ok(());
                }
            }
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn irc_message(line:&str, login:&str)->Option<LiveChatEvent> {
    let (tags, raw)=if let Some(tagged)=line.strip_prefix('@') {tagged.split_once(' ')?} else {("",line)};
    let (prefix,body)=raw.strip_prefix(':')?.split_once(" PRIVMSG #")?;
    if prefix.contains(' ') {return None;}
    let (channel,text)=body.split_once(" :")?;
    if !channel.eq_ignore_ascii_case(login){return None;}
    let nick=prefix.split_once('!')?.0;
    let tag=|key:&str| tags.split(';').filter_map(|s|s.split_once('=')).find_map(|(k,v)|(k==key).then_some(v));
    let author=tag("user-id").filter(|s|!s.is_empty()).unwrap_or(nick);
    // Shared-chat badges from the other channel must not authorize its moderators here.
    let shared=tag("source-room-id").is_some_and(|id|!id.is_empty() && Some(id)!=tag("room-id"));
    let moderator=!shared && (tag("mod")==Some("1") || tag("badges").is_some_and(|b|
        b.split(',').any(|role|matches!(role,"moderator/1"|"broadcaster/1"))));
    Some(LiveChatEvent {
        author: author.into(),
        name: tag("display-name").filter(|s|!s.trim().is_empty()).unwrap_or(nick).into(),
        text: text.into(),
        moderator,
        color: tag("color").and_then(chat_color),
        sent_ms: tag("tmi-sent-ts").and_then(|s|s.parse().ok()),
    })
}

#[test]
fn irc_viewer_identity_and_permissions_come_from_server_tags() {
    let msg=":a!a@a.tmi.twitch.tv PRIVMSG #chan :!clip mod=1";
    let plain = irc_message(msg,"chan").unwrap();
    assert_eq!(plain,LiveChatEvent { author:"a".into(), name:"a".into(), text:"!clip mod=1".into(), ..Default::default() });
    let tagged = irc_message(&format!("@user-id=37;mod=1;display-name=Юля;color=#fa20C4;tmi-sent-ts=1700000000123 {msg}"),"chan").unwrap();
    assert_eq!((tagged.author.as_str(),tagged.name.as_str(),tagged.moderator),("37","Юля",true));
    assert_eq!((tagged.color,tagged.sent_ms),(Some([250,32,196]),Some(1700000000123)));
    assert!(!irc_message(&format!("@mod=1;room-id=1;source-room-id=2 {msg}"),"chan").unwrap().moderator);
    assert_eq!(irc_message(&format!("@user-id=37;display-name=;color=#zzzzzz {msg}"),"chan").unwrap().name,"a");
    assert!(irc_message(msg,"other").is_none());
    assert!(irc_message(&format!(":x NOTICE :{msg}"),"chan").is_none());
}

// ---------- аккаунт пользователя: клипы на Twitch ----------

#[derive(Clone, Default)]
pub struct TokenInfo {
    pub token: String,
    pub login: String,
    pub client_id: String,
    pub user_id: String,
    pub refresh_token: String,
    pub scopes: Vec<String>,
}

fn twitch_auth_header(prefix: &str, token: &str) -> R<ureq::http::HeaderValue> {
    let mut value = ureq::http::HeaderValue::from_str(&format!("{prefix} {token}"))
        .map_err(|_| crate::t("Неверный формат токена Twitch.").to_string())?;
    value.set_sensitive(true);
    Ok(value)
}

fn validate_token(token: &str) -> R<Option<TokenInfo>> {
    let mut t = token.trim().to_string();
    if t.to_lowercase().starts_with("oauth:") {
        t = t[6..].to_string();
    }
    if t.is_empty() || t.len() > 8192 || t.bytes().any(|b| b.is_ascii_control()) {
        return Ok(None);
    }
    // Never render underlying request/body errors: they may include sensitive input.
    // Send the authorization header only to the official validation origin.
    let mut r = agent().get("https://id.twitch.tv/oauth2/validate").config().max_redirects(0).timeout_global(Some(Duration::from_secs(10))).build()
        .header("Authorization", twitch_auth_header("OAuth", &t)?).call()
        .map_err(|_| crate::t("Не удалось связаться с Twitch. Проверь подключение и повтори.").to_string())?;
    match r.status().as_u16() {
        200 => {}
        400 | 401 | 403 => return Ok(None),
        _ => return Err(crate::t("Twitch не ответил на проверку токена. Попробуй позже.").into()),
    }
    let d: Value = r.body_mut().read_json().map_err(|_| crate::t("Twitch вернул неожиданный ответ. Попробуй позже.").to_string())?;
    Ok(Some(TokenInfo {
        token: t,
        login: s(&d, "login"),
        client_id: s(&d, "client_id"),
        user_id: s(&d, "user_id"),
        refresh_token: String::new(),
        scopes: d["scopes"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
    }))
}

pub struct TwClip {
    accepted: Instant,
    asked: Option<f64>,
    pub id: String,
    pub edit_url: String,
    pub url: String,
}

/// На сколько десятых секунды клип на Twitch выходит короче, чем его просили. Twitch стабильно отдаёт
/// меньше: по замерам тестировщика 27 с вместо 36 и 19 вместо 28. Начинаем с этих 9 с, дальше значение
/// подстраивается по реальной длине каждого созданного клипа.
static CLIP_SHORT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(90);

/// Создаёт клип на Twitch от имени владельца токена.
/// `title` – название клипа на Twitch (только при создании: переименовать клип потом Twitch не даёт),
/// `extra` – сколько секунд прошло на распознавание речи: Twitch берёт последние секунды, клип просим длиннее.
#[derive(Clone)]
pub(crate) struct ClipClient {
    http: ureq::Agent,
    endpoint: String,
    #[cfg(test)]
    simulated_clock: bool,
}

impl ClipClient {
    pub(crate) fn new() -> Self {
        Self {http:agent(),endpoint:"https://api.twitch.tv/helix/clips".into(),#[cfg(test)] simulated_clock:false}
    }
    #[cfg(test)]
    pub(crate) fn fixture(endpoint:String)->Self {
        Self {http:tests::fixture_agent(),endpoint,simulated_clock:true}
    }
    pub(crate) fn create(&self, token:&str, client:&str, broadcaster:&str, duration:Option<u32>, title:Option<&str>, extra:f64, allowed:impl Fn()->bool)->Result<TwClip,oauth::Reject> {
        create_clip_at(&self.http,&self.endpoint,token,client,broadcaster,duration,title,extra,allowed)
    }
    pub(crate) fn confirm(&self, token:&str, client:&str, clip:&TwClip, allowed:impl Fn()->bool)->Result<bool,&'static str> {
        #[cfg(test)]
        if self.simulated_clock {
            return confirm_clip_at(&self.http,&self.endpoint,token,client,clip,allowed,||Duration::ZERO,|_|{});
        }
        confirm_clip_at(&self.http,&self.endpoint,token,client,clip,allowed,||clip.accepted.elapsed(),std::thread::sleep)
    }
}

fn create_clip_at(http: &ureq::Agent, endpoint: &str, token: &str, client: &str, broadcaster: &str,
    duration: Option<u32>, title: Option<&str>, extra: f64, allowed: impl Fn() -> bool) -> Result<TwClip,oauth::Reject> {
    // просим с запасом на то, что Twitch срежет; длиннее 60 с он клипы не делает
    let short = CLIP_SHORT.load(Ordering::Relaxed) as f64 / 10.0;
    // Twitch берёт последние секунды перед запросом, а запрос уходит через LATE секунд после конца момента:
    // без этой добавки у клипа на Twitch срезалось начало момента
    const LATE: f64 = 6.0;
    let asked = duration.map(|d| (d as f64 + LATE + short + extra.max(0.0)).clamp(5.0, 60.0));
    if broadcaster.is_empty() || client.is_empty() { return Err(crate::t("нет идентификатора канала или приложения Twitch").into()); }
    let authorization = twitch_auth_header("Bearer", token)?;
    let call = |with_dur: bool, with_title: bool| -> R<_> {
        if !allowed() { return Err(crate::t("публикация отменена. Настройки изменились или автоклипы остановлены").into()); }
        let mut url = format!("{endpoint}?{}", query(&[("broadcaster_id",broadcaster)]));
        if let (true, Some(d)) = (with_dur, asked) {
            url += &format!("&duration={d:.1}");
        }
        if let (true, Some(t)) = (with_title, title.filter(|t| !t.trim().is_empty())) {
            url += &format!("&{}", query(&[("title", t)]));
        }
        http.post(&url).config().max_redirects(0).timeout_global(Some(Duration::from_secs(10))).build()
            .header("Authorization", authorization.clone()).header("Client-Id", client).send_empty()
            .map_err(|_| crate::t("Не удалось получить ответ Twitch; повторная публикация не выполняется во избежание дубля.").to_string())
    };
    let mut r = call(true, true)?;
    // Twitch не принял название (например, запрещённые слова): клип важнее, создаём без него
    if r.status().as_u16() == 400 && title.is_some() {
        r = call(true, false)?;
    }
    // Twitch не принял длину: клип выйдет своей длины по умолчанию, по нему запас подстраивать нельзя
    let mut asked = asked;
    if r.status().as_u16() == 400 && duration.is_some() {
        r = call(false, false)?;
        asked = None;
    }
    let code = r.status().as_u16();
    let d: Value = r.body_mut().read_json().unwrap_or(Value::Null);
    match code {
        400 => return Err(crate::t("Twitch отклонил параметры или клипы недоступны для этой категории").into()),
        401 => return Err(oauth::Reject::Unauthorized),
        403 => return Err(crate::t("нет доступа, проверь ограничения клипов на канале").into()),
        404 => return Err(crate::t("стример не в эфире").into()),
        429 => return Err(crate::t("превышен лимит запросов Twitch").into()),
        200 | 202 => {}
        c => return Err(crate::tf!("Twitch отказал ({c}).").into()),
    }
    let x = &d["data"][0];
    let id = s(x, "id");
    if id.is_empty() || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c==b'-' || c==b'_') {
        return Err(crate::t("Twitch не вернул клип").into());
    }
    Ok(TwClip { accepted: Instant::now(), asked, edit_url: s(x, "edit_url"), url: format!("https://clips.twitch.tv/{id}"), id })
}

#[derive(Debug,PartialEq)]
enum Check {
    Found(Option<f64>),
    Pending,
    Retry,
    Stop(&'static str),
}

fn clip_response(code: u16, body: &Value, id: &str) -> Check {
    match code {
        401 => Check::Stop(crate::t("подключи аккаунт Twitch заново")),
        403 => Check::Stop(crate::t("нет доступа к проверке")),
        429 => Check::Stop(crate::t("превышен лимит запросов Twitch")),
        200 => match body["data"].as_array() {
            Some(rows) if rows.is_empty() => Check::Pending,
            Some(rows) => rows.iter().find(|row| row["id"].as_str()==Some(id))
                .map(|row| Check::Found(row["duration"].as_f64().filter(|v| *v>0.0)))
                .unwrap_or(Check::Retry),
            None => Check::Retry,
        },
        _ => Check::Retry,
    }
}

// The current Helix reference allows 60s for asynchronous publication. The older
// clips guide says 15s; slow responses must not discard a real clip.
// Repeat only GET, never an accepted or ambiguous POST.
const CLIP_CHECKS: [u64; 8] = [2,5,10,15,25,40,50,60];
fn poll_clip(mut elapsed: impl FnMut()->Duration, mut check: impl FnMut(Duration)->Check)
    -> Result<Option<Option<f64>>, &'static str> {
    for second in CLIP_CHECKS {
        let age=elapsed();
        if second<60 && age>=Duration::from_secs(second) { continue; }
        match check(Duration::from_secs(second).saturating_sub(age)) {
            Check::Found(length)=>return Ok(Some(length)),
            Check::Stop(reason)=>return Err(reason),
            Check::Pending if second==60=>return Ok(None),
            Check::Pending | Check::Retry=>{}
        }
    }
    Err(crate::t("ошибка сети или ответа Twitch"))
}


fn confirm_clip_at(http: &ureq::Agent, endpoint: &str, token: &str, client: &str, clip: &TwClip,
    allowed: impl Fn()->bool, elapsed: impl FnMut()->Duration, mut sleep: impl FnMut(Duration))
    -> Result<bool, &'static str> {
    let header=twitch_auth_header("Bearer",token).map_err(|_|crate::t("подключи Twitch заново"))?;
    let url=format!("{endpoint}?{}",query(&[("id",&clip.id)]));
    let found=poll_clip(elapsed, |wait| {
        // Check cancellation even while waiting to avoid a long blocked shutdown.
        let mut remaining=wait;
        while !remaining.is_zero() {
            if !allowed() { return Check::Stop(crate::t("проверка отменена")); }
            let step=remaining.min(Duration::from_millis(250));
            sleep(step);
            remaining=remaining.saturating_sub(step);
        }
        if !allowed() { return Check::Stop(crate::t("проверка отменена")); }
        let Ok(mut r)=http.get(&url).config().max_redirects(0)
            .timeout_global(Some(Duration::from_secs(4))).build()
            .header("Authorization",header.clone()).header("Client-Id",client).call()
            else { return Check::Retry; };
        let code=r.status().as_u16();
        let body=if code==200 {r.body_mut().read_json().unwrap_or(Value::Null)} else {Value::Null};
        clip_response(code,&body,&clip.id)
    })?;
    if let (Some(asked),Some(Some(real)))=(clip.asked,found) {
        let miss=((asked-real)*10.0).max(0.0) as i64;
        if miss<=150 {
            let old=CLIP_SHORT.load(Ordering::Relaxed);
            CLIP_SHORT.store((old*3+miss)/4,Ordering::Relaxed);
        }
    }
    Ok(found.is_some())
}

#[test]
fn clip_confirmation_requires_matching_id() {
    let data=json!({"data":[{"id":"abc","duration":12.5}]});
    assert_eq!(clip_response(200,&data,"abc"),Check::Found(Some(12.5)));
    assert_eq!(clip_response(200,&data,"other"),Check::Retry);
    assert_eq!(clip_response(200,&json!({"data":[]}),"abc"),Check::Pending);
    assert!(matches!(clip_response(401,&data,"abc"),Check::Stop(_)));
    assert!(matches!(clip_response(429,&data,"abc"),Check::Stop(_)));
}

#[test]
fn clip_confirmation_handles_delays_and_network_failures() {
    let mut replies=[Check::Pending,Check::Retry,Check::Found(None)].into_iter();
    assert_eq!(poll_clip(||Duration::ZERO, |_|replies.next().unwrap()),Ok(Some(None)));
    assert_eq!(poll_clip(||Duration::ZERO, |_|Check::Pending),Ok(None));
    assert!(poll_clip(||Duration::ZERO, |_|Check::Retry).is_err());
    let mut waits=vec![];
    assert_eq!(poll_clip(||Duration::from_secs(61), |wait|{waits.push(wait);Check::Pending}),Ok(None));
    assert_eq!(waits,[Duration::ZERO]);
    let mut checks=0;
    assert_eq!(poll_clip(||Duration::ZERO, |_|{ checks+=1; if checks==7 {Check::Found(None)} else {Check::Pending} }),Ok(Some(None)));
    assert_eq!(checks,7);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // Exercise the real HTTP client, request construction, rejection fallbacks,
    // and Get Clips confirmation without creating public clips or using a real token.
    pub(crate) fn clip_http_fixture(responses: Vec<(u16, &'static str)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let server=std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let endpoint=format!("http://{}/helix/clips",server.local_addr().unwrap());
        server.set_nonblocking(true).unwrap();
        let j=std::thread::spawn(move || {
            let mut requests=vec![];
            for (status,body) in responses {
                let until=Instant::now()+Duration::from_secs(8);
                let mut stream=loop {match server.accept() {
                    Ok((socket,_))=>break socket,
                    Err(e) if e.kind()==std::io::ErrorKind::WouldBlock && Instant::now()<until=>std::thread::sleep(Duration::from_millis(5)),
                    Err(e)=>panic!("fixture accept: {e}"),
                }};
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(12))).unwrap();
                let mut line=String::new();
                let mut reader=BufReader::new(&stream);
                loop {
                    let mut part=String::new();
                    let n=reader.read_line(&mut part).unwrap();
                    if n==0 || part=="\r\n" { break; }
                    line.push_str(&part);
                }
                drop(reader);
                requests.push(line);
                if status!=0 {
                    write!(stream,"HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
                }
            }
            requests
        });
        (endpoint,j)
    }

    pub(crate) fn fixture_agent()->ureq::Agent {
        ureq::Agent::config_builder().proxy(None).http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(15))).build().into()
    }

    #[test]
    fn recording_http_playlist_refreshes_exactly_once_and_rejects_bad_data() {
        const M3U8: &str = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=400,RESOLUTION=1280x720\nchild.m3u8";
        let http = fixture_agent();
        for (replies, expected) in [
            (vec![(403,""),(200,M3U8)], None),
            (vec![(403,""),(403,"secret-fixture")], Some("HTTP 403")),
            (vec![(401,"secret-fixture")], Some("HTTP 401")),
            (vec![(200,"secret-fixture")], Some("пустой плейлист")),
            (vec![(0,"")], Some("соединение")),
        ] {
            let count = replies.len();
            let (endpoint, server) = clip_http_fixture(replies);
            let mut issued = 0;
            let result = twitch_playlist(|| {
                issued += 1;
                Ok(format!("{endpoint}/{issued}/index.m3u8?token=secret-fixture"))
            }, |url| read_playlist(&http,url));
            let requests = server.join().unwrap();
            assert_eq!(issued, count);
            assert_eq!(requests.len(), count);
            if let Some(message) = expected {
                let reason = result.unwrap_err();
                assert!(reason.contains(message) && !reason.contains("secret-fixture"));
            } else {
                assert!(result.unwrap()[0].2.ends_with("/2/child.m3u8"));
            }
        }
        let mut count = 0;
        let reason = twitch_playlist(|| { count += 1; Err(GQL_FORBIDDEN.into()) }, |_| panic!("no grant")).unwrap_err();
        assert_eq!(count,1);
        assert_eq!(reason,GQL_FORBIDDEN);
    }

    #[test]
    fn live_clip_http_posts_once_and_confirms_matching_id_after_delays() {
        let (endpoint,server)=clip_http_fixture(vec![
            (202,r#"{"data":[{"id":"Fixture-Clip","edit_url":"https://clips.twitch.tv/Fixture-Clip/edit"}]}"#),
            (200,r#"{"data":[]}"#), (503,"{}"), (200,r#"{"data":[{"id":"another"}]}"#),
            (200,r#"{"data":[{"id":"Fixture-Clip","duration":30.5}]}"#),
        ]);
        let http=fixture_agent();
        let c=create_clip_at(&http,&endpoint,"synthetic","fixture-client","123",Some(20),Some("Тест & title"),0.,||true).unwrap();
        assert_eq!(c.id,"Fixture-Clip");
        assert!(confirm_clip_at(&http,&endpoint,"synthetic","fixture-client",&c,||true,||Duration::ZERO,|_|{}).unwrap());
        let requests=server.join().unwrap();
        assert_eq!(requests.len(),5);
        assert!(requests[0].starts_with("POST /helix/clips?broadcaster_id=123&duration="));
        assert!(requests[0].contains("&title=") && requests[0].contains("%26"));
        assert!(requests[0].to_ascii_lowercase().contains("authorization: bearer synthetic"));
        assert!(requests[0].to_ascii_lowercase().contains("client-id: fixture-client"));
        assert!(requests[1..].iter().all(|r|r.starts_with("GET /helix/clips?id=Fixture-Clip ")));
    }

    #[test]
    fn live_clip_http_fallback_only_for_definitive_rejection_and_respects_cancellation() {
        let accepted=r#"{"data":[{"id":"ok"}]}"#;
        let (endpoint,server)=clip_http_fixture(vec![(400,"{}"),(400,"{}"),(202,accepted)]);
        let http=fixture_agent();
        assert!(create_clip_at(&http,&endpoint,"synthetic","fixture-client","123",Some(20),Some("title"),0.,||true).is_ok());
        let requests=server.join().unwrap();
        assert!(requests[0].contains("&title=") && requests[0].contains("&duration="));
        assert!(!requests[1].contains("&title=") && requests[1].contains("&duration="));
        assert!(!requests[2].contains("&title=") && !requests[2].contains("&duration="));
        let (endpoint,server)=clip_http_fixture(vec![(400,"{}")]);
        let checks=std::cell::Cell::new(0);
        let result=create_clip_at(&http,&endpoint,"synthetic","fixture-client","123",Some(20),Some("title"),0.,||{checks.set(checks.get()+1); checks.get()==1});
        assert!(result.err().unwrap().to_string().contains("отменена"));
        assert_eq!(server.join().unwrap().len(),1);
        for (code,text) in [(401,"Войди снова"),(403,"нет доступа"),(404,"не в эфире"),(429,"лимит"),(503,"503"),(0,"повторная публикация не выполняется")] {
            let (endpoint,server)=clip_http_fixture(vec![(code,"{}")]);
            let result=create_clip_at(&http,&endpoint,"synthetic","fixture-client","123",Some(20),Some("title"),0.,||true);
            assert_eq!(matches!(&result, Err(oauth::Reject::Unauthorized)),code==401);
            assert!(result.err().unwrap().to_string().contains(text),"status {code}");
            assert_eq!(server.join().unwrap().len(),1);
        }
    }

    #[test]
    fn live_clip_http_timeout_and_invalid_success_do_not_create_links() {
        let http=fixture_agent();
        let (endpoint,server)=clip_http_fixture(vec![(202,r#"{"data":[{"id":"ok"}]}"#),(200,r#"{"data":[]}"#)]);
        let c=create_clip_at(&http,&endpoint,"synthetic","fixture-client","123",Some(20),None,0.,||true).unwrap();
        assert!(!confirm_clip_at(&http,&endpoint,"synthetic","fixture-client",&c,||true,||Duration::from_secs(60),|_|{}).unwrap());
        assert_eq!(server.join().unwrap().len(),2);
        let (endpoint,server)=clip_http_fixture(vec![(202,r#"{"data":[{}]}"#)]);
        assert!(create_clip_at(&http,&endpoint,"synthetic","fixture-client","123",Some(20),None,0.,||true).is_err());
        assert_eq!(server.join().unwrap().len(),1);
    }

    #[test]
    fn auth_header_is_sensitive_and_invalid_header_error_contains_no_token() {
        let marker = "SYNTHETIC_TWITCH_HTTP_FIXTURE";
        let auth = twitch_auth_header("Bearer", marker).unwrap();
        assert!(auth.is_sensitive());
        assert!(!format!("{auth:?}").contains(marker));
        assert!(!twitch_auth_header("OAuth", &format!("{marker}\ninvalid")).unwrap_err().contains(marker));
    }

    fn test_page(messages: Vec<ChatMessage>) -> ChatPage {
        ChatPage { messages, cursor: None, done: false }
    }

    #[test]
    fn chat_reads_a_thousand_reactions_in_one_second() {
        let mut calls = 0;
        let msgs = read_chat_range(0, 300, &AtomicBool::new(false), |off, cursor| {
            assert_eq!(off, 0);
            let first = cursor.unwrap_or("0").parse::<usize>().unwrap();
            calls += 1;
            let messages = (first..first+50).map(|i| (0, i.to_string(), "KEKW".into())).collect();
            Ok(Some(ChatPage { messages, cursor: Some((first+50).to_string()), done: first == 950 }))
        });
        assert_eq!(calls, 20);
        assert!(msgs.gaps.is_empty());
        assert_eq!(msgs.messages.len(), 1000);
        assert_eq!(msgs.messages[999].1, "999");
    }

    #[test]
    fn chat_recovers_from_repeated_or_unavailable_cursor() {
        for denied in [true, false] {
            let mut calls = 0;
            let msgs = read_chat_range(0, 2, &AtomicBool::new(false), |off, cursor| {
                calls += 1;
                assert!(calls <= 3);
                if denied && cursor.is_some() { return Ok(None); }
                let messages = vec![(off, "a".into(), "GG".into())];
                Ok(Some(ChatPage { messages, cursor: Some("repeat".into()), done: off == 1 }))
            });
            assert_eq!(calls, 3);
            assert_eq!(msgs.gaps, [(0,1)]);
            assert_eq!(msgs.messages.len(), 2);
            assert_eq!(msgs.messages[1].0, 1);
        }
    }

    #[test]
    fn chat_stops_on_stale_page() {
        let mut offsets=vec![];
        let msgs=read_chat_range(600,900,&AtomicBool::new(false),|off, _| {
            offsets.push(off);
            assert!(offsets.len()<=3);
            Ok(Some(test_page(vec![(605,"user".into(),"последнее".into())])))
        });
        assert_eq!(offsets,[600,605,606]);
        assert_eq!(msgs.messages,[(605,"user".into(),"последнее".to_owned())]);
        assert_eq!(msgs.gaps,[(605,606),(606,900)]);
    }

    #[test]
    fn chat_keeps_boundary_messages_and_skips_next_range() {
        let msgs=read_chat_range(0,300,&AtomicBool::new(false),|off, _| {
            Ok(Some(test_page(if off==0 {vec![(5,"u".into(),"a".into())]} else {vec![(5,"u".into(),"a".into()),(5,"b".into(),"a".into()),(300,"u".into(),"next".into())]})))
        });
        assert!(msgs.gaps.is_empty());
        assert_eq!(msgs.messages.len(),2);
        assert_eq!(msgs.messages[1].1,"b");
    }

    #[test]
    fn chat_preserves_partial_coverage_and_real_silence() {
        let stop=AtomicBool::new(false);
        let partial=read_chat_range(0,300,&stop,|off,_| {
            if off == 0 { Ok(Some(test_page(vec![(75,"a".into(),"GG".into()),(150,"b".into(),"GG".into())]))) }
            else {Err("timeout".into())}
        });
        assert_eq!(partial.gaps,[(150,300)]);
        assert_eq!(partial.messages.len(),2);
        let empty=read_chat_range(300,600,&stop,|_,_|Ok(Some(ChatPage {messages:vec![],cursor:None,done:true})));
        assert!(empty.messages.is_empty() && empty.gaps.is_empty());
        let offline=read_chat_range(600,900,&stop,|_,_|Ok(None));
        assert_eq!(offline.gaps,[(600,900)]);
    }

    #[test]
    fn logins() {
        assert_eq!(parse_login("https://www.twitch.tv/Buster").as_deref(), Some("buster"));
        assert_eq!(parse_login("@evelone2004").as_deref(), Some("evelone2004"));
        assert_eq!(parse_login("kick.com/xqc").as_deref(), Some("xqc@kick"));
        assert_eq!(parse_login("ник кириллицей"), None);
    }

    #[test]
    fn clip_slugs() {
        assert_eq!(parse_clip_slug("https://clips.twitch.tv/FunnySlug-abc123").as_deref(), Some("FunnySlug-abc123"));
        assert_eq!(parse_clip_slug("https://www.twitch.tv/buster/clip/FunnySlug-abc123?x=1").as_deref(), Some("FunnySlug-abc123"));
        assert_eq!(parse_clip_slug("https://kick.com/xqc/clips/clip_01M93WF7FRB2T6ZQGR31Q8T63Q").as_deref(), Some("kick:clip_01M93WF7FRB2T6ZQGR31Q8T63Q"));
        assert_eq!(parse_clip_slug("https://kick.com/xqc"), None);
        assert_eq!(parse_clip_slug("просто текст"), None);
    }
}
