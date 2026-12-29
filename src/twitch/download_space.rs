//! Capacity preflight on the destination volume. It is not a reservation:
//! another process can still consume disk space while the download runs.
use std::{io, path::Path};

const RESERVE: u64 = 16 * 1024 * 1024;

pub(super) fn budget(path: &Path, expected: Option<u64>, hard_cap: u64) -> Result<u64, String> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    budget_with(|| available_on(dir), expected, hard_cap)
}

fn budget_with(probe: impl FnOnce() -> io::Result<Option<u64>>, expected: Option<u64>, hard_cap: u64) -> Result<u64, String> {
    if expected.is_some_and(|bytes| bytes > hard_cap) {
        return Err(crate::t("Скачиваемый файл больше лимита.").into());
    }
    let available = probe().map_err(|error| crate::tf!("Не удалось проверить место в папке загрузки: {error}"))?;
    let limit = available.map_or(hard_cap, |bytes| hard_cap.min(bytes.saturating_sub(RESERVE)));
    if limit == 0 || expected.is_some_and(|bytes| bytes > limit) {
        return Err(crate::t("Недостаточно свободного места в папке загрузки.").into());
    }
    Ok(limit)
}

#[cfg(windows)]
pub(crate) fn available_on(dir: &Path) -> io::Result<Option<u64>> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetDiskFreeSpaceExW(directory: *const u16, available_to_caller: *mut u64, total: *mut u64, free: *mut u64) -> i32;
    }

    // Canonicalization handles UNC/volume paths supported by Windows. The
    // API accepts a directory, with a trailing separator for a share root.
    let mut name: Vec<u16> = dir.canonicalize()?.as_os_str().encode_wide().collect();
    if name.contains(&0) { return Err(io::Error::from(io::ErrorKind::InvalidInput)); }
    if name.last() != Some(&(b'\\' as u16)) { name.push(b'\\' as u16); }
    name.push(0);
    let mut available = 0u64;
    // The string is terminated and both unused optional output pointers are null.
    if unsafe { GetDiskFreeSpaceExW(name.as_ptr(), &mut available, std::ptr::null_mut(), std::ptr::null_mut()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(Some(available))
}

#[cfg(not(windows))]
pub(crate) fn available_on(_dir: &Path) -> io::Result<Option<u64>> {
    // The application is packaged for Windows; portable QA keeps the hard cap.
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn download_budget_refuses_insufficient_space_before_any_write() {
        let below_expected = || Ok(Some(RESERVE + 511));
        let result = budget_with(below_expected, Some(512), 131_072);
        assert!(result.unwrap_err().contains("Недостаточно"));
        assert_eq!(budget_with(below_expected, None, 131_072).unwrap(), 511);
        assert!(budget_with(||Ok(Some(RESERVE)), None, 131_072).is_err());
    }

    #[test]
    fn download_budget_keeps_hard_cap_and_reports_probe_error() {
        assert_eq!(budget_with(||Ok(None), Some(8192), 8192).unwrap(),8192);
        assert_eq!(budget_with(||Ok(Some(RESERVE+16384)), None, 8192).unwrap(),8192);
        assert!(budget_with(||Err(io::Error::from(io::ErrorKind::PermissionDenied)), None, 8192).is_err());
    }
}
