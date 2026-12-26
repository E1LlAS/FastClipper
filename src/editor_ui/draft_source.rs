//! Draft identity is the source file's complete content, independent of the
//! profile, filename, modification time and machine on which it was copied.
use crate::{cinema::Voice, edit::Edit};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::File, io::{self, Read}, path::Path,
    sync::atomic::{AtomicBool, Ordering}, time::SystemTime,
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SourceId {
    sha256: [u8;32],
    bytes: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct FileState {
    bytes:u64,
    modified:SystemTime,
    created:Option<SystemTime>,
    identity:(u64,u64),
    #[cfg(unix)]
    change:(i64,i64),
}
impl FileState {
    pub(super) fn of(file:&File)->io::Result<Self> {
        let m=file.metadata()?;
        if !m.is_file() || m.len()==0 {
            return Err(io::Error::new(io::ErrorKind::InvalidData,"непустой видеофайл не найден"));
        }
        #[cfg(unix)] use std::os::unix::fs::MetadataExt;
        #[cfg(unix)] let identity=(m.dev(),m.ino());
        #[cfg(windows)] let identity=windows_id(file)?;
        #[cfg(not(any(unix,windows)))] let identity=(0,0);
        Ok(Self {bytes:m.len(),modified:m.modified()?,created:m.created().ok(),identity,
            #[cfg(unix)] change:(m.ctime(),m.ctime_nsec())})
    }
}

#[cfg(windows)]
fn windows_id(file:&File)->io::Result<(u64,u64)> {
    use std::{mem::MaybeUninit,os::windows::io::AsRawHandle};
    #[repr(C)]
    struct Info {
        attributes:u32, creation:[u32;2], access:[u32;2], write:[u32;2],
        volume:u32, size_high:u32, size_low:u32, nlinks:u32, index_high:u32, index_low:u32,
    }
    #[link(name="kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(handle:*mut std::ffi::c_void, info:*mut Info)->i32;
    }
    let mut info=MaybeUninit::<Info>::uninit();
    // SAFETY: File retains the handle; the repr(C) record matches the Win32
    // layout; only read it after the OS reports a successful write.
    unsafe {
        if GetFileInformationByHandle(file.as_raw_handle(),info.as_mut_ptr())==0 {
            return Err(io::Error::last_os_error());
        }
        let info=info.assume_init();
        Ok((u64::from(info.volume),(u64::from(info.index_high)<<32)|u64::from(info.index_low)))
    }
}

struct Proof {
    id:SourceId,
    state:FileState,
}
pub(crate) fn lock_source(path:&Path,expected:Option<&SourceId>,stop:&AtomicBool)->Result<File,String>{
    lock_source_tracked(path,expected,stop,&|_|{})
}
pub(crate) fn lock_source_tracked(path:&Path,expected:Option<&SourceId>,stop:&AtomicBool,advance:&dyn Fn(f64))->Result<File,String>{
    let message="Исходник изменился или недоступен. Черновик сохранён. Открой проект заново.".to_owned();
    let mut options=std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)] {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1);
    }
    let file=options.open(path).map_err(|_|message.clone())?;
    let proof=Proof::read_with(path,stop,advance).map_err(|_|message.clone())?;
    if Some(&proof.id)!=expected || FileState::of(&file).ok()!=Some(proof.state) {return Err(message);}
    Ok(file)
}
impl Proof {
    fn read(path:&Path,stop:&AtomicBool)->io::Result<Self> {
        Self::read_with(path,stop,&|_|{})
    }
    fn read_with(path:&Path,stop:&AtomicBool,advance:&dyn Fn(f64))->io::Result<Self> {
        let cancelled=||io::Error::new(io::ErrorKind::Interrupted,"проверка отменена");
        if stop.load(Ordering::Acquire) { return Err(cancelled()); }
        #[cfg(windows)]
        let mut file={
            use std::os::windows::fs::OpenOptionsExt;
            // Hold a read lock against concurrent replacement/write on NTFS
            // for the digest; other readers (including a player) still work.
            std::fs::OpenOptions::new().read(true).share_mode(0x1).open(path)?
        };
        #[cfg(not(windows))]
        let mut file=File::open(path)?;
        let before=FileState::of(&file)?;
        let mut hasher=Sha256::new();
        let mut buffer=vec![0;1024*1024];
        let mut seen=0u64;
        loop {
            if stop.load(Ordering::Acquire) {return Err(cancelled());}
            let n=file.read(&mut buffer)?;
            if n==0 {break;}
            seen=seen.checked_add(n as u64).ok_or_else(||io::Error::other("слишком большой исходник"))?;
            if seen>before.bytes {return Err(io::Error::other("исходник изменился во время проверки"));}
            hasher.update(&buffer[..n]);
            advance(seen as f64 / before.bytes.max(1) as f64);
        }
        if stop.load(Ordering::Acquire) {return Err(cancelled());}
        let proof=Self{id:SourceId{sha256:hasher.finalize().into(),bytes:seen},state:before};
        if seen!=proof.state.bytes || FileState::of(&file)?!=proof.state || !proof.is_current(path) {
            return Err(io::Error::other("исходник изменился во время проверки"));
        }
        Ok(proof)
    }

    fn is_current(&self,path:&Path)->bool {
        File::open(path).and_then(|f|FileState::of(&f)).is_ok_and(|now|now==self.state)
    }
}

pub(crate) struct PreparedMedia {
    pub(super) opened:Edit,
    pub(super) voices:Vec<Voice>,
    proof:Proof,
    pub(super) chosen:bool,
    pub(super) clean:bool,
}
impl PreparedMedia {
    pub(crate) fn read(path:&str,chosen:bool,stop:&AtomicBool)->Result<Self,String> {
        let proof=Proof::read(Path::new(path),stop)
            .map_err(|error|format!("Не удалось проверить исходник. Черновик не изменён: {error}."))?;
        let (opened,voices)=Edit::from_probe(path,crate::ff::editor_info_tracked(path,stop));
        if stop.load(Ordering::Acquire) || !proof.is_current(Path::new(path)) {
            return Err("Проверка исходника отменена или файл изменился. Черновик сохранён.".into());
        }
        if !opened.dur.is_finite() || opened.dur<=0. {
            return Err("Не удалось открыть видео. Проверь файл и наличие FFmpeg. Черновик сохранён.".into());
        }
        Ok(Self{opened,voices,proof,chosen,clean:false})
    }

    pub(crate) fn path(&self)->&str { &self.opened.path }
    pub(crate) fn was_chosen(&self)->bool { self.chosen }
    pub(crate) fn duration(&self)->f64 { self.opened.dur }
    pub(crate) fn source(&self)->&SourceId { &self.proof.id }
    pub(super) fn is_current(&self)->bool { self.proof.is_current(Path::new(self.path())) }

    pub(crate) fn use_as_clean_project(&mut self) {
        // Fork an independent editor card, keeping the exact same scoped
        // prepared file. Do not attach it to the original draft ID.
        self.chosen=true;
        self.clean=true;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DraftGate { Ready, Legacy, Different, Geometry, Unread }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn horizontal_setting_opens_wide_without_camera_even_when_cached() {
        use crate::{engine::Engine,store::{self,Clip},editor_ui::EditorUi};
        let temp=crate::live::SessionDir::new("horizontal-setting").unwrap();
        let file=temp.0.join("input.mp4");
        std::fs::write(&file,b"local editor fixture").unwrap();
        let path=file.to_string_lossy().into_owned();
        let prepare=|| {
            let proof=Proof::read(&file,&AtomicBool::new(false)).unwrap();
            let (opened,voices)=Edit::from_probe(&path,(20.9,(1920,1080),vec![]));
            PreparedMedia {opened,voices,proof,chosen:true,clean:false}
        };
        let mut cfg=store::Config::default();
        cfg.out_dir=temp.0.to_string_lossy().into_owned();
        cfg.format="horizontal".into();
        let shared=std::sync::Arc::new(std::sync::Mutex::new(store::Store {cfg,clips:vec![]}));
        let mut ed=EditorUi::new(shared.clone(), Engine::new(shared.clone(),crossbeam_channel::unbounded().0),egui::Context::default());
        let c=Clip {id:format!("fixture-{:016x}",rand::random::<u64>()),src:path.clone(),..Default::default()};
        ed.load_prepared(&c,prepare(),false).unwrap();
        assert_eq!(ed.e.out_size(),(1920,1080));
        assert!(ed.cam_job.is_none());
        ed.cam_cache.insert(path.clone(),(super::super::cam_file(&path).unwrap(),crate::camfind::Layout::Full));
        shared.lock().unwrap().cfg.format="vertical".into();
        ed.load_prepared(&c,prepare(),false).unwrap();
        assert_eq!(ed.e.out_size(),(1080,1920));
        shared.lock().unwrap().cfg.format="horizontal".into();
        ed.load_prepared(&c,prepare(),false).unwrap();
        assert_eq!(ed.e.mode,"wide");
        assert!(ed.cam_job.is_none());
        ed.stop_player();
    }

    #[test]
    fn draft_gate_does_not_restore_a_different_file_with_identical_metadata() {
        use crate::{engine::Engine,store::{self,Clip},editor_ui::{EditorUi,Draft}};
        let folder=std::env::temp_dir().join(format!("fc-draft-admission-{:016x}",rand::random::<u64>()));
        std::fs::create_dir(&folder).unwrap();
        let original=folder.join("sample.mp4");
        let copy=folder.join("moved.mp4");
        let wrong=folder.join("other.mp4");
        std::fs::write(&original,b"encoded source A").unwrap();
        std::fs::copy(&original,&copy).unwrap();
        std::fs::write(&wrong,b"encoded source B").unwrap();
        let prepare=|file:&Path,chosen:bool|{
            let proof=Proof::read(file,&AtomicBool::new(false)).unwrap();
            let opened=Edit {path:file.to_string_lossy().into_owned(),dur:9.,size:(1920,1080),b:9.,..Default::default()};
            PreparedMedia {opened,voices:vec![],proof,chosen,clean:false}
        };
        let shared=std::sync::Arc::new(std::sync::Mutex::new(store::Store {cfg:Default::default(),clips:vec![]}));
        let mut ed=EditorUi::new(shared.clone(), Engine::new(shared,crossbeam_channel::unbounded().0),egui::Context::default());
        let ok=prepare(&original,false);
        ed.e.stock=Some("chosen.mp4".into());
        ed.stock_revision=12;
        ed.event(crate::engine::Event::Stock(Ok(folder.join("stale.mp4")),11,ed.e.stock.clone()));
        assert_eq!(ed.e.stock.as_deref(),Some("chosen.mp4"));
        let mut draft=Draft {recording:None,source:Some(ok.source().clone()),edit:ok.opened.clone(),desc:"Авторский текст".into(),
            baseline:String::new(),position:1.,sub_per:2};
        let c=Clip {id:format!("fixture-{:016x}",rand::random::<u64>()),src:wrong.to_string_lossy().into_owned(),..Default::default()};
        std::fs::remove_file(&original).unwrap();
        ed.drafts.insert(c.id.clone(),draft.clone());
        let wrong_media=prepare(&wrong,false);
        assert_eq!(ed.draft_gate(&c,&wrong_media).unwrap(),DraftGate::Different);
        assert!(ed.load_prepared(&c,wrong_media,true).is_err(),"the legacy consent cannot override a known mismatch");
        assert!(ed.clip.is_none());
        assert_eq!(ed.drafts.get(&c.id).unwrap().desc,"Авторский текст");
        assert_eq!(ed.draft_gate(&c,&prepare(&copy,true)).unwrap(),DraftGate::Ready);
        let after_pick=prepare(&copy,true);
        std::fs::write(&copy,b"file changed after prepare").unwrap();
        assert!(ed.draft_gate(&c,&after_pick).is_err());
        draft.source=None;
        let legacy=serde_json::to_value(&draft).unwrap();
        assert!(legacy.get("source").is_none());
        ed.drafts.insert(c.id.clone(),serde_json::from_value(legacy).unwrap());
        assert_eq!(ed.draft_gate(&c,&prepare(&wrong,false)).unwrap(),DraftGate::Legacy);
        assert!(ed.load_prepared(&c,prepare(&wrong,false),false).is_err());
        assert_eq!(ed.drafts.get(&c.id).unwrap().desc,"Авторский текст");
        assert!(ed.clip.is_none());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn source_identity_follows_bytes_not_profile_name_or_metadata() {
        let folder=std::env::temp_dir().join(format!("fc-draft-fingerprint-{:016x}",rand::random::<u64>()));
        std::fs::create_dir(&folder).unwrap();
        let a=folder.join("first.mp4");
        let b=folder.join("renamed.mp4");
        let c=folder.join("replaced.mp4");
        std::fs::write(&a,b"same 25 frames - A").unwrap();
        std::fs::copy(&a,&b).unwrap();
        std::fs::write(&c,b"same 25 frames - B").unwrap();
        assert_eq!(a.metadata().unwrap().len(),c.metadata().unwrap().len());
        let stop=AtomicBool::new(false);
        let proof=Proof::read(&a,&stop).unwrap();
        assert_eq!(proof.id,Proof::read(&b,&stop).unwrap().id);
        let lock=lock_source(&a,Some(&proof.id),&stop).unwrap();
        #[cfg(windows)]
        assert!(std::fs::OpenOptions::new().write(true).open(&a).is_err());
        drop(lock);
        assert!(lock_source(&c,Some(&proof.id),&stop).is_err());
        assert!(lock_source(&b,Some(&proof.id),&stop).is_ok());
        assert_ne!(proof.id,Proof::read(&c,&stop).unwrap().id);
        std::fs::remove_file(&a).unwrap();
        std::fs::rename(&c,&a).unwrap();
        assert!(!proof.is_current(&a));
        assert_ne!(proof.id,Proof::read(&a,&stop).unwrap().id);
        stop.store(true,Ordering::Release);
        assert_eq!(Proof::read(&b,&stop).err().unwrap().kind(),io::ErrorKind::Interrupted);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
