use super::*;
use crate::store::{Clip, Config};
use serde_json::json;

fn verdict(marks: [u8; 5]) -> serde_json::Value {
    json!({"action":"Игрок закрыл дверь и случайно запер сам себя.","basis":"event",
        "event":marks[0],"payoff":marks[1],"context":marks[2],"ending":marks[3],"pace":marks[4]})
}
fn parsed(marks: [u8; 5], speech: bool, frames: u8) -> Review {
    let mut response = verdict(marks);
    if speech {
        response.as_object_mut().unwrap().remove("basis");
    }
    Review::parse(&response.to_string(), speech, frames).unwrap()
}

#[test]
fn scene_type_bounds_contradictory_ratings_without_drowning_out_dialogue() {
    let mut v = verdict([10; 5]);
    for (basis, ceiling) in [("test", 0), ("talk", 34), ("routine", 64)] {
        v["basis"] = json!(basis);
        let visual = Review::parse(&v.to_string(), false, 12).unwrap();
        assert!(visual.points() <= ceiling);
        let words = parsed([9; 5], true, 12);
        let r = combine_reviews(Some(visual), Some(words)).unwrap();
        assert!(r.from_speech);
        if basis == "test" {
            assert_eq!(r.points(), 90);
        }
    }
}

#[test]
fn malformed_explanation_does_not_replace_an_existing_review() {
    let mut v = verdict([9; 5]);
    for text in [
        "одно одно одно одно".into(),
        "повтор".repeat(12),
        "слово ".repeat(30),
    ] {
        v["action"] = json!(text);
        assert!(Review::parse(&v.to_string(), false, 9).is_err());
    }
    let words = "игрок закончил миссию".to_string();
    let raw = format!("{} ", words).repeat(5);
    let mut clipped = raw.trim_end().to_owned();
    clipped.push('а');
    assert_eq!(clipped.chars().count(), ACTION_LIMIT);
    assert!(observation(&clipped).unwrap().ends_with("закончил…"));
}

#[test]
fn neural_rating_is_opt_in_and_does_not_destroy_original() {
    let mut cfg = Config::default();
    assert!(!enabled(&cfg));
    cfg.neural_enabled = true;
    assert!(!enabled(&cfg));
    cfg.rate_clips = true;
    assert!(enabled(&cfg));
    cfg.neural_enabled = false;
    assert!(!enabled(&cfg));
    let mut c: Clip = serde_json::from_value(json!({"score":91,"why":"по звуку"})).unwrap();
    assert_eq!(c.rating(), 91);
    c.neural_review = Some(parsed([0, 2, 5, 2, 7], false, 9));
    assert!(c.rating() < 35);
    let mut copy: Clip = serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
    assert_eq!(copy.rating(), c.rating());
    assert_eq!(copy.score, 91);
    assert_eq!(copy.why, "по звуку");
    copy.neural_review = None;
    assert_eq!(copy.rating(), 91);
}
#[test]
fn corrupted_or_incomplete_advice_cannot_zero_or_promote_a_clip() {
    for raw in ["", "not json", "{}", r#"{"event":5}"#] {
        assert!(Review::parse(raw, false, 9).is_err());
    }
    let mut v = verdict([3; 5]);
    for value in [json!(-1), json!(11), json!("4"), json!(3.5), json!(null)] {
        v["event"] = value;
        assert!(Review::parse(&v.to_string(), false, 9).is_err());
    }
    v = verdict([4; 5]);
    v["basis"] = json!("speech");
    assert!(Review::parse(&v.to_string(), false, 9).is_err());
    assert!(Review::parse(&v.to_string(), true, 9).is_err());
    v.as_object_mut().unwrap().remove("basis");
    assert!(Review::parse(&v.to_string(), true, 9).is_ok());
    assert!(Review::parse(&v.to_string(), false, 9).is_err());
    v["basis"] = json!("insufficient");
    assert!(Review::parse(&v.to_string(), true, 9).is_err());
    v["basis"] = json!("event");
    v["action"] = json!("  ");
    assert!(Review::parse(&v.to_string(), false, 9).is_err());
    let c: Clip = serde_json::from_value(json!({"score":37,"neural_review":{"event":"x"}})).unwrap();
    assert_eq!(c.rating(), 37);
}
#[test]
fn editorial_output_is_scored_on_its_own_frames_and_never_uses_hidden_source() {
    let mut c = Clip {
        id: "1".into(),
        source: "Редактор".into(),
        files: vec!["cut.mp4".into()],
        src: "private.mp4".into(),
        duration: 45.,
        ..Default::default()
    };
    assert_eq!(media::paths(&c), vec!["cut.mp4"]);
    c.files.clear();
    assert!(media::paths(&c).is_empty());
    assert!(!eligible(&c));
    for label in ["Запись стрима", "Клип зрителей", "Эфир", "YouTube"] {
        c.source = label.to_owned();
        assert!(eligible(&c));
    }
    c.source = "Полная запись".into();
    c.rest.insert("full_recording".into(), true.into());
    assert!(!eligible(&c));
}
#[test]
fn model_selection_is_exact_cpu_and_cloud_safe() {
    assert_eq!(
        ollama::tags(r#"{"models":[{"model":"qwen3-vl:2b-instruct-cloud"},{"name":"qwen3-vl:8b"}]}"#),
        Some(false)
    );
    assert_eq!(
        ollama::tags(r#"{"models":[{"name":"qwen3-vl:2b-instruct"}]}"#),
        Some(true)
    );
    assert_eq!(ollama::tags("bad"), None);
    let img = media::Sample {
        jpeg: vec![0, 1, 2],
        spoken: String::new(),
        count: 9,
        seconds: 10.0,
    };
    let body = ollama::request(&img, false);
    assert_eq!(body["options"]["num_gpu"], 0);
    assert!(ollama::request(&img, true)["options"].get("num_gpu").is_none());
    assert_eq!(body["images"][0], "AAEC");
    assert_eq!(body["model"], "qwen3-vl:2b-instruct");
    assert_eq!(body["stream"], false);
    assert_eq!(body["format"]["additionalProperties"], false);
    assert!(body.get("tools").is_none());
}
#[test]
fn tone_and_fame_do_not_leak_into_the_model_review() {
    let high = parsed([10, 10, 8, 10, 8], true, 9);
    let low = parsed([2, 0, 7, 7, 5], true, 9);
    let loud = Clip {
        score: 98,
        source: "Клип зрителей".into(),
        neural_review: Some(low),
        ..Default::default()
    };
    let quiet = Clip {
        score: 4,
        source: "Запись стрима".into(),
        neural_review: Some(high),
        ..Default::default()
    };
    assert!(quiet.rating() > loud.rating() + 40);
    assert_eq!(quiet.rating_grade(), "Огонь");
    assert_eq!(loud.rating_grade(), "Слабый");
}

#[test]
fn sound_only_or_unfinished_dialogue_must_not_beat_a_real_visual_event() {
    use super::speech::guard;
    let mut talk = parsed([10; 5], true, 9);
    let mut scene = talk.clone();
    scene.speech = false;
    for text in [
        "АААААА! УУУУ! АААААААА!",
        "ДА! ДА! ДА! ДА!",
        "Промокод и скидка по ссылке в описании, подпишитесь на наш канал.",
        "[music] [music]",
        "Раз, два, раз, два, проверка микрофона",
    ] {
        let mut r = talk.clone();
        guard(text, &mut r);
        assert!(r.points() < 35, "{text}");
        let both = combine_reviews(Some(scene.clone()), Some(r)).unwrap();
        assert_eq!(both.marks, [10; 5]);
        assert!(both.points() >= 85);
    }
    guard("Вот сейчас ты увидишь как я…", &mut talk);
    assert!(talk.points() < 65);
}
#[test]
fn unremarkable_video_does_not_veto_a_quiet_punchline() {
    let mut speech = parsed([8, 10, 10, 10, 10], true, 9);
    speech::guard(
        "Самый пунктуальный человек на работе — охранник. Он там живёт.",
        &mut speech,
    );
    let visual = parsed([0, 0, 5, 5, 2], false, 9);
    let combined = combine_reviews(Some(visual), Some(speech)).unwrap();
    assert!(combined.speech && combined.from_speech);
    assert!(combined.points() >= 80);
    assert!(combine_reviews(None, None).is_none());
}

#[test]
fn six_visual_94s_do_not_erase_the_differences_in_their_dialogue() {
    let read = |marks, speech| parsed(marks, speech, 12);
    let visual = read([10, 10, 8, 8, 10], false);
    assert_eq!(visual.points(), 94);
    let spoken = [
        [0, 0, 2, 2, 2],
        [2, 2, 5, 5, 5],
        [5, 5, 7, 7, 5],
        [7, 5, 7, 7, 7],
        [8, 8, 10, 8, 10],
        [10, 10, 8, 8, 10],
    ];
    let scores = spoken.map(|marks| {
        let r = combine_reviews(Some(visual.clone()), Some(read(marks, true))).unwrap();
        let clip = Clip {
            score: 55,
            neural_review: Some(r.clone()),
            ..Default::default()
        };
        let saved: Clip = serde_json::from_slice(&serde_json::to_vec(&clip).unwrap()).unwrap();
        assert_eq!(saved.rating(), r.points());
        assert_eq!(saved.score, 55);
        r.points()
    });
    assert!(scores.windows(2).all(|p| p[0] <= p[1]), "{scores:?}");
    assert!(
        scores.iter().collect::<std::collections::HashSet<_>>().len() >= 4,
        "{scores:?}"
    );
    assert!(scores[0] >= 75 && scores[5] == 94, "{scores:?}");
}

#[test]
fn legacy_marks_are_not_divided_by_ten_or_replaced_with_unsaved_results() {
    let mut entry = json!({
        "score": 39, "neural_review": {
            "marks": [4, 4, 3, 4, 3], "frames": 12, "speech": true, "from_speech": true,
            "evidence": "Участник ответил на вопрос."
        }
    });
    let clip = || serde_json::from_value::<Clip>(entry.clone()).unwrap();
    let saved = clip();
    assert_eq!(saved.rating(), 94);
    assert!(saved.neural_review.as_ref().unwrap().legacy());
    let hint = saved.rating_hint();
    assert!(hint.contains("Оценка ИИ по прежней шкале"));
    assert!(hint.contains("Событие 4/4 · Развязка 4/4"));
    assert!(hint.contains("Контекст 3/4\nЗавершённость 4/4 · Темп 3/4"));
    assert!(hint.contains("Сумма с учётом весов — 93,75 ≈ 94"));
    assert!(hint.ends_with("Участник ответил на вопрос."));
    assert!(!hint.contains(". ·"));
    assert!(!saved.neural_review.as_ref().unwrap().breakdown().contains(". ·"));
    crate::i18n::set(crate::i18n::Language::En);
    let en = saved.rating_hint();
    crate::i18n::set(crate::i18n::Language::Ru);
    assert!(en.contains("AI score on the previous scale") && en.contains("Weighted total — 93.75 ≈ 94"));
    assert!(en.contains("Event 4/4 · Payoff 4/4") && en.ends_with("Участник ответил на вопрос."));
    let same = serde_json::from_slice::<Clip>(&serde_json::to_vec(&saved).unwrap()).unwrap();
    assert_eq!(same.rating(), 94);
    entry["neural_review"]["scale"] = json!(0);
    assert_eq!(
        serde_json::from_value::<Clip>(entry.clone()).unwrap().rating(),
        39
    );
    entry["neural_review"]["scale"] = json!(10);
    entry["neural_review"]["other_marks"] = json!([11, 0, 0, 0, 0]);
    assert_eq!(serde_json::from_value::<Clip>(entry).unwrap().rating(), 39);
}

#[test]
fn a_shared_speech_score_keeps_visual_evidence_and_does_not_invent_differences() {
    let read = |marks, speech| parsed(marks, speech, 12);
    let speech = read([10, 10, 8, 8, 10], true);
    let weak = read([2, 1, 2, 1, 2], false);
    let strong = read([8, 8, 9, 9, 9], false);
    let a = combine_reviews(Some(weak.clone()), Some(speech.clone())).unwrap();
    let b = combine_reviews(Some(strong.clone()), Some(speech.clone())).unwrap();
    assert!(b.points() > a.points());
    assert!(a.from_speech && b.from_speech);
    assert_eq!(
        a,
        combine_reviews(Some(weak.clone()), Some(speech.clone())).unwrap()
    );
    assert_eq!(combine_reviews(None, Some(speech.clone())).unwrap().points(), 94);
    assert_eq!(combine_reviews(Some(strong.clone()), None).unwrap(), strong);
    assert!(!b.legacy());
    for primary in [0, 13, 57, 100] {
        let c = Clip {
            score: primary,
            neural_review: Some(b.clone()),
            ..Default::default()
        };
        assert_eq!(c.rating(), b.points());
    }
}

#[test]
fn model_contract_uses_the_same_range_and_bounded_observation_for_both_channels() {
    let sample = media::Sample {
        jpeg: vec![1],
        spoken: "Слова".into(),
        count: 12,
        seconds: 37.,
    };
    for body in [
        ollama::request(&sample, true),
        ollama::speech_request(&sample, true),
    ] {
        let properties = &body["format"]["properties"];
        assert_eq!(properties["action"]["maxLength"], 110);
        for field in ["event", "payoff", "context", "ending", "pace"] {
            assert_eq!(properties[field]["enum"], json!((0..=10).collect::<Vec<_>>()));
        }
    }
}

#[test]
fn text_and_images_use_separate_payloads_and_no_source_filename() {
    let s = media::Sample {
        jpeg: vec![0, 1, 2],
        spoken: "Контрольная реплика.".into(),
        count: 9,
        seconds: 10.0,
    };
    let img = ollama::request(&s, true);
    let text = ollama::speech_request(&s, true);
    assert!(!img.to_string().contains(&s.spoken));
    assert!(text.to_string().contains(&s.spoken));
    assert!(text.get("images").is_none());
    assert_eq!(img["model"], "qwen3-vl:2b-instruct");
}

// Local, opt-in reproduction using a disposable catalog. samples.json is an
// array of absolute paths to unrelated short clips. Never print transcripts.
#[test]
#[ignore = "requires an isolated profile, local Ollama and real video samples"]
fn local_batch_replaces_old_94s_and_preserves_a_missing_file() {
    use std::{
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };
    let root = std::path::PathBuf::from(std::env::var_os("FC_PROFILE_DIR").unwrap());
    assert_eq!(root, crate::store::app_dir());
    assert!(
        root.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("test-rating-batch-")
    );
    assert!(!root.join("clips.json").exists());
    let paths: Vec<String> =
        serde_json::from_slice(&std::fs::read(root.join("samples.json")).unwrap()).unwrap();
    assert!((6..=24).contains(&paths.len()));
    let n = paths.len();
    let legacy: Review = serde_json::from_value(json!({
        "marks": [4, 4, 3, 4, 3], "frames": 12, "speech": true, "from_speech": true,
        "evidence": "Проверка старой оценки."
    }))
    .unwrap();
    let mut clips = Vec::new();
    for (i, path) in paths
        .into_iter()
        .chain([root.join("missing.mp4").to_string_lossy().into_owned()])
        .enumerate()
    {
        let duration = if i < n { crate::ff::probe(&path).0 } else { 33. };
        assert!(duration > 0. && duration <= MAX_SECONDS);
        let mut clip = Clip {
            id: format!("recording-{i}"),
            source: "Запись стрима".into(),
            files: vec![path],
            neural_review: Some(legacy.clone()),
            duration,
            score: 42 + i as i32,
            ..Default::default()
        };
        clip.rest.insert("moment_offset".into(), (duration / 2.).into());
        clip.rest.insert("source_offset".into(), 0.into());
        assert_eq!(clip.rating(), 94);
        clips.push(clip);
    }
    let ids = clips.iter().map(|c| c.id.clone()).collect();
    let cfg = Config {
        neural_enabled: true,
        rate_clips: true,
        ..Default::default()
    };
    let shared = Arc::new(Mutex::new(crate::store::Store { cfg, clips }));
    let port = std::env::var("FC_TEST_RATING_PORT").unwrap().parse().unwrap();
    let queue = Queue::default();
    assert_eq!(queue.submit_to(&shared, ids, ollama::Local(port)), n + 1);
    let at = Instant::now();
    while queue.snapshot().running && at.elapsed() < Duration::from_secs((n + 1) as u64 * 300) {
        std::thread::sleep(Duration::from_millis(100));
    }
    let s = queue.snapshot();
    assert_eq!((s.done, s.skipped), (n, 1), "{}", s.message);
    let saved: Vec<Clip> = serde_json::from_slice(&std::fs::read(root.join("clips.json")).unwrap()).unwrap();
    assert_eq!(saved.len(), n + 1);
    assert_eq!(saved[n].neural_review, Some(legacy));
    let mut distinct = std::collections::BTreeSet::new();
    for (i, c) in saved[..n].iter().enumerate() {
        let r = c.neural_review.as_ref().unwrap();
        assert!(!r.legacy());
        assert_eq!(c.score, 42 + i as i32);
        assert_eq!(c.rating(), shared.lock().unwrap().clips[i].rating());
        println!(
            "clip {i} speech_primary={} marks={:?} support={:?} total={}",
            r.from_speech,
            r.marks,
            r.other_marks,
            c.rating()
        );
        distinct.insert(c.rating());
    }
    assert!(distinct.len() >= 3, "{distinct:?}");
}

#[test]
#[ignore = "Uses a local test instance of Ollama and a scratch FC_PROFILE_DIR"]
fn local_clip_rating_inference() {
    use std::{
        sync::{Arc, Mutex, atomic::AtomicBool},
        time::Instant,
    };
    let root = std::path::PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated test profile"));
    assert_eq!(root, crate::store::app_dir());
    assert!(
        root.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("test-rating-")
    );
    std::fs::create_dir_all(&root).unwrap();
    let dir = crate::live::SessionDir::new("test-rating").unwrap();
    let path = dir.0.join("bars.mp4");
    let file = path.to_str().unwrap();
    let stop = AtomicBool::new(false);
    assert!(crate::ff::ok(&crate::ff::run(&[
        "-f",
        "lavfi",
        "-i",
        "testsrc2=s=640x360:r=20",
        "-t",
        "10",
        "-threads",
        "2",
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        file
    ])));
    let clip = Clip {
        id: "fixture".into(),
        source: "Запись стрима".into(),
        files: vec![file.to_owned()],
        duration: 10.,
        score: 92,
        ..Default::default()
    };
    let (mut sample, stamp) = media::take(&clip, &stop).unwrap();
    assert!(stamp.still_owned().unwrap());
    assert_eq!(sample.count, 9);
    use image::GenericImageView;
    assert_eq!(
        image::load_from_memory(&sample.jpeg).unwrap().dimensions(),
        (868, 490)
    );
    let local = ollama::Local(
        std::env::var("FC_TEST_RATING_PORT")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(21491),
    );
    // A scratch profile can also carry the verified pack. Keep its temporary
    // loopback host alive through the async queue, as the application does.
    let session = portable::Session::open(local, &stop).unwrap();
    let local = session.model;
    local.ready().unwrap();
    let t = Instant::now();
    let base = local.review(&sample, true, &stop).unwrap();
    println!(
        "video {:?} {:?} {} {}",
        t.elapsed(),
        base.marks,
        base.points(),
        base.evidence
    );
    let talk = [
        ("noise", "ААААА! УУУУУУ! АААААААА!"),
        (
            "setup",
            "Так, сейчас проверю настройки. Ну вот включил, раз, два, раз, два. Нормально слышно? Ща, ща. Ну да. Еще пару минут и начинаем.",
        ),
        (
            "joke",
            "Слушай, как ты проснулся на работу так рано? А я и не ложился. Вот, поставил будильник, чтобы знать, когда начинать паниковать.",
        ),
        (
            "win",
            "До финиша две секунды, у меня вообще нет бензина. Стойте, он меня сзади толкает! Первое место! Меня соперник сам через финиш протолкнул!",
        ),
    ];
    let mut scores = Vec::new();
    for (label, words) in talk {
        sample.spoken = words.to_owned();
        let t = Instant::now();
        let result = local.review(&sample, true, &stop).unwrap();
        let score = result.points();
        println!(
            "{} {:?} {:?} {} {}",
            label,
            t.elapsed(),
            result.marks,
            score,
            result.evidence
        );
        scores.push(score);
    }
    let mut cfg = Config::default();
    cfg.neural_enabled = true;
    cfg.rate_clips = true;
    cfg.gpu_encode = true;
    let shared = Arc::new(Mutex::new(crate::store::Store {
        cfg,
        clips: vec![clip],
    }));
    let q = Queue::default();
    assert_eq!(
        q.submit_to(&shared, vec!["fixture".into(), "fixture".into()], local),
        1
    );
    let start = Instant::now();
    while q.snapshot().running && start.elapsed().as_secs() < 240 {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let s = q.snapshot();
    assert_eq!(s.done, 1, "{}", s.message);
    let saved: Vec<Clip> = serde_json::from_slice(&std::fs::read(root.join("clips.json")).unwrap()).unwrap();
    assert!(saved[0].neural_review.is_some());
    assert_eq!(saved[0].score, 92);
    assert!(saved[0].rating() < 35);
    assert!(
        scores[0] < 35 && scores[1] < 55 && scores[2] > scores[0] + 25 && scores[3] > scores[1] + 20,
        "{scores:?}"
    );
}
