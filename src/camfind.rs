//! Где на стриме вебка. Вебка – прямоугольник, края которого стоят на месте весь клип (внутри и снаружи
//! всё меняется), и внутри которого есть лицо. Лицо ищет SeetaFace (rustface, модель BSD, лежит в программе).
//! Крупное лицо без такой рамки – вебка на весь экран.
use crate::edit::Rect4;

const W: usize = 640;
const H: usize = 360;
/// кадры для лиц крупнее: у маленьких вебок лицо иначе меньше 20 точек
const FW: usize = 1280;
const FH: usize = 720;
const N: usize = 10;

#[derive(Clone, Debug, PartialEq)]
pub enum Layout {
    /// вебка поверх игры или рядом с экраном: доли кадра
    Split { cam: Rect4, face: Rect4 },
    /// вебка на весь кадр
    Full,
    /// лиц нет вовсе: игра или экран на весь кадр без вебки
    NoCam,
    /// не нашли: остаётся раскладка по умолчанию
    Unknown,
}

struct Face {
    frame: usize,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

fn detector() -> Option<Box<dyn rustface::Detector>> {
    static MODEL: &[u8] = include_bytes!("../assets/seeta_fd_frontal_v1.0.bin");
    let model = rustface::read_model(std::io::Cursor::new(MODEL)).ok()?;
    let mut d = rustface::create_detector_with_model(model);
    d.set_min_face_size(20);
    d.set_score_thresh(2.0);
    d.set_pyramid_scale_factor(0.8);
    d.set_slide_window_step(4, 4);
    Some(d)
}

/// Кадр как RGB нужного размера, или None.
fn grab(path: &str, t: f64, w: usize, h: usize) -> Option<Vec<u8>> {
    let size = format!("scale={w}:{h}");
    let r = crate::ff::run(&["-v", "error", "-ss", &format!("{t:.2}"), "-i", path, "-frames:v", "1", "-vf", &size, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]);
    (r.stdout.len() == w * h * 3).then_some(r.stdout)
}

/// Позиции линий: строки маски, где есть сплошной отрезок не короче min_len. Соседние склеиваются, остаётся сильнейшая.
fn lines(rows: usize, cols: usize, at: impl Fn(usize, usize) -> bool, min_len: usize, keep: usize) -> Vec<usize> {
    let mut pos: Vec<(usize, usize)> = vec![];
    for i in 0..rows {
        let (mut best, mut cur) = (0, 0);
        for j in 0..cols {
            cur = if at(i, j) { cur + 1 } else { 0 };
            best = best.max(cur);
        }
        if best >= min_len {
            match pos.last_mut() {
                Some(last) if i - last.0 <= 2 => {
                    if best > last.1 {
                        *last = (i, best);
                    }
                }
                _ => pos.push((i, best)),
            }
        }
    }
    // слишком много линий (сложный интерфейс): берём самые длинные
    if pos.len() > keep {
        pos.sort_by(|a, b| b.1.cmp(&a.1));
        pos.truncate(keep);
        pos.sort();
    }
    pos.into_iter().map(|p| p.0).collect()
}

fn pct30(v: &mut [f32]) -> f32 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[(v.len() * 3) / 10]
}

/// Разбирает клип: где вебка.
pub fn analyze(path: &str, dur: f64) -> Layout {
    let Some(mut det) = detector() else { return Layout::Unknown };
    let mut gray: Vec<Vec<f32>> = vec![];
    let mut faces: Vec<Face> = vec![];
    for k in 0..N {
        let t = dur * (0.05 + 0.9 * k as f64 / (N - 1) as f64);
        let Some(big) = grab(path, t, FW, FH) else { continue };
        let fi = gray.len();
        // лица на крупном кадре
        let g8: Vec<u8> = big.chunks_exact(3).map(|p| ((p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000) as u8).collect();
        for f in det.detect(&rustface::ImageData::new(&g8, FW as u32, FH as u32)) {
            let b = f.bbox();
            let s = W as f32 / FW as f32;
            faces.push(Face { frame: fi, x: b.x() as f32 * s, y: b.y() as f32 * s, w: b.width() as f32 * s, h: b.height() as f32 * s });
        }
        // яркость для краёв: уменьшаем до 640x360 усреднением
        let mut g = vec![0f32; W * H];
        for y in 0..H {
            for x in 0..W {
                let (sx, sy) = (x * FW / W, y * FH / H);
                let mut acc = 0f32;
                for dy in 0..2 {
                    for dx in 0..2 {
                        acc += g8[(sy + dy).min(FH - 1) * FW + (sx + dx).min(FW - 1)] as f32;
                    }
                }
                g[y * W + x] = acc / 4.0;
            }
        }
        gray.push(g);
    }
    let n = gray.len();
    if n < 4 {
        return Layout::Unknown;
    }
    let need = ((n as f32 * 0.3).ceil() as usize).max(2);
    // устойчивые края: перепад есть почти на всех кадрах (30-й процентиль), с допуском в точку поперёк линии
    let mut hm = vec![false; W * H]; // горизонтальные линии
    let mut vm = vec![false; W * H]; // вертикальные
    let mut buf = vec![0f32; n];
    for y in 0..H - 1 {
        for x in 0..W - 1 {
            for (i, g) in gray.iter().enumerate() {
                buf[i] = (g[(y + 1) * W + x] - g[y * W + x]).abs();
            }
            if pct30(&mut buf) > 10.0 {
                hm[y * W + x] = true;
            }
            for (i, g) in gray.iter().enumerate() {
                buf[i] = (g[y * W + x + 1] - g[y * W + x]).abs();
            }
            if pct30(&mut buf) > 10.0 {
                vm[y * W + x] = true;
            }
        }
    }
    let wide = |m: &Vec<bool>, x: usize, y: usize, horiz: bool| {
        if horiz {
            (y.saturating_sub(1)..=(y + 1).min(H - 1)).any(|yy| m[yy * W + x])
        } else {
            (x.saturating_sub(1)..=(x + 1).min(W - 1)).any(|xx| m[y * W + xx])
        }
    };
    let hmd: Vec<bool> = (0..W * H).map(|i| wide(&hm, i % W, i / W, true)).collect();
    let vmd: Vec<bool> = (0..W * H).map(|i| wide(&vm, i % W, i / W, false)).collect();
    let mut ys = lines(H, W, |y, x| hmd[y * W + x], W * 5 / 100, 60);
    let mut xs = lines(W, H, |x, y| vmd[y * W + x], H * 10 / 100, 60);
    ys.insert(0, 0);
    ys.push(H - 1);
    xs.insert(0, 0);
    xs.push(W - 1);
    ys.dedup();
    xs.dedup();
    // суммы по строкам и столбцам: покрытие стороны прямоугольника за одно вычитание
    let mut ph = vec![0u32; H * (W + 1)];
    for y in 0..H {
        for x in 0..W {
            ph[y * (W + 1) + x + 1] = ph[y * (W + 1) + x] + hmd[y * W + x] as u32;
        }
    }
    let mut pv = vec![0u32; (H + 1) * W];
    for y in 0..H {
        for x in 0..W {
            pv[(y + 1) * W + x] = pv[y * W + x] + vmd[y * W + x] as u32;
        }
    }
    let hcov = |y: usize, x0: usize, x1: usize| (ph[y * (W + 1) + x1] - ph[y * (W + 1) + x0]) as f32 / (x1 - x0).max(1) as f32;
    let vcov = |x: usize, y0: usize, y1: usize| (pv[y1 * W + x] - pv[y0 * W + x]) as f32 / (y1 - y0).max(1) as f32;

    // лучший прямоугольник с лицом внутри
    let mut best: Option<(bool, f32, [usize; 4], usize)> = None; // (лицо на половине кадров, оценка, рамка, лучшее лицо)
    for (ai, &x0) in xs.iter().enumerate() {
        for &x1 in &xs[ai + 1..] {
            let w = x1 - x0;
            if w * 100 < W * 8 || w * 100 > W * 62 {
                continue;
            }
            for (bi, &y0) in ys.iter().enumerate() {
                for &y1 in &ys[bi + 1..] {
                    let h = y1 - y0;
                    if h * 100 < H * 12 || h * 100 > H * 75 {
                        continue;
                    }
                    let asp = (w as f32 / W as f32 * 16.0) / (h as f32 / H as f32 * 9.0);
                    if !(0.8..=2.4).contains(&asp) {
                        continue;
                    }
                    let area = (w * h) as f32 / (W * H) as f32;
                    if area > 0.45 {
                        continue;
                    }
                    // лица внутри: центр в рамке, размер разумный относительно рамки
                    let inside: Vec<&Face> = faces
                        .iter()
                        .filter(|f| {
                            let (cx, cy) = (f.x + f.w / 2.0, f.y + f.h / 2.0);
                            cx > x0 as f32 && cx < x1 as f32 && cy > y0 as f32 && cy < y1 as f32 && f.h < h as f32 * 0.8 && f.h > h as f32 * 0.1
                        })
                        .collect();
                    let mut frames: Vec<usize> = inside.iter().map(|f| f.frame).collect();
                    frames.sort();
                    frames.dedup();
                    if frames.len() < need {
                        continue;
                    }
                    let sides = [
                        (y0 == 0, hcov(y0, x0, x1)),
                        (y1 == H - 1, hcov(y1, x0, x1)),
                        (x0 == 0, vcov(x0, y0, y1)),
                        (x1 == W - 1, vcov(x1, y0, y1)),
                    ];
                    let real: Vec<f32> = sides.iter().filter(|s| !s.0).map(|s| s.1).collect();
                    if real.len() < 2 || real.iter().cloned().fold(1.0, f32::min) < 0.45 {
                        continue;
                    }
                    let b = real.iter().sum::<f32>() / real.len() as f32;
                    if b < 0.55 {
                        continue;
                    }
                    // вебку почти всегда ставят к краю или в угол кадра; окна с лицами в середине (видеозвонок, ролик) – реже
                    let edge = ((x0.min(W - 1 - x1)) as f32 / W as f32).min((y0.min(H - 1 - y1)) as f32 / H as f32);
                    let near = if edge < 0.05 { 0.25 } else if edge < 0.12 { 0.1 } else { 0.0 };
                    let score = b + 0.05 * real.len() as f32 - area + near;
                    let half = frames.len() * 2 >= n;
                    let better = match &best {
                        None => true,
                        Some((bh, bs, _, _)) => (half, score) > (*bh, *bs),
                    };
                    if better {
                        // лицо, вокруг которого режем, если вебку придётся обрезать
                        let fi = faces.iter().position(|f| std::ptr::eq(f, *inside.iter().max_by(|a, b| a.h.partial_cmp(&b.h).unwrap()).unwrap())).unwrap_or(0);
                        best = Some((half, score, [x0, y0, x1, y1], fi));
                    }
                }
            }
        }
    }
    // крупное лицо вне найденной рамки на многих кадрах: это вебка на весь экран, а рамка – картинка
    // из оформления стрима (фото, аватар) или окно поменьше
    if let Some((_, _, [x0, y0, x1, y1], _)) = best {
        let mut out: Vec<usize> = faces
            .iter()
            .filter(|f| {
                let (cx, cy) = (f.x + f.w / 2.0, f.y + f.h / 2.0);
                f.h > H as f32 * 0.12 && !(cx > x0 as f32 && cx < x1 as f32 && cy > y0 as f32 && cy < y1 as f32)
            })
            .map(|f| f.frame)
            .collect();
        out.sort();
        out.dedup();
        if out.len() >= need {
            return Layout::Full;
        }
    }
    if let Some((_, _, [x0, y0, x1, y1], fi)) = best {
        // рамка по внутренней стороне границы: сама линия в кадр не попадает
        let (x0, y0) = (if x0 == 0 { 0 } else { x0 + 2 }, if y0 == 0 { 0 } else { y0 + 2 });
        let (x1, y1) = (if x1 == W - 1 { W } else { x1.saturating_sub(1) }, if y1 == H - 1 { H } else { y1.saturating_sub(1) });
        let f = &faces[fi];
        return Layout::Split {
            cam: [x0 as f64 / W as f64, y0 as f64 / H as f64, x1 as f64 / W as f64, y1 as f64 / H as f64],
            face: [f.x as f64 / W as f64, f.y as f64 / H as f64, (f.x + f.w) as f64 / W as f64, (f.y + f.h) as f64 / H as f64],
        };
    }
    // крупные лица на многих кадрах без рамки вокруг: вебка на весь экран
    let mut big: Vec<usize> = faces.iter().filter(|f| f.h > H as f32 * 0.12).map(|f| f.frame).collect();
    big.sort();
    big.dedup();
    if big.len() >= need {
        return Layout::Full;
    }
    // лиц почти нет ни на одном кадре: вебки нет, это игра или экран на весь кадр
    let mut any: Vec<usize> = faces.iter().map(|f| f.frame).collect();
    any.sort();
    any.dedup();
    if any.len() < need {
        return Layout::NoCam;
    }
    Layout::Unknown
}
