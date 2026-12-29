//! Check one real frame before opening a still with "-loop 1". A broken
//! image can otherwise cause FFmpeg to retry the same unreadable data for minutes.
use super::{Edit, ff, studio};
use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

impl Edit {
    pub(super) fn validate_overlays(&self, stop: &AtomicBool) -> Result<(), String> {
        let mut seen = HashSet::new();
        for b in &self.banners {
            if b.t >= self.span() || self.cut_inside(b.t) || !seen.insert(b.path.as_str()) {
                continue;
            }
            studio::check(stop)?;
            let path = Path::new(&b.path);
            if !path.is_file() {
                return Err(
                    crate::t("файл добавленного медиа недоступен. Верни его в папку или замени в редакторе.").into(),
                );
            }
            if !decodable(&b.path, stop) {
                studio::check(stop)?;
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                return Err(crate::tf!(
                    "Не удалось прочитать кадр из «{name}». Замени файл в разделе «Медиа» или убери его с дорожки."
                ));
            }
        }
        Ok(())
    }
}

fn decodable(path: &str, stop: &AtomicBool) -> bool {
    let output = ff::run_stoppable(
        &[
            "-xerror",
            "-abort_on",
            "empty_output",
            "-i",
            path,
            "-map",
            "0:v:0",
            "-frames:v",
            "1",
            "-f",
            "null",
            "-",
        ],
        stop,
        Duration::from_secs(20),
    );
    ff::ok(&output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Runs local FFmpeg to check a damaged PNG and its replacement"]
    fn checks_actual_pixels_before_looping_an_image() {
        let dir = crate::live::SessionDir::new("loop-guard").unwrap();
        let file = dir.0.join("Картинка.png");
        let stop = AtomicBool::new(false);
        image::RgbaImage::new(200, 200).save(&file).unwrap();
        let name = file.to_str().unwrap();
        assert!(decodable(name, &stop));
        let full = std::fs::read(&file).unwrap();
        std::fs::write(&file, &full[..42]).unwrap();
        assert!(!decodable(name, &stop));
    }
}
