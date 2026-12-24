//! Доступ к Twitch без ключей: статус эфира, плейлисты, готовые клипы, записи, чат.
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
            Ok(mut r) => match r.body_mut().read_json::<Value>() {
                Ok(mut d) => {
                    if d.get("data").map_or(true, |x| x.is_null()) {
                        if let Some(e) = d.get("errors").and_then(|e| e.get(0)) {
                            return Err(e.get("message").and_then(|m| m.as_str()).unwrap_or("ошибка Twitch").to_string());
                        }
                    }
                    return Ok(d.get_mut("data").map(Value::take).unwrap_or(Value::Null));
                }
                Err(e) => last = e.to_string(),
            },
            Err(e) => last = e.to_string(),
        }
        if attempt + 1 < attempts { std::thread::sleep(Duration::from_secs(1 + attempt)); }
    }
    Err(format!("Twitch не отвечает: {last}"))
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn n(v: &Value, k: &str) -> u64 {
    v.get(k).and_then(|x| x.as_u64().or_else(|| x.as_f64().map(|f| f as u64))).unwrap_or(0)
}

/// Логин из ника или ссылки twitch.tv/ник.
pub fn parse_login(text: &str) -> Option<String> {
    if let Some(yt) = crate::youtube_live::parse_login(text) { return Some(yt); }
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
      videoPlaybackAccessToken(id:$vodID,params:{platform:"web",playerBackend:"mediaplayer",playerType:$playerType})@include(if:$isVod){value signature}}"#;
    let d = gql(q, json!({"login": login.unwrap_or(""), "isLive": login.is_some(), "vodID": vod.unwrap_or(""), "isVod": vod.is_some(), "playerType": "embed"}))?;
    let t = if d["streamPlaybackAccessToken"].is_object() { &d["streamPlaybackAccessToken"] } else { &d["videoPlaybackAccessToken"] };
    if !t.is_object() {
        return Err("Twitch не выдал доступ к видео".into());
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

fn variants(master: &str) -> R<Vec<Variant>> {
    let (code, text) = get_text(master)?;
    if code != 200 {
        return Err(format!("плейлист недоступен ({code})"));
    }
    parse_variants(master, &text)
}

fn parse_variants(master: &str, text: &str) -> R<Vec<Variant>> {
    let base = url::Url::parse(master).map_err(|_| "Некорректный адрес плейлиста.")?;
    let mut pending = false;
    let re_name = regex::Regex::new(r#"NAME="([^"]+)""#).unwrap();
    let re_res = regex::Regex::new(r"RESOLUTION=\d+x(\d+)").unwrap();
    let re_rate = regex::Regex::new(r"(?:[:,])BANDWIDTH=(\d+)").unwrap();
    let mut bandwidth = 0;
    let re_vid = regex::Regex::new(r#"VIDEO="([^"]+)""#).unwrap();
    let (mut out, mut name, mut height) = (vec![], None::<String>, 0u32);
    for line in text.lines().map(str::trim) {
        if line.starts_with("#EXT-X-MEDIA") {
            name = re_name.captures(line).map(|m| m[1].to_string());
        } else if line.starts_with("#EXT-X-STREAM-INF") {
            pending = true;
            bandwidth = re_rate.captures(line).and_then(|m| m[1].parse().ok()).unwrap_or(0);
            height = re_res.captures(line).and_then(|m| m[1].parse().ok()).unwrap_or(0);
            if name.is_none() {
                name = re_vid.captures(line).map(|m| m[1].to_string());
            }
        } else if pending && !line.is_empty() && !line.starts_with('#') {
            pending = false;
            if let Ok(uri) = base.join(line) {
                if matches!(uri.scheme(), "http" | "https") {
                    out.push((name.take().unwrap_or_default(), height, uri.into(), bandwidth));
                }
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
    if crate::youtube_live::is(login) { return crate::youtube_live::live_urls(login,max_h); }
    if crate::kick::is(login) {
        return Ok(pick(variants(&crate::kick::live_master(login)?)?, max_h));
    }
    let (v, sig) = token(Some(login), None)?;
    let q = query(&[("sig", &sig), ("token", &v), ("allow_source", "true"), ("allow_audio_only", "true"), ("fast_bread", "true"), ("player", "twitchweb"), ("p", &rnd())]);
    Ok(pick(variants(&format!("https://usher.ttvnw.net/api/channel/hls/{login}.m3u8?{q}"))?, max_h))
}

/// Ссылки на запись стрима: (видео, только звук).
pub fn vod_urls(vod: &str, max_h: u32) -> R<(Option<String>, Option<String>)> {
    Ok(pick(vod_variants(vod)?, max_h))
}

pub fn vod_bandwidth(vod: &str, max_h: u32) -> Option<u64> {
    let variants = vod_variants(vod).ok()?;
    let selected = pick(variants.clone(), max_h).0?;
    variants.iter().find(|v| v.2 == selected && v.3 > 0).map(|v| v.3)
}

fn vod_variants(vod: &str) -> R<Vec<Variant>> {
    if crate::kick::is_vod(vod) {
        let master=crate::kick::vod_master(vod)?;
        let mut choices=parse_variants(&master,&crate::kick::playlist(&master)?)?;
        if !choices.iter().any(|v| v.1>0) { choices.push((String::new(),1,master,0)); }
        return Ok(choices);
    }
    let (v, sig) = token(None, Some(vod))?;
    let q = query(&[("sig", &sig), ("token", &v), ("allow_source", "true"), ("allow_audio_only", "true"), ("player", "twitchweb"), ("p", &rnd())]);
    variants(&format!("https://usher.ttvnw.net/vod/{vod}.m3u8?{q}"))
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

pub fn list_vods(login: &str, count: u32) -> R<Vec<Vod>> {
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

pub fn vod_info(id: &str) -> R<Option<Vod>> {
    if crate::kick::is_vod(id) { return crate::kick::vod_info(id); }
    let q = "query($id:ID!){video(id:$id){id title lengthSeconds publishedAt owner{login displayName}}}";
    let d = gql(q, json!({"id": id}))?;
    let v = &d["video"];
    if v.is_null() {
        return Ok(None);
    }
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

pub fn timestamp(s: &str) -> Option<u64> {
    let seconds=chrono::DateTime::parse_from_rfc3339(s).map(|d|d.timestamp()).or_else(|_|{
        chrono::NaiveDateTime::parse_from_str(s,"%Y-%m-%d %H:%M:%S").map(|d|d.and_utc().timestamp())
    }).ok()?;
    u64::try_from(seconds).ok()
}

#[derive(Clone, Debug, Default)]
pub struct TopClip {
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
    if crate::kick::is(login) {
        return crate::kick::top_clips(login, period, count);
    }
    let q = "query($login:String!,$n:Int!,$p:ClipsPeriod!){user(login:$login){clips(first:$n,criteria:{period:$p,sort:VIEWS_DESC}){edges{node{slug title viewCount durationSeconds videoOffsetSeconds createdAt url game{name} broadcast{title}}}}}}";
    let d = gql(q, json!({"login": login, "n": count, "p": period}))?;
    Ok(d["user"]["clips"]["edges"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|e| {
            let x = &e["node"];
            TopClip {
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
    if let Some(m) = re.captures(t) {
        if &m[1] != "embed" {
            return Some(m[1].to_string());
        }
    }
    (!t.contains('/') && !t.contains(' ') && regex::Regex::new(r"^[A-Za-z0-9_-]{8,}$").unwrap().is_match(t)).then(|| t.to_string())
}

/// Один клип по слагу: (данные клипа, логин стримера). None — клипа нет.
pub fn clip_info(slug: &str) -> R<Option<(TopClip, String)>> {
    if slug.starts_with(crate::kick::CLIP_PREFIX) {
        return crate::kick::clip_info(slug);
    }
    let q = "query($slug:ID!){clip(slug:$slug){slug title viewCount durationSeconds videoOffsetSeconds createdAt url game{name} broadcast{title} broadcaster{login}}}";
    let d = gql(q, json!({"slug": slug}))?;
    let x = &d["clip"];
    if x.is_null() {
        return Ok(None);
    }
    let login = s(&x["broadcaster"], "login");
    Ok(Some((
        TopClip {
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

pub fn clip_download_url(slug: &str) -> R<String> {
    clip_download_url_q(slug, 0)
}

/// То же, но не выше `max_h` пикселей по высоте (0 – лучшее). Если ниже ничего нет, берётся самое низкое.
pub fn clip_download_url_q(slug: &str, max_h: u32) -> R<String> {
    if slug.starts_with(crate::kick::CLIP_PREFIX) {
        return crate::kick::clip_download_url(slug);
    }
    let q = r#"query($slug:ID!){clip(slug:$slug){playbackAccessToken(params:{platform:"web",playerBackend:"mediaplayer",playerType:"site"}){signature value} videoQualities{quality sourceURL}}}"#;
    let d = gql(q, json!({"slug": slug}))?;
    let c = &d["clip"];
    let mut q: Vec<Value> = c["videoQualities"].as_array().cloned().unwrap_or_default();
    if q.is_empty() {
        return Err("клип недоступен".into());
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
    let response = agent_long().get(url).call().map_err(|_| "не удалось получить артефакт релиза")?;
    if !response.status().is_success() {
        return Err(format!("сервер релиза ответил {}", response.status().as_u16()));
    }
    let mut reader = response.into_body().into_reader().take(limit.saturating_add(1));
    let mut file = std::fs::OpenOptions::new().write(true).truncate(true).open(path).map_err(|e|e.to_string())?;
    let mut count = 0u64;
    let mut bytes = [0; 65536];
    let start = Instant::now();
    loop {
        if start.elapsed() > Duration::from_secs(30 * 60) { return Err("скачивание прервано по времени".into()); }
        let n = reader.read(&mut bytes).map_err(|_| "ошибка чтения артефакта релиза")?;
        if n == 0 { break; }
        count += n as u64;
        if count > limit { return Err("артефакт релиза превысил опубликованный размер".into()); }
        file.write_all(&bytes[..n]).map_err(|e|e.to_string())?;
        progress(count as f64 / limit as f64);
    }
    if count != limit { return Err("файл скачался не целиком".into()); }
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
    step(format!("Подключаюсь к {}",host_of(url)));
    download_file(url,path,Some(stop),true,|got,total| {
        let mb = got as f64 / 1048576.;
        if total > 0 {
            step(format!("Скачиваю · {mb:.1} из {:.1} МБ · {:.0}%",total as f64 / 1048576.,got as f64 * 100. / total as f64));
        } else {
            step(format!("Скачиваю · {mb:.1} МБ"));
        }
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
        assert!(got.load(Ordering::Relaxed));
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
        return Err(format!("сервер ответил {}", r.status().as_u16()));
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
        let mut last = Instant::now();
        let start = last;
        loop {
            if start.elapsed() > Duration::from_secs(12 * 60 * 60) { return Err("скачивание превысило лимит по времени".into()); }
            if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
                return Err("остановлено".into());
            }
            let k = rd.read(&mut buf).map_err(|e| e.to_string())?;
            if k == 0 {
                break;
            }
            got += k as u64;
            if got > budget || (total > 0 && got > total) { return Err("Скачивание остановлено: файл больше доступного лимита.".into()); }
            f.write_all(&buf[..k]).map_err(|e| crate::store::disk_hint(&e))?;
            if last.elapsed() > Duration::from_millis(150) {
                last = Instant::now();
                report(got,total);
            }
        }
        if stop.is_some_and(|s|s.load(Ordering::Relaxed)) {return Err("остановлено".into())}
        if total > 0 && got != total {
            return Err("файл скачался не целиком".into());
        }
        f.sync_all().map_err(|e| crate::store::disk_hint(&e))
    })()?;
    std::fs::rename(pending.path(), path).map_err(|e| format!("Не удалось сохранить загрузку. {}", crate::store::disk_hint(&e)))?;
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
        Some(p) => format!("Программа идёт через прокси {}: проверь, что VPN-программа запущена, или выключи прокси в настройках Windows", p.rsplit('@').next().unwrap_or("")),
        None => "Похоже, его не пускает провайдер, антивирус или фаервол — попробуй VPN".to_string(),
    };
    format!("нет связи с сервером {}: {own}; через curl тоже нет: {curl}. {hint}", host_of(url))
}

/// Что посоветовать человеку, когда сервер недоступен: зависит от того, идёт ли программа через прокси.
pub fn net_hint() -> String {
    match ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"].iter().find_map(|n| std::env::var(n).ok().filter(|v| !v.is_empty())) {
        Some(p) => format!("Программа идёт через прокси {}: проверь, что VPN-программа запущена, или выключи прокси в настройках Windows", p.rsplit('@').next().unwrap_or("")),
        None => "Похоже, его не пускает провайдер, антивирус или фаервол — попробуй VPN".to_string(),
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
    let mut child = crate::ff::hide(&mut cmd).spawn().map_err(|e| format!("curl не запустился ({e})"))?;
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
            return Err("Скачивание остановлено: файл больше доступного лимита.".into());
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
        return Err(if err.is_empty() { format!("код {}", status.code().unwrap_or(-1)) } else { err });
    }
    if pending.path().metadata().map_err(|e| crate::store::disk_hint(&e))?.len() > budget {
        return Err("Скачивание остановлено: файл больше доступного лимита.".into());
    }
    std::fs::rename(pending.path(), path).map_err(|e| format!("Не удалось сохранить загрузку. {}", crate::store::disk_hint(&e)))
}

// ---------- чат записи ----------

type ChatMessage = (u64, String, String);

struct ChatPage {
    messages: Vec<ChatMessage>,
    cursor: Option<String>,
    done: bool,
}

fn chat_page(id: &str, offset: u64, cursor: Option<&str>) -> R<Option<ChatPage>> {
    // Публичный доступ иногда разрешает только переход по времени.
    let q = "query($id:ID!,$off:Int,$after:Cursor){video(id:$id){comments(contentOffsetSeconds:$off,after:$after){edges{cursor node{contentOffsetSeconds commenter{id login} message{fragments{text}}}} pageInfo{hasNextPage}}}}";
    let vars = match cursor {
        Some(after) => json!({"id": id, "after": after}),
        None => json!({"id": id, "off": offset}),
    };
    let d = gql_limited(q, vars, 2, 8)?;
    let comments = &d["video"]["comments"];
    if comments.is_null() {
        return Ok(None);
    }
    let edges = comments["edges"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut messages = Vec::with_capacity(edges.len());
    for e in edges {
        let x = &e["node"];
        let text: String = x["message"]["fragments"].as_array().into_iter().flatten()
            .filter_map(|p| p["text"].as_str()).collect();
        let user = &x["commenter"];
        let author = user["id"].as_str().filter(|v| !v.is_empty()).or_else(|| user["login"].as_str()).unwrap_or_default();
        messages.push((n(x, "contentOffsetSeconds"), author.to_owned(), text));
    }
    let cursor = edges.last().and_then(|e| e["cursor"].as_str())
        .filter(|s| !s.is_empty()).map(str::to_owned);
    Ok(Some(ChatPage { messages, cursor, done: comments["pageInfo"]["hasNextPage"] == false }))
}

pub fn vod_chat_page(id: &str, offset: u64) -> R<Option<Vec<ChatMessage>>> {
    Ok(chat_page(id, offset, None)?.map(|p| p.messages))
}

/// Сообщения чата записи на отрезке [start, end).
pub fn vod_chat_range(id: &str, start: u64, end: u64, stop: &AtomicBool) -> Vec<ChatMessage> {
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
    mut fetch: impl FnMut(u64, Option<&str>) -> R<Option<ChatPage>>) -> Vec<ChatMessage> {
    let mut out = vec![];
    let mut off = start;
    let mut cursor: Option<String> = None;
    let mut tried = HashSet::new();
    while off < end && !stop.load(Ordering::Relaxed) {
        let page = match fetch(off, cursor.as_deref()) {
            Ok(Some(p)) if !p.messages.is_empty() => p,
            _ if cursor.is_some() => {
                off += 1;
                cursor = None;
                tried.clear();
                continue;
            }
            _ => break,
        };
        let last = page.messages.iter().map(|x| x.0).max().unwrap();
        out.extend(page.messages.into_iter().filter(|(t, _, _)| *t >= start && *t < end));
        if page.done || last >= end { break; }
        if last < off && cursor.is_none() { break; }
        // В одной секунде может быть больше одной страницы. Если Twitch
        // повторяет курсор или не даёт его использовать, движемся по времени.
        if last == off && tried.len() < 128 {
            if let Some(next) = page.cursor.filter(|c| tried.insert(c.clone())) {
                cursor = Some(next);
                continue;
            }
        }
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
    out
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

/// Анонимное чтение чата в отдельном потоке. on_message вызывается на каждое сообщение.
pub fn live_chat(login: String, stop: Arc<AtomicBool>, on_message: impl Fn(&str) + Send + 'static) {
    live_chat_status(login,stop,Default::default(),on_message);
}

pub fn live_chat_status(login: String, stop: Arc<AtomicBool>, online:Arc<AtomicBool>, on_message: impl Fn(&str) + Send + 'static) {
    let start=Instant::now();
    let filter=std::cell::RefCell::new(crate::score::ChatFilter::default());
    let on_message=move |author:&str,text:&str| {
        if !crate::score::contains_link(text) && filter.borrow_mut().accept(start.elapsed().as_secs_f64(),author) {
            on_message(text);
        }
    };
    if crate::youtube_live::is(&login) {
        return crate::youtube_live::live_chat(login, stop, on_message);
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

fn chat_loop(login: &str, stop: &AtomicBool, online:&AtomicBool, on_message: &impl Fn(&str,&str)) -> std::io::Result<()> {
    if crate::proxy::configured() {
        return Err(std::io::Error::other("IRC Twitch не поддерживает прокси; прямое соединение отключено"));
    }
    let tcp = TcpStream::connect(("irc.chat.twitch.tv", 6697))?;
    tcp.set_read_timeout(Some(Duration::from_secs(1)))?;
    let conn = native_tls::TlsConnector::new().map_err(std::io::Error::other)?;
    let mut tls = conn.connect("irc.chat.twitch.tv", tcp).map_err(std::io::Error::other)?;
    let nick = format!("justinfan{}", 10000 + rand::random::<u32>() % 89999);
    tls.write_all(format!("NICK {nick}\r\nJOIN #{login}\r\n").as_bytes())?;
    let mut rd = BufReader::new(tls);
    let mut last = Instant::now();
    let mut line = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        match rd.read_until(b'\n', &mut line) {
            Ok(0) => return Ok(()),
            Ok(_) => {
                last = Instant::now();
                let l = String::from_utf8_lossy(&line).trim_end().to_string();
                line.clear();
                if l.contains(" 366 ") || l.contains(" PRIVMSG #") || l.contains(" JOIN #") {
                    online.store(true,Ordering::Release);
                }
                if l.starts_with("PING") {
                    rd.get_mut().write_all(b"PONG :tmi.twitch.tv\r\n")?;
                } else if let Some((prefix, rest)) = l.split_once(" PRIVMSG #") {
                    if let Some((_, text)) = rest.split_once(" :") {
                        let nick=prefix.split_whitespace().last().unwrap_or("").trim_start_matches(':').split('!').next().unwrap_or("");
                        on_message(nick,text);
                    }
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

// ---------- аккаунт пользователя: клипы на Twitch ----------

#[derive(Clone, Default)]
pub struct TokenInfo {
    pub token: String,
    pub login: String,
    pub client_id: String,
    pub scopes: Vec<String>,
}

fn twitch_auth_header(prefix: &str, token: &str) -> R<ureq::http::HeaderValue> {
    let mut value = ureq::http::HeaderValue::from_str(&format!("{prefix} {token}"))
        .map_err(|_| "Неверный формат токена Twitch.".to_string())?;
    value.set_sensitive(true);
    Ok(value)
}

pub fn validate_token(token: &str) -> R<Option<TokenInfo>> {
    let mut t = token.trim().to_string();
    if t.to_lowercase().starts_with("oauth:") {
        t = t[6..].to_string();
    }
    if t.is_empty() || t.len() > 8192 || t.bytes().any(|b| b.is_ascii_control()) {
        return Ok(None);
    }
    // Never render underlying request/body errors: they may include sensitive input.
    // Send the authorization header only to the official validation origin.
    let mut r = agent().get("https://id.twitch.tv/oauth2/validate").config().max_redirects(0).build()
        .header("Authorization", twitch_auth_header("OAuth", &t)?).call()
        .map_err(|_| "Не удалось связаться с Twitch. Проверь подключение и повтори.".to_string())?;
    match r.status().as_u16() {
        200 => {}
        400 | 401 | 403 => return Ok(None),
        _ => return Err("Twitch не ответил на проверку токена. Попробуй позже.".into()),
    }
    let d: Value = r.body_mut().read_json().map_err(|_| "Twitch вернул неожиданный ответ. Попробуй позже.".to_string())?;
    Ok(Some(TokenInfo {
        token: t,
        login: s(&d, "login"),
        client_id: s(&d, "client_id"),
        scopes: d["scopes"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
    }))
}

pub struct TwClip {
    pub id: String,
    pub edit_url: String,
    pub url: String,
}

/// На сколько десятых секунды клип на Twitch выходит короче, чем его просили. Twitch стабильно отдаёт
/// меньше: по замерам тестировщика 27 с вместо 36 и 19 вместо 28. Начинаем с этих 9 с, дальше значение
/// подстраивается по реальной длине каждого созданного клипа.
static CLIP_SHORT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(90);

/// Реальная длина клипа на Twitch в секундах. Сразу после создания клипа ещё нет: спрашивать секунд через 15.
pub fn clip_duration(token: &str, client: &str, id: &str) -> Option<f64> {
    let mut r = agent().get(&format!("https://api.twitch.tv/helix/clips?id={id}"))
        .config().max_redirects(0).build()
        .header("Authorization", twitch_auth_header("Bearer", token).ok()?).header("Client-Id", client).call().ok()?;
    if r.status().as_u16() != 200 {
        return None;
    }
    r.body_mut().read_json::<Value>().ok()?["data"][0]["duration"].as_f64().filter(|d| *d > 0.0)
}

/// Создаёт клип на Twitch от имени владельца токена.
/// `title` – название клипа на Twitch (только при создании: переименовать клип потом Twitch не даёт),
/// `extra` – сколько секунд прошло на распознавание речи: Twitch берёт последние секунды, клип просим длиннее.
pub fn create_clip(token: &str, client: &str, broadcaster: &str, duration: Option<u32>, title: Option<&str>, extra: f64) -> R<TwClip> {
    // просим с запасом на то, что Twitch срежет; длиннее 60 с он клипы не делает
    let short = CLIP_SHORT.load(Ordering::Relaxed) as f64 / 10.0;
    // Twitch берёт последние секунды перед запросом, а запрос уходит через LATE секунд после конца момента:
    // без этой добавки у клипа на Twitch срезалось начало момента
    const LATE: f64 = 6.0;
    let asked = duration.map(|d| (d as f64 + LATE + short + extra.max(0.0)).clamp(5.0, 60.0));
    let authorization = twitch_auth_header("Bearer", token)?;
    let network_error = |_| "Не удалось связаться с Twitch.".to_string();
    let call = |with_dur: bool, with_title: bool| {
        let mut url = format!("https://api.twitch.tv/helix/clips?broadcaster_id={broadcaster}");
        if let (true, Some(d)) = (with_dur, asked) {
            url += &format!("&duration={d:.1}");
        }
        if let (true, Some(t)) = (with_title, title.filter(|t| !t.trim().is_empty())) {
            url += &format!("&{}", query(&[("title", t)]));
        }
        agent().post(&url).config().max_redirects(0).build()
            .header("Authorization", authorization.clone()).header("Client-Id", client).send_empty()
    };
    let mut r = call(true, true).map_err(network_error)?;
    // Twitch не принял название (например, запрещённые слова): клип важнее, создаём без него
    if r.status().as_u16() == 400 && title.is_some() {
        r = call(true, false).map_err(network_error)?;
    }
    // Twitch не принял длину: клип выйдет своей длины по умолчанию, по нему запас подстраивать нельзя
    let mut asked = asked;
    if r.status().as_u16() == 400 && duration.is_some() {
        r = call(false, false).map_err(network_error)?;
        asked = None;
    }
    let code = r.status().as_u16();
    let d: Value = r.body_mut().read_json().unwrap_or(Value::Null);
    match code {
        401 => return Err("токен не подошёл или истёк, подключи аккаунт заново".into()),
        403 => return Err("стример запретил создавать клипы этому аккаунту".into()),
        404 => return Err("стример не в эфире".into()),
        200 | 202 => {}
        c => return Err(format!("Twitch отказал ({c}).")),
    }
    let x = &d["data"][0];
    let id = s(x, "id");
    if id.is_empty() {
        return Err("Twitch не вернул клип".into());
    }
    // через четверть минуты узнаём, какой длины клип вышел на самом деле, и поправляем запас на будущее
    if let Some(asked) = asked {
        let (token, client, id2) = (token.to_string(), client.to_string(), id.clone());
        std::thread::spawn(move || {
            for wait in [15, 15, 20] {
                std::thread::sleep(Duration::from_secs(wait));
                if let Some(real) = clip_duration(&token, &client, &id2) {
                    // недобор считаем от того, что просили у Twitch; сглаживаем, чтобы один странный клип не сбил запас
                    let miss = ((asked - real) * 10.0).max(0.0) as i64;
                    // недобор больше 15 с — не обычная срезка, а особый случай (эфир только начался): не учим на нём
                    if miss <= 150 {
                        let old = CLIP_SHORT.load(Ordering::Relaxed);
                        CLIP_SHORT.store((old * 3 + miss) / 4, Ordering::Relaxed);
                    }
                    break;
                }
            }
        });
    }
    Ok(TwClip { edit_url: s(x, "edit_url"), url: format!("https://clips.twitch.tv/{id}"), id })
}

pub fn clip_exists(token: &str, client: &str, id: &str) -> bool {
    let Ok(header) = twitch_auth_header("Bearer", token) else { return false; };
    agent()
        .get(&format!("https://api.twitch.tv/helix/clips?id={id}"))
        .config().max_redirects(0).build()
        .header("Authorization", header)
        .header("Client-Id", client)
        .call()
        .ok()
        .and_then(|mut r| (r.status().as_u16() == 200).then(|| r.body_mut().read_json::<Value>().ok()).flatten())
        .is_some_and(|d| d["data"].as_array().is_some_and(|a| !a.is_empty()))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(msgs.len(), 1000);
        assert_eq!(msgs[999].1, "999");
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
            assert_eq!(msgs.len(), 2);
            assert_eq!(msgs[1].0, 1);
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
        assert_eq!(msgs,[(605,"user".into(),"последнее".to_owned())]);
    }

    #[test]
    fn chat_keeps_boundary_messages_and_skips_next_range() {
        let msgs=read_chat_range(0,300,&AtomicBool::new(false),|off, _| {
            Ok(Some(test_page(if off==0 {vec![(5,"u".into(),"a".into())]} else {vec![(5,"u".into(),"a".into()),(5,"b".into(),"a".into()),(300,"u".into(),"next".into())]})))
        });
        assert_eq!(msgs.len(),2);
        assert_eq!(msgs[1].1,"b");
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
