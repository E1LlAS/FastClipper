use super::*;
use crate::store::{Clip, Config};
use serde_json::json;

fn verdict(marks: [u8; 5]) -> serde_json::Value {
    json!({"evidence":"Игрок закрыл дверь и случайно запер сам себя.","basis":"visual",
        "event":marks[0],"payoff":marks[1],"context":marks[2],"ending":marks[3],"pace":marks[4]})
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
    c.neural_review = Some(Review::parse(&verdict([0, 1, 2, 1, 3]).to_string(), false, 9).unwrap());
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
    for value in [json!(-1), json!(5), json!("4"), json!(3.5), json!(null)] {
        v["event"] = value;
        assert!(Review::parse(&v.to_string(), false, 9).is_err());
    }
    v = verdict([4; 5]);
    v["basis"] = json!("speech");
    assert!(Review::parse(&v.to_string(), false, 9).is_err());
    assert!(Review::parse(&v.to_string(), true, 9).is_ok());
    v["basis"] = json!("insufficient");
    assert!(Review::parse(&v.to_string(), true, 9).is_err());
    v["basis"] = json!("visual");
    v["evidence"] = json!("  ");
    assert!(Review::parse(&v.to_string(), false, 9).is_err());
    let c: Clip =
        serde_json::from_value(json!({"score":37,"neural_review":{"event":"x"}})).unwrap();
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
        ollama::tags(
            r#"{"models":[{"model":"qwen3-vl:2b-instruct-cloud"},{"name":"qwen3-vl:8b"}]}"#
        ),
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
    assert!(
        ollama::request(&img, true)["options"]
            .get("num_gpu")
            .is_none()
    );
    assert_eq!(body["images"][0], "AAEC");
    assert_eq!(body["model"], "qwen3-vl:2b-instruct");
    assert_eq!(body["stream"], false);
    assert_eq!(body["format"]["additionalProperties"], false);
    assert!(body.get("tools").is_none());
}
#[test]
fn tone_and_fame_do_not_leak_into_the_model_review() {
    let high = Review::parse(&verdict([4, 4, 3, 4, 3]).to_string(), true, 9).unwrap();
    let low = Review::parse(&verdict([1, 0, 3, 3, 2]).to_string(), true, 9).unwrap();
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
    let mut talk = Review::parse(&verdict([4; 5]).to_string(), true, 9).unwrap();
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
        assert!(rubric::points(r.marks).unwrap() < 35, "{text}");
        assert_eq!(better(Some(scene.clone()), Some(r)).unwrap().marks, [4; 5]);
    }
    guard("Вот сейчас ты увидишь как я…", &mut talk);
    assert!(rubric::points(talk.marks).unwrap() < 65);
}
#[test]
fn unremarkable_video_does_not_veto_a_quiet_punchline() {
    let mut speech = Review::parse(&verdict([3, 4, 4, 4, 4]).to_string(), true, 9).unwrap();
    speech::guard(
        "Самый пунктуальный человек на работе — охранник. Он там живёт.",
        &mut speech,
    );
    let visual = Review::parse(&verdict([0, 0, 2, 2, 1]).to_string(), false, 9).unwrap();
    let combined = better(Some(visual), Some(speech)).unwrap();
    assert!(combined.speech && combined.from_speech);
    assert!(rubric::points(combined.marks).unwrap() >= 80);
    assert!(better(None, None).is_none());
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

#[test]
#[ignore = "Uses a local test instance of Ollama and a scratch FC_PROFILE_DIR"]
fn local_clip_rating_inference() {
    use std::{
        sync::{Arc, Mutex, atomic::AtomicBool},
        time::Instant,
    };
    let root = std::path::PathBuf::from(
        std::env::var_os("FC_PROFILE_DIR").expect("isolated test profile"),
    );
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
    let local = ollama::Local(21491);
    local.ready().unwrap();
    let t = Instant::now();
    let base = local.review(&sample, true, &stop).unwrap();
    println!(
        "video {:?} {:?} {} {}",
        t.elapsed(),
        base.marks,
        rubric::points(base.marks).unwrap(),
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
        let score = rubric::points(result.marks).unwrap();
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
    let saved: Vec<Clip> =
        serde_json::from_slice(&std::fs::read(root.join("clips.json")).unwrap()).unwrap();
    assert!(saved[0].neural_review.is_some());
    assert_eq!(saved[0].score, 92);
    assert!(saved[0].rating() < 35);
    assert!(
        scores[0] < 35
            && scores[1] < 55
            && scores[2] > scores[0] + 25
            && scores[3] > scores[1] + 20,
        "{scores:?}"
    );
}
