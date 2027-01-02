//! Kick без ключей: статус эфира, плейлист эфира, клипы зрителей, живой чат.
//!
//! Стример с Kick хранится в программе под логином «ник@kick», клип – под слагом «kick:clip_…».
//! Так он не путается с тёзкой на Twitch, а остальной код различает площадки по одному признаку.
//! Функции модуля `twitch` сами передают сюда такие логины и слаги.
use crate::twitch::{LiveChatEvent, TopClip, UserInfo, Vod, R};
use serde_json::Value;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const SUFFIX: &str = "@kick";
pub const CLIP_PREFIX: &str = "kick:";
const API: &str = "https://kick.com/api/v2";
const WEB: &str = "https://web.kick.com/api/v1/realtime";

pub fn is(login: &str) -> bool {
    login.ends_with(SUFFIX)
}

/// «ник@kick» → «ник».
pub fn slug(login: &str) -> &str {
    if crate::youtube_live::is(login) { return crate::youtube_live::slug(login); }
    login.strip_suffix(SUFFIX).unwrap_or(login)
}

/// Название площадки по логину стримера.
pub fn site(login: &str) -> &'static str {
    if crate::youtube_live::is(login) { return "YouTube"; }
    if is(login) { "Kick" } else { "Twitch" }
}

/// Название площадки по слагу клипа.
pub fn clip_site(slug: &str) -> &'static str {
    if slug.starts_with(CLIP_PREFIX) { "Kick" } else { "Twitch" }
}

/// Логин для показа человеку: «ник» у Twitch, «ник · Kick» у Kick.
pub fn show(login: &str) -> String {
    if crate::youtube_live::is(login) { return crate::youtube_live::show(login); }
    if is(login) { format!("{} · Kick", slug(login)) } else { login.to_string() }
}

/// Хвост имени файла клипа: площадка, дата и 12 знаков слага. У Kick все номера клипов начинаются
/// одинаково («clip_01…»), различается конец, поэтому берём последние знаки, иначе файлы затирали бы друг друга.
pub fn file_tag(created: &str, slug: &str) -> String {
    let day: String = created.chars().take(10).collect();
    match slug.strip_prefix(CLIP_PREFIX) {
        Some(id) => {
            let n = id.chars().count();
            format!("kick_{day}_{}", id.chars().skip(n.saturating_sub(12)).collect::<String>())
        }
        None => format!("twitch_{day}_{}", slug.chars().take(12).collect::<String>()),
    }
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
}

fn n(v: &Value, k: &str) -> u64 {
    match v.get(k) {
        Some(Value::Number(x)) => x.as_u64().unwrap_or(0),
        Some(Value::String(x)) => x.parse().unwrap_or(0),
        _ => 0,
    }
}

/// Логин из ссылки kick.com/ник или из записи «ник@kick».
pub fn parse_login(text: &str) -> Option<String> {
    let t = text.trim();
    let nick = if let Some(m) = regex::Regex::new(r"kick\.com/([A-Za-z0-9_-]+)").unwrap().captures(t) {
        m[1].to_string()
    } else {
        t.trim_start_matches('@').strip_suffix(SUFFIX)?.to_string()
    };
    let nick = nick.to_lowercase();
    let ok = regex::Regex::new(r"^[a-z0-9_-]{2,40}$").unwrap().is_match(&nick) && !matches!(nick.as_str(), "api" | "video" | "category" | "browse");
    ok.then(|| format!("{nick}{SUFFIX}"))
}

/// Каким путём прошёл последний запрос: для отчёта проверки.
pub static VIA_CURL: AtomicBool = AtomicBool::new(false);

/// Запрос к Kick: (код ответа, текст). Kick стоит за защитой, которая часть программ не пускает (ответ 403),
/// хотя браузеру и системному curl отвечает. Поэтому при отказе повторяем запрос через curl.exe из Windows.
fn get_text(url: &str) -> R<(u16, String)> {
    if !VIA_CURL.load(Ordering::Relaxed) {
        let r = crate::twitch::agent().get(url).header("Accept", "application/json").header("Accept-Language", "en-US,en;q=0.9").call();
        if let Ok(mut r) = r {
            let code = r.status().as_u16();
            if code != 403 {
                return Ok((code, r.body_mut().read_to_string().map_err(|e| e.to_string())?));
            }
        }
    }
    let mut c = std::process::Command::new(curl_exe());
    crate::ff::hide(&mut c);
    let out = c
        .args(["-s", "-L", "--max-time", "30", "-A", crate::twitch::UA, "-H", "Accept: application/json", "-w", "
%{http_code}", url])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|_| crate::t("Kick не отвечает").to_string())?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let (body, code) = text.rsplit_once(char::from(10)).unwrap_or(("", "0"));
    let code: u16 = code.trim().parse().unwrap_or(0);
    if code == 0 {
        return Err(crate::t("Kick не отвечает").into());
    }
    if code != 403 {
        VIA_CURL.store(true, Ordering::Relaxed);
    }
    Ok((code, body.to_string()))
}

/// curl из состава Windows: по полному пути, чтобы не запустить чужой файл с тем же именем из текущей папки.
pub(crate) fn curl_exe() -> std::path::PathBuf {
    let sys = std::path::PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())).join("System32").join("curl.exe");
    if sys.exists() { sys } else { "curl.exe".into() }
}

/// POST с JSON к служебному адресу Kick (подключение к чату). Тем же двойным путём, что и get_text.
fn post_json(url: &str, body: &Value) -> R<Value> {
    let text = body.to_string();
    let parse = |t: &str| serde_json::from_str::<Value>(t).map_err(|_| crate::t("Kick ответил не тем, что ожидалось").to_string());
    if !VIA_CURL.load(Ordering::Relaxed) {
        let r = crate::twitch::agent().post(url).header("Accept", "application/json").header("Content-Type", "application/json").header("Origin", "https://kick.com").send(text.as_str());
        if let Ok(mut r) = r
            && r.status().as_u16() == 200 {
            return parse(&r.body_mut().read_to_string().map_err(|e| e.to_string())?);
            }
    }
    let mut c = std::process::Command::new(curl_exe());
    crate::ff::hide(&mut c);
    let out = c
        .args(["-s", "--max-time", "30", "-A", crate::twitch::UA, "-H", "Accept: application/json", "-H", "Content-Type: application/json", "-H", "Origin: https://kick.com", "-X", "POST", "-d", &text, url])
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|_| crate::t("Kick не отвечает").to_string())?;
    parse(&String::from_utf8_lossy(&out.stdout))
}

fn get_json(url: &str) -> R<Value> {
    let (code, text) = get_text(url)?;
    if code != 200 {
        return Err(crate::tf!("Kick ответил {code}"));
    }
    serde_json::from_str(&text).map_err(|_| crate::t("Kick ответил не тем, что ожидалось").to_string())
}

fn channel(login: &str) -> R<Option<Value>> {
    crate::channel_filter::check(login)?;
    let (code, text) = get_text(&format!("{API}/channels/{}", slug(login)))?;
    match code {
        200 => {
            let channel: Value = serde_json::from_str(&text).map_err(|_| crate::t("Kick ответил не тем, что ожидалось"))?;
            check_channel(&channel)?;
            Ok(Some(channel))
        }
        404 => Ok(None),
        403 | 429 => Err(crate::tf!("Kick временно не отвечает ({code}), попробуй позже")),
        _ => Err(crate::tf!("Kick ответил {code}")),
    }
}

pub fn user_info(login: &str) -> R<Option<UserInfo>> {
    let Some(c) = channel(login)? else { return Ok(None) };
    let st = &c["livestream"];
    let live = st.is_object() && st["is_live"].as_bool().unwrap_or(true);
    let nick = s(&c, "slug");
    let name = s(&c["user"], "username");
    Ok(Some(UserInfo {
        started_at: crate::twitch::timestamp(&s(st,"start_time")).or_else(||crate::twitch::timestamp(&s(st,"created_at"))),
        // номер пользователя нужен для смайликов 7TV
        id: format!("{CLIP_PREFIX}{}", n(&c, "user_id")),
        login: format!("{}{SUFFIX}", if nick.is_empty() { slug(login).to_string() } else { nick }),
        name: if name.is_empty() { slug(login).to_string() } else { name },
        live,
        title: if live { s(st, "session_title") } else { String::new() },
        viewers: if live { n(st, "viewer_count") } else { 0 },
        game: if live { st["categories"].get(0).map(|g| s(g, "name")).unwrap_or_default() } else { String::new() },
    }))
}

/// Главный плейлист эфира. Пустая строка – эфира нет.
pub fn live_master(login: &str) -> R<String> {
    let c = channel(login)?.ok_or(crate::t("канал на Kick не найден"))?;
    if !c["livestream"].is_object() {
        return Err(crate::t("эфир на Kick не идёт").into());
    }
    let u = s(&c, "playback_url");
    if u.is_empty() {
        return Err(crate::t("Kick не отдал ссылку на эфир").into());
    }
    Ok(u)
}

/// Самые просматриваемые клипы зрителей. period – как у Twitch: LAST_DAY, LAST_WEEK, LAST_MONTH, ALL_TIME.
pub fn top_clips(login: &str, period: &str, count: u32) -> R<Vec<TopClip>> {
    crate::channel_filter::check(login)?;
    let time = match period {
        "LAST_DAY" => "day",
        "LAST_WEEK" => "week",
        "LAST_MONTH" => "month",
        _ => "all",
    };
    let d = get_json(&format!("{API}/channels/{}/clips?sort=view&time={time}", slug(login)))?;
    Ok(d["clips"].as_array().into_iter().flatten()
        .filter(|row| check_channel(&row["channel"]).is_ok())
        .take(count as usize).map(|x| clip(x, slug(login))).collect())
}

fn clip(x: &Value, nick: &str) -> TopClip {
    let id = s(x, "id");
    TopClip {
        recording_id: None,
        offset: x["video_offset_seconds"].as_u64().or_else(||x["vod_offset"].as_u64()),
        url: format!("https://kick.com/{nick}/clips/{id}"),
        slug: format!("{CLIP_PREFIX}{id}"),
        title: s(x, "title"),
        views: n(x, "view_count").max(n(x, "views")),
        duration: x["duration"].as_f64().unwrap_or(0.0),
        created: s(x, "created_at"),
        game: s(&x["category"], "name"),
        stream_title: String::new(),
    }
}

/// Слаг клипа из ссылки kick.com/ник/clips/clip_… или kick.com/ник?clip=clip_…
pub fn parse_clip_slug(text: &str) -> Option<String> {
    let t = text.trim();
    if let Some(rest) = t.strip_prefix(CLIP_PREFIX) {
        return rest.starts_with("clip_").then(|| t.to_string());
    }
    if !t.contains("kick.com") {
        return None;
    }
    regex::Regex::new(r"(clip_[A-Za-z0-9]{8,})").unwrap().captures(t).map(|m| format!("{CLIP_PREFIX}{}", &m[1]))
}

fn check_channel(channel: &Value) -> R<()> {
    let owner = channel["slug"].as_str().filter(|s| !s.is_empty())
        .or_else(|| channel["user"]["username"].as_str()).unwrap_or_default();
    crate::channel_filter::check(owner)
}

fn clip_raw(slug: &str) -> R<Option<Value>> {
    let id = slug.strip_prefix(CLIP_PREFIX).unwrap_or(slug);
    let (code, text) = get_text(&format!("{API}/clips/{id}"))?;
    match code {
        200 => {
            let d: Value = serde_json::from_str(&text).map_err(|_| crate::t("Kick ответил не тем, что ожидалось").to_string())?;
            check_channel(&d["clip"]["channel"])?;
            Ok(Some(d["clip"].clone()).filter(|c| c.is_object()))
        }
        404 => Ok(None),
        _ => Err(crate::tf!("Kick ответил {code}")),
    }
}

/// Один клип: (данные, логин стримера «ник@kick»).
pub fn clip_info(slug: &str) -> R<Option<(TopClip, String)>> {
    let Some(x) = clip_raw(slug)? else { return Ok(None) };
    let nick = s(&x["channel"], "slug");
    let nick = if nick.is_empty() { "kick".to_string() } else { nick };
    Ok(Some((clip(&x, &nick), format!("{nick}{SUFFIX}"))))
}

/// Ссылка на плейлист клипа (HLS).
pub fn clip_download_url(slug: &str) -> R<String> {
    let x = clip_raw(slug)?.ok_or(crate::t("клип недоступен"))?;
    let u = [s(&x, "clip_url"), s(&x, "video_url")].into_iter().find(|u| !u.is_empty());
    u.ok_or(crate::t("клип недоступен").into())
}

/// Скачивает HLS-плейлист одним файлом mp4, без пережатия.
pub fn download_hls(url: &str, path: &std::path::Path, stop: Option<&AtomicBool>, mut progress: impl FnMut(f64)) -> R<()> {
    if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
        return Err("остановлено".into());
    }
    let tmp=path.with_extension(format!("{:032x}.part.mp4",rand::random::<u128>()));
    let fallback=AtomicBool::new(false);
    let stop=stop.unwrap_or(&fallback);
    let out=crate::ff::run_stoppable(&[
        // сеть замерла на 20 с – ffmpeg сам прекращает, задача не висит вечно
        "-rw_timeout".as_ref(),
        "20000000".as_ref(),
        "-user_agent".as_ref(),
        crate::twitch::UA.as_ref(),
        "-i".as_ref(),
        url.as_ref(),
        "-c".as_ref(),
        "copy".as_ref(),
        "-bsf:a".as_ref(),
        "aac_adtstoasc".as_ref(),
        "-movflags".as_ref(),
        "+faststart".as_ref(),
        tmp.as_os_str(),
    ],stop,std::time::Duration::from_secs(600));
    if stop.load(Ordering::Acquire){let _=std::fs::remove_file(&tmp);return Err("остановлено".into());}
    let size = std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
    if !out.status.success() || size < 10_000 {
        let _ = std::fs::remove_file(&tmp);
        let err = String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("").to_string();
        return Err(if err.is_empty() { crate::t("клип не скачался").into() } else { crate::tf!("клип не скачался: {err}") });
    }
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    progress(1.0);
    Ok(())
}

// ---------- живой чат ----------

/// Чтение чата эфира в отдельном потоке. on_message вызывается на каждое сообщение.
pub(crate) fn live_chat(login: String, stop: std::sync::Arc<AtomicBool>, online:std::sync::Arc<AtomicBool>, on_message: impl Fn(LiveChatEvent) + Send + 'static) {
    std::thread::spawn(move || {
        // (номер канала, номер комнаты чата)
        let mut ids = (0u64, 0u64);
        // пауза между попытками растёт от 5 с до минуты: при неполадках у Kick не стучимся к нему без конца
        let mut wait = 50u32;
        while !stop.load(Ordering::Relaxed) {
            if crate::proxy::configured(){std::thread::sleep(Duration::from_millis(450)); continue;}
            if ids.1 == 0 {
                ids = channel(&login).ok().flatten().map(|c| (n(&c, "id"), n(&c["chatroom"], "id"))).unwrap_or((0, 0));
            }
            let t0 = Instant::now();
            let ok = ids.1 != 0 && chat_loop(ids.0, ids.1, &stop, &online, &on_message).is_ok();
            online.store(false,Ordering::Release);
            // соединение прожило дольше минуты – значит работало, начинаем отсчёт паузы заново
            wait = if ok && t0.elapsed() > Duration::from_secs(60) { 50 } else { (wait * 2).min(600) };
            for _ in 0..wait {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    });
}

/// Адрес чата и гостевой пропуск. Kick выдаёт их любому зрителю без входа в аккаунт.
fn chat_access(channel_id: u64) -> R<(String, String, String)> {
    let id: [u8; 16] = rand::random();
    let h: String = id.iter().map(|b| format!("{b:02x}")).collect();
    let client = format!("{}-{}-4{}-a{}-{}", &h[0..8], &h[8..12], &h[13..16], &h[17..20], &h[20..32]);
    let ask = serde_json::json!({"client": {"id": client, "type": "web"}, "capabilities": {"accepted_providers": [{"provider": "centrifugo"}]}});
    let d = post_json(&format!("{WEB}/channels/{channel_id}/chat/connection"), &ask)?;
    let url = d["data"]["connections"]
        .as_array()
        .and_then(|a| a.iter().find(|c| s(c, "provider") == "centrifugo"))
        .map(|c| s(&c["credentials"], "url"))
        .unwrap_or_default();
    let rest = url.strip_prefix("wss://").ok_or(crate::t("Kick не дал адрес чата"))?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let token = s(&post_json(&format!("{WEB}/auth/connection"), &serde_json::json!({"client_id": client}))?["data"], "token");
    if token.is_empty() {
        return Err(crate::t("Kick не дал пропуск в чат").into());
    }
    Ok((host.to_string(), format!("/{path}"), token))
}

pub(crate) fn b64(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for ch in data.chunks(3) {
        let v = (ch[0] as u32) << 16 | (*ch.get(1).unwrap_or(&0) as u32) << 8 | *ch.get(2).unwrap_or(&0) as u32;
        out.push(T[(v >> 18) as usize & 63] as char);
        out.push(T[(v >> 12) as usize & 63] as char);
        out.push(if ch.len() > 1 { T[(v >> 6) as usize & 63] as char } else { '=' });
        out.push(if ch.len() > 2 { T[v as usize & 63] as char } else { '=' });
    }
    out
}

/// Кадр WebSocket от клиента: текст (1) или pong (10), всегда с маской.
fn ws_send(w: &mut impl Write, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut f = vec![0x80 | opcode];
    let len = payload.len();
    if len < 126 {
        f.push(0x80 | len as u8);
    } else {
        f.push(0x80 | 126);
        f.extend_from_slice(&(len.min(65535) as u16).to_be_bytes());
    }
    let mask: [u8; 4] = rand::random();
    f.extend_from_slice(&mask);
    f.extend(payload.iter().take(65535).enumerate().map(|(i, b)| b ^ mask[i % 4]));
    w.write_all(&f)
}

/// Достаёт из буфера один целый кадр: (opcode, последний ли, данные). None – кадр ещё не дочитан.
fn ws_take(buf: &mut Vec<u8>) -> Option<(u8, bool, Vec<u8>)> {
    if buf.len() < 2 {
        return None;
    }
    let (fin, op, masked) = (buf[0] & 0x80 != 0, buf[0] & 0x0f, buf[1] & 0x80 != 0);
    let (mut len, mut at) = ((buf[1] & 0x7f) as usize, 2usize);
    if len == 126 {
        if buf.len() < 4 {
            return None;
        }
        len = u16::from_be_bytes([buf[2], buf[3]]) as usize;
        at = 4;
    } else if len == 127 {
        if buf.len() < 10 {
            return None;
        }
        len = u64::from_be_bytes(buf[2..10].try_into().unwrap()) as usize;
        at = 10;
    }
    // кадр больше 1 МБ в чате не бывает: считаем это сбоем и закрываем соединение
    if len > 1 << 20 {
        buf.clear();
        return Some((8, true, vec![]));
    }
    let key = if masked { 4 } else { 0 };
    if buf.len() < at + key + len {
        return None;
    }
    let mut data = buf[at + key..at + key + len].to_vec();
    if masked {
        let m = [buf[at], buf[at + 1], buf[at + 2], buf[at + 3]];
        data.iter_mut().enumerate().for_each(|(i, b)| *b ^= m[i % 4]);
    }
    buf.drain(..at + key + len);
    Some((op, fin, data))
}

/// Автор и текст сообщения чата из одной строки сервера. Смайлики Kick «[emote:123:имя]» превращаются в «имя».
fn chat_message(line: &str, room: u64) -> Option<LiveChatEvent> {
    let v: Value = serde_json::from_str(line).ok()?;
    if v["push"]["channel"] != format!("chatrooms.{room}.v2") { return None; }
    let ev = &v["push"]["pub"]["data"];
    if s(ev, "event").rsplit('\\').next() != Some("ChatMessageEvent") {
        return None;
    }
    let d: Value = serde_json::from_str(ev["data"].as_str()?).ok()?;
    let text = s(&d, "content");
    static EMOTES: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    // An emote name must not manufacture a leading !command.
    let text = EMOTES.get_or_init(||regex::Regex::new(r"\[emote:\d+:([^\]]*)\]").unwrap())
        .replace_all(&text, |caps:&regex::Captures<'_>| format!("{} ",caps[1].trim_start().trim_start_matches('!')))
        .trim().to_string();
    let sender = &d["sender"];
    let id = n(sender, "id");
    let name = s(sender, "username");
    let author = if id != 0 { id.to_string() } else { name.clone() };
    let moderator=sender["identity"]["badges"].as_array().is_some_and(|badges|
        badges.iter().any(|b|matches!(b["type"].as_str(),Some("moderator"|"broadcaster"))));
    (!text.is_empty()).then_some(LiveChatEvent {
        author, name, text, moderator,
        color: sender["identity"]["color"].as_str().and_then(crate::twitch::chat_color),
        sent_ms: d["created_at"].as_str().and_then(|v|chrono::DateTime::parse_from_rfc3339(v).ok())
            .map(|t|t.timestamp_millis()),
    })
}

fn chat_loop(channel_id: u64, room: u64, stop: &AtomicBool, online:&AtomicBool, on_message: &impl Fn(LiveChatEvent)) -> std::io::Result<()> {
    let bad = |m: &str| std::io::Error::other(m.to_string());
    if crate::proxy::configured() {
        return Err(bad(crate::t("чат Kick не поддерживает прокси; прямое соединение отключено")));
    }
    let (host, path, token) = chat_access(channel_id).map_err(|e| bad(&e))?;
    let tcp = TcpStream::connect((host.as_str(), 443))?;
    tcp.set_read_timeout(Some(Duration::from_secs(1)))?;
    let conn = native_tls::TlsConnector::new().map_err(std::io::Error::other)?;
    let mut tls = conn.connect(&host, tcp).map_err(std::io::Error::other)?;
    let key: [u8; 16] = rand::random();
    let hello = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Version: 13\r\nOrigin: https://kick.com\r\nUser-Agent: {}\r\n\r\n",
        b64(&key),
        crate::twitch::UA
    );
    tls.write_all(hello.as_bytes())?;
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    let started = Instant::now();
    // ответ на рукопожатие: ждём пустую строку
    let head_end = loop {
        if let Some(p) = buf.windows(4).position(|w| w == [13, 10, 13, 10]) {
            break p + 4;
        }
        if stop.load(Ordering::Relaxed) || started.elapsed() > Duration::from_secs(15) {
            return Err(bad(crate::t("чат Kick не ответил")));
        }
        match tls.read(&mut chunk) {
            Ok(0) => return Err(bad(crate::t("чат Kick закрыл соединение"))),
            Ok(k) => buf.extend_from_slice(&chunk[..k]),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => return Err(e),
        }
    };
    if !String::from_utf8_lossy(&buf[..head_end]).starts_with("HTTP/1.1 101") {
        return Err(bad(crate::t("чат Kick отказал в подключении")));
    }
    buf.drain(..head_end);
    ws_send(&mut tls, 1, serde_json::json!({"id": 1, "connect": {"token": token, "name": "js"}}).to_string().as_bytes())?;
    ws_send(&mut tls, 1, serde_json::json!({"id": 2, "subscribe": {"channel": format!("chatrooms.{room}.v2")}}).to_string().as_bytes())?;
    let mut last_in = Instant::now();
    let mut part: Vec<u8> = Vec::new();
    while !stop.load(Ordering::Relaxed) {
        while let Some((op, fin, data)) = ws_take(&mut buf) {
            last_in = Instant::now();
            match op {
                0 | 1 => {
                    if part.len().saturating_add(data.len()) > (1 << 20) {
                        return Err(bad(crate::t("сообщение чата Kick больше поддерживаемого размера")));
                    }
                    part.extend_from_slice(&data);
                    if fin {
                        let text = String::from_utf8_lossy(&part).to_string();
                        part.clear();
                        // в одном кадре бывает несколько строк; пустой объект – проверка связи, на неё отвечаем тем же
                        for line in text.lines() {
                            if line.contains("subscribe") && let Ok(msg)=serde_json::from_str::<serde_json::Value>(line)
                                && msg["id"]==2 && msg["subscribe"].is_object() {
                                online.store(true,Ordering::Release);
                            }
                            if line.trim() == "{}" {
                                ws_send(&mut tls, 1, b"{}")?;
                            } else if let Some(msg) = chat_message(line,room) {
                                online.store(true,Ordering::Release);
                                on_message(msg);
                            }
                        }
                    }
                }
                8 => return Ok(()),
                9 => ws_send(&mut tls, 10, &data)?,
                _ => {}
            }
        }
        // сервер проверяет связь раз в 25 с; долгая тишина значит, что соединение умерло
        if last_in.elapsed() > Duration::from_secs(90) {
            return Ok(());
        }
        match tls.read(&mut chunk) {
            Ok(0) => return Ok(()),
            Ok(k) => buf.extend_from_slice(&chunk[..k]),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_from_link_and_suffix() {
        assert_eq!(parse_login("https://kick.com/xQc").as_deref(), Some("xqc@kick"));
        assert_eq!(parse_login("kick.com/some-nick_1?x=1").as_deref(), Some("some-nick_1@kick"));
        assert_eq!(parse_login("Nick@kick").as_deref(), Some("nick@kick"));
        assert_eq!(parse_login("buster"), None);
        assert_eq!(parse_login("https://kick.com/api/v2"), None);
        assert!(is("xqc@kick") && !is("xqc"));
        assert_eq!(slug("xqc@kick"), "xqc");
    }

    #[test]
    fn clip_slug_from_links() {
        let want = Some("kick:clip_01M93WF7FRB2T6ZQGR31Q8T63Q".to_string());
        assert_eq!(parse_clip_slug("https://kick.com/xqc/clips/clip_01M93WF7FRB2T6ZQGR31Q8T63Q"), want);
        assert_eq!(parse_clip_slug("https://kick.com/xqc?clip=clip_01M93WF7FRB2T6ZQGR31Q8T63Q"), want);
        assert_eq!(parse_clip_slug("https://clips.twitch.tv/SomeTwitchSlug"), None);
    }

    #[test]
    fn clip_files_do_not_collide() {
        // у Kick начало номера клипа одинаковое: имена файлов должны различаться по его концу
        let a = file_tag("2026-12-05T19:57:36Z", "kick:clip_01M93WF7FRB2T6ZQGR31Q8T63Q");
        let b = file_tag("2026-12-05T20:10:00Z", "kick:clip_01M98XWCWZC3VNAC9RJ3M5SA0B");
        assert_ne!(a, b);
        assert!(a.starts_with("kick_2026-12-05_"));
        assert_eq!(file_tag("2026-12-05T00:00:00Z", "FunnyTwitchSlugABC-123"), "twitch_2026-12-05_FunnyTwitchS");
        assert_eq!(show("xqc@kick"), "xqc · Kick");
        assert_eq!(show("buster"), "buster");
    }

    #[test]
    fn websocket_frames() {
        // короткий кадр без маски
        let mut buf = vec![0x81, 2, b'{', b'}', 0x89, 0];
        assert_eq!(ws_take(&mut buf), Some((1, true, b"{}".to_vec())));
        assert_eq!(ws_take(&mut buf), Some((9, true, vec![])));
        assert_eq!(ws_take(&mut buf), None);
        // кадр с длиной в два байта пришёл не целиком
        let mut part = vec![0x81, 126, 0, 200, 1, 2, 3];
        assert_eq!(ws_take(&mut part), None);
        // заявлен кадр больше 1 МБ: закрываем соединение, а не копим память
        let mut huge = vec![0x81, 127, 0, 0, 0, 0, 0x7f, 0xff, 0xff, 0xff];
        assert_eq!(ws_take(&mut huge).map(|f| f.0), Some(8));
        // свой кадр читается обратно
        let mut out = Vec::new();
        ws_send(&mut out, 1, b"hello").unwrap();
        assert_eq!(ws_take(&mut out), Some((1, true, b"hello".to_vec())));
    }

    #[test]
    fn chat_message_text() {
        let line = r#"{"push":{"channel":"chatrooms.1.v2","pub":{"data":{"event":"App\\Events\\ChatMessageEvent","data":"{\"content\":\"gg [emote:37226:KEKW] wp\"}"}}}}"#;
        assert_eq!(chat_message(line,1), Some(LiveChatEvent { text:"gg KEKW  wp".into(), ..Default::default() }));
        assert!(chat_message(line,2).is_none());
        assert!(!chat_message(&line.replace("gg [emote:37226:KEKW]","[emote:1:!clip]"),1).unwrap().text.starts_with('!'));
        let named = line.replace(r#"\"content\""#, r#"\"sender\":{\"username\":\"abc\"},\"content\""#);
        assert_eq!(chat_message(&named,1).unwrap().author, "abc");
        let identified = named.replace(r#"\"username\""#, r##"\"id\":42,\"identity\":{\"color\":\"#123456\"},\"username\""##)
            .replace(r#"\"content\""#,r#"\"created_at\":\"2023-11-14T22:13:20.123Z\",\"content\""#);
        let event = chat_message(&identified,1).unwrap();
        assert_eq!((event.author.as_str(),event.name.as_str()), ("42","abc"));
        assert_eq!((event.color,event.sent_ms), (Some([18,52,86]),Some(1700000000123)));
        assert_eq!(chat_message("{}",1), None);
        assert_eq!(chat_message(r#"{"push":{"pub":{"data":{"event":"Other","data":"{}"}}}}"#,1), None);
    }

    #[test]
    fn base64() {
        assert_eq!(b64(b""), "");
        assert_eq!(b64(b"f"), "Zg==");
        assert_eq!(b64(b"fo"), "Zm8=");
        assert_eq!(b64(b"foobar"), "Zm9vYmFy");
    }
}

fn valid_vod_slug(slug: &str) -> bool {
    (2..=40).contains(&slug.len())
        && slug.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn valid_vod_uuid(id: &str) -> bool {
    id.len() == 36 && id.bytes().enumerate().all(|(i, c)| {
        if matches!(i, 8 | 13 | 18 | 23) { c == b'-' } else { c.is_ascii_hexdigit() }
    })
}

fn vod_parts(id: &str) -> Option<(&str, &str)> {
    let (slug, uuid) = id.strip_prefix(CLIP_PREFIX)?.split_once(':')?;
    (valid_vod_slug(slug) && valid_vod_uuid(uuid)).then_some((slug, uuid))
}

pub fn is_vod(id: &str) -> bool {
    vod_parts(id).is_some()
}

pub fn parse_vod_id(text: &str) -> Option<String> {
    let t = text.trim();
    if let Some((slug, uuid)) = vod_parts(t) {
        return Some(format!("{CLIP_PREFIX}{slug}:{uuid}").to_ascii_lowercase());
    }
    let path = t
        .strip_prefix("https://").or_else(|| t.strip_prefix("http://")).unwrap_or(t)
        .split(['?', '#']).next()?.trim_end_matches('/');
    let (host, path) = path.split_once('/')?;
    if !(host.eq_ignore_ascii_case("kick.com") || host.eq_ignore_ascii_case("www.kick.com")) {
        return None;
    }
    let (slug, uuid) = path.split_once("/videos/").or_else(|| path.split_once("/video/"))?;
    let id = format!("{CLIP_PREFIX}{slug}:{uuid}").to_ascii_lowercase();
    is_vod(&id).then_some(id)
}

pub fn vod_web_url(id: &str) -> Option<String> {
    let (slug, uuid) = vod_parts(id)?;
    Some(format!("https://kick.com/{slug}/videos/{uuid}"))
}

fn public_vod_get(url: &str, body: Option<&Value>, accept: &str) -> R<Option<String>> {
    // Use Windows' HTTP transport without any user curl configuration.
    let mut command = std::process::Command::new(curl_exe());
    crate::ff::hide(&mut command);
    command.args([
        "--disable", "--silent", "--max-time", "15", "--max-filesize", "8388608",
        "--proto", "=https", "--header", accept, "--write-out", "\n%{http_code}",
    ]);
    if let Some(body) = body {
        command.args(["--header", "Content-Type: application/json", "--data-binary", &body.to_string()]);
    }
    let output = command.arg(url).stdin(std::process::Stdio::null()).output()
        .map_err(|_| crate::t("Не удалось запустить сетевой запрос к Kick").to_string())?;
    if !output.status.success() {
        return Err(crate::t("Не удалось подключиться к записям Kick").into());
    }
    let text = std::str::from_utf8(&output.stdout)
        .map_err(|_| crate::t("Kick вернул неожиданный ответ о записи").to_string())?;
    let (body, code) = text.rsplit_once('\n')
        .ok_or(crate::t("Kick не вернул статус запроса о записи"))?;
    match code {
        "200" => Ok(Some(body.to_owned())),
        "404" | "410" => Ok(None),
        "401" | "403" => Err(crate::t("Доступ к записи Kick отклонён").into()),
        code => Err(crate::tf!("Запрос к записям Kick завершился ошибкой ({code})")),
    }
}
fn public_vod_json(url: &str, body: Option<&Value>) -> R<Option<Value>> {
    public_vod_get(url,body,"Accept: application/json")?
        .map(|s|serde_json::from_str(&s).map_err(|_|crate::t("Kick вернул неожиданный ответ о записи").to_string())).transpose()
}

pub fn playlist(url: &str) -> R<String> {
    let data=public_vod_get(url,None,"Accept: application/vnd.apple.mpegurl, application/x-mpegURL, */*")?
        .ok_or(crate::t("Плейлист Kick недоступен"))?;
    if !data.trim_start().starts_with("#EXTM3U") { return Err(crate::t("Не удалось прочитать плейлист Kick").into()); }
    Ok(data)
}

fn public_vod(row: &Value, login: &str) -> Option<Vod> {
    check_channel(&row["channel"]).ok()?;
    let video = &row["video"];
    let uuid = video["uuid"].as_str()?;
    if !valid_vod_uuid(uuid)
        || row["is_live"].as_bool() == Some(true)
        || video["is_private"].as_bool() == Some(true)
        || video["is_pruned"].as_bool() == Some(true)
        || !video["deleted_at"].is_null()
        || video["status"].as_str().is_some_and(|s| !s.eq_ignore_ascii_case("public"))
    {
        return None;
    }
    let title = s(row, "session_title");
    let date = row["start_time"].as_str().filter(|s| !s.is_empty())
        .or_else(|| row["created_at"].as_str()).unwrap_or_default();
    // The top-level thumbnail is the channel's current broadcast (shared
    // across the entire list). Use the video's own public cover instead.
    let cover=format!("https://web.kick.com/api/v1/videos/{uuid}/thumbnail.jpeg");
    Some(Vod {
        cover,
        id: format!("{CLIP_PREFIX}{login}:{}", uuid.to_ascii_lowercase()),
        title,
        length: n(row, "duration") / 1_000,
        date: date.to_string(),
        views: video["views"].as_u64().unwrap_or_else(|| n(row, "views")),
        game: row["categories"].get(0).map(|category| s(category, "name")).unwrap_or_default(),
        login: format!("{login}{SUFFIX}"),
        name: login.to_string(),
    })
}

fn vod_rows(login: &str) -> R<Vec<Value>> {
    crate::channel_filter::check(login)?;
    let Some(rows) = public_vod_json(&format!("{API}/channels/{login}/videos"), None)?
    else { return Ok(Vec::new()); };
    match rows {
        Value::Array(rows) => Ok(rows),
        _ => Err(crate::t("Kick вернул неожиданный список записей").into()),
    }
}

pub fn list_vods(login: &str, count: u32) -> R<Vec<Vod>> {
    let login = login.strip_suffix(SUFFIX).unwrap_or(login);
    if !valid_vod_slug(login) || count == 0 { return Ok(Vec::new()); }
    let login = login.to_ascii_lowercase();
    Ok(vod_rows(&login)?.iter().filter_map(|row| public_vod(row, &login)).take(count as usize).collect())
}

pub fn vod_info(id: &str) -> R<Option<Vod>> {
    let Some((login, uuid)) = vod_parts(id) else { return Ok(None); };
    let login = login.to_ascii_lowercase();
    Ok(vod_rows(&login)?.iter()
        .find(|row| row["video"]["uuid"].as_str().is_some_and(|s| s.eq_ignore_ascii_case(uuid)))
        .and_then(|row| public_vod(row, &login)))
}

pub fn vod_master(id: &str) -> R<String> {
    crate::channel_filter::check(id)?;
    let (_, uuid) = vod_parts(id).ok_or(crate::t("Некорректная ссылка на запись Kick"))?;
    // The playback endpoint uses only the UUID. Confirm it belongs to the
    // requested channel even for downloads initiated by history or transcripts.
    vod_info(id)?.ok_or(crate::channel_filter::message())?;
    let url = format!("https://web.kick.com/api/v1/stream/{uuid}/playback");
    let body = serde_json::json!({
        "video_player": {"player": {}},
        "video_session": {},
        "user_session": {"non_personalised_ads": true}
    });
    let payload = public_vod_json(&url, Some(&body))?.ok_or(crate::t("Запись Kick недоступна"))?;
    let link = payload.pointer("/playback_url/vod").and_then(Value::as_str)
        .ok_or(crate::t("Kick не вернул публичный плейлист записи"))?;
    let uri = link.parse::<ureq::http::Uri>().ok()
        .filter(|uri| uri.scheme_str() == Some("https") && uri.host().is_some() && uri.path().ends_with(".m3u8"))
        .ok_or(crate::t("Kick вернул неверный адрес плейлиста записи"))?;
    Ok(uri.to_string())
}

#[cfg(test)]
mod vod_tests {
    use super::*;
    use serde_json::json;

    const UUID: &str = "01a2600e-d310-7dbf-9d68-746188d71edb";

    #[test]
    #[ignore = "требуются рабочий интернет, доступная публичная шахматная запись Kick и ffmpeg"]
    fn public_kick_vod_sample() {
        let id = format!("kick:gmhikaru:{UUID}");
        let records = list_vods("gmhikaru@kick", 30).expect("получить публичные записи Kick");
        assert!(records.iter().any(|vod| vod.id == id), "проверочная запись Kick недоступна");
        let master = vod_master(&id).expect("получить публичный плейлист Kick");
        crate::youtube_live::assert_public_sample(&master, None);
    }
    #[test]
    fn blocklist_channel_slug_is_the_owner_and_ignores_the_clip_creator() {
        assert!(check_channel(&json!({"slug":"EnZzAI"})).is_err());
        assert!(check_channel(&json!({"user":{"username":"whylollycry"}})).is_err());
        assert!(check_channel(&json!({"slug":"someone", "creator":{"username":"ENZZAI"}})).is_ok());
        let row = json!({"channel":{"slug":"ENZZAI"}, "video":{"uuid":UUID}});
        assert!(public_vod(&row, "other").is_none());
    }

    #[test]
    fn parses_only_kick_vod_urls() {
        let link = format!("https://kick.com/Test-Nick/videos/{UUID}?ref=test");
        let id = parse_vod_id(&link).expect("Kick VOD");
        assert_eq!(id, format!("kick:test-nick:{UUID}"));
        assert_eq!(vod_web_url(&id).unwrap(), format!("https://kick.com/test-nick/videos/{UUID}"));
        assert!(!is_vod("kick:clip_1234"));
        assert!(parse_vod_id(&link.replace("kick.com", "kick.com.example.org")).is_none());
    }

    #[test]
    fn maps_public_recordings_and_ignores_unavailable_ones() {
        let mut row = json!({
            "video": {"uuid": UUID, "status": "public", "views": 17},
            "session_title": "Title",
            "duration": 83_321,
            "created_at": "2026-12-01T10:59:49Z",
            "categories": [{"name": "Chess"}]
        });
        row["thumbnail"]=json!({"src":"https://web.kick.com/api/v1/channels/1/thumbnail.jpeg"});
        let result = public_vod(&row, "test-nick").unwrap();
        assert_eq!(result.cover,format!("https://web.kick.com/api/v1/videos/{UUID}/thumbnail.jpeg"));
        assert_eq!((result.length, result.views, result.game.as_str()), (83, 17, "Chess"));
        row["video"]["is_private"] = json!(true);
        assert!(public_vod(&row, "test-nick").is_none());
        row["video"]["is_private"] = json!(false);
        row["is_live"] = json!(true);
        assert!(public_vod(&row, "test-nick").is_none());
    }
}
