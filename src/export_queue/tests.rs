use super::*;

fn queue_row(id: u64, status: Status, req: &Request) -> Row {
    Row { progress: None, record: Record {
        id, ordinal:id, batch:1, status, forecast:forecast::Spec::from(req), single_pass:false, saved_frames:0,
        title:"Клип".into(), source_id:req.clip.id.clone(), error:String::new(), approved:vec![], review:None,
        media:vec![], missing:vec![], output:None, project:None, publication:None, superseded:false,
    }}
}

impl Queue {
    pub(crate) fn with_paused_previous_export_for_test(req: &Request, older: u64, newer: u64) -> Self {
        let queue = Self::default();
        let mut paused = queue_row(older, Status::Paused, req);
        paused.record.superseded = true;
        *queue.view.current.lock().unwrap() = Arc::new(Dashboard {
            rows: vec![paused, queue_row(newer, Status::Done, req)],
            ..Default::default()
        });
        queue
    }
}

#[test]
fn completed_cancelled_and_rejected_exports_are_not_an_empty_queue() {
    let mut dashboard = Dashboard::default();
    assert_eq!(dashboard.summary(), "Очередь пуста.");
    dashboard.rejected = 2;
    assert_eq!(dashboard.summary(), "Ошибок · 2");
    dashboard.rejected = 0;
    let request = testkit::request(Path::new("example"), "x");
    let row = |id, status| queue_row(id, status, &request);
    // Game mode temporarily blocking dispatch must not behave like a manual pause.
    let queue = Queue::default();
    let mut held = Dashboard { rows: vec![row(10, Status::Waiting)], limit: 0, ..Default::default() };
    *queue.view.current.lock().unwrap() = Arc::new(held.clone());
    assert!(!queue.is_busy() && queue.processing(true));
    held.paused = true;
    *queue.view.current.lock().unwrap() = Arc::new(held.clone());
    assert!(!queue.processing(true));
    held.paused = false;
    held.recovery = true;
    *queue.view.current.lock().unwrap() = Arc::new(held);
    assert!(!queue.processing(true) && queue.background_warning());

    dashboard.rows = vec![row(1, Status::Done), row(2, Status::Done)];
    assert_eq!(dashboard.summary(), "Готово · 2");
    dashboard.rows.extend([row(3, Status::Cancelled), row(4, Status::FileOnly)]);
    let summary = dashboard.summary();
    for label in ["Готово · 2", "Ошибок · 1", "Отменено · 1"] {
        assert!(summary.contains(label), "{summary}");
    }
    assert!(!summary.contains("пуста"));
}

#[test]
fn resolution_preserves_portrait_or_landscape_and_uses_even_pixels(){
    let opt=Options{resolution:Resolution::Hd,..Default::default()};
    assert_eq!(opt.size((1080,1920)),(720,1280));
    assert_eq!(opt.size((1920,1080)),(1280,720));
    assert_eq!(opt.size((901,901)),(720,720));
    let wide=opt.size((7200,10));
    assert!(wide.0<=7680 && wide.1>=2 && wide.1.is_multiple_of(2));
}

use std::time::{Duration,Instant};
use crate::{editor_ui::PreparedMedia,ff};
use std::sync::atomic::AtomicBool;

fn sandbox()->Arc<crate::live::SessionDir>{
    let dir=PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("Use an isolated FC_PROFILE_DIR for media QA"));
    assert!(dir.is_absolute() && store::app_dir()==dir);
    crate::live::SessionDir::new("queue-qa").unwrap()
}

#[test]
#[ignore="uses FFmpeg in isolated FC_PROFILE_DIR"]
fn queue_rejects_complete_but_short_video_or_missing_or_short_audio() {
    let dir=sandbox();
    for (name,video,audio,planned,expected,pass) in [
        ("valid.mp4",2.,Some(2.),2.,Some(2.),true),
        ("silent.mkv",2.,None,2.,None,true),
        ("missing.mov",2.,None,2.,Some(2.),false),
        ("short-audio.mkv",2.,Some(1.),2.,Some(2.),false),
        ("banner-only.mp4",2.,Some(1.),2.,Some(1.),true),
        ("short-video.mp4",119.6,Some(120.),120.,Some(120.),false),
    ] {
        let file=dir.0.join(name);
        let mut args=vec!["-f".to_owned(),"lavfi".into(),"-i".into(),format!("color=black:s=32x32:r=30:d={video}")];
        if let Some(seconds)=audio {
            args.extend(["-f".into(),"lavfi".into(),"-i".into(),format!("sine=frequency=440:sample_rate=48000:d={seconds}")]);
        }
        args.extend(["-c:v","libx264","-preset","ultrafast","-threads:v","1","-c:a","aac"].map(String::from));
        args.push(file.to_string_lossy().to_string());
        let result=ff::run(&args);
        assert!(ff::ok(&result),"fixture {name}: {}",String::from_utf8_lossy(&result.stderr));
        let progress=Progress::default();
        let checked=verification::verify(&file,planned,false,expected,&progress);
        assert_eq!(checked.is_ok(),pass,"case {name}: {checked:?}");
        if name=="valid.mp4" {
            verification::verify(&file,planned,true,expected,&progress).unwrap();
        }
        if name=="short-video.mp4" {
            assert_eq!(progress.snapshot().frame_count,3588);
        }
    }
}

fn fixture(root:&Path,seconds:u32,size:&str)->Request{
    let path=root.join("example.mp4");
    let file=path.to_str().unwrap();
    let result=ff::run(&["-f","lavfi","-i",&format!("testsrc2=s={size}:r=30000/1001:d={seconds}"),
        "-f","lavfi","-i",&format!("sine=frequency=430:sample_rate=48000:d={seconds}"),
        "-f","lavfi","-i",&format!("sine=frequency=860:sample_rate=48000:d={seconds}"),
        "-map","0:v","-map","1:a","-map","2:a","-c:v","libx264","-preset","ultrafast","-threads:v","2","-c:a","aac",file]);
    assert!(ff::ok(&result),"Synthetic source not created");
    let media=PreparedMedia::read(file,false,&AtomicBool::new(false)).unwrap();
    let source=media.source().clone();
    let mut edit=Edit::open(file);
    edit.mode="frame".to_owned();
    edit.audio_track=Some(1);
    edit.b=seconds as f64;
    let clip=Clip{id:"qa-source".into(),src:file.into(),files:vec![file.to_string()],login:"qa".into(),title:"Synthetic".into(),
        duration:edit.b,..Default::default()};
    Request{clip,edit,source,description:"queue fixture".into(),directory:root.join("output"),stamp:"immutable".into(),gpu:false,paired:false,exact_directory:false}
}

fn launch(path:&Path,limit:&Arc<AtomicUsize>)->(Queue,Receiver<Event>,std::thread::JoinHandle<()>) {
    let queue=Queue::default();
    let rx=queue.rx.lock().unwrap().take().unwrap();
    let view=queue.view.clone();
    let (events,result)=crossbeam_channel::unbounded();
    let path=path.to_owned();
    let limit=limit.clone();
    let handle=std::thread::spawn(move ||runner::run_with_limit(path,events,rx,view,||limit.load(Ordering::Acquire)));
    (queue,result,handle)
}
fn wait(queue:&Queue,condition:impl Fn(&Dashboard)->bool) {
    let deadline=Instant::now()+Duration::from_secs(240);
    loop {
        let d=queue.dashboard();
        if queue.view.pending.load(Ordering::Acquire)==0 && condition(&d) {break;}
        assert!(Instant::now()<deadline,"Timed out. {} · {} · {:?}",d.summary(),d.warning,
            d.rows.iter().map(|r|(&r.record.status,&r.record.error)).collect::<Vec<_>>());
        std::thread::sleep(Duration::from_millis(30));
    }
}
fn drain(queue:&Queue,events:&Receiver<Event>,success:usize,fail:usize)->Vec<Clip>{
    let mut rendered=Vec::new();
    let mut errors=Vec::new();
    loop {
        match events.recv_timeout(Duration::from_secs(180)).expect("Queue event timeout") {
            Event::Edited{result:Ok(done),..}=>rendered.push(done.clip),
            Event::Edited{result:Err(error),..}=>errors.push(error),
            Event::ExportsDone{succeeded,failed}=>{
                assert_eq!((succeeded,failed),(success,fail),"Failures: {errors:?}");break;
            }
            Event::Notice(notice)=>panic!("Controller error: {notice:?}"),
            _=>{}
        }
    }
    wait(queue,|d|d.active()==0);
    assert_eq!(rendered.len(),success);
    assert_eq!(errors.len(),fail);
    rendered
}

#[test]
fn legacy_job_keeps_the_per_channel_folder_and_explicit_choice_round_trips() {
    let temp=testkit::temporary();
    let mut request=testkit::request(&temp.0,"folder-choice");
    request.clip.login="studio".into();
    let saved=serde_json::to_value(&request).unwrap();
    assert!(saved.get("exact_directory").is_none());
    let old:Request=serde_json::from_value(saved).unwrap();
    assert_eq!(old.output_folder().unwrap(),request.directory.join("studio"));
    request.exact_directory=true;
    let selected:Request=serde_json::from_slice(&serde_json::to_vec(&request).unwrap()).unwrap();
    assert_eq!(selected.output_folder().unwrap(),request.directory);
    request.directory=PathBuf::from("relative");
    assert!(request.output_folder().is_err());
    request.directory=temp.0.join("long".repeat(75));
    assert!(request.output_folder().is_err());
}

#[test]
#[ignore="uses FFmpeg in isolated FC_PROFILE_DIR"]
fn queue_custom_folder_exports_exactly_there_without_affecting_the_next_job() {
    let dir=sandbox();
    let original=fixture(&dir.0,2,"320x180");
    let mut selected=original.clone();
    let chosen=dir.0.join("Мой экспорт");
    std::fs::create_dir(&chosen).unwrap();
    selected.directory=chosen.clone();
    selected.exact_directory=true;
    let default=original.directory.join("qa");
    let (queue,events,handle)=launch(&dir.0.join("queue"),&Arc::new(AtomicUsize::new(1)));
    for (request,expected) in [(selected, chosen.clone()),(original, default)] {
        queue.submit(request.jobs()).unwrap();
        let out=drain(&queue,&events,1,0);
        let path=Path::new(&out[0].files[0]);
        assert_eq!(path.parent(),Some(expected.as_path()));
        assert!(path.with_extension("txt").is_file());
        let (duration, _, has_audio)=ff::probe(&out[0].files[0]);
        assert!((duration-2.).abs()<0.1 && has_audio);
    }
    assert!(!chosen.join("qa").exists());
    drop(queue);
    handle.join().unwrap();
}

#[test]
#[ignore="uses FFmpeg in isolated FC_PROFILE_DIR"]
fn queue_pair_real_exports_are_distinct_and_publish_both_versions() {
    let dir=sandbox();
    let mut request=fixture(&dir.0,2,"320x180");
    request.edit.set_framing("split");
    assert!(request.edit.split_scene(1.));
    request.edit.set_framing("fit");
    request.edit.output.resolution=Resolution::Hd;
    request.paired=true;
    let original=serde_json::to_value(&request.edit).unwrap();
    let (queue,events,handle)=launch(&dir.0.join("queue"),&Arc::new(AtomicUsize::new(1)));
    let tickets=queue.submit(request.clone().jobs()).unwrap();
    assert_eq!(tickets.len(),2);
    let outputs=drain(&queue,&events,2,0);
    assert_ne!(outputs[0].id,outputs[1].id);
    for (tag,shape,aspect) in [("_9x16_edit",(720,1280),"9:16"),("_16x9_edit",(1280,720),"16:9")] {
        let clip=outputs.iter().find(|c|c.files[0].contains(tag)).unwrap();
        assert!(clip.title.contains(aspect));
        let (dur,size,sound)=ff::probe(&clip.files[0]);
        assert_eq!(size,shape);
        assert!((dur-2.).abs()<0.1 && sound);
        assert_eq!(std::fs::read_to_string(Path::new(&clip.files[0]).with_extension("txt")).unwrap(),"queue fixture");
        println!("Verified {shape:?} with audio in {}",clip.files[0]);
    }
    assert_eq!(serde_json::to_value(&request.edit).unwrap(),original);
    drop(queue);
    handle.join().unwrap();
}

#[test]
#[ignore="uses FFmpeg in isolated FC_PROFILE_DIR"]
fn queue_parallel_containers_unique_names_and_retry() {
    let dir=sandbox();
    let mut req=fixture(&dir.0,4,"240x144");
    let input=std::fs::read(&req.edit.path).unwrap();
    let limit=Arc::new(AtomicUsize::new(0));
    let (queue,events,handle)=launch(&dir.0.join("queue"),&limit);
    let mut missing=req.clone();
    missing.clip.id="offline".to_owned();
    missing.edit.path=dir.0.join("missing.mp4").to_string_lossy().to_string();
    let mut all=vec![missing.clone()];
    for (i,container) in ExportFormat::ALL.into_iter().enumerate() {
        let mut job=req.clone();
        job.clip.id=format!("source-{i}");
        job.edit.output.format=container;
        all.push(job);
    }
    queue.submit(all).unwrap();
    req.edit.b=0.1;req.description="not in any submitted snapshot".into();
    wait(&queue,|data|data.rows.len()==4 && data.rows.iter().all(|r|r.record.status==Status::Waiting));
    let last=queue.dashboard().rows[3].record.id;
    queue.act(Action::Move(last,true));
    wait(&queue,|data|data.rows[2].record.id==last);
    limit.store(2,Ordering::Release);
    wait(&queue,|data|data.rows.iter().filter(|r|r.record.status==Status::Running).count()==2);
    let mut outputs=drain(&queue,&events,3,1);
    let data=queue.dashboard();
    let error=data.rows.iter().find(|r|r.record.status==Status::Failed).unwrap();
    assert!(error.record.error.contains("Исходник"));
    std::fs::write(&missing.edit.path,&input).unwrap();
    queue.act(Action::Continue(error.record.id));
    outputs.extend(drain(&queue,&events,1,0));
    let mut names=std::collections::HashSet::new();
    for c in &outputs {
        let file=Path::new(&c.files[0]);
        let desc=file.with_extension("txt");
        assert!(names.insert(desc.clone()),"Two jobs reused a filename");
        assert_eq!(std::fs::read_to_string(desc).unwrap(),"queue fixture");
        assert!((ff::probe(&c.files[0]).0-4.).abs()<0.1);
        verification::verify_final(Path::new(&c.files[0]), 4., false, None, &Progress::default()).unwrap();
    }
    assert_eq!(std::fs::read(&req.edit.path).unwrap(),input);
    queue.act(Action::Clear);
    wait(&queue,|data|data.rows.is_empty());
    assert!(outputs.iter().all(|c|Path::new(&c.files[0]).is_file()));
    drop(queue);handle.join().unwrap();
}

#[test]
#[ignore="uses FFmpeg in isolated FC_PROFILE_DIR"]
fn queue_pause_resume_crash_repair_and_audio() {
    let dir=sandbox();
    let mut req=fixture(&dir.0,124,"384x216");
    req.edit.a=0.137;
    req.edit.b=120.137;
    let root=dir.0.join("queue");
    let limit=Arc::new(AtomicUsize::new(1));
    let (queue,_events,handle)=launch(&root,&limit);
    queue.submit(vec![req]).unwrap();
    wait(&queue,|data|data.first_running().is_some_and(|r|r.progress.as_ref().unwrap().saved_frames()>=600));
    let id=queue.dashboard().rows[0].record.id;
    let folder=root.join(format!("{id:016x}"));
    // The automatic game policy stops the active FFmpeg process, blocks
    // fresh starts, and retains the exact same immutable project.
    limit.store(0,Ordering::Release);
    wait(&queue,|data|data.limit==0 && data.rows[0].record.status==Status::Waiting);
    assert!(folder.join("part-00000000.ok").is_file());
    let first_time=folder.join("part-00000000.mp4").metadata().unwrap().modified().unwrap();
    limit.store(1,Ordering::Release);
    wait(&queue,|data|data.first_running().is_some_and(|r|r.progress.as_ref().unwrap().saved_frames()>=900));
    queue.act(Action::Pause(id));
    wait(&queue,|data|data.rows[0].record.status==Status::Paused);
    assert!(!queue.is_busy());
    assert_eq!(first_time,folder.join("part-00000000.mp4").metadata().unwrap().modified().unwrap());
    drop(queue);handle.join().unwrap();
    // Simulate process loss with a durable Running marker and a damaged
    // middle piece. Valid earlier and later fragments must both be reused.
    let index=root.join("index.json");
    let mut state:serde_json::Value=store::read_json(&index).unwrap();
    state["jobs"][0]["status"]="Running".into();
    state["jobs"][0]["saved_frames"]=0.into(); // Disk receipts are ahead of the interrupted coordinator.
    store::write_json(&index,&state).unwrap();
    let second=folder.join("part-00000001.mp4");
    let third=folder.join("part-00000002.mp4");
    let third_time=third.metadata().unwrap().modified().unwrap();
    std::fs::write(&second,b"truncated").unwrap();
    let (queue,events,handle)=launch(&root,&limit);
    wait(&queue,|data|data.recovery && data.rows[0].record.status==Status::Interrupted);
    assert_eq!(second.metadata().unwrap().len(),9);
    queue.act(Action::Continue(id));
    wait(&queue,|data|data.first_running().is_some_and(|r|r.progress.as_ref().unwrap().saved_frames()>=900));
    assert_eq!(first_time,folder.join("part-00000000.mp4").metadata().unwrap().modified().unwrap());
    assert_eq!(third_time,third.metadata().unwrap().modified().unwrap());
    assert!(second.metadata().unwrap().len()>1024);
    let output=drain(&queue,&events,1,0).remove(0);
    let file=&output.files[0];
    assert!((ff::probe(file).0-120.).abs()<0.07);
    let audio=ff::run(&["-ss","9.5","-i",file,"-map","0:a:0","-t","1","-ac","1","-ar","48000","-f","s16le","-"]);
    let samples=audio.stdout.chunks_exact(2).map(|p|i16::from_le_bytes([p[0],p[1]])).collect::<Vec<_>>();
    let crossings=samples.windows(2).filter(|pair|pair[0]<0 && pair[1]>=0).count();
    assert!((845..875).contains(&crossings),"Selected tone not preserved. Crossings {crossings}");
    let progress=Progress::default();
    verification::verify(Path::new(file),120.,true,Some(120.),&progress).unwrap();
    assert!(!folder.exists(),"Successful publication left fragments behind");
    drop(queue);handle.join().unwrap();
}

#[test]
#[ignore="uses FFmpeg in isolated FC_PROFILE_DIR"]
fn queue_individual_and_bulk_cancel_leave_no_output() {
    let dir=sandbox();
    let req=fixture(&dir.0,22,"240x144");
    let root=dir.0.join("queue");
    let limit=Arc::new(AtomicUsize::new(1));
    let (queue,_events,handle)=launch(&root,&limit);
    queue.submit(vec![req.clone();10]).unwrap();
    wait(&queue,|d|d.rows.len()==10 && d.first_running().is_some());
    let canceled=queue.dashboard().rows[0].record.id;
    queue.act(Action::Cancel(canceled));
    wait(&queue,|d|d.rows[0].record.status==Status::Cancelled && d.first_running().is_some());
    queue.cancel_all();
    wait(&queue,|d|d.rows.iter().all(|row|row.record.status==Status::Cancelled));
    assert!(!queue.is_busy());
    assert!(Path::new(&req.edit.path).is_file());
    assert!(std::fs::read_dir(&root).unwrap().flatten().all(|entry|entry.file_name()=="index.json"));
    for entry in std::fs::read_dir(&req.directory).unwrap().flatten() {
        assert_eq!(std::fs::read_dir(entry.path()).unwrap().count(),0);
    }
    drop(queue);handle.join().unwrap();
}

#[test]
#[ignore="full workload benchmark in isolated profile"]
fn queue_one_ten_fifty_and_hundred_actual_exports() {
    let dir=sandbox();
    let req=fixture(&dir.0,1,"96x64");
    let limit=Arc::new(AtomicUsize::new(2));
    let (queue,events,handle)=launch(&dir.0.join("queue"),&limit);
    for jobs in [1,10,50,100] {
        let started=Instant::now();
        queue.submit(vec![req.clone();jobs]).unwrap();
        let results=drain(&queue,&events,jobs,0);
        let files=results.iter().flat_map(|c|c.files.iter()).collect::<std::collections::HashSet<_>>();
        assert_eq!(files.len(),jobs);
        assert!(files.iter().all(|path|Path::new(path).metadata().is_ok_and(|m|m.len()>0)));
        eprintln!("Verified {} actual exports in {:?}",jobs,started.elapsed());
        queue.act(Action::Clear);
        wait(&queue,|data|data.rows.is_empty());
    }
    drop(queue);handle.join().unwrap();
}

#[test]
#[ignore="uses FFmpeg in isolated FC_PROFILE_DIR"]
fn queue_single_pass_effects_keep_workers_when_positive_limit_changes() {
    let dir=sandbox();
    let mut request=fixture(&dir.0,32,"320x180");
    request.edit.look.bright=15;
    request.edit.blurs.push(crate::edit::BlurRegion{
        rect:[0.2,0.2,0.3,0.3],strength:65.,at:0.5,length:Some(25.),
        feather:false,auto:false,review:false,
    });
    assert!(!fragments::eligible(&request.edit));
    let limit=Arc::new(AtomicUsize::new(2));
    let (queue,events,handle)=launch(&dir.0.join("queue"),&limit);
    queue.submit(vec![request;3]).unwrap();
    wait(&queue,|data|data.rows.iter().filter(|r|r.progress.is_some()).count()==2);
    let original=queue.dashboard().rows.iter().filter_map(|row|row.progress.clone()).collect::<Vec<_>>();
    for next in [1,2,1,2] {
        limit.store(next,Ordering::Release);
        // Wake the coordinator immediately. The last waiting job has no
        // following row to swap with, so no change in ordering is possible.
        let last=queue.dashboard().rows[2].record.id;
        queue.act(Action::Move(last,false));
        wait(&queue,|data|data.limit==next);
        let data=queue.dashboard();
        for (row,progress) in data.rows.iter().zip(&original) {
            assert!(!progress.cancelled());
            if let Some(current)=&row.progress {assert!(Arc::ptr_eq(current,progress));}
            else {assert_eq!(row.record.status,Status::Done);}
        }
        if next==1 && data.rows[..2].iter().any(|r|r.progress.is_some()){
            assert_eq!(data.rows[2].record.status,Status::Waiting);
        }
    }
    let clips=drain(&queue,&events,3,0);
    for clip in clips {
        verification::verify_final(Path::new(&clip.files[0]), 32., false, None, &Progress::default()).unwrap();
    }
    drop(queue);
    handle.join().unwrap();
}
