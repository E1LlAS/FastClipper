//! Читаем только законченные незашифрованные VOD с самостоятельными
//! сегментами. Все ссылки из манифеста проверяются до обращения к ним.
use super::*;
use crate::youtube_live::attributes;
use std::collections::HashMap;

#[derive(Clone)]
pub(super) struct Media {
    pub parts: Vec<Part>,
    pub duration: f64,
}
#[derive(Clone)]
pub(super) struct Part {
    pub url: Url,
    pub start: f64,
    pub end: f64,
}
impl Media {
    pub fn window(&self, range: Option<(f64, f64)>) -> R<(&[Part], f64)> {
        let Some((from, to)) = range else {
            return Ok((&self.parts, 0.));
        };
        let begin = self.parts.partition_point(|p| p.end <= from);
        let end = self.parts.partition_point(|p| p.start < to);
        let parts = self
            .parts
            .get(begin..end)
            .filter(|s| !s.is_empty())
            .ok_or("В этом промежутке нет данных.")?;
        Ok((parts, (from - parts[0].start).max(0.)))
    }
}
pub(super) fn media(frame: &Embed, source: &Url, stop: &AtomicBool) -> R<Media> {
    let data = get(source.as_str(), Some(frame), 12, 8 * 1024 * 1024, stop)?;
    parse_playlist(frame, source, &data)
}
fn parse_playlist(frame: &Embed, source: &Url, body: &str) -> R<Media> {
    let total = crate::full_recording::closed_hls_duration(body)?;
    if total > 24. * 3600. {
        return Err("Плеер вернул неожиданную длину видео.".into());
    }
    let mut parts = vec![];
    let mut start = 0.;
    let mut len = None;
    for line in body.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if line.starts_with("#EXT-X-KEY:") || line.starts_with("#EXT-X-SESSION-KEY:") {
            return Err("Защищённое видео недоступно для монтажа.".into());
        }
        if line.starts_with("#EXT-X-MAP:")
            || line.starts_with("#EXT-X-BYTERANGE:")
            || line == "#EXT-X-DISCONTINUITY"
        {
            return Err("Формат сегментов не поддерживается.".into());
        }
        if let Some(duration) = line.strip_prefix("#EXTINF:") {
            if len.is_some() {
                return Err("Пропущен фрагмент видео.".into());
            }
            len = duration
                .split(',')
                .next()
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|v| v.is_finite() && *v > 0. && *v <= 120.);
        } else if !line.starts_with('#') {
            let sec = len.take().ok_or("Нет длительности фрагмента.")?;
            let url = frame.media(source, line)?;
            parts.push(Part {
                url,
                start,
                end: start + sec,
            });
            start += sec;
        }
    }
    if len.is_some() || parts.is_empty() || (total - start).abs() > 0.05 {
        return Err("Список фрагментов неполный.".into());
    }
    Ok(Media {
        parts,
        duration: start,
    })
}

struct Variant {
    video: Url,
    audio: Vec<Url>,
    names: Vec<String>,
    width: u32,
    height: u32,
    bandwidth: u64,
}
fn variants(frame: &Embed, base: &Url, body: &str, quality: u32) -> R<Vec<Variant>> {
    if !body.trim_start().starts_with("#EXTM3U") || body.contains("#EXT-X-SESSION-KEY:") {
        return Err("Плеер не вернул открытое видео.".into());
    }
    let mut groups = HashMap::<&str, Vec<(&str, Url)>>::new();
    for line in body
        .lines()
        .filter_map(|line| line.trim().strip_prefix("#EXT-X-MEDIA:"))
    {
        let attrs: HashMap<_, _> = attributes(line).collect();
        if attrs.get("TYPE") != Some(&"AUDIO") {
            continue;
        }
        let (Some(id), Some(path)) = (attrs.get("GROUP-ID"), attrs.get("URI")) else {
            continue;
        };
        if let Ok(url) = frame.media(base, path) {
            groups
                .entry(id)
                .or_default()
                .push((attrs.get("NAME").copied().unwrap_or(""), url));
        }
    }
    let mut found = vec![];
    let mut variant = None;
    for line in body.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(info) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            variant = Some(info);
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let Some(info) = variant.take() else { continue };
        let attrs: HashMap<_, _> = attributes(info).collect();
        let Some((width, height)) = attrs
            .get("RESOLUTION")
            .and_then(|v| v.split_once('x'))
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
        else {
            continue;
        };
        if !(16..=8192).contains(&width) || !(16..=8192).contains(&height) {
            continue;
        }
        let Ok(video) = frame.media(base, line) else {
            continue;
        };
        let group = attrs.get("AUDIO").and_then(|id| groups.get(id));
        if attrs.contains_key("AUDIO") && group.is_none() {
            continue;
        }
        let (names, audio) = group
            .into_iter()
            .flatten()
            .map(|(name, u)| (name.to_string(), u.clone()))
            .unzip();
        let bandwidth = attrs
            .get("BANDWIDTH")
            .and_then(|s| s.parse().ok())
            .unwrap_or_default();
        found.push(Variant {
            video,
            audio,
            names,
            width,
            height,
            bandwidth,
        });
    }
    let limit = if quality == 0 { u32::MAX } else { quality };
    found.sort_by_key(|v| {
        if v.height <= limit {
            (0, u32::MAX - v.height)
        } else {
            (1, v.height)
        }
    });
    if found.is_empty() {
        return Err("Нет подходящей видеодорожки.".into());
    }
    Ok(found)
}
fn track_names(raw: Vec<String>, labels: &[String], order: &[u16]) -> Vec<String> {
    let same_count = raw.len() == labels.len();
    let mut names = vec![];
    for (i, key) in raw.iter().enumerate() {
        // У плеера нумерация с пропусками, например rus13, rus15, eng16.
        // Приоритет у идентификатора дорожки, даже если одна из них пропала.
        let suffix = key
            .trim_start_matches(|c: char| !c.is_ascii_digit())
            .parse::<u16>()
            .ok();
        let match_id = suffix.and_then(|id| order.iter().position(|v| *v == id));
        let index = match_id
            .or_else(|| (same_count && (suffix.is_none() || order.is_empty())).then_some(i));
        let mut name = index
            .and_then(|j| labels.get(j))
            .filter(|n| !n.is_empty())
            .unwrap_or(key)
            .clone();
        if name.is_empty() {
            name = format!("Дорожка {}", i + 1);
        }
        if names.contains(&name) {
            name = format!("{name} · {}", i + 1);
        }
        names.push(name);
    }
    names
}

pub(super) fn resolve(frame: &Embed, entry: Entry, quality: u32, stop: &AtomicBool) -> R<Offer> {
    let base = frame.media(&frame.url, &entry.hls)?;
    let body = get(base.as_str(), Some(frame), 10, 1024 * 1024, stop)?;
    let mut problem = "Нет видео.".to_owned();
    for stream in variants(frame, &base, &body, quality)?.into_iter().take(4) {
        check(stop)?;
        let video = match media(frame, &stream.video, stop) {
            Ok(m) => m,
            Err(e) => {
                problem = e;
                continue;
            }
        };
        let voices = track_names(stream.names, &entry.voices, &entry.order);
        return Ok(Offer {
            provider: frame.provider,
            frame: frame.clone(),
            duration: video.duration,
            video,
            audio: stream.audio,
            voices,
            width: stream.width,
            height: stream.height,
            bandwidth: stream.bandwidth,
            fetched: Instant::now(),
            episodes: entry.episodes,
            alternative: None,
        });
    }
    Err(problem)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame() -> Embed {
        Embed {
            provider: Provider::Collaps,
            url: Url::parse("https://api.datavex.ws/embed/movie/1").unwrap(),
        }
    }
    #[test]
    fn audio_identifiers_survive_missing_tracks_and_new_order() {
        let names = ["Дубляж".to_owned(), "Студия".into(), "Оригинал".into()];
        assert_eq!(
            track_names(vec!["eng5".into(), "rus2".into()], &names, &[0, 2, 5]),
            ["Оригинал", "Студия"]
        );
        assert_eq!(
            track_names(vec!["rus0".into(), "eng5".into()], &names, &[]),
            ["rus0", "eng5"]
        );
        assert_eq!(
            track_names(vec!["ru".into(), "en".into()], &names[..2], &[]),
            ["Дубляж", "Студия"]
        );
    }
    #[test]
    fn exact_window_uses_one_continuous_clock() {
        let f = frame();
        let data =
            "#EXTM3U\n#EXTINF:3.25,\n1.ts\n#EXTINF:2.5,\n2.ts\n#EXTINF:3,\n3.ts\n#EXT-X-ENDLIST";
        let m = parse_playlist(&f, &f.url, data).unwrap();
        let (a, t) = m.window(Some((3.25, 5.75))).unwrap();
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].start, 3.25);
        assert_eq!(t, 0.);
        let (a, t) = m.window(Some((2., 7.))).unwrap();
        assert_eq!(a.len(), 3);
        assert_eq!(t, 2.);
        for bad in [
            "http://localhost/",
            "file:///c:/bad",
            "https://interkh.com.example.net/bad",
            "https://127.0.0.1/x",
            "https://user:pw@interkh.com/test",
            "#EXT-X-KEY:METHOD=AES-128\n1.ts",
        ] {
            assert!(parse_playlist(&f, &f.url, &data.replace("1.ts", bad)).is_err());
        }
    }
    #[test]
    fn separate_languages_and_alternates_do_not_get_mixed() {
        let f = frame();
        let list = r#"#EXTM3U
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="first",NAME="ru",URI="ru.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="first",NAME="en",URI="en.m3u8"
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="second",NAME="fr",URI="fr.m3u8"
#EXT-X-STREAM-INF:BANDWIDTH=200,CODECS="avc1,mp4a",RESOLUTION=1280x720,AUDIO="second"
720.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=75,RESOLUTION=640x360,AUDIO="first"
360.m3u8"#;
        let v = variants(&f, &f.url, list, 480).unwrap();
        assert_eq!(v[0].height, 360);
        assert_eq!(v[0].names, ["ru", "en"]);
        assert_eq!(v[1].names, ["fr"]);
    }
}
