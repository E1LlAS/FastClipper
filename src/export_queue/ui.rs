use super::*;
use super::forecast::{clock,size};
use crate::{ff, w::{self, Kind, Pal}};
use egui::{Context,Ui,RichText};
use std::time::{Duration,Instant};

const RESOLUTIONS:[Resolution;5]=[
    Resolution::Project, Resolution::Hd, Resolution::FullHd, Resolution::Qhd, Resolution::Uhd,
];
const QUALITIES:[Quality;3]=[Quality::Small,Quality::Standard,Quality::High];
const RESOLUTION_NAMES:[&str;5]=["Проект","720","1080","1440","2160"];
const QUALITY_NAMES:[&str;3]=["Компактное","Стандартное","Высокое"];

pub(crate) fn option_fields(ui:&mut Ui,p:&Pal, options:&mut Options) {
    let mut format=ExportFormat::ALL.iter().position(|v|*v==options.format).unwrap_or_default();
    let mut resolution=RESOLUTIONS.iter().position(|v|*v==options.resolution).unwrap_or_default();
    let mut quality=QUALITIES.iter().position(|v|*v==options.quality).unwrap_or(1);
    w::label(ui,p,crate::t("Формат"),w::T_HINT,true);
    if w::seg_fit(ui,p,"export_file_format",&["MP4","MOV","MKV"],&mut format) {options.format=ExportFormat::ALL[format];}
    w::label(ui,p,crate::t("Разрешение по короткой стороне"),w::T_HINT,true);
    if w::seg_fit(ui,p,"export_resolution",&RESOLUTION_NAMES,&mut resolution) {options.resolution=RESOLUTIONS[resolution];}
    w::label(ui,p,crate::t("Качество"),w::T_HINT,true);
    if w::seg_fit(ui,p,"export_quality",&QUALITY_NAMES,&mut quality) {options.quality=QUALITIES[quality];}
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

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum SharePhase { Auto, Rendering, Ready, Failed }

pub(crate) struct Preflight {
    pub request:Request,
    share_started:Option<Options>,
    receiver:Receiver<Precheck>,
    checked:Option<Precheck>,
    privacy_review:bool,
    privacy_checked:bool,
}

impl Preflight {
    pub fn new(request:Request,queue:&Queue)->Self {
        let receiver=Self::check(&request,queue);
        let privacy_review=request.edit.privacy_needs_review();
        Self{request,receiver,checked:None,privacy_review,privacy_checked:false,share_started:None}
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
                if !spec.valid(){return Err(crate::t("Проверь длительность и размер клипа.").into());}
                ff::ensure_ffmpeg(&|_|{})?;
                if spec.encoder!="CPU" && ff::gpu_known().is_none() {
                    let _=ff::gpu_encoder();
                    spec.encoder=ff::gpu_known().flatten().map(forecast::encoder_name).unwrap_or("CPU").into();
                }
                let mut estimate=data.history.estimate(&spec);
                if let Some(mut other)=other {
                    if !other.valid(){return Err(crate::t("Проверь длительность и размер второго видео.").into());}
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

    fn poll_check(&mut self,ctx:&Context) {
        if self.checked.is_none() {
            match self.receiver.try_recv() {
                Ok(data)=>self.checked=Some(data),
                Err(crossbeam_channel::TryRecvError::Disconnected)=>self.checked=Some(Err(crate::t("Не удалось проверить параметры экспорта.").into())),
                Err(crossbeam_channel::TryRecvError::Empty)=>ctx.request_repaint_after(Duration::from_millis(100)),
            }
        }
    }

    fn recheck(&mut self,ctx:&Context,queue:&Queue) {
        self.checked=None;
        self.receiver=Self::check(&self.request,queue);
        ctx.request_repaint();
    }

    fn review_masks(&mut self,ui:&mut Ui,p:&Pal) {
        if !self.privacy_review { return; }
        if self.request.paired {
            warning(ui,p,crate::t("При смене формата размытие может оказаться в другом месте. Проверь обе версии в редакторе."));
            w::check(ui,p,&mut self.privacy_checked,"Проверил маски в обоих форматах");
        } else {
            warning(ui,p,crate::t("Положение масок личных данных не проверено для этого кадра. Проверь их в разделе «Размытие» или повтори поиск."));
            w::check(ui,p,&mut self.privacy_checked,"Проверил маски на превью");
        }
    }

    /// Keep mandatory notices outside any disclosure in the sharing panel.
    fn checks_passed(&self,ui:&mut Ui,p:&Pal)->bool {
        match &self.checked {
            Some(Ok((_,_,space)))=>match &space.issue {
                None=>return true,
                Some(reason)=>warning(ui,p,reason),
            },
            Some(Err(message))=>warning(ui,p,message),
            None=>w::wrap(ui,p,crate::t("Проверяю кодировщик и диски…"),w::T_HINT,true),
        }
        false
    }

    /// Only accepted jobs update this snapshot. Choosing a different preset
    /// never mutates the MP4 that is already rendering or ready to send.
    pub(crate) fn mark_share_started(&mut self) {
        self.share_started=Some(self.request.edit.output);
    }

    pub(crate) fn share_changed(&self)->bool {
        self.share_started.is_some_and(|output| output!=self.request.edit.output)
    }

    /// Returns a request to render locally. This is never permission to upload.
    pub(crate) fn share_settings(&mut self,ui:&mut Ui,p:&Pal,queue:&Queue,phase:SharePhase)->bool {
        let before=self.request.edit.output;
        let pair_changed=std::mem::take(&mut self.request.paired);
        if pair_changed {
            self.privacy_review=self.request.edit.privacy_needs_review();
            self.privacy_checked=false;
        }
        self.request.edit.output.format=ExportFormat::Mp4;

        let expanded=egui::CollapsingHeader::new(
            RichText::new(crate::t("Параметры экспорта")).font(w::fb(w::T_TEXT)).color(p.text))
            .id_salt(("share_export_settings",&self.request.clip.id))
            .show_unindented(ui,|ui|share_options(ui,p,&mut self.request.edit.output));
        if expanded.fully_closed() {
            let output=self.request.edit.output;
            let (x,y)=output.size(self.request.edit.out_size());
            let index=QUALITIES.iter().position(|v|*v==output.quality).unwrap_or(1);
            w::wrap(ui,p,format!("MP4 · {x}×{y} · {}",crate::t(QUALITY_NAMES[index])),w::T_HINT,true);
        }
        if pair_changed || before!=self.request.edit.output {
            self.recheck(ui.ctx(),queue);
        }
        self.poll_check(ui.ctx());
        if matches!(phase,SharePhase::Rendering|SharePhase::Ready) && !self.share_changed() {
            return false;
        }

        self.review_masks(ui,p);
        if !self.checks_passed(ui,p) {
            if self.checked.is_some() && w::button(ui,p,"Проверить заново",Kind::Soft).clicked() {
                self.recheck(ui.ctx(),queue);
            }
            return false;
        }
        let valid=!self.privacy_review || self.privacy_checked;
        let label=match phase {
            SharePhase::Auto=>return valid && self.share_started.is_none() && ui.is_enabled(),
            SharePhase::Failed=>"Повторить экспорт",
            SharePhase::Rendering|SharePhase::Ready=>"Применить",
        };
        ui.add_enabled_ui(valid,|ui|w::button(ui,p,label,Kind::Accent)).inner.clicked()
    }

    pub fn show(&mut self,ctx:&Context,p:&Pal,queue:&Queue)->Option<bool>{
        self.poll_check(ctx);
        let mut answer=None;
        let close=dialog(ctx,p,"export_preflight",510.,|ui,height|{
            let footer=w::modal_footer_space(ui,&[crate::t("В очередь экспорта"),crate::t("Проверить заново"),crate::t("Отмена")]);
            let can_start=w::modal_scroll((height-footer).max(64.)).id_salt("export_preflight")
                .auto_shrink([false,true]).show(ui,|ui|{
                w::title(ui,p,crate::t("Экспорт клипа"),w::T_TITLE);
                ui.add(egui::Label::new(RichText::new(self.request.title()).font(w::f(w::T_TEXT)).color(p.muted)).truncate());
                let pair_changed=w::check(ui,p,&mut self.request.paired,"Два файла · 9:16 и 16:9")
                    .on_hover_text(crate::t("Добавить обе версии в очередь. Каждую можно поставить на паузу или отменить отдельно.")).changed();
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
                self.review_masks(ui,p);
                let before=self.request.edit.output;
                option_fields(ui,p,&mut self.request.edit.output);
                if pair_changed || before!=self.request.edit.output {
                    self.recheck(ctx,queue);
                }
                ui.add_space(w::GAP_S);
                if let Some(Ok((spec,estimate,space)))=&self.checked {
                        let (x,y)=spec.size;
                        let dimensions=if self.request.paired { crate::tf!("{x} × {y} и {y} × {x}") } else {format!("{x} × {y}")};
                        w::title(ui,p,crate::tf!("{dimensions} · 30 кадр/с · {}",crate::app::media_duration(spec.duration)),w::T_TEXT);
                        w::wrap(ui,p,format!("{} · H.264 · {} · ≈ {} · ≈ {}",
                            spec.format.extension().to_uppercase(),spec.encoder,size(estimate.bytes),clock(estimate.seconds)),w::T_TEXT,false);
                        let label=if estimate.samples==0 {crate::t("Предварительная оценка. Фактический кодировщик и скорость будут видны в очереди.").to_string()}
                            else {crate::tf!("Прогноз по похожим экспортам на этом компьютере · {}",estimate.samples)};
                        w::wrap(ui,p,label,w::T_HINT,true);
                        let free=|n:Option<u64>|n.map(size).unwrap_or_else(||crate::t("неизвестно").into());
                        w::wrap(ui,p,crate::tf!("Свободно на диске экспорта {} · временные файлы ≈ {} (свободно {})",
                            free(space.output),size(estimate.temporary),free(space.temp)),w::T_HINT,true);
                        if self.request.paired {
                            w::wrap(ui,p,crate::t("Общий размер и время указаны для двух заданий. Восстановление зависит от эффектов в каждом файле."),w::T_HINT,true);
                        } else if spec.segmented {
                            w::wrap(ui,p,crate::tf!("Восстановление по фрагментам · ≈ {} (свободно {})",size(estimate.fragments),free(space.fragments)),w::T_HINT,true);
                        } else {
                            w::wrap(ui,p,crate::t("Один проход. После паузы или сбоя кодирование начнётся заново с сохранёнными настройками."),w::T_HINT,true);
                        }
                }
                let can_start=self.checks_passed(ui,p);
                let folder=self.request.directory.display().to_string();
                ui.add(egui::Label::new(RichText::new(&folder).font(w::f(w::T_HINT)).color(p.muted)).truncate()).on_hover_text(folder);
                can_start
            }).inner;
            ui.add_space(w::GAP_S);
            ui.horizontal_wrapped(|ui|{
                if ui.add_enabled_ui(can_start && (!self.privacy_review || self.privacy_checked),|ui|w::button(ui,p,"В очередь экспорта",Kind::Accent)).inner.clicked(){answer=Some(true);}
                if !can_start && self.checked.is_some() && w::button(ui,p,"Проверить заново",Kind::Soft).clicked(){
                    self.recheck(ctx,queue);
                }
                if w::button(ui,p,"Отмена",Kind::Soft).clicked(){answer=Some(false);}
            });
        });
        answer.or_else(||close.then_some(false))
    }
}

/// Dropdowns keep every option reachable without a horizontal scrollbar in
/// the narrow preview column. Move labels above the controls for wide fonts.
fn share_options(ui:&mut Ui,p:&Pal,output:&mut Options) {
    use crate::w::{GlassCombo as _,GlassUi as _};
    let labels=[crate::t("Разрешение"),crate::t("Качество")];
    let measure=|s:&str|ui.painter().layout_no_wrap(s.to_owned(),w::f(w::T_TEXT),p.text).size().x.ceil();
    let label_width=labels.iter().map(|s|measure(s)).fold(0.,f32::max)+2.;
    let field_width=RESOLUTION_NAMES.iter().chain(&QUALITY_NAMES)
        .map(|s|measure(crate::t(s))).fold(0.,f32::max)+42.;
    let stacked=label_width+field_width+ui.spacing().item_spacing.x>ui.available_width();
    let mut field=|index:usize,names:&[&str],selected:&mut usize| {
        let mut picker=|ui:&mut Ui,label:egui::Id| {
            egui::ComboBox::from_id_salt(("share_mp4",index))
                .selected_text(crate::t(names[*selected]))
                .width(ui.available_width()).show_combo(ui,|ui|{
                    for (i,name) in names.iter().enumerate() {
                        ui.fc_value(selected,i,crate::t(name));
                    }
                }).response.labelled_by(label);
        };
        if stacked {
            let caption=if index==0 {crate::t("Разрешение по короткой стороне")} else {labels[index]};
            let label=ui.add(egui::Label::new(RichText::new(caption).font(w::f(w::T_HINT)).color(p.muted)).wrap());
            picker(ui,label.id);
        } else {
            ui.horizontal(|ui|{
                let label=ui.add_sized([label_width,w::CTL_H],
                    egui::Label::new(RichText::new(labels[index]).font(w::f(w::T_TEXT)).color(p.muted))
                        .halign(egui::Align::Min));
                picker(ui,label.id);
            });
        }
    };
    let mut resolution=RESOLUTIONS.iter().position(|v|*v==output.resolution).unwrap_or_default();
    let mut quality=QUALITIES.iter().position(|v|*v==output.quality).unwrap_or(1);
    field(0,&RESOLUTION_NAMES,&mut resolution);
    field(1,&QUALITY_NAMES,&mut quality);
    output.resolution=RESOLUTIONS[resolution];
    output.quality=QUALITIES[quality];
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
            Discard::Restart=>(crate::t("Начать экспорт заново?"),
                crate::t("Весь ролик будет закодирован с начала за один проход. Продолжить с готовых частей уже не получится."),
                crate::t("Начать заново")),
            Discard::Remove=>(crate::t("Удалить задачу?"),
                crate::t("Запись из очереди и сохранённые части будут удалены. Для нового экспорта придётся заново обработать весь ролик."),
                crate::t("Удалить задачу")),
            Discard::Cancel=>(crate::t("Отменить экспорт?"),
                crate::t("Сохранённые части будут удалены. При следующем экспорте придётся заново обработать весь ролик."),
                crate::t("Отменить экспорт")),
        };
        let mut answer=None;
        let close=modal(ctx,p,"discard_resume_data",430.,|ui|{
            w::title(ui,p,title,w::T_TITLE);
            let name=row_title(&row.title,row.ordinal,None);
            let length=crate::app::media_duration(row.forecast.duration);
            w::wrap(ui,p,format!("{name} · {length}"),w::T_TEXT,false);
            w::wrap(ui,p,details,w::T_TEXT,false);
            w::wrap(ui,p,crate::t("Исходники, черновики и готовые видео останутся."),w::T_HINT,true);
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
    posts:bool,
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

    pub(crate) fn open_publications(&mut self) {
        self.open=true;
        self.posts=true;
    }

    // Reserve room for the counter before a task starts. The controls beside
    // it and the active tab stay in place as the number of tasks changes.
    pub fn nav_width(ui:&Ui, available:f32)->f32 {
        let text=ui.painter().layout_no_wrap(crate::t("Очередь · 999+").into(),w::fb(w::T_HINT),egui::Color32::WHITE);
        let full=text.size().x.ceil()+44.;
        if available>=full { full } else { Self::NAV_WIDTH }
    }

    fn nav_caption(count: usize, compact: bool) -> String {
        let number = if count > 999 { "999+".to_owned() } else { count.to_string() };
        if compact {
            number
        } else if count == 0 {
            crate::t("Очередь").to_owned()
        } else {
            crate::tf!("Очередь · {number}")
        }
    }

    pub fn nav(&mut self,ui:&mut Ui,p:&Pal,queue:&Queue,width:f32) {
        let data=queue.dashboard();
        let count=data.active();
        let label = Self::nav_caption(count, width <= Self::NAV_WIDTH);
        let (rect,response)=ui.allocate_exact_size(egui::vec2(width,w::CTL_H),egui::Sense::click());
        w::paint_named_button_frame(ui,p,rect,&response,&crate::tf!("Очередь экспорта, задач {count}"),Kind::Soft,true);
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
            w::title(ui,p,crate::t("Очередь экспорта"),w::T_TEXT);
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

    #[cfg(test)]
    pub fn show(&mut self,ctx:&Context,p:&Pal,queue:&Queue)->bool {
        self.show_with_posts(ctx,p,queue,None)
    }

    pub fn show_with_posts(&mut self,ctx:&Context,p:&Pal,queue:&Queue,mut editor:Option<&mut crate::editor_ui::EditorUi>)->bool {
        let data=queue.dashboard();
        if data.recovery && !self.recovery_shown {self.open=true;self.posts=false;}
        self.recovery_shown=data.recovery;
        if let Some(start)=self.countdown {
            let mut cancel=queue.blocks_shutdown() || self.epoch!=queue.view.shutdown_epoch.load(Ordering::Acquire);
            let elapsed=start.elapsed().as_secs();
            let close=modal(ctx,p,"export_shutdown",460.,|ui|{
                w::title(ui,p,crate::t("Очередь завершена"),w::T_TITLE);
                w::wrap(ui,p,crate::tf!("Компьютер выключится через {} с. Сохрани открытые документы.",60u64.saturating_sub(elapsed)),w::T_TEXT,false);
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
            if !self.posts && !data.rows.is_empty() {
                let height = 172. + 142. * data.rows.len().min(5) as f32;
                ui.set_min_height(height.min((ctx.content_rect().height()-74.).max(100.)));
            }
            ui.horizontal_wrapped(|ui|{
                if editor.is_some() {
                    let mut tab=usize::from(self.posts);
                    w::seg_fit(ui,p,"queue-tabs",&["Экспорт","Публикации"],&mut tab);
                    self.posts=tab==1;
                }else{w::title(ui,p,crate::t("Очередь экспорта"),w::T_TITLE);}
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    if w::button(ui,p,"Закрыть",Kind::Soft).clicked(){self.open=false;}
                });
            });
            if self.posts && let Some(ed)=editor.as_deref_mut() {
                ed.publications_panel(ui,p);
                return;
            }
            w::wrap(ui,p,data.summary(),w::T_TEXT,false);
            if !data.warning.is_empty() {
                warning(ui,p,&data.warning);
                let retry=if data.unread {crate::t("Повторить чтение")} else {crate::t("Повторить сохранение")};
                if w::button(ui,p,retry,Kind::Soft).clicked() {action=Some(Action::RetryStorage);}
                if data.unread {return;}
            }
            if data.recovery {
                w::wrap(ui,p,crate::t("FastClipper закрылся во время экспорта. Выбери действие для каждой прерванной задачи. Остальная очередь ждёт."),w::T_TEXT,false);
            }
            if data.rows.is_empty() {
                ui.add_space(w::GAP_L);
                w::wrap(ui,p,crate::t("Открой клип в редакторе и нажми «Экспорт». Пока видео сохраняется, можно продолжать монтаж."),w::T_TEXT,true);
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
                    && w::button(ui,p,"Убрать завершённые",Kind::Soft).on_hover_text(crate::t("Файлы останутся на диске")).clicked() {action=Some(Action::Clear);}
            });
            if data.active()>0 && data.warning.is_empty() && data.rejected==0 {
                ui.horizontal_wrapped(|ui|{
                    let before=self.shutdown;
                    w::toggle(ui,p,&mut self.shutdown);
                    if self.shutdown && !before {self.epoch=queue.view.shutdown_epoch.load(Ordering::Acquire);}
                    w::label(ui,p,crate::t("Выключить ПК после успешного экспорта"),w::T_HINT,false);
                });
                if self.shutdown {
                    w::wrap(ui,p,crate::t("После завершения будет 60 секунд на отмену. Сохрани работу в других программах."),w::T_HINT,true);
                }
            }
            if self.confirm_cancel {
                w::wrap(ui,p,crate::t("Отменить обработку всех клипов? Проверенные фрагменты будут удалены. Исходники и готовые файлы останутся."),w::T_TEXT,false);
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
    let label=if name.trim().is_empty() { crate::t("Без названия") } else { name };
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
        if let Some(part)=s.fragment {info+=&crate::tf!(" · фрагмент {}/{}",part.index+1,part.count);}
        if let Some((frame,count))=s.frames {info+=&crate::tf!(" · кадр {frame}/{count}");}
        if let Some(encoder)=s.encoder {info+=&format!(" · {encoder}");}
        if let Some(fps)=s.fps {info+=&crate::tf!(" · {fps:.1} кадр/с");}
        if let Some(idle)=s.stalled {
            info+=&crate::tf!(" · нет новых данных {}",clock(idle as f64));
        } else if s.stage==Stage::Encode {
            let left=row.left(Some(s),history);
            if left>0. {info+=&format!(" · ≈ {}",clock(left));}
        } else if let Some(left)=s.remaining {info+=&crate::tf!(" · этап ≈ {}",clock(left as f64));}
    } else if r.status==Status::Waiting {
        let estimate=history.estimate(spec);
        info+=&format!(" · ≈ {} · ≈ {}",size(estimate.bytes),clock(estimate.seconds));
    }
    w::wrap(ui,p,info,w::T_HINT,true);
    if let Some(snapshot)=&snap && (snapshot.fraction>0. || snapshot.frames.is_some()) {
        let fraction=if snapshot.stage==Stage::Encode {row.encoded(Some(snapshot))} else {snapshot.fraction};
        let caption=match snapshot.stage {
            Stage::Encode => crate::t("Видео"),
            Stage::Analyze => crate::t("Анализ"),
            Stage::Captions => crate::t("Субтитры"),
            Stage::Verify => crate::t("Проверка"),
            _ => crate::t("Этап"),
        };
        let label=if fraction>=0.99 {crate::tf!("{caption} · завершаю")} else {format!("{caption} · {:.0}%",(fraction*100.).floor())};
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
            if r.review.is_some() && Path::new(path).is_absolute() && ui.link(crate::t("Показать в папке")).clicked(){
                crate::app::reveal(path);
            }
        }
    }
    if matches!(r.status,Status::Interrupted|Status::Paused|Status::Failed){
        let hint=if r.resumable() {
            crate::t("Проверю сохранённые фрагменты. Повреждённые или незаконченные участки обработаю заново.")
        } else {crate::t("Один проход. Придётся заново закодировать клип. Монтаж и результаты анализа сохранены.")};
        w::wrap(ui,p,hint,w::T_HINT,true);
    }
    ui.horizontal_wrapped(|ui|{
        match r.status {
            Status::Running if snap.as_ref().is_some_and(|s|s.stage!=Stage::Publish)=>{
                if w::button(ui,p,"Пауза",Kind::Soft).on_hover_text(if r.resumable() {crate::t("Сохранятся проверенные фрагменты")} else {crate::t("Возобновление запустит кодирование с начала")}).clicked(){choice=Some(Action::Pause(id));}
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
                let restart=if r.status==Status::Failed && !r.resumable() {crate::t("Повторить")} else {crate::t("С начала")};
                if w::button(ui,p,restart,if r.resumable(){Kind::Soft}else{Kind::Accent})
                    .on_hover_text(crate::t("Обработать весь клип за один проход")).clicked(){choice=Some(Action::Restart(id));}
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
            w::button(ui,p,"Отменить",Kind::Danger).on_hover_text(crate::t("Не затрагивает исходник или готовые файлы")).clicked(){choice=Some(Action::Cancel(id));}
        if r.status.removable() && w::button(ui,p,if r.status==Status::Interrupted{"Удалить задачу"}else{"Убрать"},Kind::Soft)
            .on_hover_text(crate::t("Удалить запись и временные фрагменты. Готовые видео останутся")).clicked(){choice=Some(Action::Remove(id));}
    });
    if missing_outputs.contains(&id){warning(ui,p,crate::t("Файл недоступен. Проверь диск или папку экспорта."));}
    choice
}

/// No delayed OS shutdown is scheduled until the visible, cancellable
/// countdown has elapsed. Test and portable profiles cannot power off a PC.
pub(crate) fn request_shutdown()->Result<(),String> {
    if cfg!(test) || !cfg!(windows) || std::env::var_os("FC_TEST").is_some() || std::env::var_os("FC_PROFILE_DIR").is_some() {
        return Err(crate::t("В тестовом профиле выключение компьютера отключено.").into());
    }
    let system=std::env::var_os("SystemRoot").map(PathBuf::from).ok_or(crate::t("Не найдена системная папка Windows."))?;
    let mut command=std::process::Command::new(system.join("System32").join("shutdown.exe"));
    ff::hide(&mut command);
    command.args(["/s","/t","0"]).spawn().map(|_|()).map_err(|_|crate::t("Windows не приняла запрос на выключение.").into())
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
    fn toolbar_uses_the_current_language_with_or_without_jobs() {
        use crate::i18n::{self, Language};
        i18n::set(Language::En);
        assert_eq!(Panel::nav_caption(0, false), "Queue");
        assert_eq!(Panel::nav_caption(3, false), "Queue · 3");
        assert_eq!(Panel::nav_caption(1250, false), "Queue · 999+");
        assert_eq!(Panel::nav_caption(3, true), "3");
        i18n::set(Language::Ru);
        assert_eq!(Panel::nav_caption(0, false), "Очередь");
        assert_eq!(Panel::nav_caption(3, false), "Очередь · 3");
    }

    #[test]
    fn share_pickers_fit_the_preview_column_in_both_languages() {
        use crate::i18n::{self,Language};
        let ctx=Context::default();
        w::setup_fonts(&ctx);
        for language in [Language::En,Language::Ru] {
            i18n::set(language);
            for (width,theme) in [(211.,"dark"),(240.,"glass_light"),(320.,"glass_dark")] {
                let p=w::palette(theme);
                w::apply_style(&ctx,&p);
                let mut options=Options::default();
                let mut used=0.;
                let mut out=ctx.run_ui(Default::default(),|ui|{
                    ui.set_width(width);
                    share_options(ui,&p,&mut options);
                    used=ui.min_rect().width();
                });
                out.textures_delta.clear();
                assert!(used<=width+1.,"{language:?} / {theme} used {used} of {width}");
                assert_eq!(options,Options::default());
            }
        }
    }

    #[test]
    fn share_preflight_keeps_automatic_rendering_behind_both_checks() {
        let queue=Queue::default();
        let request=testkit::request(Path::new("share"),"auto");
        let spec=forecast::Spec::from(&request);
        let estimate=forecast::History::default().estimate(&spec);
        let (sender,receiver)=crossbeam_channel::bounded(1);
        let mut pre=Preflight{request,receiver,checked:None,privacy_review:true,
            privacy_checked:false,share_started:None};
        let ctx=Context::default();
        w::setup_fonts(&ctx);
        let p=w::palette("dark");
        let render=|pre:&mut Preflight,phase| {
            let mut start=false;
            let mut out=ctx.run_ui(Default::default(),|ui|{
                ui.set_width(211.);
                start|=pre.share_settings(ui,&p,&queue,phase);
            });
            out.textures_delta.clear();
            start
        };
        assert!(!render(&mut pre,SharePhase::Auto));
        let space=forecast::Space{output:Some(0),temp:None,fragments:None,issue:Some("Disk full".into())};
        assert!(sender.send(Ok((spec,estimate,space))).is_ok());
        pre.privacy_checked=true;
        assert!(!render(&mut pre,SharePhase::Auto));
        let Some(Ok((_,_,space)))=pre.checked.as_mut() else { panic!("missing precheck") };
        space.issue=None;
        pre.privacy_checked=false;
        assert!(!render(&mut pre,SharePhase::Auto));
        pre.privacy_checked=true;
        assert!(render(&mut pre,SharePhase::Auto));
        pre.mark_share_started();
        assert!(!render(&mut pre,SharePhase::Auto));
        assert!(!render(&mut pre,SharePhase::Rendering));
        let saved=pre.request.edit.output;
        pre.request.edit.output.quality=Quality::High;
        assert!(pre.share_changed());
        for phase in [SharePhase::Rendering,SharePhase::Ready,SharePhase::Failed] {
            assert!(!render(&mut pre,phase),"applying new settings requires a click");
        }
        pre.request.edit.output=saved;
        assert!(!pre.share_changed());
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
        let mut check=Preflight{request,receiver,checked:None,privacy_review:false,privacy_checked:false,share_started:None};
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
