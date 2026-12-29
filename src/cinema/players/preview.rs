//! Кадр начала отрывка из одного видеосегмента. При сдвиге в пределах
//! того же сегмента повторно используем локальный файл.
use super::*;
use std::io::Write;
use std::sync::Arc;

#[derive(Clone)]
pub struct Thumbnail {
    part: hls::Part,
    frame: Embed,
    file: Option<Arc<store::PendingFile>>,
    offset: f64,
}

impl Offer {
    pub fn thumbnail(&self, at: f64, cache: Option<&Thumbnail>) -> Option<Thumbnail> {
        if !at.is_finite() || !(0.0..self.duration).contains(&at) {
            return None;
        }
        let i = self.video.parts.partition_point(|p| p.end <= at);
        let part = self.video.parts.get(i)?;
        let file = cache
            .filter(|c| c.part.url == part.url)
            .and_then(|c| c.file.clone());
        Some(Thumbnail {
            frame: self.frame.clone(),
            file,
            offset: (at - part.start).max(0.),
            part: part.clone(),
        })
    }
}

impl Thumbnail {
    pub fn decode(mut self, stop: &AtomicBool) -> R<(Self, egui::ColorImage)> {
        check(stop)?;
        let root = store::tmp_dir().join("cinema");
        std::fs::create_dir_all(&root).map_err(|e| store::disk_hint(&e))?;
        let temp = |ext| {
            store::PendingFile::create(&root.join("preview"), ext).map_err(|e| store::disk_hint(&e))
        };
        if self.file.is_none() {
            let bytes = transfer::segment(&self.frame, &self.part, stop)?;
            check(stop)?;
            let (guard, mut f) = temp("ts")?;
            f.write_all(&bytes).map_err(|e| store::disk_hint(&e))?;
            drop(f);
            self.file = Some(Arc::new(guard));
        }
        let source = self.file.as_ref().unwrap().path();
        let (output, f) = temp("rgb")?;
        drop(f);
        const W: usize = 480;
        const H: usize = 270;
        let time = self
            .offset
            .min((self.part.end - self.part.start - 0.1).max(0.));
        let filters = format!(
            "setpts=PTS-STARTPTS,trim=start={time:.6},scale={W}:{H}:force_original_aspect_ratio=decrease,pad={W}:{H}:(ow-iw)/2:(oh-ih)/2"
        );
        let o = ff::run_stoppable(
            &[
                "-protocol_whitelist",
                "file",
                "-threads",
                "2",
                "-f",
                "mpegts",
                "-i",
                &source.to_string_lossy(),
                "-map",
                "0:v:0",
                "-an",
                "-vf",
                &filters,
                "-frames:v",
                "1",
                "-pix_fmt",
                "rgb24",
                "-f",
                "rawvideo",
                &output.path().to_string_lossy(),
            ],
            stop,
            Duration::from_secs(10),
        );
        check(stop)?;
        let bytes = std::fs::read(output.path()).unwrap_or_default();
        if !ff::ok(&o) || bytes.len() != W * H * 3 {
            return Err(crate::t("Не удалось показать кадр.").into());
        }
        Ok((self, egui::ColorImage::from_rgb([W, H], &bytes)))
    }
}
