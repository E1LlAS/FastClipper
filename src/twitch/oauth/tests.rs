use super::*;
use std::collections::BTreeMap;

fn fields(raw: &str) -> BTreeMap<String, String> {
    url::form_urlencoded::parse(raw.as_bytes())
        .into_owned()
        .collect()
}

fn granted() -> TokenInfo {
    TokenInfo {
        token: "synthetic-access".into(),
        client_id: APP_ID.into(),
        login: "studio_test".into(),
        user_id: "4312".into(),
        refresh_token: "synthetic-refresh".into(),
        scopes: vec!["clips:edit".into()],
    }
}

#[test]
fn desktop_oauth_generates_distinct_pkce_requests_for_our_public_client() {
    let a = Request::new().unwrap();
    let b = Request::new().unwrap();
    assert_ne!(a.state, b.state);
    assert_ne!(a.verifier, b.verifier);
    assert!(a.state.len() >= 32 && (43..=128).contains(&a.verifier.len()));
    let url = url::Url::parse(&a.url()).unwrap();
    assert_eq!(url.origin().ascii_serialization(), "https://id.twitch.tv");
    assert_eq!(url.path(), "/oauth2/authorize");
    let args = fields(url.query().unwrap());
    assert_eq!(args["client_id"], "xtaeci8w23v0t8m2fpfvd4q02tclzp");
    assert_eq!(args["scope"], "clips:edit");
    assert_eq!(args["redirect_uri"], "http://localhost:3000");
    assert_eq!(args["force_verify"], "true");
    assert_eq!(args["response_type"], "code");
    assert_eq!(args["code_challenge_method"], "S256");
    assert_eq!(args["code_challenge"].len(), 43);
    assert_eq!(args["state"], a.state);
    assert!(!url.as_str().contains(&a.verifier));
    assert!(!url.as_str().contains("secret"));
}

#[test]
fn desktop_oauth_code_exchange_and_refresh_use_separate_encoded_forms() {
    let req = Request {
        state: "fixture".into(),
        verifier: "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".into(),
    };
    let url = url::Url::parse(&req.url()).unwrap();
    assert_eq!(
        fields(url.query().unwrap())["code_challenge"],
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
    let form = fields(&req.exchange_form("dummy-a+b%&="));
    assert_eq!(form["client_id"], APP_ID);
    assert_eq!(form["redirect_uri"], "http://localhost:3000");
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(form["code_verifier"], req.verifier);
    assert_eq!(form["code"], "dummy-a+b%&=");
    assert_eq!(form.len(), 5);
    let form = fields(&refresh_form("dummy%/a&b=+?"));
    assert_eq!(form["refresh_token"], "dummy%/a&b=+?");
    assert_eq!(form["client_id"], APP_ID);
    assert_eq!(form["grant_type"], "refresh_token");
    assert_eq!(form.len(), 3);
}

#[test]
fn desktop_oauth_only_the_current_browser_can_finish_a_login() {
    let check = |line: &str| callback(line, "current");
    let ok =
        "GET /?code=one&scope=clips%3Aedit&state=current HTTP/1.1\r\nHost: localhost:3000\r\n\r\n";
    assert!(matches!(check(ok), Callback::Code(v) if v=="one"));
    assert!(matches!(
        check(&ok.replace("code=one", "error=access_denied")),
        Callback::Denied
    ));
    for wrong in [
        ok.replace("current", "old"),
        ok.replace("&state=current", ""),
        ok.replace("state=current", "state=current&state=ambiguous"),
        ok.replace("code=one", "code=one&code=two"),
        ok.replace("code=one", "code="),
        ok.replace("code=one", "code=one&error=access_denied"),
        ok.replace("localhost:3000", "example.org"),
        ok.replace("GET /?", "GET /other?"),
        ok.replace("GET /?", "GET //elsewhere.test/?"),
        ok.replace("GET ", "POST "),
    ] {
        assert!(matches!(check(&wrong), Callback::Ignore));
    }
}

#[test]
fn desktop_oauth_checks_the_issued_identity_and_requested_permission() {
    let good = granted();
    assert!(verify_pair(&good, None).is_ok());
    let mut next = good.clone();
    next.token = "rotated".into();
    next.login = "renamed".into();
    assert!(verify_pair(&next, Some("4312")).is_ok());
    assert!(verify_pair(&next, Some("9876")).is_err());
    for bad in [
        TokenInfo {
            client_id: "other".into(),
            ..granted()
        },
        TokenInfo {
            login: "".into(),
            ..granted()
        },
        TokenInfo {
            user_id: "".into(),
            ..granted()
        },
        TokenInfo {
            refresh_token: "".into(),
            ..granted()
        },
        TokenInfo {
            token: "".into(),
            ..granted()
        },
        TokenInfo {
            scopes: vec!["user:read:email".into()],
            ..granted()
        },
        TokenInfo {
            scopes: vec!["clips:edit".into(), "user:read:email".into()],
            ..granted()
        },
    ] {
        assert!(verify_pair(&bad, None).is_err());
    }
}

#[test]
fn desktop_oauth_page_is_localized_and_never_uses_an_external_resource() {
    let page = return_page(true);
    assert!(page.contains("FastClipper"));
    assert!(page.contains("Cache-Control: no-store"));
    assert!(page.contains("Referrer-Policy: no-referrer"));
    assert!(page.contains("Content-Security-Policy:"));
    assert!(!page.contains("http://") && !page.contains("https://"));
    assert_ne!(page, return_page(false));
}

fn current() -> Snapshot {
    Snapshot {
        access: "synthetic-access".into(),
        client: APP_ID.into(),
        user_id: "4312".into(),
        refresh: "synthetic-refresh".into(),
    }
}

#[test]
fn desktop_oauth_valid_connection_and_temporary_outage_do_not_rotate_or_sign_out() {
    let ok = check_or_renew(
        &current(),
        false,
        |_| Ok(Some(granted())),
        |_| panic!("unexpected renewal"),
    );
    assert!(matches!(ok, Ok(None)));
    let unavailable = check_or_renew(
        &current(),
        false,
        |_| Err(Failure::Unavailable),
        |_| panic!("unexpected renewal"),
    );
    assert!(matches!(unavailable, Err(Failure::Unavailable)));
    let wrong = TokenInfo {
        user_id: "88".into(),
        ..granted()
    };
    let ignored = check_or_renew(
        &current(),
        false,
        |_| Ok(Some(wrong)),
        |_| panic!("wrong account"),
    );
    assert!(matches!(ignored, Err(Failure::Reconnect)));
}

#[test]
fn desktop_oauth_one_rejected_request_rotates_only_its_own_grant() {
    for rejected in [false, true] {
        let next = check_or_renew(
            &current(),
            rejected,
            |_| {
                assert!(
                    !rejected,
                    "explicit HTTP 401 already rejected the old access"
                );
                Ok(None)
            },
            |refresh| {
                assert_eq!(refresh, "synthetic-refresh");
                Ok(TokenInfo {
                    token: "next-access".into(),
                    refresh_token: "next-refresh".into(),
                    ..granted()
                })
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(next.token, "next-access");
        assert_eq!(next.refresh_token, "next-refresh");
    }
    let changed = check_or_renew(
        &current(),
        true,
        |_| panic!(),
        |_| {
            Ok(TokenInfo {
                user_id: "11".into(),
                ..granted()
            })
        },
    );
    assert!(matches!(changed, Err(Failure::Reconnect)));
    let refused = check_or_renew(&current(), true, |_| panic!(), |_| Err(Failure::Reconnect));
    assert!(matches!(refused, Err(Failure::Reconnect)));
}

#[test]
fn desktop_oauth_keeps_previous_clients_usable_but_never_renews_a_foreign_grant() {
    let previous = Snapshot {
        client: "previous".into(),
        user_id: String::new(),
        refresh: String::new(),
        ..current()
    };
    let checked = check_or_renew(
        &previous,
        false,
        |_| {
            Ok(Some(TokenInfo {
                client_id: "previous".into(),
                refresh_token: String::new(),
                ..granted()
            }))
        },
        |_| panic!("renewed a legacy token"),
    );
    assert!(matches!(checked, Ok(None)));
    let invalid = check_or_renew(
        &previous,
        true,
        |_| panic!(),
        |_| panic!("renewed a legacy token"),
    );
    assert!(matches!(invalid, Err(Failure::Reconnect)));
}

#[test]
fn desktop_oauth_login_stops_on_cancel_and_releases_the_loopback_address() {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let cancelled = std::sync::atomic::AtomicBool::new(true);
    let response = receive(
        vec![listener],
        "waiting",
        &cancelled,
        std::time::Duration::from_secs(60),
    );
    assert!(matches!(response, Err(Failure::Cancelled)));
    std::net::TcpListener::bind(addr).unwrap();
    let stopped = std::sync::atomic::AtomicBool::new(false);
    let response = receive(vec![], "waiting", &stopped, std::time::Duration::ZERO);
    assert!(matches!(response, Err(Failure::Timeout)));
}

#[test]
fn desktop_oauth_browser_cycle_returns_only_the_matching_result() {
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
        time::Duration,
    };
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    let worker = std::thread::spawn(move || {
        receive(
            vec![listener],
            "expected",
            &std::sync::atomic::AtomicBool::new(false),
            Duration::from_secs(4),
        )
    });
    let send = |target: &str| {
        let mut client = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        write!(
            client,
            "GET /{target} HTTP/1.1\r\nHost: localhost:3000\r\n\r\n"
        )
        .unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        assert!(!response.contains("synthetic-value") && !response.contains("state="));
        response
    };
    assert!(!send("?code=synthetic-value&state=earlier").starts_with("HTTP/1.1 200"));
    assert!(send("?code=synthetic-value&state=expected").starts_with("HTTP/1.1 200"));
    assert!(matches!(worker.join().unwrap(), Ok(code) if code=="synthetic-value"));
}

#[test]
fn desktop_oauth_scope_and_api_failures_never_appear_as_raw_provider_data() {
    let bad = br#"{"message":"sensitive test value","error":"arbitrary","status":400}"#;
    for status in [400, 401, 403, 429, 503] {
        let err = decode_grant(status, bad).err().unwrap();
        assert!(!err.message().contains("sensitive test value"));
        if matches!(status, 400 | 401) {
            assert_eq!(err, Failure::Reconnect);
        } else {
            assert_eq!(err, Failure::Unavailable);
        }
    }
    assert!(decode_grant(200, bad).is_err());
    let ok=br#"{"access_token":"a-token","refresh_token":"a-refresh","token_type":"bearer","scope":["clips:edit"],"expires_in":120}"#;
    let pair = decode_grant(200, ok).unwrap();
    assert_eq!(pair.access_token, "a-token");
    assert_eq!(pair.refresh_token, "a-refresh");
}

#[test]
fn desktop_oauth_rotated_credentials_only_match_the_same_current_profile_account() {
    let original = current();
    let mut profile = crate::store::Config {
        token: original.access.clone(),
        token_refresh: original.refresh.clone(),
        token_client: original.client.clone(),
        token_user_id: original.user_id.clone(),
        ..Default::default()
    };
    assert!(original.matches(&profile));
    profile.token_refresh = "changed".into();
    assert!(!original.matches(&profile));
    profile.token_refresh = original.refresh.clone();
    profile.token_user_id = "4321".into();
    assert!(!original.matches(&profile));
    profile.token.clear();
    assert!(!original.matches(&profile));
}

#[test]
fn desktop_oauth_retries_a_declined_publication_once_but_not_ambiguous_network_failures() {
    use std::cell::Cell;
    let count = Cell::new(0);
    let response = publish_with_grant(
        &current(),
        |account| {
            count.set(count.get() + 1);
            if account.access == "synthetic-access" {
                Err(Reject::Unauthorized)
            } else {
                Ok(11)
            }
        },
        || {
            Ok(Snapshot {
                access: "renewed".into(),
                ..current()
            })
        },
    );
    assert!(matches!(response, Ok((11, _))));
    assert_eq!(count.get(), 2);
    let error = publish_with_grant::<u8>(
        &current(),
        |_| Err(Reject::Other("timeout".into())),
        || panic!("must not retry ambiguous publication"),
    );
    assert!(matches!(error, Err(Reject::Other(_))));
    count.set(0);
    let refused = publish_with_grant::<u8>(
        &current(),
        |_| {
            count.set(count.get() + 1);
            Err(Reject::Unauthorized)
        },
        || {
            Ok(Snapshot {
                access: "renewed".into(),
                ..current()
            })
        },
    );
    assert!(matches!(refused, Err(Reject::Unauthorized)));
    assert_eq!(count.get(), 2);
}
