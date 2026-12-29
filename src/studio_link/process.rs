//! A failed socket alone cannot tell whether OBS is running. No executable
//! paths, command lines or other process information leave this worker.
#[cfg(any(windows, test))]
fn is_obs(executable: &[u16]) -> bool {
    let name = &executable[..executable
        .iter()
        .position(|v| *v == 0)
        .unwrap_or(executable.len())];
    ["obs64.exe", "obs32.exe", "obs.exe"].iter().any(|s| {
        s.len() == name.len()
            && name
                .iter()
                .zip(s.as_bytes())
                .all(|(&u, b)| u8::try_from(u).is_ok_and(|c| c.eq_ignore_ascii_case(b)))
    })
}

#[cfg(windows)]
pub(super) fn running() -> Option<bool> {
    use windows::Win32::{
        Foundation::{CloseHandle, ERROR_NO_MORE_FILES},
        System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
    };
    // A snapshot does not open or inject into the processes it enumerates.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut item = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut step = Process32FirstW(snapshot, &mut item);
        let result = loop {
            match step {
                Ok(()) if is_obs(&item.szExeFile) => break Some(true),
                Ok(()) => step = Process32NextW(snapshot, &mut item),
                Err(e) if e.code() == ERROR_NO_MORE_FILES.to_hresult() => break Some(false),
                Err(_) => break None,
            }
        };
        let _ = CloseHandle(snapshot);
        result
    }
}
#[cfg(not(windows))]
pub(super) fn running() -> Option<bool> {
    None
}

pub(super) fn status(found: Option<bool>) -> &'static str {
    match found {
        Some(true) => crate::t("OBS запущена, но WebSocket недоступен. Проверь сервер и порт в OBS."),
        Some(false) => crate::t("OBS не запущена. Запусти OBS Studio и включи сервер WebSocket."),
        None => crate::t("Не удалось определить, запущена ли OBS. Проверь сервер WebSocket и порт."),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_obs_process_names_match() {
        for name in ["OBS64.EXE", "Obs32.exe", "obs.exe\0old", "obs64.exe"] {
            assert!(is_obs(&name.encode_utf16().collect::<Vec<_>>()));
        }
        for name in [
            "obs-browser-page.exe",
            "obs64.exe.backup",
            "Streamlabs OBS.exe",
            "OBS64",
            "obs-studio.exe",
            "",
        ] {
            assert!(!is_obs(&name.encode_utf16().collect::<Vec<_>>()));
        }
        assert!(status(Some(false)).contains("не запущена"));
        assert!(status(Some(true)).contains("WebSocket недоступен"));
        assert!(!status(None).contains("не запущена"));
    }
}
