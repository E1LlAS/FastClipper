//! Keep UltraFace on the same isolated, cancellable WinML transport as
//! person tracking. The editor still uses Seeta when no model is installed.
use super::*;
use crate::edit::studio::models::{Model, Network};

pub(super) struct Engine {
    network: Network,
}

impl Engine {
    pub(super) fn open() -> Option<Self> {
        if !crate::performance::allow_gpu() || !Model::UltraFace.verify() {
            return None;
        }
        Some(Self {
            network: Network::load(Model::UltraFace, &Model::UltraFace.path(), true),
        })
    }
    pub(super) fn device(&self) -> &'static str {
        self.network.device()
    }
    pub(super) fn faces(
        &mut self,
        pixels: &[u8],
        w: usize,
        h: usize,
        current: &dyn Fn() -> bool,
    ) -> Result<Vec<Face>, String> {
        let mut data = Vec::with_capacity(640 * 480 * 3);
        for y in 0..480 {
            let row = y * h / 480 * w;
            for x in 0..640 {
                data.push((pixels[row + x * w / 640] as f32 - 127.) / 128.);
            }
        }
        data.extend_from_within(..);
        data.extend_from_within(..640 * 480);
        let values = self
            .network
            .predict_while(&data, [1, 3, 480, 640], 17640 * 6, current)?;
        let (scores, boxes) = values.split_at(17640 * 2);
        let mut indices: Vec<_> = (0..17640).filter(|i| scores[2 * i + 1] >= 0.73).collect();
        indices.sort_unstable_by(|a, b| scores[2 * b + 1].total_cmp(&scores[2 * a + 1]));
        let mut result: Vec<Face> = Vec::new();
        for i in indices {
            let rect = &boxes[i * 4..i * 4 + 4];
            let x = rect[0].clamp(0., 1.) * W as f32;
            let y = rect[1].clamp(0., 1.) * H as f32;
            let w = rect[2].clamp(0., 1.) * W as f32 - x;
            let h = rect[3].clamp(0., 1.) * H as f32 - y;
            if w < 7. || h < 9. {
                continue;
            }
            if result.iter().any(|f| {
                let area = ((x + w).min(f.x + f.w) - x.max(f.x)).max(0.)
                    * ((y + h).min(f.y + f.h) - y.max(f.y)).max(0.);
                area > 0.22 * (w * h + f.w * f.h)
            }) {
                continue;
            }
            result.push(Face {
                frame: 0,
                x,
                y,
                w,
                h,
            });
            if result.len() == 32 {
                break;
            }
        }
        Ok(result)
    }
}
