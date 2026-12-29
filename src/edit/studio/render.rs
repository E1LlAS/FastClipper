//! One source-clock compositor for animated camera movement, cutouts and
//! rotation. Unedited projects keep the native FFmpeg graph. Preview uses
//! the same layer math on a worker and a smaller destination buffer.
use super::super::{FrameShape, Src};
use super::{
    Edit, Frame, Result, check,
    pipe::{Decoder, Encoder},
    portrait::{Background, Cutout, Matte, MatteReader},
    privacy::{Shield, Style},
};
use egui::{Rect, pos2};
use rayon::prelude::*;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

type Bounds = [f32; 4];
type Pixel = [u8; 3];
fn rect(r: Bounds) -> Rect {
    Rect::from_min_max(pos2(r[0], r[1]), pos2(r[2], r[3]))
}
fn bounds(r: Rect) -> Bounds {
    [r.left(), r.top(), r.right(), r.bottom()]
}
const FULL: Bounds = [0., 0., 1., 1.];
impl Edit {
    pub(crate) fn studio_regions(
        &self,
        w: f32,
        h: f32,
        at: f64,
        mut regions: Vec<(Bounds, Src)>,
    ) -> Vec<(Bounds, Src)> {
        let mut slot = 0;
        let mut main = [0., 0., w, h];
        if self.has_sdvg() {
            let (top, bottom) = self.sdvg_box(h);
            if self.sdvg_top {
                main[1] = bottom
            } else {
                main[3] = top
            }
        }
        let frames = self.preview_scene(at);
        let behind = self.mode_at_scene(self.scene_at(at)) == "split"
            && self.studio.cutouts.iter().any(|c| {
                c.active(c.slot, at)
                    && c.options.bg == Background::Transparent
                    && frames
                        .get(c.slot)
                        .is_some_and(|r| r.name.starts_with("Камера"))
            });
        for (dst, src) in &mut regions {
            match src {
                Src::Frame(uv) => {
                    if behind && frames.get(slot).is_some_and(|r| r.name == "Игра") {
                        // Cover the game area behind the floating webcam with
                        // a centred crop. The camera is painted on top later.
                        let ratio = (main[2] - main[0]) / (main[3] - main[1]).max(1.);
                        *uv = bounds(crate::frame_ui::crop_uv(
                            rect(*uv),
                            self.size.0 as f32 / self.size.1 as f32,
                            ratio,
                        ));
                        *dst = main;
                    }
                    *uv = self
                        .studio
                        .frame_crop(slot, at, uv.map(f64::from))
                        .map(|x| x as f32);
                    *dst = self.studio.transform(slot, at, *dst, (w, h)).0;
                    slot += 1;
                }
                Src::Mirror(uv) => {
                    *uv = self
                        .studio
                        .frame_crop(slot, at, uv.map(f64::from))
                        .map(|x| x as f32)
                }
                Src::Backdrop(i, uv) => {
                    *uv = self
                        .studio
                        .frame_crop(*i, at, uv.map(f64::from))
                        .map(|x| x as f32)
                }
                _ => {}
            }
        }
        regions
    }
}
#[derive(Clone, Debug)]
enum Kind {
    Main,
    Back(bool),
    Stock,
}
#[derive(Clone, Debug)]
struct Layer {
    dst: Bounds,
    uv: Bounds,
    angle: f32,
    opacity: f32,
    shape: FrameShape,
    kind: Kind,
    cutout: Option<Cutout>,
}
#[derive(Clone, Debug)]
pub(crate) struct Scene {
    pub size: (usize, usize),
    layers: Vec<Layer>,
    at: f64,
    main: [usize; 2],
}
impl Scene {
    /// Source detections and pixels follow identical frame geometry. Clip
    /// after rotation so a corner that swings back on screen stays covered.
    pub(crate) fn project(&self, source: super::Rect4, pad: f64) -> Vec<super::Rect4> {
        let (w, h) = (self.size.0 as f32, self.size.1 as f32);
        let mut out = Vec::new();
        for layer in &self.layers {
            if !matches!(layer.kind, Kind::Main) || layer.opacity <= 0. {
                continue;
            }
            let Some(found) = crate::editor_ui::auto_blur::project(source, layer.uv, FULL, (1, 1))
            else {
                continue;
            };
            let dst = rect(layer.dst);
            let scale = layer
                .cutout
                .as_ref()
                .map_or(1., |c| 1. - 2. * c.options.padding.clamp(0., 40.) / 100.);
            let rotation = egui::emath::Rot2::from_angle(layer.angle);
            let mut corners = Rect::NOTHING;
            for x in [found[0], found[2]] {
                for y in [found[1], found[3]] {
                    let local = egui::vec2(x as f32 - 0.5, y as f32 - 0.5) * dst.size() * scale;
                    corners.extend_with(dst.center() + rotation * local);
                }
            }
            let r = corners.expand(pad as f32);
            let bounds = [r.left() / w, r.top() / h, r.right() / w, r.bottom() / h]
                .map(|v| v.clamp(0., 1.) as f64);
            if super::rect_valid(bounds) {
                out.push(bounds);
            }
        }
        out
    }

    pub fn new(e: &Edit, at: f64, size: (usize, usize), preview: bool) -> Self {
        let (w, h) = (size.0 as f32, size.1 as f32);
        let full_h = if !preview && e.has_sdvg() {
            h * 1920. / e.main_h().max(1) as f32
        } else {
            h
        };
        let off = if !preview && e.has_sdvg() && e.sdvg_top {
            full_h - h
        } else {
            0.
        };
        let frame_shape = |i| e.shape_at(i, at);
        let mut main = [0, size.1];
        if preview && e.has_sdvg() {
            let (l, r) = e.sdvg_box(h);
            if e.sdvg_top {
                main[0] = r.round() as usize
            } else {
                main[1] = l.round() as usize
            }
        }
        let mut layers = Vec::new();
        let mut slot = 0;
        for (mut dst, src) in e.regions_at(w, full_h, at) {
            dst[1] -= off;
            dst[3] -= off;
            let mut layer = Layer {
                dst,
                uv: FULL,
                angle: 0.,
                opacity: 1.,
                shape: FrameShape::Rect,
                kind: Kind::Main,
                cutout: None,
            };
            match src {
                Src::Black => continue,
                Src::Stock(uv) => {
                    if !preview {
                        continue;
                    }
                    layer.uv = uv;
                    layer.kind = Kind::Stock;
                }
                Src::Backdrop(_, uv) | Src::Mirror(uv) => {
                    let i = if let Src::Backdrop(k, _) = src {
                        k
                    } else {
                        slot
                    };
                    if e.studio
                        .cutouts
                        .iter()
                        .any(|c| c.active(i, at) && c.options.bg == Background::Transparent)
                    {
                        continue;
                    }
                    layer.uv = uv;
                    layer.kind = Kind::Back(true);
                    layer.shape = frame_shape(i);
                }
                Src::Blur => {
                    if e.studio
                        .cutouts
                        .iter()
                        .any(|c| c.active(0, at) && c.options.bg == Background::Transparent)
                    {
                        continue;
                    }
                    layer.uv = e.crop_at(at).unwrap_or(super::WHOLE).map(|v| v as f32);
                    layer.kind = Kind::Back(false);
                }
                Src::Frame(uv) => {
                    layer.uv = uv;
                    let (_, angle, opacity) = e.studio.transform(slot, at, dst, (w, full_h));
                    layer.angle = angle;
                    layer.opacity = opacity;
                    layer.cutout = e
                        .studio
                        .cutouts
                        .iter()
                        .rev()
                        .find(|c| c.active(slot, at))
                        .cloned();
                    layer.shape = frame_shape(slot);
                    slot += 1;
                    if let Some(a) = layer.shape.mask_aspect() {
                        layer.dst = bounds(crate::frame_ui::bounds(rect(dst), layer.shape));
                        layer.uv = bounds(crate::frame_ui::crop_uv(
                            rect(uv),
                            e.size.0 as f32 / e.size.1.max(1) as f32,
                            a,
                        ));
                    }
                }
            }
            if rect(layer.dst).is_positive() && rect(layer.dst).is_finite() {
                layers.push(layer);
            }
        }
        layers.sort_by_key(|layer| match layer.kind {
            Kind::Back(_) => 0,
            Kind::Main
                if layer
                    .cutout
                    .as_ref()
                    .is_some_and(|c| c.options.bg == Background::Transparent) =>
            {
                2
            }
            Kind::Main => 1,
            Kind::Stock => 3,
        });
        Self {
            size,
            layers,
            at,
            main,
        }
    }
}

#[derive(Default)]
struct External {
    path: String,
    decoder: Option<Decoder>,
    shown: Option<usize>,
    frame: Option<Frame>,
    size: (usize, usize),
    duration: f64,
}
impl External {
    fn fetch(&mut self, c: &Cutout, at: f64, stop: &AtomicBool) -> Result<Option<&Frame>> {
        let Some(path) = c.external() else {
            return Ok(None);
        };
        let video = c.options.bg == Background::Video;
        if self.path != path {
            if !Path::new(path).is_file() {
                return Err(crate::t("Проверь путь к фону вебки.").into());
            }
            let (duration, (w, h), _) = crate::ff::probe(path);
            if w == 0 || h == 0 || (video && duration <= 0.) {
                return Err(crate::t("Не удалось открыть собственный фон камеры.").into());
            }
            let k = (1080. / w.max(h) as f64).min(1.);
            *self = Self {
                path: path.to_owned(),
                duration,
                size: (
                    ((w as f64 * k).round() as usize).max(2),
                    ((h as f64 * k).round() as usize).max(2),
                ),
                ..Default::default()
            };
        }
        let frame = if video {
            (((at - c.from + c.offset).max(0.) % self.duration) * 30. + 1e-7).floor() as usize
        } else {
            0
        };
        if self.shown == Some(frame) {
            return Ok(self.frame.as_ref());
        }
        let (w, h) = self.size;
        if !video {
            let rgb = Decoder::open(
                &[
                    "-i",
                    path,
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
                false,
            )?
            .next(stop)?
            .ok_or(crate::t("Не удалось прочитать изображение фона."))?;
            self.frame = Some((w, h, rgb));
            self.shown = Some(0);
        } else {
            if self.shown.is_none_or(|old| frame < old || frame - old > 6) || self.decoder.is_none()
            {
                let from = frame as f64 / 30.;
                self.decoder = Some(Decoder::video(
                    path,
                    from,
                    (self.duration - from).max(1. / 30.),
                    30,
                    w,
                    h,
                    "",
                    false,
                )?);
                self.shown = frame.checked_sub(1);
            }
            while self.shown != Some(frame) {
                let Some(rgb) = self.decoder.as_mut().unwrap().next(stop)? else {
                    self.decoder = None;
                    if self.frame.is_some() {
                        break;
                    }
                    return Err(crate::t("Не удалось прочитать кадр видеофона.").into());
                };
                self.frame = Some((w, h, rgb));
                self.shown = Some(self.shown.map_or(0, |v| v + 1));
            }
        }
        Ok(self.frame.as_ref())
    }
}
struct Entry {
    reader: MatteReader,
    external: External,
}
pub(crate) struct Renderer {
    mattes: HashMap<String, Entry>,
    pool: rayon::ThreadPool,
}
impl Renderer {
    pub fn new(preview: bool) -> Result<Self> {
        let workers = crate::performance::threads().clamp(1, if preview { 3 } else { 12 });
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(workers as usize)
            .build()
            .map_err(|_| crate::t("Не удалось выделить потоки для рамок."))?;
        Ok(Self {
            mattes: HashMap::new(),
            pool,
        })
    }
    pub fn frame(
        &mut self,
        scene: &Scene,
        frame: &Frame,
        stock: Option<&Frame>,
        stop: &AtomicBool,
    ) -> Result<Frame> {
        let (w, h) = scene.size;
        if w == 0 || h == 0 || w.saturating_mul(h) > 40_000_000 {
            return Err(crate::t("Неподдерживаемый размер кадра.").into());
        }
        if frame.0 == 0
            || frame.1 == 0
            || frame.0.saturating_mul(frame.1).saturating_mul(3) != frame.2.len()
        {
            return Err(crate::t("Не удалось прочитать кадр.").into());
        }
        let mut out = vec![0; w * h * 3];
        let mut active = Vec::new();
        for l in &scene.layers {
            check(stop)?;
            let backing;
            let (input, mirror) = match l.kind {
                Kind::Main => (frame, false),
                Kind::Back(mirror) => {
                    let img =
                        crate::frame_ui::backdrop_rgb(frame, l.uv, rect(l.dst).aspect_ratio());
                    backing = (img.width() as usize, img.height() as usize, img.into_raw());
                    (&backing, mirror)
                }
                Kind::Stock => {
                    if let Some(stock) = stock {
                        (stock, false)
                    } else {
                        continue;
                    }
                }
            };
            let mut matte = None;
            let mut external = None;
            let blurred;
            if let Some(c) = &l.cutout {
                let key = format!("{}:{:?}", c.key, c.options);
                if !self.mattes.contains_key(&key) {
                    self.mattes.insert(
                        key.clone(),
                        Entry {
                            reader: MatteReader::open(c)?,
                            external: External::default(),
                        },
                    );
                }
                let entry = self.mattes.get_mut(&key).unwrap();
                active.push(key);
                matte = Some(entry.reader.get(c, scene.at)?);
                if c.options.bg == Background::Blur {
                    let img =
                        crate::frame_ui::backdrop_rgb(frame, l.uv, rect(l.dst).aspect_ratio());
                    blurred = (img.width() as usize, img.height() as usize, img.into_raw());
                    external = Some(&blurred);
                } else {
                    external = entry.external.fetch(c, scene.at, stop)?;
                }
            }
            let main = if matches!(l.kind, Kind::Stock) {
                [0, h]
            } else {
                scene.main
            };
            self.pool
                .install(|| draw(&mut out, w, h, main, l, input, mirror, matte, external));
        }
        self.mattes.retain(|k, _| active.contains(k));
        Ok((w, h, out))
    }
}

#[inline(always)]
fn sample<const N: usize>(rgb: &[u8], w: usize, h: usize, u: f32, v: f32) -> [u8; N] {
    let x = (u * w as f32 - 0.5).clamp(0., (w - 1) as f32);
    let y = (v * h as f32 - 0.5).clamp(0., (h - 1) as f32);
    let (a, b) = (x as usize, y as usize);
    let (c, d) = ((a + 1).min(w - 1), (b + 1).min(h - 1));
    let (fx, fy) = (x - a as f32, y - b as f32);
    std::array::from_fn(|i| {
        let first =
            rgb[(b * w + a) * N + i] as f32 * (1. - fx) + rgb[(b * w + c) * N + i] as f32 * fx;
        let second =
            rgb[(d * w + a) * N + i] as f32 * (1. - fx) + rgb[(d * w + c) * N + i] as f32 * fx;
        (first * (1. - fy) + second * fy + 0.5) as u8
    })
}
#[inline]
fn over(base: Pixel, fg: Pixel, alpha: f32) -> Pixel {
    if alpha >= 1. {
        return fg;
    }
    if alpha <= 0. {
        return base;
    }
    std::array::from_fn(|i| (base[i] as f32 * (1. - alpha) + fg[i] as f32 * alpha + 0.5) as u8)
}
#[inline]
fn mask(m: &Matte, plane: &[u8], x: f32, y: f32) -> f32 {
    if plane.is_empty() || !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
        return 0.;
    }
    sample::<1>(plane, m.width, m.height, x, y)[0] as f32 / 255.
}
#[inline]
fn shape_alpha(shape: FrameShape, x: f32, y: f32, w: f32, h: f32) -> f32 {
    if shape == FrameShape::Rect {
        return 1.;
    }
    if let Some(pct) = shape.rounded_pct() {
        let r = w.min(h) * pct as f32 / 100.;
        let u = ((x - 0.5).abs() * w - w * 0.5 + r).max(0.);
        let v = ((y - 0.5).abs() * h - h * 0.5 + r).max(0.);
        (r + 0.5 - (u * u + v * v).sqrt()).clamp(0., 1.)
    } else {
        (0.5 + (0.5 - ((x - 0.5).powi(2) + (y - 0.5).powi(2)).sqrt()) * w.min(h)).clamp(0., 1.)
    }
}
fn draw(
    out: &mut [u8],
    w: usize,
    h: usize,
    main: [usize; 2],
    l: &Layer,
    source: &Frame,
    mirror: bool,
    matte: Option<&Matte>,
    back: Option<&Frame>,
) {
    let r = rect(l.dst);
    let (sin, cos) = l.angle.sin_cos();
    let (width, height) = (r.width(), r.height());
    let (cx, cy) = (r.center().x, r.center().y);
    let rx = (width * cos.abs() + height * sin.abs()) * 0.5;
    let ry = (height * cos.abs() + width * sin.abs()) * 0.5;
    let x0 = ((cx - rx).floor() as usize).min(w);
    let y0 = ((cy - ry).floor() as usize).max(main[0]).min(h);
    let x1 = ((cx + rx).ceil() as usize).min(w);
    let y1 = ((cy + ry).ceil() as usize).min(main[1]).min(h);
    if x0 >= x1 || y0 >= y1 || l.opacity <= 0. {
        return;
    }
    let backdrop = matches!(l.kind, Kind::Back(_));
    let uv = if backdrop { FULL } else { l.uv };
    let (uw, vh) = (uv[2] - uv[0], uv[3] - uv[1]);
    let bg_uv = back
        .map(|(w, h, _)| {
            bounds(crate::frame_ui::crop_uv(
                rect(FULL),
                *w as f32 / *h as f32,
                width / height,
            ))
        })
        .unwrap_or(FULL);
    out[y0 * w * 3..y1 * w * 3]
        .par_chunks_mut(w * 3)
        .enumerate()
        .for_each(|(dy, row)| {
            let py = (y0 + dy) as f32 + 0.5 - cy;
            for (dx, pixel) in row[x0 * 3..x1 * 3].chunks_exact_mut(3).enumerate() {
                let px = (x0 + dx) as f32 + 0.5 - cx;
                let x = (px * cos + py * sin) / width + 0.5;
                let y = (py * cos - px * sin) / height + 0.5;
                if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) {
                    continue;
                }
                let base = [pixel[0], pixel[1], pixel[2]];
                let alpha = if backdrop {
                    1.
                } else {
                    shape_alpha(l.shape, x, y, width, height) * l.opacity
                };
                if alpha <= 0. {
                    continue;
                }
                let value = if let (Some(m), Some(c)) = (matte, &l.cutout) {
                    let opt = &c.options;
                    let padding = opt.padding.clamp(0., 40.) / 100.;
                    let sx = (x - 0.5) / (1. - 2. * padding) + 0.5;
                    let sy = (y - 0.5) / (1. - 2. * padding) + 0.5;
                    let u = uv[0] + uw * sx;
                    let v = uv[1] + vh * sy;
                    let mx = (u - m.uv[0]) / (m.uv[2] - m.uv[0]);
                    let my = (v - m.uv[1]) / (m.uv[3] - m.uv[1]);
                    let mut background = match opt.bg {
                        Background::Transparent => base,
                        Background::Color => opt.color,
                        _ => back
                            .map(|(w, h, p)| {
                                sample(
                                    p,
                                    *w,
                                    *h,
                                    bg_uv[0] + x * (bg_uv[2] - bg_uv[0]),
                                    bg_uv[1] + y * (bg_uv[3] - bg_uv[1]),
                                )
                            })
                            .unwrap_or(base),
                    };
                    if !m.shade.is_empty() {
                        let shade = mask(m, &m.shade, mx - 0.012, my - 0.018)
                            * opt.shadow.clamp(0., 100.)
                            / 100.;
                        background = over(background, [0; 3], shade);
                    }
                    if !m.edge.is_empty() {
                        background = over(background, opt.stroke, mask(m, &m.edge, mx, my));
                    }
                    let a = mask(m, &m.alpha, mx, my);
                    if a < 0.003 {
                        background
                    } else {
                        over(background, sample(&source.2, source.0, source.1, u, v), a)
                    }
                } else {
                    let u = uv[0] + uw * if mirror { 1. - x } else { x };
                    let value = sample(&source.2, source.0, source.1, u, uv[1] + vh * y);
                    if backdrop && l.shape.dim_backdrop() {
                        value.map(|c| ((c as u16 * 219 + 127) / 255) as u8)
                    } else {
                        value
                    }
                };
                pixel.copy_from_slice(&over(base, value, alpha));
            }
        });
}
fn encoder(path: &Path, w: usize, h: usize, gray: bool) -> Result<Encoder> {
    let fmt = if gray { "gray" } else { "rgb24" };
    let output = if gray { "gray" } else { "bgr0" };
    let threads = crate::performance::threads().clamp(1, 4).to_string();
    Encoder::new(&[
        "-filter_threads",
        &threads,
        "-f",
        "rawvideo",
        "-pix_fmt",
        fmt,
        "-video_size",
        &format!("{w}x{h}"),
        "-framerate",
        "30",
        "-i",
        "-",
        "-an",
        "-threads",
        &threads,
        "-c:v",
        "ffv1",
        "-level",
        "3",
        "-slicecrc",
        "1",
        "-pix_fmt",
        output,
        "-f",
        "matroska",
        &path.to_string_lossy(),
    ])
}
pub(crate) struct Export<'a> {
    pub work: &'a Path,
    pub step: &'a dyn Fn(String),
    pub stop: &'a AtomicBool,
    pub frames: &'a dyn Fn(usize, usize),
}
impl Export<'_> {
    fn report(&self, label: &str, i: usize, total: usize, offset: usize, all: usize) -> Result<()> {
        check(self.stop)?;
        (self.frames)(offset.saturating_add(i), all);
        if i == 1 || i.is_multiple_of(15) || i == total {
            (self.step)(crate::tf!("{label} · {i} из {total} кадров"));
        }
        Ok(())
    }
    pub fn camera(&self, e: &Edit) -> Result<PathBuf> {
        let path = self.work.join("camera.mkv");
        let (width, height) = e.out_size();
        let size = (
            width as usize,
            if e.has_sdvg() { e.main_h() } else { height } as usize,
        );
        let mut render = Renderer::new(false)?;
        let (w, h) = (e.size.0 as usize, e.size.1 as usize);
        let mut decoder = Decoder::video(
            &e.path,
            e.src_ss.unwrap_or(e.a),
            e.span(),
            30,
            w,
            h,
            "",
            false,
        )?;
        let encoder = encoder(&path, size.0, size.1, false)?;
        let total = (e.span() * 30. - 1e-8).ceil().max(1.) as usize;
        let mut all = total;
        if e.studio
            .privacy
            .areas
            .iter()
            .any(|a| a.from < e.b && a.to > e.a)
        {
            let span =
                e.span() - e.cut_total() + e.mapped_pauses().iter().map(|p| p.1).sum::<f64>();
            all = total.saturating_add((span * 30. - 1e-8).ceil().max(1.) as usize);
        }
        let mut n = 0;
        while let Some(mut rgb) = decoder.next(self.stop)? {
            if n == total {
                break;
            }
            let at = e.a + n as f64 / 30.;
            let scene = Scene::new(e, at, size, false);
            if e.look.color_on() || e.look.skin {
                let skin = if e.mode_at_scene(e.scene_at(at)) == "split" {
                    e.preview_scene(at)
                        .iter()
                        .find(|r| r.name.starts_with("Камера"))
                        .map(|r| r.rect)
                } else {
                    Some(e.scene_geometry(e.scene_at(at)).as_ref().unwrap_or(e).skin_rect())
                };
                e.look.apply_rgb(w, h, &mut rgb, skin);
            }
            let (_, _, out) = render.frame(&scene, &(w, h, rgb), None, self.stop)?;
            encoder.write(out, self.stop)?;
            n += 1;
            self.report(crate::t("Композиция камеры"), n, total, 0, all)?;
        }
        if n == 0 || n + 1 < total {
            return Err(crate::t("Не удалось собрать все кадры камеры.").into());
        }
        encoder.finish(self.stop)?;
        Ok(path)
    }
}

/// Convert a composited moment back to the original source clock. Freeze
/// privacy masks together with the picture during paused banners.
pub(in crate::edit) fn original_time(visible: f64, start: f64, cuts: &[(f64, f64)], pauses: &[(f64, f64)]) -> f64 {
    let mut t = visible;
    for &(at, duration) in pauses {
        if t < at {
            break;
        }
        if t < at + duration {
            t = at;
            break;
        }
        t -= duration;
    }
    for &(a, b) in cuts {
        if t + 1e-8 < a {
            break;
        }
        t += b - a;
    }
    start + t
}
fn mask_pixels(shield: &Shield, active: &[usize], at: f64, w: usize, h: usize) -> Vec<u8> {
    let mut mask = vec![0; w * h];
    for i in active {
        let Some([l, t, r, b]) = shield.areas[*i].active(at) else {
            continue;
        };
        // Round outward and pad by one pixel. Subsampling must never
        // uncover the outer strokes of a character.
        let x0 = ((l * w as f64).floor() as usize).saturating_sub(1);
        let y0 = ((t * h as f64).floor() as usize).saturating_sub(1);
        let x1 = ((r * w as f64).ceil() as usize + 1).min(w);
        let y1 = ((b * h as f64).ceil() as usize + 1).min(h);
        for y in y0..y1 {
            mask[y * w + x0..y * w + x1].fill(255);
        }
    }
    mask
}
impl Export<'_> {
    pub fn privacy(
        &self,
        e: &Edit,
        total: f64,
        chain: &mut String,
        inputs: &mut Vec<String>,
        cur: &mut String,
    ) -> Result<()> {
        let shield = &e.studio.privacy;
        let mut order: Vec<_> = (0..shield.areas.len())
            .filter(|&i| {
                let hit = &shield.areas[i];
                hit.from < e.b && hit.to > e.a
            })
            .collect();
        if order.is_empty() {
            return Ok(());
        }
        if order.iter().any(|&i| {
            let a = &shield.areas[i];
            a.to <= a.from
                || a.points.is_empty()
                || a.points.iter().any(|p| !super::rect_valid(p.1))
        }) {
            return Err(crate::t("Проверь области личных данных перед экспортом.").into());
        }
        order.sort_by(|&i, &j| shield.areas[i].from.total_cmp(&shield.areas[j].from));
        let path = self.work.join("privacy.mkv");
        let (ow, oh) = e.out_size();
        let k = (960. / ow.max(oh).max(1) as f64).min(1.);
        let w = super::super::even(ow as f64 * k).max(4) as usize;
        let h = super::super::even(oh as f64 * k).max(4) as usize;
        let count = (total * 30. - 1e-8).ceil().max(1.) as usize;
        let offset = if e.studio.needs_frames() {
            (e.span() * 30. - 1e-8).ceil().max(1.) as usize
        } else {
            0
        };
        let encoder = encoder(&path, w, h, true)?;
        let (cuts, pauses) = (e.cuts(), e.mapped_pauses());
        let mut active: Vec<usize> = Vec::new();
        let mut next = 0;
        for i in 0..count {
            let at = original_time(i as f64 / 30., e.a, &cuts, &pauses);
            while let Some(&j) = order.get(next).filter(|&&j| shield.areas[j].from <= at) {
                active.push(j);
                next += 1;
            }
            active.retain(|&j| shield.areas[j].to > at);
            encoder.write(mask_pixels(shield, &active, at, w, h), self.stop)?;
            self.report(
                crate::t("Личные данные"),
                i + 1,
                count,
                offset,
                count.saturating_add(offset),
            )?;
        }
        encoder.finish(self.stop)?;
        let idx = 1 + inputs.iter().filter(|v| *v == "-i").count();
        inputs.extend(["-i".into(), path.to_string_lossy().to_string()]);
        let strength = shield.strength.clamp(1., 100.);
        let radius = ((strength * ow.min(oh) as f64 / 1800.).round() as u32)
            .max(1)
            .min(ow.min(oh) / 2);
        let filter = match shield.style {
            Style::Blur => format!("boxblur={radius}:2:{}:2", radius / 2),
            Style::Fill => "drawbox=x=0:y=0:w=iw:h=ih:color=black:t=fill".into(),
            Style::Mosaic => {
                let block = (radius.max(3) * 2).min(ow.min(oh).max(2));
                format!(
                    "scale={}:{}:flags=area,scale={ow}:{oh}:flags=neighbor,setsar=1",
                    (ow / block).max(1),
                    (oh / block).max(1)
                )
            }
        };
        *chain += &format!(
            ";[{cur}]split[privbase][privcopy];[privcopy]{filter}[privblur];[{idx}:v]fps=30,scale={ow}:{oh}:flags=neighbor,format=gray[privalpha];[privblur][privalpha]alphamerge[privtop];[privbase][privtop]overlay=eof_action=repeat:repeatlast=1[protected]"
        );
        *cur = "protected".into();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::keys::{Curve, Key, Param, Target};
    use super::*;
    #[test]
    fn original_clock_accounts_for_freezes_and_cuts() {
        let t = |v| original_time(v, 3., &[(1., 2.)], &[(0.5, 0.5)]);
        assert_eq!(t(0.75), 3.5);
        assert_eq!(t(1.25), 3.75);
        assert_eq!(t(1.5), 5.);
        assert_eq!(t(2.), 5.5);
    }
    #[test]
    fn studio_preview_and_render_use_the_same_black_borders() {
        let mut e = Edit {
            mode: "fit".into(),
            size: (80, 40),
            dur: 3.,
            b: 3.,
            ..Default::default()
        };
        e.studio.put_key(
            Target::Frame(0),
            Param::Scale,
            Key { at: 0., value: 80., curve: Curve::Linear },
        );
        let mut renderer = Renderer::new(true).unwrap();
        let frame = (80, 40, vec![215u8; 80 * 40 * 3]);
        let stop = AtomicBool::new(false);
        for blur in [true, false, true] {
            e.set_blurred_edges(blur);
            let scene = |preview| Scene::new(&e, 1., (90, 160), preview);
            let a = renderer.frame(&scene(true), &frame, None, &stop).unwrap();
            let b = renderer.frame(&scene(false), &frame, None, &stop).unwrap();
            assert_eq!(a,b);
            assert_eq!(a.2[(90 * 80 + 45) * 3], 215);
            for y in [6, 155] {
                let v = a.2[(90 * y + 45) * 3];
                if blur { assert!(v > 100); } else { assert_eq!(v, 0); }
            }
        }
    }

    #[test]
    fn camera_zoom_rotation_and_opacity_share_geometry() {
        let mut e = Edit::default();
        e.mode = "frame".to_owned();
        e.size = (80, 40);
        e.b = 3.;
        e.dur = 3.;
        let mut renderer = Renderer::new(true).unwrap();
        let rgb: Vec<u8> = (0..3200)
            .flat_map(|i| {
                if i % 80 < 40 {
                    [255, 0, 0]
                } else {
                    [0, 255, 0]
                }
            })
            .collect();
        let frame = (80, 40, rgb);
        let stop = AtomicBool::new(false);
        for (param, val) in [
            (Param::Scale, 50.),
            (Param::Rotate, 180.),
            (Param::Opacity, 50.),
        ] {
            e.studio.put_key(
                Target::Frame(0),
                param,
                Key {
                    at: 0.,
                    value: val,
                    curve: Curve::Linear,
                },
            );
        }
        let preview = Scene::new(&e, 1., (80, 40), true);
        let saved = Scene::new(&e, 1., (80, 40), false);
        let projected = preview.project([0., 0., 0.5, 1.], 0.);
        assert_eq!(projected.len(), 1);
        assert!(
            projected[0]
                .iter()
                .zip([0.5, 0.25, 0.75, 0.75])
                .all(|(a, b)| (a - b).abs() < 1e-6)
        );
        let mut padded = preview.clone();
        let layer = padded
            .layers
            .iter_mut()
            .find(|l| matches!(l.kind, Kind::Main))
            .unwrap();
        layer.cutout = Some(Cutout {
            slot: 0,
            from: 0.,
            to: 1.,
            options: super::super::portrait::Options {
                padding: 10.,
                ..Default::default()
            },
            key: String::new(),
            offset: 0.,
            duration: 1.,
        });
        let projected = padded.project([0., 0., 0.5, 1.], 0.);
        assert!(
            projected[0]
                .iter()
                .zip([0.5, 0.3, 0.7, 0.7])
                .all(|(a, b)| (a - b).abs() < 1e-6)
        );
        let a = renderer.frame(&preview, &frame, None, &stop).unwrap();
        let b = renderer.frame(&saved, &frame, None, &stop).unwrap();
        assert_eq!(a, b);
        let px = |x: usize| &a.2[(20 * 80 + x) * 3..(20 * 80 + x) * 3 + 3];
        assert_eq!(px(5), &[0, 0, 0]);
        assert_eq!(px(30), &[0, 128, 0]);
        assert_eq!(px(50), &[128, 0, 0]);
    }
}
