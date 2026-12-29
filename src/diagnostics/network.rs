//! Общий отчёт для кнопки «Проверить сеть» и режима --nettest.
use crate::{ff, kick, proxy, twitch, update};

pub(crate) fn network_report() -> String {
    let proxy = ["ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY"]
        .iter()
        .find_map(|n| std::env::var(n).ok().filter(|v| !v.is_empty()));
    use std::net::ToSocketAddrs;
    use std::time::{Duration, Instant};
    let clip = twitch::top_clips("evelone2004", "LAST_WEEK", 1)
        .ok()
        .and_then(|v| v.into_iter().next())
        .and_then(|c| twitch::clip_download_url(&c.slug).ok());
    let mut list: Vec<(&str, String)> = vec![
        ("Twitch, запросы", "https://gql.twitch.tv/".into()),
        ("Twitch, эфир", "https://usher.ttvnw.net/".into()),
        (
            "Модель распознавания речи",
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin".into(),
        ),
        (
            "GitHub (ffmpeg, yt-dlp, обновления)",
            "https://github.com/".into(),
        ),
        #[cfg(not(fc_creator))]
        ("YouTube (фоновые видео)", "https://www.youtube.com/".into()),
        ("Kick", "https://kick.com/".into()),
    ];
    match clip {
        Some(u) => list.insert(1, ("Twitch, файлы клипов", u)),
        None => list.insert(
            1,
            (
                "Twitch, файлы клипов",
                "https://production.assets.clips.twitchcdn.net/".into(),
            ),
        ),
    }
    let host = |u: &str| {
        u.split("://")
            .nth(1)
            .unwrap_or(u)
            .split(['/', '?', ':'])
            .next()
            .unwrap_or("")
            .to_string()
    };
    let jobs: Vec<_> = list
        .into_iter()
        .map(|(name, url)| {
            std::thread::spawn(move || {
                let h = host(&url);
                let mut out = String::new();
                if !proxy::configured() {
                    let t0 = Instant::now();
                    let addrs: Vec<std::net::SocketAddr> = (h.as_str(), 443)
                        .to_socket_addrs()
                        .map(|a| a.collect())
                        .unwrap_or_default();
                    out += &format!(
                        "  прямой маршрут: {} адресов за {:.1} с\n",
                        addrs.len(),
                        t0.elapsed().as_secs_f64()
                    );
                    for a in addrs.iter().take(4) {
                        let t = Instant::now();
                        let r = std::net::TcpStream::connect_timeout(a, Duration::from_secs(6));
                        out += &format!(
                            "  напрямую: {} за {} мс\n",
                            if r.is_ok() {
                                "есть связь"
                            } else {
                                "нет связи"
                            },
                            t.elapsed().as_millis()
                        );
                    }
                } else {
                    out += "  Прямой маршрут не проверялся: настроен прокси.\n";
                }
                let t = Instant::now();
                let r = twitch::agent_long()
                    .get(&url)
                    .header("Range", "bytes=0-65535")
                    .call();
                // любой ответ сервера, даже отказ с кодом 400 или 403, значит, что связь с ним есть
                let own_ok = r.is_ok();
                out += &format!(
                    "  программа: {} за {:.1} с\n",
                    match r {
                        Ok(mut r) => {
                            let code = r.status().as_u16();
                            let n = r.body_mut().read_to_vec().map(|v| v.len()).unwrap_or(0);
                            format!("сервер ответил (код {code}, {n} байт)")
                        }
                        Err(_) => "нет связи".into(),
                    },
                    t.elapsed().as_secs_f64()
                );
                let t = Instant::now();
                let mut c = std::process::Command::new(kick::curl_exe());
                c.args([
                    "-sS",
                    "-L",
                    "-o",
                    "NUL",
                    "-r",
                    "0-65535",
                    "--connect-timeout",
                    "15",
                    "-m",
                    "30",
                    "-w",
                    "код %{http_code}, %{size_download} байт, адрес %{remote_ip}",
                    &url,
                ]);
                let r = ff::hide(&mut c).output();
                let curl_ok = r.as_ref().is_ok_and(|o| {
                    let s = String::from_utf8_lossy(&o.stdout);
                    s.contains("код ") && !s.contains("код 000")
                });
                out += &format!(
                    "  curl: {} за {:.1} с\n",
                    match r {
                        Ok(o) => String::from_utf8_lossy(&o.stdout).trim().to_string(),
                        Err(e) => format!("не запустился ({e})"),
                    },
                    t.elapsed().as_secs_f64()
                );
                let verdict = match (own_ok, curl_ok) {
                    (true, _) => "РАБОТАЕТ",
                    (false, true) => "РАБОТАЕТ ТОЛЬКО ЗАПАСНЫМ ПУТЁМ (curl)",
                    (false, false) => "НЕТ СВЯЗИ",
                };
                format!("== {name} ({h}): {verdict}\n{out}")
            })
        })
        .collect();
    let mut text = format!(
        "FastClipper {} — проверка сети, {}\n",
        update::VERSION,
        chrono::Local::now().format("%d.%m.%Y %H:%M")
    );
    // в адресе прокси могут быть логин и пароль: в отчёт только то, что после «@»
    text += &format!(
        "Прокси: {}\n",
        if proxy.is_some() {
            "включён"
        } else {
            "не настроен"
        }
    );
    let parts: Vec<String> = jobs
        .into_iter()
        .map(|j| j.join().unwrap_or_else(|_| "== проверка сорвалась\n".into()))
        .collect();
    let bad = parts
        .iter()
        .filter(|p| p.lines().next().is_some_and(|l| l.ends_with("НЕТ СВЯЗИ")))
        .count();
    // итог одной строкой: остальное нужно только тому, кто будет разбираться
    text += &match bad {
        0 => "Итог: связь со всеми серверами есть.\n\n".to_string(),
        n if n == parts.len() && proxy.is_some() => "Итог: через прокси нет связи ни с одним сервером. Похоже, VPN-программа, через которую идёт интернет, не запущена: запусти её или выключи прокси в настройках Windows.\n\n".to_string(),
        n if n == parts.len() => "Итог: нет связи ни с одним сервером. Проверь интернет.\n\n".to_string(),
        n => format!("Итог: нет связи с {n} из {} серверов (ниже помечены «НЕТ СВЯЗИ»). Обычно их не пускает провайдер: помогает VPN для всей системы.\n\n", parts.len()),
    };
    for p in parts {
        text += &p;
        text += "\n";
    }
    text
}
