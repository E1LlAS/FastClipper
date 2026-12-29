use super::*;
// No keyboard hook. Windows delivers only the one registered chord while
// OBS integration is active. The owning thread unregisters on exit.
pub(crate) fn vk(key: egui::Key) -> Option<u32> {
    let s = key.name();
    if s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() {
        return Some(s.as_bytes()[0].to_ascii_uppercase() as u32);
    }
    s.strip_prefix('F')?
        .parse::<u32>()
        .ok()
        .filter(|v| (1..=24).contains(v))
        .map(|n| 111 + n)
}
pub(super) fn label(key: u32, m: u32) -> String {
    let mut s = String::new();
    if m & 2 != 0 {
        s += "Ctrl + "
    }
    if m & 1 != 0 {
        s += "Alt + "
    }
    if m & 4 != 0 {
        s += "Shift + "
    }
    if (112..=135).contains(&key) {
        s += &format!("F{}", key - 111)
    } else {
        s.push(char::from_u32(key).unwrap_or('?'))
    }
    s
}
#[cfg(windows)]
pub(super) fn start(r: Arc<Runtime>, eng: Engine) {
    std::thread::spawn(move || {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::{
            Input::KeyboardAndMouse::{
                HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
            },
            WindowsAndMessaging::{MSG, PM_REMOVE, PeekMessageW, WM_HOTKEY},
        };
        let (key, mask) = (r.config.obs.key, r.config.obs.modifiers);
        // Validate legacy settings too, after asynchronously loading the vault.
        if crate::bindings::system_shortcut(key,mask) {
            r.lock().hotkey=crate::t("Выбери другое сочетание. Это используется для ввода текста или управления Windows.").into();
            return;
        }
        let conflict=eng.store.lock().map(|s|s.cfg.shortcuts.global_conflict(key,mask));
        if !matches!(conflict,Ok(None)){
            r.lock().hotkey=crate::t("Конфликт с сочетанием редактора. Выбери другое сочетание для OBS.").into();
            return;
        }
        if mask == 0 || !matches!(key,48..=57|65..=90|112..=135) {
            r.lock().hotkey = crate::t("Выбери клавишу вместе с Ctrl, Shift или Alt").into();
            return;
        }
        let win = HWND::default();
        for n in 0..6 {
            if !r.running() {
                return;
            }
            if unsafe { RegisterHotKey(win, 1, HOT_KEY_MODIFIERS(mask) | MOD_NOREPEAT, key) }
                .is_ok()
            {
                break;
            }
            if n == 5 {
                r.lock().hotkey = crate::t("Сочетание занято другой программой").into();
                return;
            }
            std::thread::sleep(Duration::from_millis(75));
        }
        r.lock().hotkey = crate::tf!("{} · действует во всех окнах", label(key, mask));
        let mut msg = MSG::default();
        while r.running() {
            while unsafe { PeekMessageW(&mut msg, win, WM_HOTKEY, WM_HOTKEY, PM_REMOVE) }.as_bool()
            {
                if msg.wParam.0 == 1 && r.running()
                    && let Err(msg) = r.enqueue(Replay::new(None)) {
                    eng.emit(Event::Notice(crate::engine::Notice::Warning(msg.into())));
                    }
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        let _ = unsafe { UnregisterHotKey(win, 1) };
    });
}
#[cfg(not(windows))]
pub(super) fn start(r: Arc<Runtime>, _eng: Engine) {
    r.lock().hotkey = crate::t("Глобальное сочетание доступно в Windows").into();
}

#[cfg(all(test, windows))]
#[test]
#[ignore = "Opt-in Win32 reservation only. Requires a disposable obs-hotkey profile and FC_OBS_QA_HOTKEY=reserve-only"]
fn win32_reserve_conflict_release_and_reacquire_without_input() {
    use windows::Win32::{
        Foundation::{ERROR_HOTKEY_ALREADY_REGISTERED, HWND},
        UI::Input::KeyboardAndMouse::{
            HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
        },
    };
    assert_eq!(
        std::env::var("FC_OBS_QA_HOTKEY").as_deref(),
        Ok("reserve-only")
    );
    assert_eq!(std::env::var("FC_OBS_QA").as_deref(), Ok("isolated"));
    assert!(std::env::var_os("FC_TEST").is_some() && std::env::var_os("FC_PROFILE_DIR").is_some());
    let profile = crate::store::app_dir();
    assert!(profile.starts_with(std::env::temp_dir()) && profile.ends_with("obs-hotkey"));
    assert_eq!(std::fs::read_dir(profile).unwrap().count(), 0);
    // Neither poll WM_HOTKEY nor start a worker. No simulated keystrokes or hooks.
    const KEY: u32 = 0x87; // F24
    const MASK: u32 = 7; // Ctrl + Alt + Shift
    assert_eq!(vk(egui::Key::F24), Some(KEY));
    assert_eq!(label(KEY, MASK), "Ctrl + Alt + Shift + F24");
    assert!(!crate::bindings::system_shortcut(KEY, MASK));
    struct Owned(i32);
    impl Owned {
        fn acquire(id: i32) -> windows::core::Result<Self> {
            unsafe {
                RegisterHotKey(
                    HWND::default(),
                    id,
                    HOT_KEY_MODIFIERS(MASK) | MOD_NOREPEAT,
                    KEY,
                )?;
            }
            Ok(Self(id))
        }
        fn release(mut self) {
            unsafe { UnregisterHotKey(HWND::default(), self.0) }.unwrap();
            self.0 = 0;
        }
    }
    impl Drop for Owned {
        fn drop(&mut self) {
            if self.0 != 0 {
                let _ = unsafe { UnregisterHotKey(HWND::default(), self.0) };
            }
        }
    }
    // Only unregister IDs successfully acquired on the current thread. If the
    // chord is already in use before this test, leave its owner untouched.
    let owner = Owned::acquire(0x4651).expect("F24 test chord unavailable");
    let blocked = std::thread::spawn(|| match Owned::acquire(0x4652) {
        Err(e) => e.code().0 as u32 & 0xffff,
        Ok(other) => {
            other.release();
            panic!("Win32 unexpectedly accepted a duplicate hotkey");
        }
    })
    .join();
    owner.release();
    assert_eq!(blocked.unwrap(), ERROR_HOTKEY_ALREADY_REGISTERED.0);
    std::thread::spawn(|| Owned::acquire(0x4652).unwrap().release())
        .join()
        .unwrap();
    println!("Ctrl+Alt+Shift+F24 reserved, duplicate rejected, released, reacquired and released");
}
