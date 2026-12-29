//! KUIELab MDX-Net A. One real vocal stem, residual = original - vocal.
//! 44.1 kHz stereo, centre-aligned 6144-point periodic Hann transforms.
//! Neither the source nor a full recording is held in memory.
use super::{
    Edit, Result, TempFile, Work, cache_path, check, clip_bounds,
    keys::{Param, Target},
    models::{Model, Network},
    pipe::Decoder,
    source_key,
};
use rustfft::{Fft, FftPlanner, num_complex::Complex32};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{BufWriter, Read, Write},
    path::Path,
    sync::Arc,
};

const RATE: usize = 44_100;
const BINS: usize = 2048;
const FFT: usize = 3 * BINS;
const FRAMES: usize = 512;
const HOP: usize = 1024;
const CHUNK: usize = (FRAMES - 1) * HOP;
// Discard unreliable context at each network edge and cosine-crossfade
// two predictions for each overlapping sample. No chunk-wise resampling.
const MARGIN: usize = 16 * HOP;
const STEP: usize = CHUNK - 4 * MARGIN;
const OVERLAP: usize = 2 * MARGIN;
const TENSOR: usize = 4 * BINS * FRAMES;
const HEADER: u64 = 80;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct Mix {
    pub key: String,
    pub from: f64,
    pub to: f64,
    pub voice: f64,
    pub bed: f64,
    pub audio_track: usize,
    pub enabled: bool,
}
fn samples(from: f64, to: f64) -> usize {
    ((to - from) * RATE as f64).round().max(0.) as usize
}
fn id(e: &Edit, from: f64, to: f64) -> Result<String> {
    source_key(
        e,
        &format!(
            "mdx-a-3:{}:{}:{from:.9}:{to:.9}",
            Model::Voice.digest(),
            e.audio_track.unwrap_or(0)
        ),
    )
}
fn header(count: usize) -> Vec<u8> {
    // RF64 avoids a 4 GiB limit for long broadcasts. All audio sizes are
    // known before writing, so there is never a partially valid header.
    let bytes = (count as u64).saturating_mul(8);
    let mut h = b"RF64\xff\xff\xff\xffWAVEds64".to_vec();
    h.extend(28u32.to_le_bytes());
    h.extend(bytes.saturating_add(HEADER - 8).to_le_bytes());
    h.extend(bytes.to_le_bytes());
    h.extend((count as u64).to_le_bytes());
    h.extend(0u32.to_le_bytes());
    h.extend(b"fmt ");
    h.extend(16u32.to_le_bytes());
    h.extend(3u16.to_le_bytes());
    h.extend(2u16.to_le_bytes());
    h.extend((RATE as u32).to_le_bytes());
    h.extend((RATE as u32 * 8).to_le_bytes());
    h.extend(8u16.to_le_bytes());
    h.extend(32u16.to_le_bytes());
    h.extend(b"data\xff\xff\xff\xff");
    h
}
fn valid_file(path: &Path, count: usize) -> bool {
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let mut buf = [0u8; HEADER as usize];
    f.metadata()
        .is_ok_and(|m| m.len() == HEADER.saturating_add((count as u64).saturating_mul(8)))
        && f.read_exact(&mut buf).is_ok()
        && buf.as_slice() == header(count)
}
struct Fourier {
    forward: Arc<dyn Fft<f32>>,
    inverse: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    bins: Vec<Complex32>,
    scratch: Vec<Complex32>,
}
impl Fourier {
    fn new() -> Self {
        let mut planner = FftPlanner::new();
        let forward = planner.plan_fft_forward(FFT);
        let inverse = planner.plan_fft_inverse(FFT);
        let need = forward
            .get_inplace_scratch_len()
            .max(inverse.get_inplace_scratch_len());
        Self {
            forward,
            inverse,
            window: (0..FFT)
                .map(|i| 0.5 - 0.5 * (i as f32 * std::f32::consts::TAU / FFT as f32).cos())
                .collect(),
            bins: vec![Complex32::ZERO; FFT],
            scratch: vec![Complex32::ZERO; need],
        }
    }
    fn transform(&mut self, chunk: &[[f32; 2]]) -> Vec<f32> {
        let mut data = vec![0.; TENSOR];
        for ch in 0..2 {
            for t in 0..FRAMES {
                for (i, p) in self.bins.iter_mut().enumerate() {
                    let k = (t * HOP + i).abs_diff(FFT / 2);
                    let k = if k >= CHUNK { 2 * CHUNK - 2 - k } else { k };
                    *p = Complex32::new(chunk[k][ch] * self.window[i], 0.);
                }
                self.forward
                    .process_with_scratch(&mut self.bins, &mut self.scratch);
                for (f, p) in self.bins[..BINS].iter().enumerate() {
                    let offset = (2 * ch * BINS + f) * FRAMES + t;
                    data[offset] = p.re;
                    data[offset + BINS * FRAMES] = p.im;
                }
            }
        }
        data
    }
    fn reconstruct(&mut self, data: &[f32]) -> Vec<[f32; 2]> {
        let mut chunk = vec![[0.; 2]; CHUNK];
        let mut weight = vec![0.; CHUNK];
        for t in 0..FRAMES {
            for ch in 0..2 {
                self.bins.fill(Complex32::ZERO);
                for f in 0..BINS {
                    let offset = (2 * ch * BINS + f) * FRAMES + t;
                    let v = Complex32::new(data[offset], data[offset + BINS * FRAMES]);
                    self.bins[f] = v;
                    if f > 0 {
                        self.bins[FFT - f] = v.conj();
                    }
                }
                self.inverse
                    .process_with_scratch(&mut self.bins, &mut self.scratch);
                for i in 0..FFT {
                    let n = (t * HOP + i).wrapping_sub(FFT / 2);
                    if n >= CHUNK {
                        continue;
                    }
                    let w = self.window[i];
                    chunk[n][ch] += self.bins[i].re * w;
                    if ch == 0 {
                        weight[n] += w * w * FFT as f32;
                    }
                }
            }
        }
        for (pair, w) in chunk.iter_mut().zip(weight) {
            if w > 1e-8 {
                pair[0] /= w;
                pair[1] /= w
            }
        }
        chunk
    }
}
fn blend(predicted: &mut [[f32; 2]], prev: &[[f32; 2]]) {
    for (i, (dst, old)) in predicted.iter_mut().zip(prev).enumerate() {
        let u = 0.5 - 0.5 * (i as f32 * std::f32::consts::PI / prev.len() as f32).cos();
        for ch in 0..2 {
            dst[ch] = old[ch] * (1. - u) + dst[ch] * u;
        }
    }
}

pub(crate) fn separate(e: &Edit, from: f64, to: f64, work: &Work) -> Result<Mix> {
    crate::store::require_neural()?;
    clip_bounds(e, from, to)?;
    if !e.has_audio {
        return Err(crate::t("В этом клипе нет звука.").into());
    }
    let track = e.audio_track.unwrap_or(0);
    let mix = Mix {
        key: id(e, from, to)?,
        from,
        to,
        voice: 1.,
        bed: 0.,
        audio_track: track,
        enabled: true,
    };
    let path = cache_path(&mix.key, "wav")?;
    let count = samples(from, to);
    if count == 0 {
        return Err(crate::t("Выбери более длинный участок.").into());
    }
    if valid_file(&path, count) {
        return Ok(mix);
    }
    let dir = path.parent().ok_or(crate::t("Недоступен кэш звука."))?;
    fs::create_dir_all(dir).map_err(|e| crate::store::disk_hint(&e))?;
    let temp = TempFile::new(dir);
    let mut file = BufWriter::new(temp.create()?);
    file.write_all(&header(count))
        .map_err(|e| crate::store::disk_hint(&e))?;
    let _ai = crate::performance::acquire_ai(work.stop)?;
    let mut net = Network::new(Model::Voice, work.stop, work.step)?;
    let seek = format!("{from:.9}");
    let span = format!("{:.9}", to - from);
    let stream = format!("0:a:{track}");
    let mut args = vec!["-threads", "2"];
    if from > 0.0000000005 {
        args.extend(["-ss", &seek]);
    }
    args.extend([
        "-t", &span, "-i", &e.path, "-map", &stream, "-vn", "-sn", "-dn", "-ac", "2", "-ar",
        "44100", "-f", "f32le", "-",
    ]);
    let mut decoder = Decoder::open(&args, STEP * 8, true)?;
    let mut fft = Fourier::new();
    let mut prev = Vec::new();
    let mut chunk = vec![[0f32; 2]; CHUNK];
    let mut written = 0;
    let mut decoded = 0;
    let mut next = Vec::<u8>::new();
    let mut cursor = 0;
    let mut energy = 0.;
    let blocks = count.div_ceil(STEP);
    for block in 0..blocks {
        check(work.stop)?;
        let offset = if block == 0 { MARGIN } else { 4 * MARGIN };
        if block > 0 {
            chunk.copy_within(STEP.., 0);
        }
        for pair in &mut chunk[offset..] {
            if cursor == next.len() && decoded < count {
                next = decoder.next(work.stop)?.unwrap_or_default();
                if !next.len().is_multiple_of(8) {
                    return Err(crate::t("Ошибка чтения аудиодорожки.").into());
                }
                cursor = 0;
            }
            if cursor < next.len() && decoded < count {
                *pair = std::array::from_fn(|ch| {
                    f32::from_le_bytes(
                        next[cursor + ch * 4..cursor + ch * 4 + 4]
                            .try_into()
                            .unwrap(),
                    )
                });
                decoded += 1;
                cursor += 8;
            } else {
                *pair = [0.; 2];
            }
        }
        let input = fft.transform(&chunk);
        check(work.stop)?;
        let output = net.predict(
            &input,
            [1, 4, BINS as i64, FRAMES as i64],
            TENSOR,
            work.stop,
        )?;
        drop(input);
        check(work.stop)?;
        let mut separated = fft.reconstruct(&output);
        let middle = &mut separated[MARGIN..CHUNK - MARGIN];
        blend(middle, &prev);
        prev.clear();
        prev.extend_from_slice(&middle[STEP..STEP + OVERLAP]);
        let n = (count - written).min(STEP);
        let mut raw = Vec::with_capacity(n * 8);
        for &v in middle[..n].as_flattened() {
            if !v.is_finite() {
                return Err(crate::t("Модель вернула некорректный звук.").into());
            }
            energy += f64::from(v) * f64::from(v);
            raw.extend(v.to_le_bytes());
        }
        file.write_all(&raw)
            .map_err(|e| crate::store::disk_hint(&e))?;
        written += n;
        work.progress(
            &crate::tf!("Отделяю голос · {}", net.device()),
            block + 1,
            blocks,
        )?;
    }
    if written != count || decoded + RATE / 10 < count || decoded == 0 {
        return Err(crate::t("Аудиодорожка короче отрезка. Проверь границы и озвучку.").into());
    }
    while decoder.next(work.stop)?.is_some() {}
    if energy <= 1e-12 || !energy.is_finite() {
        return Err(crate::t("Не удалось выделить голос на этом участке.").into());
    }
    file.flush()
        .and_then(|_| file.get_ref().sync_all())
        .map_err(|e| crate::store::disk_hint(&e))?;
    drop(file);
    check(work.stop)?;
    if id(e, from, to)? != mix.key {
        return Err(crate::t("Исходник изменился во время разделения.").into());
    }
    temp.publish(&path)?;
    Ok(mix)
}

// Two parsing levels: an AVOption value inside a quoted filter argument.
// Only our cache key determines the filename; decoded text is never used.
fn escaped(path: &Path) -> String {
    let first = path
        .to_string_lossy()
        .replace('\\', "/")
        .replace(':', "\\:")
        .replace('\'', "\\'");
    first.replace('\'', "'\\''")
}
impl Mix {
    pub fn available(&self) -> bool {
        cache_path(&self.key, "wav").is_ok_and(|p| valid_file(&p, samples(self.from, self.to)))
    }
    pub fn applies(&self, e: &Edit) -> bool {
        self.enabled
            && e.has_audio
            && e.audio_track.unwrap_or(0) == self.audio_track
            && self.from < e.b
            && self.to > e.a
    }
    pub fn validate(&self, e: &Edit) -> Result<()> {
        if !self.applies(e) {
            return Ok(());
        }
        clip_bounds(e, self.from, self.to)?;
        if id(e, self.from, self.to)? != self.key {
            return Err(crate::t("Исходник звука изменился. Повтори разделение или выключи его.").into());
        }
        if !valid_file(&cache_path(&self.key, "wav")?, samples(self.from, self.to)) {
            return Err(crate::t("Дорожка голоса недоступна. Повтори разделение в разделе «Звук».").into());
        }
        Ok(())
    }
    pub fn filter(&self, from: f64, to: f64) -> Result<Option<String>> {
        if !self.enabled || from >= self.to || self.from >= to {
            return Ok(None);
        }
        let path = cache_path(&self.key, "wav")?;
        if !valid_file(&path, samples(self.from, self.to)) {
            return Err(crate::t("Кэш голоса недоступен. Повтори разделение в разделе «Звук».").into());
        }
        let voice = self.voice.clamp(0., 2.);
        let bed = self.bed.clamp(0., 2.);
        let seek = (from - self.from).max(0.);
        let delay = samples(from, self.from);
        let gate = format!(
            "clip(min(t-({:.9}),{:.9}-t)/0.012,0,1)",
            self.from - from,
            self.to - from
        );
        // Keep the original stream outside the selected interval. Independent
        // per-sample 12 ms fades also apply to the residual, not just vocals.
        // Set the clock *after* adelay. Its synthetic silent prefix has
        // missing PTS on some FFmpeg versions, making aeval(t) return NaN.
        let filter = format!(
            "aformat=sample_rates=44100:channel_layouts=stereo,asetpts=N/SR/TB,aeval=exprs='val(ch)*(1+({:.7})*{gate})':c=same[fcbed];amovie=filename='{}':sp={seek:.9},adelay={delay}S:all=1,asetpts=N/SR/TB,aeval=exprs='val(ch)*({:.7})*{gate}':c=same[fcvox];[fcbed][fcvox]amix=inputs=2:duration=first:dropout_transition=0:normalize=0",
            bed - 1.,
            escaped(&path),
            voice - bed
        );
        Ok(Some(filter))
    }
}
impl Edit {
    pub(crate) fn studio_audio(&self, graph: &mut String, amap: &mut String) -> Result<()> {
        if !self.has_audio {
            return Ok(());
        }
        let mut filters = Vec::new();
        if let Some(mix) = self.studio.mix.as_ref().filter(|m| m.applies(self))
            && let Some(filter) = mix.filter(self.a, self.b)?
        {
            filters.push(filter)
        }
        if let Some(track) = self.studio.track(Target::Sound, Param::Volume)
            && let Some(expr) = track.expression(&format!("t+{:.9}", self.a))
        {
            filters.push(format!(
                "asetpts=N/SR/TB,aeval=exprs='val(ch)*({expr})/100':c=same"
            ))
        }
        if filters.is_empty() {
            return Ok(());
        }
        let input = self
            .audio_track
            .map_or_else(|| "[0:a]".to_string(), |i| format!("[0:a:{i}]"));
        let audio = filters.join(",");
        if graph.contains(&input) {
            *graph = format!(
                "{input}{audio}[fcsource];{}",
                graph.replace(&input, "[fcsource]")
            );
        } else {
            *graph += &format!(";{input}{audio}[fcsource]");
            *amap = "[fcsource]".into();
        }
        Ok(())
    }
    pub(crate) fn preview_gain(&self, at: f64) -> f32 {
        (self
            .studio
            .value(Target::Sound, Param::Volume, at, self.volume as f64 * 100.)
            / 100.) as f32
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_size_rf64_and_complementary_overlap() {
        let h = header(4_000_000_000);
        assert_eq!(h.len() as u64, HEADER);
        assert_eq!(
            u64::from_le_bytes(h[28..36].try_into().unwrap()),
            32_000_000_000
        );
        let mut next = vec![[1., 0.]; 64];
        blend(&mut next, &[[0., 1.]; 64]);
        assert!(next.windows(2).all(|p| p[0][0] <= p[1][0]));
        assert!(next.iter().all(|p| (p[0] + p[1] - 1.).abs() < 1e-6));
    }
    #[test]
    fn mdx_stft_preserves_stereo_phase_duration_and_amplitude() {
        let mut fft = Fourier::new();
        let data: Vec<_> = (0..CHUNK)
            .map(|i| {
                [
                    (i as f32 * 0.1).sin() * 0.32,
                    (i as f32 * 0.04).cos() * 0.28,
                ]
            })
            .collect();
        let spectrum = fft.transform(&data);
        assert_eq!(spectrum.len(), TENSOR);
        let rebuilt = fft.reconstruct(&spectrum);
        let worst = rebuilt[FFT..CHUNK - FFT]
            .iter()
            .zip(&data[FFT..CHUNK - FFT])
            .flat_map(|(a, b)| [(a[0] - b[0]).abs(), (a[1] - b[1]).abs()])
            .fold(0., f32::max);
        assert!(worst < 0.003, "{worst}");
    }
}
