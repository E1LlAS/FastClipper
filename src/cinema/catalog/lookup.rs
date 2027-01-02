use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub(super) fn response(
    stop: Option<&AtomicBool>,
    mut fetch: impl FnMut() -> Result<Value, String>,
    mut sleep: impl FnMut(Duration),
) -> Result<Value, String> {
    let check = || {
        if stop.is_some_and(|s| s.load(Ordering::Relaxed)) {
            return Err(crate::t("Поиск отменён.").to_owned());
        }
        Ok(())
    };
    // A successful HTTP status can still carry a temporary search error.
    // Retry that specific response once. A missing match is a valid result.
    let mut retried = false;
    loop {
        check()?;
        let data = fetch()?;
        check()?;
        let Some(error) = data.get("error") else {
            return Ok(data);
        };
        if error["code"] != "cirrussearch-too-busy-error" {
            return Err(crate::t("Каталог прислал неполные данные. Повтори поиск.").to_owned());
        }
        if retried {
            return Err(crate::t("Каталог занят. Попробуй ещё раз через минуту.").to_owned());
        }
        retried = true;
        for _ in 0..15 {
            sleep(Duration::from_millis(100));
            check()?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn busy() -> Value {
        json!({"error":{"code":"cirrussearch-too-busy-error"}})
    }

    #[test]
    fn catalog_busy_retries_once_and_returns_the_real_matches() {
        let expected = json!({"query":{"search":[{"title":"Q1"}]}});
        let mut responses = [busy(), expected.clone()].into_iter();
        let mut delay = Duration::ZERO;
        let result = response(None, || Ok(responses.next().unwrap()), |time| delay += time);
        assert_eq!(result, Ok(expected));
        assert!(delay >= Duration::from_secs(1) && delay < Duration::from_secs(4));
    }

    #[test]
    fn catalog_busy_never_reports_an_unmatched_link_or_retries_forever() {
        let mut calls = 0;
        let result = response(
            None,
            || {
                calls += 1;
                assert!(calls <= 2);
                Ok(busy())
            },
            |_| {},
        );
        assert_eq!(
            result.unwrap_err(),
            crate::t("Каталог занят. Попробуй ещё раз через минуту.")
        );
        assert_eq!(calls, 2);
    }

    #[test]
    fn catalog_busy_stops_if_the_user_cancels_during_the_delay() {
        let stop = AtomicBool::new(false);
        let mut calls = 0;
        let result = response(
            Some(&stop),
            || {
                calls += 1;
                Ok(busy())
            },
            |_| stop.store(true, Ordering::Relaxed),
        );
        assert!(result.is_err());
        assert_eq!(calls, 1);
        assert!(response(Some(&stop), || panic!("cancelled"), |_| panic!("cancelled")).is_err());
    }

    #[test]
    fn catalog_busy_only_retries_the_explicit_search_overload() {
        let empty = json!({"query":{"search":[]}});
        assert_eq!(
            response(None, || Ok(empty.clone()), |_| panic!("empty result")),
            Ok(empty)
        );
        let bad = json!({"error":{"code":"bad-request"}});
        assert!(response(None, || Ok(bad.clone()), |_| panic!("bad request")).is_err());
        let error = String::from("HTTP 429");
        assert_eq!(
            response(None, || Err(error.clone()), |_| panic!("transport")),
            Err(error)
        );
    }
}
