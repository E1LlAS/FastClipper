use super::*;
use crate::app::isolated_app;

fn fixture(login: &str, id: &str) -> TokenInfo {
    TokenInfo {
        token: format!("local-test-{id}"),
        refresh_token: format!("local-refresh-{id}"),
        client_id: "xtaeci8w23v0t8m2fpfvd4q02tclzp".into(),
        user_id: id.into(),
        login: login.into(),
        scopes: vec!["clips:edit".into()],
    }
}

#[test]
fn desktop_sign_in_cancel_ignores_late_results_and_keeps_the_old_profile() {
    isolated_app(|mut app, _| {
        app.store
            .lock()
            .unwrap()
            .connect_twitch(fixture("old_account", "12"))
            .unwrap();
        let (sender, stop) = app.begin_wait();
        assert!(app.twitch_signing_in());
        sender.send(Ok(fixture("cancelled_login", "13"))).unwrap();
        app.cancel_twitch_login();
        app.poll_twitch_account();
        assert!(stop.load(Ordering::Acquire));
        assert!(!app.twitch_signing_in());
        assert_eq!(app.store.lock().unwrap().cfg.token_login, "old_account");
        let (next, _) = app.begin_wait();
        next.send(Err(Failure::Denied)).unwrap();
        app.poll_twitch_account();
        assert!(!app.twitch_signing_in());
        assert_eq!(app.store.lock().unwrap().cfg.token_login, "old_account");
        assert!(!app.token_state.0.is_empty() && !app.token_state.1);
    });
}

#[test]
fn desktop_sign_in_only_commits_the_current_attempt_and_disconnects_locally() {
    isolated_app(|mut app, _| {
        let (sender, _) = app.begin_wait();
        sender.send(Ok(fixture("selected_account", "28"))).unwrap();
        app.poll_twitch_account();
        {
            let store = app.store.lock().unwrap();
            assert_eq!(store.cfg.token_login, "selected_account");
            assert_eq!(store.cfg.token_user_id, "28");
            assert!(!store.cfg.twitch_clips);
            assert!(store.cfg.token_refresh.starts_with("local-refresh"));
        }
        let doc = std::fs::read_to_string(crate::store::app_dir().join("config.json")).unwrap();
        assert!(!doc.contains("local-refresh-28") && !doc.contains("local-test-28"));
        let (late, _) = app.begin_wait();
        app.disconnect_account();
        assert!(!app.twitch_signing_in());
        let _ = late.send(Ok(fixture("late_account", "29")));
        app.poll_twitch_account();
        let cfg = app.store.lock().unwrap();
        assert!(cfg.cfg.token.is_empty() && cfg.cfg.token_refresh.is_empty());
        assert!(!cfg.cfg.twitch_clips);
    });
}

#[test]
fn desktop_sign_in_denied_or_interrupted_does_not_replace_the_connection() {
    isolated_app(|mut app, _| {
        let (sender, _) = app.begin_wait();
        drop(sender);
        app.poll_twitch_account();
        assert!(!app.twitch_signing_in());
        assert!(!app.token_state.0.is_empty());
        assert!(app.store.lock().unwrap().cfg.token.is_empty());
        let (sender, _) = app.begin_wait();
        sender.send(Err(Failure::Timeout)).unwrap();
        app.poll_twitch_account();
        assert!(!app.twitch_signing_in());
        assert_eq!(app.token_state.0, Failure::Timeout.message());
    });
}
