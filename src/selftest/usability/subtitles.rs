//! Exercise the public editor and its actual controls in the isolated QA profile.
use super::S;
pub(super) const PLAN: &[S] = &[
    S::Wait(0.75),
    S::Do(|a, _, _| a.test_preferences(1)),
    S::Wait(0.85),
    S::Shot("account"),
    S::Do(|a, _, _| a.test_scroll(380.)),
    S::Wait(0.54),
    S::Shot("speech"),
    S::Tracked("ux-whisper", None),
    S::Wait(0.08),
    S::Tracked("ux-whisper", Some(true)),
    S::Tracked("ux-whisper", Some(false)),
    S::Wait(0.65),
    S::Shot("install"),
    S::Tracked("ux-cancel", Some(true)),
    S::Tracked("ux-cancel", Some(false)),
    S::Wait(0.52),
    S::Shot("dismissed"),
    S::Do(|a, _, _| {
        let file =
            std::path::PathBuf::from(std::env::var_os("FC_TEST").unwrap()).join("fixture.mp4");
        assert!(file.is_file());
        let clip = crate::store::Clip {
            id: "subtitles-local-qa".into(),
            src: file.to_string_lossy().into_owned(),
            title: "Golden hour".into(),
            ..Default::default()
        };
        a.open_editor(Some(clip), a.now());
    }),
    S::Wait(1.0),
    S::WaitEditor,
    S::Do(|a, _, _| a.editor.test_translation_setup()),
    S::Wait(0.86),
    S::WaitEditor,
    S::Shot("source"),
    S::Tracked("ux-translate", Some(true)),
    S::Tracked("ux-translate", Some(false)),
    S::Wait(0.35),
    S::WaitFrame(|a| a.editor.test_done_checking_translator()),
    S::Wait(0.5),
    S::Shot("language"),
    S::Do(|a, _, log| {
        log.push(a.editor.test_translation_status());
        a.editor.test_bilingual_mode();
    }),
    S::Wait(0.45),
    S::Shot("bilingual"),
    S::Tracked("ux-translate-start", Some(true)),
    S::Tracked("ux-translate-start", Some(false)),
    S::Wait(0.32),
    S::Shot("progress"),
    S::WaitTranslation,
    S::Wait(0.66),
    S::Shot("result"),
    S::Do(|a, _, log| {
        log.push(a.editor.test_translation_status());
        a.editor.test_translation_result(false);
    }),
    S::Wait(0.6),
    S::Shot("translated"),
    S::Do(|a, _, log| {
        log.push(a.editor.test_translation_status());
        a.editor.test_translation_result(true);
    }),
    S::Wait(0.6),
    S::Shot("original"),
    S::Do(|a, _, log| log.push(a.editor.test_translation_status())),
];
