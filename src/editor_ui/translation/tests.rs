use super::*;

fn edit_with_text() -> EditorUi {
    let mut ed = super::super::censor_ui_tests::editor();
    ed.e.has_audio = false;
    ed.e.subs = ["Не сейчас.\nСпасибо.", "   ", "Осталось 2 минуты."]
        .into_iter()
        .enumerate()
        .map(|(i, s)| Phrase {
            t0: i as f64 + 0.125,
            t1: i as f64 + 0.95,
            text: s.into(),
            speaker: i as u8 + 1,
            translation: None,
        })
        .collect();
    ed.subtitle_query = "минуты".into();
    ed.commit_step();
    ed
}
fn pending(ed: &mut EditorUi) -> mpsc::Sender<Result<Vec<String>, String>> {
    let (sender, result) = mpsc::channel();
    ed.translation.target = 1;
    ed.translation.mode = CaptionMode::Both;
    ed.translation.job = Some(Job {
        plan: Plan::new(ed, "en", CaptionMode::Both),
        result,
        stop: Arc::new(AtomicBool::new(false)),
        done: Arc::new(AtomicUsize::new(0)),
        ready: Arc::new(AtomicBool::new(false)),
        checked: Arc::new(AtomicUsize::new(0)),
    });
    sender
}
fn pair() -> Vec<String> {
    vec!["Not now. Thank you.".into(), "2 minutes left.".into()]
}

#[test]
fn translation_flow_translates_every_cue_including_hidden_manual_text_in_one_undo() {
    let mut ed = edit_with_text();
    let before = ed.e.subs.clone();
    assert_eq!(ed.translation_count(), 2);
    let len = ed.undo.len();
    let send = pending(&mut ed);
    assert_eq!(
        ed.translation.job.as_ref().unwrap().plan.lines(),
        [before[0].text.clone(), before[2].text.clone()]
    );
    assert_eq!(ed.translation.job.as_ref().map(Job::progress), Some((0, 2)));
    assert!(matches!(ed.tray_task(), Some(crate::tray::Task::Subtitles)));
    send.send(Ok(pair())).unwrap();
    ed.poll_translation();
    assert!(ed.translation.job.is_none() && !ed.translation.error);
    assert_eq!(ed.e.caption_language, "en");
    assert_eq!(ed.e.caption_mode, CaptionMode::Both);
    assert!(ed.e.subs[1].translation.is_none());
    for (p, old) in ed.e.subs.iter().zip(&before) {
        assert_eq!(
            (p.t0, p.t1, p.speaker, &p.text),
            (old.t0, old.t1, old.speaker, &old.text)
        );
    }
    assert_eq!(
        ed.e.current_translation(&ed.e.subs[2]),
        Some("2 minutes left.")
    );
    assert_eq!(ed.undo.len(), len + 1);
    ed.undo_step();
    assert_eq!(ed.e.subs, before);
    assert_eq!(ed.e.caption_mode, CaptionMode::Original);
    ed.redo_step();
    assert_eq!(
        ed.e.current_translation(&ed.e.subs[0]),
        Some("Not now. Thank you.")
    );
}

#[test]
fn translation_flow_never_overwrites_a_new_clip_edits_or_partial_result() {
    for case in 0..8 {
        let mut ed = edit_with_text();
        let send = pending(&mut ed);
        let mut response = Ok(pair());
        match case {
            0 => ed.e.subs[0].text.push('!'),
            1 => ed.e.subs[2].t0 += 0.1,
            2 => {
                ed.clip = Some(Clip {
                    id: "other".into(),
                    ..Default::default()
                })
            }
            3 => response = Ok(vec!["first".into()]),
            4 => response = Ok(vec!["first".into(), "  ".into()]),
            5 => response = Err("offline".into()),
            6 => ed.e.path = "new-video".into(),
            _ => ed.e.caption_language = "uk".into(),
        }
        let current = ed.e.subs.clone();
        let len = ed.undo.len();
        send.send(response).unwrap();
        ed.poll_translation();
        assert_eq!(ed.e.subs, current, "{case}");
        assert_eq!(ed.e.caption_mode, CaptionMode::Original);
        assert!(
            ed.translation.job.is_none() && ed.translation.error,
            "{case}"
        );
        assert_eq!(ed.undo.len(), len);
    }
}

#[test]
fn translation_flow_cancel_disconnect_and_offline_mode_switch_do_not_start_inference() {
    let mut ed = edit_with_text();
    let send = pending(&mut ed);
    let stop = ed.translation.job.as_ref().unwrap().stop.clone();
    send.send(Ok(pair())).unwrap();
    ed.stop_translation();
    ed.poll_translation();
    assert!(stop.load(Ordering::Acquire));
    assert!(ed.e.subs.iter().all(|p| p.translation.is_none()));
    drop(pending(&mut ed));
    ed.poll_translation();
    assert!(ed.translation.job.is_none() && ed.translation.error);
    pending(&mut ed).send(Ok(pair())).unwrap();
    ed.poll_translation();
    let translated = ed.e.subs.clone();
    for mode in [
        CaptionMode::Original,
        CaptionMode::Translated,
        CaptionMode::Both,
    ] {
        ed.set_caption_mode(mode);
        assert_eq!(ed.e.caption_mode, mode);
        assert_eq!(ed.e.subs, translated);
        assert!(ed.translation.job.is_none());
    }
}

#[test]
fn translation_flow_retranslation_keeps_hand_edits_but_replaces_stale_lines() {
    let mut ed = edit_with_text();
    pending(&mut ed).send(Ok(pair())).unwrap();
    ed.poll_translation();
    ed.update_translation_text(0, "No thanks.".into());
    assert!(ed.e.subs[0].translation.as_ref().unwrap().manual);
    ed.e.subs[2].text = "Осталась минута.".into();
    let send = pending(&mut ed);
    assert_eq!(
        ed.translation.job.as_ref().unwrap().plan.lines(),
        ["Осталась минута."]
    );
    send.send(Ok(vec!["1 minute left.".into()])).unwrap();
    ed.poll_translation();
    assert_eq!(ed.e.current_translation(&ed.e.subs[0]), Some("No thanks."));
    assert_eq!(
        ed.e.current_translation(&ed.e.subs[2]),
        Some("1 minute left.")
    );
    assert_eq!(
        Plan::new(&ed, "uk", CaptionMode::Translated).lines().len(),
        2
    );
    ed.e.subs[0].text = "Не сегодня.".into();
    assert_eq!(ed.e.current_translation(&ed.e.subs[0]), None);
    assert!(
        Plan::new(&ed, "en", CaptionMode::Translated)
            .lines()
            .contains(&"Не сегодня.".into())
    );
}

#[test]
fn translation_replacement_import_warns_and_one_undo_restores_both_languages() {
    let mut ed = edit_with_text();
    pending(&mut ed).send(Ok(pair())).unwrap();
    ed.poll_translation();
    let before = ed.e.subs.clone();
    ed.translation.editing_translation = true;
    let message = ed
        .confirm_drop(file_drop::Target::Subtitles)
        .unwrap()
        .to_lowercase();
    assert!(
        message.contains("перевод") || message.contains("translat"),
        "{message}"
    );
    let other = vec![Phrase {
        t0: 1.,
        t1: 1.75,
        text: "new".into(),
        speaker: 0,
        translation: None,
    }];
    ed.apply_drop(file_drop::Payload::Captions(other.clone()), None);
    assert_eq!(ed.e.subs, other);
    assert!(ed.e.caption_language.is_empty());
    assert_eq!(ed.e.caption_mode, CaptionMode::Original);
    assert!(!ed.translation.editing_translation);
    ed.undo_step();
    assert_eq!(ed.e.subs, before);
    assert_eq!(ed.e.caption_mode, CaptionMode::Both);
    assert_eq!(ed.e.caption_language, "en");
}

#[test]
fn translation_replacement_rechunk_preserves_matching_cues_without_assigning_to_unrelated_lines() {
    let mut ed = edit_with_text();
    ed.e.path = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .to_string();
    ed.e.a = 0.;
    ed.e.b = 4.;
    ed.e.dur = 4.;
    ed.e.has_audio = true;
    ed.e.words = ["Привет", "всем"]
        .into_iter()
        .enumerate()
        .map(|(i, s)| subs::Word {
            t0: i as f64 * 0.5,
            t1: i as f64 * 0.5 + 0.45,
            text: s.into(),
            alignment: None,
        })
        .collect();
    ed.e.speech_origin = Some(SpeechOrigin::capture(&ed.e).unwrap());
    ed.sub_per = 0;
    ed.rechunk();
    assert_eq!(ed.e.subs.len(), 2);
    pending(&mut ed)
        .send(Ok(vec!["Hello".into(), "everyone".into()]))
        .unwrap();
    ed.poll_translation();
    ed.update_translation_text(0, "Hi".into());
    let saved = ed.e.subs.clone();
    assert!(saved[0].translation.as_ref().unwrap().manual);
    ed.rechunk_preserving_voices();
    assert_eq!(ed.e.subs, saved);
    ed.commit_step();
    ed.sub_per = 1;
    ed.rechunk_preserving_voices();
    assert_eq!(ed.e.subs.len(), 1);
    assert!(ed.e.subs[0].translation.is_none() && ed.e.caption_language.is_empty());
    assert_eq!(ed.e.caption_mode, CaptionMode::Original);
    ed.undo_step();
    assert_eq!(ed.e.subs, saved);
}

#[test]
fn translation_replacement_active_job_prevents_early_close_and_export() {
    let mut ed = edit_with_text();
    let _sender = pending(&mut ed);
    assert!(!ed.prepare_close());
    assert!(ed.export_request().is_none());
    assert!(ed.translating());
}

#[test]
fn translation_gaps_count_visible_and_stale_phrases_but_not_trimmed_export_frames() {
    let mut ed = edit_with_text();
    assert_eq!(ed.e.translation_gaps(), (0, None));
    pending(&mut ed).send(Ok(pair())).unwrap();
    ed.poll_translation();
    assert_eq!(ed.e.translation_gaps(), (0, None));
    ed.e.subs[2].text.push('!');
    assert_eq!(ed.e.translation_gaps(), (1, Some(2)));
    assert_eq!(ed.e.exported_translation_gaps(), 1);
    ed.e.b = 1.0;
    assert_eq!(ed.e.exported_translation_gaps(), 0);
    ed.update_translation_text(0, "".into());
    assert_eq!(ed.e.translation_gaps(), (2, Some(0)));
    assert_eq!(ed.e.exported_translation_gaps(), 1);
    ed.e.caption_mode = CaptionMode::Original;
    assert_eq!(ed.e.exported_translation_gaps(), 0);
    assert_eq!(ed.e.translation_gaps(), (0, None));
}

#[test]
fn translation_flow_overlong_cue_is_selected_by_real_index_before_inference() {
    let mut ed = edit_with_text();
    ed.translation.probe.state = crate::review::Availability::Ready;
    ed.e.subs[2].text = "я".repeat(crate::review::translate::MAX_CHARS + 1);
    ed.sub_sel = Some(0);
    ed.open_translation();
    let before = ed.e.subs.clone();
    assert!(!ed.start_translation());
    assert!(ed.translation.job.is_none() && ed.translation.error);
    assert_eq!(ed.sub_sel, Some(2));
    assert!(ed.translation.note.contains('3'));
    assert!(ed.subtitle_query.is_empty());
    assert_eq!(ed.e.subs, before);
}

#[test]
fn translation_flow_changed_text_stops_pending_work_without_waiting_for_server() {
    let mut ed = edit_with_text();
    let tx = pending(&mut ed);
    let cancel = ed.translation.job.as_ref().unwrap().stop.clone();
    ed.e.subs[0].text.push('!');
    ed.poll_translation();
    assert!(!ed.translating() && ed.translation.error);
    assert!(cancel.load(Ordering::Acquire));
    assert!(tx.send(Ok(pair())).is_err());
    assert!(ed.e.subs[0].text.ends_with('!'));
}

#[test]
fn translation_flow_refreshes_only_stale_lines_until_full_refresh_is_requested() {
    let mut ed = edit_with_text();
    pending(&mut ed).send(Ok(pair())).unwrap();
    ed.poll_translation();
    let before = ed.e.subs[0].clone();
    ed.e.subs[2].text = "Осталась минута.".into();
    let mode = CaptionMode::Both;
    assert_eq!(Plan::new(&ed, "en", mode).todo, [2]);
    assert_eq!(Plan::new(&ed, "uk", mode).todo, [0, 2]);
    ed.translation.refresh_all = true;
    assert_eq!(Plan::new(&ed, "en", mode).todo, [0, 2]);
    ed.translation.refresh_all = false;
    pending(&mut ed)
        .send(Ok(vec!["One minute to go.".into()]))
        .unwrap();
    ed.poll_translation();
    assert_eq!(ed.e.subs[0], before);
    assert_eq!(
        ed.e.current_translation(&ed.e.subs[2]),
        Some("One minute to go.")
    );
    ed.update_translation_text(0, "Hi".into());
    ed.translation.refresh_all = true;
    assert_eq!(Plan::new(&ed, "en", mode).todo, [2]);
    ed.open_translation();
    assert!(!ed.translation.refresh_all);
}

#[test]
fn translation_replacement_rebuild_prompts_only_before_losing_hand_edits() {
    let mut ed = edit_with_text();
    ed.e.path = std::env::current_exe()
        .unwrap()
        .to_string_lossy()
        .to_string();
    ed.e.has_audio = true;
    ed.e.words = ["Два", "слова"]
        .into_iter()
        .enumerate()
        .map(|(i, s)| subs::Word {
            t0: i as f64 * 0.4,
            t1: i as f64 * 0.4 + 0.37,
            text: s.into(),
            alignment: None,
        })
        .collect();
    ed.e.speech_origin = Some(SpeechOrigin::capture(&ed.e).unwrap());
    ed.sub_per = 0;
    ed.rechunk();
    pending(&mut ed)
        .send(Ok(vec!["Two".into(), "words".into()]))
        .unwrap();
    ed.poll_translation();
    ed.update_translation_text(0, "A couple".into());
    let saved = ed.e.subs.clone();
    ed.request_rebuild();
    assert_eq!(ed.translation.confirm_rebuild, None);
    assert_eq!(ed.e.subs, saved);
    ed.sub_per = 1;
    ed.request_rebuild();
    assert_eq!(ed.translation.confirm_rebuild, Some(1));
    assert_eq!(ed.e.subs, saved);
    ed.translation.confirm_rebuild = None;
    ed.e.subs[0].translation.as_mut().unwrap().manual = false;
    ed.request_rebuild();
    assert_eq!(ed.translation.confirm_rebuild, None);
    assert_eq!(ed.e.subs.len(), 1);
}
