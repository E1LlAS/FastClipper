//! Optional local QA for annotated reaction sounds, not a threshold calibration test.
//! Produce evidence, never turn unlabelled audio into a correctness assertion.
use super::{Events, Signals, Weights, track::Layers, track::Track, yamnet};
use crate::{score, store};
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

#[test]
#[ignore = "requires an isolated FC_TEST_REACTIONS folder, annotated local audio and Windows ML"]
fn reaction_audio_fixture() {
    let dir = PathBuf::from(std::env::var_os("FC_TEST_REACTIONS").unwrap())
        .canonicalize()
        .unwrap();
    let isolated = dir.join("profile").canonicalize().unwrap();
    assert!(std::env::var_os("FC_TEST").is_some());
    assert_eq!(store::app_dir().canonicalize().unwrap(), isolated);
    assert!(
        yamnet::path()
            .canonicalize()
            .unwrap()
            .starts_with(&isolated)
    );
    let input = PathBuf::from(std::env::var_os("FC_TEST_REACTIONS").unwrap()).join("examples.wav");
    assert!(input.canonicalize().unwrap().starts_with(&dir));
    let mut model = yamnet::Model::open().unwrap();
    let (levels, events) = model
        .scan(input.to_str().unwrap(), &AtomicBool::new(false), &|t| {
            if t % 300 == 0 {
                eprintln!("Scanned {t} s");
            }
        })
        .unwrap();
    // Twelve seconds returns to the same phase of the 480 ms hop. Thus each
    // case has precisely the same sampling grid and both sides of the event.
    const STEP: usize = 12;
    assert!(!levels.is_empty() && levels.len() % STEP == 0);
    assert_eq!(events.len(), levels.len());
    let w = Weights {
        neural: true,
        ..Default::default()
    };
    let continuous = Track::build(levels.len(), &levels, &events, None);
    let mut out = vec![];
    for (i, (db, ev)) in levels
        .chunks_exact(STEP)
        .zip(events.chunks_exact(STEP))
        .enumerate()
    {
        // Repeat measured ambient-only sections, not other reactions, to
        // supply the normalizer with the same length of quiet history.
        let mut ambient: Vec<f64> = db[..2]
            .iter()
            .chain(&db[10..])
            .copied()
            .cycle()
            .take(60)
            .collect();
        let mut local = vec![Events::default(); 60];
        ambient[24..36].copy_from_slice(db);
        local[24..36].copy_from_slice(ev);
        let track = Track::build(60, &ambient, &local, None);
        let rank = |with_network: bool| {
            score::rank_recording(
                60,
                None,
                None,
                Some(&ambient),
                3,
                45,
                10,
                (10, 10, true),
                true,
                with_network.then_some((&track, &w)),
            )
            .into_iter()
            .map(|(value, time, reason, _)| (value, time as i32 - 24, reason))
            .collect::<Vec<_>>()
        };
        let mut row = vec![];
        for j in 0..STEP {
            let at = i * STEP + j;
            let single = Signals {
                events: ev[j],
                ..Default::default()
            };
            let live = single.rate(&w);
            let point = track.points[24 + j];
            let signals = point.signals(Layers::default());
            let audience = |ratio, users, reactions| {
                Signals {
                    ratio,
                    users,
                    reactions,
                    ..signals
                }
                .rate(&w)
            };
            let recorded = track.recorded(24 + j);
            assert!(levels[at].is_finite());
            row.push(json!({
                "rms": db[j], "rise": point.db, "events": ev[j], "live": live,
                "reaction": ev[j].clear_reaction(), "default_trigger": ev[j].clear_reaction() && live >= 45,
                "point": signals.rate(&w), "small": audience(3., 3, 0.6), "big": audience(3., 30, 0.6),
                "flat": audience(1., 30, 0.), "recorded": recorded.rate(&w),
                "continuous": continuous.recorded(at).rate(&w),
            }));
        }
        out.push(
            json!({"index": i, "rows": row, "rank": rank(true), "without_network": rank(false)}),
        );
    }
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dir.join("evidence.json"))
        .unwrap();
    serde_json::to_writer(file, &json!({"backend": model.device(), "output": out})).unwrap();
    eprintln!(
        "{} cases, {} seconds, {}",
        out.len(),
        levels.len(),
        model.device()
    );
}
