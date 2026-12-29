use super::*;

fn runner(root:&Path)->(Runner,Receiver<Event>) {
    let (events,rx)=crossbeam_channel::unbounded();
    let (finished,_)=crossbeam_channel::unbounded();
    (Runner{
        root:root.into(),index:Index::default(),active:HashMap::new(),events,finished,
        view:Arc::default(),cleanup:vec![],warning:String::new(),unread:false,directory_unavailable:false,pending_completion:false,
    },rx)
}

fn submission(id:u64,req:Request)->(Submission,Ticket) {
    let (reply,rx)=crossbeam_channel::bounded(1);
    (Submission{id,request:req,reply},Ticket{id,reply:rx})
}

#[test]
fn rejected_first_middle_or_last_is_reported_by_id_and_prevents_clean_completion() {
    for rejected in [1,5,10] {
        let dir=testkit::temporary();
        let (mut owner,events)=runner(&dir.0);
        let blocker=dir.0.join(format!("{rejected:016x}"));
        std::fs::write(&blocker,b"existing").unwrap();
        let (items,tickets):(Vec<_>,Vec<_>)=(1..=10).map(|id|
            submission(id,testkit::request(&dir.0,&id.to_string()))).unzip();
        assert!(tickets.iter().all(|t|t.poll().is_none()));
        owner.submit(items);
        let persisted=Index::read_existing(&dir.0.join("index.json")).unwrap();
        assert_eq!(persisted.jobs.len(),9);
        assert_eq!(persisted.rejected,1);
        assert_ne!(owner.view.shutdown_epoch.load(Ordering::Acquire),0);
        for ticket in tickets {
            let accepted=ticket.poll().unwrap().is_ok();
            assert_eq!(accepted,ticket.id!=rejected);
            assert_eq!(accepted,persisted.jobs.iter().any(|r|r.id==ticket.id));
        }
        assert_eq!(std::fs::read(blocker).unwrap(),b"existing");
        for job in &mut owner.index.jobs {job.status=Status::Done;}
        owner.publish(1);
        let summary=owner.view.current.lock().unwrap().summary();
        assert_eq!(summary.split_whitespace().collect::<Vec<_>>(), ["Готово","·","9","Ошибок","·","1"]);
        owner.completion();
        assert!(matches!(events.try_recv(),Ok(Event::ExportsDone{succeeded:9,failed:1})));
    }
}

#[test]
fn failed_index_commit_rolls_back_and_retry_never_schedules_a_ghost_job() {
    let dir=testkit::temporary();
    let (mut owner,_)=runner(&dir.0);
    let (first,ok)=submission(1,testkit::request(&dir.0,"first"));
    owner.submit(vec![first]);
    assert!(ok.poll().unwrap().is_ok());
    let path=dir.0.join("index.json");
    let original=dir.0.join("original.json");
    std::fs::rename(&path,&original).unwrap();
    std::fs::create_dir(&path).unwrap();
    let (item,ticket)=submission(2,testkit::request(&dir.0,"second"));
    owner.submit(vec![item]);
    assert!(ticket.poll().unwrap().is_err());
    assert_eq!(owner.index.jobs.len(),1);
    assert!(!owner.warning.is_empty());
    assert!(dir.0.join("0000000000000002/request.json").is_file());
    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(&original,&path).unwrap();
    assert!(owner.persist());
    assert!(!dir.0.join("0000000000000002").exists());
    let restored=Index::read_existing(&path).unwrap();
    assert_eq!(restored.jobs.iter().map(|r|r.id).collect::<Vec<_>>(),[1]);
    assert_eq!(restored.rejected,1);
}

#[test]
fn restart_before_commit_ignores_staged_files_and_after_commit_keeps_exactly_one_job() {
    let dir=testkit::temporary();
    let path=dir.0.join("index.json");
    let (mut owner,_)=runner(&dir.0);
    owner.add(1,testkit::request(&dir.0,"not-committed")).unwrap();
    drop(owner);
    assert!(Index::open(&path).unwrap().jobs.is_empty());
    let (mut restarted,_)=runner(&dir.0);
    let (item,ticket)=submission(2,testkit::request(&dir.0,"committed"));
    restarted.submit(vec![item]);
    drop(restarted);
    let recovered=Index::read_existing(&path).unwrap();
    assert_eq!(recovered.jobs.len(),1);
    assert_eq!(recovered.jobs[0].id,ticket.id);
    assert!(ticket.poll().unwrap().is_ok());
}

#[test]
fn unread_index_is_never_replaced_and_can_be_reloaded_in_process() {
    let dir=testkit::temporary();
    let path=dir.0.join("index.json");
    std::fs::write(&path,b"{").unwrap();
    let (queue,thread)=testkit::held_queue(&dir.0);
    let tickets=queue.submit(vec![testkit::request(&dir.0,"hold")]).unwrap();
    testkit::settle(&queue);
    assert!(tickets[0].poll().unwrap().is_err());
    assert!(queue.dashboard().unread && queue.blocks_shutdown());
    queue.pause_all(true);
    queue.act(Action::RetryStorage);
    testkit::settle(&queue);
    assert_eq!(std::fs::read(&path).unwrap(),b"{");
    std::fs::remove_file(&path).unwrap();
    queue.act(Action::RetryStorage);
    testkit::settle(&queue);
    assert!(queue.dashboard().unread && !path.exists());
    let old=Index{jobs:vec![row(10,Status::Paused)],batch:1,..Default::default()};
    store::write_json(&path,&old).unwrap();
    queue.act(Action::RetryStorage);
    testkit::settle(&queue);
    assert!(!queue.dashboard().unread);
    assert_eq!(queue.dashboard().rows[0].record.id,10);
    let tickets=queue.submit(vec![testkit::request(&dir.0,"new")]).unwrap();
    testkit::settle(&queue);
    assert!(tickets[0].poll().unwrap().is_ok());
    assert_eq!(Index::read_existing(&path).unwrap().jobs.len(),2);
    drop(queue);
    thread.join().unwrap();
}

#[test]
fn positive_capacity_fluctuations_do_not_interrupt_in_flight_work() {
    let dir=testkit::temporary();
    let (mut owner,_)=runner(&dir.0);
    for id in 1..=2 {
        owner.index.jobs.push(row(id,Status::Running));
        owner.active.insert(id,Worker{progress:Arc::default(),stop:None});
    }
    owner.index.jobs.push(row(3,Status::Waiting));
    for limit in [2,1,2,1,2] {
        owner.schedule(limit);
        assert!(owner.active.values().all(|w|w.stop.is_none() && !w.progress.cancelled()));
        assert_eq!(owner.index.jobs[2].status,Status::Waiting);
    }
    owner.schedule(0);
    assert!(owner.active.values().all(|w|w.stop==Some(Stop::Defer) && w.progress.cancelled()));
}

#[test]
fn individual_pauses_hide_queue_eta() {
    let mut d=Dashboard{batch:1,limit:2,..Default::default()};
    d.rows=(1..=3).map(|id|Row{record:row(id,Status::Paused),progress:None}).collect();
    assert!(d.summary().contains("Пауза"));
    assert!(!d.summary().contains('≈'));
    d.rows[0].record.status=Status::Waiting;
    assert!(d.summary().contains('≈'));
}

#[test]
fn offline_media_needs_review_and_replacement_after_review_is_rejected() {
    let dir=testkit::temporary();
    let (mut owner,_)=runner(&dir.0);
    let mut request=testkit::request(&dir.0,"offline");
    let path=dir.0.join("extra.wav");
    let label=path.to_string_lossy().to_string();
    request.edit.music=Some(crate::edit::Music{path:label.clone(),vol:0.2,at:0.,from:0.,dur:15.,repeat:false,length:None});
    let (item,ticket)=submission(77,request);
    owner.submit(vec![item]);
    assert!(ticket.poll().unwrap().is_ok());
    let folder=owner.index.jobs[0].folder(&dir.0);
    assert_eq!(owner.index.jobs[0].missing,vec![label]);
    std::fs::write(&path,b"first").unwrap();
    assert!(render::Stored::load(&folder,&owner.index.jobs[0]).is_err());
    owner.index.jobs[0].status=Status::Failed;
    owner.action(Action::AcceptMedia(77));
    assert_eq!(owner.index.jobs[0].status,Status::Failed);
    owner.action(Action::ReviewMedia(77));
    assert!(owner.index.jobs[0].review.is_some());
    std::fs::write(&path,b"replaced-after-review").unwrap();
    owner.action(Action::AcceptMedia(77));
    assert_eq!(owner.index.jobs[0].status,Status::Failed);
    assert!(owner.index.jobs[0].approved.is_empty());
    owner.action(Action::ReviewMedia(77));
    owner.action(Action::AcceptMedia(77));
    assert_eq!(owner.index.jobs[0].status,Status::Waiting);
    assert!(owner.persist());
    let reloaded=Index::read_existing(&dir.0.join("index.json")).unwrap();
    let (stored,_)=render::Stored::load(&folder,&reloaded.jobs[0]).unwrap();
    assert!(stored.lock_assets(&Progress::default()).is_ok());
    std::fs::write(&path,b"replaced-after-approval-too").unwrap();
    assert!(stored.lock_assets(&Progress::default()).is_err());

    // A user can correct a mistaken approval without rebuilding the whole job.
    let old = owner.index.jobs[0].fragments_key([7; 32]);
    owner.index.jobs[0].status = Status::Failed;
    owner.action(Action::AcceptMedia(77));
    assert_eq!(owner.index.jobs[0].status, Status::Failed);
    owner.action(Action::ReviewMedia(77));
    assert!(owner.index.jobs[0].review.is_some());
    owner.action(Action::AcceptMedia(77));
    let row = &owner.index.jobs[0];
    assert_eq!(row.status, Status::Waiting);
    assert_ne!(old, row.fragments_key([7; 32]));
    let (fresh, _) = render::Stored::load(&folder, row).unwrap();
    assert!(fresh.lock_assets(&Progress::default()).is_ok());
}

#[test]
fn modified_project_with_identical_duration_source_and_format_is_rejected() {
    let dir=testkit::temporary();
    let (mut owner,_)=runner(&dir.0);
    owner.add(1,testkit::request(&dir.0,"same-source")).unwrap();
    let record=&owner.index.jobs[0];
    let folder=record.folder(&dir.0);
    assert!(render::Stored::load(&folder,record).is_ok());
    let file=folder.join("request.json");
    let mut request:serde_json::Value=store::read_json(&file).unwrap();
    request["request"]["edit"]["volume"]=0.5.into();
    store::write_json(&file,&request).unwrap();
    assert!(render::Stored::load(&folder,record).is_err());
}

#[test]
fn disconnect_or_replacement_of_previously_loaded_index_stops_writes() {
    let dir=testkit::temporary();
    let (mut owner,_)=runner(&dir.0);
    let path=dir.0.join("index.json");
    let original=dir.0.join("original.json");
    owner.index.jobs.push(row(9,Status::Paused));
    assert!(owner.persist());
    std::fs::rename(&path,&original).unwrap();
    assert!(!owner.persist());
    assert!(!path.exists());
    store::write_json(&path,&Index::default()).unwrap();
    let other=std::fs::read(&path).unwrap();
    assert!(!owner.persist());
    assert_eq!(std::fs::read(&path).unwrap(),other);
    std::fs::remove_file(&path).unwrap();
    std::fs::rename(original,&path).unwrap();
    assert!(owner.persist());
    assert_eq!(Index::read_existing(&path).unwrap().jobs[0].id,9);
}

#[test]
fn source_is_protected_between_submission_and_acknowledgement() {
    let dir=testkit::temporary();
    let queue=Queue::default();
    let request=testkit::request(&dir.0,"incoming");
    let source=request.edit.path.clone();
    let tickets=queue.submit(vec![request]).unwrap();
    assert!(tickets[0].poll().is_none());
    assert!(queue.try_protected_paths().is_err()); // No initial dashboard yet.
    assert_eq!(queue.view.incoming.lock().unwrap()[&tickets[0].id],[source.clone()]);
    assert!(queue.is_busy());
    let rx=queue.rx.lock().unwrap().take().unwrap();
    let view=queue.view.clone();
    let (events,_)=crossbeam_channel::unbounded();
    let root=dir.0.clone();
    let handle=std::thread::spawn(move ||run_with_limit(root,events,rx,view,||0));
    testkit::settle(&queue);
    assert!(tickets[0].poll().unwrap().is_ok());
    assert_eq!(queue.try_protected_paths().unwrap(),[source]);
    drop(queue);
    handle.join().unwrap();
}

#[test]
fn inaccessible_first_run_directory_can_recover_without_a_preexisting_index() {
    let dir=testkit::temporary();
    let folder=dir.0.join("profile");
    std::fs::write(&folder,b"unavailable").unwrap();
    let (queue,thread)=testkit::held_queue(&folder);
    queue.pause_all(true);
    testkit::settle(&queue);
    assert!(queue.dashboard().unread);
    std::fs::remove_file(&folder).unwrap();
    queue.act(Action::RetryStorage);
    testkit::settle(&queue);
    assert!(!queue.dashboard().unread && folder.is_dir());
    let tickets=queue.submit(vec![testkit::request(&dir.0,"new")]).unwrap();
    testkit::settle(&queue);
    assert!(tickets[0].poll().unwrap().is_ok());
    drop(queue);
    thread.join().unwrap();
}

#[test]
fn paths_stay_protected_when_cancel_cannot_be_committed() {
    let dir=testkit::temporary();
    let root=dir.0.join("queue");
    let (queue,thread)=testkit::held_queue(&root);
    let request=testkit::request(&dir.0,"source");
    let path=request.edit.path.clone();
    let tickets=queue.submit(vec![request]).unwrap();
    testkit::settle(&queue);
    assert!(tickets[0].poll().unwrap().is_ok());
    assert_eq!(queue.try_protected_paths().unwrap(),[path.clone()]);
    let index=root.join("index.json");
    let original=std::fs::read(&index).unwrap();
    std::fs::write(&index,b"unavailable").unwrap();
    queue.cancel_all();
    testkit::settle(&queue);
    assert_eq!(queue.active_count(),0);
    assert!(queue.try_protected_paths().is_err());
    assert!(queue.protection_error().is_some());
    std::fs::write(&index,original).unwrap();
    queue.act(Action::RetryStorage);
    testkit::settle(&queue);
    assert!(queue.try_protected_paths().unwrap().is_empty());
    drop(queue);
    thread.join().unwrap();
}

#[test]
fn an_incomplete_media_list_or_loading_state_blocks_cleanup() {
    let dir=testkit::temporary();
    let (mut owner,_)=runner(&dir.0);
    let queue=Queue{view:owner.view.clone(),..Queue::default()};
    assert!(queue.try_protected_paths().is_err());
    owner.publish(1);
    assert!(queue.try_protected_paths().unwrap().is_empty());
    owner.view.loading.store(true,Ordering::Release);
    assert!(queue.try_protected_paths().is_err());
    owner.view.loading.store(false,Ordering::Release);
    owner.index.jobs.push(row(3,Status::Failed));
    owner.publish(1);
    assert!(queue.try_protected_paths().is_err());
    owner.index.jobs[0].media=vec!["asset.mp4".into()];
    owner.publish(1);
    assert_eq!(queue.try_protected_paths().unwrap(),["asset.mp4"]);
    drop(owner);
    assert!(queue.try_protected_paths().is_err());
}

#[test]
fn catalog_error_survives_later_success_in_summary_and_on_disk() {
    let dir=testkit::temporary();
    let (mut owner,events)=runner(&dir.0);
    owner.index.batch=1;
    owner.pending_completion=true;
    for id in 1..=2 {
        let mut job=row(id,Status::Running);
        let path=dir.0.join(format!("saved-{id}.mkv"));
        std::fs::write(&path,b"fixture").unwrap();
        job.output=Some(path.clone());
        owner.index.jobs.push(job);
        owner.active.insert(id,Worker{progress:Arc::new(Progress::default()),stop:None});
        let clip=Clip{id:format!("finished-{id}"),files:vec![path.to_string_lossy().into_owned()],..Default::default()};
        let result=Ok(RenderedClip{clip,has_recovery_record:true,description_warning:None});
        owner.finish_with(Finished{id,stamp:String::new(),result,elapsed:1.0}, |c| {
            if id==1 {Err(std::io::ErrorKind::PermissionDenied.into())} else {Ok(c)}
        });
        assert!(owner.persist());
        let Event::Edited{catalog_error,result,..}=events.try_recv().unwrap() else {panic!()};
        assert_eq!(catalog_error.is_some(),id==1);
        assert!(result.is_ok() && path.exists());
    }
    owner.publish(1);
    owner.completion();
    assert!(matches!(events.try_recv(),Ok(Event::ExportsDone{succeeded:1,failed:1})));
    let recorded=Index::read_existing(&dir.0.join("index.json")).unwrap();
    assert_eq!(recorded.jobs[0].status,Status::FileOnly);
    assert!(!recorded.jobs[0].error.is_empty());
    assert_eq!(recorded.jobs[1].status,Status::Done);
    let summary=owner.view.current.lock().unwrap().summary();
    assert_eq!(summary.split_whitespace().collect::<Vec<_>>(), ["Готово","·","1","Ошибок","·","1"]);
    assert_ne!(owner.view.shutdown_epoch.load(Ordering::Acquire),0);
}

#[test]
fn older_completion_preserves_newer_outcome_after_reorder_clear_and_restart() {
    for fail_latest in [false,true] {
        let dir=testkit::temporary();
        let (mut owner,events)=runner(&dir.0);
        // Same clip, same stamp, deliberately reversed display order. An id
        // is random and cannot be used to determine which edit is newer.
        for (id,ordinal) in [(1,2),(99,1)] {
            let mut job=row(id,Status::Running);
            job.source_id="shared".into();
            job.ordinal=ordinal;
            owner.index.jobs.push(job);
            owner.active.insert(id,Worker{progress:Arc::new(Progress::default()),stop:None});
        }
        let done=|id| Finished{id,stamp:"same".into(),elapsed:0.,
            result: if fail_latest && id==1 {Err("late revision failed".into())}
                    else {Ok(RenderedClip{clip:Clip::default(),has_recovery_record:false,description_warning:None})}};
        let mut writes=0;
        owner.finish_with(done(1),|c|{writes+=1;Ok(c)});
        assert!(matches!(events.try_recv(),Ok(Event::Edited{superseded:false,..})));
        assert!(owner.index.jobs[1].superseded);
        owner.index.jobs.remove(0);
        assert!(owner.persist());
        owner.index=Index::read_existing(&dir.0.join("index.json")).unwrap();
        assert!(owner.index.jobs[0].superseded);
        owner.finish_with(done(99),|c|{writes+=1;Ok(c)});
        assert!(matches!(events.try_recv(),Ok(Event::Edited{superseded:true,result:Ok(_),..})));
        assert_eq!(owner.index.jobs[0].status,Status::Done);
        assert_eq!(writes, if fail_latest {1}else{2});
    }
}

#[test]
fn startup_reconciles_exact_attempt_only_after_verified_publication() {
    let dir=testkit::temporary();
    let (mut owner,_)=runner(&dir.0);
    let mut clips=vec![];
    for id in 1..=5 {
        let mut job=row(id,Status::Running);
        let path=dir.0.join(format!("same-title-{id}.mp4"));
        std::fs::write(&path,b"verified").unwrap();
        let key=format!("{id:016x}");
        job.publication=(id!=5).then(||key.clone());
        job.output=Some(path.clone());
        job.media=vec!["input".into()];
        let mut clip=Clip{id:key,source:"Редактор".into(),files:vec![path.to_string_lossy().into_owned()],..Default::default()};
        clip.claim_created_file(&path).unwrap();
        match id {
            2=>clip.id="ff1234567890feed".into(),
            3=>std::fs::write(&path,b"replacement").unwrap(),
            4=>clip.source="OBS".into(),
            _=>{}
        }
        owner.index.jobs.push(job);
        clips.push(clip);
    }
    assert!(owner.persist());
    owner.index=Index::read_existing(&dir.0.join("index.json")).unwrap();
    assert!(owner.index.jobs.iter().all(|r|r.status==Status::Interrupted));
    let shared=Arc::new(std::sync::Mutex::new(store::Store{cfg:Default::default(),clips}));
    assert!(owner.view.catalog.set(shared).is_ok());
    owner.reconcile();
    let index=Index::read_existing(&dir.0.join("index.json")).unwrap();
    assert_eq!(index.jobs[0].status,Status::Done);
    assert!(index.jobs[0].media.is_empty());
    assert!(index.jobs[1..].iter().all(|r|r.status==Status::Interrupted && !r.media.is_empty()));
    assert_eq!(std::fs::read(index.jobs[2].output.as_ref().unwrap()).unwrap(),b"replacement");
}

#[test]
fn any_missing_description_disarms_shutdown_even_if_superseded() {
    for first in [1,2] {
        let dir=testkit::temporary();
        let (mut owner,_)=runner(&dir.0);
        for id in 1..=2 {
            let mut r=row(id,Status::Running);
            r.source_id="same".to_string();
            owner.index.jobs.push(r);
            owner.active.insert(id,Worker{progress:Arc::new(Progress::default()),stop:None});
        }
        for id in [first,3-first] {
            let result=Ok(RenderedClip{clip:Clip::default(),has_recovery_record:false,
                description_warning:(id==1).then(||"no sidecar".to_string())});
            owner.finish_with(Finished{id,stamp:String::new(),result,elapsed:0.},Ok);
        }
        assert!(owner.index.jobs.iter().all(|r|r.status==Status::Done));
        assert_ne!(owner.view.shutdown_epoch.load(Ordering::Acquire),0);
    }
}

#[test]
fn restored_text_clears_only_the_matching_completed_jobs_warning(){
    let dir=testkit::temporary();
    let (mut owner,_)=runner(&dir.0);
    let mut clips=vec![];
    for id in 1..=4 {
        let mut job=row(id,Status::Done);
        let path=dir.0.join(format!("title-{id}.mp4"));
        std::fs::write(&path,b"video").unwrap();
        let key=format!("{id:016x}");
        job.publication=Some(key.clone());
        job.output=Some(path.clone());
        job.error=if id==4 {"other warning".into()}else{"Файл TXT не записан. Описание осталось в библиотеке.".into()};
        let mut clip=Clip{id:key,source:"Редактор".into(),files:vec![path.to_string_lossy().into_owned()],
            desc:"description".into(),..Default::default()};
        clip.claim_created_file(&path).unwrap();
        if id!=2 {std::fs::write(path.with_extension("txt"),&clip.desc).unwrap();}
        if id==3 {clip.rest.insert("sidecar_pending".into(),true.into());}
        owner.index.jobs.push(job);
        clips.push(clip);
    }
    let catalog=Arc::new(std::sync::Mutex::new(store::Store{cfg:Default::default(),clips}));
    assert!(owner.view.catalog.set(catalog).is_ok());
    owner.reconcile();
    assert!(owner.index.jobs[0].error.is_empty());
    assert!(owner.index.jobs[1..].iter().all(|row|!row.error.is_empty()));
    assert!(owner.index.jobs.iter().all(|row|row.status==Status::Done));
}

#[test]
fn recovery_does_not_count_only_the_finished_neighbour_as_progress() {
    let mut d=Dashboard{batch:1,limit:1,recovery:true,..Default::default()};
    d.rows.push(Row{record:row(3,Status::Done),progress:None});
    d.rows.push(Row{record:row(4,Status::Interrupted),progress:None});
    for frames in [0,300,450] {
        d.rows[1].record.saved_frames=frames;
        let label=d.summary();
        assert!(label.contains("Выбери способ восстановления") && label.contains("задач 1"));
        assert!(!label.contains('%') && !label.contains('≈'));
    }
}

#[test]
fn caption_summary_tracks_current_frames_even_after_another_clip_finished() {
    use crate::export_progress::Stage;
    let progress=Arc::new(Progress::default());
    let mut d=Dashboard{batch:1,limit:1,..Default::default()};
    d.rows.push(Row{record:row(3,Status::Done),progress:None});
    d.rows.push(Row{record:row(4,Status::Running),progress:Some(progress.clone())});
    progress.begin(Stage::Captions);
    assert!(!d.summary().contains('%'));
    for (frames,percent) in [(0,0),(57,18),(255,80),(315,100)] {
        progress.frames(frames,315);
        let summary=d.summary();
        assert!(summary.contains(&format!("Готовлю субтитры · {percent}%")), "{summary}");
        assert!(!summary.contains("закодировано") && !summary.contains('≈'));
    }
    d.paused=true;
    assert!(!d.summary().contains('%'));
    d.paused=false;
    progress.begin(Stage::Encode);
    progress.fraction(0.5);
    assert!(d.summary().contains("закодировано"));
}

#[test]
fn preparation_does_not_report_an_empty_encode_or_stale_eta() {
    use crate::export_progress::Stage;
    let progress = Arc::new(Progress::default());
    let mut d=Dashboard{batch:1,limit:1,..Default::default()};
    d.rows.push(Row{record:row(4,Status::Running),progress:Some(progress.clone())});
    for stage in [Stage::Analyze,Stage::Captions,Stage::Prepare] {
        progress.begin(stage);
        progress.fraction(1.);
        let summary=d.summary();
        assert!(summary.contains(stage.title()));
        assert!(!summary.contains("закодировано") && !summary.contains('≈'));
    }
    progress.begin(Stage::Encode);
    progress.fraction(0.5);
    assert!(d.summary().contains("закодировано 50%"));
}
