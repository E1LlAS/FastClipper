//! Recoverable video-only, independently decodable H.264 fragments.
//! No audio is encoded at a seam. The chosen track is read from the original
//! once at assembly, so AAC priming can never accumulate between fragments.
use super::*;
use crate::{export_progress::Fragment, ff};
use sha2::{Digest,Sha256};
use std::io::{Read,Write};

pub(super) fn eligible(e:&Edit) -> bool {
    e.out_dur() >= 20. && e.out_dur().is_finite() && e.speed==1. &&
        e.ranges.is_empty() && e.music.is_none() && !e.improve_audio &&
        e.banners.is_empty() && e.texts.is_empty() && e.blurs.is_empty() &&
        e.subs.is_empty() && e.scenes.is_empty() && !e.has_sdvg() &&
        !e.look.sharp && e.reel.is_none() && e.studio_can_split()
}

fn plan(seconds:f64) -> Vec<Fragment> {
    let total=(seconds*30.).round() as u64;
    let stride=if total>30*300 {900} else {300};
    let count=(total/stride).max(1) as usize;
    (0..count).map(|index|{
        let first=index as u64*stride;
        let frames=if index+1==count {total-first} else {stride};
        Fragment {index,count,first_frame:first,frames,total_frames:total,preroll:first.min(30)}
    }).collect()
}

#[derive(Clone,Copy,Debug,Serialize,Deserialize,PartialEq,Eq)]
struct Binding {
    job:u64,
    project:[u8;32],
    version:u32,
}

#[derive(Serialize,Deserialize)]
struct Receipt {
    binding:Binding,
    digest:[u8;32],
    bytes:u64,
    first_frame:u64,
    frames:u64,
    encoder:String,
}

pub(super) fn read_locked(path:&Path)->std::io::Result<std::fs::File> {
    let mut options=std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)] {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1);
    }
    options.open(path)
}

pub(super) fn signature(mut file:&std::fs::File,progress:&Progress)->Result<([u8;32],u64),String> {
    let mut hash=Sha256::new();
    let mut buf=vec![0;1024*1024];
    let mut size=0;
    loop {
        progress.check()?;
        let n=file.read(&mut buf).map_err(|e|store::disk_hint(&e))?;
        if n==0 {break;}
        size+=n as u64;
        hash.update(&buf[..n]);
    }
    Ok((hash.finalize().into(),size))
}

fn name(i:usize)->String { format!("part-{i:08}.mp4") }

struct Verified {
    mark:Receipt,
    // On Windows retain a read-only share until the assembly is finished.
    _guard:std::fs::File,
}

fn regular_size(file:&Path)->Result<Option<u64>,String> {
    match file.symlink_metadata() {
        Ok(meta) if meta.file_type().is_file()=>Ok(Some(meta.len())),
        Ok(_)=>Err("Вместо фрагмента обнаружен посторонний объект. Проверь папку очереди.".into()),
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(None),
        Err(e)=>Err(store::disk_hint(&e)),
    }
}

fn receipt(file:&Path, part:Fragment, binding:Binding, progress:&Progress)->Result<Option<Verified>,String>{
    // Missing or damaged parts can be rebuilt. A sharing violation, a read
    // failure or an offline volume must never cause deletion of a good part.
    let path=file.with_extension("ok");
    let (Some(bytes),Some(_))=(regular_size(file)?,regular_size(&path)?) else {return Ok(None);};
    let metadata=std::fs::read(path).map_err(|e|store::disk_hint(&e))?;
    let Ok(mark)=serde_json::from_slice::<Receipt>(&metadata) else {return Ok(None);};
    if mark.binding!=binding || mark.frames!=part.frames || mark.first_frame!=part.first_frame ||
        mark.bytes==0 || bytes!=mark.bytes {return Ok(None);}
    // A receipt is committed only after complete decoding and frame count
    // verification. Identical bytes are safe to reuse without a second encode.
    let guard=read_locked(file).map_err(|e|store::disk_hint(&e))?;
    if signature(&guard,progress)? != (mark.digest,mark.bytes) {return Ok(None);}
    Ok(Some(Verified{mark,_guard:guard}))
}

pub(crate) struct Workspace {
    pub(super) folder:PathBuf,
    binding:Binding,
    parts:Vec<(Fragment,Option<Verified>)>,
    pub(super) recovered:u64,
}

impl Workspace {
    pub(super) fn new(folder:PathBuf,job:u64,project:[u8;32])->Self {
        Self {folder,binding:Binding{job,project,version:1},parts:Vec::new(),recovered:0}
    }

    /// Validate *all* ranges before reserving space. A crash can leave the
    /// index many pieces behind, or a corrupt piece between two good ones.
    pub(super) fn scan(&mut self,seconds:f64,progress:&Progress,estimate:&mut forecast::Estimate)->Result<(),String> {
        self.parts.clear();
        self.recovered=0;
        for part in plan(seconds) {
            progress.check()?;
            let verified=receipt(&self.folder.join(name(part.index)),part,self.binding,progress)?;
            progress.check()?;
            if verified.is_some() {self.recovered+=part.frames;}
            self.parts.push((part,verified));
            progress.fraction((part.index+1) as f64/part.count as f64);
        }
        let total=self.parts[0].0.total_frames.max(1);
        estimate.fragments=((estimate.fragments as u128 * (total-self.recovered) as u128)
            .div_ceil(total as u128)) as u64;
        Ok(())
    }
}

// Container timestamps may include AAC priming and the final rounded video
// frame. Neither grows with the length of the project.
const TIMESTAMP_TOLERANCE:f64=0.1;

pub(crate) fn duration_matches(planned:f64,actual:f64)->bool {
    planned.is_finite() && planned>0. && actual.is_finite() && actual>0. &&
        (planned-actual).abs()<=TIMESTAMP_TOLERANCE
}

fn frames_match(planned:u64,decoded:u64,exact:bool)->bool {
    // The single-pass clock can round the input and output frame boundaries
    // independently. Reassembled slices always have an exact frame plan.
    planned>0 && decoded>0 && decoded.abs_diff(planned)<=if exact {0} else {2}
}

pub(crate) fn verify(path:&Path,seconds:f64,exact:bool,audio_end:Option<f64>,progress:&Progress) -> Result<(),String>{
    progress.check()?;
    let target=(seconds*30.).round() as u64;
    if !seconds.is_finite() || target==0 || audio_end.is_some_and(|t|!t.is_finite() || t<=0. || t>seconds) {
        return Err("Не удалось определить длительность дорожек. Проверь монтаж.".into());
    }
    let path=path.to_string_lossy();
    let audio_map=if audio_end.is_some() {"0:a"} else {"0:a?"};
    let result=progress.ffmpeg(Stage::Verify,seconds,&[
        "-xerror","-abort_on","empty_output_stream","-err_detect","explode","-i",&path,
        "-map","0:v:0","-map",audio_map,"-fps_mode","passthrough","-f","null","-"
    ]);
    progress.check()?;
    let frames=progress.snapshot().frame_count;
    if !ff::ok(&result) || frames==0 {
        return Err("Полная проверка декодирования не пройдена. Неполное видео не опубликовано.".into());
    }
    if !frames_match(target,frames,exact) {
        let next=if exact {"Выбери «С начала», чтобы собрать клип за один проход."} else {"Проверь исходник и границы монтажа."};
        return Err(format!("Число кадров не совпало с планом ({frames} вместо {target}). {next}"));
    }
    if let Some(end)=audio_end {
        // A valid video stream can mask an absent or truncated audio tail.
        // Require an actual decoded audio frame near its own planned end,
        // which may be earlier than the picture for a banner-only mix.
        let tail=format!("{:.6}",(end-TIMESTAMP_TOLERANCE).max(0.));
        let audio=ff::run_stoppable(&[
            "-xerror","-abort_on","empty_output","-ss",&tail,"-i",&path,
            "-map","0:a:0","-frames:a","1","-f","null","-",
        ],&progress.stop,std::time::Duration::from_secs(12));
        progress.check()?;
        if !ff::ok(&audio) {
            return Err("Звуковая дорожка закончилась раньше времени. Проверь источник звука и монтаж.".into());
        }
    }
    Ok(())
}

pub(crate) fn render(e:&Edit,out:&Path,work:&Workspace,progress:&Progress) -> Result<f64,String> {
    if !eligible(e) {return Err("С этим монтажом безопасно работать только за один проход. Выбери «С начала».".into());}
    let folder=&work.folder;
    let mut manifest=String::from("ffconcat version 1.0\n");
    let mut encoder=None;
    let mut guards=Vec::new();
    for (part,verified) in &work.parts {
        progress.check()?;
        progress.set_fragment(Some(*part));
        progress.begin(Stage::Analyze);
        let file=folder.join(name(part.index));
        let codec=if let Some(verified)=verified {
            verified.mark.encoder.clone()
        } else {
            progress.check()?;
            // Only private files with deterministic names in this job's own
            // directory may be replaced. The source and result are elsewhere.
            for path in [file.with_extension("ok"),file.clone()] {
                if let Err(err)=std::fs::remove_file(path) && err.kind()!=std::io::ErrorKind::NotFound {
                    return Err(store::disk_hint(&err));
                }
            }
            let mut section=e.clone();
            let from=(part.first_frame-part.preroll) as f64/30.;
            let duration=part.frames as f64 / 30.;
            section.src_ss=Some(e.src_ss.unwrap_or(e.a)+from);
            section.a=0.;
            section.b=(e.span()-from).min(duration+part.preroll as f64/30.+1.);
            section.has_audio=false;
            section.audio_track=None;
            section.volume=1.;
            let (pending,handle)=store::PendingFile::create(&file,"mp4").map_err(|err|store::disk_hint(&err))?;
            drop(handle);
            section.render_to(pending.path(),&|_|{},progress)?;
            verify(pending.path(),duration,true,None,progress)?;
            let (digest,bytes)=signature(&read_locked(pending.path()).map_err(|e|store::disk_hint(&e))?,progress)?;
            let receipt=Receipt {
                binding:work.binding,
                digest,bytes,first_frame:part.first_frame,frames:part.frames,
                encoder:progress.snapshot().encoder.unwrap_or("Авто").to_owned(),
            };
            pending.publish_new(&file).map_err(|err|store::disk_hint(&err))?;
            guards.push(read_locked(&file).map_err(|err|store::disk_hint(&err))?);
            store::write_json(&file.with_extension("ok"),&receipt).map_err(|err|store::disk_hint(&err))?;
            receipt.encoder
        };
        if let Some(first)=encoder.as_ref() && first!=&codec {
            return Err("Между фрагментами сменился кодировщик. Выбери «С начала», чтобы собрать видео за один проход.".into());
        }
        if codec=="CPU" {progress.allow_gpu(false);}
        encoder=Some(codec);
        progress.saved_through(part.first_frame + part.frames);
        manifest.push_str(&format!("file {}\nduration {:.9}\n",name(part.index),part.frames as f64/30.));
    }
    progress.check()?;
    progress.set_fragment(None);
    let list=folder.join("parts.txt");
    let (pending,mut handle)=store::PendingFile::create(&list,"txt").map_err(|err|store::disk_hint(&err))?;
    handle.write_all(manifest.as_bytes()).map_err(|err|store::disk_hint(&err))?;
    drop(handle);
    let seconds=work.parts[0].0.total_frames as f64/30.;
    let mut args=["-f","concat","-safe","1","-i",&pending.path().to_string_lossy()].map(String::from).to_vec();
    if e.has_audio {
        let seek=e.src_ss.unwrap_or(e.a);
        if seek>0.0000000005 {args.extend(["-ss".to_owned(),format!("{seek:.9}")]);}
        args.extend(["-t".into(),format!("{seconds:.9}"),"-i".into(),e.path.clone()]);
    }
    args.extend(["-map","0:v:0","-c:v","copy"].map(String::from));
    if e.has_audio {
        args.extend(["-map".into(),format!("1:a:{}",e.audio_track.unwrap_or(0)),
            "-c:a".into(),"aac".into(),"-b:a".into(),"192k".into()]);
        if (e.volume-1.).abs()>0.01 {
            args.extend(["-af".into(),format!("volume={:.2}",e.volume.clamp(0.,3.))]);
        }
    }
    args.extend(["-t".into(),format!("{seconds:.9}")]);
    if !out.extension().is_some_and(|v|v=="mkv") {
        args.extend(["-movflags","+faststart"].map(String::from));
    }
    args.push(out.to_string_lossy().into_owned());
    let result=progress.ffmpeg(Stage::Assemble,seconds,&args);
    progress.check()?;
    if !ff::ok(&result) {return Err("Не удалось собрать видео. Проверенные фрагменты сохранены. Проверь место на диске и выбранную дорожку.".into());}
    Ok(seconds)
}

/// Job folder cleanup intentionally never follows links or removes arbitrary
/// files. A stray file keeps the folder alive rather than being destroyed.
pub(super) fn clean(dir:&Path) {
    if !dir.symlink_metadata().is_ok_and(|m|m.file_type().is_dir()) {return;}
    let Ok(items)=std::fs::read_dir(dir) else {return;};
    for item in items.flatten() {
        if !item.file_type().is_ok_and(|t|t.is_file()) {continue;}
        let path=item.path();
        let stem=path.file_stem().and_then(|v|v.to_str()).unwrap_or_default();
        let ext=path.extension().and_then(|v|v.to_str()).unwrap_or_default();
        let part=stem.strip_prefix("part-").is_some_and(|n|n.len()==8 && n.bytes().all(|c|c.is_ascii_digit()));
        let tmp=stem.strip_prefix(".fc-").is_some_and(|n|n.len()==16 && n.bytes().all(|c|c.is_ascii_hexdigit()));
        if (part && matches!(ext,"ok"|"mp4")) || (tmp && matches!(ext,"mp4"|"tmp"|"txt")) ||
            (stem=="request" && ext=="json") {
            let _=std::fs::remove_file(path);
        }
    }
    let _=std::fs::remove_dir(dir);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn verification_tolerance_does_not_scale_with_duration() {
        assert!(duration_matches(120.,120.023));
        assert!(duration_matches(14_400.,14_399.967));
        for (planned,actual) in [(120.,119.6),(14_400.,14_340.),(60.,60.4),(1.,0.),(1.,f64::NAN)] {
            assert!(!duration_matches(planned,actual));
        }
        assert!(frames_match(3600,3599,false));
        assert!(!frames_match(3600,3599,true));
        assert!(!frames_match(3600,3588,false));
        assert!(!frames_match(432_000,430_200,false));
        assert!(!frames_match(2,0,false));
    }

    #[test]
    fn audio_expectations_follow_music_banner_speed_and_cuts() {
        let mut edit=Edit{has_audio:false,a:0.,b:20.,dur:20.,speed:2.,..Default::default()};
        assert_eq!(edit.export_audio_end(10.),None);
        edit.banners.push(crate::edit::Banner{
            x:0.,y:0.,w:0.5,t:4.,d:2.,max:2.,video:true,pause:false,aspect:1.,path:"qa.mp4".into(),
            anim:String::new(),out:String::new(),vol:1.,sound:true,blur:false,chroma:None,
        });
        assert_eq!(edit.export_audio_end(10.),Some(3.));
        edit.ranges.push(crate::edit::Range{t0:3.,t1:5.,cut:true,beep:0.,sound:Default::default()});
        assert_eq!(edit.export_audio_end(9.),None);
        edit.music=Some(crate::edit::Music{path:"qa.wav".into(),vol:1.,at:0.,from:0.,dur:2.,repeat:false,length:Some(2.)});
        assert_eq!(edit.export_audio_end(9.),Some(9.));
        edit.music.as_mut().unwrap().vol=0.;
        assert_eq!(edit.export_audio_end(9.),None);
        edit.has_audio=true;
        edit.volume=0.;
        assert_eq!(edit.export_audio_end(9.),Some(9.));
    }

    #[test]
    fn frame_ranges_are_contiguous_and_match_total() {
        for length in [20.,20.01,29.987,115.377,600.,3661.5,12452.] {
            let plan=plan(length);
            let frames=(length*30.).round() as u64;
            assert_eq!(plan.iter().map(|p|p.frames).sum::<u64>(),frames);
            assert!(plan.windows(2).all(|p|p[0].first_frame+p[0].frames==p[1].first_frame));
            assert_eq!(plan[0].first_frame,0);
            assert_eq!(plan.last().unwrap().total_frames,frames);
        }
    }
    #[test]
    fn interrupted_or_modified_piece_is_not_reused() {
        let dir=std::env::temp_dir().join(format!("fc-piece-{:016x}",rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let p=Progress::default();
        let part=plan(30.)[0];
        let file=dir.join(name(0));
        std::fs::write(&file,b"valid").unwrap();
        let binding=Binding{job:1,project:[3;32],version:1};
        assert!(receipt(&file,part,binding,&p).unwrap().is_none());
        let (digest,bytes)=signature(&read_locked(&file).unwrap(),&p).unwrap();
        let mark=Receipt{binding,digest,bytes,first_frame:0,frames:part.frames,encoder:"CPU".into()};
        store::write_json(&file.with_extension("ok"),&mark).unwrap();
        assert!(receipt(&file,part,binding,&p).unwrap().is_some());
        assert!(receipt(&file,part,Binding{job:2,..binding},&p).unwrap().is_none());
        assert!(receipt(&file,part,Binding{project:[4;32],..binding},&p).unwrap().is_none());
        assert!(receipt(&file,part,Binding{version:2,..binding},&p).unwrap().is_none());
        #[cfg(windows)] {
            use std::os::windows::fs::OpenOptionsExt;
            let lock=std::fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
            assert!(receipt(&file,part,binding,&p).is_err());
            drop(lock);
            assert!(receipt(&file,part,binding,&p).unwrap().is_some());
        }
        std::fs::write(&file,b"other").unwrap();
        assert!(receipt(&file,part,binding,&p).unwrap().is_none());
        std::fs::write(dir.join("personal.txt"),b"user").unwrap();
        clean(&dir);
        assert!(dir.join("personal.txt").is_file());
        std::fs::remove_file(dir.join("personal.txt")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn crash_at_eighty_percent_charges_only_missing_ranges_plus_output() {
        let dir=testkit::temporary();
        let p=Progress::default();
        let mut workspace=Workspace::new(dir.0.clone(),12,[7;32]);
        let parts=plan(50.);
        assert_eq!(parts.len(),5);
        for part in &parts {
            let file=dir.0.join(name(part.index));
            std::fs::write(&file,b"checked bytes").unwrap();
            let (digest,bytes)=signature(&read_locked(&file).unwrap(),&p).unwrap();
            let mark=Receipt{binding:workspace.binding,digest,bytes,first_frame:part.first_frame,
                frames:part.frames,encoder:"CPU".into()};
            store::write_json(&file.with_extension("ok"),&mark).unwrap();
        }
        std::fs::write(dir.0.join(name(1)),b"damaged bytes").unwrap();
        let mib=1u64<<20;
        let mut estimate=forecast::Estimate{bytes:100*mib,output_budget:100*mib,fragments:100*mib,temporary:0,seconds:50.,samples:0};
        let free=Some(136*mib); // Includes the mandatory 16 MiB reserve.
        assert!(forecast::capacity_error(estimate.output_budget+estimate.fragments,free,"test").is_some());
        workspace.scan(50.,&p,&mut estimate).unwrap();
        assert_eq!(workspace.recovered,1200);
        assert_eq!(estimate.fragments,20*mib);
        assert!(forecast::capacity_error(estimate.output_budget+estimate.fragments,free,"test").is_none());
        assert!(workspace.parts[1].1.is_none());
        assert!(workspace.parts[4].1.is_some());
        p.cancel();
        assert!(workspace.scan(50.,&p,&mut estimate).is_err());
    }
}
