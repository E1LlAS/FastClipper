//! Google's YAMNet (Apache-2.0), converted to ONNX by Audio JS.
//! See https://huggingface.co/audiojs/yamnet and TensorFlow's research/audioset/yamnet.
//! Use the published input contract and verify the actual network before loading it.
use super::{Engine, Events};
use crate::{ff, store, twitch};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub(crate) const URL: &str = "https://huggingface.co/audiojs/yamnet/resolve/main/yamnet.fp16.onnx";
pub(crate) const SHA256: &str = "0a1f3b050ebfdfa651e78fb12714c3c1fe750ceebd58529818a1ddddec515688";
pub(crate) const SIZE: u64 = 7_495_175;
pub(crate) const FILE: &str = "yamnet-fp16-0a1f3b05.onnx";
pub(super) fn path() -> PathBuf {
    crate::storage::models().join(FILE)
}
pub fn installed() -> bool {
    path()
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() == SIZE)
}
fn verified(file: &Path) -> bool {
    let Ok(input) = std::fs::File::open(file) else {
        return false;
    };
    let mut sha = Sha256::new();
    matches!(std::io::copy(&mut input.take(SIZE + 1), &mut sha), Ok(SIZE))
        && format!("{:x}", sha.finalize()) == SHA256
}
pub(super) fn remove(confirmed:&Path) -> Result<(), String> {
    if path()!=confirmed {return Err(crate::t("Папка моделей изменилась. Выбери модель ещё раз.").into());}
    crate::storage::remove_verified_model(confirmed,SIZE,SHA256)
}
pub fn install(eng: &Engine) -> Result<&'static str, String> {
    store::require_neural()?;
    let file = path();
    if !verified(&file) {
        if file.exists() {
            return Err(crate::t("Файл с именем модели не прошёл проверку. Перемести его из папки моделей перед установкой.").into());
        }
        std::fs::create_dir_all(file.parent().unwrap()).map_err(|e| e.to_string())?;
        let temp = file.with_extension(format!("part-{:016x}", rand::random::<u64>()));
        let install = (|| {
            twitch::fetch_model(URL, &temp, &eng.stop, &|stage| {
                eng.progress(format!("YAMNet · {stage}"), 0.)
            })?;
            if eng.stopped() {
                return Err(crate::t("Установка остановлена.").to_owned());
            }
            if !verified(&temp) {
                return Err(crate::t("Контрольная сумма YAMNet не совпала.").to_owned());
            }
            std::fs::hard_link(&temp, &file)
                .or_else(|_| {
                    let mut output = std::fs::File::create_new(&file)?;
                    let result = std::io::copy(&mut std::fs::File::open(&temp)?, &mut output)
                        .and_then(|_| output.sync_all());
                    if result.is_err() {
                        drop(output);
                        let _ = std::fs::remove_file(&file);
                    }
                    result
                })
                .map_err(|e| e.to_string())
        })();
        let _ = std::fs::remove_file(temp);
        install?;
    }
    eng.progress(crate::t("Проверяю YAMNet на тишине…"), 0.98);
    let mut model = Model::open()?;
    model
        .backend
        .infer(&[(-6.907755_f32); 96 * 64], &eng.stop)?;
    eng.progress(crate::t("YAMNet готова"), 1.);
    Ok(model.backend.device())
}

mod backend {
    use super::{AtomicBool, Events};
    use crate::edit::studio::models::{Model, Network};
    pub(super) struct Classifier {
        network: Network,
        reported: Option<&'static str>,
    }
    impl Classifier {
        pub fn open(path: &std::path::Path) -> Self {
            Self {
                network: Network::load(Model::Yamnet, path, crate::performance::allow_gpu()),
                reported: None,
            }
        }
        pub fn device(&self) -> &'static str {
            self.network.device()
        }
        pub fn release(&mut self) {
            self.network.release();
        }
        pub fn infer(&mut self, patch: &[f32], stop: &AtomicBool) -> Result<Events, String> {
            let result = self.network.predict(patch, [1, 1, 96, 64], 521, stop)?;
            let scores: &[f32; 521] = result
                .as_slice()
                .try_into()
                .map_err(|_| crate::t("Некорректный результат YAMNet."))?;
            if self.reported != Some(self.device()) {
                crate::diagnostics::record(format_args!("YAMNet | {}", self.device()));
                self.reported = Some(self.device());
            }
            Ok(Events::from_classes(scores))
        }
    }
}

const PATCH: usize = 15600;
const HOP: usize = 7680;
struct Bank {
    window: [f32; 400],
    fft: std::sync::Arc<dyn rustfft::Fft<f32>>,
    scratch: Vec<rustfft::num_complex::Complex32>,
    bands: Vec<Vec<(usize, f32)>>,
}
impl Bank {
    fn new() -> Self {
        use std::f32::consts::TAU;
        let mel = |hz: f64| (1. + hz / 700.).ln();
        let bands = (0..257)
            .map(|k| {
                let x =
                    (mel(k as f64 * 16000. / 512.) - mel(125.)) / (mel(7500.) - mel(125.)) * 65.;
                (0..64)
                    .filter_map(|b| {
                        let weight = 1. - (x - (b + 1) as f64).abs();
                        (weight > 0.).then_some((b, weight as f32))
                    })
                    .collect()
            })
            .collect();
        let fft = rustfft::FftPlanner::<f32>::new().plan_fft_forward(512);
        let scratch = vec![Default::default(); fft.get_inplace_scratch_len()];
        Self {
            window: std::array::from_fn(|i| 0.5 - 0.5 * (TAU * i as f32 / 400.).cos()),
            fft,
            scratch,
            bands,
        }
    }
    fn frame(&mut self, samples: &[f32], bands: &mut [f32]) {
        let mut a = [rustfft::num_complex::Complex32::default(); 512];
        for i in 0..400usize {
            a[i].re = samples[i] * self.window[i];
        }
        self.fft.process_with_scratch(&mut a, &mut self.scratch);
        bands.fill(0.001);
        for (z, weights) in a.iter().zip(&self.bands) {
            let mag = z.norm();
            for &(i, w) in weights {
                bands[i] += w * mag;
            }
        }
        for v in bands {
            *v = v.ln();
        }
    }
}

pub struct Model {
    backend: backend::Classifier,
    bank: Bank,
}
impl Model {
    pub fn open() -> Result<Self, String> {
        store::require_neural()?;
        let path = path();
        if !verified(&path) {
            return Err(crate::t("Установи или проверь модель YAMNet.").into());
        }
        Ok(Self {
            backend: backend::Classifier::open(&path),
            bank: Bank::new(),
        })
    }
    pub fn device(&self) -> &'static str {
        self.backend.device()
    }
    pub fn scan(
        &mut self,
        src: &str,
        stop: &AtomicBool,
        progress: &dyn Fn(usize),
    ) -> Result<(Vec<f64>, Vec<Events>), String> {
        self.scan_on_track(src, 0, stop, progress)
    }
    pub fn scan_on_track(
        &mut self,
        src: &str,
        track: usize,
        stop: &AtomicBool,
        progress: &dyn Fn(usize),
    ) -> Result<(Vec<f64>, Vec<Events>), String> {
        self.scan_range(src, track, None, stop, progress)
    }
    pub(crate) fn scan_range(
        &mut self, src: &str, track: usize, range: Option<(usize, usize)>,
        stop: &AtomicBool, progress: &dyn Fn(usize),
    ) -> Result<(Vec<f64>, Vec<Events>), String> {
        let audio_map = format!("0:a:{track}");
        let mut args = Vec::new();
        if src.starts_with("https://") || src.starts_with("http://") {
            args.extend(["-rw_timeout", ff::RW_TIMEOUT, "-user_agent", ff::UA]);
        }
        let (start, duration);
        if let Some((from, seconds)) = range {
            start = from.to_string();
            duration = seconds.to_string();
            if from > 0 { args.extend(["-ss", start.as_str()]); }
            args.extend(["-t", duration.as_str()]);
        }
        args.extend([
            "-i", src, "-map", &audio_map, "-vn", "-ac", "1", "-ar", "16000", "-f", "s16le", "pipe:1",
        ]);
        let (mut child, report) = if src.starts_with("https://") || src.starts_with("http://") {
            ff::spawn_vod_audio(&args).map(|(child, report)| (child, Some(report)))
        } else {
            ff::spawn_analysis(&args).map(|child| (child, None))
        }.map_err(|e| e.to_string())?;
        let mut pipe = child.stdout.take().unwrap();
        let result = self.samples(&mut pipe, stop, progress);
        // A live watcher may wait indefinitely for the next HLS segment.
        // Leave neither a model process nor an admission slot idle.
        self.backend.release();
        drop(pipe);
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait().map_err(|e| e.to_string())?;
        if let Some(report) = report
            && let Some(reason) = report.join().map_err(|_| crate::t("Не удалось проверить аудиопоток."))?
        {
            return Err(reason.into());
        }
        if !status.success() && result.is_ok() {
            return Err(crate::t("FFmpeg не смог прочитать звук для YAMNet.").into());
        }
        result
    }
    fn samples(
        &mut self,
        input: &mut dyn Read,
        stop: &AtomicBool,
        progress: &dyn Fn(usize),
    ) -> Result<(Vec<f64>, Vec<Events>), String> {
        let mut pcm = vec![0f32; PATCH];
        let mut bytes = vec![0u8; PATCH * 2];
        let mut patch = vec![0f32; 96 * 64];
        let (mut second, mut square, mut count) = (0usize, 0f64, 0usize);
        let (mut levels, mut events) = (vec![], vec![]);
        let mut first = true;
        let mut start = 0usize;
        let level = |power: f64, n: usize| 10. * (power / n as f64).max(1e-9).log10();
        loop {
            if stop.load(Ordering::Acquire) || !store::neural() {
                return Err(crate::t("Анализ остановлен.").into());
            }
            let needed = if first { PATCH } else { HOP };
            let mut n = 0usize;
            while n < needed * 2 {
                let got = input
                    .read(&mut bytes[n..needed * 2])
                    .map_err(|e| e.to_string())?;
                if got == 0 {
                    break;
                }
                n += got;
            }
            if n == 0 {
                break;
            }
            if !first {
                pcm.copy_within(HOP.., 0);
                patch.copy_within(48 * 64.., 0);
            }
            let added = &mut pcm[PATCH - needed..];
            added.fill(0.);
            for (p, s) in added.iter_mut().zip(bytes[..n].chunks_exact(2)) {
                *p = i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.;
                square += (*p as f64).powi(2);
                count += 1;
                if count == 16000 {
                    levels.push(level(square, count));
                    count = 0;
                    square = 0.;
                    second += 1;
                    if second % 5 == 0 {
                        progress(second);
                    }
                }
            }
            for frame in if first { 0..96 } else { 48..96 } {
                self.bank.frame(
                    &pcm[frame * 160..],
                    &mut patch[frame * 64..(frame + 1) * 64],
                );
            }
            let at = (start + HOP) / 16000;
            events.resize(at + 1, Events::default());
            events[at].merge(self.backend.infer(&patch, stop)?);
            // Yield between groups of patches on long VODs. A new process
            // gets a fresh place in the shared queue on the next inference.
            if (start / HOP) % 32 == 31 && crate::performance::ai_contended() {
                self.backend.release();
            }
            if n < needed * 2 {
                break;
            }
            start += HOP;
            first = false;
        }
        if count > 0 {
            levels.push(level(square, count));
        }
        if levels.is_empty() {
            return Err(crate::t("Звуковая дорожка пуста.").into());
        }
        events.resize(levels.len(), Events::default());
        Ok((levels, events))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filterbank_silence_and_one_khz_peak() {
        let mut bank = Bank::new();
        let mut bands = [0.; 64];
        bank.frame(&[0.; 400], &mut bands);
        assert!(bands.iter().all(|v| (*v - 0.001_f32.ln()).abs() < 1e-5));
        let tone: [f32; 400] =
            std::array::from_fn(|i| (i as f32 * std::f32::consts::TAU / 16.).sin());
        bank.frame(&tone, &mut bands);
        let peak = (0..64)
            .max_by(|&a, &b| bands[a].total_cmp(&bands[b]))
            .unwrap();
        assert!((18..=20).contains(&peak), "peak {peak}");
    }
    #[test]
    #[ignore = "requires local YAMNet weights and Windows ML"]
    fn real_network_silence_and_pcm_boundaries() {
        let mut model = Model::open().unwrap();
        let (levels, events) = model
            .samples(
                &mut &vec![0u8; 2 * 16007][..],
                &AtomicBool::new(false),
                &|_| {},
            )
            .unwrap();
        assert_eq!(levels.len(), 2);
        assert_eq!(events.len(), 2);
        assert!(levels.iter().all(|&x| x <= -89.));
        assert!(events.iter().all(|e| e.vocal() < 10));
        eprintln!("YAMNet {} · {:?}", model.device(), events);
    }
}
