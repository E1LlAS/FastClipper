//! Описания клипов, YouTube (через yt-dlp), база стримеров, стоковые видео.
use crate::ff;
use crate::store::{tools_dir, BaseRow};
use crate::twitch::{self, R};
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
    let name = if name.is_empty() { login } else { name };
    let mut title = title.trim().to_string();
    if title.is_empty() {
        let i = crc32fast::hash(format!("{login}{key}").as_bytes()) as usize % TITLES.len();
        title = TITLES[i].replace("{name}", name);
    }
    let mut out: Vec<String> = vec![];
    for t in [tag(login), tag(name), tag(game)]
        .into_iter()
        .chain(["#twitch", "#твич", "#стрим", "#стример", "#нарезка", "#клипы", "#моменты", "#рекомендации"].map(String::from))
    {
        if !t.is_empty() && !out.contains(&t) {
            out.push(t);
        }
    }
    format!("{title}\n\n{}", out.join(" "))
}

// ---------- скачиваемые инструменты ----------

pub fn ytdlp_path() -> PathBuf {
    tools_dir().join("yt-dlp.exe")
}

static TOOL_LOCK: Mutex<()> = Mutex::new(());

/// yt-dlp.exe скачивается при первом обращении к YouTube.
pub fn ensure_ytdlp(say: &dyn Fn(String)) -> R<PathBuf> {
    let _g = TOOL_LOCK.lock().unwrap();
    let p = ytdlp_path();
    if p.is_file() {
        return Ok(p);
    }
    std::fs::create_dir_all(tools_dir()).map_err(|e| e.to_string())?;
    say("Скачиваю yt-dlp для работы с YouTube, один раз…".into());
    twitch::download("https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe", &p, None, |f| {
        say(format!("Скачиваю yt-dlp для работы с YouTube, один раз… {:.0}%", f * 100.0))
    })
    .map_err(|e| format!("yt-dlp не скачался: {e}"))?;
    // без этого в строке состояния навсегда оставалось «…100%», будто скачивание ещё идёт
    say("yt-dlp скачан, YouTube готов к работе".into());
    Ok(p)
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
    c.args(["--no-warnings", "--no-playlist", "--newline", "--progress-template", "download:PROG %(progress.downloaded_bytes)s %(progress.total_bytes,progress.total_bytes_estimate)s"]);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = c.spawn().map_err(|e| format!("yt-dlp не запустился: {e}"))?;
    let err = child.stderr.take();
    let errt = std::thread::spawn(move || {
        let mut s = String::new();
        if let Some(mut e) = err {
            let _ = std::io::Read::read_to_string(&mut e, &mut s);
        }
        s
    });
    let mut out = String::new();
    if let Some(so) = child.stdout.take() {
        for line in BufReader::new(so).lines().map_while(Result::ok) {
            if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
                kill_tree(&mut child);
                return Err("остановлено".into());
            }
            if let Some(rest) = line.strip_prefix("PROG ") {
                let mut it = rest.split_whitespace().map(|x| x.parse::<f64>().unwrap_or(0.0));
                if let (Some(a), Some(b)) = (it.next(), it.next()) {
                    if b > 0.0 {
                        progress((a / b).min(1.0));
                    }
                }
            } else {
                out.push_str(&line);
                out.push('\n');
            }
        }
    }
    let st = child.wait().map_err(|e| e.to_string())?;
    let e = errt.join().unwrap_or_default();
    if !st.success() {
        let msg = e.lines().rev().find(|l| l.contains("ERROR")).unwrap_or(e.trim()).to_string();
        // сайт не находится или соединение рвётся: почти всегда блокировка, говорим это по-человечески
        let low = msg.to_lowercase();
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
    pub url: String,
}

fn yv(e: &Value) -> YtVideo {
    let id = e["id"].as_str().unwrap_or("").to_string();
    YtVideo {
        title: e["title"].as_str().unwrap_or("").into(),
        channel: e["channel"].as_str().or(e["uploader"].as_str()).unwrap_or("").into(),
        length: e["duration"].as_f64().unwrap_or(0.0) as u64,
        views: e["view_count"].as_u64().unwrap_or(0),
        url: e["webpage_url"].as_str().map(String::from).unwrap_or(format!("https://www.youtube.com/watch?v={id}")),
        id,
    }
}

pub fn yt_search(q: &str, count: u32) -> R<Vec<YtVideo>> {
    let out = ytdlp(&["--flat-playlist".into(), "-J".into(), format!("ytsearch{count}:{q}")], None, |_| {})?;
    let d: Value = serde_json::from_str(out.trim()).map_err(|e| e.to_string())?;
    Ok(d["entries"].as_array().cloned().unwrap_or_default().iter().filter(|e| e["id"].is_string()).map(|e| {
        let mut v = yv(e);
        v.url = format!("https://www.youtube.com/watch?v={}", v.id);
        v
    }).collect())
}

pub fn yt_info(url: &str) -> R<YtVideo> {
    let out = ytdlp(&["-J".into(), "--skip-download".into(), "--".into(), url.into()], None, |_| {})?;
    let d: Value = serde_json::from_str(out.trim()).map_err(|e| e.to_string())?;
    Ok(yv(&d))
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

/// Скачивает отрезок ролика в mp4.
pub fn yt_cut(url: &str, start: u64, dur: u64, out: &Path, max_h: u32, stop: &AtomicBool) -> R<PathBuf> {
    let stem = out.with_extension("");
    ytdlp(
        &[
            "-f".into(), format!("bv*[height<={max_h}]+ba/b[height<={max_h}]/b"),
            "--merge-output-format".into(), "mp4".into(),
            "--download-sections".into(), format!("*{start}-{}", start + dur),
            "-o".into(), format!("{}.%(ext)s", stem.to_string_lossy()),
            "--".into(), url.into(),
        ],
        Some(stop),
        |_| {},
    )?;
    if out.exists() { Ok(out.to_path_buf()) } else { Err("YouTube не отдал отрезок".into()) }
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

fn one(login: &str) -> Option<BaseRow> {
    let q = "query($l:String!){user(login:$l){login displayName followers{totalCount} stream{viewersCount}}}";
    let d = twitch::gql(q, json!({"l": login})).ok()?;
    let u = &d["user"];
    if u.is_null() {
        return None;
    }
    let clips = twitch::top_clips(login, "LAST_WEEK", 10).unwrap_or_default();
    let name = u["displayName"].as_str().unwrap_or(login).to_string();
    let yt = yt_search(&format!("{name} нарезка"), 8).unwrap_or_default();
    Some(BaseRow {
        login: u["login"].as_str().unwrap_or(login).into(),
        name,
        followers: u["followers"]["totalCount"].as_u64().unwrap_or(0),
        live: !u["stream"].is_null(),
        clip_views: clips.iter().map(|c| c.views).sum(),
        clips: clips.len() as u32,
        yt_views: yt.iter().map(|v| v.views).sum(),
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
pub fn build_base(logins: &[String], progress: impl Fn(f64) + Sync) -> Vec<BaseRow> {
    let done = AtomicUsize::new(0);
    let mut rows: Vec<BaseRow> = par_map(logins, 6, |l| {
        let r = one(l);
        progress((done.fetch_add(1, Ordering::SeqCst) + 1) as f64 / logins.len() as f64);
        r
    })
    .into_iter()
    .flatten()
    .collect();
    if rows.is_empty() {
        return rows;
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

pub const STOCK_QUERIES: &[(&str, &str)] = &[
    ("Паркур в Minecraft", "minecraft parkour gameplay no copyright vertical"),
    ("Subway Surfers", "subway surfers gameplay no copyright"),
    ("GTA мега-рампы", "gta 5 mega ramp gameplay no copyright"),
    ("Trackmania", "trackmania gameplay no copyright"),
    ("Geometry Dash", "geometry dash gameplay no copyright"),
    ("Чистка ковров", "satisfying carpet cleaning no copyright"),
    ("Резка мыла", "satisfying soap cutting no copyright"),
    ("Kinetic sand", "satisfying kinetic sand cutting no copyright"),
    ("Мраморные шарики", "marble run satisfying no copyright"),
    // шарик отскакивает от стенок вращающихся колец и вылетает в прорезь (ball escape simulation)
    ("Шарик в кольцах", "bouncing ball escape rotating circles satisfying simulation no copyright"),
    ("Гидравлический пресс", "hydraulic press satisfying no copyright"),
    ("Слаймы", "satisfying slime asmr no copyright"),
    ("Готовка", "satisfying cooking asmr no copyright"),
];

/// Скачивает 4 минуты подходящего ролика в папку стоков. Каждый следующий раз берётся другой ролик:
/// «Название.mp4», «Название 2.mp4» и так далее. Качество до 720p (для нижней половины кадра хватает),
/// куски качаются в 4 потока, а если ролик уже в H.264 — без пережатия, только убирается звук.
pub fn stock_download(name: &str, folder: &Path, stop: &AtomicBool, progress: impl Fn(f64)) -> R<PathBuf> {
    let q = STOCK_QUERIES.iter().find(|x| x.0 == name).map(|x| x.1).ok_or("нет такого стока")?;
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let clean: String = name.chars().filter(|c| c.is_alphanumeric() || *c == ' ' || *c == '_').collect();
    let clean = clean.trim().to_string();
    // уже скачанные варианты этой темы: следующий берём со следующего ролика в поиске
    let have = (1..100).take_while(|k| folder.join(if *k == 1 { format!("{clean}.mp4") } else { format!("{clean} {k}.mp4") }).exists()).count();
    let out = folder.join(if have == 0 { format!("{clean}.mp4") } else { format!("{clean} {}.mp4", have + 1) });
    let tag = format!("_stock_tmp_{:08x}", rand::random::<u32>());
    let list = yt_search(q, 10)?;
    // ролики до 25 минут качаем целиком в 4 потока: это в 10–15 раз быстрее, чем вырезать кусок на сервере
    let mut fits: Vec<&YtVideo> = list.iter().filter(|v| v.length >= 60 && v.length <= 1500).collect();
    if fits.is_empty() {
        fits = list.iter().filter(|v| v.length == 0 || v.length >= 60).collect();
    }
    // какие ролики уже брали в стоки: не качаем один и тот же дважды
    let used_path = folder.join(".used_stock_ids.txt");
    let used: Vec<String> = std::fs::read_to_string(&used_path).unwrap_or_default().lines().map(|l| l.trim().to_string()).collect();
    let _ = have;
    for v in fits.iter().filter(|v| !used.contains(&v.id)) {
        let tmp = folder.join(&tag);
        let r = ytdlp(
            &[
                "-f".into(), "bv*[vcodec^=avc1][height<=720][height>=360]/bv*[height<=720][height>=360]/bv*[height<=720]/bv*".into(),
                "-N".into(), "4".into(),
            ]
            .into_iter()
            .chain(if v.length > 1500 || v.length == 0 { vec!["--download-sections".to_string(), "*0-240".to_string()] } else { vec![] })
            .chain(["-o".to_string(), format!("{}.%(ext)s", tmp.to_string_lossy()), v.url.clone()])
            .collect::<Vec<String>>(),
            Some(stop),
            &progress,
        );
        if r.is_err() {
            if stop.load(Ordering::Relaxed) {
                return Err("остановлено".into());
            }
            continue;
        }
        let Some(got) = find_out(folder, &tag) else { continue };
        let gs = got.to_string_lossy().to_string();
        let os = out.to_string_lossy().to_string();
        // H.264 просто перекладываем в mp4 без звука; другой кодек пережимаем быстро
        let copy = ff::run(&["-i", &gs, "-t", "240", "-map", "0:v:0", "-an", "-c:v", "copy", "-movflags", "+faststart", &os]);
        let ok = ff::ok(&copy) && out.exists() && probe_is_h264(&os);
        if !ok {
            let _ = std::fs::remove_file(&out);
            let fixed = ff::run(&["-i", &gs, "-t", "240", "-an", "-vf", "scale=-2:'min(720,ih)'", "-c:v", "libx264", "-preset", "ultrafast", "-crf", "22", "-movflags", "+faststart", &os]);
            if !ff::ok(&fixed) {
                let _ = std::fs::remove_file(&got);
                continue;
            }
        }
        let _ = std::fs::remove_file(&got);
        if out.exists() {
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&used_path) {
                let _ = std::io::Write::write_all(&mut f, format!("{}
", v.id).as_bytes());
            }
            return Ok(out);
        }
    }
    Err("подходящий ролик не скачался".into())
}

fn probe_is_h264(path: &str) -> bool {
    let o = ff::run(&["-hide_banner", "-i", path]);
    String::from_utf8_lossy(&o.stderr).contains("Video: h264")
}
