use super::*;
use std::{
    io::{BufRead, BufReader, Read},
    process::Stdio,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

#[derive(Default)]
struct Scan {
    gray: Vec<Vec<f32>>,
    faces: Vec<Face>,
    start: f64,
    scenes: Vec<(f64, Layout)>,
}

// A corner overlay has two internal seams. Track them independently of
// the face, so a close-up inside the overlay cannot hand control to a viewer.
fn seams(g: &[f32], right: bool, bottom: bool, w: usize, h: usize) -> f32 {
    let get = |x: usize, y: usize| {
        g[if bottom { H - 1 - y } else { y } * W + if right { W - 1 - x } else { x }]
    };
    let vertical = (2..h - 2)
        .step_by(2)
        .map(|y| (get(w - 1, y) - get(w, y)).abs().min(40.))
        .sum::<f32>()
        * 2.
        / (h - 4) as f32;
    let horizontal = (2..w - 2)
        .step_by(2)
        .map(|x| (get(x, h - 1) - get(x, h)).abs().min(40.))
        .sum::<f32>()
        * 2.
        / (w - 4) as f32;
    vertical.min(horizontal) + 0.18 * vertical.max(horizontal)
}

fn corner(g: &[f32], faces: &[Face]) -> Option<Layout> {
    let mut best = 13.;
    let mut layout = None;
    for f in faces {
        let (x, y) = f.center();
        let right = x > W as f32 / 2.;
        let bottom = y > H as f32 / 2.;
        let dx = if right { W as f32 - x } else { x };
        let dy = if bottom { H as f32 - y } else { y };
        if dx > 162. || dy > 112. {
            continue;
        }
        for w in 80..=250usize {
            if dx < 0.14 * w as f32 || dx > 0.86 * w as f32 {
                continue;
            }
            let height = (w * 9 + 8) / 16;
            for h in height - 3..=height + 3 {
                if dy > h as f32 * 0.86 || f.h > h as f32 * 0.95 {
                    continue;
                }
                let score = seams(g, right, bottom, w, h);
                if score > best {
                    let u = w as f64 / W as f64;
                    let v = h as f64 / H as f64;
                    let l = if right { 1. - u } else { 0. };
                    let t = if bottom { 1. - v } else { 0. };
                    best = score;
                    layout = Some(Layout::Split {
                        cam: [l, t, l + u, t + v],
                        face: f.rect(),
                        player: None,
                    });
                }
            }
        }
    }
    layout
}

fn locked(g: &[f32], layout: &Layout) -> bool {
    let Layout::Split {
        cam: [l, t, r, b], ..
    } = *layout
    else {
        return false;
    };
    if (l != 0. && r != 1.) || (t != 0. && b != 1.) {
        return false;
    }
    let w = ((r - l) * W as f64).round() as usize;
    let h = ((b - t) * H as f64).round() as usize;
    (80..=250).contains(&w) && (40..=150).contains(&h) && seams(g, r == 1., b == 1., w, h) > 9.
}

impl Scan {
    fn flush(&mut self) {
        let n = self.gray.len();
        if n >= 4 {
            let mid = &self.gray[n / 2];
            let layout = if let Some((_, prev)) = self.scenes.last()
                && self.gray.iter().filter(|g| locked(g, prev)).count() * 2 >= n
            {
                prev.clone()
            } else {
                let candidates: Vec<_> = self
                    .faces
                    .iter()
                    .filter(|f| f.frame == n / 2 || f.frame == n / 3 || f.frame == 0)
                    .copied()
                    .collect();
                corner(mid, &candidates)
                    .filter(|l| self.gray.iter().filter(|g| locked(g, l)).count() * 2 >= n)
                    .unwrap_or_else(|| detect(&self.gray, &self.faces))
            };
            self.record(self.start, with_player(layout, &self.gray));
        }
        self.gray.clear();
        self.faces.clear();
    }

    fn record(&mut self, at: f64, layout: Layout) {
        // A missing face is not evidence that the inset disappeared.
        if matches!(layout, Layout::Unknown | Layout::NoCam) {
            return;
        }
        if let Layout::Split { cam, face, player } = layout {
            if cam == face {
                return;
            } // unverified HUD / donation banner
            if let Some((_, Layout::Split { cam: old, player: prior, .. })) = self.scenes.last_mut()
                && old.iter().zip(cam).all(|(a, b)| (a - b).abs() < 0.055)
            {
                if prior.is_none() { *prior = player; }
                return;
            }
        } else if matches!(self.scenes.last(), Some((_, Layout::Full))) {
            return;
        }
        self.scenes
            .push((if self.scenes.is_empty() { 0. } else { at }, layout));
    }

    fn push(&mut self, at: f64, gray: Vec<f32>, faces: impl IntoIterator<Item = Face>) {
        // Compare consecutive source frames even across analysis windows.
        let cut = self.gray.last().is_some_and(|prev| {
            if let Some((_, layout)) = self.scenes.last()
                && locked(prev, layout) != locked(&gray, layout)
            {
                return true;
            }
            let delta: f32 = prev
                .iter()
                .zip(&gray)
                .step_by(7)
                .map(|(x, y)| (x - y).abs())
                .sum();
            if delta * 7. > 29. * (W * H) as f32 {
                return true;
            }
            // An inset can jump between corners without a global cut.
            let mut changed = 0;
            for x in [0, W - 128] {
                for y in [0, H - 72] {
                    let mut diff = 0.;
                    for row in (y..y + 72).step_by(4) {
                        for i in (row * W + x..row * W + x + 128).step_by(4) {
                            diff += (prev[i] - gray[i]).abs();
                        }
                    }
                    if diff > 48. * 32. * 18. {
                        changed += 1;
                    }
                }
            }
            changed >= 2
        });
        if cut || self.gray.len() == N {
            self.flush();
        }
        let frame = self.gray.len();
        if frame == 0 {
            self.start = at;
        }
        self.faces
            .extend(faces.into_iter().map(|f| Face { frame, ..f }));
        self.gray.push(gray);
    }
}

pub(crate) fn scan_frames(
    path: &str,
    a: f64,
    b: f64,
    active: &AtomicBool,
    progress: &AtomicUsize,
) -> Result<Vec<(f64, Layout)>, String> {
    if !a.is_finite() || !b.is_finite() || b <= a {
        return Err(crate::t("Проверь границы отрезка.").into());
    }
    let _ai = crate::performance::acquire_ai_while(&||active.load(Ordering::Relaxed))?;
    let mut det = Finder::new();
    let target = crate::performance::encoder_target();
    let mut modes = Vec::new();
    if crate::performance::decode() {
        if target.codec.is_none_or(|enc| enc == "h264_nvenc") && !crate::performance::gaming() {
            modes.push(("cuda",target.nvenc.map(|index|index.to_string())));
        }
        modes.push(("d3d11va",target.index.map(|index|index.to_string())));
    }
    modes.push(("cpu",None));
    for (mode,device) in modes {
        if !active.load(Ordering::Relaxed) || !crate::store::neural() {
            break;
        }
        match decode(path, a, b, active, progress, &mut det, mode, device.as_deref()) {
            Err(msg) if mode != "cpu" && msg == DECODE_ERROR => {
                progress.store(0,Ordering::Relaxed);
                continue;
            }
            result => return result,
        }
    }
    Err(crate::t("Поиск остановлен.").into())
}

const DECODE_ERROR: &str = "Не удалось прочитать все кадры. Рамки сохранены.";
fn decode(
    path: &str,
    a: f64,
    b: f64,
    active: &AtomicBool,
    progress: &AtomicUsize,
    det: &mut Finder,
    mode: &str,
    device: Option<&str>,
) -> Result<Vec<(f64, Layout)>, String> {
    let mut cmd = crate::ff::base_cmd();
    crate::ff::ai_priority(&mut cmd);
    if mode != "cpu" {
        cmd.args(["-hwaccel", mode]);
        if let Some(index) = device {cmd.args(["-hwaccel_device",index]);}
    }
    let scale = if mode == "cuda" {
        cmd.args(["-hwaccel_output_format", "cuda"]);
        format!("scale_cuda={FW}:{FH}:format=nv12,hwdownload,format=nv12")
    } else {
        format!("scale={FW}:{FH}")
    };
    let mut child = crate::ff::spawn_owned(cmd
        .args([
            "-nostats",
            "-loglevel",
            "info",
            "-xerror",
            "-threads",
            "2",
            "-filter_threads",
            "2",
            "-ss",
            &a.to_string(),
            "-i",
            path,
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-dn",
            "-vf",
            &format!(
                "trim=duration={},{scale},format=gray,showinfo=checksum=0",
                b - a
            ),
            "-fps_mode",
            "passthrough",
            "-c:v",
            "rawvideo",
            "-threads",
            "1",
            "-f",
            "rawvideo",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped()))
        .map_err(|_| crate::t("Не удалось запустить FFmpeg."))?;
    let mut out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let log = std::thread::spawn(move || {
        for line in BufReader::new(err).split(b'\n').map_while(Result::ok) {
            let line = String::from_utf8_lossy(&line);
            if line.contains("Parsed_showinfo_")
                && let Some((_, tail)) = line.split_once("pts_time:")
                && let Some(t) = tail
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse::<f64>().ok())
            {
                let _ = tx.send(t);
            }
        }
    });
    let mut scan = Scan::default();
    let mut buf = vec![0u8; FW * FH];
    let mut previous = Vec::new();
    let mut cached = Vec::new();
    let mut last = None;
    let mut complete = false;
    while active.load(Ordering::Relaxed) && crate::store::neural() {
        match out.read(&mut buf[..1]) {
            Ok(0) => {
                complete = true;
                break;
            }
            Ok(1) => {}
            _ => break,
        }
        if out.read_exact(&mut buf[1..]).is_err() {
            break;
        }
        let Ok(t) = rx.recv_timeout(std::time::Duration::from_secs(2)) else {
            break;
        };
        if !t.is_finite() || last.is_some_and(|x| t <= x) {
            break;
        }
        if last.is_none() {
            crate::diagnostics::record(format_args!("Вебка | декодирование {mode}"));
        }
        last = Some(t);
        let gray: Vec<f32> = buf
            .chunks_exact(FW * 2)
            .flat_map(|row| {
                (0..FW).step_by(2).map(move |x| {
                    (row[x] as f32
                        + row[x + 1] as f32
                        + row[x + FW] as f32
                        + row[x + FW + 1] as f32)
                        * 0.25
                })
            })
            .collect();
        // The seams are checked on every frame. Re-run the face model as
        // soon as they disappear, even if the previous face was obscured.
        if scan
            .scenes
            .last()
            .is_some_and(|(_, layout)| locked(&gray, layout))
        {
            scan.push(a + t.max(0.), gray, std::iter::empty());
        } else {
            if buf != previous {
                cached = det.find(&buf, FW, FH, &||active.load(Ordering::Relaxed));
                previous.clone_from(&buf);
            }
            scan.push(a + t.max(0.), gray, cached.iter().copied());
        }
        progress.store(
            (t / (b - a) * 100.).clamp(0., 99.) as usize,
            Ordering::Relaxed,
        );
        if scan.scenes.len() > 96 {
            break;
        }
    }
    drop(out);
    if !complete {
        let _ = child.kill();
    }
    let ok = child.wait().is_ok_and(|s| s.success());
    let _ = log.join();
    scan.flush();
    if scan.scenes.len() > 96 {
        return Err(crate::t("Слишком много смен кадра. Выбери отрезок короче.").into());
    }
    if !complete || !ok || last.is_none() {
        return Err(DECODE_ERROR.into());
    }
    if scan.scenes.is_empty() {
        return Err(crate::t("Вебка не распознана. Оставил текущие рамки.").into());
    }
    Ok(scan.scenes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn webcam_scene_switch_and_hold() {
        let mut scan = Scan::default();
        for i in 0..30 {
            let inset = (10..20).contains(&i);
            let mut gray = vec![if inset { 20. } else { 160. }; W * H];
            let mut faces = vec![Face {
                frame: 0,
                x: 240.,
                y: 100.,
                w: 125.,
                h: 125.,
            }];
            if inset {
                for y in 12..98 {
                    gray[y * W + 482..y * W + 638].fill(90.);
                }
                faces.push(Face {
                    frame: 0,
                    x: 539. + (i % 3) as f32,
                    y: 34.,
                    w: 26.,
                    h: 26.,
                });
            }
            scan.push(i as f64 / 30., gray, faces);
        }
        scan.flush();
        assert_eq!(scan.scenes.len(), 3, "{:?}", scan.scenes);
        let mut edit = crate::edit::Edit::default();
        edit.size = (1280, 720);
        edit.apply_cam_scenes(&scan.scenes);
        assert_eq!(edit.rects.len(), 1);
        assert!(edit.select_scene(10. / 30.));
        assert_eq!(edit.rects.len(), 2);
        assert!(edit.select_scene(20. / 30.));
        assert_eq!(edit.rects.len(), 1);
    }

    #[test]
    #[ignore = "requires a local 30 fps test video switching at frame 15"]
    fn webcam_video_transition() {
        let path = std::env::var("FC_CAM_TEST").unwrap();
        let meter = AtomicUsize::new(0);
        let scenes = scan_frames(&path, 0., 1., &AtomicBool::new(true), &meter).unwrap();
        println!("{scenes:?}");
        assert!(meter.load(Ordering::Relaxed) >= 96);
        assert_eq!(scenes.len(), 2);
        assert_eq!(scenes[0].1, Layout::Full);
        assert!((scenes[1].0 - 0.5).abs() < 0.001);
        assert!(matches!(scenes[1].1,Layout::Split{cam,..} if cam[0]>0.6 && cam[3]<0.4));
    }
}

#[test]
fn corner_stays_locked_when_the_face_disappears() {
    let mut scan = Scan::default();
    for frame in 0..30 {
        let mut g = vec![30.; W * H];
        for y in 0..85 {
            g[y * W + 489..y * W + 640].fill(175.);
        }
        let mut faces = vec![Face {
            frame: 0,
            x: 396.,
            y: 170.,
            w: 55.,
            h: 76.,
        }];
        if frame < 10 {
            faces.push(Face {
                frame: 0,
                x: 550.,
                y: 21.,
                w: 30.,
                h: 35.,
            });
        }
        scan.push(frame as f64 / 60., g, faces);
    }
    scan.flush();
    assert_eq!(scan.scenes.len(), 1);
    assert!(
        matches!(scan.scenes[0].1,Layout::Split{cam,..} if cam[0]>0.76 && cam[2]==1. && cam[3]<0.24)
    );
}

#[test]
#[ignore="30 fps full webcam → top-right overlay → full webcam test recording"]
fn webcam_double_transition_returns_to_full_frame(){
    let path=std::env::var("FC_CAM_TEST").unwrap();
    let progress=AtomicUsize::new(0);
    let scenes=scan_frames(&path,0.,2.,&AtomicBool::new(true),&progress).unwrap();
    eprintln!("Scenes: {scenes:?}");
    assert!(progress.load(Ordering::Relaxed)>=96);
    assert_eq!(scenes.len(),3);
    assert_eq!(scenes[0].1,Layout::Full);
    assert!((scenes[1].0-0.5).abs()<0.034);
    assert!(matches!(scenes[1].1, Layout::Split{cam,..} if cam[0]>0.6 && cam[3]<0.4));
    assert!((scenes[2].0-1.5).abs()<0.034);
    assert_eq!(scenes[2].1,Layout::Full);
}
