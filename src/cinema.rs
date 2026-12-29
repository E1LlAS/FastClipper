//! Каталог описывает произведение. Источник монтажа присоединяется отдельно
//! для каждой серии. Перемещение по каталогу никогда не открывает видео само.
pub(crate) mod catalog;
pub(crate) mod import;
pub(crate) mod players;

use crate::store::{self, Clip};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Voice {
    pub language: String,
    pub title: String,
    pub default: bool,
}

impl Voice {
    pub fn label(&self, index: usize) -> String {
        let lang = match self.language.as_str() {
            "ru" | "rus" => "Русский",
            "en" | "eng" => crate::t("Английский"),
            "ja" | "jpn" => crate::t("Японский"),
            "es" | "spa" => crate::t("Испанский"),
            "fr" | "fra" | "fre" => crate::t("Французский"),
            "uk" | "ukr" => crate::t("Украинский"),
            "de" | "ger" | "deu" => crate::t("Немецкий"),
            "it" | "ita" => crate::t("Итальянский"),
            "zh" | "chi" | "zho" => crate::t("Китайский"),
            "ko" | "kor" => crate::t("Корейский"),
            "tr" | "tur" => crate::t("Турецкий"),
            "pt" | "por" => crate::t("Португальский"),
            "und" => "",
            other => other,
        };
        match (lang, self.title.trim()) {
            ("", "") => crate::tf!("Дорожка {}", index + 1),
            ("", t) => t.into(),
            (l, t) if t.is_empty() || l.to_lowercase() == t.to_lowercase() => l.into(),
            (l, t) => format!("{l} · {t}"),
        }
    }
}

/// Используем тот же вывод, которым редактор уже проверяет размер и длительность.
/// Не считаем встроенные субтитры и вложения звуковыми дорожками.
pub fn voices(log: &str) -> Vec<Voice> {
    let mut tracks = Vec::new();
    let mut current: Option<usize> = None;
    for line in log.lines() {
        let s = line.trim();
        if s.starts_with("Stream #") {
            current = None;
            let Some((head, format)) = s.split_once(": Audio:") else {
                continue;
            };
            let language = head
                .rsplit_once('(')
                .and_then(|(_, part)| part.strip_suffix(')'))
                .unwrap_or("")
                .to_ascii_lowercase();
            current = Some(tracks.len());
            tracks.push(Voice {
                language,
                default: format.contains("(default)"),
                title: String::new(),
            });
        } else if let Some(i) = current
            && let Some((k, v)) = s.split_once(':')
            && k.trim().eq_ignore_ascii_case("title")
        {
            tracks[i].title = v
                .trim()
                .chars()
                .filter(|ch| !ch.is_control())
                .take(100)
                .collect();
        }
    }
    tracks
}

#[derive(
    Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Copy, Hash,
)]
pub struct Number {
    pub season: u16,
    pub episode: u16,
}

impl Number {
    pub const FILM: Self = Self {
        season: 0,
        episode: 0,
    };
    pub const FIRST: Self = Self {
        season: 1,
        episode: 1,
    };
    pub fn stamp(self) -> String {
        match (self.season, self.episode) {
            (0, 0) => crate::t("Фильм").into(),
            (0, e) => crate::tf!("Спецвыпуск {e}"),
            (s, e) => crate::tf!("С{s} · Э{e}"),
        }
    }
}

#[derive(Default, Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Online {
    pub provider: String,
    pub voice: String,
    pub range: Option<(f64, f64)>,
}
impl Online {
    pub fn from_clip(c: &Clip) -> Option<Self> {
        Some(Self {
            provider: c.rest.get("cinema_provider")?.as_str()?.to_owned(),
            voice: c
                .rest
                .get("cinema_voice")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .into(),
            range: c
                .rest
                .get("cinema_range")
                .and_then(|v| serde_json::from_value(v.clone()).ok()),
        })
    }
    pub fn label(&self) -> String {
        let mut result = self.provider.clone();
        if !self.voice.is_empty() {
            result.push_str(" · ");
            result.push_str(&self.voice);
        }
        if let Some((a, b)) = self.range {
            result.push_str(&format!(
                " · {} – {}",
                crate::app::fmt_offset(a),
                crate::app::fmt_offset(b)
            ));
        }
        result
    }
}
#[derive(Default, Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Episode {
    pub number: Number,
    pub name: String,
    pub source: String,
    pub position: f64,
    pub duration: f64,
    pub clip_id: String,
    pub voice: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub online: Option<Online>,
}
impl Episode {
    pub fn new(number: Number) -> Self {
        Self {
            number,
            ..Default::default()
        }
    }
    pub fn connected(&self) -> bool {
        !self.source.is_empty()
    }
    pub fn connect(&mut self, source: String) {
        if self.source != source {
            self.source = source;
            self.clip_id.clear();
            self.position = 0.;
            self.duration = 0.;
            self.voice = None;
            self.online = None;
        }
    }
}

#[derive(Default, Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Title {
    pub id: String,
    pub name: String,
    pub original: String,
    pub year: String,
    pub series: bool,
    pub anime: bool,
    pub about: String,
    pub poster: String,
    pub kp: String,
    pub wiki: String,
    pub detail: String,
    pub minutes: u32,
    pub episodes: Vec<Episode>,
    pub last: Option<Number>,
    pub voice: String,
}
impl Title {
    pub fn kind(&self) -> &'static str {
        match (self.anime, self.series) {
            (true, true) => crate::t("Аниме"),
            (true, false) => crate::t("Аниме-фильм"),
            (false, true) => crate::t("Сериал"),
            _ => crate::t("Фильм"),
        }
    }
    pub fn first(&self) -> Number {
        if !self.series {
            return Number::FILM;
        }
        self.episodes
            .iter()
            .map(|ep| ep.number)
            .min_by_key(|n| (n.season == 0, *n))
            .unwrap_or(Number::FIRST)
    }
    pub fn current(&self) -> Number {
        self.last
            .filter(|n| self.get(*n).is_some())
            .unwrap_or_else(|| self.first())
    }
    pub fn get(&self, number: Number) -> Option<&Episode> {
        self.episodes.iter().find(|e| e.number == number)
    }
    pub fn ensure(&mut self, number: Number) -> &mut Episode {
        let i = match self.episodes.binary_search_by_key(&number, |e| e.number) {
            Ok(i) => i,
            Err(i) => {
                self.episodes.insert(i, Episode::new(number));
                i
            }
        };
        &mut self.episodes[i]
    }
    pub fn seasons(&self) -> Vec<u16> {
        let mut seasons: Vec<_> = self.episodes.iter().map(|e| e.number.season).collect();
        seasons.sort_unstable_by_key(|n| (*n == 0, *n));
        seasons.dedup();
        seasons
    }
    pub fn next(&self, n: Number, forward: bool) -> Option<Number> {
        let i = self.episodes.iter().position(|e| e.number == n)?;
        let item = self
            .episodes
            .get(if forward { i + 1 } else { i.checked_sub(1)? })?;
        ((item.number.season == 0) == (n.season == 0)).then_some(item.number)
    }
    pub fn label(&self, n: Number) -> String {
        if self.series {
            format!("{} · {}", self.name, n.stamp())
        } else {
            self.name.clone()
        }
    }
    pub fn merge_details(&mut self, mut fresh: Title) {
        // Обновление каталога дополняет список серий. Подключённые вручную
        // выпуски и их позиции сохраняются даже при изменении нумерации у сервиса.
        if self.id != fresh.id {
            return;
        }
        for old in self.episodes.drain(..).filter(|e| e.connected()) {
            let item = fresh.ensure(old.number);
            let name = std::mem::take(&mut item.name);
            *item = old;
            if !name.is_empty() {
                item.name = name;
            }
        }
        fresh.last = self.last;
        fresh.voice = std::mem::take(&mut self.voice);
        *self = fresh;
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Binding {
    pub id: String,
    pub number: Number,
}
impl Binding {
    pub fn from_clip(c: &Clip) -> Option<Self> {
        serde_json::from_value(c.rest.get("cinema")?.clone()).ok()
    }
    pub fn bind(&self, c: &mut Clip, title: String) {
        c.title = title;
        c.login.clear();
        c.rest.insert("cinema".into(), serde_json::json!(self));
        c.rest.insert("movie".into(), true.into());
        c.rest.insert("home".into(), "Фильмы".into());
    }
}

#[derive(Default)]
pub struct Shelf {
    pub titles: Vec<Title>,
    dirty: bool,
    last_write: Option<Instant>,
    pub error: Option<String>,
}

impl Shelf {
    fn path() -> std::path::PathBuf {
        store::app_dir().join("cinema.json")
    }
    pub fn load() -> Self {
        let path = Self::path();
        let data = store::read_user_json::<Vec<Title>>(&path);
        let error = (path.exists() && data.is_none())
            .then(|| crate::t("Не удалось прочитать кинотеку. Исходный файл сохранён.").into());
        Self {
            titles: data.unwrap_or_default(),
            error,
            ..Default::default()
        }
    }
    pub fn get(&self, id: &str) -> Option<&Title> {
        self.titles.iter().find(|t| t.id == id)
    }
    pub fn update(&mut self, title: Title) {
        self.titles.retain(|t| t.id != title.id);
        self.titles.insert(0, title);
        self.save();
    }
    pub fn forget(&mut self, id: &str) {
        self.titles.retain(|t| t.id != id);
        self.save();
    }
    pub fn save(&mut self) {
        self.dirty = true;
        self.flush();
    }
    pub(crate) fn pending_save(&self) -> bool {
        self.dirty && !store::NO_SAVE.load(Ordering::Relaxed)
    }

    pub fn flush(&mut self) {
        if !self.pending_save() {
            return;
        }
        self.last_write = Some(Instant::now());
        match std::fs::create_dir_all(store::app_dir())
            .and_then(|_| store::write_json(&Self::path(), &self.titles))
        {
            Ok(()) => {
                self.dirty = false;
                self.error = None;
            }
            Err(e) => {
                self.error = Some(crate::tf!(
                    "Не удалось сохранить кинотеку. {}",
                    store::disk_hint(&e)
                ))
            }
        }
    }
    pub fn resume(&self, key: &Binding, clip: &Clip, tracks: &[Voice]) -> (f64, Option<usize>) {
        let Some(t) = self.get(&key.id) else {
            return (0., None);
        };
        let current = t.get(key.number).filter(|e| e.clip_id == clip.id);
        let voice = current
            .and_then(|e| e.voice)
            .filter(|i| *i < tracks.len())
            .or_else(|| {
                tracks
                    .iter()
                    .enumerate()
                    .find(|(i, v)| v.label(*i) == t.voice)
                    .map(|(i, _)| i)
            });
        (current.map_or(0., |e| e.position), voice)
    }
    pub fn mark_open(&mut self, key: &Binding, clip: &Clip) {
        let Some(i) = self.titles.iter().position(|t| t.id == key.id) else {
            return;
        };
        let t = &mut self.titles[i];
        let Some(ep) = t.episodes.iter_mut().find(|e| e.number == key.number) else {
            return;
        };
        if !matches_source(ep, clip) {
            return;
        }
        ep.clip_id.clone_from(&clip.id);
        t.last = Some(key.number);
        if i != 0 {
            let t = self.titles.remove(i);
            self.titles.insert(0, t);
        }
        self.dirty = true;
    }
    pub fn watch(
        &mut self,
        key: &Binding,
        clip_id: &str,
        position: f64,
        duration: f64,
        voice: Option<usize>,
        label: String,
    ) {
        let Some(t) = self.titles.iter_mut().find(|t| t.id == key.id) else {
            return;
        };
        let Some(e) = t
            .episodes
            .iter_mut()
            .find(|e| e.number == key.number && e.clip_id == clip_id)
        else {
            return;
        };
        if !position.is_finite() || !duration.is_finite() || duration <= 0. {
            return;
        }
        let position = position.clamp(0., (duration - 0.04).max(0.));
        if (e.position - position).abs() >= 0.02 || e.voice != voice || e.duration != duration {
            e.position = position;
            e.duration = duration;
            e.voice = voice;
            if !label.is_empty() {
                t.voice = label;
            }
            self.dirty = true;
        }
    }
    pub fn checkpoint(&mut self, force: bool) {
        if force
            || self
                .last_write
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(5))
        {
            self.flush();
        }
    }
}

fn matches_source(ep: &Episode, c: &Clip) -> bool {
    ep.connected()
        && (ep.source == c.src
            || ep.source == c.url
            || crate::yt_preview::video_id(&ep.source)
                .is_some_and(|id| crate::yt_preview::video_id(&c.url) == Some(id)))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn audio_order_ignores_subtitles_and_attachments() {
        let log = "  Stream #0:0: Video: h264\n Stream #0:1[0x1](jpn): Audio: aac, stereo\n   Metadata:\n     title : Original\n Stream #0:2: Subtitle: ass\n   title : Не озвучка\n Stream #0:3(rus): Audio: ac3 (default)\n   TITLE : Дубляж\n Stream #0:4: Attachment: ttf";
        let t = voices(log);
        assert_eq!(t.len(), 2);
        assert_eq!(t[0].label(0), "Японский · Original");
        assert!(t[1].default);
        assert_eq!(t[1].label(1), "Русский · Дубляж");
    }
    #[test]
    fn changing_episodes_does_not_change_previous_bookmarks() {
        let mut t = Title {
            id: "title".into(),
            series: true,
            ..Default::default()
        };
        let mut s = Shelf::default();
        let mut c = Clip {
            src: "1.mp4".into(),
            id: "first".into(),
            ..Default::default()
        };
        let n = Number::FIRST;
        let next = Number {
            season: 2,
            episode: 1,
        };
        t.ensure(n).connect(c.src.clone());
        t.ensure(next).connect("2.mp4".into());
        t.ensure(Number {
            season: 0,
            episode: 1,
        });
        assert_eq!(t.first(), n);
        assert_eq!(t.next(n, true), Some(next));
        assert_eq!(t.next(n, false), None);
        s.titles.push(t);
        let mut k = Binding {
            id: "title".into(),
            number: n,
        };
        s.mark_open(&k, &c);
        s.watch(&k, &c.id, 7.25, 44., Some(1), "Русский".into());
        k.number = next;
        c.id = "second".into();
        c.src = "2.mp4".into();
        s.mark_open(&k, &c);
        assert_eq!(
            s.resume(
                &k,
                &c,
                &[Voice {
                    language: "rus".into(),
                    ..Default::default()
                }]
            ),
            (0., Some(0))
        );
        s.watch(&k, &c.id, 3., 50., None, String::new());
        let serialized = serde_json::to_string(&s.titles).unwrap();
        s.titles = serde_json::from_str(&serialized).unwrap();
        assert_eq!(s.titles[0].get(n).unwrap().position, 7.25);
        assert_eq!(s.titles[0].current(), next);
        assert_eq!(s.resume(&k, &c, &[]).0, 3.);
        s.titles[0].ensure(next).connect("replacement.mkv".into());
        s.watch(&k, &c.id, 9., 50., None, String::new());
        assert_eq!(s.resume(&k, &c, &[]).0, 0.);
    }
}
