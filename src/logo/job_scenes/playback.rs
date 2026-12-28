//! A short local, silent contact strip from a successfully published MP4.
//! No desktop readback, file cache, audio, or decoding in the UI thread.
use super::*;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const W: usize = 96;
const H: usize = 54;
const FPS: usize = 10;
const FRAMES: usize = 2 * FPS;
const FRAME_BYTES: usize = W * H * 3;
const LIMIT: Duration = Duration::from_secs(3);

pub(super) struct Frame {
    pub texture: egui::TextureId,
    pub uv: Rect,
    pub phase: f32,
}

fn decode(file: &Path, cancel: &AtomicBool) -> Option<egui::ColorImage> {
    if cancel.load(Ordering::Acquire) || !file.is_file() { return None; }
    let path = file.to_str()?;
    let filter = format!(
        "fps={FPS},scale={W}:{H}:force_original_aspect_ratio=decrease,pad={W}:{H}:(ow-iw)/2:(oh-ih)/2,setsar=1"
    );
    let count = FRAMES.to_string();
    let mut child = crate::ff::spawn(&[
        "-nostdin", "-protocol_whitelist", "file", "-threads", "1", "-filter_threads", "1",
        "-f", "mov", "-i", path, "-map", "0:v:0", "-an", "-sn", "-dn", "-t", "2",
        "-frames:v", &count, "-vf", &filter, "-threads:v", "1", "-f", "rawvideo",
        "-pix_fmt", "rgb24", "pipe:1"
    ], true).ok()?;
    let Some(output) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return None;
    };
    // Read concurrently: even a two-second strip exceeds a Windows pipe buffer.
    let bytes = std::thread::scope(|scope| {
        let reader = std::thread::Builder::new().name("fastik-strip-reader".into()).spawn_scoped(scope, move || {
            let mut raw = Vec::with_capacity(FRAMES * FRAME_BYTES);
            output.take((FRAMES * FRAME_BYTES) as u64).read_to_end(&mut raw).ok()?;
            Some(raw)
        });
        let start = Instant::now();
        let ok = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.success(),
                Ok(None) if reader.is_ok() && !cancel.load(Ordering::Acquire) && start.elapsed() < LIMIT =>
                    std::thread::sleep(Duration::from_millis(20)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
            }
        };
        let raw = reader.ok()?.join().ok()??;
        (ok && !cancel.load(Ordering::Acquire)).then_some(raw)
    })?;
    if bytes.len() < 2 * FRAME_BYTES || bytes.len() % FRAME_BYTES != 0 { return None; }
    Some(egui::ColorImage::from_rgb([W, H * (bytes.len() / FRAME_BYTES)], &bytes))
}

#[derive(Clone)]
struct Playback {
    event: Instant,
    cancel: Arc<AtomicBool>,
    pending: crossbeam_channel::Receiver<egui::ColorImage>,
    atlas: Option<(egui::TextureHandle, f64)>,
}

fn frame_uv(index: usize, total: usize) -> Rect {
    // Half-texel inset prevents linear filtering from bleeding into the next frame.
    let h = (total * H) as f32;
    Rect::from_min_max(pos2(0.5 / W as f32, (index as f32 * H as f32 + 0.5) / h),
        pos2(1. - 0.5 / W as f32, ((index + 1) as f32 * H as f32 - 0.5) / h))
}

impl Playback {
    fn start(event: Instant, file: PathBuf) -> Option<Self> {
        let (tx, pending) = crossbeam_channel::bounded(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        std::thread::Builder::new().name("fastik-clip".into()).spawn(move || {
            if let Some(strip) = decode(&file, &stop) && !stop.load(Ordering::Acquire) {
                let _ = tx.try_send(strip);
            }
        }).ok()?;
        Some(Self { event, cancel, pending, atlas: None })
    }

    fn frame(&mut self, ctx: &egui::Context, now: f64) -> Option<Frame> {
        if self.atlas.is_none() && let Ok(strip) = self.pending.try_recv() {
            self.atlas = Some((ctx.load_texture("fastik-preview", strip, egui::TextureOptions::LINEAR), now));
        }
        let (atlas, start) = self.atlas.as_ref()?;
        let n = atlas.size()[1] / H;
        // One screening per event. Hold the final image during the nod and
        // closing gesture instead of rewinding the progress bar.
        let index = (((now - start).max(0.) * FPS as f64) as usize).min(n.checked_sub(1)?);
        Some(Frame { texture: atlas.id(), uv: frame_uv(index, n), phase: (index + 1) as f32 / n as f32 })
    }
}

fn playback_id() -> egui::Id { egui::Id::unique("fastik_screen_playback") }

pub(super) fn cancel(ctx: &egui::Context) {
    let id = playback_id();
    ctx.data_mut(|d| {
        if let Some(old) = d.get_temp::<Playback>(id) {
            old.cancel.store(true, Ordering::Release);
            d.remove::<Playback>(id);
        }
    });
}

/// Replacement, timeout, hidden window or opt-out drop the texture and disconnect
/// the old result channel before accepting another clip.
pub(super) fn poll(ctx: &egui::Context, now: f64, event: Option<Instant>, file: Option<PathBuf>) -> Option<Frame> {
    let id = playback_id();
    let mut current = ctx.data(|d| d.get_temp::<Playback>(id));
    if current.as_ref().is_some_and(|p| Some(p.event) != event) {
        cancel(ctx);
        current = None;
    }
    let mut changed = false;
    if let Some((at, path)) = event.zip(file) {
        current = Playback::start(at, path);
        changed = true;
    }
    let playback = current.as_mut()?;
    let loaded = playback.atlas.is_some();
    let frame = playback.frame(ctx, now);
    if changed || (!loaded && playback.atlas.is_some()) {
        ctx.data_mut(|d| d.insert_temp(id, playback.clone()));
    }
    frame
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hiding_the_header_cancels_pending_decode_and_drops_the_receiver() {
        let ctx = egui::Context::default();
        let (sender, pending) = crossbeam_channel::bounded(1);
        let stop = Arc::new(AtomicBool::new(false));
        ctx.data_mut(|d| d.insert_temp(playback_id(), Playback {
            event: Instant::now(), cancel: stop.clone(), pending, atlas: None,
        }));
        cancel(&ctx);
        assert!(stop.load(Ordering::Acquire));
        let frame = egui::ColorImage::filled([1, 1], Color32::BLACK);
        assert!(matches!(sender.try_send(frame), Err(crossbeam_channel::TrySendError::Disconnected(_))));
        assert!(ctx.data(|d| d.get_temp::<Playback>(playback_id())).is_none());
    }

    #[test]
    fn strip_uv_never_crosses_frame_boundaries() {
        for i in 0..FRAMES {
            let uv = frame_uv(i, FRAMES);
            assert!(uv.top() > i as f32 / FRAMES as f32);
            assert!(uv.bottom() < (i+1) as f32 / FRAMES as f32);
        }
    }

    #[test]
    #[ignore = "requires a synthetic moving MP4 at FC_SYNTHETIC_FASTIK_MP4"]
    fn synthetic_published_clip_is_moving_muted_and_bounded() {
        let file = PathBuf::from(std::env::var_os("FC_SYNTHETIC_FASTIK_MP4").unwrap());
        assert!(decode(&file, &AtomicBool::new(true)).is_none());
        let image = decode(&file, &AtomicBool::new(false)).expect("synthetic MP4");
        assert_eq!(image.size, [W, H * FRAMES]);
        assert_ne!(&image.pixels[..W*H], &image.pixels[W*H*5..W*H*6]);

        let ctx = egui::Context::default();
        let at = Instant::now();
        let _ = poll(&ctx, 0., Some(at), Some(file));
        let first = loop {
            if let Some(frame) = poll(&ctx, 0., Some(at), None) { break frame; }
            assert!(at.elapsed() < LIMIT + Duration::from_secs(1), "no preview");
            std::thread::sleep(Duration::from_millis(15));
        };
        let second = poll(&ctx, 0.2, Some(at), None).unwrap();
        assert_eq!(first.texture, second.texture);
        assert!(first.uv.bottom() < second.uv.top());
        let end = poll(&ctx, 2.25, Some(at), None).unwrap();
        assert_eq!(end.phase, 1.);
        assert_eq!(end.uv, frame_uv(FRAMES - 1, FRAMES));
        assert!(poll(&ctx, 0.3, None, None).is_none());
        assert!(poll(&ctx, 0.4, Some(at), None).is_none(), "must not replay a cleared clip");
    }
}
