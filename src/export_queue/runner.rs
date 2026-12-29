use super::*;
use crate::engine::{Notice, RenderedClip};
use sha2::{Digest,Sha256};
use std::collections::{HashMap, HashSet};
use std::time::{Duration,Instant};

#[derive(Serialize,Deserialize,Default)]
struct Index {
    jobs: Vec<Record>,
    history: forecast::History,
    batch: u64,
    paused: bool,
    #[serde(default)]
    rejected:usize,
    #[serde(skip)]
    disk_digest:Option<[u8;32]>,
}

impl Record {
    // The immutable request omits fingerprints for missing assets. Bind any
    // resumable render to the versions the user subsequently approved as well.
    fn fragments_key(&self, request: [u8; 32]) -> [u8; 32] {
        if self.approved.is_empty() { return request; }
        let mut hash = Sha256::new();
        hash.update(request);
        for item in &self.approved {
            let key = item.cache_key();
            hash.update((key.len() as u64).to_le_bytes());
            hash.update(key.as_bytes());
        }
        hash.finalize().into()
    }
}

impl Index {
    fn next_ordinal(&self) -> Result<u64,String> {
        self.jobs.iter().map(|r| r.ordinal).max().unwrap_or(0).checked_add(1)
            .ok_or_else(|| crate::t("Не удалось создать номер задания.").into())
    }

    /// Keep a durable tombstone on obsolete tasks, even if the user clears
    /// the completed row or resumes an older interrupted export later.
    fn finish_revision(&mut self, slot: usize) {
        let r = &self.jobs[slot];
        let (source, order) = (r.source_id.clone(), r.ordinal);
        for older in &mut self.jobs {
            if older.ordinal < order && older.source_id == source {
                older.superseded = true;
            }
        }
    }

    fn open(path:&Path) -> Result<Self,String> {
        if matches!(path.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound) {
            return Ok(Self::default());
        }
        Self::read_existing(path)
    }

    fn read_existing(path:&Path)->Result<Self,String> {
        // The coordinator owns the unread guard and can safely reload. The
        // generic user data loader permanently prevents writes after an error.
        if !path.symlink_metadata().is_ok_and(|m|m.file_type().is_file()){
            return Err(crate::t("Журнал очереди недоступен. Проверь папку профиля и повтори чтение.").into());
        }
        let bytes=std::fs::read(path).map_err(|e|store::disk_hint(&e))?;
        let mut data:Self=serde_json::from_slice(&bytes)
            .map_err(|_|crate::t("Не удалось прочитать очередь. Исходный журнал сохранён. Проверь папку профиля и повтори чтение."))?;
        data.disk_digest=Some(Sha256::digest(&bytes).into());
        let mut ids=HashSet::new();
        // Pre-release indices did not store insertion order. Do not rank
        // old rows above any job submitted by the current version.
        let mut legacy_order = 0u64;
        for row in &mut data.jobs {
            if row.ordinal == 0 {
                legacy_order += 1;
                row.ordinal = legacy_order;
            }
            if !ids.insert(row.id) || !row.forecast.valid() {
                return Err(crate::t("Повреждён индекс очереди. Исходный файл оставлен без изменений.").into());
            }
            // Older versions kept uncommitted attempt paths in these states.
            if matches!(row.status, Status::Failed | Status::Paused | Status::Waiting) {
                row.release_attempt();
            }
            if row.status==Status::Cancelling {
                row.status=Status::Cancelled;
            } else if row.status.running() {
                row.status=Status::Interrupted;
                row.error=if row.output.as_ref().is_some_and(|p|p.is_file()) {
                    crate::t("По пути результата уже есть файл. Проверь «Готовые» перед повтором. Существующий файл не будет заменён.").into()
                } else {String::new()};
            }
        }
        Ok(data)
    }

    fn write(&mut self,path:&Path)->Result<(),String> {
        // A removable profile may briefly disappear or return on the same
        // drive letter with another queue. Never replace an unfamiliar index.
        let current=match path.symlink_metadata() {
            Ok(meta) if meta.file_type().is_file()=>{
                let bytes=std::fs::read(path).map_err(|e|store::disk_hint(&e))?;
                Some(<[u8;32]>::from(Sha256::digest(bytes)))
            }
            Err(e) if e.kind()==std::io::ErrorKind::NotFound=>None,
            _=>return Err(crate::t("Проверь доступ к журналу очереди.").into()),
        };
        if current!=self.disk_digest {
            return Err(crate::t("Журнал изменился или диск отключён. Верни исходный журнал и повтори сохранение.").into());
        }
        // Same deterministic serialization as store::write_json. Compute the
        // next guard before replacement, so a failed read-back cannot turn a
        // successful commit into a rejected submission.
        let bytes=serde_json::to_vec_pretty(&self).map_err(|_|crate::t("Не удалось сохранить параметры очереди."))?;
        let digest=Sha256::digest(bytes);
        store::write_json(path,self).map_err(|e|store::disk_hint(&e))?;
        self.disk_digest=Some(digest.into());
        Ok(())
    }

    fn has_active(&self) -> bool { self.jobs.iter().any(|r|r.status.live()) }
    fn recovery(&self) -> bool { self.jobs.iter().any(|r|r.status==Status::Interrupted) }

    fn begin_batch(&mut self) {
        if !self.has_active() {
            self.batch=self.batch.wrapping_add(1);
            self.rejected=0;
        }
    }

    fn shift(&mut self, id:u64, up:bool) {
        let Some(i)=self.jobs.iter().position(|r|r.id==id && r.status==Status::Waiting) else {return;};
        let j=if up { (0..i).rev().find(|&j|self.jobs[j].status==Status::Waiting) }
            else { (i+1..self.jobs.len()).find(|&j|self.jobs[j].status==Status::Waiting) };
        if let Some(j)=j {self.jobs.swap(i,j);}
    }
}

struct Finished {
    id:u64, stamp:String,
    result:Result<RenderedClip,String>,
    elapsed:f64,
}

#[derive(Clone,Copy,PartialEq,Eq)]
enum Stop { Pause, Defer, Cancel }

struct Worker { progress:Arc<Progress>, stop:Option<Stop> }

struct Runner {
    root:PathBuf,
    index:Index,
    active:HashMap<u64,Worker>,
    events:Sender<Event>,
    finished:Sender<Finished>,
    view:Arc<View>,
    cleanup:Vec<PathBuf>,
    warning:String,
    unread:bool,
    directory_unavailable:bool,
    pending_completion:bool,
}

impl Drop for Runner {
    fn drop(&mut self) {self.view.published.store(false,Ordering::Release);}
}

impl Runner {
    fn notice(&self,message:String) { let _=self.events.send(Event::Notice(Notice::Error(message))); }

    fn publish(&self,limit:usize) {
        let rows=self.index.jobs.iter().map(|record|Row {
            record:record.clone(),
            progress:self.active.get(&record.id).map(|w|w.progress.clone())
        }).collect();
        let dashboard=Dashboard {
            rows,batch:self.index.batch,paused:self.index.paused,limit,history:self.index.history.clone(),
            warning:self.warning.clone(),recovery:self.index.recovery(),unread:self.unread,rejected:self.index.rejected,
            complete_media:!self.index.jobs.iter().any(|r|r.status.protects_media() &&
                r.media.first().is_none_or(|path|path.trim().is_empty())),
        };
        let mut current=self.view.current.lock().unwrap();
        *current=Arc::new(dashboard);
        self.view.published.store(true,Ordering::Release);
    }

    fn persist(&mut self)->bool {
        if self.unread {return false;}
        if let Err(e)=self.index.write(&self.root.join("index.json")) {
            let error=crate::tf!("Не удалось записать очередь. Новые задачи остановлены до сохранения. {e}");
            if error!=self.warning { self.notice(error.clone()); }
            self.warning=error;
            self.view.disarm();
            return false;
        }
        self.warning.clear();
        // Keep the last recoverable copy until the change to the index is durable.
        for folder in self.cleanup.drain(..) {fragments::clean(&folder);}
        true
    }

    /// A shutdown after the catalogue commit can leave a Running record on
    /// disk. Recovery may finish it only when the exact attempt and the actual
    /// file identity agree. Do not mark a user's replacement file as ours.
    fn reconcile(&mut self) {
        if self.unread {return;}
        for row in &self.index.jobs {
            if matches!(row.status,Status::Interrupted | Status::Cancelled) {
                let _=staging::recover(&self.root,row);
            }
        }
        let candidates: Vec<_> = self.index.jobs.iter().enumerate().filter_map(|(slot,r)| {
            let retry_txt=r.status==Status::Done && (r.error.starts_with("Файл TXT не записан.") ||
                r.error.starts_with("Видео добавлено, но файл TXT не записан."));
            if !retry_txt && !matches!(r.status,Status::FileOnly | Status::Interrupted | Status::Cancelled) {
                return None;
            }
            Some((slot,r.output.as_deref()?,r.publication.as_deref()?))
        }).collect();
        if candidates.is_empty() {return;}
        let Some(catalog) = self.view.catalog.get() else { return };
        let Ok(store) = catalog.lock() else { return };
        let wanted: HashSet<_> = candidates.iter().map(|(_,_,id)| *id).collect();
        let published: HashMap<_,_> = store.clips.iter()
            .filter(|c| c.edited() && wanted.contains(c.id.as_str()))
            .map(|c|(c.id.clone(),c.clone())).collect();
        drop(store);
        let mut done = Vec::new();
        for (slot,file,id) in candidates {
            let path=store::path_key(file);
            if published.get(id).is_some_and(|c|
                c.files.first().is_some_and(|p|store::path_key(Path::new(p))==path)
                && c.owned_media().iter().any(|m|store::path_key(Path::new(&m.path))==path
                    && m.still_owned().unwrap_or(false))) {
                let warning=published.get(id).is_some_and(|c|c.sidecar_pending()
                    || (!c.desc.is_empty() && !file.with_extension("txt").is_file()));
                if self.index.jobs[slot].status!=Status::Done || !warning {
                    done.push((slot,warning));
                }
            }
        }
        if done.is_empty() {return;}
        for (slot,warning) in done {
            if self.index.jobs[slot].status==Status::Done {
                self.index.jobs[slot].error.clear();
                continue;
            }
            self.index.finish_revision(slot);
            let row=&mut self.index.jobs[slot];
            row.status=Status::Done;
            if warning {
                self.view.disarm();
                row.error=crate::t("Видео добавлено, но файл TXT не записан. Описание осталось в библиотеке.").into();
            }else{row.error.clear();}
            row.media.clear();
            self.cleanup.push(row.folder(&self.root));
        }
        self.persist();
    }

    fn reload(&mut self) {
        // A missing file after a failed read is not proof of an empty queue.
        let path=self.root.join("index.json");
        let result=if self.directory_unavailable {
            std::fs::create_dir_all(&self.root).map_err(|e|store::disk_hint(&e)).and_then(|_|{
                self.directory_unavailable=false;
                Index::open(&path)
            })
        } else {Index::read_existing(&path)};
        match result {
            Ok(data)=>{
                self.index=data;
                self.pending_completion=self.index.has_active();
                self.unread=false;
                self.warning.clear();
                self.reconcile();
            }
            Err(e)=>{self.warning=e;self.notice(self.warning.clone());}
        }
    }

    fn add(&mut self,id:u64,req:Request) -> Result<(),String> {
        let forecast=forecast::Spec::from(&req);
        if !forecast.valid() { return Err(crate::t("Не удалось определить длительность или размер видео.").into()); }
        if self.index.jobs.iter().any(|r|r.id==id) {return Err(crate::t("Такая задача уже есть в очереди.").into());}
        let mut record=Record {
            id, ordinal:self.index.next_ordinal()?, superseded:false, publication:None,
            batch:self.index.batch, title:req.title(), source_id:req.clip.id.clone(),
            media:req.media(), forecast, saved_frames:0, single_pass:false,
            status:Status::Waiting,error:String::new(),output:None,
            project:None,approved:vec![],review:None,missing:vec![],
        };
        let folder=record.folder(&self.root);
        std::fs::create_dir(&folder).map_err(|e|store::disk_hint(&e))?;
        match render::Stored::write(req,&folder) {
            Ok((digest,missing))=>{record.project=Some(digest);record.missing=missing;}
            Err(err)=>{
                fragments::clean(&folder);
                return Err(err);
            }
        }
        self.index.jobs.push(record);
        Ok(())
    }

    fn submit(&mut self,jobs:Vec<Submission>) {
        if self.unread || !self.warning.is_empty() {
            self.view.disarm();
            for job in jobs {let _=job.reply.send(Err(self.warning.clone()));}
            return;
        }
        let before=self.index.jobs.len();
        let previous=(self.index.batch,self.index.rejected);
        self.index.begin_batch();
        let mut staged=vec![];
        for Submission{id,request,reply} in jobs {
            match self.add(id,request) {
                Ok(())=>staged.push(reply),
                Err(error)=>{
                    self.view.disarm();
                    self.index.rejected=self.index.rejected.saturating_add(1);
                    let _=reply.send(Err(error));
                }
            }
        }
        // Commit the accepted subset in one atomic index replacement.
        // Never start unacknowledged jobs on a later save. Keep their folders
        // until rollback has been made durable.
        if !self.persist() {
            for row in self.index.jobs.drain(before..) {self.cleanup.push(row.folder(&self.root));}
            if self.index.has_active() {
                self.index.rejected=self.index.rejected.saturating_add(staged.len());
            } else {
                (self.index.batch,self.index.rejected)=previous;
            }
            for reply in staged {let _=reply.send(Err(self.warning.clone()));}
            return;
        }
        self.pending_completion=true;
        // Make the accepted jobs visible before the UI consumes receipts.
        let limit=self.view.current.lock().unwrap().limit;
        self.publish(limit);
        for reply in staged {let _=reply.send(Ok(()));}
    }

    fn media_review(&mut self,id:u64,accept:bool) {
        let Some(row)=self.index.jobs.iter_mut().find(|r|r.id==id && r.status==Status::Failed &&
            !r.missing.is_empty()) else {return;};
        if accept {
            let Some(assets)=row.review.take() else {return;};
            if assets.len()!=row.missing.len() || !assets.iter().all(|asset|asset.still_owned().unwrap_or(false)) {
                row.error=crate::t("Медиа изменились. Проверь файлы ещё раз.").into();
                return;
            }
            if row.approved != assets {
                row.saved_frames = 0;
            }
            row.approved=assets;
            self.action(Action::Continue(id));
        } else {
            let collected=row.missing.iter().map(|path|store::OwnedMedia::inspect(Path::new(path)))
                .collect::<Result<Vec<_>,_>>();
            row.review=collected.ok();
            row.error=if row.review.is_some() {
                crate::t("Файлы найдены. Проверь пути и подтверди, что для этого проекта нужны именно эти файлы.").into()
            } else {crate::t("Не все файлы доступны. Подключи диск и проверь пути.").into()};
        }
    }

    fn stop(&mut self,id:u64,reason:Stop) {
        let Some(row)=self.index.jobs.iter_mut().find(|r|r.id==id) else {return;};
        if let Some(worker)=self.active.get_mut(&id) {
            if worker.stop==Some(Stop::Cancel) {return;}
            if worker.stop==Some(Stop::Pause) && reason==Stop::Defer {return;}
            worker.progress.cancel();
            if !worker.progress.cancelled() {return;} // commit has already started
            worker.stop=Some(reason);
            row.status=if reason==Stop::Cancel {Status::Cancelling} else {Status::Pausing};
        } else if row.status.live() {
            match reason {
                Stop::Pause if row.status==Status::Waiting=>row.status=Status::Paused,
                Stop::Cancel=>{
                    row.status=Status::Cancelled;
                    row.error.clear();
                    self.cleanup.push(row.folder(&self.root));
                    row.media.clear();
                }
                _=>{}
            }
        }
    }

    fn action(&mut self,action:Action) {
        match action {
            Action::RetryStorage=>{},
            Action::ReviewMedia(id)=>self.media_review(id,false),
            Action::AcceptMedia(id)=>self.media_review(id,true),
            Action::PauseAll(pause)=>{
                self.index.paused=pause;
                if pause {
                    for id in self.active.keys().copied().collect::<Vec<_>>() {self.stop(id,Stop::Defer);}
                }
            }
            Action::CancelAll=>{
                for id in self.index.jobs.iter().filter(|r|r.status.live()).map(|r|r.id).collect::<Vec<_>>() {
                    self.stop(id,Stop::Cancel);
                }
                self.index.paused=false;
                self.pending_completion=false;
            }
            Action::Cancel(id)=>self.stop(id,Stop::Cancel),
            Action::Pause(id)=>self.stop(id,Stop::Pause),
            Action::Move(id,up)=>self.index.shift(id,up),
            Action::Continue(id)|Action::Restart(id)=>{
                if let Some(slot)=self.index.jobs.iter().position(|r|r.id==id &&
                        matches!(r.status,Status::Paused|Status::Interrupted|Status::Failed)) {
                    if let Err(e)=staging::recover(&self.root,&self.index.jobs[slot]) {
                        self.notice(crate::tf!("Не удалось освободить временный файл. {} Повтори запуск после закрытия файла.",store::disk_hint(&e)));
                        return;
                    }
                    self.index.begin_batch();
                    let row=&mut self.index.jobs[slot];
                    if matches!(action,Action::Restart(_)) {
                        // Explicit restart is one pass, so an unsupported frame
                        // layout can never enter a loop of segmented retries.
                        row.single_pass=true;
                        row.saved_frames=0;
                    }
                    row.batch=self.index.batch;
                    row.status=Status::Waiting;
                    row.error.clear();
                    row.release_attempt();
                    row.review=None;
                    self.pending_completion=true;
                }
            }
            Action::Remove(_) | Action::Clear=>{
                self.index.jobs.retain(|row|{
                    let remove=match action {
                        Action::Remove(id)=>row.id==id && row.status.removable(),
                        Action::Clear=>matches!(row.status,Status::Done|Status::Cancelled),
                        _=>false,
                    };
                    if remove {self.cleanup.push(row.folder(&self.root));}
                    !remove
                });
            }
        }
    }

    fn destination(&self,request:&Request)->Result<PathBuf,String> {
        let clip=&request.clip;
        let first=clip.files.first().unwrap_or(&request.edit.path);
        let stem=Path::new(first).file_stem().map(|s|s.to_string_lossy().replace("_9x16","")).unwrap_or_else(||"clip".into());
        let reserved=self.index.jobs.iter().filter(|r|r.status.running()).filter_map(|r|r.output.as_ref())
            .map(|p|store::path_key(&p.with_extension("txt"))).collect::<HashSet<_>>();
        store::new_edit_path_reserved(&request.directory,&clip.login,&stem,request.edit.output.format,request.aspect_suffix(),|path|{
            reserved.contains(&store::path_key(&path.with_extension("txt")))
        })
    }

    fn dispatch(&mut self,slot:usize) -> Result<(),String> {
        let row=&self.index.jobs[slot];
        let folder=row.folder(&self.root);
        let id=row.id;
        let (stored,digest)=render::Stored::load(&folder,row)?;
        if stored.request.clip.id!=row.source_id || stored.request.edit.output.format!=row.forecast.format ||
            (stored.request.edit.out_dur()-row.forecast.duration).abs()>1e-5 {
            return Err(crate::t("Проект задачи отличается от записи в очереди. Открой сохранённый черновик.").into());
        }
        let out=self.destination(&stored.request)?;
        let estimate=self.index.history.estimate(&row.forecast);
        let mut workspace = row.resumable().then(|| {
            fragments::Workspace::new(folder.clone(), id, row.fragments_key(digest))
        });
        self.index.jobs[slot].project=Some(digest);
        let publication_id=format!("{:016x}",rand::random::<u64>());
        self.index.jobs[slot].publication=Some(publication_id.clone());
        self.index.jobs[slot].status=Status::Running;
        self.index.jobs[slot].output=Some(out.clone());
        if !self.persist() {
            self.index.jobs[slot].status=Status::Waiting;
            self.index.jobs[slot].release_attempt();
            return Ok(());
        }
        let progress=Arc::new(Progress::default());
        let p=progress.clone();
        let tx=self.finished.clone();
        let events=self.events.clone();
        std::thread::Builder::new().name("fc-export".into()).spawn(move || {
            let start=Instant::now();
            let job=staging::Attempt{folder:&folder,publication:&publication_id};
            let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||
                stored.execute(&out,job,workspace.as_mut(),estimate,&p,&events)))
                .unwrap_or_else(|_|Err(crate::t("Сбой при сборке клипа. Проверь последнюю правку и повтори.").into()));
            let _=job.retire(&out);
            let fresh=workspace.as_ref().is_none_or(|w|w.recovered==0);
            drop(workspace); // Release fragment read guards before the coordinator cleans up.
            let _=tx.send(Finished{id,stamp:stored.request.stamp,result,elapsed:if fresh {start.elapsed().as_secs_f64()} else {0.}});
        }).map_err(|_|crate::t("Не удалось запустить обработку. Освободи ресурсы и повтори.").to_string())?;
        self.active.insert(id,Worker{progress,stop:None});
        Ok(())
    }

    fn schedule(&mut self,limit:usize) {
        if !self.warning.is_empty() || self.index.recovery() || self.index.paused {return;}
        // A positive concurrency limit only throttles new starts. Zero is
        // the explicit "pause exports during games" policy.
        if limit==0 {
            for id in self.index.jobs.iter().filter(|r|r.status==Status::Running).map(|r|r.id).collect::<Vec<_>>() {
                self.stop(id,Stop::Defer);
            }
            return;
        }
        while self.active.len()<limit {
            let Some(slot)=self.index.jobs.iter().position(|r|r.status==Status::Waiting) else {break;};
            if let Err(error)=self.dispatch(slot) {
                self.view.disarm();
                self.index.finish_revision(slot);
                let row=&mut self.index.jobs[slot];
                row.status=Status::Failed;
                row.release_attempt();
                row.error=error.clone();
                let _=self.events.send(Event::Edited{job_id:row.id,superseded:row.superseded,source_id:row.source_id.clone(),stamp:String::new(),result:Err(error),catalog_error:None});
                if !self.persist() {break;}
            }
            if !self.warning.is_empty() {break;}
        }
    }

    fn finish(&mut self,done:Finished) {
        let view=self.view.clone();
        self.finish_with(done,|clip| {
            let Some(store)=view.catalog.get() else {
                // In isolated renderer tests there is intentionally no host.
                #[cfg(test)]
                return Ok(clip);
                #[cfg(not(test))]
                return Err(std::io::Error::other(crate::t("Библиотека недоступна")));
            };
            crate::store::publish_render(store, clip)
        });
    }

    fn finish_with(&mut self, done:Finished, publish:impl FnOnce(Clip)->std::io::Result<Clip>) {
        let Some(worker)=self.active.remove(&done.id) else {return;};
        let Some(slot)=self.index.jobs.iter().position(|r|r.id==done.id) else {return;};
        if done.result.is_ok() || !worker.progress.cancelled() {
            self.index.finish_revision(slot);
        }
        let row=&mut self.index.jobs[slot];
        row.saved_frames=worker.progress.saved_frames();
        let mut result=done.result;
        let mut catalog_error=None;
        if result.is_err() {
            row.release_attempt();
        }
        if let Ok(artifact)=&mut result {
            if artifact.description_warning.is_some() {self.view.disarm();}
            // The output and recovery receipt already exist. A failed
            // catalogue write never causes a second encode or a false success.
            match publish(artifact.clip.clone()) {
                Ok(clip) => {
                    if let Some(file)=clip.files.first(){crate::logo::job_scenes::screening(Path::new(file));}
                    artifact.clip=clip;
                    row.status=Status::Done;
                    row.error=artifact.description_warning.as_ref().map(|message|
                        crate::tf!("Файл TXT не записан. Описание осталось в библиотеке. {message}")).unwrap_or_default();
                }
                Err(error) => {
                    self.view.disarm();
                    row.status=Status::FileOnly;
                    let repair=if artifact.has_recovery_record {
                        crate::t("При следующем запуске приложение попробует добавить клип в библиотеку.")
                    } else {
                        crate::t("Добавь файл из папки с результатом.")
                    };
                    row.error=format!("{repair} {}",store::disk_hint(&error));
                    catalog_error=Some(error);
                }
            }
            if let Some(output)=row.output.as_ref() && let Ok(meta)=output.metadata() {
                self.index.history.remember(&row.forecast,worker.progress.snapshot().encoder,done.elapsed,meta.len());
            }
            self.cleanup.push(row.folder(&self.root));
            row.media.clear();
        } else if worker.progress.cancelled() {
            match worker.stop {
                Some(Stop::Defer)=>{row.status=Status::Waiting;return;}
                Some(Stop::Pause)=>{row.status=Status::Paused;return;}
                _=>{
                    row.status=Status::Cancelled;
                    row.error.clear();
                    self.cleanup.push(row.folder(&self.root));
                    row.media.clear();
                    result=Err("остановлено".into());
                }
            }
        } else if let Err(error)=&result {
            self.view.disarm();
            row.status=Status::Failed;
            row.error=error.clone();
        }
        crate::diagnostics::record(format_args!("Очередь экспорта | {}",row.status.title()));
        let _=self.events.send(Event::Edited {job_id:row.id,superseded:row.superseded,source_id:row.source_id.clone(),stamp:done.stamp,result,catalog_error});
    }

    fn completion(&mut self) {
        if !self.pending_completion || self.index.has_active() || !self.warning.is_empty() {return;}
        self.pending_completion=false;
        let mut succeeded=0;
        let mut failed=self.index.rejected;
        for row in self.index.jobs.iter().filter(|r|r.batch==self.index.batch) {
            match row.status {
                Status::Done=>succeeded+=1,
                Status::Failed|Status::FileOnly=>failed=failed.saturating_add(1),
                _=>{}
            }
        }
        if succeeded>0 || failed>0 {let _=self.events.send(Event::ExportsDone{succeeded,failed});}
    }
}

pub(super) fn run(root:PathBuf,events:Sender<Event>,rx:Receiver<Command>,view:Arc<View>) {
    run_with_limit(root,events,rx,view,crate::performance::export_limit);
}

pub(super) fn run_with_limit(root:PathBuf,events:Sender<Event>,rx:Receiver<Command>,view:Arc<View>,capacity:impl Fn()->usize) {
    let (finished,done)=crossbeam_channel::unbounded();
    let directory=std::fs::create_dir_all(&root).map_err(|e|store::disk_hint(&e));
    let directory_unavailable=directory.is_err();
    let loaded=directory.and_then(|_|Index::open(&root.join("index.json")));
    let (index,warning)=match loaded {Ok(data)=>(data,String::new()),Err(e)=>(Index::default(),e)};
    let mut runner=Runner {
        pending_completion:index.has_active(),root,index,active:HashMap::new(),events,finished,
        view,cleanup:vec![],unread:!warning.is_empty(),directory_unavailable,warning,
    };
    if runner.unread {runner.notice(runner.warning.clone());}
    runner.reconcile();
    let mut limit=capacity().min(8);
    runner.schedule(limit);
    runner.publish(limit);
    runner.view.loading.store(false,Ordering::Release);
    loop {
        let delay=if runner.index.has_active() {Duration::from_millis(450)} else {Duration::from_secs(60)};
        let mut command=false;
        crossbeam_channel::select! {
            recv(rx)->message=> {
                let Ok(message)=message else {
                    // The durable state remains Running for the recovery prompt
                    // if the host exits before a worker can finish.
                    for active in runner.active.values(){active.progress.cancel();}
                    break;
                };
                command=true;
                match message {
                    Command::Submit(requests)=>{
                        let ids=requests.iter().map(|r|r.id).collect::<Vec<_>>();
                        runner.submit(requests);
                        let mut incoming=runner.view.incoming.lock().unwrap();
                        for id in ids {incoming.remove(&id);}
                    }
                    Command::Control(Action::RetryStorage) if runner.unread=>runner.reload(),
                    Command::Control(_) if runner.unread=>runner.notice(runner.warning.clone()),
                    Command::Control(action)=>{runner.action(action);runner.persist();}
                }
            },
            recv(done)->message=>{
                if let Ok(done)=message {
                    runner.finish(done);
                    runner.persist();
                }
            },
            default(delay)=>{
                if limit==capacity().min(8) {continue;}
            }
        }
        limit=capacity().min(8);
        runner.schedule(limit);
        runner.publish(limit);
        if command {runner.view.pending.fetch_sub(1,Ordering::AcqRel);}
        // The UI's shutdown guard must see the final published dashboard.
        runner.completion();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    mod durability;
    #[test]
    fn crash_recovery_matches_the_actual_streamer_subdirectory() {
        let temp=testkit::temporary();
        let root=&temp.0;
        let mut job=row(17,Status::Interrupted);
        let mut request=testkit::request(root,"sample");
        request.clip.login="studio".to_owned();
        job.source_id=request.clip.id.clone();
        let folder=job.folder(root);
        std::fs::create_dir(&folder).unwrap();
        let output=store::new_edit_path(&request.directory,&request.clip.login,"test",store::ExportFormat::Mp4).unwrap();
        assert_ne!(output.parent(),Some(request.directory.as_path()));
        let (digest,missing)=render::Stored::write(request,&folder).unwrap();
        let (pending,handle)=store::PendingFile::create(&output,"mp4").unwrap();
        let publication="cafed00d1234beef";
        staging::Attempt{folder:&folder,publication}.track(&pending,&handle).unwrap();
        drop(handle);
        job.project=Some(digest);
        job.publication=Some(publication.to_owned());
        job.missing=missing;
        job.output=Some(root.join("other.mp4"));
        staging::recover(root,&job).unwrap();
        assert!(pending.path().is_file());
        job.output=Some(output);
        #[cfg(windows)] {
            let writer=std::fs::OpenOptions::new().write(true).open(pending.path()).unwrap();
            assert!(staging::recover(root,&job).is_err());
            assert!(pending.path().is_file());
            drop(writer);
        }
        staging::recover(root,&job).unwrap();
        assert!(!pending.path().exists());
        assert!(folder.join("request.json").is_file());
    }
    fn row(id:u64,status:Status)->Record{
        Record{id,ordinal:id+1,superseded:false,publication:None,batch:1,title:format!("Тест {id}"),source_id:id.to_string(),status,error:String::new(),
            output:None,media:vec![],saved_frames:0,single_pass:false,
            project:None,approved:vec![],review:None,missing:vec![],
            forecast:forecast::Spec{duration:15.,size:(320,240),source_size:(320,240),quality:Quality::Standard,
                format:ExportFormat::Mkv,encoder:"CPU".into(),hardware:"QA".into(),sharp:false,audio:false,complex:false,segmented:false,intermediate:0}}
    }

    #[test]
    fn only_waiting_jobs_can_change_order() {
        let mut q=Index::default();
        q.jobs=vec![row(0,Status::Running),row(1,Status::Waiting),row(2,Status::Done),row(3,Status::Waiting)];
        q.shift(1,false);
        q.shift(0,false);
        assert_eq!(q.jobs.iter().map(|r|r.id).collect::<Vec<_>>(),[0,3,2,1]);
        q.shift(1,true);
        assert_eq!(q.jobs.iter().map(|r|r.id).collect::<Vec<_>>(),[0,1,2,3]);
    }

    #[test]
    fn restart_holds_waiting_jobs_until_interrupted_job_is_resolved() {
        let dir=std::env::temp_dir().join(format!("fc-index-{:016x}",rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let path=dir.join("index.json");
        for count in [1,10,50,100] {
            let mut index=Index::default();
            index.jobs=(0..count).map(|id|row(id,if id==0 {Status::Running}else{Status::Waiting})).collect();
            store::write_json(&path,&index).unwrap();
            let recovered=Index::open(&path).unwrap();
            assert!(recovered.recovery());
            assert_eq!(recovered.jobs.len(),count as usize);
            assert_eq!(recovered.jobs[0].status,Status::Interrupted);
            assert!(recovered.jobs[1..].iter().all(|r|r.status==Status::Waiting));
        }
        std::fs::write(&path,b"{").unwrap();
        assert!(Index::open(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(),b"{");
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }
}
