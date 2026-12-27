//! Run explicitly on a disposable profile with a bundled Qwen installation
//! and two short local video samples. No network media or live library.
use super::*;

fn isolated() -> PathBuf {
    let dir = PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated profile"));
    assert!(dir.is_absolute() && dir == store::app_dir());
    assert!(
        dir.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("test-rating-")
    );
    assert!(std::env::var_os("FC_TEST").is_some() && ff::ffmpeg().is_some());
    assert!(dir.join("models/qwen3-vl-2b-instruct").is_dir());
    store::set_neural(true, true);
    dir
}

#[test]
#[ignore = "requires an isolated Qwen installation"]
fn recording_dialogue_native_judges_edges_with_speech_times() {
    let _ = isolated();
    let stop = AtomicBool::new(false);
    let model = Shortlist::open(&stop).unwrap();
    use crate::review::ClipEdge;
    let cases = [
        (
            "Так, чат, поехали.",
            "Он спрашивает, зачем я купил беговую дорожку.",
            "Чтобы вешать на неё одежду, конечно!",
            ClipEdge::End,
        ),
        (
            "Как ты умудрился встать на работу в шесть утра?",
            "А я и не ложился!",
            "Сейчас открою новую карту.",
            ClipEdge::Start,
        ),
        (
            "Нам осталось десять очков.",
            "Соперник забил в свои ворота!",
            "Что-то хочется пиццы.",
            ClipEdge::Keep,
        ),
        (
            "Почему ты поставил будильник на пять утра?",
            "Чтобы выключить его и порадоваться, что ещё можно спать.",
            "Ладно, начну другую игру.",
            ClipEdge::Start,
        ),
        (
            "Ловите мой лайфхак.",
            "Я поставил будильник, чтобы проснуться на работу.",
            "А утром уволился, чтобы не вставать.",
            ClipEdge::End,
        ),
        (
            "Что в чате нового?",
            "Который час?",
            "Это реклама нового телефона, ссылка под стримом.",
            ClipEdge::Keep,
        ),
        (
            "Можешь открыть дверь?",
            "Смотрите, я сейчас покажу, как пройти без единой ошибки!",
            "И сразу упал в первую же яму.",
            ClipEdge::End,
        ),
        (
            "А что дальше?",
            "Всем привет, как дела?",
            "Нормально, спасибо.",
            ClipEdge::Keep,
        ),
    ];
    let mut matched = 0;
    let mut positive = [false; 2];
    for (i, (a, b, c, expected)) in cases.into_iter().enumerate() {
        let word = |t: f64, s: &str| crate::subs::Word {
            t0: t,
            t1: t + 1.5,
            text: s.into(),
            alignment: None,
        };
        let mut words = vec![word(3.2, a), word(6.5, b), word(11.25, c)];
        let ((start, end), _) = context::select(&mut words, (5, 10), (0, 15), |lines| {
            model.dialogue(lines, false, &stop)
        });
        let actual = match (start, end) {
            (3, 10) => ClipEdge::Start,
            (5, 13) => ClipEdge::End,
            (5, 10) => ClipEdge::Keep,
            other => panic!("invalid timestamps {other:?}"),
        };
        eprintln!("case {i} expected={expected:?} actual={actual:?} start={start} end={end}");
        if actual != ClipEdge::Keep {
            assert_eq!(expected, actual);
            positive[usize::from(actual == ClipEdge::End)] = true;
        }
        matched += usize::from(actual == expected);
    }
    assert_eq!(positive, [true, true]);
    assert!(matched >= 6);
}

#[test]
#[ignore = "requires two local MP4 fixtures and an isolated Qwen installation"]
fn recording_shortlist_native_saves_only_the_winner() {
    let dir = isolated();
    let samples = [dir.join("fixtures/a.mp4"), dir.join("fixtures/b.mp4")];
    let scratch = dir.join(format!("candidate-test-{:016x}", rand::random::<u64>()));
    let work = scratch.join("temporary");
    std::fs::create_dir(&scratch).unwrap();
    std::fs::create_dir(&work).unwrap();
    let cfg = store::Config {
        out_dir: scratch.to_string_lossy().into_owned(),
        neural_enabled: true,
        neural_cpu: true,
        smart_selection: true,
        context: false,
        vod_top: 1,
        pre: 3,
        post: 5,
        min_score: 1,
        rate_clips: false,
        speech_title: false,
        ..Default::default()
    };
    let (tx, rx) = crossbeam_channel::unbounded();
    let e = Engine::new(
        Arc::new(Mutex::new(store::Store {
            cfg: cfg.clone(),
            clips: vec![],
        })),
        tx,
    );
    let source = RecordingSource::FileOrUrl(samples[0].to_string_lossy().into_owned());
    let mut cp = Checkpoint::begin(&source, &cfg, None, None).unwrap();
    let target = scratch.join("winner.mp4");
    let mut copies = 0;
    let mut published = None;
    let result = Selection {
        e: &e,
        cfg: &cfg,
        work: &work,
        length: 16,
        levels: None,
        speech: None,
        track: None,
    }
    .save(
        &mut cp,
        |cap| {
            assert_eq!(cap, 5, "Qwen is not running");
            vec![(96, 3, "one".into(), None), (81, 11, "two".into(), None)]
        },
        |c, out| {
            let index = c.start as usize / 8;
            assert_eq!(c.len, 8);
            std::fs::copy(&samples[index], out).unwrap();
            copies += 1;
            Ok(out.to_owned())
        },
        |c, probe| {
            assert!(published.is_none());
            published = Some(c.event);
            std::fs::copy(probe, &target).unwrap();
            Ok(Clip {
                files: vec![target.to_string_lossy().into_owned()],
                duration: 8.,
                score: c.score,
                ..Default::default()
            })
        },
    );
    for evt in rx.try_iter() {
        if let Event::Log(t) = evt {
            eprintln!("{t}");
        }
    }
    assert_eq!(result.unwrap(), 1);
    let mut rows = cp
        .get::<Vec<Candidate>>("ranking", 0, 4 * 1024 * 1024)
        .unwrap();
    assert_eq!(rows.len(), 2);
    for c in &rows {
        eprintln!(
            "event={} primary={} model={:?}",
            c.event,
            c.score,
            c.review.as_ref().map(Review::points)
        );
    }
    assert!(rows.iter().all(|c| c.attempted && c.review.is_some()));
    rows.sort_by_key(|r| Reverse(order(r.score, r.review.as_ref())));
    assert_eq!(published, Some(rows[0].event));
    assert_eq!(copies, 2);
    assert_eq!(cp.count(), 1);
    assert_eq!(std::fs::read_dir(&work).unwrap().count(), 0);
    let clips = store::read_json::<Vec<Clip>>(&dir.join("clips.json")).unwrap();
    let clip = clips
        .iter()
        .find(|c| c.id == cp.clip_id(rows[0].event))
        .unwrap();
    assert_eq!(clip.neural_review, rows[0].review);
    assert_eq!(
        std::fs::read(&target).unwrap(),
        std::fs::read(&samples[rows[0].start as usize / 8]).unwrap()
    );
    assert!(samples.iter().all(|p| p.is_file()));
}
