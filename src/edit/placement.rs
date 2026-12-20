use super::*;

pub(super) struct Panel {
    pub bounds: [u32; 4],
    pub slot: u32,
}

fn aligned(value: f32, limit: u32) -> u32 {
    ((value / 2.).round() as u32).min(limit / 2) * 2
}

impl Edit {
    pub fn panel_slots(&self) -> Vec<u32> {
        if self.rects.is_empty() {
            return vec![];
        }
        self.centered_panels(&self.rects, self.main_h())
            .map(|v| v.into_iter().map(|p| p.2).collect())
            .unwrap_or_else(|| self.heights(self.main_h()))
    }
    pub fn manual_layout(&self) -> bool {
        self.rects.iter().any(|r| r.placement.is_some())
    }

    pub(super) fn output_panels(&self, frames: &[FrameRect], total: u32) -> Vec<Panel> {
        let centered = self.centered_panels(frames, total);
        let mut start = 0;
        let last = frames.len() - 1;
        frames
            .iter()
            .zip(Self::rect_heights(frames, total))
            .enumerate()
            .map(|(i, (r, h))| {
                let (width, height, slot) = if let Some(ref sizes) = centered {
                    sizes[i]
                } else {
                    let (width, height) = self.fitted_panel(r, h);
                    (width, height, h)
                };
                let top = start;
                start += slot;
                let (x, y, w, h) = if let Some([cx, cy, scale]) =
                    r.placement.filter(|v| v.iter().all(|n| n.is_finite()))
                {
                    let scale = scale
                        .clamp(0.05, 16.)
                        .min(1080. / width as f32)
                        .min(total as f32 / height as f32);
                    let w = even(width as f64 * scale as f64).min(1080);
                    let h = even(height as f64 * scale as f64).min(total);
                    (
                        aligned(cx * 1080. - w as f32 / 2., 1080 - w),
                        aligned(cy * total as f32 - h as f32 / 2., total - h),
                        w,
                        h,
                    )
                } else {
                    let gap = slot - height;
                    let offset = if last == 0 || (!r.free && centered.is_none()) {
                        gap / 2
                    } else if i < last {
                        gap
                    } else {
                        0
                    };
                    ((1080 - width) / 4 * 2, top + offset / 2 * 2, width, height)
                };
                Panel {
                    bounds: [x, y, x + w, y + h],
                    slot,
                }
            })
            .collect()
    }
}

#[test]
fn manual_layout_survives_presets_and_keeps_source() {
    let mut e = Edit::default();
    e.mode = "split".into();
    e.size = (1920, 1080);
    e.default_rects();
    let crop = e.rects[0].rect;
    e.rects[0].placement = Some([0.25, 0.375, 0.5]);
    let p = e.to_preset("test");
    e.default_rects();
    e.apply_preset(&p);
    assert_eq!(e.rects[0].rect, crop);
    assert_eq!(
        e.output_panels(&e.rects, 1920)[0].bounds,
        [0, 480, 540, 960]
    );
    assert_eq!(e.footage_at(108., 192., 20., 75.).unwrap().0, 0);
    assert!(e.footage_at(108., 192., 80., 75.).is_none());
}

#[test]
#[ignore = "requires FFmpeg on PATH"]
fn preview_magnet_export() {
    let mut e = Edit::default();
    e.mode = "split".into();
    e.size = (320, 180);
    e.dur = 1.;
    e.b = 1.;
    e.default_rects();
    e.rects[0].rect = [0., 0., 0.5, 1.];
    e.rects[1].rect = [0.5, 0., 1., 1.];
    e.rects[0].placement = Some([0.25, 0.375, 0.5]);
    assert!(e.split_scene(0.5));
    e.rects[0].placement = Some([0.75, 0.375, 0.5]);
    e.rects[0].shape = FrameShape::Rounded;
    e.save_scene();
    let graph = e.scene_graph(1920) + ";[m]scale=270:480[proof]";
    let out = std::process::Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=red:s=320x180:d=1:r=30,drawbox=x=160:y=0:w=160:h=180:color=lime:t=fill",
            "-filter_complex_threads",
            "2",
            "-filter_complex",
            &graph,
            "-map",
            "[proof]",
            "-c:v",
            "libx264",
            "-threads",
            "2",
            "-preset",
            "ultrafast",
            "-movflags",
            "frag_keyframe+empty_moov",
            "-f",
            "mp4",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    use std::io::Write;
    use std::process::Stdio;
    let mut decoder = std::process::Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-i",
            "pipe:0",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = decoder.stdin.take().unwrap();
    let writer = std::thread::spawn(move || input.write_all(&out.stdout));
    let decoded = decoder.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(decoded.status.success());
    assert_eq!(decoded.stdout.len(), 270 * 480 * 3 * 30);
    for (i, frame) in decoded.stdout.chunks_exact(270 * 480 * 3).enumerate() {
        let pixel = |x: usize, y: usize| &frame[(y * 270 + x) * 3..][..3];
        let (x, other) = if i < 15 { (60, 200) } else { (200, 60) };
        let colors = [185,236,237,238,239,240,241,242,243].map(|y|pixel(x,y));
        assert!(pixel(x, 185)[0] > 230 && pixel(other, 185)[0] < 230, "frame {i} {colors:?} {:?}",pixel(other,185));
        assert!(pixel(x, 238)[0] > pixel(x, 238)[1] && pixel(x, 241)[1] > pixel(x, 241)[0], "frame {i} {colors:?}");
        if i==0 || i==15 {println!("{i} {colors:?}");}
    }
}
