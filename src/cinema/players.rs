//! По известному ID получаем варианты плеера у KinoBox. Ссылки на потоки
//! действуют ограниченное время и живут только в текущем сеансе открытия.
//! HTML не выполняем. Без подходящей видеодорожки в редактор ничего не уходит.
use super::{Number, Title};
use crate::{engine::Engine, ff, store, twitch};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use url::Url;

mod hls;
mod preview;
mod providers;
mod transfer;
pub use preview::Thumbnail;
pub use transfer::{retrieve,sample};

type R<T> = Result<T, String>;
const UA: &str = "FastClipper/0.9 (https://github.com/E1LlAS/FastClipper)";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Provider {
    Collaps,
    Turbo,
}
impl Provider {
    pub fn label(self) -> &'static str {
        match self {
            Self::Collaps => "Collaps",
            Self::Turbo => "Turbo",
        }
    }
    fn supports(self, host: &str) -> bool {
        let roots: &[&str] = match self {
            Self::Collaps => &["datavex.ws", "stiven-king.com"],
            Self::Turbo => &["obrut.show"],
        };
        roots.iter().any(|r| domain(host, r))
    }
}
fn domain(host: &str, root: &str) -> bool {
    host == root || host.strip_suffix(root).is_some_and(|s| s.ends_with('.'))
}
fn safe(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.domain().is_some()
        && url.fragment().is_none()
}
fn check(stop: &AtomicBool) -> R<()> {
    if stop.load(Ordering::Acquire) {
        Err(crate::t("Остановлено.").to_owned())
    } else {
        Ok(())
    }
}

#[derive(Clone)]
struct Embed {
    provider: Provider,
    url: Url,
}
impl Embed {
    fn origin(&self) -> String {
        self.url.origin().ascii_serialization()
    }
    fn media(&self, base: &Url, value: &str) -> R<Url> {
        let uri = base
            .join(value)
            .map_err(|_| crate::t("Адрес видеопотока неполный."))?;
        if !safe(&uri)
            || !uri
                .domain()
                .is_some_and(|host| self.provider.supports(host) || domain(host, "interkh.com"))
        {
            return Err(crate::t("Плеер вернул неизвестный адрес видео.").into());
        }
        Ok(uri)
    }
}

/// Сетевые ошибки не должны содержать временный адрес видео.
fn get(url: &str, parent: Option<&Embed>, timeout: u64, max: u64, stop: &AtomicBool) -> R<String> {
    check(stop)?;
    let mut req = twitch::agent().get(url).header("User-Agent", UA);
    if let Some(frame) = parent {
        let origin = frame.origin();
        req = req
            .header("Origin", &origin)
            .header("Referer", format!("{origin}/"));
    }
    let mut resp = req
        .config()
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(timeout)))
        .build()
        .call()
        .map_err(|_| crate::t("Нет ответа от сервера."))?;
    check(stop)?;
    if !resp.status().is_success() {
        return Err(crate::tf!("Сервер ответил HTTP {}.", resp.status().as_u16()));
    }
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(max)
        .read_to_vec()
        .map_err(|_| crate::t("Ответ плеера неполный."))?;
    check(stop)?;
    String::from_utf8(bytes).map_err(|_| crate::t("Не удалось прочитать ответ плеера.").to_owned())
}
fn candidates(data: &Value) -> Vec<Embed> {
    if data["success"] == false {
        return vec![];
    }
    let Some(rows) = data
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| data.as_array())
    else {
        return vec![];
    };
    let mut list = Vec::new();
    for provider in [Provider::Collaps, Provider::Turbo] {
        let item = rows
            .iter()
            .filter(|v| {
                v.get("type")
                    .and_then(Value::as_str)
                    .is_some_and(|s| s.eq_ignore_ascii_case(provider.label()))
            })
            .filter(|v| v["blocked"] != true && v["available"] != false)
            .filter_map(|v| Url::parse(v["iframeUrl"].as_str()?.trim()).ok())
            .find(|u| {
                safe(u)
                    && u.path().starts_with("/embed/")
                    && u.domain().is_some_and(|h| provider.supports(h))
            });
        if let Some(url) = item {
            list.push(Embed { provider, url });
        }
    }
    list
}

fn directory(id: &str, kp: &str, stop: &AtomicBool) -> R<Vec<Embed>> {
    if !id
        .strip_prefix("tt")
        .is_some_and(|s| (5..=12).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_digit()))
    {
        return Err(crate::t("У этого названия нет IMDb ID.").into());
    }
    providers::search(id, kp, stop)
}

fn lookup(
    queries: Vec<String>,
    stop: &AtomicBool,
    mut fetch: impl FnMut(&str) -> R<String>,
) -> R<Vec<Embed>> {
    let mut answered = false;
    let mut failure = None;
    for url in queries {
        check(stop)?;
        let result = fetch(&url);
        check(stop)?;
        let data = match result.and_then(|raw| {
            serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}'))
                .ok()
                .filter(|v| v.is_array() || v["data"].is_array())
                .filter(|v| v["success"] != false)
                .ok_or_else(|| crate::t("Сервис не вернул список плееров.").to_owned())
        }) {
            Ok(data) => data,
            Err(error) => {
                failure.get_or_insert(error);
                continue;
            }
        };
        answered = true;
        let found = candidates(&data);
        if !found.is_empty() {
            return Ok(found);
        }
    }
    if answered {
        Err(crate::t("Для этого названия нет записи в Collaps или Turbo.").into())
    } else {
        let reason = failure.unwrap_or_default();
        Err(crate::tf!(
            "Не удалось получить плееры KinoBox. {reason} Повтори поиск или выбери файл."
        ))
    }
}

fn number(v: &Value) -> Option<u16> {
    v.as_u64()
        .and_then(|i| u16::try_from(i).ok())
        .or_else(|| v.as_str()?.parse().ok())
}
fn field<'a>(page: &'a str, key: &str) -> Option<&'a str> {
    for (offset, _) in page.match_indices(key) {
        if !page[..offset]
            .rsplit_once('\n')
            .map_or(&page[..offset], |(_, s)| s)
            .trim()
            .is_empty()
        {
            continue;
        }
        if let Some(value) = page[offset + key.len()..].trim_start().strip_prefix(':') {
            return Some(value.trim_start());
        }
    }
    None
}
fn json_value(input: &str) -> Option<Value> {
    serde_json::Deserializer::from_str(input)
        .into_iter::<Value>()
        .next()?
        .ok()
}
fn prop(page: &str, key: &str) -> Option<Value> {
    json_value(field(page, key)?)
}
struct Entry {
    hls: String,
    voices: Vec<String>,
    order: Vec<u16>,
    episodes: Vec<Number>,
}
fn parse_entry(page: &str, wanted: Number) -> R<Entry> {
    let obj = serde_json::from_str::<Value>(page).ok();
    let data = obj.as_ref().and_then(|o| o.get("data").or(Some(o)));
    let missing = crate::t("Для этой серии нет видео.");
    let mut numbers = Vec::new();
    if data.is_some_and(|d| d["blocked"] == true)
        || page.lines().any(|line| {
            line.trim_start()
                .strip_prefix("blocked:")
                .is_some_and(|rest| rest.trim_start().starts_with("true"))
        })
    {
        return Err(crate::t("Видео недоступно у плеера.").into());
    }
    let media = if wanted != Number::FILM {
        let seasons = data
            .and_then(|d| d.get("seasons").or_else(|| d["playlist"].get("seasons")))
            .cloned()
            .or_else(|| prop(page, "seasons"))
            .ok_or(missing)?;
        let mut selected = None;
        for s in seasons.as_array().ok_or(missing)? {
            if s["blocked"] == true {
                continue;
            }
            let Some(season) = number(&s["season"]) else {
                continue;
            };
            for ep in s["episodes"].as_array().into_iter().flatten() {
                let Some(episode) = number(&ep["episode"]).filter(|n| *n > 0) else {
                    continue;
                };
                if ep["blocked"] == true || ep["hls"].as_str().is_none_or(|v| v.trim().is_empty()) {
                    continue;
                }
                let n = Number { season, episode };
                numbers.push(n);
                if n == wanted {
                    selected = Some(ep);
                }
            }
        }
        numbers.sort_unstable();
        numbers.dedup();
        selected.ok_or(missing)?.clone()
    } else {
        if field(page, "seasons").is_some() || data.is_some_and(|d| d.get("seasons").is_some()) {
            return Err(crate::t("Плеер вернул сериал вместо фильма.").into());
        }
        if let Some(d) = data {
            d.get("source").unwrap_or(d).clone()
        } else {
            serde_json::json!({"hls":prop(page,"hls"),"audio":prop(page,"audio")})
        }
    };
    if media["blocked"] == true {
        return Err(crate::t("Видео недоступно у плеера.").into());
    }
    let hls = media["hls"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or(crate::t("Плеер не вернул видеопоток."))?
        .to_owned();
    let voices = media["audio"]["names"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|value| {
            value
                .as_str()
                .unwrap_or("")
                .trim()
                .chars()
                .filter(|c| !c.is_control())
                .take(72)
                .collect::<String>()
        })
        .collect();
    let order = media["audio"]["order"]
        .as_array()
        .and_then(|v| v.iter().map(number).collect::<Option<Vec<_>>>())
        .unwrap_or_default();
    Ok(Entry {
        hls,
        voices,
        order,
        episodes: numbers,
    })
}

#[derive(Clone)]
pub struct Offer {
    pub provider: Provider,
    pub voices: Vec<String>,
    pub episodes: Vec<Number>,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub bandwidth: u64,
    frame: Embed,
    video: hls::Media,
    audio: Vec<Option<Url>>,
    fetched: Instant,
    alternative: Option<Embed>,
    manual_provider: bool,
}
impl Offer {
    pub fn other_provider(&self) -> Option<Provider> {
        self.alternative.as_ref().map(|frame| frame.provider)
    }

    pub fn switch(&self, n: Number, quality: u32, stop: &AtomicBool) -> R<Self> {
        let next = self.alternative.as_ref().ok_or(crate::t("Другой источник недоступен."))?;
        let mut offer = resolve(next, n, quality, stop)
            .map_err(|error| format!("{} — {error}", next.provider.label()))?;
        offer.alternative = Some(self.frame.clone());
        offer.manual_provider = true;
        Ok(offer)
    }

    pub fn voice(&self, label: &str) -> usize {
        self.voices.iter().position(|v| v == label).unwrap_or(0)
    }
}

fn resolve(frame: &Embed, n: Number, quality: u32, stop: &AtomicBool) -> R<Offer> {
    let raw = get(frame.url.as_str(), None, 10, 8 * 1024 * 1024, stop)?;
    let entry = parse_entry(&raw, n)?;
    hls::resolve(frame, entry, quality, stop)
}
fn choose(
    mut frames: Vec<Embed>,
    mut resolver: impl FnMut(&Embed) -> R<Offer>,
    stop: &AtomicBool,
) -> R<Offer> {
    let mut errors = vec![];
    while !frames.is_empty() {
        check(stop)?;
        let frame = frames.remove(0);
        match resolver(&frame) {
            Ok(mut info) => {
                info.alternative = frames.into_iter().next();
                return Ok(info);
            }
            Err(msg) => errors.push(format!("{} — {}", frame.provider.label(), msg)),
        }
    }
    Err(errors.join(" "))
}
pub fn find(id: &str, kp: &str, n: Number, quality: u32, stop: &AtomicBool) -> R<Offer> {
    let players = directory(id, kp, stop)?;
    choose(players, |item| resolve(item, n, quality, stop), stop)
}

#[derive(Default, Clone, Copy)]
pub struct Selection {
    pub voice: usize,
    /// Границы считаются от начала исходного видео.
    pub range: Option<(f64, f64)>,
}

#[cfg(test)]
mod tests;
