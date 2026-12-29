//! MODNet is evaluated only on the chosen camera's source region. We
//! store a seekable compressed alpha track, never a copy of the user's RGB.
use super::{
    Edit, Rect4, Result, TempFile, WHOLE, Work, cache_path, check, clip_bounds,
    models::{Model, Network},
    pipe::Decoder,
    rect_valid, source_key,
};
use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use image::GrayImage;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
pub(crate) enum Background {
    #[default]
    Transparent,
    Blur,
    Color,
    Image,
    Video,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Options {
    pub bg: Background,
    pub color: [u8; 3],
    pub file: String,
    pub softness: f32,
    pub temporal: f32,
    pub threshold: f32,
    pub shadow: f32,
    pub outline: f32,
    pub stroke: [u8; 3],
    pub padding: f32,
    pub quality: usize,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            bg: Background::Transparent,
            color: [29, 31, 37],
            file: String::new(),
            softness: 1.1,
            temporal: 45.,
            threshold: 50.,
            shadow: 25.,
            outline: 0.,
            stroke: [255; 3],
            padding: 0.,
            quality: 1,
        }
    }
}
impl Options {
    pub fn file_bg(&self) -> bool {
        matches!(self.bg, Background::Image | Background::Video)
    }
    fn size_hz(&self) -> (usize, usize) {
        [(256, 15), (384, 24), (512, 30)][self.quality.min(2)]
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct Cutout {
    pub slot: usize,
    pub from: f64,
    pub to: f64,
    pub options: Options,
    pub key: String,
    /// Offset in the original matte after timeline edits.
    #[serde(default)]
    pub offset: f64,
    #[serde(default)]
    pub duration: f64,
}
impl Cutout {
    pub fn active(&self, slot: usize, at: f64) -> bool {
        self.slot == slot && at >= self.from && at < self.to
    }
    pub fn external(&self) -> Option<&str> {
        self.options.file_bg().then_some(self.options.file.as_str())
    }
    pub fn validate(&self) -> Result<()> {
        if self.external().is_some_and(|p| !Path::new(p).is_file()) {
            return Err(crate::t("Не найден файл фона камеры. Выбери изображение или видео заново.").into());
        }
        let _ = MatteReader::open(self)?;
        Ok(())
    }
}
const MAGIC: &[u8; 8] = b"FCMASK03";
const HEADER: u64 = 24;
fn crop_at(e: &Edit, slot: usize, at: f64) -> Option<Rect4> {
    let index = e.scene_at(at);
    let base = match e.mode_at_scene(index) {
        "split" => e.preview_scene(at).get(slot)?.rect,
        "fill" | "crop" => e.scene_geometry(index).as_ref().unwrap_or(e).fill_rect(),
        _ => e.crop_at(at).unwrap_or(WHOLE),
    };
    let crop = e.studio.frame_crop(slot, at, base);
    rect_valid(crop).then_some(crop)
}
fn size(uv: Rect4, source: (u32, u32), side: usize) -> (usize, usize) {
    let w = (uv[2] - uv[0]) * source.0 as f64;
    let h = (uv[3] - uv[1]) * source.1 as f64;
    let scale = side as f64 / w.max(h).max(1.);
    let align = |x: f64| (((x * scale / 32.).round() as usize) * 32).clamp(64, side);
    (align(w), align(h))
}
fn input(rgb: &[u8], source: (usize, usize), uv: Rect4, w: usize, h: usize) -> Vec<f32> {
    let mut data = vec![0.; 3 * w * h];
    let (sw, sh) = source;
    let coord = |p: usize, count: usize, k: usize, side: usize| {
        let v = (uv[k] + (uv[k + 2] - uv[k]) * (p as f64 + 0.5) / count as f64) * side as f64 - 0.5;
        let v = v.clamp(0., (side - 1) as f64);
        (v as usize, (v as usize + 1).min(side - 1), v.fract() as f32)
    };
    let xs: Vec<_> = (0..w).map(|x| coord(x, w, 0, sw)).collect();
    for y in 0..h {
        let (y0, y1, fy) = coord(y, h, 1, sh);
        for (x, &(x0, x1, fx)) in xs.iter().enumerate() {
            for c in 0..3 {
                let sample = |row| {
                    (rgb[(row * sw + x0) * 3 + c] as f32) * (1. - fx)
                        + (rgb[(row * sw + x1) * 3 + c] as f32) * fx
                };
                data[c * w * h + y * w + x] =
                    (sample(y0) * (1. - fy) + sample(y1) * fy) / 127.5 - 1.;
            }
        }
    }
    data
}
fn stabilize(pred: &mut [f32], old: &[f32], opts: &Options) {
    let k = opts.temporal.clamp(0., 95.) / 100.;
    for (i, v) in pred.iter_mut().enumerate() {
        *v = v.clamp(0., 1.);
        if let Some(p) = old.get(i) {
            // Suppress flicker on still edges but don't leave a trail behind
            // fast hands. Hard cuts clear the history before this pass.
            let keep = k * (1. - (*v - *p).abs() * 1.7).clamp(0., 1.);
            *v = *v * (1. - keep) + *p * keep;
        }
    }
}
fn encode_alpha(pred: &[f32], w: usize, h: usize, opts: &Options) -> Vec<u8> {
    let gain = ((opts.threshold - 50.) / 50.).clamp(-1., 1.);
    let data: Vec<_> = pred
        .iter()
        .map(|&v| {
            let x = (v + gain * v * (1. - v) * 1.8).clamp(0., 1.);
            (x * 255.).round() as u8
        })
        .collect();
    if opts.softness <= 0.05 {
        return data;
    }
    let img = GrayImage::from_raw(w as u32, h as u32, data).unwrap();
    image::imageops::blur(&img, (opts.softness * 0.55).clamp(0.25, 4.)).into_raw()
}
fn cache_key(e: &Edit, slot: usize, from: f64, to: f64, opts: &Options) -> Result<String> {
    use super::keys::{Param, Target};
    let frame = Target::Frame(slot);
    let tracks = [Param::PanX, Param::PanY, Param::Zoom].map(|p| e.studio.track(frame, p));
    let follows = e
        .studio
        .follows
        .iter()
        .filter(|p| p.slot == slot)
        .collect::<Vec<_>>();
    let settings = (opts.quality, opts.softness, opts.temporal, opts.threshold);
    let (mode,_,crop,fill_x,_,_)=e.stable_framing();
    let rects = if e.scenes.is_empty() {
        Some(&e.rects)
    } else {
        None
    };
    source_key(
        e,
        &format!(
            "portrait3:{}:{slot}:{from:.9}:{to:.9}:{:?}",
            Model::Portrait.digest(),
            (
                settings, mode, crop, fill_x, &e.scenes, rects, tracks, follows
            )
        ),
    )
}
fn validate_background(path: &str, bg: Background, stop: &std::sync::atomic::AtomicBool) -> Result<()> {
    check(stop)?;
    if !Path::new(path).is_file() {
        return Err(crate::t("Выбери доступный файл фона.").into());
    }
    let error = crate::t("Не удалось открыть выбранный фон.");
    if bg == Background::Image {
        // A truncated PNG can still report valid dimensions from its header.
        // Verify the pixels before reusing a cached mask or starting inference.
        let mut reader = image::ImageReader::open(path)
            .and_then(|r| r.with_guessed_format())
            .map_err(|_| error)?;
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(256 * 1024 * 1024);
        reader.limits(limits);
        reader.decode().map_err(|_| error)?;
    } else {
        let (duration, (w, h), _) = crate::ff::export_probe(path, stop);
        check(stop)?;
        if w == 0 || h == 0 || !duration.is_finite() || duration < 0.03 {
            return Err(error.into());
        }
    }
    check(stop)
}

pub(crate) fn remove(
    e: &Edit,
    slot: usize,
    from: f64,
    to: f64,
    opts: &Options,
    work: &Work,
) -> Result<Cutout> {
    crate::store::require_neural()?;
    clip_bounds(e, from, to)?;
    let cutout = Cutout {
        slot,
        from,
        to,
        options: opts.clone(),
        key: cache_key(e, slot, from, to, opts)?,
        offset: 0.,
        duration: to - from,
    };
    if let Some(p) = cutout.external() {
        validate_background(p, opts.bg, work.stop)?;
    }
    if cutout.validate().is_ok() {
        return Ok(cutout);
    }
    let (side, hz) = opts.size_hz();
    let count = ((to - from) * hz as f64 - 1e-8).ceil().max(1.) as usize;
    if count > 10_000_000 {
        return Err(crate::t("Раздели длинную запись на части перед удалением фона.").into());
    }
    let path = cache_path(&cutout.key, "fcm")?;
    let dir = path.parent().ok_or(crate::t("Недоступен кэш маски."))?;
    fs::create_dir_all(dir).map_err(|e| crate::store::disk_hint(&e))?;
    let temp = TempFile::new(dir);
    let mut file = temp.create()?;
    let disk = |e: std::io::Error| crate::store::disk_hint(&e);
    file.write_all(MAGIC).map_err(disk)?;
    file.write_all(&(count as u64).to_le_bytes())
        .map_err(disk)?;
    file.write_all(&(hz as u64).to_le_bytes()).map_err(disk)?;
    file.seek(SeekFrom::Start(HEADER + 8 * (count as u64 + 1)))
        .map_err(disk)?;
    let _ai = crate::performance::acquire_ai(work.stop)?;
    let mut net = Network::new(Model::Portrait, work.stop, work.step)?;
    let mut offsets = Vec::with_capacity(count + 1);
    let mut last_scene = None;
    let mut prev = Vec::new();
    let mut prev_size = (0, 0);
    let mut found = false;
    // In a fixed shot the decoder crops first. With camera motion or
    // changing scenes we sample exactly the frame's interpolated ROI.
    let locked = e.scenes.is_empty() && e.studio.follows.is_empty() && e.studio.tracks.is_empty();
    let fixed = crop_at(e, slot, from).filter(|_| locked);
    let (sw, sh, pre) = if let Some(crop) = fixed {
        let (w, h) = size(crop, e.size, side);
        (w, h, format!("{},", e.px(crop)))
    } else {
        (e.size.0 as usize, e.size.1 as usize, String::new())
    };
    let mut decoder = Decoder::analysis(&e.path, from, to - from, hz, sw, sh, &pre)?;
    for i in 0..count {
        check(work.stop)?;
        let at = from + i as f64 / hz as f64;
        let Some(rgb) = decoder.next(work.stop)? else {
            if i + 1 == count && i > 0 {
                break;
            }
            return Err(crate::t("Не удалось прочитать все кадры для маски камеры.").into());
        };
        let scene = e.scene_at(at);
        let uv = crop_at(e, slot, at);
        let rect = uv.unwrap_or(WHOLE);
        let (w, h) = size(rect, e.size, side);
        let parts = if uv.is_some() {
            let input = input(
                &rgb,
                (sw, sh),
                if fixed.is_some() { WHOLE } else { rect },
                w,
                h,
            );
            let mut prediction =
                net.predict(&input, [1, 3, h as i64, w as i64], w * h, work.stop)?;
            if last_scene.is_none_or(|old| !e.same_camera_shot(old, scene)) || prev_size != (w, h) {
                prev.clear();
            }
            stabilize(&mut prediction, &prev, opts);
            let alpha = encode_alpha(&prediction, w, h, opts);
            found |= alpha.iter().filter(|v| **v > 128).take(100).count() >= 100;
            prev = prediction;
            prev_size = (w, h);
            last_scene = Some(scene);
            alpha
        } else {
            prev.clear();
            vec![0; w * h]
        };
        offsets.push(file.stream_position().map_err(disk)?);
        for v in rect {
            file.write_all(&v.to_le_bytes()).map_err(disk)?;
        }
        file.write_all(&(w as u16).to_le_bytes()).map_err(disk)?;
        file.write_all(&(h as u16).to_le_bytes()).map_err(disk)?;
        let mut zip = ZlibEncoder::new(&mut file, Compression::fast());
        zip.write_all(&parts).map_err(disk)?;
        zip.finish().map_err(disk)?;
        work.progress(&crate::tf!("Удаляю фон · {}", net.device()), i + 1, count)?;
    }
    if !found {
        return Err(
            crate::t("Не удалось отделить человека. Проверь рамку камеры и чувствительность.").into(),
        );
    }
    file.seek(SeekFrom::Start(8)).map_err(disk)?;
    file.write_all(&(offsets.len() as u64).to_le_bytes())
        .map_err(disk)?;
    offsets.push(file.seek(SeekFrom::End(0)).map_err(disk)?);
    file.seek(SeekFrom::Start(HEADER)).map_err(disk)?;
    for offset in offsets {
        file.write_all(&offset.to_le_bytes()).map_err(disk)?;
    }
    file.sync_all().map_err(disk)?;
    drop(file);
    check(work.stop)?;
    if cache_key(e, slot, from, to, opts)? != cutout.key {
        return Err(crate::t("Исходник изменился во время обработки маски.").into());
    }
    temp.publish(&path)?;
    Ok(cutout)
}

pub(super) struct Matte {
    pub uv: [f32; 4],
    pub width: usize,
    pub height: usize,
    pub alpha: Vec<u8>,
    pub edge: Vec<u8>,
    pub shade: Vec<u8>,
}
pub(super) struct MatteReader {
    file: fs::File,
    count: usize,
    hz: usize,
    len: u64,
    current: Option<(usize, Matte)>,
}
const ERROR: &str = "Маска камеры недоступна или повреждена. Повтори удаление фона.";
impl MatteReader {
    pub fn open(c: &Cutout) -> Result<Self> {
        let mut file = fs::File::open(cache_path(&c.key, "fcm")?).map_err(|_| ERROR)?;
        let len = file.metadata().map_err(|_| ERROR)?.len();
        let mut head = [0; HEADER as usize];
        file.read_exact(&mut head).map_err(|_| ERROR)?;
        let count = u64::from_le_bytes(head[8..16].try_into().unwrap()) as usize;
        let hz = u64::from_le_bytes(head[16..24].try_into().unwrap()) as usize;
        let duration = if c.duration > 0. {
            c.duration
        } else {
            c.to - c.from
        };
        if &head[..8] != MAGIC
            || count == 0
            || count > 10_000_000
            || ![15, 24, 30].contains(&hz)
            || HEADER + 8 * (count as u64 + 1) > len
            || !duration.is_finite()
            || !c.offset.is_finite()
            || c.offset < 0.
            || c.to <= c.from
            || c.offset + c.to - c.from > duration + 1e-5
            || (duration * hz as f64 - count as f64).abs() > 1.01
        {
            return Err(ERROR.into());
        }
        Ok(Self {
            file,
            count,
            hz,
            len,
            current: None,
        })
    }
    pub fn get(&mut self, c: &Cutout, at: f64) -> Result<&Matte> {
        let i = (((at - c.from + c.offset) * self.hz as f64 + 1e-8).floor() as usize)
            .min(self.count - 1);
        if self.current.as_ref().is_none_or(|(old, _)| *old != i) {
            self.file
                .seek(SeekFrom::Start(HEADER + 8 * i as u64))
                .map_err(|_| ERROR)?;
            let mut offsets = [0; 16];
            self.file.read_exact(&mut offsets).map_err(|_| ERROR)?;
            let start = u64::from_le_bytes(offsets[..8].try_into().unwrap());
            let end = u64::from_le_bytes(offsets[8..].try_into().unwrap());
            if end > self.len || end.saturating_sub(start) <= 36 || end - start > 512 * 512 + 4096 {
                return Err(ERROR.into());
            }
            self.file.seek(SeekFrom::Start(start)).map_err(|_| ERROR)?;
            let mut desc = [0; 36];
            self.file.read_exact(&mut desc).map_err(|_| ERROR)?;
            let uv = std::array::from_fn(|i| {
                f64::from_le_bytes(desc[8 * i..8 * i + 8].try_into().unwrap())
            });
            let w = u16::from_le_bytes(desc[32..34].try_into().unwrap()) as usize;
            let h = u16::from_le_bytes(desc[34..36].try_into().unwrap()) as usize;
            if !rect_valid(uv) || !(64..=512).contains(&w) || !(64..=512).contains(&h) {
                return Err(ERROR.into());
            }
            let mut alpha = Vec::with_capacity(w * h);
            ZlibDecoder::new((&mut self.file).take(end - start - 36))
                .take((w * h + 1) as u64)
                .read_to_end(&mut alpha)
                .map_err(|_| ERROR)?;
            if alpha.len() != w * h {
                return Err(ERROR.into());
            }
            let stroke =
                (c.options.outline.clamp(0., 14.) * w.max(h) as f32 / 512.).ceil() as usize;
            let edge = if stroke > 0 {
                dilate(&alpha, w, h, stroke)
            } else {
                Vec::new()
            };
            let shade = if c.options.shadow > 0. {
                let img = GrayImage::from_raw(w as u32, h as u32, alpha.clone()).ok_or(ERROR)?;
                image::imageops::fast_blur(&img, 0.013 * w.max(h) as f32).into_raw()
            } else {
                Vec::new()
            };
            self.current = Some((
                i,
                Matte {
                    uv: uv.map(|v| v as f32),
                    width: w,
                    height: h,
                    alpha,
                    edge,
                    shade,
                },
            ));
        }
        Ok(&self.current.as_ref().unwrap().1)
    }
}
fn dilate(alpha: &[u8], w: usize, h: usize, r: usize) -> Vec<u8> {
    let mut tmp = vec![0u8; w * h];
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        let row = &alpha[y * w..(y + 1) * w];
        for x in 0..w {
            tmp[y * w + x] = *row[x.saturating_sub(r)..=(x + r).min(w - 1)]
                .iter()
                .max()
                .unwrap();
        }
    }
    for y in 0..h {
        for y2 in y.saturating_sub(r)..=(y + r).min(h - 1) {
            for x in 0..w {
                out[y * w + x] = out[y * w + x].max(tmp[y2 * w + x]);
            }
        }
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn background_requires_decodable_pixels_before_reusing_a_mask() {
        use std::sync::atomic::AtomicBool;
        let path = std::env::temp_dir().join(format!("fc-portrait-{:016x}.png", rand::random::<u64>()));
        let name = path.to_str().unwrap();
        let stop = AtomicBool::new(false);
        image::RgbaImage::new(32, 24).save(&path).unwrap();
        assert!(validate_background(name, Background::Image, &stop).is_ok());
        assert!(validate_background(name, Background::Image, &AtomicBool::new(true)).is_err());
        let data = fs::read(&path).unwrap();
        fs::write(&path, &data[..33]).unwrap(); // PNG signature and complete IHDR
        assert!(validate_background(name, Background::Image, &stop).is_err());
        fs::write(&path, b"broken image").unwrap();
        assert!(validate_background(name, Background::Image, &stop).is_err());
        fs::remove_file(&path).unwrap();
        assert!(validate_background(name, Background::Image, &stop).is_err());
    }

    #[test]
    fn edges_stabilize_without_motion_ghosts() {
        let mut alpha = [0.35, 0., 1.];
        stabilize(&mut alpha, &[0.4, 1., 0.], &Options::default());
        assert!(alpha[0] > 0.35 && alpha[0] < 0.4);
        assert_eq!(&alpha[1..], &[0., 1.]);
        let mut test = vec![0; 25];
        test[12] = 255;
        assert_eq!(
            dilate(&test, 5, 5, 1).iter().filter(|v| **v == 255).count(),
            9
        );
    }
    #[test]
    fn roi_network_never_samples_unrelated_game_pixels() {
        let image: Vec<u8> = (0..16)
            .flat_map(|i| if i % 4 < 2 { [255, 0, 0] } else { [0, 255, 0] })
            .collect();
        let v = input(&image, (4, 4), [0., 0., 0.5, 1.], 2, 4);
        assert!(v[..8].iter().all(|v| *v > 0.99));
        assert!(v[8..].iter().all(|v| *v < -0.99));
    }
}
