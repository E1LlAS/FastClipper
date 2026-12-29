use super::*;
use crate::{ff, twitch::download_space};

const MIB:u64 = 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Spec {
    pub duration:f64,
    pub size:(u32,u32),
    pub source_size:(u32,u32),
    pub quality:Quality,
    pub format: ExportFormat,
    pub encoder:String,
    pub hardware:String,
    pub sharp:bool,
    pub audio:bool,
    pub complex:bool,
    pub segmented:bool,
    #[serde(default)]
    pub intermediate:u64,
}

impl Spec {
    pub fn from(req:&Request) -> Self {
        let e=&req.edit;
        let encoder = if req.gpu && ff::GPU_ON.load(Ordering::Relaxed) {
            match ff::gpu_known() {Some(Some(enc))=>encoder_name(enc), Some(None)=>"CPU", None=>"Авто"}
        } else { "CPU" };
        let hardware = crate::performance::export_hardware_key();
        // Animated video frames and privacy masks are rendered to separate
        // FFV1 files at project size before the final scale/encode pass.
        let (w,h)=e.out_size();
        let layers=if e.studio.needs_frames(){1.1}else{0.}
            + if !e.studio.privacy.areas.is_empty(){0.02}else{0.};
        let intermediate=(w as f64*h as f64*layers*30.*e.span()).ceil() as u64;
        Self {
            duration:e.out_dur(),size:e.output.size(e.out_size()),source_size:e.size,
            format:e.output.format, quality:e.output.quality,
            encoder:encoder.into(),hardware,
            sharp:e.look.sharp, audio:e.has_audio || e.music.is_some() || e.banners.iter().any(|b|b.sound),
            intermediate,
            complex:!e.studio.empty() || e.has_sdvg() || e.mode=="split" || (e.portrait_canvas() && !e.scenes.is_empty()) || !e.blurs.is_empty() || !e.banners.is_empty() || !e.subs.is_empty() || !e.texts.is_empty(),
            segmented:fragments::eligible(e),
        }
    }

    pub fn valid(&self)->bool {
        self.duration.is_finite() && self.duration > 0. && self.duration < u64::MAX as f64 / 60.
            && self.size.0>=2 && self.size.1>=2
    }
}

pub(super) fn encoder_name(codec:&str) -> &'static str {
    match codec {
        "h264_nvenc" => "NVIDIA NVENC", "h264_qsv" => "Intel QSV",
        "h264_amf" => "AMD AMF","h264_mf" => "Media Foundation", _ => "CPU",
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Sample { spec:Spec, elapsed:f64, bytes:u64 }

#[derive(Clone, Default, Serialize, Deserialize)]
pub(super) struct History { samples: Vec<Sample> }

#[derive(Clone, Copy, Debug)]
pub(super) struct Estimate {
    pub bytes:u64,
    pub output_budget:u64,
    pub seconds:f64,
    pub temporary:u64,
    pub fragments:u64,
    pub samples:usize,
}

impl History {
    pub fn remember(&mut self, spec:&Spec, encoder:Option<&str>, elapsed:f64, bytes:u64) {
        if elapsed<=0. || !elapsed.is_finite() || bytes==0 || !spec.valid(){return;}
        let mut spec=spec.clone();
        if let Some(actual)=encoder { spec.encoder=actual.into(); }
        self.samples.push(Sample{spec,elapsed,bytes});
        if self.samples.len()>96 { self.samples.remove(0); }
    }

    pub fn estimate(&self, spec:&Spec) -> Estimate {
        let pixels=spec.size.0 as f64 * spec.size.1 as f64;
        let ratio=(pixels / (1920.*1080.)).max(0.02);
        let density=match spec.quality {Quality::Small=>0.065,Quality::Standard=>0.14,Quality::High=>0.205};
        let bitrate=pixels*30.*density + if spec.audio {192000.} else {0.};
        let total=(bitrate*spec.duration/8.)*1.03;
        let fps=if spec.sharp {2.} else if matches!(spec.encoder.as_str(),"CPU"|"Авто") {28.} else {88.};
        let factor=if spec.complex {1.65} else {1.};
        let seconds=1.2+30.*spec.duration*ratio.powf(0.72)*factor/fps;
        let mut measurements=self.samples.iter().rev().filter(|s| {
            let prev=&s.spec;
            prev.hardware==spec.hardware && prev.encoder==spec.encoder && prev.quality==spec.quality &&
                prev.size==spec.size && prev.complex==spec.complex && prev.sharp==spec.sharp &&
                prev.segmented==spec.segmented && prev.valid() && prev.audio==spec.audio &&
                (prev.intermediate>0)==(spec.intermediate>0) && s.elapsed.is_finite() && s.elapsed>0. && s.bytes>0
        }).take(12).map(|s|{
            let scale=spec.duration/s.spec.duration;
            (s.bytes as f64*scale,(s.elapsed-0.8).max(s.elapsed*0.25)*scale+0.8)
        }).collect::<Vec<_>>();
        let count=measurements.len();
        let (bytes,time)=if count==0 {(total,seconds)} else {
            measurements.sort_by(|a,b|a.0.total_cmp(&b.0));
            // A short, almost static clip may compress an order of magnitude
            // better than the next one. Give the pixel estimate three samples
            // of prior weight; retain timing from the actual local encoder.
            let lo=measurements[(count-1)/2].0;
            let hi=measurements[count/2].0;
            let median=lo*0.5+hi*0.5;
            let size=(3.*total+median*count as f64)/(3.+count as f64);
            measurements.sort_by(|a,b|a.1.total_cmp(&b.1));
            (size,measurements[count/2].1)
        };
        let tmp=if spec.sharp {
            // The upscaler keeps both original and 2x PNG frames on disk.
            spec.source_size.0 as f64*spec.source_size.1 as f64*5.*1.8*30.*spec.duration
        } else if spec.complex { (pixels*20.).max(8.*MIB as f64) } else { 2.*MIB as f64 };
        // A run of static clips must never shrink the preflight disk budget,
        // including the extra copy of resumable parts on a shared drive.
        let output_budget=total.max(bytes).ceil() as u64;
        Estimate { bytes:bytes.ceil() as u64, output_budget, seconds:time.max(1.),temporary:(tmp.ceil() as u64).saturating_add(spec.intermediate),
            fragments:if spec.segmented {output_budget} else {0}, samples:count }
    }
}

#[derive(Clone)]
pub(super) struct Space {
    pub output:Option<u64>, pub temp:Option<u64>, pub fragments:Option<u64>,
    pub issue:Option<String>,
}

fn available(path:&Path)->Result<Option<u64>,String> {
    let dir=path.ancestors().find(|p|p.is_dir()).ok_or(crate::t("Недоступен диск. Проверь папку экспорта."))?;
    download_space::available_on(dir).map_err(|e|crate::tf!("Не удалось узнать свободное место. {}",store::disk_hint(&e)))
}

pub(super) fn capacity_error(required:u64, free:Option<u64>, label:&str) -> Option<String> {
    let need=required.saturating_add(16*MIB);
    free.filter(|n|*n<need).map(|free|crate::tf!("Недостаточно места {label}. Для запуска нужно примерно {}, свободно {}.",size(need),size(free)))
}

impl Space {
    pub fn check(out:&Path,profile:&Path,estimate:Estimate) -> Result<Self,String> {
        let temp=std::env::temp_dir();
        let (output,tmp,fragments)=(available(out)?,available(&temp)?,available(profile)?);
        // Accumulate estimates on shared drive letters. Re-check just before
        // launching and let the normal no-space path handle later contention.
        let mut volumes = std::collections::BTreeMap::<String,(u64,Option<u64>,&str)>::new();
        for (dir,bytes,free,label) in [
            (out,estimate.output_budget,output,"на диске экспорта"),
            (temp.as_path(),estimate.temporary,tmp,"для временных файлов"),
            (profile,estimate.fragments,fragments,"для фрагментов"),
        ] {
            if bytes==0 {continue;}
            let key=dir.components().next().map(|c|c.as_os_str().to_string_lossy().to_lowercase()).unwrap_or_default();
            let entry=volumes.entry(key).or_insert((0,free,label));
            entry.0=entry.0.saturating_add(bytes);
        }
        let issue=volumes.values().find_map(|&(bytes,free,label)|capacity_error(bytes,free,label));
        Ok(Self{output,temp:tmp,fragments,issue})
    }
}

pub(super) fn clock(seconds:f64) -> String {
    let s=seconds.ceil().max(0.) as u64;
    if s>=3600 { format!("{}:{:02}:{:02}",s/3600,(s/60)%60,s%60) }
    else {format!("{}:{:02}",s/60,s%60)}
}
pub(super) fn size(bytes:u64) -> String {
    let mb=bytes as f64 / MIB as f64;
    if mb>=1024. {crate::tf!("{:.2} ГБ",mb/1024.)}
    else if mb>=1. {crate::tf!("{mb:.1} МБ")}
    else {crate::tf!("{} КБ",bytes.div_ceil(1024))}
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Spec {
        Spec {
            duration:24., size:(1920,1080), source_size:(1280,720), quality:Quality::Standard,
            format:ExportFormat::Mp4, encoder:"Media Foundation".into(), hardware:"local".into(),
            sharp:false, audio:true, complex:true, segmented:true, intermediate:0,
        }
    }

    #[test]
    fn short_flat_clip_does_not_replace_the_size_or_disk_budget() {
        let target=sample();
        let mut history=History::default();
        let cold=history.estimate(&target);
        assert_eq!(cold.samples,0);
        assert_eq!(cold.bytes,cold.output_budget);
        assert_eq!(cold.fragments,cold.output_budget);
        let short=Spec{duration:5.01098653,source_size:(960,540),..target.clone()};
        history.remember(&short,None,7.545932,296376);
        let warm=history.estimate(&target);
        assert_eq!(warm.samples,1);
        assert!((32.0..34.0).contains(&warm.seconds));
        assert!(warm.bytes<cold.bytes && warm.bytes>cold.bytes*3/4);
        assert_eq!(warm.output_budget,cold.output_budget);
        assert_eq!(warm.fragments,cold.fragments);
        for _ in 0..15 {history.remember(&short,None,7.545932,296376);}
        let many=history.estimate(&target);
        assert_eq!(many.samples,12);
        assert!(many.bytes<warm.bytes);
        assert_eq!(many.output_budget,cold.output_budget);
        assert_eq!(many.fragments,cold.fragments);
    }

    #[test]
    fn large_outputs_can_raise_budget_without_reserving_nonexistent_fragments() {
        let target=Spec{segmented:false,..sample()};
        let mut history=History::default();
        let cold=history.estimate(&target);
        history.remember(&target,None,15.,cold.bytes*2);
        let warm=history.estimate(&target);
        assert!(warm.bytes>cold.bytes);
        assert_eq!(warm.output_budget,warm.bytes);
        assert_eq!(warm.fragments,0);
        let other=Spec{hardware:"different".into(),..target};
        assert_eq!(history.estimate(&other).bytes,cold.bytes);
    }
}
