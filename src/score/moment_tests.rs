use super::*;

fn peaks(moments: &[(i32, usize, String)]) -> Vec<usize> {
    let mut seconds: Vec<_> = moments.iter().map(|m| m.1).collect();
    seconds.sort_unstable();
    seconds
}

#[test]
fn recording_separates_a_clear_reaction_from_a_nearby_blast() {
    use crate::moments::{Events, Signals};
    let weights = Weights {
        neural: true,
        ..Default::default()
    };
    let vocal = Events {
        laugh: 60,
        ..Default::default()
    };
    let blast = Events {
        effects: 95,
        ..Default::default()
    };
    let floor = Signals {
        events: vocal,
        ..Default::default()
    }
    .rate(&weights);
    let mut ev = vec![Events::default(); 60];
    ev[24] = vocal;
    ev[25] = blast;
    let rank = |ev: &[Events], w: &Weights| {
        let track = Track::build(60, &[], ev, None);
        rank_recording(
            60,
            Chat::Messages {
                counts: None,
                reactions: None,
            },
            None,
            SelectionPolicy::new(3, 45, 10, (10, 10, true)),
            Some((&track, w)),
        )
    };
    let picked = rank(&ev, &weights);
    assert_eq!(picked.len(), 1);
    assert_eq!((picked[0].0, picked[0].1), (floor, 24));
    assert!(picked[0].2.contains("смех"));
    assert!(!picked[0].2.contains("эффекты"));
    assert!(rank(&ev, &Weights { vocal: 0, ..weights }).is_empty());
    ev[24].merge(blast);
    assert!(
        rank(&ev, &weights).is_empty(),
        "mixed and ambiguous at the same second"
    );
    ev[24] = blast;
    assert!(rank(&ev, &weights).is_empty());
}

#[test]
fn an_isolated_breath_by_a_game_sound_cannot_borrow_a_voice() {
    let mut track = Track::build(60, &[], &[], None);
    track.points[19].events.speech = 70;
    track.points[20].events.gasp = 27;
    track.points[21].events.effects = 48;
    assert_eq!(track.recorded(20).events.gasp, 0);
    assert_eq!(track.points[20].events.gasp, 27);
    track.points[20].events.speech = 50;
    assert_eq!(track.recorded(20).events.gasp, 27);
    track.points[20].events.speech = 0;
    track.points[21].events.gasp = 24;
    assert_eq!(track.recorded(20).events.gasp, 27);
    track.points[21].events.gasp = 0;
    track.points[20].events.gasp = 65;
    assert_eq!(track.recorded(20).events.gasp, 65);
}

#[test]
fn speech_and_laughter_must_coincide_for_a_quiet_laugh_to_gain_support() {
    use crate::moments::Events;
    let weights = Weights {
        neural: true,
        ..Default::default()
    };
    let mut track = Track::build(60, &[], &[], None);
    track.points[20].events = Events {
        laugh: 22,
        speech: 95,
        ..Default::default()
    };
    track.points[20].db = 20.;
    track.points[21].events.noise = 90;
    let has_peak = |track: &Track, w: &Weights| {
        let mut candidates = Vec::new();
        extra_peaks(&mut candidates, track, w, 45);
        candidates
            .iter()
            .any(|c| c.second == 20 && c.why.contains("смех"))
    };
    assert!(has_peak(&track, &weights));
    assert!(!has_peak(&track, &Weights { vocal: 0, ..weights }));
    assert!(!has_peak(
        &track,
        &Weights {
            neural: false,
            ..weights
        }
    ));
    track.points[20].events.effects = 70;
    assert!(!has_peak(&track, &weights));
    track.points[20].events.effects = 0;
    track.points[20].events.speech = 0;
    track.points[21].events.speech = 95;
    assert!(!has_peak(&track, &weights));
}

#[test]
fn viewer_popularity_is_bounded_even_on_a_viral_clip() {
    let rank = |views, age, lv: &[f64]| score_ready_clip(views, age, 30., "Пример", "Эфир", lv);
    let (quiet, why) = rank(u64::MAX, 0., &[]);
    assert_eq!(quiet, 50); // 25 + 10 + length and title; never “Огонь” from views alone.
    assert_eq!(rank(0, 0., &[]).0, 15);
    assert!(why.contains("25 из 25") && why.contains("10 из 10"));
    assert!(rank(500, 1., &[]).0 > rank(500, 500., &[]).0);
    let mut lv = [-38.; 30];
    lv[8..14].fill(-19.);
    assert!(rank(10, 4., &lv).0 > quiet);
    let (score, why) = rank(u64::MAX, 0., &lv);
    assert_eq!(score, 100);
    assert!(weak_points(&why).is_empty());
    for v in [0, 100, 1_000, 1_000_000] {
        let (total, why) = rank(v, 12., &lv);
        let shown: i32 = why
            .split("; ")
            .map(|s| {
                s.rsplit_once(": ")
                    .unwrap()
                    .1
                    .split_once(" из ")
                    .unwrap()
                    .0
                    .parse::<i32>()
                    .unwrap()
            })
            .sum();
        assert_eq!(total, shown);
    }
}

#[test]
fn viewer_sound_needs_audible_consecutive_samples() {
    let mut lv = [-40.; 30];
    for n in 0..=6 {
        lv[10..10 + n].fill(-20.);
        let (rise, pts, len) = viewer_audio_evidence(&lv);
        assert_eq!(rise, if n >= 2 { 20. } else { 0. });
        assert_eq!(pts, 5 * n.saturating_sub(2) as i32);
        assert_eq!(len, if n >= 3 { n } else { 0 });
    }
    lv[12] = f64::NAN;
    assert_eq!(viewer_audio_evidence(&lv), (20., 5, 3));
    assert_eq!(viewer_audio_evidence(&[-30.; 20]), (0., 0, 0));
    let mut low = [-65.; 30];
    low[8..14].fill(-48.);
    assert_eq!(viewer_audio_evidence(&low), (0., 0, 0));
}

#[test]
fn quiet_chat_highlight_beats_loud_background() {
    let quiet = score_moment(6., 0.9, 0., true, true).0;
    assert_eq!(quiet, score_moment(6., 0.9, 0., true, false).0);
    assert!(quiet >= 75 && quiet > score_moment(1., 0., 40., true, true).0);
    assert!(score_moment(1., 0., 40., false, true).0 <= 65);
    let mut audio = [-40.; 120];
    audio[12..17].copy_from_slice(&[-20., -14., -10., -16., -22.]);
    let mut chat = [0; 120];
    chat[70] = 25;
    let found = find_vod_moments(
        120,
        Some(&chat),
        Some(&chat),
        Some(&audio),
        SelectionPolicy::new(3, 45, 1, (8, 8, false)),
    );
    assert_eq!(found[0].1, 70);
}

#[test]
fn vod_rejects_six_isolated_25_db_spikes_even_with_inactive_chat() {
    let mut audio = [-50.0; 180];
    for t in [10, 36, 62, 88, 114, 140] {
        audio[t] = -25.0;
    }
    let mut chat = [0; 180];
    chat[1] = 1;
    for counts in [None, Some(&chat[..])] {
        assert!(
            find_moments(
                180,
                counts,
                None,
                Some(&audio),
                SelectionPolicy::new(3, 0, 6, (10, 15, false))
            )
            .is_empty()
        );
    }
    let yt = find_youtube_moments(
        180,
        Some(&chat),
        Some(&audio),
        SelectionPolicy::new(3, 45, 6, (10, 15, false)),
    );
    assert!(yt.is_empty());
    assert_eq!(score_moment(0., 0., 14., true, true).0, 43);
    assert_eq!(score_moment(0., 0., 14., true, false).0, 0);
    assert_eq!(score_moment(6., 1., 18., true, true).0, 100);
}

#[test]
fn annotation_distinguishes_actual_audio_only_wins_from_mixed_scores() {
    let (_, audio_alone) = score_moment(0.0, 0.0, 11.0, false, true);
    let (_, audio_wins) = score_moment(2.0, 0.0, 25.0, true, true);
    let (_, mixed) = score_moment(6.0, 1.0, 18.0, true, true);
    let (_, chat_only) = score_moment(6.0, 1.0, 18.0, true, false);
    let (_, rounded_zero_chat) = score_signals(1.51, 0.0, 11.0, true, true, false);
    let (_, no_points) = score_moment(0.0, 0.0, 0.0, false, true);
    for why in [&audio_alone, &audio_wins] {
        assert!(why.starts_with(AUDIO_ONLY_EXPLANATION));
        assert!(
            sound_only_details(why)
                .unwrap()
                .starts_with(if why == &audio_alone {
                    "чат недоступен"
                } else {
                    "звук"
                })
        );
    }
    for why in [mixed, chat_only, rounded_zero_chat, no_points] {
        assert!(sound_only_details(&why).is_none(), "{why}");
    }
    let voice = format!("Голосовая команда «погнали». {audio_wins}");
    let explanation = sound_only_details(&voice).unwrap();
    assert!(explanation.starts_with("Голосовая команда «погнали». звук"));
    assert!(!explanation.contains(AUDIO_ONLY_EXPLANATION));
}

#[test]
fn saved_reasons_are_recognized_only_when_audio_unambiguously_won() {
    let legacy = "звук громче обычного на 25 дБ: 85 из 85; вместе с чатом: 25 из 100. Взята большая оценка";
    assert_eq!(sound_only_details(legacy).as_deref(), Some(legacy));
    let legacy_no_chat = "чат недоступен; звук громче обычного на 11 дБ: 89 из 100";
    assert_eq!(
        sound_only_details(legacy_no_chat).as_deref(),
        Some(legacy_no_chat)
    );
    let recent_vod = "за звук: 63 из 74; 7 заметных секунд в окне 7 с, перепад 27 дБ";
    assert_eq!(sound_only_details(recent_vod).as_deref(), Some(recent_vod));
    assert!(sound_only_details("за звук: 63 из 74; 2 заметных секунд в окне 7 с, перепад 27 дБ").is_none());
    let mixed = "чат ускорился в 1.5 раза: 0 из 40; реакции в чате 15%: 0 из 20; звук громче обычного на 11 дБ: 13 из 25; чат и звук совпали: 0 из 15";
    assert!(sound_only_details(mixed).is_none());
    assert!(sound_only_details("просмотры 100: 10 из 40; перепад громкости 12 дБ: 15 из 20").is_none());
}

#[test]
fn supported_vod_sound_survives_without_chat_and_checks_the_cut() {
    let mut audio = [-46.0; 80];
    audio[30..35].copy_from_slice(&[-28., -22., -16., -25., -31.]);
    let found = find_vod_moments(
        80,
        None,
        None,
        Some(&audio),
        SelectionPolicy::new(3, 45, 6, (8, 8, false)),
    );
    assert_eq!(found.len(), 1);
    let (score, sec, why, check) = &found[0];
    assert!((45..75).contains(score) && *sec == 32);
    assert!(sound_only_details(why).unwrap().contains("из 65"));
    let check = check.unwrap();
    assert!(check.matches(&audio[28..37]));
    assert!(!check.matches(&[-90.0; 9]));
    assert!(!check.matches(&[-90., -90., -12., -90., f64::NAN]));
    assert!(!check.matches(&[-50.; 9])); // no peak comparable to the source
    let mut wrong_cut = [-46.; 9]; // same room tone, one equally loud chirp
    wrong_cut[4] = -16.;
    assert!(!check.matches(&wrong_cut));
    let mut chat = [0; 80];
    chat[35] = 24;
    let agreed = find_vod_moments(
        80,
        Some(&chat),
        Some(&chat),
        Some(&audio),
        SelectionPolicy::new(3, 75, 6, (8, 8, false)),
    );
    assert_eq!(agreed.len(), 1);
    assert!(agreed[0].3.is_none() && agreed[0].0 >= 75);
    assert!(sound_only_details(&agreed[0].2).is_none());
}

#[test]
fn short_movie_includes_the_first_and_last_audio_samples() {
    let audio = [-7.0, -38.0, -40.0, -4.0];
    let result = find_movie_moments(4, &[], &audio, SelectionPolicy::new(3, 60, 10, (0, 1, false)));
    assert_eq!(peaks(&result), [0, 3]);
    assert!(find_movie_moments(4, &[], &audio, SelectionPolicy::new(3, 101, 10, (0, 1, false))).is_empty());
}

#[test]
fn last_second_alone_is_not_enough_evidence_in_a_short_vod() {
    let audio = [-38.0, -33.0, -37.0, -8.0];
    let none = find_moments(
        4,
        None,
        None,
        Some(&audio),
        SelectionPolicy::new(3, 85, 10, (0, 1, false)),
    );
    let zeros = find_moments(
        4,
        Some(&[0; 4]),
        Some(&[0; 4]),
        Some(&audio),
        SelectionPolicy::new(3, 85, 10, (0, 1, false)),
    );
    assert!(none.is_empty());
    assert_eq!(zeros, none);
    assert!(
        find_moments(
            4,
            None,
            None,
            Some(&audio),
            SelectionPolicy::new(3, 101, 10, (0, 1, false))
        )
        .is_empty()
    );
}

#[test]
fn chat_only_localizes_the_actual_burst() {
    let mut chat = vec![0; 37];
    chat[4] = 24;
    chat[25] = 50;
    assert_eq!(
        peaks(&find_moments(
            37,
            Some(&chat),
            Some(&chat),
            None,
            SelectionPolicy::new(3, 50, 10, (1, 2, false))
        )),
        [4, 25]
    );
    let steady_chat = [20; 13];
    assert!(
        find_moments(
            13,
            Some(&steady_chat),
            None,
            None,
            SelectionPolicy::new(5, 0, 10, (0, 1, false))
        )
        .is_empty()
    );
}

#[test]
fn chat_can_confirm_an_earlier_audio_peak_without_an_arbitrary_offset() {
    let mut audio = vec![-39.0; 36];
    audio[12] = -3.0;
    let mut chat = vec![0; 36];
    chat[16] = 23;
    let result = find_moments(
        36,
        Some(&chat),
        Some(&chat),
        Some(&audio),
        SelectionPolicy::new(3, 70, 10, (0, 1, false)),
    );
    assert_eq!(peaks(&result), [12]);
}

#[test]
fn requires_a_transient_instead_of_silence_or_sustained_noise() {
    let mut audio = vec![-38.0; 75];
    audio[25..43].fill(-8.0);
    audio[60] = -5.0;
    assert_eq!(
        peaks(&find_movie_moments(
            75,
            &[],
            &audio,
            SelectionPolicy::new(5, 30, 10, (0, 1, false))
        )),
        [60]
    );
    assert!(
        find_moments(
            75,
            None,
            None,
            Some(&audio),
            SelectionPolicy::new(5, 30, 10, (0, 1, false))
        )
        .is_empty()
    );
    let silence = [-90.0, f64::NAN, f64::NEG_INFINITY, -92.0];
    assert!(find_movie_moments(4, &[], &silence, SelectionPolicy::new(5, 0, 10, (0, 1, false))).is_empty());
    assert!(
        find_moments(
            4,
            None,
            None,
            Some(&silence),
            SelectionPolicy::new(5, 0, 10, (0, 1, false))
        )
        .is_empty()
    );
}

#[test]
fn respects_requested_count_and_uses_actual_clip_overlap() {
    let len = 42;
    let mut audio = vec![-40.0; len];
    for (t, db) in [(2, -3.0), (9, -9.0), (18, -7.0), (23, -10.0), (35, -12.0)] {
        audio[t - 1] = db - 7.;
        audio[t] = db;
        audio[t + 1] = db - 9.;
    }
    let finders: [&dyn Fn(usize, (u64, u64, bool)) -> Vec<(i32, usize, String)>; 2] = [
        &|count, margins| find_movie_moments(len, &[], &audio, SelectionPolicy::new(4, 30, count, margins)),
        &|count, margins| {
            find_moments(
                len,
                None,
                None,
                Some(&audio),
                SelectionPolicy::new(4, 30, count, margins),
            )
        },
    ];
    for find in finders {
        assert_eq!(peaks(&find(10, (1, 1, false))), [2, 9, 18, 23, 35]);
        assert_eq!(peaks(&find(2, (1, 1, false))), [2, 18]);
        assert_eq!(peaks(&find(10, (4, 4, false))), [2, 18, 35]);
        assert!(find(0, (1, 1, false)).is_empty());
    }
}

#[test]
fn movie_can_locate_a_burst_of_edits_without_audio() {
    let mut cuts = [0; 24];
    cuts[11] = 2;
    cuts[12] = 3;
    cuts[13] = 2;
    assert_eq!(
        peaks(&find_movie_moments(
            24,
            &cuts,
            &[],
            SelectionPolicy::new(2, 60, 10, (0, 1, false))
        )),
        [12]
    );
}
#[test]
fn context_extension_participates_in_overlap_detection() {
    let mut audio = [-35.0; 80];
    audio[19..22].copy_from_slice(&[-12., -4., -13.]);
    audio[23] = -90.0;
    audio[29..32].copy_from_slice(&[-17., -8., -18.]);
    let finders: [&dyn Fn(bool) -> Vec<(i32, usize, String)>; 2] = [
        &|context| find_movie_moments(80, &[], &audio, SelectionPolicy::new(3, 40, 10, (3, 5, context))),
        &|context| {
            find_moments(
                80,
                None,
                None,
                Some(&audio),
                SelectionPolicy::new(3, 40, 10, (3, 5, context)),
            )
        },
    ];
    for find in finders {
        assert_eq!(peaks(&find(false)), [20, 30]);
        assert_eq!(peaks(&find(true)), [20]);
    }
}
#[test]
fn pre_only_window_keeps_the_event() {
    assert_eq!(context_bounds(None, 7, 3, 0, 8, 10, false), (4, 4));
}
