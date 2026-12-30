//! Small, deterministic fixtures. No renderer, media library or OS shutdown.
use super::*;
use std::time::{Duration,Instant};

pub(crate) fn temporary()->crate::live::SessionDir {
    let root=std::env::var_os("FC_PROFILE_DIR").map(PathBuf::from)
        .filter(|p|p.is_absolute() && p.is_dir()).unwrap_or_else(std::env::temp_dir);
    let folder=root.join(format!("fc-queue-qa-{:016x}",rand::random::<u64>()));
    std::fs::create_dir(&folder).unwrap();
    crate::live::SessionDir(folder)
}

pub(crate) fn request(dir:&Path,id:&str)->Request {
    let file=dir.join("synthetic.mp4").to_string_lossy().into_owned();
    let source=serde_json::from_value(serde_json::json!({"sha256":vec![0u8;32],"bytes":1})).unwrap();
    Request {
        clip:Clip{id:id.into(),src:file.clone(),files:vec![file.clone()],..Default::default()},
        edit:Edit{path:file,mode:"frame".into(),b:15.,dur:15.,size:(240,160),..Default::default()},
        source,description:"QA".into(),directory:dir.join("out"),stamp:id.into(),gpu:false,paired:false,exact_directory:false,
    }
}

pub(crate) fn held_queue(root:&Path)->(Queue,std::thread::JoinHandle<()>) {
    let queue=Queue::default();
    let rx=queue.rx.lock().unwrap().take().unwrap();
    let view=queue.view.clone();
    let (events,_)=crossbeam_channel::unbounded();
    let path=root.to_path_buf();
    let handle=std::thread::spawn(move ||runner::run_with_limit(path,events,rx,view,||0));
    (queue,handle)
}

pub(crate) fn settle(queue:&Queue) {
    let deadline=Instant::now()+Duration::from_secs(60);
    while queue.view.pending.load(Ordering::Acquire)>0 {
        assert!(Instant::now()<deadline,"Queue did not settle");
        std::thread::sleep(Duration::from_millis(5));
    }
}
