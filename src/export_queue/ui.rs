use super::*;
use super::forecast::{clock,size};
use crate::{ff, w::{self, Kind, Pal}};
use egui::{Context,Ui,RichText};
use std::time::{Duration,Instant};

const RESOLUTIONS:[Resolution;5]=[
    Resolution::Project, Resolution::Hd, Resolution::FullHd, Resolution::Qhd, Resolution::Uhd,
];
const QUALITIES:[Quality;3]=[Quality::Small,Quality::Standard,Quality::High];

pub(crate) fn option_fields(ui:&mut Ui,p:&Pal, options:&mut Options) {
    let mut format=ExportFormat::ALL.iter().position(|v|*v==options.format).unwrap_or_default();
    let mut resolution=RESOLUTIONS.iter().position(|v|*v==options.resolution).unwrap_or_default();
    let mut quality=QUALITIES.iter().position(|v|*v==options.quality).unwrap_or(1);
    w::label(ui,p,"Формат",w::T_HINT,true);
    if w::seg_fit(ui,p,"export_file_format",&["MP4","MOV","MKV"],&mut format) {options.format=ExportFormat::ALL[format];}
    w::label(ui,p,"Разрешение по короткой стороне",w::T_HINT,true);
    if w::seg_fit(ui,p,"export_resolution",&["Проект","720","1080","1440","2160"],&mut resolution) {options.resolution=RESOLUTIONS[resolution];}
    w::label(ui,p,"Качество",w::T_HINT,true);
    if w::seg_fit(ui,p,"export_quality",&["Компактное","Стандартное","Высокое"],&mut quality) {options.quality=QUALITIES[quality];}
}

fn warning(ui:&mut Ui,p:&Pal,message:&str){
    ui.add(egui::Label::new(RichText::new(message).font(w::f(w::T_HINT)).color(p.danger)).wrap());
}

fn dialog(ctx:&Context,p:&Pal,id:&'static str,width:f32,contents:impl FnOnce(&mut Ui,f32))->bool {
    egui::Modal::new(egui::Id::unique(id)).backdrop_color(w::backdrop(p))
        .frame(w::card(p).inner_margin(18)).show(ctx,|ui|{
            let bounds=ctx.content_rect().size();
            ui.set_width(width.min((bounds.x-62.).max(200.)));
            contents(ui,(bounds.y-74.).max(100.));
        }).should_close()
}

fn modal(ctx:&Context,p:&Pal,id:&'static str,width:f32,contents:impl FnOnce(&mut Ui))->bool {
    dialog(ctx,p,id,width,|ui,height|{
        w::modal_scroll(height).id_salt(id).auto_shrink([false,true]).show(ui,contents);
    })
}

type Precheck=Result<(forecast::Spec,forecast::Estimate,forecast::Space),String>;

pub(crate) struct Preflight {
    pub request:Request,
    receiver:Receiver<Precheck>,
    checked:Option<Precheck>,
    privacy_review:bool,
    privacy_checked:bool,
}

impl Preflight {
    pub fn new(request:Request,queue:&Queue)->Self {
        let receiver=Self::check(&request,queue);
        let privacy_review=request.edit.privacy_needs_review();
        Self{request,receiver,checked:None,privacy_review,privacy_checked:false}
    }

    fn check(request:&Request,queue:&Queue)->Receiver<Precheck>{
        let (mut spec,other)=if request.paired {
            let pair=request.clone().jobs();
            let (vertical,wide)=if pair[0].edit.portrait_canvas(){(&pair[0],&pair[1])}else{(&pair[1],&pair[0])};
            (forecast::Spec::from(vertical),Some(forecast::Spec::from(wide)))
        }else{(forecast::Spec::from(request),None)};
        let folder=request.directory.clone();
        let data=queue.dashboard();
        let (tx,rx)=crossbeam_channel::bounded(1);
        std::thread::spawn(move || {
            let result=(||{
                if !spec.valid(){return Err("Проверь длительность и размер клипа.".into());}
                ff::ensure_ffmpeg(&|_|{})?;
                if spec.encoder!="CPU" && ff::gpu_known().is_none() {
                    let _=ff::gpu_encoder();
                    spec.encoder=ff::gpu_known().flatten().map(forecast::encoder_name).unwrap_or("CPU").into();
                }
                let mut estimate=data.history.estimate(&spec);
                if let Some(mut other)=other {
                    if !other.valid(){return Err("Проверь длительность и размер второго видео.".into());}
                    other.encoder.clone_from(&spec.encoder);
                    estimate=estimate.combined(data.history.estimate(&other));
                    spec.segmented |= other.segmented;
                }
                let space=forecast::Space::check(&folder,&store::app_dir(),estimate)?;
                Ok((spec,estimate,space))
            })();
            let _=tx.send(result);
        });
        rx
    }

    pub fn show(&mut self,ctx:&Context,p:&Pal,queue:&Queue)->Option<bool>{
        if self.checked.is_none() {
            match self.receiver.try_recv() {
                Ok(data)=>self.checked=Some(data),
                Err(crossbeam_channel::TryRecvError::Disconnected)=>self.checked=Some(Err("Не удалось проверить параметры экспорта.".into())),
                Err(crossbeam_channel::TryRecvError::Empty)=>ctx.request_repaint_after(Duration::from_millis(100)),
            }
        }
        let mut answer=None;
        let close=dialog(ctx,p,"export_preflight",510.,|ui,height|{
            let footer=w::modal_footer_space(ui,&["В очередь экспорта","Проверить заново","Отмена"]);
            let can_start=w::modal_scroll((height-footer).max(64.)).id_salt("export_preflight")
                .auto_shrink([false,true]).show(ui,|ui|{
                w::title(ui,p,"Экспорт клипа",w::T_TITLE);
                ui.add(egui::Label::new(RichText::new(self.request.title()).font(w::f(w::T_TEXT)).color(p.muted)).truncate());
                let pair_changed=w::check(ui,p,&mut self.request.paired,"Два файла · 9:16 и 16:9")
                    .on_hover_text("Добавить обе версии в очередь. Каждую можно поставить на паузу или отменить отдельно.").changed();
                if pair_changed {
                    self.privacy_checked=false;
                    self.privacy_review=self.request.edit.privacy_needs_review() || (self.request.paired &&
                        (!self.request.edit.studio.privacy.areas.is_empty() || !self.request.edit.blurs.is_empty()));
                }
                if self.request.paired {
                    w::wrap(ui,p,self.request.pair_hint(),w::T_HINT,true);
                    if let Some(note)=self.request.pair_camera_note() {
                        w::wrap(ui,p,note,w::T_HINT,true);
                    }
                }
                if self.privacy_review {
                    if self.request.paired {
                        warning(ui,p,"При смене формата размытие может оказаться в другом месте. Проверь обе версии в редакторе.");
                        w::check(ui,p,&mut self.privacy_checked,"Проверил маски в обоих форматах");
                    } else {
                        warning(ui,p,"Положение масок личных данных не проверено для этого кадра. Проверь их в разделе «Размытие» или повтори поиск.");
                        w::check(ui,p,&mut self.privacy_checked,"Проверил маски на превью");
                    }
                }
                let before=self.request.edit.output;
                option_fields(ui,p,&mut self.request.edit.output);
                if pair_changed || before!=self.request.edit.output {
                    self.checked=None;
                    self.receiver=Self::check(&self.request,queue);
                    ctx.request_repaint();
                }
                ui.add_space(w::GAP_S);
                let mut can_start=false;
                match &self.checked {
                    Some(Ok((spec,estimate,space)))=>{
                        can_start=space.issue.is_none();
                        let (x,y)=spec.size;
                        let dimensions=if self.request.paired { format!("{x} × {y} и {y} × {x}") } else {format!("{x} × {y}")};
                        w::title(ui,p,format!("{dimensions} · 30 кадр/с · {}",crate::app::media_duration(spec.duration)),w::T_TEXT);
                        w::wrap(ui,p,format!("{} · H.264 · {} · ≈ {} · ≈ {}",
                            spec.format.extension().to_uppercase(),spec.encoder,size(estimate.bytes),clock(estimate.seconds)),w::T_TEXT,false);
                        let label=if estimate.samples==0 {"Предварительная оценка. Фактический кодировщик и скорость будут видны в очереди.".to_string()}
                            else {format!("Прогноз по похожим экспортам на этом компьютере · {}",estimate.samples)};
                        w::wrap(ui,p,label,w::T_HINT,true);
                        let free=|n:Option<u64>|n.map(size).unwrap_or_else(||"неизвестно".into());
                        w::wrap(ui,p,format!("Свободно на диске экспорта {} · временные файлы ≈ {} (свободно {})",
                            free(space.output),size(estimate.temporary),free(space.temp)),w::T_HINT,true);
                        if self.request.paired {
                            w::wrap(ui,p,"Общий размер и время указаны для двух заданий. Восстановление зависит от эффектов в каждом файле.",w::T_HINT,true);
                        } else if spec.segmented {
                            w::wrap(ui,p,format!("Восстановление по фрагментам · ≈ {} (свободно {})",size(estimate.fragments),free(space.fragments)),w::T_HINT,true);
                        } else {
                            w::wrap(ui,p,"Один проход. После паузы или сбоя кодирование начнётся заново с сохранёнными настройками.",w::T_HINT,true);
                        }
                        if let Some(reason)=&space.issue {warning(ui,p,reason);}
                    }
                    Some(Err(message))=>warning(ui,p,message),
                    None=>w::wrap(ui,p,"Проверяю кодировщик и диски…",w::T_HINT,true),
                }
                let folder=self.request.directory.display().to_string();
                ui.add(egui::Label::new(RichText::new(&folder).font(w::f(w::T_HINT)).color(p.muted)).truncate()).on_hover_text(folder);
                can_start
            }).inner;
            ui.add_space(w::GAP_S);
            ui.horizontal_wrapped(|ui|{
                if ui.add_enabled_ui(can_start && (!self.privacy_review || self.privacy_checked),|ui|w::button(ui,p,"В очередь экспорта",Kind::Accent)).inner.clicked(){answer=Some(true);}
                if !can_start && self.checked.is_some() && w::button(ui,p,"Проверить заново",Kind::Soft).clicked(){
                    self.checked=None;
                    self.receiver=Self::check(&self.request,queue);
                }
                if w::button(ui,p,"Отмена",Kind::Soft).clicked(){answer=Some(false);}
            });
        });
        answer.or_else(||close.then_some(false))
    }
}

/// A zero frame count after a crash does not prove that the fragment
/// directory is empty. Bind the confirmation to the job, not its row number.
#[derive(Clone,Copy,PartialEq,Eq,Debug)]
enum Discard { Restart, Remove, Cancel }

#[derive(Clone,Copy,PartialEq,Eq,Debug)]
struct DiscardCheck { id:u64, ordinal:u64, status:Status, kind:Discard }

impl DiscardCheck {
    fn for_action(data:&Dashboard, action:Action) -> Option<Self> {
        let (id,kind)=match action {
            Action::Restart(id)=>(id,Discard::Restart),
            Action::Remove(id)=>(id,Discard::Remove),
            Action::Cancel(id)=>(id,Discard::Cancel),
            _=>return None,
        };
        let row=&data.rows.iter().find(|row|row.record.id==id)?.record;
        let interrupted=matches!(row.status,Status::Interrupted|Status::Paused|Status::Failed);
        if !row.resumable() || !(interrupted || (row.status==Status::Waiting && row.saved_frames>0)) {
            return None;
        }
        Some(Self {id,ordinal:row.ordinal,status:row.status,kind})
    }

    fn record<'a>(&self,data:&'a Dashboard)->Option<&'a Record>{
        data.rows.iter().map(|r|&r.record).find(|r|r.id==self.id && r.ordinal==self.ordinal &&
            r.status==self.status && r.resumable())
    }

    fn action(&self)->Action{
        match self.kind {
            Discard::Restart=>Action::Restart(self.id),
            Discard::Remove=>Action::Remove(self.id),
            Discard::Cancel=>Action::Cancel(self.id),
        }
    }

    fn confirm(&self,ctx:&Context,p:&Pal,row:&Record)->Option<bool>{
        let (title,details,button)=match self.kind {
            Discard::Restart=>("Начать экспорт заново?",
                "Весь ролик будет закодирован с начала за один проход. Продолжить с готовых частей уже не получится.",
                "Начать заново"),
            Discard::Remove=>("Удалить задачу?",
                "Запись из очереди и сохранённые части будут удалены. Для нового экспорта придётся заново обработать весь ролик.",
                "Удалить задачу"),
            Discard::Cancel=>("Отменить экспорт?",
                "Сохранённые части будут удалены. При следующем экспорте придётся заново обработать весь ролик.",
                "Отменить экспорт"),
        };
        let mut answer=None;
        let close=modal(ctx,p,"discard_resume_data",430.,|ui|{
            w::title(ui,p,title,w::T_TITLE);
            let name=row_title(&row.title,row.ordinal,None);
            let length=crate::app::media_duration(row.forecast.duration);
            w::wrap(ui,p,format!("{name} · {length}"),w::T_TEXT,false);
            w::wrap(ui,p,details,w::T_TEXT,false);
            w::wrap(ui,p,"Исходники, черновики и готовые видео останутся.",w::T_HINT,true);
            ui.add_space(w::GAP_S);
            ui.horizontal_wrapped(|ui|{
                if w::button(ui,p,"Назад",Kind::Accent).clicked(){answer=Some(false);}
                let confirm=w::button(ui,p,button,Kind::Danger);
                if confirm.clicked() && !confirm.double_clicked() && !confirm.triple_clicked(){answer=Some(true);}
            });
        });
        if close {Some(false)} else {answer}
    }
}

#[derive(Default)]
pub(crate) struct Panel {
    pub open:bool,
    recovery_shown:bool,
    confirm_cancel:bool,
    discard:Option<DiscardCheck>,
    shutdown:bool,
    epoch:usize,
    ready:bool,
    countdown:Option<Instant>,
    missing_outputs:std::collections::HashSet<u64>,
}

impl Panel {
    pub const NAV_WIDTH:f32=66.;

    // Reserve room for the counter before a task starts. The controls beside
    // it and the active tab stay in place as the number of tasks changes.
    pub fn nav_width(ui:&Ui, available:f32)->f32 {
        let text=ui.painter().layout_no_wrap("Очередь · 999+".into(),w::fb(w::T_HINT),egui::Color32::WHITE);
        let full=text.size().x.ceil()+44.;
        if available>=full { full } else { Self::NAV_WIDTH }
    }

    pub fn nav(&mut self,ui:&mut Ui,p:&Pal,queue:&Queue,width:f32) {
        let data=queue.dashboard();
        let count=data.active();
        let number=if count>999 { "999+".to_string() } else {count.to_string()};
        let label=if width<=Self::NAV_WIDTH {number}
            else if count==0 {"Очередь".to_owned()}
            else {format!("Очередь · {number}")};
        let (rect,response)=ui.allocate_exact_size(egui::vec2(width,w::CTL_H),egui::Sense::click());
        w::paint_named_button_frame(ui,p,rect,&response,&format!("Очередь экспорта, задач {count}"),Kind::Soft,true);
        let rect=w::painted_rect(ui,p,&response,rect);
        let ink=if !data.warning.is_empty() || data.recovery {p.danger} else {p.text};
        let text=ui.painter().layout_no_wrap(label,w::fb(w::T_HINT),ink);
        let point=rect.center()-egui::vec2((text.mesh_bounds.width()+6.)*0.5,0.);
        // The translucent toolbar follows its label ink, independent of the wallpaper.
        let glyph=if p.glass || ink==p.danger { ink } else {
            w::accent_glyph_between(p,ink,p.soft,p.soft_hover,p.soft,false)
        };
        w::icon_hover_for(ui,point,'\u{e6ac}',18.,glyph,response.id,response.hovered()||response.has_focus());
        let top = w::label_top(ui.painter(), &text, rect.center().y);
        ui.painter().galley(egui::pos2(rect.center().x+12.-text.mesh_bounds.center().x,top),text,ink);
        if response.on_hover_ui(|ui|{
            w::title(ui,p,"Очередь экспорта",w::T_TEXT);
            w::wrap(ui,p,data.summary(),w::T_HINT,false);
        }).clicked() {self.open=true;}
    }

    pub fn completed(&mut self,succeeded:usize,failed:usize) {
        self.ready=self.shutdown && succeeded>0 && failed==0;
        if !self.ready {self.countdown=None;}
        self.shutdown=false;
    }

    pub fn starting_shutdown(&self)->bool {self.ready}
    pub fn pending_shutdown(&self)->bool {self.ready || self.countdown.is_some()}

    /// Called after UI actions on every frame, including the first and last
    /// frame of the countdown. A transient blocker cancels the entire request.
    pub fn guard_shutdown(&mut self,queue:&Queue,blocked:bool)->bool {
        let invalidated=self.epoch!=queue.view.shutdown_epoch.load(Ordering::Acquire);
        if invalidated {self.shutdown=false;}
        if !self.pending_shutdown(){return false;}
        if blocked || invalidated || queue.blocks_shutdown() {
            self.countdown=None;
            self.ready=false;
            return true;
        }
        if self.ready {
            self.countdown=Some(Instant::now());
            self.ready=false;
        }
        false
    }

    pub fn show(&mut self,ctx:&Context,p:&Pal,queue:&Queue)->bool {
        let data=queue.dashboard();
        if data.recovery && !self.recovery_shown {self.open=true;}
        self.recovery_shown=data.recovery;
        if let Some(start)=self.countdown {
            let mut cancel=queue.blocks_shutdown() || self.epoch!=queue.view.shutdown_epoch.load(Ordering::Acquire);
            let elapsed=start.elapsed().as_secs();
            let close=modal(ctx,p,"export_shutdown",460.,|ui|{
                w::title(ui,p,"Очередь завершена",w::T_TITLE);
                w::wrap(ui,p,format!("Компьютер выключится через {} с. Сохрани открытые документы.",60u64.saturating_sub(elapsed)),w::T_TEXT,false);
                if w::button(ui,p,"Отменить выключение",Kind::Accent).clicked(){cancel=true;}
            });
            if close || cancel {self.countdown=None;}
            else if elapsed>=60 {self.countdown=None;return true;}
            else {ctx.request_repaint_after(Duration::from_millis(250));}
            return false;
        }
        if !self.open { self.discard=None; return false; }
        if let Some(check)=self.discard {
            if let Some(row)=check.record(&data) {
                if let Some(confirmed)=check.confirm(ctx,p,row) {
                    self.discard=None;
                    if confirmed {
                        if check.kind!=Discard::Restart {self.shutdown=false;}
                        queue.act(check.action());
                    }
                    ctx.request_repaint();
                }
                return false;
            }
            self.discard=None;
        }
        if data.active()>0 {ctx.request_repaint_after(Duration::from_millis(350));}
        let mut action=None;
        let close=modal(ctx,p,"export_queue",740.,|ui|{
            // Keep the header and first row stationary as meters and actions
            // appear and disappear between render stages.
            if !data.rows.is_empty() {
                let height = 172. + 142. * data.rows.len().min(5) as f32;
                ui.set_min_height(height.min((ctx.content_rect().height()-74.).max(100.)));
            }
            ui.horizontal_wrapped(|ui|{
                w::title(ui,p,"Очередь экспорта",w::T_TITLE);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    if w::button(ui,p,"Закрыть",Kind::Soft).clicked(){self.open=false;}
                });
            });
            w::wrap(ui,p,data.summary(),w::T_TEXT,false);
            if !data.warning.is_empty() {
                warning(ui,p,&data.warning);
                let retry=if data.unread {"Повторить чтение"} else {"Повторить сохранение"};
                if w::button(ui,p,retry,Kind::Soft).clicked() {action=Some(Action::RetryStorage);}
                if data.unread {return;}
            }
            if data.recovery {
                w::wrap(ui,p,"FastClipper закрылся во время экспорта. Выбери действие для каждой прерванной задачи. Остальная очередь ждёт.",w::T_TEXT,false);
            }
            if data.rows.is_empty() {
                ui.add_space(w::GAP_L);
                w::wrap(ui,p,"Открой клип в редакторе и нажми «Экспорт». Пока видео сохраняется, можно продолжать монтаж.",w::T_TEXT,true);
                return;
            }
            ui.horizontal_wrapped(|ui|{
                if data.active()>0 {
                    if w::button(ui,p,if data.paused {"Продолжить очередь"} else {"Пауза очереди"},Kind::Soft).clicked(){
                        action=Some(Action::PauseAll(!data.paused));
                    }
                    if w::button(ui,p,"Отменить все",Kind::Danger).clicked(){self.confirm_cancel=true;}
                }
                if data.rows.iter().any(|r|matches!(r.record.status,Status::Done|Status::Cancelled))
                    && w::button(ui,p,"Убрать завершённые",Kind::Soft).on_hover_text("Файлы останутся на диске").clicked() {action=Some(Action::Clear);}
            });
            if data.active()>0 && data.warning.is_empty() && data.rejected==0 {
                ui.horizontal_wrapped(|ui|{
                    let before=self.shutdown;
                    w::toggle(ui,p,&mut self.shutdown);
                    if self.shutdown && !before {self.epoch=queue.view.shutdown_epoch.load(Ordering::Acquire);}
                    w::label(ui,p,"Выключить ПК после успешного экспорта",w::T_HINT,false);
                });
                if self.shutdown {
                    w::wrap(ui,p,"После завершения будет 60 секунд на отмену. Сохрани работу в других программах.",w::T_HINT,true);
                }
            }
            if self.confirm_cancel {
                w::wrap(ui,p,"Отменить обработку всех клипов? Проверенные фрагменты будут удалены. Исходники и готовые файлы останутся.",w::T_TEXT,false);
                ui.horizontal_wrapped(|ui|{
                    if w::button(ui,p,"Остановить очередь",Kind::Danger).clicked(){
                        action=Some(Action::CancelAll);self.confirm_cancel=false;
                    }
                    if w::button(ui,p,"Продолжать работу",Kind::Soft).clicked(){self.confirm_cancel=false;}
                });
            }
            let mut previous=false;
            let mut following=data.rows.iter().filter(|r|r.record.status==Status::Waiting).count();
            self.missing_outputs.retain(|id|data.rows.iter().any(|r|r.record.id==*id));
            // The interrupted rows stay visible above the rest of the queue.
            for row in data.rows.iter().filter(|r|r.record.status==Status::Interrupted)
                .chain(data.rows.iter().filter(|r|r.record.status.live() && r.record.status!=Status::Interrupted))
                .chain(data.rows.iter().rev().filter(|r|!r.record.status.live())) {
                if row.record.status==Status::Waiting {following-=1;}
                ui.separator();
                ui.push_id(row.record.id,|ui|{
                    if let Some(choice)=row_ui(ui,p,row,&data.history,previous,following>0,&mut self.missing_outputs){action=Some(choice);}
                });
                previous|=row.record.status==Status::Waiting;
            }
        });
        if close {self.open=false;}
        if !self.open {self.confirm_cancel=false;self.discard=None;return false;}
        if let Some(action)=action {
            if let Some(check)=DiscardCheck::for_action(&data,action) {
                self.discard=Some(check);
                self.confirm_cancel=false;
                ctx.request_repaint();
                return false;
            }
            if matches!(action,Action::Cancel(_)|Action::CancelAll|Action::Remove(_)) {self.shutdown=false;}
            queue.act(action);
        }
        false
    }
}

fn row_title(name: &str, ordinal: u64, output: Option<&Path>) -> String {
    if let Some(version)=output.and_then(|path|Clip::version_title(name,path)) {
        return version;
    }
    let label=if name.trim().is_empty() { "Без названия" } else { name };
    if ordinal>0 {format!("№{ordinal} · {label}")} else {label.to_owned()}
}

#[test]
fn jobs_use_a_stable_number_until_the_file_has_a_version() {
    assert_eq!(row_title("Момент",7,None),"№7 · Момент");
    assert_eq!(row_title("Момент",9,None),"№9 · Момент");
    assert_eq!(row_title("Момент",9,Some(Path::new("Момент_edit2.mov"))),"Версия 2 · Момент");
    assert_eq!(row_title("",0,None),"Без названия");
}

fn row_ui(ui:&mut Ui,p:&Pal,row:&Row,history:&forecast::History,up:bool,down:bool,
    missing_outputs:&mut std::collections::HashSet<u64>)->Option<Action>{
    let r=&row.record;
    let id=r.id;
    let spec=&r.forecast;
    let mut choice=None;
    let snap=row.snapshot();
    let title=row_title(&r.title,r.ordinal,r.published_path());
    ui.add(egui::Label::new(RichText::new(&title).font(w::fb(w::T_TEXT)).color(p.text)).truncate()).on_hover_text(title);
    let status=snap.as_ref().filter(|_|r.status==Status::Running).map(|p|p.stage.title()).unwrap_or_else(||r.status.title());
    let mut info=format!("{status} · {} · {} × {} · {}",spec.format.extension().to_uppercase(),spec.size.0,spec.size.1,crate::app::media_duration(spec.duration));
    if let Some(s)=snap.as_ref() {
        if let Some(part)=s.fragment {info+=&format!(" · фрагмент {}/{}",part.index+1,part.count);}
        if let Some((frame,count))=s.frames {info+=&format!(" · кадр {frame}/{count}");}
        if let Some(encoder)=s.encoder {info+=&format!(" · {encoder}");}
        if let Some(fps)=s.fps {info+=&format!(" · {fps:.1} кадр/с");}
        if let Some(idle)=s.stalled {
            info+=&format!(" · нет новых данных {}",clock(idle as f64));
        } else if s.stage==Stage::Encode {
            let left=row.left(Some(s),history);
            if left>0. {info+=&format!(" · ≈ {}",clock(left));}
        } else if let Some(left)=s.remaining {info+=&format!(" · этап ≈ {}",clock(left as f64));}
    } else if r.status==Status::Waiting {
        let estimate=history.estimate(spec);
        info+=&format!(" · ≈ {} · ≈ {}",size(estimate.bytes),clock(estimate.seconds));
    }
    w::wrap(ui,p,info,w::T_HINT,true);
    if let Some(snapshot)=&snap && (snapshot.fraction>0. || snapshot.frames.is_some()) {
        let fraction=if snapshot.stage==Stage::Encode {row.encoded(Some(snapshot))} else {snapshot.fraction};
        let caption=match snapshot.stage {
            Stage::Encode => "Видео",
            Stage::Analyze => "Анализ",
            Stage::Captions => "Субтитры",
            Stage::Verify => "Проверка",
            _ => "Этап",
        };
        let label=if fraction>=0.99 {format!("{caption} · завершаю")} else {format!("{caption} · {:.0}%",(fraction*100.).floor())};
        ui.horizontal(|ui|{
            w::label(ui,p,label,w::T_HINT,true);
            ui.add(egui::ProgressBar::new(fraction as f32).desired_width(ui.available_width()).desired_height(5.).fill(w::mark(p)));
        });
    } else if r.status.running() {
        ui.add_space(ui.spacing().interact_size.y + ui.spacing().item_spacing.y);
    }
    if !r.error.is_empty(){warning(ui,p,&r.error);}
    let can_review = r.status == Status::Failed && !r.missing.is_empty();
    let needs_media = can_review && (r.approved.is_empty() || r.review.is_some());
    if needs_media {
        for path in &r.missing {
            w::wrap(ui,p,path,w::T_HINT,false);
            if r.review.is_some() && Path::new(path).is_absolute() && ui.link("Показать в папке").clicked(){
                crate::app::reveal(path);
            }
        }
    }
    if matches!(r.status,Status::Interrupted|Status::Paused|Status::Failed){
        let hint=if r.resumable() {
            "Проверю сохранённые фрагменты. Повреждённые или незаконченные участки обработаю заново."
        } else {"Один проход. Придётся заново закодировать клип. Монтаж и результаты анализа сохранены."};
        w::wrap(ui,p,hint,w::T_HINT,true);
    }
    ui.horizontal_wrapped(|ui|{
        match r.status {
            Status::Running if snap.as_ref().is_some_and(|s|s.stage!=Stage::Publish)=>{
                if w::button(ui,p,"Пауза",Kind::Soft).on_hover_text(if r.resumable() {"Сохранятся проверенные фрагменты"} else {"Возобновление запустит кодирование с начала"}).clicked(){choice=Some(Action::Pause(id));}
            }
            Status::Waiting=>{
                if up && w::button(ui,p,"Выше",Kind::Soft).clicked(){choice=Some(Action::Move(id,true));}
                if down && w::button(ui,p,"Ниже",Kind::Soft).clicked(){choice=Some(Action::Move(id,false));}
                if w::button(ui,p,"Пауза",Kind::Soft).clicked(){choice=Some(Action::Pause(id));}
            }
            Status::Failed if needs_media=>{
                if w::button(ui,p,"Проверить файлы",Kind::Soft).clicked(){choice=Some(Action::ReviewMedia(id));}
                if r.review.is_some() && w::button(ui,p,"Принять файлы и повторить",Kind::Accent).clicked(){
                    choice=Some(Action::AcceptMedia(id));
                }
            }
            Status::Failed|Status::Interrupted|Status::Paused=>{
                if can_review && w::button(ui,p,"Проверить файлы",Kind::Soft).clicked() {
                    choice=Some(Action::ReviewMedia(id));
                }
                if r.resumable() && w::button(ui,p,if r.status==Status::Failed{"Повторить"}else{"Продолжить"},Kind::Accent).clicked(){
                    choice=Some(Action::Continue(id));
                }
                let restart=if r.status==Status::Failed && !r.resumable() {"Повторить"} else {"С начала"};
                if w::button(ui,p,restart,if r.resumable(){Kind::Soft}else{Kind::Accent})
                    .on_hover_text("Обработать весь клип за один проход").clicked(){choice=Some(Action::Restart(id));}
            }
            Status::Done|Status::FileOnly=>if let Some(file)=r.output.as_ref() {
                let allowed=file.is_absolute() && file.extension().is_some_and(|v|v==r.forecast.format.extension());
                let path=file.to_string_lossy();
                if allowed && w::button(ui,p,"Открыть",Kind::Soft).on_hover_text(path.as_ref()).clicked() {
                    if file.is_file() {missing_outputs.remove(&id);crate::app::open_path(&path);}
                    else {missing_outputs.insert(id);}
                }
                if allowed && w::button(ui,p,"В папке",Kind::Soft).on_hover_text(path.as_ref()).clicked() {
                    if file.is_file(){missing_outputs.remove(&id);crate::app::reveal(&path);}
                    else {
                        missing_outputs.insert(id);
                        if let Some(dir)=file.parent().filter(|d|d.is_dir()){crate::app::open_path(&dir.to_string_lossy());}
                    }
                }
            },
            _=>{}
        }
        if matches!(r.status,Status::Waiting|Status::Running|Status::Paused|Status::Pausing) &&
            !snap.as_ref().is_some_and(|s|s.stage==Stage::Publish) &&
            w::button(ui,p,"Отменить",Kind::Danger).on_hover_text("Не затрагивает исходник или готовые файлы").clicked(){choice=Some(Action::Cancel(id));}
        if r.status.removable() && w::button(ui,p,if r.status==Status::Interrupted{"Удалить задачу"}else{"Убрать"},Kind::Soft)
            .on_hover_text("Удалить запись и временные фрагменты. Готовые видео останутся").clicked(){choice=Some(Action::Remove(id));}
    });
    if missing_outputs.contains(&id){warning(ui,p,"Файл недоступен. Проверь диск или папку экспорта.");}
    choice
}

/// No delayed OS shutdown is scheduled until the visible, cancellable
/// countdown has elapsed. Test and portable profiles cannot power off a PC.
pub(crate) fn request_shutdown()->Result<(),String> {
    if cfg!(test) || !cfg!(windows) || std::env::var_os("FC_TEST").is_some() || std::env::var_os("FC_PROFILE_DIR").is_some() {
        return Err("В тестовом профиле выключение компьютера отключено.".into());
    }
    let system=std::env::var_os("SystemRoot").map(PathBuf::from).ok_or("Не найдена системная папка Windows.")?;
    let mut command=std::process::Command::new(system.join("System32").join("shutdown.exe"));
    ff::hide(&mut command);
    command.args(["/s","/t","0"]).spawn().map(|_|()).map_err(|_|"Windows не приняла запрос на выключение.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_attempts_do_not_claim_reused_version_numbers() {
        let request = testkit::request(Path::new("prompt"), "Part");
        let mut row = Record {
            id: 9, ordinal: 9, batch: 1, status: Status::Failed,
            forecast: forecast::Spec::from(&request), single_pass:false, saved_frames:0,
            title: "Момент".into(), source_id:"x".into(), error:String::new(),
            approved:vec![], review:None, media:vec![], missing:vec![],
            output:Some("Момент_edit11.mp4".into()), project:None,
            publication:Some("attempt".into()), superseded:false,
        };
        for state in [Status::Failed,Status::Interrupted,Status::Paused,Status::Cancelled,Status::Waiting,Status::Running] {
            row.status=state;
            assert_eq!(row_title(&row.title, row.ordinal, row.published_path()),"№9 · Момент");
        }
        for state in [Status::Done,Status::FileOnly] {
            row.status=state;
            assert_eq!(row_title(&row.title, row.ordinal, row.published_path()),"Версия 11 · Момент");
        }
        row.release_attempt();
        assert!(row.output.is_none() && row.publication.is_none());
    }

    #[test]
    fn discard_prompt_protects_fragments_before_the_index_has_caught_up() {
        let req=testkit::request(Path::new("prompt"),"Part");
        let mut forecast=forecast::Spec::from(&req);
        forecast.segmented=true;
        let make=|id,status| Row{progress:None,record:Record{
            id,ordinal:id,batch:1,status,forecast:forecast.clone(),single_pass:false,saved_frames:0,
            title:"Отрывок".into(),source_id:"x".into(),error:String::new(),approved:vec![],review:None,
            media:vec![],missing:vec![],output:None,project:None,publication:None,superseded:false
        }};
        let mut data=Dashboard{rows:vec![make(1,Status::Done),make(2,Status::Interrupted)],..Default::default()};
        assert!(DiscardCheck::for_action(&data,Action::Remove(1)).is_none());
        assert!(DiscardCheck::for_action(&data,Action::Continue(2)).is_none());
        assert!(DiscardCheck::for_action(&data,Action::Remove(3)).is_none());
        let check=DiscardCheck::for_action(&data,Action::Restart(2)).unwrap();
        assert!(DiscardCheck::for_action(&data,Action::Remove(2)).is_some());
        data.rows.swap(0,1);
        assert!(matches!(check.action(),Action::Restart(2)));
        assert_eq!(check.record(&data).unwrap().id,2);
        data.rows[0].record.status=Status::Paused;
        assert!(check.record(&data).is_none());
        assert!(DiscardCheck::for_action(&data,Action::Cancel(2)).is_some());
        data.rows[0].record.single_pass=true;
        assert!(DiscardCheck::for_action(&data,Action::Restart(2)).is_none());
    }

    #[test]
    fn modal_layout_expands_after_empty_queue_and_preflight_checks() {
        let dir=testkit::temporary();
        let (queue,worker)=testkit::held_queue(&dir.0.join("queue"));
        let ctx=Context::default();
        w::setup_fonts(&ctx);
        let mut panel=Panel{open:true,..Default::default()};
        let mut request=testkit::request(&dir.0,"preflight");
        request.clip.title="Проверка экспорта".into();
        let (sender,receiver)=crossbeam_channel::bounded(1);
        let mut check=Preflight{request,receiver,checked:None,privacy_review:false,privacy_checked:false};
        for (i,(width,height,theme)) in [(920.,610.,"glass_dark"),(1100.,680.,"ny_dark"),(1480.,900.,"glass_light")].into_iter().enumerate() {
            let screen=egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(width,height));
            let p=w::palette(theme);
            w::apply_style(&ctx,&p);
            let frame=|render:&mut dyn FnMut()| {
                let input=egui::RawInput{screen_rect:Some(screen),..Default::default()};
                let mut out=ctx.run_ui(input,|_|render());
                out.textures_delta.clear();
                out
            };
            let visible=|out:&egui::FullOutput,label:&str| {
                assert!(out.shapes.iter().any(|s|match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text==label => {
                        let rect=t.galley.rect.translate(t.pos.to_vec2());
                        s.clip_rect.intersect(screen).expand(1.).contains_rect(rect)
                    }
                    _=>false,
                }),"{theme} clipped {label}");
            };
            check.privacy_review = i > 0;
            let mut export=||{check.show(&ctx,&p,&queue);};
            for _ in 0..3 {frame(&mut export);}
            if i==0 {
                let spec=forecast::Spec::from(&testkit::request(&dir.0,"preflight"));
                let estimate=forecast::History::default().estimate(&spec);
                let space=forecast::Space{output:Some(600_000_000_000),temp:Some(600_000_000_000),fragments:None,issue:None};
                sender.send(Ok((spec,estimate,space))).unwrap();
            }
            for _ in 0..2 {frame(&mut export);}
            let out=frame(&mut export);
            visible(&out,"В очередь экспорта");
            visible(&out,"Отмена");
            let mut list=||{panel.show(&ctx,&p,&queue);};
            for _ in 0..3 {frame(&mut list);}
            if i==0 {
                queue.pause_all(true);
                let jobs=["Первая задача","Вторая задача"].map(|title|{
                    let mut r=testkit::request(&dir.0,title);
                    r.clip.title=title.into();
                    r
                });
                queue.submit(jobs.into()).unwrap();
                testkit::settle(&queue);
            }
            for _ in 0..2 {frame(&mut list);}
            let out=frame(&mut list);
            for label in ["Продолжить очередь","№1 · Первая задача","№2 · Вторая задача"] {visible(&out,label);}
        }
        drop(queue);
        worker.join().unwrap();
    }

    fn armed(queue:&Queue)->Panel {
        Panel{shutdown:true,epoch:queue.view.shutdown_epoch.load(Ordering::Acquire),..Default::default()}
    }

    #[test]
    fn shutdown_requires_success_and_an_idle_host_before_start_and_at_second_59() {
        let queue=Queue::default();
        for (succeeded,failed) in [(0,0),(0,1),(9,1)] {
            let mut panel=armed(&queue);
            panel.completed(succeeded,failed);
            assert!(!panel.pending_shutdown());
            assert!(!panel.shutdown);
        }
        let mut panel=armed(&queue);
        panel.completed(10,0);
        assert!(panel.guard_shutdown(&queue,true));
        assert!(!panel.pending_shutdown());
        for cause in ["host reported busy","pending queue command","late submission error"] {
            let mut panel=armed(&queue);
            panel.completed(10,0);
            assert!(panel.starting_shutdown());
            assert!(!panel.guard_shutdown(&queue,false));
            assert!(panel.countdown.is_some());
            panel.countdown=Some(Instant::now()-Duration::from_secs(59));
            let blocked=match cause {
                "pending queue command"=>{queue.view.pending.store(1,Ordering::Release);false}
                "late submission error"=>{queue.view.disarm();false}
                _=>true,
            };
            assert!(panel.guard_shutdown(&queue,blocked),"{cause}");
            assert!(!panel.pending_shutdown());
            queue.view.pending.store(0,Ordering::Release);
            assert!(!panel.guard_shutdown(&queue,false));
            assert!(!panel.pending_shutdown());
        }
    }
}
