//! Native input regression for an isolated FC_TEST profile. This uses the
//! regular import worker, hotkeys and undo history, without OS input hooks.
use super::{S, Test};
use Input::*;
use egui::{Event, Key, Modifiers, RawInput};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Debug)]
struct File(PathBuf);
impl egui::DroppedFile for File {
    fn path(&self) -> &Path {
        &self.0
    }
    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

#[derive(Clone, Copy)]
pub(super) enum Input {
    Files(f32, f32, &'static [&'static str], bool),
    Keyboard(Key, Modifiers),
}

impl Test {
    pub(crate) fn send_input(&mut self, raw: &mut RawInput) {
        if super::hover::active() { raw.focused = true; }
        let Some(root) = std::env::var_os("FC_TEST_INTERACTION") else {
            return;
        };
        raw.focused = true;
        raw.events.push(Event::ModifiersChanged(Modifiers::NONE));
        match self.pending.take() {
            Some(Files(x, y, names, hover)) => {
                raw.events.push(Event::PointerMoved(egui::pos2(x, y)));
                for name in names {
                    let path = Path::new(&root).join(*name);
                    if hover {
                        raw.hovered_files.push(egui::HoveredFile {
                            path: Some(path),
                            ..Default::default()
                        });
                    } else {
                        raw.dropped_files.push(Arc::new(File(path)));
                    }
                }
            }
            Some(Keyboard(key, modifiers)) => {
                raw.events.push(Event::ModifiersChanged(modifiers));
                for pressed in [true, false] {
                    raw.events.push(Event::Key {
                        key,
                        physical_key: Some(key),
                        pressed,
                        repeat: false,
                        modifiers,
                    });
                }
            }
            None => {}
        }
    }
}

const A: &str = "Синий квадрат 1.mp4";
const B: &str = "Второй ролик 2.mp4";
const SUB: &str = "Фразы 1.srt";
const AUDIO: &str = "Тестовая дорожка.wav";
const BAD: &str = "не видео.txt";
const PICTURE: &str = "Картинка 3.png";
const CTRL: Modifiers = Modifiers {
    ctrl: true,
    command: true,
    ..Modifiers::NONE
};
const fn key(k: Key) -> S {
    S::Input(Keyboard(k, Modifiers::NONE))
}
const fn ctrl(k: Key) -> S {
    S::Input(Keyboard(k, CTRL))
}
const fn info() -> S {
    S::Do(|a, _, log| log.push(a.test_io_state()))
}
const fn drop_files(names: &'static [&'static str]) -> S {
    S::Input(Files(323., 224., names, false))
}
const fn hold() -> S {
    S::Wait(0.35)
}

pub(super) const PLAN: &[S] = &[
    S::Wait(0.8),
    S::Input(Files(490., 212., &[BAD], true)),
    S::Shot("invalid-hover"),
    drop_files(&[BAD]),
    hold(),
    info(),
    S::Input(Files(490., 212., &[A, B], true)),
    S::Shot("valid-hover"),
    drop_files(&[A, A, B]),
    S::WaitInput,
    hold(),
    info(),
    S::Shot("import"),
    drop_files(&[A]),
    S::WaitInput,
    hold(),
    info(),
    S::Do(|a, _, _| a.go_tab(1, a.now())),
    hold(),
    drop_files(&[A]),
    S::WaitInput,
    S::Wait(0.9),
    info(),
    S::Shot("loaded"),
    S::Do(|a, _, _| a.editor.seek_test(2.)),
    hold(),
    key(Key::M),
    hold(),
    info(),
    ctrl(Key::Z),
    hold(),
    info(),
    ctrl(Key::Y),
    hold(),
    info(),
    drop_files(&[PICTURE]),
    S::WaitInput,
    hold(),
    info(),
    S::Shot("overlay"),
    drop_files(&[AUDIO]),
    S::WaitInput,
    hold(),
    info(),
    drop_files(&[SUB]),
    S::WaitInput,
    hold(),
    info(),
    S::Shot("captions"),
    S::Do(|a, _, _| a.editor.tool_top_test(4)),
    hold(),
    S::Shot("background-tool"),
    S::Input(Files(1160., 370., &[B], false)),
    S::WaitInput,
    hold(),
    info(),
    S::Shot("background"),
    ctrl(Key::S),
    hold(),
    info(),
    drop_files(&[B]),
    hold(),
    info(),
    S::Shot("replace-confirm"),
    key(Key::Escape),
    hold(),
    info(),
    key(Key::F11),
    S::Wait(0.7),
    info(),
    S::Shot("fullscreen"),
    S::Do(|a, _, _| a.editor.test_watch_result()),
    S::Wait(0.7),
    info(),
    S::Shot("playback"),
    S::Pointer(417., 774., None),
    S::Pointer(417., 774., Some(true)),
    S::Pointer(417., 774., Some(false)),
    S::Wait(0.3),
    S::Shot("playback-pressed"),
    S::Pointer(975., 774., None),
    S::Pointer(975., 774., Some(true)),
    S::Pointer(975., 774., Some(false)),
    hold(),
    info(),
    S::Shot("playback-return"),
    key(Key::Escape),
    S::Wait(0.6),
    info(),
    S::Shot("restored"),
    S::Input(Files(295., 559., &[B], true)),
    S::Shot("timeline-hover"),
    S::Input(Files(295., 559., &[B], false)),
    S::Wait(1.7),
    info(),
    S::Shot("timeline"),
    key(Key::Escape),
    hold(),
    info(),
    S::Shot("timeline-close-confirm"),
    // Use the real confirmation button, including its current scroll/DPI offset.
    S::Tracked("test-discard-track", None),
    S::Tracked("test-discard-track", Some(true)),
    S::Tracked("test-discard-track", Some(false)),
    hold(),
    info(),
    S::Shot("timeline-closed"),
];
