//! Empty frame margins are part of the shot, independent of subject masking,
//! the optional background video and effects on banners or other layers.
use super::{Edit, FrameShape, Src, even};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum EdgeFill {
    #[default]
    Blur,
    Black,
}

impl EdgeFill {
    pub(crate) fn blurred(&self) -> bool {
        matches!(self, Self::Blur)
    }

    /// The layer behind the foreground. Preserve its time base even for a
    /// solid background, so the finished clip has exactly the source frames.
    pub(super) fn filter(self, (w, h): (u32, u32), mirror: bool, shape: FrameShape, radius: u32) -> String {
        if self == Self::Black {
            return format!("scale={w}:{h}:flags=neighbor,drawbox=color=black:t=fill");
        }
        let bw = even(w as f64 / 4.).max(32);
        let bh = even(h as f64 / 4.).max(32);
        let flip = if mirror { "hflip," } else { "" };
        let base = format!(
            "scale={bw}:{bh}:force_original_aspect_ratio=increase,crop={bw}:{bh},{flip}boxblur={radius}:2"
        );
        if shape == FrameShape::Rect {
            format!("{base},scale={w}:{h}:flags=bilinear,eq=brightness=-0.08")
        } else {
            let shade = if shape.dim_backdrop() {
                "drawbox=color=black@0.14:t=fill,"
            } else {
                ""
            };
            format!("{base},eq=brightness=-0.08,{shade}scale={w}:{h}:flags=bilinear")
        }
    }

    pub(super) fn apply(self, layers: &mut [([f32; 4], Src)]) {
        if self == Self::Black {
            for (_, src) in layers {
                if matches!(src, Src::Blur | Src::Mirror(_) | Src::Backdrop(..)) {
                    *src = Src::Black;
                }
            }
        }
    }
}

impl Edit {
    pub(crate) fn set_blurred_edges(&mut self, blurred: bool) {
        let edges = if blurred { EdgeFill::Blur } else { EdgeFill::Black };
        if edges == self.edges {
            return;
        }
        self.localize_framing();
        self.edges = edges;
        self.save_scene();
    }

    pub(crate) fn has_edge_background(&self) -> bool {
        match self.mode.as_str() {
            "fit" | "wide" => true,
            "split" => self
                .rects
                .iter()
                .any(|r| r.free || r.shape != FrameShape::Rect || r.placement.is_some()),
            _ => self.shape != FrameShape::Rect,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fit() -> Edit {
        Edit {
            mode: "fit".into(),
            dur: 6.,
            b: 6.,
            size: (1920, 1080),
            ..Default::default()
        }
    }

    fn foreground(layers: &[([f32; 4], Src)]) -> Vec<([f32; 4], [f32; 4])> {
        layers
            .iter()
            .filter_map(|(dst, src)| match src {
                Src::Frame(uv) => Some((*dst, *uv)),
                _ => None,
            })
            .collect()
    }

    fn assert_black(e: &mut Edit) {
        let size = e.out_size();
        let on = e.regions(1080., 1920.);
        assert!(
            on.iter()
                .any(|(_, s)| matches!(s, Src::Blur | Src::Mirror(_) | Src::Backdrop(..)))
        );
        assert!(e.layout_graph(e.main_h()).contains("boxblur="));
        e.set_blurred_edges(false);
        let off = e.regions(1080., 1920.);
        assert!(
            off.iter()
                .all(|(_, s)| matches!(s, Src::Frame(_) | Src::Black | Src::Stock(_)))
        );
        assert!(off.iter().any(|(_, s)| matches!(s, Src::Black)));
        assert_eq!(foreground(&on), foreground(&off));
        assert_eq!(e.out_size(), size);
        let graph = e.layout_graph(e.main_h());
        assert!(graph.contains("black") && !graph.contains("boxblur"), "{graph}");
        e.set_blurred_edges(true);
        assert_eq!(foreground(&on), foreground(&e.regions(1080., 1920.)));
    }

    #[test]
    fn black_margins_preserve_the_same_crop_size_and_placement() {
        let mut e = fit();
        e.apply_layout(&crate::camfind::Layout::Full);
        assert_eq!(e.mode, "fit");
        assert_black(&mut e);
        e.set_placement(0, Some([0.38, 0.65, 0.7]));
        assert_black(&mut e);
        e.shape = FrameShape::Circle;
        assert_black(&mut e);
        e.set_placement(0, None);
        assert_black(&mut e);
        e.shape = FrameShape::Rect;
        e.set_framing("wide");
        e.crop = Some([0.2, 0., 0.8, 1.]);
        assert_black(&mut e);
        e.set_framing("split");
        e.rects[0].free = true;
        e.rects[0].rect = [0., 0., 1., 0.25];
        assert_black(&mut e);
        e.rects[0].placement = Some([0.43, 0.24, 0.78]);
        assert_black(&mut e);
    }

    #[test]
    fn edge_style_is_per_scene_and_survives_presets_and_draft_reopening() {
        for mode in ["fit", "split"] {
            let mut e = fit();
            e.set_framing(mode);
            if mode == "split" {
                e.rects[0].free = true;
            }
            assert!(e.split_scene(3.));
            e.set_blurred_edges(false);
            let draft: Edit = serde_json::from_slice(&serde_json::to_vec(&e).unwrap()).unwrap();
            let preset = serde_json::from_slice(&serde_json::to_vec(&e.to_preset("edges")).unwrap()).unwrap();
            let mut copied = fit();
            copied.apply_preset(&preset);
            for mut project in [draft, copied] {
                assert!(
                    project
                        .regions_at(1080., 1920., 0.5)
                        .iter()
                        .any(|(_, s)| matches!(s, Src::Blur | Src::Mirror(_)))
                );
                assert!(
                    project
                        .regions_at(1080., 1920., 4.)
                        .iter()
                        .any(|(_, s)| matches!(s, Src::Black))
                );
                let graph = project.scene_graph(project.main_h());
                assert!(graph.contains("black") && graph.contains("boxblur"), "{graph}");
                project.select_scene(0.);
                assert_eq!(project.edges, EdgeFill::Blur);
                project.select_scene(4.);
                assert_eq!(project.edges, EdgeFill::Black);
            }
        }
    }

    #[test]
    fn legacy_defaults_and_optional_preset_fields() {
        let mut before: Edit =
            serde_json::from_str(r#"{"mode":"fit","size":[1920,1080],"dur":6.0,"b":6.0}"#).unwrap();
        assert!(before.edges.blurred());
        assert!(serde_json::to_value(&before).unwrap().get("edges").is_none());
        assert!(before.split_scene(3.));
        before.set_blurred_edges(false);
        let mut new = fit();
        assert!(new.split_scene(2.));
        assert!(new.split_scene(4.));
        new.apply_edges_from(&before);
        for (t, expected) in [
            (0., EdgeFill::Blur),
            (2.1, EdgeFill::Blur),
            (4.1, EdgeFill::Black),
        ] {
            new.select_scene(t);
            assert_eq!(new.edges, expected);
        }
    }

    #[test]
    #[ignore = "requires local FFmpeg"]
    fn real_export_switches_edges_only_at_the_cut() {
        let mut e = Edit {
            mode: "fit".into(),
            size: (320, 180),
            dur: 1.,
            b: 1.,
            ..Default::default()
        };
        assert!(e.split_scene(0.5));
        e.set_blurred_edges(false);
        let graph = e.scene_graph(1920) + ";[m]scale=108:192:flags=neighbor,format=rgb24[proof]";
        let result = crate::ff::run(&[
            "-filter_complex_threads",
            "1",
            "-f",
            "lavfi",
            "-i",
            "color=lime:size=320x180:d=1:r=30",
            "-filter_complex",
            &graph,
            "-map",
            "[proof]",
            "-an",
            "-threads",
            "1",
            "-f",
            "rawvideo",
            "pipe:1",
        ]);
        assert!(
            crate::ff::ok(&result),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let stride = 108 * 192 * 3;
        assert_eq!(result.stdout.len(), 30 * stride);
        for (frame, rgb) in result.stdout.chunks_exact(stride).enumerate() {
            let at = |y: usize| {
                let i = (y * 108 + 54) * 3;
                &rgb[i..i + 3]
            };
            assert!(at(96)[1] > 220, "lost foreground at {frame}");
            for y in [10, 181] {
                if frame < 15 {
                    assert!(at(y)[1] > 80, "missing backdrop at {frame}");
                } else {
                    assert!(
                        at(y).iter().all(|v| *v <= 2),
                        "nonblack edge at {frame}: {:?}",
                        at(y)
                    );
                }
            }
        }
    }
}
