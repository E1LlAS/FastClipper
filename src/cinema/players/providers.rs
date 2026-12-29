use super::*;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

const BUILTIN: &str = include_str!("../../../providers.json");
const LIMIT: u64 = 8192;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    version: u8,
    queries: Vec<String>,
}

fn parse(raw: &str) -> Option<Config> {
    let c: Config = serde_json::from_str(raw).ok()?;
    if c.version != 1 || !(1..=4).contains(&c.queries.len()) {
        return None;
    }
    for q in &c.queries {
        let template = q.replace("{imdb}", "tt0816692").replace("{kp}", "258687");
        let u = Url::parse(&template).ok()?;
        let host = u.domain()?;
        if template == *q
            || q.len() > 512
            || template.contains(['{', '}'])
            || !safe(&u)
            || !q.starts_with(&format!("https://{host}/"))
            || !host.contains('.')
            || host.ends_with('.')
            || host.ends_with(".local")
            || host.ends_with(".localhost")
            || host.ends_with(".internal")
            || q.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return None;
        }
    }
    Some(c)
}

// Only the fixed public config URL is sent to GitHub. No movie IDs or user settings.
fn refresh(stop: &AtomicBool) -> Option<Config> {
    static LAST: Mutex<Option<(Instant, Option<Config>)>> = Mutex::new(None);
    let mut last = LAST.lock().ok()?;
    if let Some((at, c)) = last.as_ref() {
        let ttl = if c.is_some() { 300 } else { 30 };
        if at.elapsed().as_secs() < ttl {
            return c.clone();
        }
    }
    let url = format!(
        "https://raw.githubusercontent.com/{}/main/providers.json",
        crate::update::REPO
    );
    let cfg = get(&url, None, 3, LIMIT, stop).ok().and_then(|s| parse(&s));
    if check(stop).is_ok() {
        *last = Some((Instant::now(), cfg.clone()));
    }
    cfg
}

fn attempt(
    configs: impl IntoIterator<Item = Config>,
    id: &str,
    kp: &str,
    stop: &AtomicBool,
    mut fetch: impl FnMut(&str) -> R<String>,
) -> R<(Vec<Embed>, Config)> {
    let mut seen = std::collections::HashSet::new();
    let valid_kp = (1..=12).contains(&kp.len()) && kp.bytes().all(|b| b.is_ascii_digit());
    let mut error = None;
    for config in configs {
        let queries: Vec<_> = config
            .queries
            .iter()
            .filter(|q| valid_kp || !q.contains("{kp}"))
            .map(|q| q.replace("{imdb}", id).replace("{kp}", kp))
            .filter(|url| seen.insert(url.clone()))
            .collect();
        if queries.is_empty() {
            continue;
        }
        match lookup(queries, stop, &mut fetch) {
            Ok(found) => return Ok((found, config)),
            Err(e) => {
                check(stop)?;
                error.get_or_insert(e);
            }
        }
    }
    Err(error.unwrap_or_else(|| crate::t("Нет подходящего запроса для этого фильма.").into()))
}

pub(super) fn search(id: &str, kp: &str, stop: &AtomicBool) -> R<Vec<Embed>> {
    check(stop)?;
    let path = store::app_dir().join("providers-v1.json");
    let cached = std::fs::read_to_string(&path).ok().and_then(|s| parse(&s));
    let remote = refresh(stop);
    let configs = remote
        .into_iter()
        .chain(cached.clone())
        .chain(parse(BUILTIN));
    let (found, working) = attempt(configs, id, kp, stop, |url| {
        get(url, None, 5, 1024 * 1024, stop)
    })?;
    check(stop)?;
    if cached.as_ref() != Some(&working) && !store::NO_SAVE.load(Ordering::Relaxed) {
        let _ = store::write_json(&path, &working);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_invalid_templates() {
        assert!(parse(BUILTIN).is_some());
        assert!(parse("<html>").is_none());
        for v in [
            "http://test.org/{kp}",
            "https://127.0.0.1/{kp}",
            "https://user@test.org/{kp}",
            "https://{kp}.test.org/a",
            "https://test.org/{token}",
            "https://test.org/{kp}#x",
        ] {
            assert!(parse(&serde_json::json!({"version":1,"queries":[v]}).to_string()).is_none());
        }
    }
    #[test]
    fn falls_back_to_working_copy_without_duplicate_requests() {
        let mut bad = parse(BUILTIN).unwrap();
        bad.queries = vec!["https://example.org/{imdb}".into()];
        let good = parse(BUILTIN).unwrap();
        let mut count = 0;
        let (_, working) = attempt(
            [bad.clone(), bad, good.clone()],
            "tt0816692",
            "invalid",
            &AtomicBool::new(false),
            |url| {
                count += 1;
                if url.starts_with("https://example.org/") {
                    return Err("offline".into());
                }
                Ok(
                    r#"[{"type":"COLLAPS","iframeUrl":"https://api.datavex.ws/embed/movie/180"}]"#
                        .into(),
                )
            },
        )
        .unwrap();
        assert_eq!(working, good);
        assert_eq!(count, 2);
    }
}
