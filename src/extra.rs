//! Описания клипов, YouTube (через yt-dlp), база стримеров, стоковые видео.
use crate::ff;
use crate::store::{tools_dir, BaseRow};
use crate::twitch::{self, R};
use std::time::Duration;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex;

/// Русскоязычные стримеры Twitch с 200 тысячами фолловеров и больше (проверено 29.11.2026).
pub const SEED: &[&str] = &[
    "buster", "bratishkinoff", "deepins02", "zubarefff", "evelone2004", "paradeev1ch", "n3koglai", "evelone192", "t2x2", "koreshzy",
    "strogo", "recrent", "gensyxa", "dmitry_lixxx", "sasavot", "jesusavgn", "stintik", "rostislav_999", "ravshann", "kussia88", "nix",
    "jojohf", "akyuliych", "morphe_ya", "alohadancetv", "stariy_bog", "by_owl", "karavay46", "guacamolemolly", "ct0m", "dinablin",
    "c_a_k_e", "melharucos", "fruktozka", "quickhuntik", "mapke", "lagoda1337", "muhanjan", "dunduk",
];

const TITLES: &[&str] = &[
    "{name} выдал момент на стриме",
    "Чат взорвался на стриме {name}",
    "{name}: лучший момент стрима",
    "Этот момент у {name} разнёс чат",
    "{name} и момент, который все клипали",
];

fn tag(text: &str) -> String {
    let t: String = text.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || ('А'..='я').contains(c) || *c == 'ё' || *c == 'Ё').collect();
    if t.chars().count() >= 2 { format!("#{}", t.to_lowercase()) } else { String::new() }
}

/// Описание клипа: название и строка хештегов под ним.
pub fn describe(login: &str, name: &str, game: &str, title: &str, key: &str) -> String {
    // стример с Kick хранится как «ник@kick»: в название и хештеги идёт чистый ник и своя площадка
    let kick = crate::kick::is(login);
    let yt = crate::youtube_live::is(login);
    let (login, name) = (crate::kick::slug(login), crate::kick::slug(name));
    let name = if name.is_empty() { login } else { name };
    let mut title = title.trim().to_string();
    if title.is_empty() {
        let i = crc32fast::hash(format!("{login}{key}").as_bytes()) as usize % TITLES.len();
        title = TITLES[i].replace("{name}", name);
    }
    let platform = if yt { "#youtube" } else if kick { "#kick" } else { "#twitch" };
    tagged_description(&title, [tag(login), tag(name), tag(game)].into_iter().chain(
        [platform, "#стрим", "#клипы", "#моменты", "#нарезка"].map(String::from)
    ))
}

/// Лимит относится ко всему сгенерированному описанию, включая название с площадки.
/// Даже если в заголовке уже шесть тегов, сохраняем все слова.
pub(crate) fn tagged_description(title: &str, candidates: impl IntoIterator<Item = String>) -> String {
    use std::{collections::HashSet, sync::LazyLock};
    const LIMIT: usize = 5;
    static HASH: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"#[\p{L}\p{M}\p{N}_]+").unwrap());
    let mut seen = HashSet::new();
    let mut text = String::new();
    let mut prev = 0;
    for m in HASH.find_iter(title) {
        let left = &title[..m.start()];
        // Оставляем нетронутыми якоря ссылок.
        if left.split_whitespace().next_back().is_some_and(|s| s.contains("://"))
            && !left.ends_with(char::is_whitespace) {continue;}
        text.push_str(&title[prev..m.start()]);
        let value = m.as_str();
        if seen.len() < LIMIT && seen.insert(value.to_lowercase()) {
            text.push_str(value);
        } else {
            text.push_str(&value[1..]);
        }
        prev = m.end();
    }
    text.push_str(&title[prev..]);
    let mut tags = vec![];
    for candidate in candidates {
        if seen.len() >= LIMIT {break;}
        if !candidate.is_empty() && seen.insert(candidate.to_lowercase()) {tags.push(candidate);}
    }
    if !tags.is_empty() {
        text.push_str("\n\n");
        text.push_str(&tags.join(" "));
    }
    text
}

#[cfg(test)]
mod description_tests {
    use super::*;
    #[test]
    fn tags_include_title_and_ignore_duplicates() {
        for (nick,platform) in [("orbita","#twitch"),("orbita@kick","#kick"),("yt:orbita","#youtube")] {
            let v=describe(nick,"Орбита","ДБД","Успел! #Орбита #дбд","1");
            assert!(v.contains(platform),"{v}");
            assert_eq!(v.matches('#').count(),5);
            assert_eq!(v.to_lowercase().matches("#дбд").count(),1);
        }
        let v=tagged_description("#а #б #в #г #д #е #А",["#фильм".into()]);
        assert_eq!(v,"#а #б #в #г #д е А");
        assert_eq!(tagged_description("https://example.org/a#part #ролик",["#Ролик".into()]),"https://example.org/a#part #ролик");
    }
}

// ---------- скачиваемые инструменты ----------

pub fn ytdlp_path() -> PathBuf {
    let path = tools_dir().join("manual").join("yt-dlp.exe");
    [ff::imported("yt-dlp.exe"), ff::exe_dir().join("yt-dlp.exe"), path.clone()].into_iter().find(|p|p.is_file())
        .or_else(||ff::which("yt-dlp.exe")).unwrap_or(path)
}

/// Explicitly installed or bundled tools; no automatic execution from an
/// unpinned feed and no fallback to previous unverified downloads.
pub fn ensure_ytdlp(_say: &dyn Fn(String)) -> R<PathBuf> {
    let p = ytdlp_path();
    if p.is_file() { Ok(p) } else {
        Err(format!("Для YouTube установи официальный yt-dlp.exe рядом с FastClipper, в PATH или в {}.", tools_dir().join("manual").display()))
    }
}

/// Останавливает процесс вместе с его потомками: yt-dlp.exe сам запускает настоящий процесс и ffmpeg,
/// и простое завершение оставляло их работать и держать временные файлы.
fn kill_tree(child: &mut std::process::Child) {
    let mut c = Command::new("taskkill");
    ff::hide(&mut c);
    let _ = c.args(["/PID", &child.id().to_string(), "/T", "/F"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
    let _ = child.kill();
    let _ = child.wait();
}

/// Запускает yt-dlp. Строки прогресса «PROG done/total» уходят в progress, остальное собирается в ответ.
fn ytdlp(args: &[String], stop: Option<&AtomicBool>, mut progress: impl FnMut(f64)) -> R<String> {
    let exe = ensure_ytdlp(&|_| {})?;
    let mut c = Command::new(exe);
    ff::hide(&mut c);
    if let Some(f) = ff::ffmpeg() {
        c.arg("--ffmpeg-location").arg(f.parent().unwrap_or(Path::new(".")));
    }
    // без этих пределов yt-dlp при закрытом или молчащем сервере ждал по пять минут на каждую попытку
    c.args(["--socket-timeout", "20", "--retries", "2", "--fragment-retries", "3", "--extractor-retries", "1"]);
    c.args(["--no-warnings", "--no-playlist", "--newline", "--progress-template", "download:PROG %(progress.downloaded_bytes)s %(progress.total_bytes,progress.total_bytes_estimate)s"]);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("yt-dlp не запустился: {e}"))?;
    let err = child.stderr.take();
    let mut out = String::new();
    // сторож: «Стоп» и молчание дольше IDLE секунд. Чтение вывода само этого не заметит, пока yt-dlp молчит.
    const IDLE: u64 = 150;
    let pid = child.id();
    let t0 = std::time::Instant::now();
    let last = std::sync::atomic::AtomicU64::new(0);
    let finished = AtomicBool::new(false);
    let why = AtomicUsize::new(0);
    let so = child.stdout.take();
    let err_bytes = Mutex::new(Vec::<u8>::new());
    std::thread::scope(|sc| {
        sc.spawn(|| {
            let mut killed_at: Option<std::time::Instant> = None;
            while !finished.load(Ordering::Relaxed) {
                std::thread::sleep(std::time::Duration::from_millis(300));
                let stopped = stop.is_some_and(|s| s.load(Ordering::Relaxed));
                let idle = t0.elapsed().as_secs().saturating_sub(last.load(Ordering::Relaxed)) > IDLE;
                // убиваем и повторяем раз в три секунды, пока чтение вывода не закончится: с первого раза
                // дерево процессов (yt-dlp и его ffmpeg) снимается не всегда
                if (stopped || idle || killed_at.is_some()) && killed_at.is_none_or(|t| t.elapsed().as_secs() >= 3) {
                    if killed_at.is_none() {
                        why.store(if stopped { 1 } else { 2 }, Ordering::Relaxed);
                    }
                    killed_at = Some(std::time::Instant::now());
                    let mut k = Command::new("taskkill");
                    ff::hide(&mut k);
                    let _ = k.args(["/PID", &pid.to_string(), "/T", "/F"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
                }
            }
        });
        // stderr читаем кусками и тоже считаем признаком жизни: отрезок ролика yt-dlp качает через ffmpeg,
        // а тот пишет ход только сюда. Байтами, а не текстом: ошибки Windows приходят не в UTF-8
        sc.spawn(|| {
            if let Some(mut e) = err {
                let mut b = [0u8; 4096];
                while let Ok(n) = std::io::Read::read(&mut e, &mut b) {
                    if n == 0 {
                        break;
                    }
                    last.store(t0.elapsed().as_secs(), Ordering::Relaxed);
                    let mut g = err_bytes.lock().unwrap();
                    // хвоста достаточно: причина всегда в последних строках
                    if g.len() > 200_000 {
                        g.drain(..100_000);
                    }
                    g.extend_from_slice(&b[..n]);
                }
            }
        });
        if let Some(so) = so {
            for line in BufReader::new(so).split(10).map_while(Result::ok) {
                let line = String::from_utf8_lossy(&line).trim_end().to_string();
                last.store(t0.elapsed().as_secs(), Ordering::Relaxed);
                if let Some(rest) = line.strip_prefix("PROG ") {
                    let mut it = rest.split_whitespace().map(|x| x.parse::<f64>().unwrap_or(0.0));
                    if let (Some(a), Some(b)) = (it.next(), it.next()) {
                        if b > 0.0 {
                            progress((a / b).min(1.0));
                        }
                    }
                } else {
                    out.push_str(&line);
                    out.push(char::from(10));
                }
            }
        }
        finished.store(true, Ordering::Relaxed);
    });
    match why.load(Ordering::Relaxed) {
        1 => {
            kill_tree(&mut child);
            return Err("остановлено".into());
        }
        2 => {
            kill_tree(&mut child);
            return Err(format!("сайт молчит дольше {IDLE} секунд. Похоже на блокировку — включи обход (zapret или VPN) для всей системы и повтори"));
        }
        _ => {}
    }
    let st = child.wait().map_err(|e| e.to_string())?;
    let e = String::from_utf8_lossy(&err_bytes.lock().unwrap()).to_string();
    if !st.success() {
        let msg = e.lines().rev().find(|l| l.contains("ERROR")).unwrap_or(e.trim()).to_string();
        // сайт не находится или соединение рвётся: почти всегда блокировка, говорим это по-человечески
        let low = msg.to_lowercase();
        // включён прокси, а за ним никого: обычно VPN-программу закрыли, а прокси в настройках Windows остался
        if low.contains("connect to proxy") || low.contains("proxyerror") {
            return Err("прокси не отвечает. Похоже на блокировку связи: VPN-программа, через которую идёт интернет, не запущена. Запусти её или выключи прокси в настройках Windows и повтори".into());
        }
        if low.contains("failed to resolve") || low.contains("getaddrinfo") || low.contains("name or service not known") {
            return Err("сайт не открывается с этого компьютера: адрес не находится. Похоже на блокировку — включи обход (zapret или VPN) для всей системы, а не только для браузера, и повтори".into());
        }
        if low.contains("timed out") || low.contains("connection reset") || low.contains("ssl") && low.contains("eof") {
            return Err("сайт не отвечает: соединение обрывается. Похоже на блокировку — включи обход (zapret или VPN) для всей системы и повтори".into());
        }
        return Err(if msg.is_empty() { "yt-dlp завершился с ошибкой".into() } else { msg.chars().take(240).collect() });
    }
    Ok(out)
}

#[derive(Clone, Debug, Default)]
pub struct YtVideo {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub length: u64,
    pub views: u64,
    pub live: bool,
    pub url: String,
}

fn yv(e: &Value) -> YtVideo {
    let id = e["id"].as_str().unwrap_or("").to_string();
    YtVideo {
        title: e["title"].as_str().unwrap_or("").into(),
        channel: e["channel"].as_str().or(e["uploader"].as_str()).unwrap_or("").into(),
        length: e["duration"].as_f64().unwrap_or(0.0) as u64,
        views: e["view_count"].as_u64().unwrap_or(0),
        live: e["is_live"].as_bool().unwrap_or(false) || e["live_status"].as_str() == Some("is_live"),
        url: e["webpage_url"].as_str().map(String::from).unwrap_or(format!("https://www.youtube.com/watch?v={id}")),
        id,
    }
}

pub fn yt_search(q: &str, count: u32) -> R<Vec<YtVideo>> {
    yt_search_with_stop(q, count, None)
}

pub fn yt_search_with_stop(q: &str, count: u32, stop: Option<&AtomicBool>) -> R<Vec<YtVideo>> {
    let out = ytdlp(&["--flat-playlist".into(), "-J".into(), format!("ytsearch{count}:{q}")], stop, |_| {})?;
    let d: Value = serde_json::from_str(out.trim()).map_err(|e| e.to_string())?;
    Ok(d["entries"].as_array().cloned().unwrap_or_default().iter().filter(|e| e["id"].is_string()).map(|e| {
        let mut v = yv(e);
        v.url = format!("https://www.youtube.com/watch?v={}", v.id);
        v
    }).collect())
}

pub fn yt_preview_info(id: &str, stop: &AtomicBool) -> R<YtVideo> {
    let url = format!("https://www.youtube.com/watch?v={id}");
    let out = ytdlp(&["-J".into(), "--skip-download".into(), "--ignore-no-formats-error".into(), "--".into(), url], Some(stop), |_| {})?;
    let data: Value = serde_json::from_str(out.trim()).map_err(|e| e.to_string())?;
    let video = yv(&data);
    if video.id != id || video.title.is_empty() { return Err("YouTube не вернул данные ролика.".into()); }
    Ok(video)
}

pub fn yt_info(url: &str) -> R<YtVideo> {
    yt_info_with_stop(url, &AtomicBool::new(false))
}

pub fn yt_info_with_stop(url: &str, stop: &AtomicBool) -> R<YtVideo> {
    let out = ytdlp(&["-J".into(), "--skip-download".into(), "--".into(), url.into()], Some(stop), |_| {})?;
    let d: Value = serde_json::from_str(out.trim()).map_err(|e| e.to_string())?;
    let video = yv(&d);
    if video.live {
        return Err("Эфир ещё идёт. Для нарезки записи дождись его завершения.".into());
    }
    if matches!(d["live_status"].as_str(), Some("is_upcoming" | "post_live")) {
        return Err("Запись этого эфира пока недоступна.".into());
    }
    Ok(video)
}

fn find_out(folder: &Path, stem: &str) -> Option<PathBuf> {
    std::fs::read_dir(folder).ok()?.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| {
        p.file_stem().is_some_and(|s| s.to_string_lossy() == stem) && !p.extension().is_some_and(|x| x == "part" || x == "ytdl")
    })
}

/// Скачивает только звук для разбора.
pub fn yt_audio(url: &str, folder: &Path, stop: &AtomicBool, progress: impl FnMut(f64)) -> R<PathBuf> {
    ytdlp(&["-f".into(), "ba[abr<=80]/ba/worstaudio/b".into(), "-o".into(), folder.join("audio.%(ext)s").to_string_lossy().into(), "--".into(), url.into()], Some(stop), progress)?;
    find_out(folder, "audio").ok_or("звук не скачался".into())
}

/// Скачивает ролик в низком качестве без звука: нужен только чтобы следить за чатом на картинке.
pub fn yt_video_low(url: &str, folder: &Path, stop: &AtomicBool, progress: impl FnMut(f64)) -> R<PathBuf> {
    ytdlp(&["-f".into(), "bv*[height<=480][height>=240]/bv*[height<=720]/b[height<=480]/b".into(), "-o".into(), folder.join("low.%(ext)s").to_string_lossy().into(), "--".into(), url.into()], Some(stop), progress)?;
    find_out(folder, "low").ok_or("видео не скачалось".into())
}

/// Фильм или серия по ссылке с любого сайта, который понимает yt-dlp: лёгкая копия со звуком для разбора.
pub fn movie_low(url: &str, folder: &Path, stop: &AtomicBool, progress: impl FnMut(f64)) -> R<PathBuf> {
    ytdlp(
        &[
            "-f".into(), "bv*[height<=360]+ba/b[height<=480]/bv*[height<=480]+ba/b".into(),
            "--merge-output-format".into(), "mp4".into(),
            "-o".into(), folder.join("movie.%(ext)s").to_string_lossy().into(),
            "--".into(), url.into(),
        ],
        Some(stop),
        progress,
    )?;
    find_out(folder, "movie").ok_or("видео не скачалось".into())
}

/// Одна локальная копия видео для последовательной нарезки.
pub fn download_video(url: &str, folder: &Path, max_h: u32, stop: &AtomicBool, progress: impl FnMut(f64)) -> R<PathBuf> {
    ytdlp(
        &[
            "--no-playlist".into(),
            "-f".into(), format!("bv*[height<={max_h}]+ba/b[height<={max_h}]/b"),
            "--merge-output-format".into(), "mkv".into(),
            "-o".into(), folder.join("source.%(ext)s").to_string_lossy().into(),
            "--".into(), url.into(),
        ],
        Some(stop),
        progress,
    )?;
    find_out(folder, "source").ok_or("видео не скачалось".into())
}

/// Скачивает отрезок ролика в mp4.
pub fn yt_cut(url: &str, start: u64, dur: u64, out: &Path, max_h: u32, stop: &AtomicBool) -> R<PathBuf> {
    cut_url(url, start as f64, dur as f64, out, max_h, stop, true)
}

pub fn cut_url(url: &str, start: f64, dur: f64, out: &Path, max_h: u32, stop: &AtomicBool, exact: bool) -> R<PathBuf> {
    let stem = out.with_extension("");
    let mut args = vec![
            "-f".into(), format!("bv*[height<={max_h}]+ba/b[height<={max_h}]/b[height<=?{max_h}]"),
            "--merge-output-format".into(), "mp4".into(),
            "--remux-video".into(), "mp4".into(),
            "--download-sections".into(), format!("*{start:.3}-{:.3}", start + dur),
            "-o".into(), format!("{}.%(ext)s", stem.to_string_lossy()),
    ];
    if exact {
        args.extend([
            "--force-keyframes-at-cuts".into(),
            "--downloader-args".into(), "ffmpeg_i:-threads 2 -filter_threads 2".into(),
            "--downloader-args".into(), "ffmpeg_o:-c:v libx264 -preset veryfast -crf 18 -threads:v 4 -pix_fmt yuv420p -c:a aac -b:a 192k".into(),
        ]);
    }
    args.extend(["--".into(), url.into()]);
    crate::diagnostics::record(format_args!("yt-dlp | отрезок {dur:.2}с высота до {max_h} точный={exact}"));
    let result=ytdlp(&args, Some(stop), |_| {});
    crate::diagnostics::record(format_args!("yt-dlp | отрезок получен={}",result.is_ok() && out.exists()));
    result?;
    if out.exists() { Ok(out.to_path_buf()) } else { Err("YouTube не отдал отрезок".into()) }
}

/// Прогноз сетевого трафика по выбранным видео- и аудиодорожкам, без скачивания записи.
pub fn section_bytes(url: &str, seconds: f64, max_h: u32, stop: &AtomicBool) -> Option<u64> {
    if !ytdlp_path().is_file() { return None; }
    let data = ytdlp(&["-J".into(), "--skip-download".into(), "-f".into(),
        format!("bv*[height<={max_h}]+ba/b[height<={max_h}]/b[height<=?{max_h}]"), "--".into(), url.into()], Some(stop), |_| {}).ok()?;
    let v: Value = serde_json::from_str(data.trim()).ok()?;
    let length = v["duration"].as_f64().filter(|v| *v > 0.0);
    let estimate = |track: &Value| {
        let bytes = track["filesize"].as_f64().or_else(|| track["filesize_approx"].as_f64());
        match (length, bytes) {
            (Some(full), Some(bytes)) => Some(bytes * (seconds / full).min(1.0)),
            _ => track["tbr"].as_f64().map(|rate| rate * 125.0 * seconds),
        }
    };
    let total = if let Some(tracks) = v["requested_formats"].as_array() {
        tracks.iter().map(estimate).sum::<Option<f64>>()?
    } else { estimate(&v)? };
    (total > 0.0).then_some(total.ceil() as u64)
}

/// Один кадр ролика в момент at, чтобы показать, где чат. Возвращает (путь, длина ролика).
pub fn yt_frame(url: &str, at: u64, out: &Path) -> R<(PathBuf, u64)> {
    let o = ytdlp(&["-f".into(), "bv*[height<=720]/b[height<=720]/b".into(), "--print".into(), "duration".into(), "-g".into(), "--".into(), url.into()], None, |_| {})?;
    let mut lines = o.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next().unwrap_or("");
    let (dur, src) = if first.starts_with("http") { (0.0, first.to_string()) } else { (first.parse::<f64>().unwrap_or(0.0), lines.next().unwrap_or("").to_string()) };
    if !src.starts_with("http") {
        return Err("YouTube не отдал видео".into());
    }
    let r = ff::run(&["-ss", &at.to_string(), "-user_agent", ff::UA, "-i", &src, "-frames:v", "1", "-q:v", "3", &out.to_string_lossy()]);
    if !ff::ok(&r) || !out.exists() {
        return Err("кадр не получился".into());
    }
    Ok((out.to_path_buf(), dur as u64))
}

// ---------- база стримеров ----------

fn one(login: &str, old: Option<&BaseRow>) -> Option<BaseRow> {
    let q = "query($l:String!){user(login:$l){login displayName followers{totalCount} stream{viewersCount}}}";
    let d = twitch::gql(q, json!({"l": login})).ok()?;
    let u = &d["user"];
    if u.is_null() {
        return None;
    }
    let clips = twitch::top_clips(login, "LAST_WEEK", 10).ok();
    let name = u["displayName"].as_str().unwrap_or(login).to_string();
    let yt = yt_search(&format!("{name} нарезка"), 8).ok();
    Some(BaseRow {
        login: u["login"].as_str().unwrap_or(login).into(),
        name,
        followers: u["followers"]["totalCount"].as_u64().unwrap_or(0),
        live: !u["stream"].is_null(),
        clip_views: clips.as_ref().map_or_else(|| old.map_or(0, |r|r.clip_views), |v| v.iter().map(|c|c.views).sum()),
        clips: clips.as_ref().map_or_else(|| old.map_or(0, |r|r.clips), |v|v.len() as u32),
        yt_views: yt.map_or_else(|| old.map_or(0, |r|r.yt_views), |v|v.iter().map(|e|e.views).sum()),
        score: 0,
    })
}

/// Параллельно обрабатывает список в `threads` потоках, сохраняя порядок.
pub fn par_map<T: Send + Sync, U: Send>(items: &[T], threads: usize, f: impl Fn(&T) -> U + Sync) -> Vec<U> {
    let next = AtomicUsize::new(0);
    let out: Mutex<Vec<(usize, U)>> = Mutex::new(vec![]);
    std::thread::scope(|sc| {
        for _ in 0..threads.max(1) {
            sc.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= items.len() {
                    break;
                }
                let r = f(&items[i]);
                out.lock().unwrap().push((i, r));
            });
        }
    });
    let mut v = out.into_inner().unwrap();
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}

/// Собирает рейтинг: насколько стримера клипают на Twitch и ищут его нарезки на YouTube.
pub fn build_base(logins: &[String], previous: &[BaseRow], progress: impl Fn(f64) + Sync) -> Vec<BaseRow> {
    let done = AtomicUsize::new(0);
    let mut rows: Vec<BaseRow> = par_map(logins, 3, |l| {
        let r = one(l, previous.iter().find(|r|r.login.eq_ignore_ascii_case(l)));
        progress((done.fetch_add(1, Ordering::SeqCst) + 1) as f64 / logins.len() as f64);
        r
    })
    .into_iter()
    .flatten()
    .collect();
    if rows.is_empty() {
        return rows;
    }
    for old in previous {
        if logins.iter().any(|l|l.eq_ignore_ascii_case(&old.login)) &&
           !rows.iter().any(|r|r.login.eq_ignore_ascii_case(&old.login)) {
            rows.push(old.clone());
        }
    }
    let lg = |x: u64| ((x + 1) as f64).log10();
    let mc = rows.iter().map(|r| lg(r.clip_views)).fold(0.0, f64::max).max(1e-9);
    let my = rows.iter().map(|r| lg(r.yt_views)).fold(0.0, f64::max).max(1e-9);
    let mf = rows.iter().map(|r| lg(r.followers)).fold(0.0, f64::max).max(1e-9);
    for r in rows.iter_mut() {
        r.score = (45.0 * lg(r.clip_views) / mc + 40.0 * lg(r.yt_views) / my + 15.0 * lg(r.followers) / mf).round() as i32;
    }
    rows.sort_by(|a, b| b.score.cmp(&a.score));
    rows
}

#[derive(Clone, Debug)]
pub struct LiveRow {
    pub login: String,
    pub id: String,
    pub name: String,
    pub viewers: u64,
}

/// Кто из списка сейчас в эфире, по убыванию зрителей.
pub fn live_now(logins: &[String], progress: impl Fn(f64) + Sync) -> Vec<LiveRow> {
    let q = "query($l:String!){user(login:$l){id login displayName stream{viewersCount}}}";
    let done = AtomicUsize::new(0);
    let mut rows: Vec<LiveRow> = par_map(logins, 8, |l| {
        let u = twitch::gql(q, json!({"l": l})).ok().map(|d| d["user"].clone());
        progress((done.fetch_add(1, Ordering::SeqCst) + 1) as f64 / logins.len() as f64);
        let u = u?;
        if u["stream"].is_null() {
            return None;
        }
        Some(LiveRow {
            login: u["login"].as_str()?.into(),
            id: u["id"].as_str().unwrap_or("").into(),
            name: u["displayName"].as_str().unwrap_or("").into(),
            viewers: u["stream"]["viewersCount"].as_u64().unwrap_or(0),
        })
    })
    .into_iter()
    .flatten()
    .collect();
    rows.sort_by(|a, b| b.viewers.cmp(&a.viewers));
    rows
}

// ---------- стоковые СДВГ-видео ----------

pub const STOCK_TOPICS: &[&str] = &["Minecraft — паркур", "GTA V — мега-рампы", "SuperTux — спидран", "Даунхилл — спуск на велосипеде"];

const GAMEPLAY: &str = "https://raw.githubusercontent.com/Prixeree/docuforge-assets/af1ecb7a85c0b5d4dfd1af3ebe80bd75cca800b1/clips/hd/";
const LICENSE: &str = "Creative Commons Attribution 3.0 — https://creativecommons.org/licenses/by/3.0/";

/// Готовые отрезки с известным источником и автором. Список закреплён на конкретных файлах.
pub fn stock_download(name: &str, folder: &Path, stop: &AtomicBool, progress: impl Fn(f64)) -> R<PathBuf> {
    let (urls, author, source) = match name {
        "Minecraft — паркур" => (
            ["BXUA2FncVPI_00.mp4", "BXUA2FncVPI_01.mp4", "BXUA2FncVPI_02.mp4"].map(|file| format!("{GAMEPLAY}{file}")).to_vec(),
            "Orbital - No Copyright Gameplay",
            "https://youtu.be/BXUA2FncVPI",
        ),
        "GTA V — мега-рампы" => (
            ["weAUrmRLpnk_00.mp4", "weAUrmRLpnk_01.mp4", "weAUrmRLpnk_02.mp4"].map(|file| format!("{GAMEPLAY}{file}")).to_vec(),
            "Orbital - No Copyright Gameplay",
            "https://youtu.be/weAUrmRLpnk",
        ),
        "SuperTux — спидран" => (
            vec!["https://upload.wikimedia.org/wikipedia/commons/c/cc/SuperTux_0.4.0_Ice_in_the_Hole_speedrun.webm".into()],
            "SuperTux Development Team, brmbrmcar",
            "https://commons.wikimedia.org/wiki/File:SuperTux_0.4.0_Ice_in_the_Hole_speedrun.webm",
        ),
        "Даунхилл — спуск на велосипеде" => (
            vec!["https://upload.wikimedia.org/wikipedia/commons/9/98/Mountain_biking_Downhill.webm".into()],
            "Mountain Biking TV",
            "https://commons.wikimedia.org/wiki/File:Mountain_biking_Downhill.webm",
        ),
        _ => return Err("нет такой подборки".into()),
    };
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let Some((url, out)) = urls.iter().enumerate().find_map(|(i, url)| {
        let path = folder.join(format!("{name} {:02}.mp4", i + 1));
        (!path.exists() && !path.with_extension("credits.txt").exists()).then_some((url,path))
    }) else {
        return Err("Все видео этой темы уже скачаны.".into());
    };

    let tmp = folder.join(format!("_stock_{:016x}", rand::random::<u64>()));
    let downloaded = tmp.with_extension("src");
    let converted = tmp.with_extension("mp4");
    let result = (|| {
        twitch::download(url, &downloaded, Some(stop), |p| progress(0.9 * p))?;
        let src_path = downloaded.to_string_lossy();
        let dst_path = converted.to_string_lossy();
        let mut args = vec!["-i", &src_path, "-map", "0:v:0", "-an"];
        if url.ends_with(".mp4") {
            args.extend(["-c:v", "copy"]);
        } else {
            args.extend(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-preset", "veryfast", "-crf", "20"]);
        }
        let attribution = format!("{name} | {author} | {source} | {LICENSE} | Без звука.");
        let comment = format!("comment={attribution}");
        args.extend(["-metadata", &comment, "-movflags", "+faststart", &dst_path]);
        let encoded = ff::run_stoppable(&args, stop, Duration::from_secs(600));
        if !ff::ok(&encoded) || ff::video_duration(&dst_path) <= 0.0 {
            return Err(ff::err_text(&encoded));
        }
        if stop.load(Ordering::Relaxed) {
            return Err("остановлено".into());
        }
        use std::io::Write;
        let credits=out.with_extension("credits.txt");
        let mut f=std::fs::File::create_new(&credits).map_err(|e|format!("Не удалось сохранить сведения об авторе: {e}"))?;
        let written=f.write_all(attribution.replace(" | ","\n").as_bytes()).and_then(|_|f.sync_all());
        drop(f);
        if let Err(err)=written.and_then(|_|crate::store::publish_created(&converted,&out)){
            let _=std::fs::remove_file(&credits);
            return Err(format!("Не удалось сохранить фон и сведения об авторе: {err}"));
        }
        progress(1.0);
        Ok(out)
    })();
    let _ = std::fs::remove_file(downloaded);
    let _ = std::fs::remove_file(converted);
    result
}
