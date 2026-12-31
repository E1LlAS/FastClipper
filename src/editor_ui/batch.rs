//! Batch templates create independent projects. The source rows and the
//! active editor are read only. Committing drafts and queueing are explicit.
mod template;
mod playback;
mod work;
mod ui;
#[cfg(test)]
mod tests;

use super::{Draft,EditorUi,PreparedMedia,SpeechOrigin,SpeechSignal,analysis_scope::VisualMode,
    auto_blur,draft_path,draft_stamp,sequence};
use crate::{edit::{Edit,Preset}, export_queue::Request, store::{self,Clip}, subs, w::{self,Pal,Kind}};
use std::{path::{Path,PathBuf}, sync::{Arc,atomic::{AtomicBool,Ordering}},time::Duration};

#[derive(Clone,Copy,PartialEq,Eq)]
struct Fields {
    aspect:bool,
    resolution:bool,
    layout:bool,
    auto_camera:bool,
    scenes:bool,
    center:bool,
    crop:bool,
    style:bool,
    transcribe:bool,
    banners:bool,
    texts:bool,
    watermark:bool,
    background:bool,
    backdrop:bool,
    masks:bool,
    color:bool,
    audio:bool,
    censor:bool,
    visual:bool,
    format:bool,
    quality:bool,
}

impl Default for Fields {
    fn default() -> Self {
        Self {
            aspect:true,resolution:true,layout:true,auto_camera:false,scenes:false,
            center:true,crop:true,style:true,transcribe:false,banners:true,texts:true,
            watermark:false,background:true,backdrop:true,masks:true,color:true,
            audio:true,censor:false,visual:false,format:true,quality:true,
        }
    }
}

#[derive(Clone)]
struct Settings {
    fields:Fields,
    template:Preset,
    model:usize,
    language:usize,
    per:usize,
    depth:VisualMode,
    sound:crate::censor::Sound,
    logo:Option<String>,
    corner:usize,
    directory:PathBuf,
    gpu:bool,
}

#[derive(Clone)]
struct Input { clip:Clip, draft:Option<Draft> }

struct ResultItem {
    request:Request,
    draft:Draft,
    image:Option<egui::ColorImage>,
    texture:Option<egui::TextureHandle>,
    note:String,
    saved:bool,
    sent:bool,
    ticket:Option<crate::export_queue::Ticket>,
    queue_error:String,
    privacy_review:bool,
}

struct Item {
    input:Input,
    include:bool,
    output:Option<ResultItem>,
    error:String,
    stage:String,
}

enum Message {
    Stage(usize,String),
    Ready(usize,Result<Box<ResultItem>,String>),
    Saved(usize,Result<(),String>),
    End,
}

struct Job {
    rx:crossbeam_channel::Receiver<Message>,
    stop:Arc<AtomicBool>,
    camera:Arc<AtomicBool>,
    saving:bool,
}
impl Job {
    fn cancel(&self) {
        self.stop.store(true,Ordering::Release);
        self.camera.store(false,Ordering::Release);
    }
}
impl Drop for Job {fn drop(&mut self){self.cancel();}}

pub(super) struct Batch {
    list:Vec<Item>,
    templates:Vec<Preset>,
    selected:usize,
    settings:Settings,
    job:Option<Job>,
    report:String,
    inspected:Option<usize>,
    playback:Option<playback::Playback>,
    configured:bool,
}

impl EditorUi {
    pub(crate) fn begin_batch(&mut self,clips:&[Clip]) {
        if clips.is_empty() || self.batch.is_some(){return;}
        if !self.asset_snapshot_ready() {return;}
        self.remember_draft(true);
        let mut templates=self.presets.list.clone();
        if self.clip.is_some() && !self.e.path.is_empty() {
            templates.insert(0,self.e.to_preset(crate::t("Текущий монтаж")));
        }
        if templates.is_empty() {
            let mut sample=Edit::default();
            sample.mode="fill".into();
            templates.push(sample.to_preset(crate::t("Вертикальный · во весь экран")));
            sample.mode="split".into();
            templates.push(sample.to_preset(crate::t("Вебка и игра")));
            sample.mode="wide".into();
            templates.push(sample.to_preset(crate::t("Горизонтальный · 16:9")));
        }
        let cfg=self.store.lock().unwrap();
        let settings=Settings {
            fields:Fields::default(),template:templates[0].clone(),model:self.sub_quality,language:self.sub_lang,
            per:self.sub_per,depth:self.auto_blur.requested_mode(),sound:self.beep_sound,
            logo:None,corner:3,directory:cfg.cfg.edited_root(),gpu:cfg.cfg.gpu_encode,
        };
        self.batch=Some(Batch {
            list:clips.iter().map(|clip|Item{
                input:Input{clip:clip.clone(),draft:self.drafts.get(&clip.id).cloned()},
                include:true,output:None,error:String::new(),stage:String::new()
            }).collect(),
            templates,selected:0,settings,job:None,report:String::new(),inspected:None,playback:None,configured:true,
        });
    }

    pub(crate) fn batch_dialog(&mut self,ctx:&egui::Context,p:&Pal) {
        let Some(mut batch)=self.batch.take() else {return;};
        batch.receive(self);
        if !batch.show(ctx,p,self) {self.batch=Some(batch);}
    }

    pub(super) fn batch_processing(&self) -> bool {
        self.batch.as_ref().is_some_and(|b| b.job.is_some() || b.sending())
    }

    pub(super) fn poll_batch_hidden(&mut self) -> bool {
        let Some(mut batch) = self.batch.take() else { return false; };
        let preparing = batch.job.is_some() && !batch.job.as_ref().is_some_and(|job| job.saving);
        batch.receive(self);
        let decision = !batch.busy() && (preparing || batch.list.iter().any(|row| row.include &&
            (!row.error.is_empty() || row.output.as_ref().is_some_and(|o| !o.queue_error.is_empty() || !o.sent && !o.saved))));
        self.batch = Some(batch);
        decision
    }

    pub(crate) fn stop_batch_preview(&mut self) {
        if let Some(batch) = &mut self.batch { batch.playback = None; }
    }

    pub(crate) fn batch_running(&self)->bool { self.batch.as_ref().is_some_and(Batch::busy) }
}

impl Batch {
    fn sending(&self)->bool {
        self.list.iter().any(|row|row.output.as_ref().is_some_and(|o|o.ticket.is_some()))
    }

    fn busy(&self)->bool {self.job.is_some() || self.sending() || self.playback.is_some()}

    fn clear(&mut self){
        self.report.clear();
        self.inspected=None;
        self.playback=None;
        for item in &mut self.list {
            item.stage.clear();
            item.error.clear();
            item.output=None;
        }
    }

    fn start(&mut self,ctx:&egui::Context) {
        self.clear();
        self.configured=false;
        let inputs=self.list.iter().enumerate().filter(|(_,r)|r.include).map(|(i,r)|(i,r.input.clone())).collect::<Vec<_>>();
        let settings=self.settings.clone();
        let (tx,rx)=crossbeam_channel::unbounded();
        let stop=Arc::new(AtomicBool::new(false));
        let camera=Arc::new(AtomicBool::new(true));
        self.job=Some(Job{rx,stop:stop.clone(),camera:camera.clone(),saving:false});
        let ctx=ctx.clone();
        std::thread::spawn(move || {
            for (i,input) in inputs {
                if stop.load(Ordering::Acquire) {break;}
                let report=|message|{
                    let _=tx.send(Message::Stage(i,message));
                    ctx.request_repaint();
                };
                let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||
                    work::prepare(input,&settings,&stop,&camera,&report)))
                    .unwrap_or_else(|_|Err(crate::t("Сбой при обработке этого клипа. Проверь исходник и параметры шаблона.").into()));
                if stop.load(Ordering::Acquire) {break;}
                if tx.send(Message::Ready(i,result.map(Box::new))).is_err(){return;}
                ctx.request_repaint();
            }
            let _=tx.send(Message::End);
            ctx.request_repaint();
        });
    }

    fn save(&mut self,ctx:&egui::Context){
        let drafts=self.list.iter().enumerate().filter(|(_,r)|r.include)
            .filter_map(|(i,r)|r.output.as_ref().filter(|x|!x.saved).map(|x|(i,x.draft.clone())))
            .collect::<Vec<_>>();
        if drafts.is_empty(){return;}
        let (tx,rx)=crossbeam_channel::unbounded();
        let stop=Arc::new(AtomicBool::new(false));
        self.job=Some(Job{rx,stop:stop.clone(),camera:Arc::new(AtomicBool::new(true)),saving:true});
        let ctx=ctx.clone();
        std::thread::spawn(move || {
            for (i,draft) in drafts {
                if stop.load(Ordering::Acquire) {break;}
                let result=work::save(&draft);
                if tx.send(Message::Saved(i,result)).is_err(){return;}
                ctx.request_repaint();
            }
            let _=tx.send(Message::End);
            ctx.request_repaint();
        });
    }

    fn submit(&mut self,editor:&mut EditorUi) {
        if self.busy(){return;}
        editor.eng.exports.start(editor.eng.tx.clone(), &editor.eng.store);
        self.send_to(&editor.eng.exports);
    }

    fn pending_mask_review(&self) -> bool {
        self.list.iter().any(|r| r.include && r.output.as_ref().is_some_and(|x| !x.sent && x.privacy_review))
    }

    fn send_to(&mut self,queue:&crate::export_queue::Queue) {
        if self.busy(){return;}
        if self.pending_mask_review() {
            self.report=crate::t("Сохрани черновики для проверки масок или сними отметки с этих клипов.").into();
            return;
        }
        let rows=self.list.iter_mut().filter(|r|r.include)
            .filter_map(|r|r.output.as_mut().filter(|x|!x.sent)).collect::<Vec<_>>();
        let n=rows.len();
        if n==0{return;}
        match queue.submit(rows.iter().map(|o|o.request.clone()).collect()) {
            Ok(tickets)=>{
                for (output,ticket) in rows.into_iter().zip(tickets) {
                    output.queue_error.clear();
                    output.ticket=Some(ticket);
                }
                self.report=crate::tf!("Передаю в очередь · {n}. Жду подтверждения записи…");
            }
            Err(error)=>{
                for output in rows {output.queue_error=error.clone();}
                self.report=error;
            }
        }
    }

    fn receive_tickets(&mut self) {
        if !self.sending(){return;}
        let (mut sent,mut failed,mut pending)=(0,0,0);
        for output in self.list.iter_mut().filter(|r|r.include).filter_map(|r|r.output.as_mut()) {
            if let Some(result)=output.ticket.as_ref().and_then(|t|t.poll()) {
                output.ticket=None;
                match result {
                    Ok(())=>output.sent=true,
                    Err(error)=>output.queue_error=error,
                }
            }
            if output.sent {sent+=1;}
            else if output.ticket.is_some(){pending+=1;}
            else if !output.queue_error.is_empty(){failed+=1;}
        }
        self.report=if pending>0 {
            crate::tf!("Передаю · {pending}. В очереди · {sent}. Ошибок · {failed}.")
        } else if failed>0 {
            crate::tf!("В очереди · {sent}. Не добавлено · {failed}. Повтор затронет только непринятые клипы.")
        } else {crate::tf!("Передано в очередь · {sent}. Управление доступно в верхней панели.")};
    }

    fn receive(&mut self,editor:&mut EditorUi) {
        self.receive_tickets();
        let Some(job)=self.job.as_ref() else {return;};
        let mut finished=false;
        loop {
            let event=match job.rx.try_recv() {
                Ok(msg)=>msg, Err(crossbeam_channel::TryRecvError::Empty)=>break,
                Err(crossbeam_channel::TryRecvError::Disconnected)=>{
                    self.report=crate::t("Обработка прервалась. Готовые черновики сохранены.").into();
                    finished=true;
                    break;
                }
            };
            match event {
                Message::Stage(index,stage)=>self.list[index].stage=stage,
                Message::Ready(index,result)=>{
                    let row=&mut self.list[index];
                    row.stage.clear();
                    match result {
                        Ok(data)=>{
                            row.output=Some(*data);
                            self.inspected.get_or_insert(index);
                        }
                        Err(e)=>row.error=e,
                    }
                }
                Message::Saved(index,result)=>{
                    let row=&mut self.list[index];
                    if let Some(output)=row.output.as_mut() {
                        match result {
                            Ok(())=>{
                                let id=output.draft.recording.as_ref().unwrap().id.clone();
                                editor.drafts.insert(id,output.draft.clone());
                                output.saved=true;
                                row.error.clear();
                            }
                            Err(e)=>row.error=e,
                        }
                    }
                }
                Message::End=>{
                    for row in &mut self.list {row.stage.clear();}
                    let ready=self.list.iter().filter(|r|r.output.is_some()).count();
                    let errors=self.list.iter().filter(|r|!r.error.is_empty()).count();
                    self.report=if job.stop.load(Ordering::Acquire) {
                        crate::t("Пакет остановлен. Уже записанные черновики сохранены.").into()
                    } else if job.saving {
                        let n=self.list.iter().filter(|r|r.output.as_ref().is_some_and(|x|x.saved)).count();
                        crate::tf!("Новых черновиков · {n}. Ошибок · {errors}.")
                    } else {
                        crate::tf!("Подготовлено · {ready}. Ошибок · {errors}. Проверь монтаж перед экспортом.")
                    };
                    finished=true;
                    break;
                }
            }
        }
        if finished {self.job=None;}
    }
}

/// Dedicated off-screen test plan. It is intentionally limited to the
/// synthetic fixture and a portable QA output directory.
impl EditorUi {
    pub(crate) fn test_batch_stage(&mut self,step:u8,log:&mut Vec<String>){
        assert!(std::env::var_os("FC_PROFILE_DIR").is_some() && std::env::var_os("FC_TEST_EXPORT_QUEUE").is_some());
        let root=store::app_dir();
        assert!(self.eng.cfg().edited_root().starts_with(&root));
        let many=cfg!(debug_assertions) && std::env::var_os("FC_TEST_BATCH_TEN").is_some();
        let count=if many {10} else {2};
        match step {
            0=>{
                let file=root.join("queue-fixture.mp4").to_string_lossy().to_string();
                let clip=Clip{id:"qa-template-a".into(),src:file.clone(),files:vec![file],
                    title:"Первая встреча в горах".into(),login:"studio".into(),source:"Файл".into(),..Default::default()};
                self.load(&clip).expect("Queue QA source");
                self.cam_job=None;
                self.e.mode="frame".into();
                if many { self.e.look.bright=8; }
                self.export();
            }
            1=>{
                self.export_check=None;
                if many {
                    let library=self.store.lock().unwrap().clips.clone();
                    assert_eq!(library.len(),count);
                    assert!(library.iter().all(|c|c.id.starts_with("qa-template-") && Path::new(&c.src).canonicalize().unwrap().starts_with(root.canonicalize().unwrap())));
                    assert_eq!(library.iter().map(|c|c.src.as_str()).collect::<std::collections::BTreeSet<_>>().len(),count);
                    self.begin_batch(&library);
                    return;
                }
                let first=self.clip.clone().unwrap();
                let mut second=first.clone();
                second.title="Второй клип с длинным названием для проверки интерфейса и переноса строк".into();
                second.id="qa-template-b".into();
                self.begin_batch(&[first,second]);
            }
            2=>self.batch.as_mut().unwrap().start(&self.ctx),
            3=>{
                let batch=self.batch.as_mut().unwrap();
                log.push(batch.report.clone());
                assert_eq!(batch.list.iter().filter(|r|r.output.as_ref().is_some_and(|o|o.texture.is_some() || o.image.is_some())).count(),count);
                batch.save(&self.ctx);
            }
            4=>{
                let mut batch=self.batch.take().unwrap();
                log.push(batch.report.clone());
                assert!(batch.list.iter().all(|r|r.output.as_ref().is_some_and(|o|o.saved)));
                self.eng.exports.pause_all(true);
                batch.submit(self);
                assert!(batch.sending());
                assert!(batch.list.iter().all(|r|r.output.as_ref().is_some_and(|o|!o.sent)));
                for output in batch.list.iter_mut().filter_map(|r|r.output.as_mut()) {
                    self.pending_exports.push((output.request.clip.id.clone(),output.request.stamp.clone(),output.ticket.take().unwrap()));
                }
                log.push(batch.report);
            }
            5=>{
                assert_eq!(self.eng.exports.active_count(),count);
                self.eng.exports.pause_all(false);
                self.e.look.bright=19;
                self.remember_draft(true);
            }
            6=>{
                log.push(self.eng.exports.summary());
                assert!(self.e.look.bright==19 && self.has_draft("qa-template-a"));
                assert!(self.recording_drafts().count()>=count);
                if many {
                    let sources=self.recording_drafts().map(|c|Path::new(&c.src).canonicalize().unwrap()).collect::<std::collections::BTreeSet<_>>();
                    assert_eq!(sources.len(),count);
                    for id in 'b'..='j' { assert!(!self.has_draft(&format!("qa-template-{id}"))); }
                    log.push("10 разных исходников, 10 черновиков. Продолжение монтажа сохранено.".into());
                } else {
                    log.push("Монтаж и оба черновика сохранены.".into());
                }
            }
            _=>{}
        }
    }
}
