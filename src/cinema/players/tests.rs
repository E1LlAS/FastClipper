use super::*;
use serde_json::json;

fn sample() -> Vec<Embed> {
    candidates(&json!({"success":true,"data":[
        {"type":"TURBO","iframeUrl":"https://player.obrut.show/embed/23"},
        {"type":"OTHER","iframeUrl":"https://api.datavex.ws/embed/3"},
        {"type":"COLLAPS","iframeUrl":"https://api.datavex.ws.bad.example/embed/movie/5"},
        {"type":"COLLAPS","iframeUrl":"https://api.datavex.ws/embed/movie/180"}
    ]}))
}
#[test]
fn prioritises_collaps_and_checks_turbo_on_failure() {
    let list = sample();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].url.path(), "/embed/movie/180");
    let mut order = vec![];
    let result = choose(
        list,
        |frame| {
            order.push(frame.provider);
            Err("Нет данных.".into())
        },
        &AtomicBool::new(false),
    );
    assert!(result.is_err());
    assert_eq!(order, [Provider::Collaps, Provider::Turbo]);
    assert!(choose(sample(), |_| panic!("cancelled"), &AtomicBool::new(true)).is_err());
    assert!(candidates(&json!([{"type":"COLLAPS","blocked":true,"iframeUrl":"https://api.datavex.ws/embed/movie/180"}])).is_empty());
}
#[test]
fn selects_exact_episode_and_respects_blocked_media() {
    let page = r#"
    seasons: [{"season":"1","episodes":[{"episode":3,"hls":"wrong"}]},
              {"season":2,"episodes":[{"episode":"1","blocked":true,"hls":"not-available"},
                                    {"episode":"3","hls":"wanted","audio":{"names":["Перевод","Оригинал"]}}]}],
    "#;
    let n = Number {
        season: 2,
        episode: 3,
    };
    let ep = parse_entry(page, n).unwrap();
    assert_eq!(ep.hls, "wanted");
    assert_eq!(ep.voices, ["Перевод", "Оригинал"]);
    assert_eq!(
        ep.episodes,
        [
            Number {
                season: 1,
                episode: 3
            },
            n
        ]
    );
    for bad in [
        Number::FILM,
        Number {
            season: 2,
            episode: 1,
        },
        Number {
            season: 3,
            episode: 3,
        },
    ] {
        assert!(parse_entry(page, bad).is_err());
    }
    assert!(parse_entry("blocked: true,\nhls: \"protected\"", Number::FILM).is_err());
    assert!(parse_entry(r#"{"hls":"test","blocked":true}"#, Number::FILM).is_err());
}
#[test]
fn accepts_movie_properties_but_not_executable_values() {
    let page = r#"
        hls: "https://example.interkh.com/playlist.m3u8",
        audio: {"names":["Дубляж","English"]},
    "#;
    assert_eq!(
        parse_entry(page, Number::FILM).unwrap().voices,
        ["Дубляж", "English"]
    );
    assert!(parse_entry("hls: run()", Number::FILM).is_err());
    assert!(parse_entry(page, Number::FIRST).is_err());
}

#[test]
#[ignore = "Network, movie and anime, 2.5 seconds of each; temporary media"]
fn online_excerpt_with_audio() {
    let dir = crate::live::SessionDir::new("cinema-check").unwrap();
    let cfg = store::Config {
        out_dir: dir.0.to_string_lossy().to_string(),
        ..Default::default()
    };
    let (tx, _rx) = crossbeam_channel::unbounded();
    let eng = Engine::new(
        std::sync::Arc::new(std::sync::Mutex::new(store::Store { cfg, clips: vec![] })),
        tx,
    );
    for (id, kp, n, start) in [
        ("tt0816692", "258687", Number::FILM, 304.5),
        (
            "tt2560140",
            "749374",
            Number {
                season: 2,
                episode: 3,
            },
            61.,
        ),
    ] {
        let title = Title {
            id: id.to_owned(),
            kp: kp.to_owned(),
            series: n != Number::FILM,
            ..Default::default()
        };
        let offer = find(id, kp, n, 720, &eng.stop).unwrap();
        eprintln!(
            "{id} {n:?} {} {}x{} {:.1}s {} voices",
            offer.provider.label(),
            offer.width,
            offer.height,
            offer.duration,
            offer.voices.len()
        );
        assert_eq!(offer.provider, Provider::Collaps);
        assert!(offer.duration > 1200.);
        if n != Number::FILM {
            assert!(offer.episodes.contains(&n));
        }
        let choice = Selection {
            voice: usize::from(n != Number::FILM),
            range: Some((start, start + 2.5)),
        };
        let voice = offer.voices[choice.voice].clone();
        let thumb = offer.thumbnail(start, None).unwrap();
        let (cache, image) = thumb.decode(&eng.stop).unwrap();
        assert_eq!(image.size, [480, 270]);
        let (_, next) = offer
            .thumbnail(start + 0.3, Some(&cache))
            .unwrap()
            .decode(&eng.stop)
            .unwrap();
        assert_eq!(next.size, image.size);
        if n == Number::FILM {
            assert!(image.pixels != next.pixels, "preview did not seek");
        }
        assert!(offer.thumbnail(-1., Some(&cache)).is_none());
        assert!(offer.thumbnail(offer.duration, Some(&cache)).is_none());
        let clip = retrieve(&eng, &title, n, offer.clone(), choice).unwrap();
        assert_eq!(clip.rest["cinema_voice"], voice);
        assert!(!clip.src.contains("https://"));
        assert!(
            !serde_json::to_string(&clip)
                .unwrap()
                .contains("interkh.com")
        );
        let (duration, size, has_audio) = ff::export_probe(&clip.src, &eng.stop);
        assert!(has_audio && (duration - 2.5).abs() < 0.2 && size.1 == offer.height);
        let decoded = ff::run(&[
            "-v",
            "error",
            "-xerror",
            "-i",
            &clip.src,
            "-map",
            "0:v:0",
            "-map",
            "0:a:0",
            "-progress",
            "pipe:1",
            "-f",
            "null",
            "-",
        ]);
        assert!(
            ff::ok(&decoded),
            "{}",
            String::from_utf8_lossy(&decoded.stderr)
        );
        let frames = String::from_utf8_lossy(&decoded.stdout)
            .lines()
            .filter_map(|line| line.strip_prefix("frame=")?.trim().parse::<usize>().ok())
            .max()
            .unwrap_or(0);
        eprintln!("{id} {voice} · {frames} frames · {duration:.3}s");
        assert!(frames >= 48);
        let cached = retrieve(&eng, &title, n, offer, choice).unwrap();
        assert_eq!(cached.src, clip.src);
    }
}

#[test]
fn directory_retries_invalid_responses_and_stops_on_success() {
    let stop = AtomicBool::new(false);
    let list = lookup(vec!["html".into(), "valid".into(), "unused".into()], &stop, |url| {
        match url {
            "html" => Ok("<html>".into()),
            "valid" => Ok(r#"{"data":[{"type":"COLLAPS","iframeUrl":"https://api.datavex.ws/embed/movie/180"}]}"#.into()),
            _ => panic!("unnecessary request"),
        }
    }).unwrap();
    assert_eq!(list.len(), 1);
    let error = |raw: &str| {
        lookup(vec!["one".into()], &stop, |_| Ok(raw.into()))
            .err()
            .unwrap()
    };
    assert!(error("[]").contains("нет записи"));
    assert!(error(r#"{"success":false,"data":[]}"#).contains("не вернул"));
    let cancelled = lookup(vec!["one".into()], &stop, |_| {
        stop.store(true, Ordering::Release);
        Err("network".into())
    });
    assert_eq!(cancelled.err().unwrap(), "Остановлено.");
}
