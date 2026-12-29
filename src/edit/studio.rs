//! Optional editor tracks share the same source clock and undo snapshots as Edit.
//! Cached samples never enter a preset or the diagnostics log.
use super::{Edit, Rect4};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering::Relaxed},
    time::Instant,
};

pub(crate) mod follow;
pub(crate) mod keys;
pub(crate) mod models;
mod pipe;
pub(crate) mod portrait;
pub(crate) mod privacy;
mod remap;
pub(crate) mod render;
pub(crate) mod stems;

pub(crate) type Result<T> = std::result::Result<T, String>;
pub(crate) type Frame = (usize, usize, Vec<u8>);
pub(crate) const WHOLE: Rect4 = [0., 0., 1., 1.];

pub(crate) fn check(stop: &AtomicBool) -> Result<()> {
    if stop.load(Relaxed) {
        Err("Остановлено.".to_owned())
    } else {
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(default)]
pub(crate) struct Studio {
    pub tracks: Vec<keys::Track>,
    pub follows: Vec<follow::PathTrack>,
    pub privacy: privacy::Shield,
    pub cutouts: Vec<portrait::Cutout>,
    pub mix: Option<stems::Mix>,
}

impl Studio {
    // Called by undo polling on every frame. Avoid converting long motion
    // tracks and OCR coordinates to strings, and exclude masks from the
    // identity of the source layout that produced them.
    pub(crate) fn fingerprint(&self, visual_only: bool) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::hash::DefaultHasher::new();
        for t in &self.tracks {
            if visual_only && !matches!(t.target, keys::Target::Frame(_)) {
                continue;
            }
            t.target.title().hash(&mut h);
            (t.param as u8).hash(&mut h);
            h.write_usize(t.keys.len());
            for k in &t.keys {
                h.write_u64(k.at.to_bits());
                h.write_u64(k.value.to_bits());
                h.write_u8(k.curve as u8);
            }
        }
        format!("{:?}", self.cutouts).hash(&mut h);
        h.write_usize(self.follows.len());
        for track in &self.follows {
            h.write_usize(track.slot);
            h.write_u64(track.from.to_bits());
            h.write_u64(track.to.to_bits());
            h.write_usize(track.points.len());
            for point in &track.points {
                h.write_u64(point.at.to_bits());
                h.write_u8(point.cut as u8);
                for x in point.crop {
                    h.write_u64(x.to_bits());
                }
            }
        }
        if !visual_only {
            format!("{:?}", self.mix).hash(&mut h);
            h.write_u8(self.privacy.style as u8);
            h.write_u64(self.privacy.strength.to_bits());
            h.write_usize(self.privacy.areas.len());
            for a in &self.privacy.areas {
                h.write_u8(a.kind as u8);
                h.write_u8(a.edited as u8);
                if let Some(key) = &a.layout {
                    key.hash(&mut h);
                }
                h.write_u64(a.from.to_bits());
                h.write_u64(a.to.to_bits());
                h.write_usize(a.points.len());
                for (time, rect) in &a.points {
                    h.write_u64(time.to_bits());
                    for x in rect {
                        h.write_u64(x.to_bits());
                    }
                }
            }
        }
        h.finish()
    }

    pub(crate) fn empty(&self) -> bool {
        self.tracks.is_empty()
            && self.follows.is_empty()
            && self.privacy.areas.is_empty()
            && self.cutouts.is_empty()
            && self.mix.is_none()
    }
    pub(crate) fn needs_frames(&self) -> bool {
        !self.cutouts.is_empty()
            || !self.follows.is_empty()
            || self
                .tracks
                .iter()
                .any(|k| matches!(k.target, keys::Target::Frame(_)))
    }
}
impl Edit {
    pub(crate) fn studio_assets(&self) -> Vec<PathBuf> {
        self.studio
            .cutouts
            .iter()
            .filter_map(|c| cache_path(&c.key, "fcm").ok())
            .chain(
                self.studio
                    .mix
                    .iter()
                    .filter_map(|m| cache_path(&m.key, "wav").ok()),
            )
            .collect()
    }
    pub(crate) fn studio_can_split(&self) -> bool {
        self.studio.empty()
    }
    pub(crate) fn studio_inherit(
        &mut self,
        camera: bool,
        volume: bool,
        overlays: bool,
        blur: bool,
    ) {
        use keys::Target::*;
        self.studio.tracks.retain(|t| match t.target {
            Frame(_) => camera,
            Sound => volume,
            Label(_) | Banner(_) => overlays,
            Blur(_) => blur,
        });
    }
}
pub(crate) struct Work<'a> {
    pub stop: &'a AtomicBool,
    pub step: &'a dyn Fn(String),
    pub start: Instant,
}
impl Work<'_> {
    pub fn progress(&self, label: &str, done: usize, total: usize) -> Result<()> {
        check(self.stop)?;
        let fraction = (done as f64 / total.max(1) as f64).min(1.);
        let eta = self.start.elapsed().as_secs_f64() * (1. - fraction) / fraction.max(1e-8);
        let suffix = if done > 0 && eta.is_finite() && done < total {
            let eta = eta.round() as usize;
            crate::tf!(" · осталось ≈ {}:{:02}", eta / 60, eta % 60)
        } else {
            String::new()
        };
        (self.step)(crate::tf!(
            "{label} · {} из {total} · {:.0}%{suffix}",
            done,
            fraction * 100.
        ));
        Ok(())
    }
}
pub(super) struct TempFile(PathBuf);
impl TempFile {
    fn new(dir: &Path) -> Self {
        Self(dir.join(format!("fc-{:032x}.part", rand::random::<u128>())))
    }
    fn create(&self) -> Result<fs::File> {
        fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&self.0)
            .map_err(|e| crate::store::disk_hint(&e))
    }
    fn publish(self, path: &Path) -> Result<()> {
        fs::rename(&self.0, path).map_err(|e| crate::store::disk_hint(&e))
    }
}
impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Cache entries are only addressed by generated hexadecimal keys, never
/// by arbitrary paths from a project. Purging cache doesn't modify media.
fn cache_path(key: &str, ext: &str) -> Result<PathBuf> {
    if key.len() != 64 || !key.bytes().all(|v| v.is_ascii_hexdigit()) {
        return Err(crate::t("Проверь данные обработки в проекте.").into());
    }
    Ok(crate::storage::cache()
        .join("editor")
        .join(format!("{key}.{ext}")))
}
pub(crate) fn source_key(e: &Edit, spec: &str) -> Result<String> {
    use sha2::{Digest, Sha256};
    let metadata = fs::metadata(&e.path).map_err(|_| crate::t("Исходное видео недоступно."))?;
    let time = metadata
        .modified()
        .map_err(|_| crate::t("Не удалось проверить исходное видео."))?;
    Ok(format!(
        "{:x}",
        Sha256::digest(format!("{}:{}:{time:?}:{spec}", e.path, metadata.len()))
    ))
}

pub(crate) fn clip_bounds(e: &Edit, start: f64, end: f64) -> Result<(f64, f64)> {
    if !(start.is_finite() && end.is_finite() && start >= 0. && start < end && end <= e.dur + 1e-5)
    {
        return Err(crate::t("Проверь границы отрезка.").into());
    }
    Ok((start, end))
}

fn rect_valid(r: Rect4) -> bool {
    r.iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v)) && r[2] > r[0] && r[3] > r[1]
}
pub(crate) fn between(a: Rect4, b: Rect4, u: f64) -> Rect4 {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * u.clamp(0., 1.))
}
pub(crate) fn area(r: Rect4) -> f64 {
    (r[2] - r[0]).max(0.) * (r[3] - r[1]).max(0.)
}
fn intersection(a: Rect4, b: Rect4) -> f64 {
    area([
        a[0].max(b[0]),
        a[1].max(b[1]),
        a[2].min(b[2]),
        a[3].min(b[3]),
    ])
}
fn union(a: Rect4, b: Rect4) -> Rect4 {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}
fn center(r: Rect4) -> [f64; 2] {
    [(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5]
}
fn fit_rect(center: [f64; 2], size: [f64; 2], bounds: Rect4) -> Rect4 {
    let mut r = bounds;
    for i in 0..2 {
        let side = size[i].min(bounds[i + 2] - bounds[i]).max(0.);
        r[i] = (center[i] - side * 0.5).clamp(bounds[i], (bounds[i + 2] - side).max(bounds[i]));
        r[i + 2] = (r[i] + side).min(bounds[i + 2]);
    }
    r
}

#[cfg(test)]
mod tests;
