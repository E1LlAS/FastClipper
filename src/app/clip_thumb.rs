//! Library stills are always landscape, independent of export and editor framing.
use super::{App, Thumb};
use crate::store::{self, Clip};
mod watch;
use image::DynamicImage;
use std::{path::Path, sync::atomic::AtomicBool, time::Duration};
pub(super) use watch::Watch;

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

impl App {
    /// Ставит кадр клипа в очередь, если его ещё нет: кадр берётся один раз и хранится на диске.
    pub(super) fn want_thumb(&mut self, c: &Clip) {
        // неудачу не запоминаем навсегда: кадр мог не получиться, пока программа для видео ещё скачивалась
        // A visible row is a cache access even when a thumbnail is already ready.
        if self.thumbs.contains_key(&c.id) {
            self.thumb_lru.retain(|id| id != &c.id);
            self.thumb_lru.push_back(c.id.clone());
        }
        if let Some(Thumb::Ready(_, Some(revision))) = self.thumbs.get(&c.id) {
            self.video_watch.visible(self.editor.ctx(), c, revision);
        }
        let changed = matches!(self.thumbs.get(&c.id), Some(Thumb::Ready(_, revision))
            if c.tracked_video().is_some() && c.video_revision().is_some() && revision.as_deref() != c.video_revision());
        match self.thumbs.get(&c.id) {
            Some(Thumb::Loading | Thumb::Ready(..)) if !changed => return,
            Some(Thumb::Failed(at)) => {
                let retry = Duration::from_secs(if c.tracked_video().is_some() { 4 } else { 15 });
                if let Some(wait) = retry.checked_sub(at.elapsed()) {
                    self.editor.ctx().request_repaint_after(wait);
                    return;
                }
            }
            _ => {}
        }
        // Decode only a few rows at once; visible rows are retried after each
        // worker requests a repaint. Never evict a running worker.
        if self.thumb_pending.contains(&c.id) || self.thumb_pending.len() >= 4 {
            return;
        }
        while self.thumbs.len() >= 96 {
            let Some(i) = self.thumb_lru.iter().position(|id| {
                id != &c.id && self.thumbs.get(id).is_some_and(|t| !matches!(t, Thumb::Loading))
            }) else {
                break;
            };
            if let Some(id) = self.thumb_lru.remove(i) {
                self.thumbs.remove(&id);
            }
        }
        self.thumb_lru
            .retain(|id| id != &c.id && self.thumbs.contains_key(id));
        self.thumb_lru.push_back(c.id.clone());
        self.thumb_pending.insert(c.id.clone());
        self.thumbs.insert(c.id.clone(), Thumb::Loading);
        let paths = candidates(c);
        let tracked = c
            .tracked_video()
            .map(|_| (self.store.clone(), self.eng.reviews.clone(), c.clone()));
        let (id, dur, tx, ctx) = (
            c.id.clone(),
            c.duration,
            self.thumb_tx.clone(),
            self.editor.ctx().clone(),
        );
        std::thread::spawn(move || {
            let preview = match tracked {
                Some((store, reviews, clip)) => load_tracked(&store, &reviews, &clip),
                None => Preview {
                    image: load(&id, dur, &paths),
                    id,
                    revision: None,
                    observed: None,
                },
            };
            let _ = tx.send(preview);
            ctx.request_repaint();
        });
    }

    pub(super) fn poll_thumbnails(&mut self) {
        for entry in self.video_watch.poll(self.editor.ctx()) {
            if matches!(self.thumbs.get(&entry.id),Some(Thumb::Ready(_, Some(current))) if current==&entry.revision)
            {
                self.thumbs.remove(&entry.id);
            }
        }
        let mut history_changed = false;
        // готовые кадры клипов из фоновых потоков
        while let Ok(Preview {
            id,
            image: img,
            observed,
            revision,
        }) = self.thumb_rx.try_recv()
        {
            self.thumb_pending.remove(&id);
            if !matches!(self.thumbs.get(&id), Some(Thumb::Loading)) {
                let _ = std::fs::remove_file(cache_path(&id, revision.as_deref()));
                continue;
            }
            if let (Some(info), Some(key)) = (observed, revision.as_deref()) {
                history_changed |= self
                    .history
                    .observe_video(&id, &info.path, key, info.seconds, info.bytes);
            }
            let t = match img {
                Some(ci) => Thumb::Ready(
                    self.editor
                        .ctx()
                        .load_texture(format!("thumb_{id}"), ci, egui::TextureOptions::LINEAR),
                    revision,
                ),
                None => Thumb::Failed(std::time::Instant::now()),
            };
            self.thumbs.insert(id, t);
        }
        if history_changed && let Err(error) = self.history.save() {
            self.say_err(crate::tf!(
                "Длительность обновлена, но историю не удалось сохранить. {error}"
            ));
        }
    }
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

fn choose(paths: &[String], mut decode: impl FnMut(&str) -> Option<DynamicImage>) -> Option<DynamicImage> {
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

struct Observation {
    path: String,
    seconds: f64,
    bytes: u64,
}

pub(super) struct Preview {
    observed: Option<Observation>,
    pub id: String,
    pub image: Option<egui::ColorImage>,
    pub revision: Option<String>,
}

// Probe changed local media on the existing thumbnail worker, not inside
// the UI frame or the catalog lock. Never attach a late probe to another file.
pub(super) fn load_tracked(shared: &store::Shared, reviews: &crate::review::Queue, clip: &Clip) -> Preview {
    let id = clip.id.clone();
    let unavailable = || Preview {
        id: id.clone(),
        image: None,
        revision: None,
        observed: None,
    };
    let Some(path) = clip.tracked_video() else {
        return unavailable();
    };
    let Ok((active, file)) = watch::playback(path, clip.alternate_video()) else {
        let paths = candidates(clip);
        // A readable link can still be displayed. Do not treat it as an owned
        // file or attach a new version to a row we cannot identify.
        let image = Path::new(path)
            .is_file()
            .then(|| load_cached(&cache_path(&id, None), clip.duration, &paths, false))
            .flatten();
        return Preview {
            id,
            image,
            revision: clip.video_revision().map(str::to_owned),
            observed: None,
        };
    };
    let paths = std::slice::from_ref(active);
    let revision = file.video_revision();
    let same_row = |c: &Clip| {
        c.id == id && c.src == clip.src && c.files == clip.files && c.tracked_video() == Some(path)
    };
    // A history entry is a snapshot. Its old key must never overwrite
    // a newer catalog row or trigger repeated probes of a verified file.
    let prior = shared.lock().unwrap().clips.iter().find(|c| same_row(c)).cloned();
    let observed = prior.as_ref().unwrap_or(clip);
    let mut duration = observed.duration;
    if observed.video_revision() != Some(&revision) {
        let Some(seconds) = crate::ff::import_video_duration(active).filter(|s| s.is_finite() && *s > 0.)
        else {
            return unavailable();
        };
        if !file.still_owned().unwrap_or(false) {
            return unavailable();
        }
        duration = seconds;
        if !sync_video(shared, reviews, observed, &revision, seconds) {
            return unavailable();
        }
    }
    let out = cache_path(&id, Some(&revision));
    let image = load_cached(&out, duration, paths, true);
    if !file.still_owned().unwrap_or(false) {
        return unavailable();
    }
    Preview {
        id,
        image,
        revision: Some(revision),
        observed: Some(Observation {
            path: path.clone(),
            seconds: duration,
            bytes: file.bytes(),
        }),
    }
}

/// Called with the pre-probe catalog snapshot on either path. Drop the
/// catalog guard before submitting to the queue, which takes the same lock.
pub(super) fn sync_video(
    shared: &store::Shared,
    reviews: &crate::review::Queue,
    observed: &Clip,
    revision: &str,
    seconds: f64,
) -> bool {
    let outcome = shared.lock().unwrap().sync_video(observed, revision, seconds);
    match outcome {
        Ok(store::VideoSync::Stale) => return false,
        Ok(store::VideoSync::Saved { review: true }) => {
            reviews.submit(shared, vec![observed.id.clone()]);
        }
        Ok(_) => {}
        Err(error) => store::note_catalog_error(&error),
    }
    true
}

fn cache_id(id: &str, revision: Option<&str>) -> String {
    match revision {
        Some(revision) => format!("{id}--{revision}"),
        None => id.to_owned(),
    }
}

pub(super) fn cache_path(id: &str, revision: Option<&str>) -> std::path::PathBuf {
    let key = store::safe_name(&cache_id(id, revision));
    store::cache_dir().join("thumbs").join(format!("{key}.jpg"))
}

pub(super) fn load(id: &str, dur: f64, paths: &[String]) -> Option<egui::ColorImage> {
    load_cached(&cache_path(id, None), dur, paths, true)
}

fn load_cached(out: &Path, dur: f64, paths: &[String], allow_cached: bool) -> Option<egui::ColorImage> {
    std::fs::create_dir_all(out.parent()?).ok()?;
    let im = load_still(out, dur, paths, allow_cached)?;
    let rgb = im.to_rgb8();
    Some(egui::ColorImage::from_rgb(
        [SIZE.0 as usize, SIZE.1 as usize],
        rgb.as_raw(),
    ))
}

fn load_still(out: &Path, dur: f64, paths: &[String], allow_cached: bool) -> Option<DynamicImage> {
    let old = if allow_cached && cache_is_fresh(out, paths) {
        image::open(out).ok()
    } else {
        None
    };
    if old.as_ref().is_some_and(wide) {
        return old;
    }
    // A legacy portrait thumbnail should not prevent trying the original.
    let at = if dur.is_finite() {
        (dur * 0.3).clamp(0., 20.)
    } else {
        0.
    };
    let time = format!("{at:.2}");
    let mut native = None;
    let result = choose(paths, |file| {
        if !Path::new(file).is_file() {
            return None;
        }
        let (image, pending) = decode_frame(file, &time, out).or_else(|| {
            if time == "0.00" {
                None
            } else {
                decode_frame(file, "0.00", out)
            }
        })?;
        // Wide candidates win immediately. Other temporary files are dropped
        // here, even if a later candidate succeeds or all retries fail.
        if wide(&image) {
            native = Some(pending);
        }
        Some(image)
    });
    let Some(image) = result else {
        return old.map(cover);
    };
    if let Some(pending) = native.or_else(|| encode_cover(&image, out))
        && std::fs::rename(pending.path(), out).is_ok()
    {
        crate::storage::remember(out);
    }
    Some(image)
}

fn cache_is_fresh(out: &Path, paths: &[String]) -> bool {
    let Ok(stamp) = out.metadata().and_then(|m| m.modified()) else {
        return false;
    };
    paths
        .iter()
        .filter_map(|path| Path::new(path).metadata().ok()?.modified().ok())
        .all(|modified| modified <= stamp)
}

fn decode_frame(file: &str, time: &str, out: &Path) -> Option<(DynamicImage, store::PendingFile)> {
    // Every attempt owns a fresh file. FFmpeg truncates that exact file in
    // place (-y, raw MJPEG), preserving the identity checked by PendingFile.
    let (pending, handle) = store::PendingFile::create(out, "jpg").ok()?;
    drop(handle);
    let result = crate::ff::run_stoppable(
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
            "-f",
            "mjpeg",
            pending.path().to_str()?,
        ],
        &AtomicBool::new(false),
        Duration::from_secs(8),
    );
    if !crate::ff::ok(&result) {
        return None;
    }
    Some((image::open(pending.path()).ok()?, pending))
}

fn encode_cover(im: &DynamicImage, out: &Path) -> Option<store::PendingFile> {
    let (pending, mut writer) = store::PendingFile::create(out, "jpg").ok()?;
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut writer, 92)
        .encode_image(im)
        .ok()?;
    Some(pending)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Requires FFmpeg. Run by the Windows media job."]
    fn failed_and_portrait_decodes_leave_only_the_final_thumbnail() {
        let d = crate::live::SessionDir::new("portrait-cache").unwrap();
        let file = d.0.join("phone.png");
        let bad = d.0.join("broken.png");
        std::fs::write(&bad, b"incomplete").unwrap();
        let out = d.0.join("cover.jpg");
        let paths = [
            bad.to_string_lossy().to_string(),
            file.to_string_lossy().to_string(),
        ];
        for (w, h) in [(180, 320), (320, 240), (320, 180)] {
            DynamicImage::new_rgb8(w, h).save(&file).unwrap();
            let im = load_still(&out, 0., &paths, false).expect("FFmpeg should decode the valid PNG after the broken image");
            assert!(wide(&im));
            assert!(wide(&image::open(&out).unwrap()));
            let names: Vec<_> = d.0.read_dir().unwrap().map(|f| f.unwrap().file_name()).collect();
            assert_eq!(names.len(), 3, "{names:?}");
        }
    }

    #[test]
    fn replacing_an_import_cannot_reuse_a_newer_thumbnail_for_an_older_file() {
        let first = cache_path("same", Some("1:2:1000:10:0"));
        let older = cache_path("same", Some("1:3:1000:5:0"));
        assert_ne!(first, older);
        assert_ne!(first, cache_path("same", None));
    }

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
                u8::from(!(2..638).contains(&x)),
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
