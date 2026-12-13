use super::*;

/// Старт по времени исходника. Изменение границ клипа не сдвигает смену сцен.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrameScene {
    pub at: f64,
    pub rects: Vec<FrameRect>,
}

impl Edit {
    pub fn save_scene(&mut self) {
        if let Some(scene) = self.scenes.get_mut(self.scene) {
            scene.rects.clone_from(&self.rects);
        }
    }
    pub fn scene_at(&self, at: f64) -> usize {
        self.scenes
            .partition_point(|s| s.at <= at + 1e-7)
            .saturating_sub(1)
    }
    pub fn select_scene(&mut self, at: f64) -> bool {
        if self.mode != "split" || self.scenes.is_empty() {
            return false;
        }
        let index = self.scene_at(at);
        if index == self.scene {
            return false;
        }
        self.save_scene();
        self.scene = index;
        self.rects.clone_from(&self.scenes[index].rects);
        self.active = self.active.min(self.rects.len() - 1);
        true
    }
    pub fn can_split_scene(&self, at: f64) -> bool {
        let gap = 1. / 30. - 1e-7;
        self.mode == "split"
            && !self.rects.is_empty()
            && at >= self.a + gap
            && at <= self.b - gap
            && self.scenes.iter().all(|s| (at - s.at).abs() >= gap)
    }
    pub fn split_scene(&mut self, at: f64) -> bool {
        if !self.can_split_scene(at) {
            return false;
        }
        if self.scenes.is_empty() {
            self.scenes.push(FrameScene {
                at: 0.,
                rects: self.rects.clone(),
            });
        }
        self.select_scene(at);
        self.save_scene();
        self.scene += 1;
        self.scenes.insert(
            self.scene,
            FrameScene {
                at,
                rects: self.rects.clone(),
            },
        );
        true
    }
    pub fn merge_scene(&mut self) {
        if self.scene == 0 || self.scene >= self.scenes.len() {
            return;
        }
        self.scenes.remove(self.scene);
        self.scene -= 1;
        self.rects.clone_from(&self.scenes[self.scene].rects);
        self.active = 0;
        if self.scenes.len() == 1 {
            self.scenes.clear();
        }
    }
    pub(super) fn preset_scenes(&self) -> Vec<FrameScene> {
        if self.scenes.is_empty() {
            return vec![];
        }
        self.scenes
            .iter()
            .enumerate()
            .skip(self.scene_at(self.a))
            .take_while(|(_, s)| s.at < self.b)
            .map(|(i, s)| FrameScene {
                at: (s.at - self.a).max(0.),
                rects: if i == self.scene {
                    self.rects.clone()
                } else {
                    s.rects.clone()
                },
            })
            .collect()
    }
    pub(super) fn load_scenes(&mut self, saved: &[FrameScene]) {
        for sc in saved {
            if !(1..=4).contains(&sc.rects.len())
                || !sc.at.is_finite()
                || sc.at < 0.
                || sc.at >= self.span()
            {
                continue;
            }
            let at = if self.scenes.is_empty() {
                0.
            } else {
                self.a + sc.at
            };
            if self.scenes.last().is_some_and(|last| last.at >= at) {
                continue;
            }
            self.rects.clone_from(&sc.rects);
            self.refit();
            self.scenes.push(FrameScene {
                at,
                rects: self.rects.clone(),
            });
        }
        if let Some(s) = self.scenes.first() {
            self.rects.clone_from(&s.rects);
            self.active = 0;
        }
        if self.scenes.len() == 1 {
            self.scenes.clear();
        }
    }

    pub(super) fn scene_graph(&self, mh: u32) -> String {
        // Границы считаем после вырезок в кадрах, чтобы стык не дублировал кадр.
        let mut spans: Vec<(u64, &[FrameRect])> = Vec::new();
        for (i, sc) in self.scenes.iter().enumerate().skip(self.scene_at(self.a)) {
            if sc.at >= self.b {
                break;
            }
            let frame = (self.cm((sc.at - self.a).max(0.)) * 30. - 0.00001).ceil() as u64;
            if spans.last().is_some_and(|(at, _)| *at == frame) {
                spans.pop();
            }
            spans.push((
                frame,
                if i == self.scene {
                    &self.rects
                } else {
                    &sc.rects
                },
            ));
        }
        if spans.len() < 2 {
            return self.split_graph(mh, spans.first().map_or(&self.rects[..], |s| s.1));
        }
        let n = spans.len();
        let tags = |prefix: &str| (0..n).map(|i| format!("[{prefix}{i}]")).collect::<String>();
        let mut graph = format!("[0:v]fps=30,split={n}{}", tags("raw"));
        for (i, (start, frames)) in spans.iter().enumerate() {
            let end = spans
                .get(i + 1)
                .map(|s| format!(":end_frame={}", s.0))
                .unwrap_or_default();
            let part = self
                .split_graph(mh, frames)
                .replace("[", &format!("[s{i}_"));
            graph += &format!(
                ";[raw{i}]trim=start_frame={start}{end},setpts=PTS-STARTPTS[s{i}_0:v];{part};[s{i}_m]setsar=1[done{i}]"
            );
        }
        graph + &format!(";{}concat=n={n}:v=1:a=0[m]", tags("done"))
    }
    fn split_graph(&self, mh: u32, rects: &[FrameRect]) -> String {
        let n = rects.len();
        let cam = rects
            .iter()
            .position(|r| r.name.to_lowercase().contains("камер"));
        let skin = |k: usize| {
            if Some(k) == cam {
                self.look.skin_filter().map(|f| f + ",").unwrap_or_default()
            } else {
                String::new()
            }
        };
        let mut parts = if n == 1 {
            vec!["[0:v]null[i0]".to_string()]
        } else {
            vec![format!(
                "[0:v]split={n}{}",
                (0..n).map(|k| format!("[i{k}]")).collect::<String>()
            )]
        };
        let last = rects.len() - 1;
        for (k, (r, h)) in rects.iter().zip(Self::rect_heights(rects, mh)).enumerate() {
            if r.shape != FrameShape::Rect {
                let input = format!("[i{k}]{},{}", self.px(r.rect), skin(k));
                let fit = r.free.then(|| self.crop_size(r.rect));
                parts.push(r.shape.shaped_graph(
                    &input,
                    &format!("p{k}"),
                    (1080, h),
                    fit,
                    true,
                    if !r.free || n == 1 {
                        "(H-h)/2"
                    } else if k < last {
                        "H-h"
                    } else {
                        "0"
                    },
                ));
            } else if r.free {
                // прижата к соседней части: камера сверху – вниз, нижняя – вверх
                let oy = if n == 1 {
                    "(H-h)/2"
                } else if k < last {
                    "H-h"
                } else {
                    "0"
                };
                // область целиком по центру, фон — она же: увеличена до краёв, отзеркалена и сильно размыта
                // boxblur не берёт радиус больше половины меньшей стороны, поэтому фон не ниже 32 точек
                let q = even(h as f64 / 4.0).max(32);
                parts.push(format!(
                            "[i{k}]{},{}split[fa{k}][fb{k}];[fa{k}]scale=270:{q}:force_original_aspect_ratio=increase,crop=270:{q},hflip,boxblur=8:2,scale=1080:{h}:flags=bilinear,eq=brightness=-0.08[bg{k}];[fb{k}]scale=1080:{h}:force_original_aspect_ratio=decrease:flags=lanczos[fg{k}];[bg{k}][fg{k}]overlay=(W-w)/2:{oy},setsar=1[p{k}]",
                            self.px(r.rect),
                            skin(k)
                        ));
            } else {
                parts.push(format!(
                    "[i{k}]{},{}scale=1080:{h}:flags=lanczos,setsar=1[p{k}]",
                    self.px(r.rect),
                    skin(k)
                ));
            }
        }
        if n == 1 {
            parts.push("[p0]null[m]".into());
        } else {
            parts.push(format!(
                "{}vstack=inputs={n}[m]",
                (0..n).map(|k| format!("[p{k}]")).collect::<String>()
            ));
        }
        parts.join(";")
    }
}
