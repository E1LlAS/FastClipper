use super::super::*;
use crate::edit::studio::{
    Frame, Result,
    render::{Renderer, Scene},
};
use crossbeam_channel::{Receiver, Sender, bounded};
use std::hash::{Hash, Hasher};

struct Request {
    scene: Scene,
    frame: Frame,
    stock: Option<Frame>,
    stamp: u64,
    at: f64,
}
struct Worker {
    send: Sender<Request>,
    recv: Receiver<(u64, f64, Result<Frame>)>,
    stop: Arc<AtomicBool>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}
impl Worker {
    fn new(ctx: &egui::Context) -> Self {
        let (send, jobs) = bounded::<Request>(1);
        let (results, recv) = bounded(2);
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut renderer = Renderer::new(true);
            while let Ok(request) = jobs.recv() {
                if cancelled.load(Ordering::Relaxed) {
                    break;
                }
                let result = match &mut renderer {
                    Ok(r) => r.frame(
                        &request.scene,
                        &request.frame,
                        request.stock.as_ref(),
                        &cancelled,
                    ),
                    Err(message) => Err(message.clone()),
                };
                if results.send((request.stamp, request.at, result)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self { send, recv, stop }
    }
}
#[derive(Default)]
pub(in crate::editor_ui) struct Preview {
    worker: Option<Worker>,
    requested: Option<u64>,
    displayed: Option<u64>,
    revision: u64,
    pub(in crate::editor_ui) image: Option<Frame>,
    texture: Option<TextureHandle>,
    error: Option<String>,
    at: f64,
}
impl Preview {
    pub fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }
    fn render(
        &mut self,
        ctx: &egui::Context,
        scene: Scene,
        frame: &Frame,
        stock: Option<&Frame>,
        at: f64,
    ) -> bool {
        let worker = self.worker.get_or_insert_with(|| Worker::new(ctx));
        let mut updated = false;
        for (stamp, at, result) in worker.recv.try_iter() {
            self.displayed = Some(stamp);
            self.at = at;
            updated = true;
            match result {
                Ok(img) => {
                    let color = ColorImage::from_rgb([img.0, img.1], &img.2);
                    if let Some(texture) = &mut self.texture {
                        texture.set(color, TextureOptions::LINEAR)
                    } else {
                        self.texture =
                            Some(ctx.load_texture("studio-preview", color, TextureOptions::LINEAR));
                    }
                    self.image = Some(img);
                    self.error = None;
                }
                Err(reason) => {
                    self.error = Some(reason);
                    self.image = None;
                    self.texture = None;
                }
            }
        }
        let mut hash = std::hash::DefaultHasher::new();
        self.revision.hash(&mut hash);
        format!("{scene:?}").hash(&mut hash);
        let key = hash.finish();
        if self.requested != Some(key) && !worker.send.is_full() {
            let req = Request {
                scene,
                frame: frame.clone(),
                stock: stock.cloned(),
                stamp: key,
                at,
            };
            if worker.send.try_send(req).is_ok() {
                self.requested = Some(key)
            } else {
                self.error = Some(crate::t("Не удалось подготовить предпросмотр.").into());
            }
        }
        if self.displayed != Some(key) && self.error.is_none() {
            ctx.request_repaint_after(std::time::Duration::from_millis(32));
        }
        updated
    }
}
impl EditorUi {
    pub(in crate::editor_ui) fn studio_preview(
        &mut self,
        ui: &Ui,
        p: &Pal,
        r: Rect,
        at: f64,
    ) -> Option<f64> {
        if !self.e.studio.needs_frames() {
            if self.studio.preview.worker.is_some() {
                self.studio.preview = Default::default();
                self.blur_preview.invalidate();
            }
            return Some(at);
        }
        let frame = self.frame_img.as_ref()?;
        let (w, h) = self.e.out_size();
        let density = ui.ctx().pixels_per_point();
        let k = (r.width() * density / w as f32)
            .min(r.height() * density / h as f32)
            .min(1.)
            .min(1080. / w.max(h) as f32);
        let size = (
            ((w as f32 * k).round() as usize).max(4),
            ((h as f32 * k).round() as usize).max(4),
        );
        let scene = Scene::new(&self.e, at, size, true);
        let preview = &mut self.studio.preview;
        if preview.render(ui.ctx(), scene, frame, self.stock_img.as_ref(), at) {
            self.blur_preview.invalidate();
        }
        let painter = ui.painter_at(r);
        if let Some(texture) = &preview.texture {
            painter.image(
                texture.id(),
                r,
                Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                Color32::WHITE,
            );
            Some(preview.at)
        } else {
            let label = preview.error.as_deref().unwrap_or(crate::t("Готовлю предпросмотр…"));
            let galley = painter.layout(
                label.to_owned(),
                w::fb(12.),
                Color32::WHITE,
                (r.width() - 16.).max(40.),
            );
            painter.galley(r.center() - galley.size() * 0.5, galley, p.muted);
            None
        }
    }
}
