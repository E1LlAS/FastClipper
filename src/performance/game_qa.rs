//! No desktop queries. Only the shell result and foreground PID are injected.
//! The media test uses the real queue and only queries its own FFmpeg child.
use super::*;

#[cfg(windows)]
mod queue;

#[test]
fn foreground_requires_a_window_and_reads_names_only_for_exclusions() {
    let foreign = std::process::id().wrapping_add(1).max(1);
    for state in [
        None,
        Some(0),
        Some(1),
        Some(2),
        Some(4),
        Some(5),
        Some(6),
        Some(7),
    ] {
        assert!(!foreground_game(
            "a.exe",
            state,
            || panic!("foreground"),
            |_| panic!("image")
        ));
    }
    for pid in [0, std::process::id()] {
        assert!(!foreground_game("", Some(3), || pid, |_| panic!("image")));
    }
    assert!(foreground_game(
        "  ",
        Some(3),
        || foreign,
        |_| panic!("image")
    ));
    assert!(!foreground_game("app.exe", Some(3), || foreign, |_| None));
    for (exceptions, active) in [
        ("player.exe, GAME.Exe ", false),
        ("obs.exe;Game.exe;other.exe", false),
        ("other.exe\r\ngame.exe\n", false),
        ("mini-game.exe,game.exe.bak", true),
        ("player.exe", true),
    ] {
        assert_eq!(
            foreground_game(
                exceptions,
                Some(3),
                || foreign,
                |pid| {
                    assert_eq!(pid, foreign);
                    Some(r"C:\QA\player.exe\game.exe".into())
                }
            ),
            active,
            "{exceptions}"
        );
    }
}

struct Restore(Settings, Machine, bool, bool);

impl Drop for Restore {
    fn drop(&mut self) {
        *MACHINE.write().unwrap_or_else(|e| e.into_inner()) = self.1.clone();
        apply(&self.0);
        GAME.store(self.2, Relaxed);
        ff::GPU_ON.store(self.3, Relaxed);
    }
}

fn automatic() -> (Restore, Settings) {
    assert!(!STARTED.load(Relaxed), "requires an isolated test process");
    let restore = Restore(
        prefs().clone(),
        machine().clone(),
        gaming(),
        ff::GPU_ON.load(Relaxed),
    );
    ff::GPU_ON.store(false, Relaxed);
    *MACHINE.write().unwrap() = Machine {
        cpus: 8,
        total: 16 << 30,
        free: 8 << 30,
        ..Default::default()
    };
    let settings = Settings {
        mode: 4,
        threads: 8,
        jobs: 2,
        ai_jobs: 2,
        batch: 2,
        game: 1,
        ..Default::default()
    };
    apply(&settings);
    (restore, settings)
}

fn assert_normal() {
    assert!(!gaming() && !background() && !ai_background() && filters());
    assert_eq!(
        (export_limit(), threads(), batch(), ai_threads()),
        (2, 4, 2, 4)
    );
    assert_eq!(ai_limit(&prefs(), &machine(), gaming()), 2);
}

#[test]
#[ignore = "process-local game preferences, run serially"]
fn automatic_game_mode_restores_limits_and_rejects_stale_queries() {
    let (_restore, mut s) = automatic();
    let pid = std::process::id().wrapping_add(1).max(1);
    let tick = |state| {
        sample_game(|except| {
            foreground_game(except, state, || pid, |_| Some(r"C:\QA\game.exe".into()))
        });
    };
    tick(Some(5));
    assert_normal();
    for (policy, limit) in [(0, 1), (1, 0), (2, 2)] {
        s.game_export = policy;
        apply(&s);
        tick(Some(3));
        assert!(gaming() && ai_background());
        assert_eq!((export_limit(), batch(), ai_threads()), (limit, 1, 2));
        assert_eq!(ai_limit(&prefs(), &machine(), gaming()), 1);
        assert_eq!(background(), policy == 0);
        assert_eq!(filters(), policy != 0);
        if policy == 0 {
            assert_eq!(threads(), 2);
        }
        tick(Some(5));
        assert_normal();
        assert_eq!(*prefs(), s);
    }
    tick(Some(3));
    assert!(gaming());
    tick(None);
    assert_normal();

    // User edits exclusions or disables detection during the shell read.
    sample_game(|_| {
        s.exceptions = "Game.exe".into();
        apply(&s);
        true
    });
    assert_normal();
    tick(Some(3));
    assert_normal();
    sample_game(|_| {
        s.game = 0;
        apply(&s);
        true
    });
    sample_game(|_| panic!("disabled mode read the shell"));
    assert_normal();
    s.game = 2;
    apply(&s);
    sample_game(|_| panic!("manual mode read the shell"));
    assert!(gaming());
    s.game = 1;
    apply(&s);
    tick(Some(5));
    assert_normal();
}
