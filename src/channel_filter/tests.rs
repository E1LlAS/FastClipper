use super::*;
use serde_json::json;

#[test]
fn blocklist_exact_logins_and_linked_platforms() {
    for name in ["WhYLoLLycRy", "ENZZai"] {
        for input in [
            name.to_owned(),
            format!("  @{name} "),
            format!("{name}@kick"),
            format!("yt:@{name}"),
            format!("kick:{name}:01a2600e-d310-7dbf-9d68-746188d71edb"),
            format!("https://TWITCH.TV/{name}?ref=a"),
            format!("m.twitch.tv/{name}/clip/TestSlug"),
            format!("https://www.kick.com/{name}/videos/123"),
            format!("youtube.com/@{name}/live"),
            format!("https://www.youtube.com/c/{name}/videos"),
            format!("https://youtube.com/user/{name}"),
        ] {
            assert!(blocked(&input), "{input}");
            assert_eq!(check(&input).unwrap_err(), message());
            assert!(!crate::youtube_live::can_watch(&input));
            assert!(!crate::twitch::has_catalog(&input));
        }
    }
    for key in [
        "https://kick.com/enz%7Aai",
        "https://twitch.tv/popout/EnZzAi/chat",
        "https://player.twitch.tv/?channel=eNzZai",
        "www.youtube.com/%40e%4EzZAi",
    ] {
        assert!(blocked(key), "{key}");
        assert!(download_filters(key).is_err());
    }
}

#[test]
fn blocklist_skips_similar_handles_query_params_local_files_and_opaque_ids() {
    for input in [
        "enzzaix",
        "aENZZAI",
        "yt:@ENZZAI_more",
        "yt:whylollycry",
        "yt:UC1234567890123456789012",
        "kick:clip_whylollycry",
        "whylollycry2@kick",
        "https://clips.twitch.tv/whylollycry",
        "https://youtu.be/whylollycry",
        "https://www.youtube.com/watch?v=whylollycry",
        "https://youtube.com/@Other/ENZZAI",
        "https://www.kick.com/other?clip=ENZZAI",
        "https://twitch.tv.example.org/enzzai",
        "https://example.org/enzzai",
        r"C:\Videos\ENZZAI.mp4",
        "file:///C:/Users/ENZZAI/movie.mp4",
    ] {
        assert!(!blocked(input), "{input}");
    }
    assert!(
        download_filters("https://example.org/enzzai")
            .unwrap()
            .is_empty()
    );
}

#[test]
fn blocklist_errors_do_not_name_a_channel_or_the_policy() {
    for (language, text) in [
        (crate::i18n::Language::Ru, "Не удалось открыть канал."),
        (crate::i18n::Language::En, "Could not open the channel."),
    ] {
        crate::i18n::set(language);
        for id in ["ENZZAI", "WhYLoLLyCry@kick", "yt:@enzzai"] {
            let error = check(id).unwrap_err();
            assert!(is_error(&error));
            assert_eq!(error, text);
        }
    }
    crate::i18n::set(crate::i18n::Language::Ru);
}

#[test]
fn blocklist_lookup_and_catalog_stop_before_any_transport() {
    for id in ["ENZZAI", "WhYLoLLyCry@kick", "yt:@enzzai"] {
        assert!(blocked(id));
        assert_eq!(crate::twitch::user_info(id).unwrap_err(), message());
        assert_eq!(
            crate::twitch::list_vods(id, 1).err().as_deref(),
            Some(message())
        );
        assert_eq!(
            crate::twitch::top_clips(id, "LAST_DAY", 2).err().as_deref(),
            Some(message())
        );
        assert_eq!(crate::twitch::live_urls(id, 720).unwrap_err(), message());
    }
    let id = crate::kick::parse_vod_id(
        "https://kick.com/enzzai/videos/01a2600e-d310-7dbf-9d68-746188d71edb",
    )
    .unwrap();
    assert_eq!(crate::kick::vod_master(&id).unwrap_err(), message());
    assert_eq!(crate::twitch::vod_info(&id).unwrap_err(), message());
}

#[test]
fn blocklist_youtube_checks_the_owner_not_the_title_or_namesake() {
    for link in [
        "https://www.youtube.com/@Whylollycry",
        "youtube.com/c/ENZZAI",
        "https://www.youtube.com/user/ENZZAI",
    ] {
        assert!(youtube_entry(
            &json!({"uploader_url":link,"channel":"Display"})
        ));
    }
    assert!(youtube_entry(
        &json!({"uploader_id":"@eNzZaI","channel":"A"})
    ));
    assert!(youtube_entry(
        &json!({"channel_url":"https://youtube.com/channel/UC1234567890123456789012","channel":"ENZZAI"})
    ));
    assert!(!youtube_entry(
        &json!({"channel_url":"https://youtube.com/@someone_else","channel":"ENZZAI"})
    ));
    assert!(!youtube_entry(
        &json!({"uploader_id":"@someone_else","channel":"ENZZAI","title":"whylollycry"})
    ));
    assert!(!youtube_entry(
        &json!({"channel":"Other","title":"ENZZAI","description":"whylollycry"})
    ));
}

#[cfg(windows)]
#[test]
#[ignore = "Needs the pinned yt-dlp. Uses only synthetic local metadata, no requests."]
fn blocklist_download_fixture() {
    use sha2::{Digest, Sha256};
    let temp = crate::live::SessionDir::new("source-filter").unwrap();
    let exe = std::path::PathBuf::from(std::env::var_os("FC_TEST_YTDLP_QA").unwrap());
    assert_eq!(
        format!("{:x}", Sha256::digest(std::fs::read(&exe).unwrap())),
        crate::extra::YTDLP_SHA256
    );
    let path = temp.0.join("fixture.info.json");
    let yt = "https://www.youtube.com/watch?v=example_id1";
    let clip = "https://clips.twitch.tv/FakeSlug";
    for (url, body, deny) in [
        (yt, json!({"uploader_id":"@ENZZai","channel":"Other"}), true),
        (
            yt,
            json!({"uploader_url":"https://www.youtube.com/@WhyLollyCry","channel":"Other"}),
            true,
        ),
        (
            yt,
            json!({"uploader_url":"https://www.youtube.com/user/EnzzaI"}),
            true,
        ),
        (yt, json!({"channel":"ENZZAI"}), true),
        (
            yt,
            json!({"channel":"ENZZAI","uploader_id":"@Other"}),
            false,
        ),
        (yt, json!({"uploader_id":"@enzzaix"}), false),
        (clip, json!({"channel":"ENZZAI","uploader":"Viewer"}), true),
        (clip, json!({"channel":"Other","uploader":"ENZZAI"}), false),
        (
            "https://kick.com/other/clips/clip_12345678",
            json!({"channel":"whylollycry"}),
            true,
        ),
        (
            "https://www.twitch.tv/videos/123456",
            json!({"uploader_id":"Whylollycry"}),
            true,
        ),
    ] {
        let mut fixture = json!({"id":"example_id1","title":"ENZZAI","ext":"mp4","url":"http://127.0.0.1:1/none.mp4",
            "webpage_url":url,"extractor":"generic","extractor_key":"Generic"});
        fixture
            .as_object_mut()
            .unwrap()
            .extend(body.as_object().unwrap().clone());
        std::fs::write(&path, serde_json::to_vec(&fixture).unwrap()).unwrap();
        let mut cmd = std::process::Command::new(&exe);
        crate::ff::hide(&mut cmd);
        cmd.current_dir(&temp.0).args([
            "--ignore-config",
            "--no-cache-dir",
            "--no-warnings",
            "--no-playlist",
            "--skip-download",
            "--simulate",
            "--print",
            "%(id)s",
        ]);
        for expression in download_filters(url).unwrap() {
            cmd.arg("--break-match-filters").arg(expression);
        }
        let output = cmd.arg("--load-info-json").arg(&path).output().unwrap();
        assert_eq!(
            output.status.code(),
            Some(if deny { 101 } else { 0 }),
            "{url} {body}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            if deny { "" } else { "example_id1" }
        );
    }
}

// These optional probes only request public metadata and a playlist. They do
// not fetch media segments, open a player or visit either unavailable account.
#[test]
#[ignore = "Requires public Twitch recordings and clips"]
fn public_catalog_twitch_owner_metadata() {
    let login = std::env::var("FC_METADATA_TWITCH").unwrap_or_else(|_| "chess".to_owned());
    assert!(!blocked(&login));
    let vod = crate::twitch::list_vods(&login, 5)
        .unwrap()
        .into_iter()
        .find(|v| v.length > 10)
        .expect("a public recording");
    let video = crate::twitch::vod_info(&vod.id).unwrap().expect("metadata");
    assert!(video.login.eq_ignore_ascii_case(&login));
    let top = crate::twitch::top_clips(&login, "LAST_MONTH", 3).unwrap();
    let clip = top.first().expect("a public clip");
    let (_, owner) = crate::twitch::clip_info(&clip.slug)
        .unwrap()
        .expect("clip metadata");
    assert!(owner.eq_ignore_ascii_case(&login));
    let clip_url =
        crate::twitch::clip_download_url_q(&clip.slug, 360).expect("clip metadata with formats");
    assert!(clip_url.starts_with("https://"));
}

// Listing a recording does not imply it can be played. Test playback
// separately with a recording known to be available to signed-out viewers.
#[test]
#[ignore = "Needs FC_TEST_TWITCH_PLAYABLE set to a playable Twitch recording ID"]
fn public_twitch_playable_recording_playlist() {
    let id = std::env::var("FC_TEST_TWITCH_PLAYABLE").expect("public recording ID");
    assert!(!id.is_empty() && id.bytes().all(|c| c.is_ascii_digit()));
    let video = crate::twitch::vod_info(&id).unwrap().expect("metadata");
    assert!(!video.login.is_empty() && !blocked(&video.login));
    let streams = crate::twitch::vod_urls(&id, 360).expect("public master playlist");
    assert!(streams.0.is_some() || streams.1.is_some());
}

#[test]
#[ignore = "Requires a public Kick VOD"]
fn public_catalog_kick_owner_metadata() {
    let login = std::env::var("FC_METADATA_KICK").unwrap_or_else(|_| "gmhikaru@kick".to_owned());
    assert!(!blocked(&login));
    let vod = crate::kick::list_vods(&login, 10)
        .unwrap()
        .into_iter()
        .find(|v| v.length > 10)
        .expect("a public recording");
    assert!(vod.login.eq_ignore_ascii_case(&login));
    let master = crate::kick::vod_master(&vod.id).expect("public VOD matches its channel");
    assert!(master.starts_with("https://"));
}
