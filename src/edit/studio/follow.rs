//! User-anchored multi-person tracking. Appearance samples and temporary
//! detections stay in the worker. Only editable crop coordinates survive.
use super::{
    Edit, Frame, Rect4, Result, WHOLE, Work, area, between, center, check, clip_bounds, fit_rect,
    intersection,
    models::{Model, Network},
    pipe::Decoder,
    rect_valid,
};
use serde::{Deserialize, Serialize};

mod body;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Focus {
    #[default]
    Face,
    Torso,
    Body,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Pace {
    Slow,
    #[default]
    Normal,
    Fast,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum Lost {
    #[default]
    Hold,
    Return,
    Reset,
}
#[derive(Clone, Debug)]
pub(crate) struct Settings {
    pub focus: Focus,
    pub pace: Pace,
    pub lost: Lost,
    pub automatic: bool,
    pub zoom: f64,
    pub x: f64,
    pub y: f64,
    pub sensitivity: f64,
    pub dead: f64,
    pub restrict: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            focus: Focus::Face,
            pace: Pace::Normal,
            lost: Lost::Hold,
            automatic: true,
            zoom: 150.,
            x: 0.,
            y: 0.,
            sensitivity: 65.,
            dead: 8.,
            restrict: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub(crate) struct Point {
    pub at: f64,
    pub crop: Rect4,
    pub cut: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct PathTrack {
    pub slot: usize,
    pub from: f64,
    pub to: f64,
    pub points: Vec<Point>,
}
impl PathTrack {
    pub fn at(&self, time: f64) -> Option<Rect4> {
        if time < self.from || time >= self.to {
            return None;
        }
        let idx = self.points.partition_point(|p| p.at <= time + 1e-8);
        let a = self.points.get(idx.saturating_sub(1))?;
        let crop = if let Some(b) = self.points.get(idx).filter(|b| !b.cut && b.at > a.at) {
            between(a.crop, b.crop, (time - a.at) / (b.at - a.at))
        } else {
            a.crop
        };
        rect_valid(crop).then_some(crop)
    }
    pub fn correct(&mut self, at: f64, crop: Rect4) {
        if !rect_valid(crop) || at < self.from || at >= self.to {
            return;
        }
        // A manual correction on a scene boundary must not introduce a
        // pan that starts in the previous shot.
        let mut cut = false;
        self.points.retain(|p| {
            let replaced = (p.at - at).abs() <= 1. / 60.;
            cut |= replaced && p.cut;
            !replaced
        });
        let i = self.points.partition_point(|p| p.at < at);
        self.points.insert(i, Point { at, crop, cut });
    }
}
#[derive(Clone, Copy)]
struct Found {
    bounds: Rect4,
    appearance: [u8; 36],
}
/// A small grid of local colour averages disambiguates similar detections.
/// No face embeddings, names or appearance samples enter the project.
fn describe(frame: &Frame, r: Rect4, body: bool) -> Found {
    let (w, h, rgb) = frame;
    let mut tile = [0u8; 36];
    for row in 0..4 {
        for col in 0..3 {
            let mut sum = [0u32; 3];
            for dy in 0..4 {
                for dx in 0..4 {
                    // Keep the same 5% inset on both axes at every scale.
                    // A narrower sample overweights one-pixel face shifts.
                    let u = 0.05 + 0.9 * ((col * 4 + dx) as f64 + 0.5) / 12.;
                    let v = 0.05 + 0.9 * ((row * 4 + dy) as f64 + 0.5) / 16.;
                    let x = (((r[0] + u * (r[2] - r[0])) * (*w as f64)) as usize).min(w - 1);
                    let y = (((r[1] + v * (r[3] - r[1])) * (*h as f64)) as usize).min(h - 1);
                    for i in 0..3 {
                        sum[i] += u32::from(rgb[(y * w + x) * 3 + i])
                    }
                }
            }
            for i in 0..3 {
                tile[(row * 3 + col) * 3 + i] = (sum[i] / 16) as u8
            }
        }
    }
    if body {
        body::sample(frame, r, &mut tile);
    }
    Found {
        bounds: r,
        appearance: tile,
    }
}
fn distance(a: &Found, b: &Found) -> f64 {
    let delta: [f64; 36] = std::array::from_fn(|i| a.appearance[i] as f64 - b.appearance[i] as f64);
    let offset = delta.iter().sum::<f64>() / 36.;
    (delta.iter().map(|v| (v - offset).abs()).sum::<f64>() / 36. + offset.abs() * 0.32) / 100.
}
struct Tracker {
    anchor: Found,
    last: Found,
    velocity: [f64; 2],
    missing: usize,
}
impl Tracker {
    fn new(anchor: Found) -> Self {
        Self {
            anchor,
            last: anchor,
            velocity: [0.; 2],
            missing: 0,
        }
    }
    fn choose(&mut self, hits: &[Found], cut: bool) -> Option<Rect4> {
        let last = self.last.bounds;
        let pos = center(last);
        let width = (last[2] - last[0]).max(0.035);
        let height = (last[3] - last[1]).max(0.05);
        let predicted = [pos[0] + self.velocity[0], pos[1] + self.velocity[1]];
        let mut ranked = Vec::new();
        for found in hits {
            let r = found.bounds;
            let c = center(r);
            let d = ((c[0] - predicted[0]) / width).hypot((c[1] - predicted[1]) / height);
            let size = (area(r) / area(last).max(1e-8)).ln().abs();
            let original = distance(found, &self.anchor);
            let recent = distance(found, &self.last);
            let cost = if cut {
                // At a cut, require a strong appearance match. A stranger
                // who merely happens to be nearest the old position loses.
                if original > 0.28 || recent.min(original) > 0.21 {
                    continue;
                }
                original * 1.6 + recent * 0.4
            } else {
                let dropout = self.missing > 0;
                let range = if self.missing >= 12 {
                    2.15
                } else {
                    0.95 + 0.1 * self.missing.min(5) as f64
                };
                if d > range
                    || size > 0.98
                    || original > 0.62
                    || recent > 0.46
                    || (dropout && (recent > 0.29 || original > 0.41))
                    || (d > 0.55 && recent > 0.25)
                {
                    continue;
                }
                d * 0.36 + size * 0.19 + recent + original * 0.55
            };
            ranked.push((cost, *found));
        }
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
        let best = ranked
            .first()
            .filter(|(score, _)| ranked.get(1).is_none_or(|(other, _)| other - score > 0.085));
        if let Some((_, hit)) = best {
            let now = center(hit.bounds);
            for i in 0..2 {
                self.velocity[i] = if cut || self.missing > 0 {
                    0.
                } else {
                    self.velocity[i] * 0.55 + (now[i] - pos[i]) * 0.45
                }
            }
            self.last = *hit;
            self.missing = 0;
            Some(hit.bounds)
        } else {
            self.velocity = self.velocity.map(|v| v * 0.45);
            self.missing += 1;
            None
        }
    }
}
fn dimensions(e: &Edit) -> (usize, usize) {
    let (w, h) = (e.size.0 as usize, e.size.1 as usize);
    let k = 800. / w.max(h).max(1) as f64;
    (
        ((w as f64 * k).round() as usize).max(2),
        ((h as f64 * k).round() as usize).max(2),
    )
}
fn base(e: &Edit, slot: usize, at: f64) -> Option<Rect4> {
    let index = e.scene_at(at);
    if e.mode_at_scene(index) == "split" {
        e.preview_scene(at).get(slot).map(|r| r.rect)
    } else if matches!(e.mode_at_scene(index),"fill"|"crop") {
        Some(e.scene_geometry(index).as_ref().unwrap_or(e).fill_rect())
    } else {
        Some(e.crop_at(at).unwrap_or(WHOLE))
    }
}
fn view(e: &Edit, slot: usize, at: f64, s: &Settings) -> Rect4 {
    if s.restrict {
        base(e, slot, at)
            .filter(|r| rect_valid(*r))
            .unwrap_or(WHOLE)
    } else {
        WHOLE
    }
}
/// Centre-aligned interpolation prevents aliasing when a 200×150 webcam
/// becomes the model input. Restrict every tap to the selected source ROI.
fn face_pixels(frame: &Frame, search: Rect4, tw: usize, th: usize) -> Vec<u8> {
    let (w, h, rgb) = frame;
    let axis = |a: f64, b: f64, n: usize, count: usize| {
        let start = (a * n as f64).clamp(0., n as f64);
        let end = (b * n as f64).clamp(start, n as f64);
        let lo = (start.floor() as usize).min(n - 1);
        let hi = (end.ceil() as usize).saturating_sub(1).clamp(lo, n - 1);
        (0..count)
            .map(|p| {
                let x = (start + (p as f64 + 0.5) * (end - start) / count as f64 - 0.5)
                    .clamp(lo as f64, hi as f64);
                let low = x as usize;
                (low, (low + 1).min(hi), (x - low as f64) as f32)
            })
            .collect::<Vec<_>>()
    };
    let xs = axis(search[0], search[2], *w, tw);
    let ys = axis(search[1], search[3], *h, th);
    let mut gray = Vec::with_capacity(tw * th);
    for (a, b, fy) in ys {
        for &(l, r, fx) in &xs {
            let channel = |i: usize| {
                let raw = |x: usize, y: usize| rgb[(y * w + x) * 3 + i] as f32;
                let top = raw(l, a) * (1. - fx) + raw(r, a) * fx;
                let bottom = raw(l, b) * (1. - fx) + raw(r, b) * fx;
                (top * (1. - fy) + bottom * fy).round() as u16
            };
            gray.push(((channel(0) * 77 + channel(1) * 150 + channel(2) * 29) >> 8) as u8);
        }
    }
    gray
}

enum Engine {
    Face(crate::camfind::FaceFinder),
    Body(Network),
}
impl Engine {
    fn open(focus: Focus, work: &Work) -> Result<Self> {
        crate::store::require_neural()?;
        if focus == Focus::Face {
            Ok(Self::Face(crate::camfind::FaceFinder::new()))
        } else {
            Ok(Self::Body(Network::new(
                Model::Person,
                work.stop,
                work.step,
            )?))
        }
    }
    fn device(&self) -> &'static str {
        match self {
            Self::Face(f) => f.device(),
            Self::Body(n) => n.device(),
        }
    }
    fn detect(
        &mut self,
        frame: &Frame,
        search: Rect4,
        stop: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<Found>> {
        let (w, h, rgb) = frame;
        let side = if matches!(self, Self::Face(_)) {
            640
        } else {
            416
        };
        let sw = (search[2] - search[0]) * *w as f64;
        let sh = (search[3] - search[1]) * *h as f64;
        let scale = side as f64 / sw.max(sh).max(1.);
        let tw = ((sw * scale) as usize).clamp(1, side);
        let th = ((sh * scale) as usize).clamp(1, side);
        let sample = |x: usize, y: usize| {
            let x = ((search[0] * *w as f64 + x as f64 / scale) as usize).min(w - 1);
            let y = ((search[1] * *h as f64 + y as f64 / scale) as usize).min(h - 1);
            let i = (y * w + x) * 3;
            &rgb[i..i + 3]
        };
        let mut boxes = match self {
            Self::Face(f) => {
                let gray = face_pixels(frame, search, tw, th);
                f.boxes(&gray, tw, th, stop)
            }
            Self::Body(net) => {
                let mut input = vec![114.; 416 * 416 * 3];
                for y in 0..th {
                    for x in 0..tw {
                        let p = sample(x, y);
                        for c in 0..3 {
                            input[c * 416 * 416 + y * 416 + x] = p[2 - c] as f32
                        }
                    }
                }
                let out = net.predict(&input, [1, 3, 416, 416], 3549 * 85, stop)?;
                people(&out, tw, th)
            }
        };
        boxes.retain(|r| rect_valid(*r) && area(*r) > 0.0004);
        boxes.sort_by(|a, b| area(*b).total_cmp(&area(*a)));
        boxes.truncate(20);
        Ok(boxes
            .into_iter()
            .map(|r| {
                let rect = std::array::from_fn(|i| {
                    let a = i % 2;
                    search[a] + r[i] * (search[a + 2] - search[a])
                });
                describe(frame, rect, matches!(self, Self::Body(_)))
            })
            .collect())
    }
}
fn people(out: &[f32], w: usize, h: usize) -> Vec<Rect4> {
    let mut raw = Vec::new();
    let mut cells = out.chunks_exact(85);
    for stride in [8, 16, 32] {
        let side = 416 / stride;
        for i in 0..side * side {
            let Some(p) = cells.next() else { return vec![] };
            let score = p[4] * p[5]; // COCO class 0 is person.
            if score < 0.24 {
                continue;
            }
            let x = (p[0] as f64 + (i % side) as f64) * stride as f64 / w as f64;
            let y = (p[1] as f64 + (i / side) as f64) * stride as f64 / h as f64;
            let dx = (p[2] as f64).exp() * stride as f64 / (2. * w as f64);
            let dy = (p[3] as f64).exp() * stride as f64 / (2. * h as f64);
            let r = [x - dx, y - dy, x + dx, y + dy].map(|v| v.clamp(0., 1.));
            if rect_valid(r) && area(r) > 0.0005 {
                raw.push((score, r));
            }
        }
    }
    raw.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut chosen = Vec::new();
    for (_, r) in raw {
        if !chosen.iter().any(|&old| {
            let i = intersection(old, r);
            i > (area(old) + area(r) - i) * 0.46
        }) {
            chosen.push(r);
        }
        if chosen.len() == 20 {
            break;
        }
    }
    chosen
}

pub(crate) struct Candidates {
    pub frame: Frame,
    pub boxes: Vec<Rect4>,
    pub at: f64,
    pub slot: usize,
    pub focus: Focus,
}
pub(crate) fn candidates(
    e: &Edit,
    slot: usize,
    at: f64,
    settings: &Settings,
    work: &Work,
) -> Result<Candidates> {
    let _ai = crate::performance::acquire_ai(work.stop)?;
    let mut engine = Engine::open(settings.focus, work)?;
    check(work.stop)?;
    (work.step)(crate::t("Ищу людей на выбранном кадре…").into());
    let (w, h) = dimensions(e);
    // The chosen scope can extend beyond the current export trim.
    let at = at.clamp(0., (e.dur - 1. / 30.).max(0.));
    let frame = Decoder::open_analysis(
        &[
            "-threads",
            "2",
            "-ss",
            &format!("{at:.9}"),
            "-i",
            &e.path,
            "-an",
            "-sn",
            "-frames:v",
            "1",
            "-vf",
            &format!("scale={w}:{h}"),
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "-",
        ],
        w * h * 3,
        1,
    )?
    .next(work.stop)?
    .ok_or(crate::t("Не удалось прочитать кадр. Перемести курсор."))?;
    let frame = (w, h, frame);
    let boxes: Vec<_> = engine
        .detect(&frame, view(e, slot, at, settings), work.stop)?
        .into_iter()
        .map(|f| f.bounds)
        .collect();
    if boxes.is_empty() {
        return Err(
            crate::t("На этом кадре цель не найдена. Передвинь курсор или смени режим поиска.").into(),
        );
    }
    Ok(Candidates {
        frame,
        boxes,
        at,
        slot,
        focus: settings.focus,
    })
}

fn target_crop(base: Rect4, limits: Rect4, found: Rect4, s: &Settings) -> Rect4 {
    let mut target = found;
    if s.focus == Focus::Torso {
        target[3] = target[1] + (target[3] - target[1]) * 0.58;
    }
    let (w, h) = (base[2] - base[0], base[3] - base[1]);
    let (rw, rh) = (target[2] - target[0], target[3] - target[1]);
    let factor = if s.automatic {
        let pad = match s.focus {
            Focus::Face => 2.45,
            Focus::Torso => 1.35,
            Focus::Body => 1.15,
        };
        ((rw / w).max(rh / h) * pad).clamp(0.18, 2.4)
    } else {
        100. / s.zoom.clamp(25., 500.)
    };
    let factor = factor
        .min((limits[2] - limits[0]) / w)
        .min((limits[3] - limits[1]) / h);
    let mut c = center(target);
    let offset = if s.focus == Focus::Face { 0.085 } else { 0. };
    c[0] += w * factor * s.x / 100.;
    c[1] += h * factor * (s.y / 100. + offset);
    fit_rect(c, [w * factor, h * factor], limits)
}
fn smooth(last: Rect4, goal: Rect4, s: &Settings, hz: f64, limits: Rect4) -> Rect4 {
    let tau = match s.pace {
        Pace::Slow => 0.48,
        Pace::Normal => 0.23,
        Pace::Fast => 0.086,
    };
    let response = 1. - (-(0.4 + s.sensitivity / 82.) / (hz * tau)).exp();
    let mut pos = center(last);
    let wanted = center(goal);
    let mut size = [0.; 2];
    for i in 0..2 {
        let len = last[i + 2] - last[i];
        let dead = len * s.dead.clamp(0., 45.) / 100.;
        let diff = wanted[i] - pos[i];
        pos[i] += diff.signum() * (diff.abs() - dead).max(0.) * response;
        let delta = goal[i + 2] - goal[i] - len;
        let step = len * 0.68 / hz;
        size[i] = if delta.abs() < len * 0.035 {
            len
        } else {
            len + (delta * response * 0.58).clamp(-step, step)
        };
    }
    fit_rect(pos, size, limits)
}

struct Observed {
    at: f64,
    hits: Vec<Found>,
    cut: bool,
    base: Option<Rect4>,
}
fn walk<'a>(
    frames: impl Iterator<Item = &'a Observed>,
    seed: Found,
    initial: Rect4,
    s: &Settings,
    hz: f64,
    frame_height_over_width: f64,
    back: bool,
) -> (Vec<Point>, usize) {
    let mut tracker = Tracker::new(seed);
    let mut body = (s.focus != Focus::Face)
        .then(|| body::Motion::new(seed, hz, frame_height_over_width));
    let mut last = initial;
    let mut points = Vec::new();
    let mut matched = 0;
    let mut backward_cut = false;
    #[cfg(test)]
    let debug = std::env::var_os("FC_FOLLOW_DEBUG").is_some();
    for frame in frames {
        let cut = if back { backward_cut } else { frame.cut };
        backward_cut = frame.cut;
        let Some(base) = frame.base.filter(|r| rect_valid(*r)) else {
            continue;
        };
        let limits = if s.restrict { base } else { WHOLE };
        let hit = if let Some(body) = &mut body {
            body.choose(&mut tracker, &frame.hits, cut)
        } else {
            tracker.choose(&frame.hits, cut)
        };
        #[cfg(test)]
        if debug {
            let at = frame.at;
            let n = frame.hits.len();
            if let Some(r) = hit {
                let [x, y] = center(r);
                eprintln!("follow {at:.3}s n={n} xy={x:.3},{y:.3}");
            } else {
                eprintln!("follow {at:.3}s n={n} lost={}", tracker.missing);
            }
        }
        let goal = if let Some(r) = hit {
            matched += 1;
            target_crop(base, limits, r, s)
        } else if cut
            || s.lost == Lost::Reset
            || (s.lost == Lost::Return && tracker.missing as f64 > hz * 0.7)
        {
            base
        } else {
            last
        };
        let next = if cut {
            goal
        } else {
            smooth(last, goal, s, hz, limits)
        };
        points.push(Point {
            at: frame.at,
            crop: next,
            cut: frame.cut,
        });
        last = next;
    }
    (points, matched)
}

pub(crate) fn analyze(
    e: &Edit,
    selection: &Candidates,
    index: usize,
    from: f64,
    to: f64,
    s: &Settings,
    work: &Work,
) -> Result<PathTrack> {
    clip_bounds(e, from, to)?;
    let slot = selection.slot;
    if selection.at < from || selection.at >= to || selection.focus != s.focus {
        return Err(crate::t("Выбери человека в границах обработки.").into());
    }
    let seed = describe(
        &selection.frame,
        *selection.boxes.get(index).ok_or(crate::t("Выбери человека."))?,
        s.focus != Focus::Face,
    );
    let base0 = base(e, slot, selection.at)
        .filter(|r| rect_valid(*r))
        .ok_or(crate::t("В сцене нет этой рамки."))?;
    let initial = target_crop(base0, view(e, slot, selection.at, s), seed.bounds, s);
    let _ai = crate::performance::acquire_ai(work.stop)?;
    let mut engine = Engine::open(s.focus, work)?;
    let hz = match s.pace {
        Pace::Fast => 15,
        Pace::Slow => 6,
        Pace::Normal => 10,
    };
    let (w, h) = dimensions(e);
    let mut decode = Decoder::analysis(&e.path, from, to - from, hz, w, h, "")?;
    let total = ((to - from) * hz as f64 - 1e-8).ceil().max(1.) as usize;
    let mut frames = Vec::new();
    let mut prev = None;
    let mut scene = e.scene_at(from);
    while let Some(rgb) = decode.next(work.stop)? {
        crate::store::require_neural()?;
        let i = frames.len();
        if i >= total {
            break;
        }
        let at = from + i as f64 / hz as f64;
        let now = e.scene_at(at);
        let signature: [u8; 144] = std::array::from_fn(|i| {
            let x = (i % 12 * 2 + 1) * w / 24;
            let y = (i / 12 * 2 + 1) * h / 24;
            rgb[(y * w + x) * 3 + 1]
        });
        let cut = !e.same_camera_shot(scene, now)
            || prev.as_ref().is_some_and(|last: &[u8; 144]| {
                signature
                    .iter()
                    .zip(last)
                    .map(|(&a, &b)| a.abs_diff(b) as u32)
                    .sum::<u32>()
                    > 144 * 47
            });
        scene = now;
        prev = Some(signature);
        let frame = (w, h, rgb);
        let hits = engine.detect(&frame, view(e, slot, at, s), work.stop)?;
        frames.push(Observed {
            at,
            hits,
            cut,
            base: base(e, slot, at),
        });
        work.progress(&crate::tf!("Автокадрирование · {}", engine.device()), i + 1, total)?;
    }
    if frames.is_empty() || frames.len() + 1 < total {
        return Err(crate::t("Видео прервалось во время автокадрирования.").into());
    }
    let split = frames.partition_point(|f| f.at < selection.at);
    let frame_height_over_width = h as f64 / w as f64;
    let (mut points, before) = walk(
        frames[..split].iter().rev(),
        seed,
        initial,
        s,
        hz as f64,
        frame_height_over_width,
        true,
    );
    points.reverse();
    let (right, after) = walk(
        frames[split..].iter(),
        seed,
        initial,
        s,
        hz as f64,
        frame_height_over_width,
        false,
    );
    if before + after == 0 {
        return Err(crate::t("Цель не удалось удержать. Выбери другой кадр или область.").into());
    }
    points.extend(right);
    // Keep still/turn/cut boundaries, drop only redundant linear samples.
    // Avoid quadratic simplification on long, almost motionless streams.
    let mut compact: Vec<Point> = Vec::new();
    for p in points {
        let n = compact.len();
        if n > 1 && !p.cut && !compact[n - 1].cut {
            let (a, b) = (compact[n - 2], compact[n - 1]);
            let forecast = between(a.crop, p.crop, (b.at - a.at) / (p.at - a.at).max(1e-8));
            if p.at - a.at < 1.
                && forecast
                    .iter()
                    .zip(b.crop)
                    .all(|(x, y)| (x - y).abs() < 0.0007)
            {
                compact.pop();
            }
        }
        compact.push(p);
    }
    Ok(PathTrack {
        slot,
        from,
        to,
        points: compact,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hit(x: f64, c: [u8; 3]) -> Found {
        Found {
            bounds: [x, 0.2, x + 0.12, 0.44],
            appearance: std::array::from_fn(|i| c[i % 3]),
        }
    }
    #[test]
    fn dropout_and_cuts_require_visual_identity() {
        let a = [180, 40, 20];
        let b = [25, 30, 192];
        let mut tracker = Tracker::new(hit(0.21, a));
        assert!(
            tracker
                .choose(&[hit(0.25, a), hit(0.67, b)], false)
                .is_some()
        );
        assert_eq!(tracker.choose(&[], false), None);
        assert_eq!(tracker.choose(&[hit(0.27, b)], false), None);
        assert_eq!(
            tracker.choose(&[hit(0.27, b), hit(0.31, a)], false),
            Some(hit(0.31, a).bounds)
        );
        assert_eq!(tracker.choose(&[hit(0.42, b)], true), None);
        assert_eq!(
            tracker.choose(&[hit(0.82, a)], true),
            Some(hit(0.82, a).bounds)
        );
        assert_eq!(tracker.choose(&[hit(0.8, a), hit(0.84, a)], false), None);
    }
    #[test]
    fn small_webcam_scales_smoothly_without_sampling_outside_its_bounds() {
        let frame = (
            4,
            1,
            [255u8, 0, 100, 255]
                .into_iter()
                .flat_map(|x| [x; 3])
                .collect(),
        );
        let gray = face_pixels(&frame, [0.25, 0., 0.75, 1.], 4, 1);
        assert_eq!(gray, [0, 25, 75, 100]);
    }
    #[test]
    fn dead_zone_stops_jitter_and_zoom_is_bounded() {
        let a = [0.1, 0.1, 0.5, 0.8];
        let b = [0.11, 0.11, 0.51, 0.81];
        let s = Settings::default();
        for (x, y) in smooth(a, b, &s, 10., WHOLE).iter().zip(a) {
            assert!((x - y).abs() < 1e-8);
        }
        let wide = Settings {
            dead: 45.,
            ..Default::default()
        };
        let near = [0.26, 0.1, 0.66, 0.8];
        assert!((smooth(a, near, &wide, 10., WHOLE)[0] - a[0]).abs() < 1e-8);
        let next = smooth(a, [0.25, 0.34, 0.27, 0.41], &s, 10., WHOLE);
        assert!(next[2] - next[0] > 0.36);
    }
    #[test]
    fn scene_boundary_holds_instead_of_sliding() {
        let from = [0.1, 0.1, 0.3, 0.3];
        let to = [0.6, 0.1, 0.8, 0.3];
        let mut path = PathTrack {
            slot: 0,
            from: 1.,
            to: 4.,
            points: vec![
                Point {
                    at: 1.,
                    crop: from,
                    cut: false,
                },
                Point {
                    at: 3.,
                    crop: to,
                    cut: true,
                },
            ],
        };
        assert_eq!(path.at(2.999), Some(from));
        assert_eq!(path.at(3.), Some(to));
        path.correct(3., [0.61, 0.1, 0.81, 0.3]);
        assert_eq!(path.at(2.999), Some(from));
        path.correct(2., [0.2, 0.1, 0.4, 0.3]);
        assert_eq!(path.points.len(), 3);
        assert_eq!(path.at(4.), None);
    }
}
