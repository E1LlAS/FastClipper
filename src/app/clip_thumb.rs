//! Library stills are always landscape, independent of export and editor framing.
use crate::store::{self, Clip};
use image::DynamicImage;
use std::{path::Path, sync::atomic::AtomicBool, time::Duration};

const SIZE: (u32, u32) = (640, 360);

pub(super) fn candidates(c: &Clip) -> Vec<String> {
    // Editor exports can have different cuts, blur or even different footage.
    // Never use unedited footage as their cover.
    let mut paths = Vec::new();
    if !c.edited() && !c.src.is_empty() {
        paths.push(c.src.clone());
    }
    let mut files = c.files.iter().filter(|s| !s.is_empty()).collect::<Vec<_>>();
    files.sort_by_key(|s| {
        Path::new(s)
            .file_stem()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.ends_with("_9x16"))
    });
    for file in files {
        if !paths.contains(file) {
            paths.push(file.clone());
        }
    }
    paths
}

fn wide(im: &DynamicImage) -> bool {
    (im.width(), im.height()) == SIZE
}

fn cover(im: DynamicImage) -> DynamicImage {
    if wide(&im) {
        im
    } else if im.width() == 640 && im.height() >= 360 {
        im.crop_imm(0, (im.height() - 360) / 2, 640, 360)
    } else {
        im.resize_to_fill(SIZE.0, SIZE.1, image::imageops::FilterType::Triangle)
    }
}

fn choose(
    paths: &[String],
    mut decode: impl FnMut(&str) -> Option<DynamicImage>,
) -> Option<DynamicImage> {
    let mut fallback = None;
    for file in paths {
        let Some(im) = decode(file) else { continue };
        if wide(&im) {
            return Some(im);
        }
        if fallback.is_none() {
            fallback = Some(im);
        }
    }
    fallback.map(cover)
}

pub(super) fn load(id: &str, dur: f64, paths: &[String]) -> Option<egui::ColorImage> {
    let dir = store::cache_dir().join("thumbs");
    std::fs::create_dir_all(&dir).ok()?;
    let out = dir.join(format!("{}.jpg", store::safe_name(id)));
    let old = image::open(&out).ok();
    // Legacy portrait cache hits must not prevent a new decode from the original.
    let im = if old.as_ref().is_some_and(wide) {
        old?
    } else {
        let (tmp, handle) = store::PendingFile::create(&out, "jpg").ok()?;
        drop(handle);
        let target = tmp.path().to_str()?;
        let stop = AtomicBool::new(false);
        let at = format!(
            "{:.2}",
            if dur.is_finite() {
                (dur * 0.3).clamp(0., 20.)
            } else {
                0.
            }
        );
        let mut native = false;
        let result = choose(paths, |file| {
            if !Path::new(file).is_file() {
                return None;
            }
            let decode = |time: &str| {
                // Keep display aspect, including auto-rotated phone video. Enough
                // vertical resolution to crop a sharp 640x360 center if needed.
                let _ = std::fs::remove_file(tmp.path());
                let r = crate::ff::run_stoppable(
                    &[
                        "-ss",
                        time,
                        "-threads",
                        "1",
                        "-i",
                        file,
                        "-map",
                        "0:V:0",
                        "-frames:v",
                        "1",
                        "-filter_threads",
                        "1",
                        "-vf",
                        "scale=640:'clip(2*round(320/if(gt(dar,0),dar,a)),2,1280)',setsar=1",
                        "-q:v",
                        "4",
                        "-threads",
                        "1",
                        target,
                    ],
                    &stop,
                    Duration::from_secs(8),
                );
                if crate::ff::ok(&r) {
                    image::open(tmp.path()).ok()
                } else {
                    None
                }
            };
            let frame = decode(&at).or_else(|| if at == "0.00" { None } else { decode("0.00") });
            native = frame.as_ref().is_some_and(wide);
            frame
        });
        if let Some(im) = result {
            // The first native wide decode is already the correct JPEG. Never
            // promote a portrait cache entry or another failed candidate.
            if native {
                if std::fs::rename(tmp.path(), &out).is_ok() { crate::storage::remember(&out); }
            } else if let Ok((cached, mut writer)) = store::PendingFile::create(&out, "jpg") {
                let saved = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut writer, 92)
                    .encode_image(&im)
                    .is_ok();
                drop(writer);
                if saved {
                    if std::fs::rename(cached.path(), &out).is_ok() { crate::storage::remember(&out); }
                }
            }
            im
        } else {
            cover(old?)
        }
    };
    let rgb = im.to_rgb8();
    Some(egui::ColorImage::from_rgb(
        [SIZE.0 as usize, SIZE.1 as usize],
        rgb.as_raw(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn original_precedes_vertical_output_and_deduplicates() {
        let mut c = Clip {
            src: "clip.mp4".into(),
            files: vec!["clip_9x16.mp4".into(), "clip.mp4".into()],
            ..Default::default()
        };
        assert_eq!(candidates(&c), ["clip.mp4", "clip_9x16.mp4"]);
        c.src.clear();
        assert_eq!(candidates(&c), ["clip.mp4", "clip_9x16.mp4"]);
        c.files.pop();
        c.src = "original.mp4".into();
        assert_eq!(candidates(&c), ["original.mp4", "clip_9x16.mp4"]);
        c.source = "Редактор".into();
        assert_eq!(candidates(&c), ["clip_9x16.mp4"]);
    }
    #[test]
    fn first_decodable_wide_frame_wins_without_probing_more() {
        let paths = ["missing", "phone", "wide", "unused"].map(String::from);
        let im = choose(&paths, |file| match file {
            "missing" => None,
            "phone" => Some(DynamicImage::new_rgb8(640, 1138)),
            "wide" => Some(DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
                640,
                360,
                image::Rgb([17, 35, 81]),
            ))),
            _ => panic!("unnecessary decode"),
        })
        .unwrap();
        assert!(wide(&im));
        assert_eq!(im.to_rgb8().get_pixel(0, 0).0, [17, 35, 81]);
    }
    #[test]
    fn portrait_only_clips_use_the_middle_without_pillars_or_stretch() {
        let mut portrait = image::RgbImage::new(640, 1138);
        for (x, y, p) in portrait.enumerate_pixels_mut() {
            *p = image::Rgb([
                u8::from(x < 2 || x >= 638),
                u8::from((389..749).contains(&y)),
                u8::from(y == 569),
            ]);
        }
        let im = cover(DynamicImage::ImageRgb8(portrait)).to_rgb8();
        assert_eq!(im.dimensions(), SIZE);
        assert_eq!(im.get_pixel(0, 0).0, [1, 1, 0]);
        assert_eq!(im.get_pixel(639, 359).0, [1, 1, 0]);
        assert_eq!(im.get_pixel(320, 180).0, [0, 1, 1]);
    }
}
