//! Поисковая выдача и постеры Cinemeta. Названия по-русски и связь ID —
//! Викиданные. Совпадения объединяются по IMDb, никогда только по названию.
use super::{Episode, Number, Title};
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use url::Url;

mod lookup;

const CINE: &str = "https://v3-cinemeta.strem.io";
const WD: &str = "https://www.wikidata.org/w/api.php";
const RU: &str = "https://ru.wikipedia.org/w/api.php";
const UA: &str = "FastClipper/0.9 (https://github.com/E1LlAS/FastClipper)";

fn bytes(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut res = crate::twitch::agent()
        .get(url)
        .header("User-Agent", UA)
        .config()
        .timeout_global(Some(Duration::from_secs(12)))
        .build()
        .call()
        .map_err(|_| {
            crate::t("Нет ответа от каталога. Проверь подключение или открой файл.").to_owned()
        })?;
    if !res.status().is_success() {
        return Err(crate::tf!(
            "Каталог недоступен ({}). Попробуй позже.",
            res.status().as_u16()
        ));
    }
    res.body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|_| crate::t("Не удалось загрузить данные каталога.").into())
}
pub(super) fn json(url: &str) -> Result<Value, String> {
    serde_json::from_slice(&bytes(url, 10 * 1024 * 1024)?)
        .map_err(|_| crate::t("Каталог прислал неполные данные. Повтори поиск.").into())
}
fn encoded(v: &str) -> String {
    url::form_urlencoded::byte_serialize(v.as_bytes())
        .collect::<String>()
        .replace('+', "%20")
}
fn text(v: &Value) -> String {
    v.as_str()
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn wiki(host: &str, params: &[(&str, &str)], stop: Option<&AtomicBool>) -> Result<Value, String> {
    let mut url = Url::parse(host)
        .map_err(|_| crate::t("Нет ответа от каталога. Проверь подключение или открой файл."))?;
    url.query_pairs_mut()
        .append_pair("format", "json")
        .extend_pairs(params);
    lookup::response(stop, || json(url.as_str()), std::thread::sleep)
}
fn imdb(id: &str) -> bool {
    id.strip_prefix("tt")
        .is_some_and(|s| (5..=12).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_digit()))
}
fn kp(id: &str) -> bool {
    (1..=12).contains(&id.len()) && id.bytes().all(|c| c.is_ascii_digit())
}
pub fn title_link(s: &str) -> Option<(bool, String)> {
    let s = s.trim();
    if imdb(s) {
        return Some((false, s.into()));
    }
    let url = if s.contains("://") {
        Url::parse(s)
    } else {
        Url::parse(&format!("https://{s}"))
    }
    .ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let mut parts = url.path_segments()?;
    let (kind, id) = (parts.next()?, parts.next()?);
    match (url.host_str()?.trim_start_matches("www."), kind) {
        (
            "kinopoisk.ru" | "m.kinopoisk.ru" | "kinokino.win" | "gimobrimo.lol",
            "film" | "series",
        ) if kp(id) => Some((kind == "series", id.into())),
        ("imdb.com" | "m.imdb.com", "title") if imdb(id) => Some((false, id.into())),
        _ => None,
    }
}
pub fn poster_url(id: &str) -> String {
    if imdb(id) {
        format!("https://images.metahub.space/poster/small/{id}/img")
    } else {
        String::new()
    }
}
pub fn wikipedia(title: &str) -> String {
    format!(
        "https://ru.wikipedia.org/wiki/{}",
        encoded(&title.replace(' ', "_"))
    )
}
pub fn kinopoisk(t: &Title) -> Option<String> {
    kp(&t.kp).then(|| {
        format!(
            "https://www.kinopoisk.ru/{}/{}/",
            if t.series { "series" } else { "film" },
            t.kp
        )
    })
}
fn parse_card(v: &Value, series: bool) -> Option<Title> {
    let id = text(&v["id"]);
    let name = text(&v["name"]);
    if !imdb(&id) || name.is_empty() {
        return None;
    }
    let year = text(&v["releaseInfo"]).chars().take(4).collect();
    Some(Title {
        poster: poster_url(&id),
        id,
        name: name.clone(),
        original: name,
        year,
        series,
        ..Default::default()
    })
}
fn results(q: &str, series: bool) -> Result<Vec<Title>, String> {
    let ty = if series { "series" } else { "movie" };
    let data = json(&format!(
        "{CINE}/catalog/{ty}/top/search={}.json",
        encoded(q)
    ))?;
    let rows = data["metas"]
        .as_array()
        .ok_or(crate::t("Не удалось прочитать список фильмов."))?;
    Ok(rows
        .iter()
        .filter_map(|m| parse_card(m, series))
        .take(10)
        .collect())
}
#[derive(Default)]
struct Localized {
    id: String,
    name: String,
    description: String,
    wiki: String,
    kp: String,
}
impl Localized {
    fn apply(&self, t: &mut Title) {
        if self.id != t.id {
            return;
        }
        if !self.name.is_empty() {
            t.name.clone_from(&self.name);
        }
        if !self.description.is_empty() {
            t.about.clone_from(&self.description);
        }
        if !self.kp.is_empty() {
            t.kp.clone_from(&self.kp);
        }
        if !self.wiki.is_empty() {
            t.wiki.clone_from(&self.wiki);
        }
        t.anime |= self.description.to_lowercase().contains("аниме");
    }
}
fn entities(ids: &[String], stop: Option<&AtomicBool>) -> Result<Vec<Localized>, String> {
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let data = wiki(
        WD,
        &[
            ("action", "wbgetentities"),
            ("ids", &ids.join("|")),
            ("props", "claims|labels|descriptions|sitelinks"),
            ("languages", "ru"),
            ("sitefilter", "ruwiki"),
        ],
        stop,
    )?;
    Ok(ids
        .iter()
        .filter_map(|key| {
            let v = &data["entities"][key];
            let value = |prop: &str| text(&v["claims"][prop][0]["mainsnak"]["datavalue"]["value"]);
            let id = value("P345");
            if !imdb(&id) {
                return None;
            }
            Some(Localized {
                id,
                name: text(&v["labels"]["ru"]["value"]),
                description: text(&v["descriptions"]["ru"]["value"]),
                kp: value("P2603"),
                wiki: text(&v["sitelinks"]["ruwiki"]["title"]),
            })
        })
        .collect())
}
fn resolve(id: &str, stop: Option<&AtomicBool>) -> Result<Option<Localized>, String> {
    let prop = if imdb(id) {
        "P345"
    } else if kp(id) {
        "P2603"
    } else {
        return Ok(None);
    };
    let data = wiki(
        WD,
        &[
            ("action", "query"),
            ("list", "search"),
            ("srsearch", &format!("haswbstatement:{prop}={id}")),
            ("srlimit", "2"),
            ("srprop", ""),
        ],
        stop,
    )?;
    let keys = data["query"]["search"]
        .as_array()
        .ok_or(crate::t("Каталог прислал неполные данные. Повтори поиск."))?
        .iter()
        .map(|i| text(&i["title"]))
        .collect::<Vec<_>>();
    Ok(entities(&keys, stop)?.into_iter().find(|m| {
        if prop == "P345" {
            m.id == id
        } else {
            m.kp == id
        }
    }))
}
fn localize(q: &str, stop: &AtomicBool) -> Vec<Localized> {
    let lang = if q.chars().any(|c| matches!(c,'а'..='я'|'А'..='Я'|'ё'|'Ё')) {
        "ru"
    } else {
        "en"
    };
    let Ok(res) = wiki(
        WD,
        &[
            ("action", "wbsearchentities"),
            ("search", q),
            ("language", lang),
            ("uselang", "ru"),
            ("limit", "6"),
        ],
        Some(stop),
    ) else {
        return vec![];
    };
    if stop.load(Ordering::Relaxed) {
        return vec![];
    }
    let ids = res["search"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|item| text(&item["id"]))
        .collect::<Vec<_>>();
    entities(&ids, Some(stop)).unwrap_or_default()
}

fn details_for(id: &str, series: bool) -> Result<Title, String> {
    if !imdb(id) {
        return Err(crate::t("Проверь ссылку на произведение.").into());
    }
    let ty = if series { "series" } else { "movie" };
    let meta = json(&format!("{CINE}/meta/{ty}/{id}.json"))?;
    let m = &meta["meta"];
    if m["type"].as_str().is_some_and(|kind| kind != ty)
        || series
            && m["tvdb_id"].is_null()
            && !m["videos"].as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|ep| ep["episode"].is_number() || ep["number"].is_number())
            })
    {
        return Err(crate::t("Карточка не соответствует типу видео.").into());
    }
    let mut t = parse_card(m, series)
        .filter(|m| m.id == id)
        .ok_or(crate::t("Нет данных по этому названию."))?;
    enrich(&mut t, &meta["meta"]);
    Ok(t)
}
fn enrich(t: &mut Title, m: &Value) {
    let genre = m["genre"]
        .as_array()
        .into_iter()
        .flatten()
        .map(text)
        .collect::<Vec<_>>();
    let nation = text(&m["country"]);
    t.anime |= genre
        .iter()
        .any(|g| g == "Anime" || g == "Animation" && nation.split(", ").any(|s| s == "Japan"));
    let mut facts = Vec::new();
    if let Some(minutes) = text(&m["runtime"])
        .split_whitespace()
        .next()
        .and_then(|v| v.parse::<u16>().ok())
    {
        t.minutes = minutes.into();
        facts.push(crate::tf!("{minutes} мин"));
    }
    if let Some(s) = m["imdbRating"]
        .as_str()
        .filter(|s| s.parse::<f32>().is_ok_and(|v| v > 0. && v <= 10.))
    {
        facts.push(format!("IMDb {}", s.replace('.', ",")));
    }
    t.detail = facts.join("   ·   ");
    if t.about.is_empty() {
        t.about = text(&m["description"]);
    }
    if !t.series {
        t.ensure(Number::FILM);
        return;
    }
    let mut episodes = BTreeMap::new();
    let num = |n: &Value| n.as_u64().and_then(|n| u16::try_from(n).ok());
    for ep in m["videos"].as_array().into_iter().flatten() {
        let (Some(season), Some(episode)) = (
            num(&ep["season"]),
            num(&ep["episode"]).or_else(|| num(&ep["number"])),
        ) else {
            continue;
        };
        if episode == 0 {
            continue;
        }
        let number = Number { season, episode };
        episodes.entry(number).or_insert_with(|| Episode {
            number,
            name: text(&ep["name"]),
            ..Default::default()
        });
    }
    t.episodes = episodes.into_values().collect();
    if !t.episodes.iter().any(|e| e.number.season > 0) {
        t.ensure(Number::FIRST);
    }
}
fn synopsis(t: &mut Title) {
    if t.wiki.is_empty() {
        return;
    }
    let Ok(data) = wiki(
        RU,
        &[
            ("action", "query"),
            ("prop", "extracts"),
            ("exintro", "1"),
            ("explaintext", "1"),
            ("exchars", "420"),
            ("formatversion", "2"),
            ("titles", &t.wiki),
        ],
        None,
    ) else {
        return;
    };
    let intro = text(&data["query"]["pages"][0]["extract"]);
    if !intro.is_empty() {
        t.about = compact_intro(&intro);
    }
}

// Вводные названия в скобках нередко содержат иероглифы, которых нет
// в шрифте приложения. Оригинальное название уже есть в шапке.
fn compact_intro(text: &str) -> String {
    let Some((head, rest)) = text.split_once(" (") else {
        return text.into();
    };
    if !["яп.", "англ.", "кор.", "кит.", "фр.", "исп.", "нем."]
        .iter()
        .any(|p| rest.starts_with(p))
    {
        return text.into();
    }
    let Some((_, tail)) = rest.split_once(')') else {
        return text.into();
    };
    format!("{head}{tail}")
}

fn by_link(series: bool, id: &str, stop: &AtomicBool) -> Result<Title, String> {
    // У IMDb в адресе нет типа. Запрос сериала через /movie/ иногда
    // возвращает фильм с тем же числовым TMDB ID и чужими годом и названием.
    let (mut title, loc) = if imdb(id) {
        std::thread::scope(|s| {
            let loc = s.spawn(|| resolve(id, Some(stop)).unwrap_or_default());
            let film = s.spawn(|| details_for(id, false));
            let show = details_for(id, true);
            let movie = film
                .join()
                .unwrap_or_else(|_| Err(crate::t("Запрос фильма прервался.").into()));
            let title = show.or(movie);
            title.map(|t| (t, loc.join().unwrap_or_default()))
        })?
    } else {
        let loc = resolve(id, Some(stop))?.ok_or(crate::t(
            "Не удалось сопоставить ссылку. Попробуй поиск по названию.",
        ))?;
        (
            details_for(&loc.id, series).or_else(|_| details_for(&loc.id, !series))?,
            Some(loc),
        )
    };
    if let Some(local) = loc {
        local.apply(&mut title);
    }
    synopsis(&mut title);
    Ok(title)
}

pub fn search(q: &str, stop: &AtomicBool) -> Result<Vec<Title>, String> {
    let q = q.trim();
    if let Some((series, id)) = title_link(q) {
        return by_link(series, &id, stop).map(|t| vec![t]);
    }
    if q.is_empty() || q.chars().count() > 180 || q.contains("://") || q.contains('\\') {
        return Err(crate::t("Напиши название или вставь ссылку на Кинопоиск или IMDb.").into());
    }
    let (a, b, local) = std::thread::scope(|s| {
        let a = s.spawn(|| results(q, false));
        let b = s.spawn(|| results(q, true));
        let local = localize(q, stop);
        (
            a.join()
                .unwrap_or_else(|_| Err(crate::t("Поиск фильмов прервался.").into())),
            b.join()
                .unwrap_or_else(|_| Err(crate::t("Поиск сериалов прервался.").into())),
            local,
        )
    });
    if a.is_err() && b.is_err() {
        return a;
    }
    Ok(rank_titles(
        q,
        [a.unwrap_or_default(), b.unwrap_or_default()],
        &local,
    ))
}

fn rank_titles(q: &str, lists: [Vec<Title>; 2], local: &[Localized]) -> Vec<Title> {
    const NO_LABEL: usize = usize::MAX;
    let mut ranked = Vec::new();
    let q = q.to_lowercase();
    for list in lists {
        for (i, mut t) in list.into_iter().enumerate() {
            let localized = local.iter().position(|v| v.id == t.id);
            if let Some(idx) = localized {
                local[idx].apply(&mut t);
            }
            let matched = t.name.to_lowercase() == q || t.original.to_lowercase() == q;
            ranked.push(((!matched, localized.unwrap_or(NO_LABEL), i), t));
        }
    }
    ranked.sort_by_key(|(score, _)| *score);
    // Each list contributes at most one result per position. Without translated
    // names a tie used to favour the movie list, even for "Title: Subtitle" vs
    // "Title". Keep provider order for unrelated names and explicit subtitles.
    let separators = [":", " — ", " – ", " - "];
    if !separators.iter().any(|sep| q.contains(*sep)) {
        for tied in ranked.chunk_by_mut(|a, b| a.0 == b.0) {
            let [((true, NO_LABEL, _), first), (_, second)] = tied else {
                continue;
            };
            let full = first.original.to_lowercase();
            let base = second.original.to_lowercase();
            if !full.contains(&q)
                && let Some(suffix) = full.strip_prefix(base.as_str())
                && separators.iter().any(|sep| suffix.starts_with(*sep))
            {
                std::mem::swap(first, second);
            }
        }
    }
    let mut ids = std::collections::HashSet::new();
    ranked
        .into_iter()
        .map(|(_, t)| t)
        .filter(|t| ids.insert(t.id.clone()))
        .collect()
}

pub fn details(mut item: Title) -> Result<Title, String> {
    if !item.episodes.is_empty() {
        return Ok(item);
    }
    let mut t = details_for(&item.id, item.series)?;
    if item.wiki.is_empty()
        && let Ok(Some(l)) = resolve(&item.id, None)
    {
        l.apply(&mut item);
    }
    t.anime |= item.anime;
    t.name = item.name;
    t.wiki = item.wiki;
    t.kp = item.kp;
    if !item.about.is_empty() {
        t.about = item.about;
    }
    synopsis(&mut t);
    Ok(t)
}

pub fn poster(id: &str) -> Option<egui::ColorImage> {
    let url = poster_url(id);
    if url.is_empty() {
        return None;
    }
    let bytes = bytes(&url, 3 * 1024 * 1024).ok()?;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(2400);
    limits.max_image_height = Some(3200);
    limits.max_alloc = Some(48 * 1024 * 1024);
    reader.limits(limits);
    let img = reader.decode().ok()?.thumbnail(320, 480).to_rgb8();
    Some(egui::ColorImage::from_rgb(
        [img.width() as usize, img.height() as usize],
        img.as_raw(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn candidate(id: &str, original: &str, series: bool) -> Title {
        Title {
            id: id.into(),
            name: original.into(),
            original: original.into(),
            series,
            ..Default::default()
        }
    }

    #[test]
    fn gate31_missing_translation_does_not_promote_a_subtitled_spinoff() {
        let film = candidate("tt11111", "Orbit: The Return", false);
        let show = candidate("tt22222", "Orbit", true);
        let titles = rank_titles("Орбита", [vec![film], vec![show]], &[]);
        assert_eq!(titles.len(), 2);
        assert_eq!(titles[0].id, "tt22222");
        assert!(titles[0].series);
        assert_eq!(titles[1].id, "tt11111");
    }

    #[test]
    fn gate31_explicit_title_localized_identity_and_unrelated_ties_keep_priority() {
        let film = candidate("tt11111", "Orbit: The Return", false);
        let show = candidate("tt22222", "Orbit", true);
        let lists = || [vec![film.clone()], vec![show.clone()]];
        for q in ["Орбита: Возвращение", "Orbit: The Return", "The Return"] {
            assert_eq!(rank_titles(q, lists(), &[])[0].id, film.id);
        }
        let label = Localized {
            id: film.id.clone(),
            name: "Орбита".into(),
            ..Default::default()
        };
        assert_eq!(rank_titles("Орбита", lists(), &[label])[0].id, film.id);
        let unrelated = candidate("tt33333", "Orbiting", true);
        let results = rank_titles("Орбита", [vec![film.clone()], vec![unrelated]], &[]);
        assert_eq!(results[0].id, film.id);
        let results = rank_titles("Орбита", [vec![show.clone()], vec![show]], &[]);
        assert_eq!(results.len(), 1);
    }

    #[test]
    fn links_use_only_title_ids() {
        assert_eq!(
            title_link("https://www.kinopoisk.ru/series/5281617/?socialAlias=test"),
            Some((true, "5281617".into()))
        );
        assert_eq!(
            title_link("kinopoisk.ru/film/258687/"),
            Some((false, "258687".into()))
        );
        assert_eq!(
            title_link("https://www.imdb.com/title/tt0816692/?ref_=abc"),
            Some((false, "tt0816692".into()))
        );
        for q in [
            "https://kinopoisk.ru.example.org/film/123",
            "https://www.kinopoisk.ru/name/34/",
            "file:///film/456",
            "https://imdb.com/title/12",
            "ttabc",
        ] {
            assert!(title_link(q).is_none());
        }
    }
    #[test]
    fn short_russian_intro() {
        assert_eq!(
            compact_intro("«Атака титанов» (яп. 進撃の巨人) — сериал."),
            "«Атака титанов» — сериал."
        );
        assert_eq!(compact_intro("Название (2014)"), "Название (2014)");
    }
    #[test]
    #[ignore = "Проверка неоднозначных ответов каталога для ссылок IMDb"]
    fn imdb_links_select_the_right_media_type() {
        for (id, name, series) in [
            ("tt2560140", "Attack on Titan", true),
            ("tt0816692", "Interstellar", false),
            ("tt27497448", "A Knight of the Seven Kingdoms", true),
        ] {
            let t = by_link(false, id, &AtomicBool::new(false)).unwrap();
            assert_eq!(t.original, name);
            assert_eq!(t.series, series);
            assert_eq!(t.first() == Number::FILM, !series);
        }
    }
    #[test]
    fn catalog_numbers_distinguish_specials_and_ignore_duplicates() {
        let mut t = Title {
            series: true,
            ..Default::default()
        };
        enrich(
            &mut t,
            &serde_json::json!({"country":"Japan","genre":["Animation"],"videos":[{"season":0,"episode":1},{"season":2,"number":3},{"season":1,"episode":1},{"season":1,"episode":1},{"episode":3}]}),
        );
        assert!(t.anime);
        assert_eq!(t.episodes.len(), 3);
        assert_eq!(t.seasons(), [1, 2, 0]);
        assert_eq!(t.first(), Number::FIRST);
    }
    #[test]
    #[ignore = "Запросы к реальному каталогу"]
    fn public_catalog() {
        let stop = AtomicBool::new(false);
        for (q, id) in [
            ("Интерстеллар", "tt0816692"),
            ("Interstellar", "tt0816692"),
            ("Attack on Titan", "tt2560140"),
            ("Атака титанов", "tt2560140"),
            ("Рыцарь семи королевств", "tt27497448"),
        ] {
            let items = search(q, &stop).unwrap();
            let item = &items[0];
            println!(
                "{q} -> {} {} {} · {}",
                item.id, item.name, item.kp, item.about
            );
            assert_eq!(item.id, id);
            let detail = details(item.clone()).unwrap();
            assert!(!detail.about.is_empty());
            assert!(poster(&detail.id).is_some());
            if id == "tt2560140" {
                assert!(detail.anime);
                assert_eq!(
                    detail
                        .episodes
                        .iter()
                        .filter(|e| e.number.season == 2)
                        .count(),
                    12
                );
            }
        }
        let t = by_link(true, "5281617", &stop).unwrap();
        assert_eq!(t.id, "tt27497448");
        assert_eq!(
            t.episodes.iter().filter(|e| e.number.season == 1).count(),
            6
        );
    }
}
