//! Windows notification-area ownership is limited to the hidden root window.
//! Only signal intent from the subclass. All application state stays on the UI thread.
use super::{Action, Task};
use std::ptr::null;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, Threading::*},
    UI::{Shell::*, WindowsAndMessaging::*},
};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

const ICON_ID: u32 = 0x4643;
const CALLBACK: u32 = WM_APP + 0x464;
const OPEN: u32 = 1;
const MENU: u32 = 2;
const QUEUE: u32 = 3;
static REQUEST: AtomicU32 = AtomicU32::new(0);
static MENU_POINT: AtomicUsize = AtomicUsize::new(0);
static RECREATE: AtomicBool = AtomicBool::new(false);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn restore_name() -> Vec<u16> {
    use sha2::{Digest, Sha256};
    let path = crate::store::app_dir();
    let path = path.canonicalize().unwrap_or(path);
    let id = Sha256::digest(path.to_string_lossy().to_lowercase().as_bytes());
    wide(&format!(r"Local\FastClipper.Open.{id:x}"))
}

pub(super) fn restore_existing() -> bool {
    // The existing profile writer has already refused this second launch.
    unsafe {
        let handle = OpenEventW(EVENT_MODIFY_STATE, 0, restore_name().as_ptr());
        if handle.is_null() {
            return false;
        }
        let signalled = SetEvent(handle) != 0;
        CloseHandle(handle);
        signalled
    }
}

unsafe extern "system" fn callback(
    hwnd: HWND,
    message: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    restart: usize,
) -> LRESULT {
    if message == CALLBACK && ((lp as u32) >> 16) == ICON_ID {
        match lp as u32 & 0xffff {
            WM_LBUTTONUP | WM_LBUTTONDBLCLK | NIN_SELECT => REQUEST.store(OPEN, Ordering::Release),
            key if key == (NIN_SELECT | 1) => REQUEST.store(OPEN, Ordering::Release),
            WM_CONTEXTMENU => {
                MENU_POINT.store(wp, Ordering::Relaxed);
                REQUEST.store(MENU, Ordering::Release);
            }
            _ => {}
        }
        return 0;
    }
    if restart != 0 && message as usize == restart {
        RECREATE.store(true, Ordering::Release);
    } else if message == WM_NCDESTROY {
        unsafe {
            RemoveWindowSubclass(hwnd, Some(callback), id);
        }
    }
    unsafe { DefSubclassProc(hwnd, message, wp, lp) }
}

pub(super) struct Icon {
    data: NOTIFYICONDATAW,
    event: HANDLE,
    task: Option<Task>,
    checked: Instant,
    added: bool,
}

impl Icon {
    pub(super) fn install(frame: &eframe::Frame, task: Task) -> Option<Self> {
        let RawWindowHandle::Win32(window) = frame.winit_window()?.window_handle().ok()?.as_raw()
        else {
            return None;
        };
        let hwnd = window.hwnd.get() as HWND;
        // SAFETY: this is winit's root HWND, borrowed on its owner thread. No Rust
        // pointers are passed as subclass data. LoadImage returns a shared HICON.
        unsafe {
            let size = GetSystemMetrics(SM_CXSMICON);
            let icon = LoadImageW(
                GetModuleHandleW(null()),
                1 as *const u16,
                IMAGE_ICON,
                size,
                size,
                LR_SHARED,
            );
            if icon.is_null() {
                return None;
            }
            let restart = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
            REQUEST.store(0, Ordering::Release);
            RECREATE.store(false, Ordering::Release);
            if SetWindowSubclass(hwnd, Some(callback), ICON_ID as usize, restart as usize) == 0 {
                return None;
            }
            let mut tray = Self {
                data: NOTIFYICONDATAW {
                    cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                    hWnd: hwnd,
                    uID: ICON_ID,
                    hIcon: icon,
                    uCallbackMessage: CALLBACK,
                    uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP,
                    ..Default::default()
                },
                event: CreateEventW(null(), 0, 0, restore_name().as_ptr()),
                task: Some(task),
                checked: Instant::now(),
                added: false,
            };
            tray.tooltip();
            if tray.event.is_null() || !tray.add() {
                return None;
            }
            // Never make FastClipper unreachable when Explorer is unavailable.
            ShowWindow(hwnd, SW_HIDE);
            if IsWindowVisible(hwnd) != 0 {
                return None;
            }
            Some(tray)
        }
    }

    fn tooltip(&mut self) {
        let state = match self.task {
            Some(Task::Starting) => crate::t("Подготовка…"),
            Some(Task::Export) => crate::t("Экспорт"),
            Some(Task::Recording) => crate::t("Запись и разбор"),
            Some(Task::Live) => crate::t("Запись эфира"),
            Some(Task::Subtitles) => crate::t("Субтитры"),
            Some(Task::Install) => crate::t("Установка компонентов"),
            Some(Task::Analysis) => crate::t("Анализ"),
            Some(Task::Processing) => crate::t("Обработка"),
            None => crate::t("Завершаю работу…"),
        };
        let text = format!(
            "FastClipper · {state}\n{}",
            crate::t("Работаю в фоне. Когда всё будет готово, закроюсь.")
        );
        self.data.szTip.fill(0);
        for (slot, unit) in self
            .data
            .szTip
            .iter_mut()
            .take(127)
            .zip(text.encode_utf16())
        {
            *slot = unit;
        }
    }

    fn add(&mut self) -> bool {
        unsafe {
            if Shell_NotifyIconW(NIM_ADD, &self.data) == 0 {
                return false;
            }
            self.added = true;
            self.data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            Shell_NotifyIconW(NIM_SETVERSION, &self.data) != 0
        }
    }

    fn menu(&self, has_queue: bool) -> u32 {
        let raw = MENU_POINT.load(Ordering::Acquire);
        let (x, y) = (raw as i16 as i32, (raw >> 16) as i16 as i32);
        let hwnd = self.data.hWnd;
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return OPEN;
            }
            let ready = AppendMenuW(
                menu,
                MF_STRING,
                OPEN as usize,
                wide(crate::t("Открыть")).as_ptr(),
            ) != 0
                && (!has_queue
                    || AppendMenuW(
                        menu,
                        MF_STRING,
                        QUEUE as usize,
                        wide(crate::t("Очередь")).as_ptr(),
                    ) != 0);
            SetForegroundWindow(hwnd);
            let command = if ready {
                TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON, x, y, 0, hwnd, null()) as u32
            } else {
                OPEN
            };
            DestroyMenu(menu);
            PostMessageW(hwnd, WM_NULL, 0, 0);
            Shell_NotifyIconW(NIM_SETFOCUS, &self.data);
            command
        }
    }

    pub(super) fn poll(&mut self, current: Option<Task>, has_queue: bool) -> Action {
        if unsafe { WaitForSingleObject(self.event, 0) } == WAIT_OBJECT_0 {
            return Action::Open;
        }
        let mut requested = REQUEST.swap(0, Ordering::AcqRel);
        if requested == MENU {
            requested = self.menu(has_queue);
        }
        match requested {
            OPEN => return Action::Open,
            QUEUE => return Action::Queue,
            _ => {}
        }
        let restart = RECREATE.swap(false, Ordering::AcqRel);
        if current != self.task || restart || self.checked.elapsed() >= Duration::from_secs(5) {
            self.task = current;
            self.checked = Instant::now();
            self.tooltip();
            if unsafe { Shell_NotifyIconW(NIM_MODIFY, &self.data) } == 0 && !self.add() {
                return Action::Unavailable;
            }
        }
        Action::Wait
    }

    pub(super) fn show(&self, user: bool) {
        let hwnd = self.data.hWnd;
        unsafe {
            let mode = if IsIconic(hwnd) != 0 {
                SW_SHOWNOACTIVATE
            } else {
                SW_SHOWNA
            };
            ShowWindow(hwnd, mode);
            if user {
                SetForegroundWindow(hwnd);
            }
        }
    }
}

impl Drop for Icon {
    fn drop(&mut self) {
        // The icon resource is LR_SHARED. The event, subclass and shell entry are ours.
        unsafe {
            if self.added {
                Shell_NotifyIconW(NIM_DELETE, &self.data);
            }
            RemoveWindowSubclass(self.data.hWnd, Some(callback), ICON_ID as usize);
            if !self.event.is_null() {
                CloseHandle(self.event);
            }
        }
    }
}
