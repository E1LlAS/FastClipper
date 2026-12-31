use super::*;

fn dialog(mode: usize) -> RecordingDlg {
    RecordingDlg {
        from_queue: false,
        pending: None,
        continuing: false,
        source: RecordingSource::YouTube("https://example.invalid/video".into()),
        title: "Тест".into(),
        duration: Some(574.),
        probe: None,
        voices: vec![],
        voice: 0,
        cfg: store::Config::default(),
        mode,
        seconds: 60,
        advanced: false,
        transfer: None,
    }
}

#[test]
fn analysis_voice_picker_is_local_multitrack_and_rejects_late_metadata() {
    let voices = crate::cinema::voices(
        "Stream #0:1: Audio: aac\n title : Игра\nStream #0:2: Audio: aac (default)\n title : Микрофон",
    );
    let mut d = dialog(3);
    d.probe = Some(8);
    d.recording_metadata(8, 24., voices.clone());
    assert_eq!(d.analysis_track(), None);
    d.source = RecordingSource::FileOrUrl("C:/QA/test.mkv".into());
    d.recording_metadata(7, 24., voices.clone());
    assert_eq!(d.analysis_track(), None);
    assert_eq!(d.probe, Some(8));
    d.recording_metadata(8, 0., voices.clone());
    assert_eq!(d.duration, Some(574.));
    assert_eq!(d.voices[1].label(1), "Микрофон");
    assert_eq!(d.analysis_track(), Some(1));
    d.mode = 0;
    d.voice = 0;
    d.recording_metadata(8, 24., voices.clone());
    assert_eq!(d.analysis_track(), Some(0));
    for default in [Some(0), Some(1), None] {
        for reverse in [true, false] {
            let mut pair = voices.clone();
            if reverse {
                pair.reverse();
            }
            for (i, v) in pair.iter_mut().enumerate() {
                v.default = default == Some(i);
            }
            d.probe = Some(9);
            d.recording_metadata(9, 24., pair);
            assert_eq!(d.analysis_track(), Some(default.unwrap_or(0)));
            d.voice = usize::from(!reverse);
            assert_eq!(d.voices[d.analysis_track().unwrap()].label(d.voice), "Микрофон");
        }
    }
    for n in [1, 0] {
        d.probe = Some(9);
        d.recording_metadata(9, 24., voices[..n].to_vec());
        assert_eq!(d.analysis_track(), None);
        assert!(d.probe.is_none());
    }
}

#[test]
fn recording_estimate_distinguishes_analysis_full_download_and_editor_cache() {
    let mut d = dialog(0);
    let remote = Transfer::Video {
        bytes: 287_000_000,
        duration: Some(574.),
    };
    let clips = d.transfer_message(remote);
    assert!(clips.contains("10 клипах по 20 с") && clips.contains("100 МБ"));
    assert!(clips.contains("звук ≈ 6 МБ при 80 кбит/с"));
    d.cfg.vod_top = 1;
    assert!(d.transfer_message(remote).contains("1 клипе по 20 с"));
    d.cfg.vod_top = 5;
    assert!(d.transfer_message(remote).contains("50 МБ"));
    d.cfg.pre = 20;
    assert!(d.transfer_message(remote).contains("75 МБ"));
    d.cfg.vod_top = 100;
    assert!(d.transfer_message(remote).contains("287 МБ"));
    assert!(!d.transfer_message(Transfer::Unknown).contains("вся запись"));
    let key = d.transfer_key().unwrap();
    d.mode = 1;
    assert_eq!(d.transfer_key(), Some(key));
    assert!(d.transfer_message(remote).contains("287 МБ"));
    assert!(d.transfer_message(Transfer::Unknown).contains("вся запись"));
    d.mode = 3;
    assert_ne!(d.transfer_key(), Some(key));
    assert!(d.transfer_message(Transfer::Cached).contains("заново не нужно"));
}

#[test]
fn recording_estimate_replaces_stale_quality_and_finishes_on_timeout() {
    use std::sync::atomic::Ordering;
    let mut d = dialog(1);
    let (old, old_tx) = TransferEstimate::channel(d.transfer_key().unwrap());
    let cancel = old.stop.clone();
    d.transfer = Some(old);
    d.cfg.quality = 480;
    let new_key = d.transfer_key().unwrap();
    assert_ne!(d.transfer.as_ref().unwrap().key, new_key);
    let (new, tx) = TransferEstimate::channel(new_key);
    d.transfer = Some(new);
    assert!(cancel.load(Ordering::Relaxed));
    assert!(old_tx.send(Transfer::Cached).is_err());
    let new = d.transfer.as_mut().unwrap();
    assert_eq!(new.poll(), None);
    let small = Transfer::Video {
        bytes: 68_000_000,
        duration: Some(574.),
    };
    tx.send(small).unwrap();
    assert_eq!(new.poll(), Some(small));
    assert!(d.transfer_message(small).contains("68 МБ"));
    let (mut delayed, _tx) = TransferEstimate::channel(new_key);
    delayed.since -= std::time::Duration::from_secs(13);
    assert_eq!(delayed.poll(), Some(Transfer::Unknown));
    assert!(delayed.stop.load(Ordering::Relaxed));
}

#[test]
fn recording_estimate_does_not_block_cutting_while_waiting() {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let palette = w::palette("dark");
    let show = |d: &mut RecordingDlg| {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(520., 80.))),
            ..Default::default()
        };
        let mut ready = false;
        ctx.run_ui(input, |ui| {
            ready = d.transfer_hint(ui, &palette);
            assert!(ui.min_rect().right() <= 521.);
        })
        .textures_delta
        .clear();
        ready
    };
    for mode in [0, 1, 3] {
        let mut d = dialog(mode);
        let (estimate, tx) = TransferEstimate::channel(d.transfer_key().unwrap());
        d.transfer = Some(estimate);
        assert_eq!(show(&mut d), mode != 3);
        tx.send(Transfer::Video {
            bytes: 287_000_000,
            duration: Some(574.),
        })
        .unwrap();
        assert!(show(&mut d));
    }
}

#[test]
fn recording_estimate_never_probes_local_files_or_confuses_analysis_sources() {
    let mut d = dialog(0);
    d.source = RecordingSource::FileOrUrl("C:/Видео/Запись.mp4".into());
    for mode in 0..=3 {
        d.mode = mode;
        d.request_transfer(&egui::Context::default());
        assert!(d.transfer.is_none());
    }
    d.mode = 0;
    d.source = RecordingSource::FileOrUrl("https://example.invalid/video".into());
    assert!(d.transfer_key().is_some());
    assert!(d.transfer_message(Transfer::Unknown).contains("низком качестве"));
    d.source = RecordingSource::Twitch("42".into());
    d.cfg.use_audio = false;
    assert!(d.transfer_message(Transfer::Unknown).contains("чат"));
    d.duration = None;
    let remote = Transfer::Video {
        bytes: 2_500_000_000,
        duration: Some(500.),
    };
    assert!(d.transfer_message(remote).contains("1 ГБ"));
    d.mode = 2;
    assert_eq!(d.transfer_key(), None);
}

#[test]
fn large_download_estimates_agree_with_the_live_counter() {
    for (language, text) in [
        (crate::i18n::Language::Ru, "4,25 ГБ"),
        (crate::i18n::Language::En, "4.25 GB"),
    ] {
        crate::i18n::set(language);
        assert_eq!(download_size(4_250_000_000), text);
        assert_eq!(crate::history::bytes(4_250_000_000), text);
        assert_eq!(crate::transfer::size(4_250_000_000), text);
    }
    crate::i18n::set(crate::i18n::Language::Ru);
}
