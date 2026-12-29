//! Open the finished movie once. On Windows the handle allows concurrent
//! readers (player, Explorer) while preventing changes between preview and PUT.
use super::*;
use std::fs::{File, OpenOptions};
use std::io::Write;

pub(super) struct Media {
    pub path: String,
    pub size: (u32, u32),
    pub duration: f64,
    pub length: u64,
    pub mime: &'static str,
    stream: Stream,
    pub revision: store::OwnedMedia,
    _guard: File,
}
impl Media {
    pub fn open(path: String) -> Result<Self, String> {
        let file = Path::new(&path);
        let mime = match file
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            "mp4" => "video/mp4",
            "mov" => "video/quicktime",
            "mkv" => "video/x-matroska",
            _ => return Err(crate::t("Открой в редакторе и экспортируй видео в MP4.").into()),
        };
        if !file.is_absolute() || !file.symlink_metadata().is_ok_and(|m| m.is_file()) {
            return Err(crate::t(
                "Не вижу готовый клип. Проверь файл в папке или повтори экспорт.",
            )
            .into());
        }
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(1);
        }
        let handle = options.open(file).map_err(|_| {
            crate::t("Файл занят или недоступен. Закрой другие редакторы и попробуй снова.")
        })?;
        let revision = store::OwnedMedia::inspect(file)
            .map_err(|_| crate::t("Не удалось проверить видеофайл."))?;
        let length = revision.bytes();
        if length == 0 {
            return Err(crate::t("Файл пуст. Повтори экспорт.").into());
        }
        crate::ff::ensure_ffmpeg(&|_| {})?;
        let scan = crate::ff::run_stoppable(
            &["-loglevel", "info", "-i", &path],
            &AtomicBool::new(false),
            Duration::from_secs(30),
        );
        let details = String::from_utf8_lossy(&scan.stderr);
        let stream = Stream::parse(&details)
            .ok_or(crate::t("В файле нет видеодорожки. Проверь экспорт."))?;
        let (duration, _, _) = crate::ff::probe_info(&details, (0, 0));
        let size = stream.size;
        if !duration.is_finite()
            || duration <= 0.
            || size.0 == 0
            || size.1 == 0
            || !revision.still_owned().unwrap_or(false)
        {
            return Err(
                crate::t("Не удаётся прочитать готовое видео. Повтори экспорт в MP4.").into(),
            );
        }
        Ok(Self {
            path,
            size,
            duration,
            length,
            mime,
            stream,
            revision,
            _guard: handle,
        })
    }
    pub fn upload_file(&self) -> Result<File, String> {
        // try_clone shares the file position. Each selected account needs a
        // separate cursor if two uploads read the same video concurrently.
        let f = File::open(&self.path)
            .map_err(|_| crate::t("Не удалось открыть клип для отправки."))?;
        if !self.revision.still_owned().unwrap_or(false) {
            return Err(crate::t("Файл изменился. Открой клип заново.").into());
        }
        Ok(f)
    }
    pub fn supports(&self, site: Platform, max: u64) -> Result<(), String> {
        limits(site, self.size, self.duration, self.length, self.mime, max)?;
        if site == Platform::TikTok {
            self.stream.tiktok()?;
        }
        Ok(())
    }
    pub fn clamp_ms(&self, ms: u64) -> u64 {
        ms.min((self.duration * 1000.).ceil() as u64 - 1)
    }
}

struct Stream {
    size: (u32, u32),
    codec: String,
    fps: Option<f64>,
}
impl Stream {
    fn parse(details: &str) -> Option<Self> {
        let video = details.lines().find(|line| {
            line.trim_start().starts_with("Stream #")
                && line.contains("Video: ")
                && !line.contains("(attached pic)")
        })?;
        let codec = video
            .split_once("Video: ")?
            .1
            .split([',', ' '])
            .next()?
            .to_ascii_lowercase();
        let (_, size, _) = crate::ff::probe_info(video, (0, 0));
        let fps = regex::Regex::new(r"(\d+(?:\.\d+)?) fps\b")
            .ok()?
            .captures(video)
            .and_then(|m| m[1].parse::<f64>().ok());
        Some(Self { size, codec, fps })
    }
    fn tiktok(&self) -> Result<(), String> {
        if !matches!(self.codec.as_str(), "h264" | "hevc" | "vp8" | "vp9") {
            return Err(crate::t("Для TikTok экспортируй клип в MP4 с кодеком H.264.").into());
        }
        if self.fps.is_none_or(|fps| !(23.0..=60.0).contains(&fps)) {
            return Err(crate::t("Для TikTok нужна частота от 23 до 60 кадров в секунду.").into());
        }
        Ok(())
    }
}

#[test]
fn tiktok_uses_fps_and_size_from_the_actual_video_stream() {
    let thumb = "  Stream #0:1: Video: mjpeg, yuv420p, 720x720, 25 fps (attached pic)";
    assert!(Stream::parse(thumb).is_none());
    for (codec, rate, valid) in [
        ("av1", "60", false),
        ("hevc", "60", true),
        ("h264", "120", false),
        ("h264", "23.98", true),
        ("vp9", "12", false),
    ] {
        let info = format!(
            "{thumb}\n  Stream #0:2(und): Video: {codec} (Main), yuv420p, 540x960, {rate} fps, 60 tbr"
        );
        let stream = Stream::parse(&info).unwrap();
        assert_eq!(stream.size, (540, 960));
        assert_eq!(stream.tiktok().is_ok(), valid);
    }
}

fn limits(
    site: Platform,
    size: (u32, u32),
    duration: f64,
    bytes: u64,
    mime: &str,
    max: u64,
) -> Result<(), String> {
    match site {
        Platform::YouTube => {
            if size.0 > size.1 {
                return Err(crate::t(
                    "Для Shorts нужен квадратный или вертикальный кадр. Выбери 9:16 в редакторе.",
                )
                .into());
            }
            if duration > 180. {
                return Err(crate::t("Для Shorts сократи клип до трёх минут.").into());
            }
        }
        Platform::TikTok => {
            if mime == "video/x-matroska" {
                return Err(crate::t("Для TikTok экспортируй клип в MP4 или MOV.").into());
            }
            if max == 0 || duration > max as f64 {
                return Err(crate::tf!(
                    "Для этого аккаунта TikTok максимум {max} с. Укороти клип в редакторе."
                ));
            }
            if bytes > 4_000_000_000 {
                return Err(crate::t("Для TikTok нужен файл до 4 ГБ.").into());
            }
            if size.0.min(size.1) < 360 || size.0.max(size.1) > 4096 {
                return Err(crate::t(
                    "Для TikTok выбери разрешение от 360 до 4096 пикселей по каждой стороне.",
                )
                .into());
            }
        }
    }
    Ok(())
}

#[derive(Clone)]
pub(super) struct Cover {
    pub ms: u64,
    pub jpeg: Arc<Vec<u8>>,
}
impl Cover {
    pub fn new(w: usize, h: usize, rgb: &[u8], ms: u64) -> Result<Self, String> {
        if w == 0 || h == 0 || w.checked_mul(h).and_then(|n| n.checked_mul(3)) != Some(rgb.len()) {
            return Err(crate::t("Выбери другой кадр.").into());
        }
        for quality in [94, 88, 78, 66, 50] {
            let mut jpeg = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, quality)
                .encode(rgb, w as u32, h as u32, image::ExtendedColorType::Rgb8)
                .map_err(|_| crate::t("Не удалось создать обложку."))?;
            if jpeg.len() < 2_000_000 {
                return Ok(Self {
                    ms,
                    jpeg: Arc::new(jpeg),
                });
            }
        }
        Err(crate::t("Обложка слишком большая. Выбери другой кадр.").into())
    }
    pub fn save(&self, video: &str) -> Result<PathBuf, String> {
        let video = Path::new(video);
        for n in 0..1000 {
            let path = video.with_extension(if n == 0 {
                "cover.jpg".into()
            } else {
                format!("cover-{n}.jpg")
            });
            let mut file = match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => return Err(crate::t("Не удалось записать обложку в папку клипа.").into()),
            };
            file.write_all(&self.jpeg)
                .and_then(|_| file.sync_all())
                .map_err(|_| crate::t("Не удалось сохранить обложку. Проверь свободное место."))?;
            return Ok(path);
        }
        Err(crate::t("В этой папке слишком много обложек с таким названием.").into())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn surface_limits_before_sending() {
        for (size, duration, ok) in [
            ((720, 1280), 180., true),
            ((720, 720), 60., true),
            ((720, 1280), 180.001, false),
            ((1280, 720), 30., false),
        ] {
            assert_eq!(
                limits(Platform::YouTube, size, duration, 10, "video/mp4", 0).is_ok(),
                ok
            );
        }
        assert!(limits(Platform::TikTok, (720, 1280), 61., 10, "video/mp4", 60).is_err());
        assert!(
            limits(
                Platform::TikTok,
                (720, 1280),
                30.,
                10,
                "video/x-matroska",
                60
            )
            .is_err()
        );
    }
    #[test]
    fn cover_is_a_real_jpeg_and_never_replaces_files() {
        let c = Cover::new(1, 1, &[20, 80, 40], 1800).unwrap();
        assert_eq!(image::load_from_memory(&c.jpeg).unwrap().width(), 1);
        assert!(Cover::new(2, 2, &[0; 2], 0).is_err());
        let d = std::env::temp_dir().join(format!("fc-cover-{:x}", rand::random::<u64>()));
        std::fs::create_dir(&d).unwrap();
        let video = d.join("clip.mp4");
        let p = c.save(video.to_str().unwrap()).unwrap();
        let q = c.save(video.to_str().unwrap()).unwrap();
        assert_ne!(p, q);
        for path in [p, q] {
            std::fs::remove_file(path).unwrap()
        }
        std::fs::remove_dir(&d).unwrap();
    }
}
