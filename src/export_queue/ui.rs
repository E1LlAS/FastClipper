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

fn format_field(ui:&mut Ui, p:&Pal, options:&mut Options) {
    let mut format=ExportFormat::ALL.iter().position(|v|*v==options.format).unwrap_or_default();
    w::label(ui,p,crate::t("Формат"),w::T_HINT,true);
    if w::seg_fit(ui,p,"export_file_format",&["MP4","MOV","MKV"],&mut format) {options.format=ExportFormat::ALL[format];}
}

fn resolution_field(ui:&mut Ui, p:&Pal, options:&mut Options) {
    let mut resolution=RESOLUTIONS.iter().position(|v|*v==options.resolution).unwrap_or_default();
    w::label(ui,p,crate::t("Разрешение по короткой стороне"),w::T_HINT,true);
    if w::seg_fit(ui,p,"export_resolution",&RESOLUTION_NAMES,&mut resolution) {options.resolution=RESOLUTIONS[resolution];}
}

fn quality_field(ui:&mut Ui, p:&Pal, options:&mut Options) {
    let mut quality=QUALITIES.iter().position(|v|*v==options.quality).unwrap_or(1);
    w::label(ui,p,crate::t("Качество"),w::T_HINT,true);
    if w::seg_fit(ui,p,"export_quality",&QUALITY_NAMES,&mut quality) {options.quality=QUALITIES[quality];}
}

pub(crate) fn option_fields(ui:&mut Ui,p:&Pal, options:&mut Options) {
    format_field(ui,p,options);
    resolution_field(ui,p,options);
    quality_field(ui,p,options);
}

fn submit_title(format:ExportFormat, queued:bool, paired:bool) -> &'static str {
    if queued { return "Добавить в очередь"; }
    if paired { return "Экспортировать два файла"; }
    match format {
        ExportFormat::Mp4 => "Экспортировать MP4",
        ExportFormat::Mov => "Экспортировать MOV",
        ExportFormat::Mkv => "Экспортировать MKV",
    }
}

fn warning(ui:&mut Ui,p:&Pal,message:&str){
    ui.add(egui::Label::new(RichText::new(message).font(w::f(w::T_HINT)).color(p.danger)).wrap());
}

fn dialog(ctx:&Context,p:&Pal,id:&'static str,width:f32,contents:impl FnOnce(&mut Ui,f32))->bool {
    placed_dialog(ctx, p, id, width, None, contents).0
}

fn placed_dialog(
    ctx: &Context, p: &Pal, id: &'static str, width: f32, top: Option<f32>,
    contents: impl FnOnce(&mut Ui, f32),
) -> (bool, f32) {
    let area_id = egui::Id::unique(id);
    let bounds = ctx.content_rect();
    let mut area = egui::Modal::default_area(area_id);
    let mut height = bounds.height() - 74.;
    if let Some(y) = top {
        area = area.anchor(egui::Align2::CENTER_TOP, egui::vec2(0., y - bounds.top()));
        height = height.min(bounds.bottom() - y - 56.);
    }
    let modal = egui::Modal::new(area_id).area(area).backdrop_color(w::backdrop(p))
        .frame(w::card(p).inner_margin(18)).show(ctx, |ui| {
            ui.set_width(width.min((bounds.width() - 62.).max(200.)));
            contents(ui, height.max(100.));
        });
    (modal.should_close(), modal.response.rect.top())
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
    translation_gaps:usize,
    privacy_review:bool,
    privacy_checked:bool,
    details:bool,
}

impl Preflight {
    pub fn new(request:Request,queue:&Queue)->Self {
        let receiver=Self::check(&request,queue);
        let privacy_review=request.edit.privacy_needs_review();
        let translation_gaps=request.edit.exported_translation_gaps();
        Self{request,receiver,checked:None,translation_gaps,privacy_review,privacy_checked:false,details:false}
    }

    fn check(request:&Request,queue:&Queue)->Receiver<Precheck>{
        let (mut spec,other)=if request.paired {
            let pair=request.clone().jobs();
            let (vertical,wide)=if pair[0].edit.portrait_canvas(){(&pair[0],&pair[1])}else{(&pair[1],&pair[0])};
            (forecast::Spec::from(vertical),Some(forecast::Spec::from(wide)))
        }else{(forecast::Spec::from(request),None)};
        let folder=request.output_folder();
        let data=queue.dashboard();
        let (tx,rx)=crossbeam_channel::bounded(1);
        std::thread::spawn(move || {
            let result=(||{
                let folder=folder?;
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

    fn can_enqueue(&self, checks_passed: bool) -> bool {
        checks_passed && (!self.privacy_review || self.privacy_checked)
    }

    fn set_folder(&mut self, folder:PathBuf, ctx:&Context, queue:&Queue) {
        let current=self.request.output_folder();
        if current.as_ref().ok()!=Some(&folder) {
            self.request.directory=folder;
            self.request.exact_directory=true;
            // Replacing the receiver also discards late results for the old disk.
            self.recheck(ctx,queue);
        }
    }

    fn folder_row(&mut self, ui:&mut Ui, p:&Pal, queue:&Queue) {
        let path=self.request.output_folder()
            .unwrap_or_else(|_|self.request.directory.clone());
        let folder=path.to_string_lossy();
        w::label(ui,p,crate::t("Папка сохранения"),w::T_HINT,true);
        let change=ui.allocate_ui_with_layout(egui::vec2(ui.available_width(),w::CTL_H),
            egui::Layout::right_to_left(egui::Align::Center),|ui|{
            let change=w::button(ui,p,"Изменить",Kind::Soft)
                .on_hover_text(crate::t("Выбрать папку только для этого экспорта")).clicked();
            let short=crate::app::fit_text(ui.painter(),&folder,w::f(w::T_TEXT),ui.available_width()-2.,true);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center),|ui|{
                w::label(ui,p,short,w::T_TEXT,false).on_hover_text(folder.as_ref());
            });
            change
        }).inner;
        if change && let Some(path)=rfd::FileDialog::new()
            .set_title(crate::t("Папка для этого экспорта"))
            .set_directory(if path.is_dir() { &path } else { &self.request.directory }).pick_folder() {
            self.set_folder(path,ui.ctx(),queue);
        }
    }

    pub fn show(&mut self,ctx:&Context,p:&Pal,queue:&Queue,duplicate:bool)->Option<bool>{
        self.poll_check(ctx);
        let status=queue.dashboard();
        let queued=status.paused || status.recovery || status.limit==0 || status.active()!=0 || queue.is_busy();
        let mut answer=None;
        let close=dialog(ctx,p,"export_preflight",510.,|ui,height|{
            let caption=if duplicate {"Уже в очереди"} else {submit_title(self.request.edit.output.format,queued,self.request.paired)};
            let footer=w::modal_footer_space(ui,&[crate::t(caption),crate::t("Проверить заново"),crate::t("Отмена")]);
            let can_start=w::modal_scroll((height-footer).max(64.)).id_salt("export_preflight")
                .auto_shrink([false,true]).show(ui,|ui|{
                w::title(ui,p,crate::t("Экспорт клипа"),w::T_TITLE);
                let name=self.request.title();
                ui.add(egui::Label::new(RichText::new(&name).font(w::f(w::T_TEXT)).color(p.muted)).truncate()).on_hover_text(name);
                if let Some(Ok((spec,estimate,_)))=&self.checked {
                    let (x,y)=spec.size;
                    let dimensions=if self.request.paired { crate::tf!("{x} × {y} и {y} × {x}") } else {format!("{x} × {y}")};
                    w::title(ui,p,format!("{} · {dimensions} · {} · ≈ {}",spec.format.extension().to_uppercase(),
                        crate::app::media_duration(spec.duration),size(estimate.bytes)),w::T_TEXT);
                } else {
                    w::label(ui,p,crate::t("Размер файла уточняется…"),w::T_TEXT,true);
                }
                ui.add_space(w::GAP_XS);
                let before=self.request.edit.output;
                format_field(ui,p,&mut self.request.edit.output);
                quality_field(ui,p,&mut self.request.edit.output);
                self.folder_row(ui,p,queue);
                let more=if self.details {"Свернуть"} else {"Дополнительно"};
                if w::setup_link(ui,p,more).clicked() {
                    self.details=!self.details;
                }
                let mut pair_changed=false;
                if self.details {
                    resolution_field(ui,p,&mut self.request.edit.output);
                    pair_changed=w::check(ui,p,&mut self.request.paired,"Два файла · 9:16 и 16:9")
                        .on_hover_text(crate::t("Добавить обе версии в очередь. Каждую можно поставить на паузу или отменить отдельно.")).changed();
                    if let Some(Ok((spec,estimate,space)))=&self.checked {
                        w::wrap(ui,p,crate::tf!("30 кадр/с · H.264 · {} · ≈ {}",spec.encoder,clock(estimate.seconds)),w::T_TEXT,false);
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
                }
                if pair_changed {
                    self.privacy_checked=false;
                    self.privacy_review=self.request.edit.privacy_needs_review() || (self.request.paired &&
                        (!self.request.edit.studio.privacy.areas.is_empty() || !self.request.edit.blurs.is_empty()));
                }
                if pair_changed || before!=self.request.edit.output {
                    self.recheck(ctx,queue);
                }
                // A collapsed details section must never conceal a second file,
                // a privacy warning, a failed check or an intentionally paused queue.
                if self.request.paired {
                    w::wrap(ui,p,self.request.pair_hint(),w::T_HINT,true);
                    if let Some(note)=self.request.pair_camera_note() {
                        w::wrap(ui,p,note,w::T_HINT,true);
                    }
                }
                if self.translation_gaps > 0 {
                    let n = self.translation_gaps;
                    warning(ui,p,&crate::tf!("Без перевода · {n}. В этих фразах на видео будет оригинал."));
                }
                self.review_masks(ui,p);
                if status.recovery {
                    w::wrap(ui,p,crate::t("Открой «Очередь → Экспорт» и выбери действие для каждой прерванной задачи."),w::T_HINT,false);
                } else if status.paused {
                    w::wrap(ui,p,crate::t("Для запуска выбери «Очередь → Экспорт → Продолжить очередь»."),w::T_HINT,false);
                }
                self.checks_passed(ui,p)
            }).inner;
            ui.add_space(w::GAP_S);
            ui.horizontal_wrapped(|ui|{
                let title=if duplicate {"Уже в очереди"} else {submit_title(self.request.edit.output.format,queued,self.request.paired)};
                let submit=ui.add_enabled_ui(!duplicate && self.can_enqueue(can_start),|ui|w::button(ui,p,title,Kind::Accent)).inner;
                if duplicate {
                    submit.on_disabled_hover_text(crate::t("Такая задача уже есть в очереди."));
                } else if submit.clicked() {answer=Some(true);}
                if !can_start && self.checked.is_some() && w::button(ui,p,"Проверить заново",Kind::Soft).clicked(){
                    self.recheck(ctx,queue);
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
        // The worker can commit a segment before the counter on this
        // snapshot advances. A cancellation discards it even while pausing.
        let in_flight = kind == Discard::Cancel && matches!(row.status, Status::Running | Status::Pausing);
        if !row.resumable() || !(interrupted || in_flight || (row.status==Status::Waiting && row.saved_frames>0)) {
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

// Keep the window and list anchored while the active batch finishes.
// A new visit, batch, screen size or row count gets a fresh centered layout.
#[derive(Clone, Copy)]
struct ExportPlacement {
    screen: egui::Rect,
    batch: u64,
    count: usize,
    top: f32,
    header: f32,
}

#[derive(Default)]
pub(crate) struct Panel {
    pub open:bool,
    pub(crate) recordings:crate::app::RecordingQueue,
    show_recordings:bool,
    placement: Option<ExportPlacement>,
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

    pub(crate) fn with_recordings(recordings:crate::app::RecordingQueue)->Self {
        Self{recordings,..Self::default()}
    }

    pub(crate) fn focus_recordings(&mut self) {
        self.open = true;
        self.show_recordings = true;
        self.placement = None;
        self.confirm_cancel = false;
    }

    pub(crate) fn focus_exports(&mut self) {
        self.open = true;
        self.show_recordings = false;
        self.placement = None;
        self.recordings.clear_picker();
    }

    // Both sizes are stable across changes to the task count. The smaller
    // one can trade the decorative icon for the full text and counter.
    pub fn nav_widths(ui:&Ui)->(f32,f32) {
        let measure=|label:&str| ui.painter().layout_no_wrap(
            crate::t(label).into(),w::fb(w::T_HINT),egui::Color32::WHITE,
        ).size().x.ceil();
        let counted=measure("Очередь · 999+");
        ((counted+16.).max(measure("Очередь")+44.),counted+44.)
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
        let count=data.active().saturating_add(self.recordings.active());
        let label = Self::nav_caption(count, width <= Self::NAV_WIDTH);
        let (rect,response)=ui.allocate_exact_size(egui::vec2(width,w::CTL_H),egui::Sense::click());
        w::paint_named_button_frame(ui,p,rect,&response,&crate::tf!("Очередь, задач {count}"),Kind::Soft,true);
        let rect=w::painted_rect(ui,p,&response,rect);
        let export_issue = data.needs_attention();
        let ink=if export_issue || self.recordings.needs_attention() {p.danger} else {p.text};
        let text=ui.painter().layout_no_wrap(label,w::fb(w::T_HINT),ink);
        let show_icon=text.mesh_bounds.width()+38. <= width;
        // The translucent toolbar follows its label ink, independent of the wallpaper.
        let glyph=if p.glass || ink==p.danger { ink } else {
            w::accent_glyph_between(p,ink,p.soft,p.soft_hover,p.soft,false)
        };
        if show_icon {
            let point=rect.center()-egui::vec2((text.mesh_bounds.width()+6.)*0.5,0.);
            w::icon_hover_for(ui,point,'\u{e6ac}',18.,glyph,response.id,response.hovered()||response.has_focus());
        }
        let top = w::label_top(ui.painter(), &text, rect.center().y);
        let offset=if show_icon {12.} else {0.};
        ui.painter().galley(egui::pos2(rect.center().x+offset-text.mesh_bounds.center().x,top),text,ink);
        if response.on_hover_ui(|ui|{
            if self.recordings.visible() {
                w::title(ui,p,crate::t("Очередь записей"),w::T_TEXT);
                w::wrap(ui,p,self.recordings.summary(),w::T_HINT,false);
                ui.add_space(w::GAP_S);
            }
            w::title(ui,p,crate::t("Очередь экспорта"),w::T_TEXT);
            w::wrap(ui,p,data.summary(),w::T_HINT,false);
        }).clicked() {
            self.open=true;
            self.placement = None;
            self.show_recordings = !export_issue
                && (self.recordings.needs_attention() || self.recordings.active() > 0 || data.rows.is_empty()
                    || self.recordings.visible() && data.active() == 0);
        }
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
        if data.recovery && !self.recovery_shown { self.focus_exports(); }
        if self.recordings.active()>0 {self.shutdown=false;}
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
        if !self.open {
            self.placement = None;
            self.discard = None;
            self.confirm_cancel = false;
            self.recordings.clear_picker();
            return false;
        }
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
        let active = data.active() > 0;
        if active || self.recordings.active()>0 {ctx.request_repaint_after(Duration::from_millis(350));}
        if !active { self.confirm_cancel = false; }
        let screen = ctx.content_rect();
        let held = self.placement.filter(|last| !self.show_recordings && !active
            && last.screen == screen && last.batch == data.batch && last.count == data.rows.len());
        let mut action=None;
        let mut header = 0.;
        let (close, top) = placed_dialog(ctx, p, "export_queue", 740., held.map(|last| last.top), |ui,height|{
            // Only the list scrolls. Adding work and switching queues stay
            // available even at the bottom of a long history.
            let top = ui.cursor().top();
            let tabs = ["Записи", "Экспорт"];
            let wide = w::seg_width(ui, &tabs) + w::button_width(ui, "Добавить запись")
                + w::button_width(ui, "Закрыть") + 2. * ui.spacing().item_spacing.x <= ui.available_width();
            ui.horizontal(|ui|{
                let mut tab = usize::from(!self.show_recordings);
                if w::seg_stationary(ui, p, "queue_kind", &tabs, &mut tab, 12.) {
                    self.show_recordings = tab == 0;
                    self.confirm_cancel = false;
                    self.recordings.clear_picker();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    if w::button(ui,p,"Закрыть",Kind::Soft).clicked(){self.open=false;}
                    if self.show_recordings && wide { self.recordings.add_button(ui, p); }
                });
            });
            if self.show_recordings && !wide { self.recordings.add_button(ui, p); }
            if self.show_recordings { self.recordings.picker_row(ui, p); }
            let remaining = (height - (ui.cursor().top() - top)).max(48.);
            w::modal_scroll(remaining).id_salt(("queue_rows", self.show_recordings))
                .auto_shrink([false,true]).show(ui, |ui| {
                    if self.show_recordings {
                        if self.recordings.active() > 0 {
                            let h = 98. + 70. * self.recordings.active().min(6) as f32;
                            ui.set_min_height(h.min(remaining));
                        }
                        self.recordings.ui(ui,p);
                        return;
                    }
                    const HEADER: f32 = 100.;
                    const ROW: f32 = 98.;
                    let summary_top = ui.cursor().top();
                    if active {
                        let h = HEADER + ROW * data.rows.len().min(5) as f32;
                        ui.set_min_height(h.min(remaining));
                    }
                    let can_clear = data.rows.iter().any(|r| matches!(r.record.status, Status::Done | Status::Cancelled));
                    if !active && can_clear && !data.unread {
                        ui.horizontal_wrapped(|ui| {
                            w::label(ui, p, data.summary(), w::T_TEXT, false);
                            if clear_finished(ui, p) { action = Some(Action::Clear); }
                        });
                        // Finish the visible progress track before returning to compact history.
                        if held.is_some() && data.warning.is_empty() && data.rejected == 0
                            && data.rows.iter().any(|r| r.record.batch == data.batch)
                            && data.rows.iter().filter(|r| r.record.batch == data.batch).all(|r| r.record.status == Status::Done)
                        {
                            ui.horizontal(|ui| {
                                w::label(ui, p, "100%", w::T_HINT, true);
                                w::queue_progress(ui, p, 1.);
                            });
                            ui.add_space(w::GAP_XS);
                        }
                    } else {
                        w::wrap(ui,p,data.summary(),w::T_TEXT,false);
                    }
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
                    if active {
                        ui.horizontal_wrapped(|ui| {
                            let (label, kind) = if data.paused { ("Продолжить очередь", Kind::Accent) }
                                else { ("Пауза очереди", Kind::Soft) };
                            let width = w::button_width(ui, "Продолжить очередь").max(w::button_width(ui, "Пауза очереди"));
                            if w::button_sized(ui, p, label, kind, width).clicked() {
                                action = Some(Action::PauseAll(!data.paused));
                            }
                            if w::button(ui,p,"Отменить все",Kind::Danger).clicked(){self.confirm_cancel=true;}
                            if can_clear && clear_finished(ui, p) { action = Some(Action::Clear); }
                        });
                    }
                    if data.active()>0 && self.recordings.active()>0 {
                        w::wrap(ui,p,crate::t("Автовыключение недоступно, пока в очереди есть записи."),w::T_HINT,true);
                    } else if data.active()>0 && data.warning.is_empty() && data.rejected==0 {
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
                    header = ui.cursor().top() - summary_top;
                    if let Some(before) = held.filter(|_| data.warning.is_empty() && data.rejected == 0) {
                        ui.add_space((before.header - header).clamp(0., w::CTL_H));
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
                    // If the whole batch fits, completed items need not jump past their neighbours.
                    // Keep interrupted work first and favour running jobs in long lists.
                    let batch_len = data.rows.iter().filter(|r| r.record.batch == data.batch).count();
                    let keep_batch = (active || held.is_some()) && HEADER + ROW * batch_len as f32 <= remaining;
                    let current = |r: &Row| r.record.status.live() || (keep_batch && r.record.batch == data.batch);
                    for row in data.rows.iter().filter(|r|r.record.status==Status::Interrupted)
                        .chain(data.rows.iter().filter(|r|current(r) && r.record.status!=Status::Interrupted))
                        .chain(data.rows.iter().rev().filter(|r|!current(r))) {
                        if row.record.status==Status::Waiting {following-=1;}
                        ui.separator();
                        // A press on pause must not be released as a click on Open.
                        ui.push_id((row.record.id, row.record.status.live()),|ui|{
                            if let Some(choice)=row_ui(ui,p,row,&data.history,previous,following>0,&mut self.missing_outputs){action=Some(choice);}
                        });
                        previous|=row.record.status==Status::Waiting;
                    }
                });
        });
        if close {self.open=false;}
        self.placement = if self.show_recordings || !self.open {
            None
        } else if active {
            Some(ExportPlacement { screen, batch: data.batch, count: data.rows.len(), top, header })
        } else { held };
        if !self.open {
            self.confirm_cancel=false;
            self.discard=None;
            self.recordings.clear_picker();
            return false;
        }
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

fn stage_has_progress(s: &Snapshot) -> bool {
    s.stage == Stage::Encode || s.fraction > 0. || s.frames.is_some()
}

#[test]
fn gate31_encoding_progress_is_visible_before_the_first_frame() {
    let progress = Progress::default();
    assert!(!stage_has_progress(&progress.snapshot()));
    progress.begin(Stage::Encode);
    assert!(stage_has_progress(&progress.snapshot()));
    progress.begin(Stage::Verify);
    assert!(!stage_has_progress(&progress.snapshot()));
    progress.fraction(0.25);
    assert!(stage_has_progress(&progress.snapshot()));
}

fn clear_finished(ui: &mut Ui, p: &Pal) -> bool {
    trailing_button(ui, p, "Убрать завершённые", Kind::Soft)
        .on_hover_text(crate::t("Файлы останутся на диске"))
        .clicked()
}

/// Keep dismissal away from playback, pause and reorder targets. On a
/// very narrow window the wrapped layout can still move it to a new line.
fn trailing_button(ui: &mut Ui, p: &Pal, label: &str, kind: Kind) -> egui::Response {
    let space = ui.available_size_before_wrap().x - w::button_width(ui, label);
    if space > 0. { ui.add_space(space.floor()); }
    w::button(ui, p, label, kind)
}

/// Share the action line with progress. Reserve room for cancellation before
/// drawing the bar, so updates cannot push other controls into the next row.
fn running_progress(ui: &mut Ui, p: &Pal, row: &Row, status: &str, measured: Option<&Snapshot>, cancel: bool) {
    let gap = ui.spacing().item_spacing.x;
    let reserve = if cancel { w::button_width(ui, "Отменить") + gap } else { 0. };
    let width = (ui.available_size_before_wrap().x - reserve - 1.).floor();
    // In a very narrow window keep the controls usable and the stage visible.
    if width < 24. {
        return;
    }
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(egui::vec2(width, w::CTL_H), layout, |ui| {
        if let Some(snapshot) = measured {
            let fraction = if snapshot.stage == Stage::Encode {
                row.encoded(Some(snapshot))
            } else {
                snapshot.fraction
            };
            let percent = (fraction * 100.).floor().clamp(0., 99.);
            let label = format!("{percent:.0}%");
            let hint = if fraction >= 0.99 {
                let caption = status;
                crate::tf!("{caption} · завершаю")
            } else {
                format!("{status} · {label}")
            };
            let font = w::f(w::T_HINT);
            let number = ui.painter().layout_no_wrap("99%".into(), font.clone(), p.muted).size().x.ceil() + 4.;
            if width >= number + gap + 28. {
                ui.add_sized(egui::vec2(number, w::CTL_H),
                    egui::Label::new(RichText::new(label).font(font).color(p.muted)).truncate()
                ).on_hover_text(hint);
                w::queue_progress(ui, p, fraction.min(0.99) as f32);
            } else {
                ui.add(egui::Label::new(RichText::new(label).font(font).color(p.muted)).truncate())
                    .on_hover_text(hint);
            }
        } else {
            ui.add(egui::Spinner::new().size(14.).color(w::mark(p)));
            if ui.available_width() > 24. {
                ui.add(egui::Label::new(RichText::new(status).font(w::f(w::T_HINT)).color(p.muted)).truncate())
                    .on_hover_text(status);
            }
        }
    });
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
    let measured = snap.as_ref().filter(|s| stage_has_progress(s));
    let waiting_for_measurement = r.status.running() && measured.is_none();
    let mut info=format!("{} · {} × {} · {}",spec.format.extension().to_uppercase(),spec.size.0,spec.size.1,crate::app::media_duration(spec.duration));
    if !waiting_for_measurement {
        info = format!("{status} · {info}");
    }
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
    if r.status == Status::Paused {
        info.push_str(" · ");
        info.push_str(if r.resumable() {
            crate::t("При продолжении проверю готовые фрагменты")
        } else {
            crate::t("Кодирование начнётся заново")
        });
    }
    w::wrap(ui,p,info,w::T_HINT,true);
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
    if matches!(r.status,Status::Interrupted|Status::Failed){
        let hint=if r.resumable() {
            crate::t("Проверю сохранённые фрагменты. Повреждённые или незаконченные участки обработаю заново.")
        } else {crate::t("Один проход. Придётся заново закодировать клип. Монтаж и результаты анализа сохранены.")};
        w::wrap(ui,p,hint,w::T_HINT,true);
    }
    ui.horizontal_wrapped(|ui|{
        let slot = w::button_width(ui, "Пауза").max(w::button_width(ui, "Продолжить"));
        match r.status {
            Status::Running if snap.as_ref().is_some_and(|s|s.stage!=Stage::Publish)=>{
                if w::button_sized(ui,p,"Пауза",Kind::Soft,slot).on_hover_text(if r.resumable() {crate::t("Сохранятся проверенные фрагменты")} else {crate::t("Возобновление запустит кодирование с начала")}).clicked(){choice=Some(Action::Pause(id));}
            }
            Status::Waiting=>{
                if w::button_sized(ui,p,"Пауза",Kind::Soft,slot).clicked(){choice=Some(Action::Pause(id));}
                if up || down {
                    if w::button_dim(ui,p,"↑",Kind::Soft,up,true).on_hover_text(crate::t("Выше")).clicked() && up {
                        choice=Some(Action::Move(id,true));
                    }
                    if w::button_dim(ui,p,"↓",Kind::Soft,down,true).on_hover_text(crate::t("Ниже")).clicked() && down {
                        choice=Some(Action::Move(id,false));
                    }
                }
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
                if r.resumable() && w::button_sized(ui,p,if r.status==Status::Failed{"Повторить"}else{"Продолжить"},Kind::Accent,slot).clicked(){
                    choice=Some(Action::Continue(id));
                }
                let restart=if r.status==Status::Failed && !r.resumable() {crate::t("Повторить")} else {crate::t("С начала")};
                if w::button_sized(ui,p,restart,if r.resumable(){Kind::Soft}else{Kind::Accent},if r.resumable(){0.}else{slot})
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
        let cancel = matches!(r.status,Status::Waiting|Status::Running|Status::Paused|Status::Pausing)
            && !snap.as_ref().is_some_and(|s|s.stage==Stage::Publish);
        if r.status.running() {
            running_progress(ui, p, row, status, measured, cancel);
        }
        if cancel &&
            trailing_button(ui,p,"Отменить",Kind::Danger).on_hover_text(crate::t("Не затрагивает исходник или готовые файлы")).clicked(){choice=Some(Action::Cancel(id));}
        if r.status.removable() && trailing_button(ui,p,if r.status==Status::Interrupted{"Удалить задачу"}else{"Убрать"},Kind::Soft)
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
    fn export_action_matches_format_file_count_and_queue_state() {
        for (format,label) in [
            (ExportFormat::Mp4, "Экспортировать MP4"),
            (ExportFormat::Mov, "Экспортировать MOV"),
            (ExportFormat::Mkv, "Экспортировать MKV"),
        ] {
            assert_eq!(submit_title(format, false, false), label);
            assert_eq!(submit_title(format, true, false), "Добавить в очередь");
            assert_eq!(submit_title(format, false, true), "Экспортировать два файла");
            assert_eq!(submit_title(format, true, true), "Добавить в очередь");
        }
    }

    #[test]
    fn export_folder_is_per_request_and_replaces_outdated_disk_checks() {
        let folder=testkit::temporary();
        let queue=Queue::default();
        let mut original=testkit::request(&folder.0,"folder-choice");
        original.clip.login="studio".into();
        original.paired=true;
        let root=original.directory.clone();
        let (sender,receiver)=crossbeam_channel::bounded(1);
        let mut pre=Preflight {
            request:original.clone(), receiver, checked:Some(Err("previous disk".into())),translation_gaps:0,
            privacy_review:true,privacy_checked:false,details:false,
        };
        let ctx=Context::default();
        pre.set_folder(root.join("studio"),&ctx,&queue);
        assert_eq!(pre.request.directory,root);
        assert!(pre.checked.is_some());
        let next=folder.0.join("new");
        pre.set_folder(next.clone(),&ctx,&queue);
        assert!(pre.checked.is_none());
        assert!(sender.send(Err("stale".into())).is_err());
        assert_eq!(original.directory,root);
        assert!(!pre.can_enqueue(true));
        for request in pre.request.jobs() {
            assert_eq!(request.directory,next);
            assert!(request.exact_directory);
            assert_eq!(request.output_folder().unwrap(),next);
        }
    }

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
        for state in [Status::Running, Status::Pausing] {
            data.rows[0].record.status=state;
            assert_eq!(data.rows[0].record.saved_frames, 0);
            let prompt = DiscardCheck::for_action(&data,Action::Cancel(2)).unwrap();
            assert!(prompt.record(&data).is_some());
            data.rows[0].record.status=Status::Done;
            assert!(prompt.record(&data).is_none());
        }
        assert!(!data.needs_attention());
        for state in [Status::Failed, Status::FileOnly] {
            data.rows[0].record.status=state;
            assert!(data.needs_attention());
        }
        data.rows[0].record.status=Status::Paused;
        data.rows[0].record.single_pass=true;
        assert!(DiscardCheck::for_action(&data,Action::Restart(2)).is_none());
        data.rows[0].record.status=Status::Running;
        assert!(DiscardCheck::for_action(&data,Action::Cancel(2)).is_none());
    }

    #[test]
    fn queue_labels_fit_their_slots_even_with_a_paused_four_digit_batch() {
        use crate::i18n::{self, Language};
        let queue = Queue::default();
        let spec = forecast::Spec::from(&testkit::request(Path::new("prompt"), "Part"));
        let rows = (1..=1001).map(|id| Row { progress: None, record: Record {
            id, ordinal:id, batch:1, status:Status::Paused, forecast:spec.clone(), single_pass:false,
            saved_frames:0, title:"Отрывок".into(), source_id:"x".into(), error:String::new(),
            approved:vec![], review:None, media:vec![], missing:vec![], output:None, project:None,
            publication:None, superseded:false,
        }}).collect();
        *queue.view.current.lock().unwrap() = std::sync::Arc::new(Dashboard { rows, paused:true, ..Default::default() });
        let ctx = Context::default();
        let p = w::palette("dark");
        w::setup_fonts(&ctx);
        w::apply_style(&ctx, &p);
        for language in [Language::En, Language::Ru] {
            i18n::set(language);
            for kind in 0..3 {
                let mut bounds = egui::Rect::NOTHING;
                let mut out = ctx.run_ui(Default::default(), |ui| {
                    let (small, full) = Panel::nav_widths(ui);
                    let width = [Panel::NAV_WIDTH, small, full][kind];
                    bounds = egui::Rect::from_min_size(ui.next_widget_position(), egui::vec2(width,w::CTL_H));
                    Panel::default().nav(ui, &p, &queue, width);
                });
                out.textures_delta.clear();
                let caption = Panel::nav_caption(1001, kind == 0);
                let ink = out.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text == caption => Some(t.galley.mesh_bounds.translate(t.pos.to_vec2())),
                    _ => None,
                }).expect("queue caption must be visible");
                assert!(ink.left() >= bounds.left()+5. && ink.right() <= bounds.right()-5., "{caption} {bounds:?} {ink:?}");
            }
        }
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
    fn translation_gaps_preflight_warns_about_visible_lines_and_skips_trimmed_captions() {
        let dir = testkit::temporary();
        let queue = Queue::default();
        let ctx = Context::default();
        w::setup_fonts(&ctx);
        let p = w::palette("glass_dark");
        w::apply_style(&ctx, &p);
        let mut request = testkit::request(&dir.0, "translation");
        let edit = &mut request.edit;
        edit.dur = 10.;
        edit.a = 0.;
        edit.b = 4.;
        edit.caption_language = "en".into();
        edit.subs = [0.2, 5.2].into_iter().map(|t0| crate::subs::Phrase {
            t0, t1: t0 + 1., text: "Привет".into(), speaker: 0, translation: None,
        }).collect();

        for (mode, warn) in [(crate::edit::CaptionMode::Both, true),
                             (crate::edit::CaptionMode::Original, false)] {
            let mut r = request.clone();
            r.edit.caption_mode = mode;
            let mut check = Preflight::new(r, &queue);
            let mut found = false;
            for _ in 0..5 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(920.,610.))),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |_| { check.show(&ctx, &p, &queue, false); });
                out.textures_delta.clear();
                let n = 1;
                let label = crate::tf!("Без перевода · {n}. В этих фразах на видео будет оригинал.");
                found = out.shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Text(t)
                    if t.galley.job.text == label && s.clip_rect.expand(2.).contains_rect(t.visual_bounding_rect())));
            }
            assert_eq!(found, warn, "{mode:?}");
        }
    }

    #[test]
    fn local_export_requires_disk_space_and_reviewed_masks() {
        let request=testkit::request(Path::new("local"),"preflight");
        let spec=forecast::Spec::from(&request);
        let estimate=forecast::History::default().estimate(&spec);
        let (sender,receiver)=crossbeam_channel::bounded(1);
        let mut pre=Preflight{request,receiver,checked:None,translation_gaps:0,privacy_review:true,privacy_checked:false,details:false};
        let ctx=Context::default();
        let p=w::palette("dark");
        let ready=|pre:&mut Preflight| {
            let mut can_enqueue=false;
            let mut out=ctx.run_ui(Default::default(),|ui|{
                pre.poll_check(ui.ctx());
                can_enqueue=pre.can_enqueue(pre.checks_passed(ui,&p));
            });
            out.textures_delta.clear();
            can_enqueue
        };
        assert!(!ready(&mut pre));
        let space=forecast::Space{output:Some(0),temp:None,fragments:None,issue:Some("Disk full".into())};
        sender.send(Ok((spec,estimate,space))).unwrap();
        pre.privacy_checked=true;
        assert!(!ready(&mut pre));
        let Some(Ok((_,_,space)))=pre.checked.as_mut() else { panic!("missing precheck") };
        space.issue=None;
        pre.privacy_checked=false;
        assert!(!ready(&mut pre));
        pre.privacy_checked=true;
        assert!(ready(&mut pre));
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
        let mut check=Preflight{request,receiver,checked:None,translation_gaps:0,privacy_review:false,privacy_checked:false,details:false};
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
            let mut export=||{check.show(&ctx,&p,&queue,false);};
            for _ in 0..3 {frame(&mut export);}
            if i==0 {
                let spec=forecast::Spec::from(&testkit::request(&dir.0,"preflight"));
                let estimate=forecast::History::default().estimate(&spec);
                let space=forecast::Space{output:Some(600_000_000_000),temp:Some(600_000_000_000),fragments:None,issue:None};
                sender.send(Ok((spec,estimate,space))).unwrap();
            }
            for _ in 0..2 {frame(&mut export);}
            let out=frame(&mut export);
            visible(&out,"Добавить в очередь");
            visible(&out,"Изменить");
            visible(&out,"Дополнительно");
            visible(&out,"Отмена");
            let mut duplicate=||{assert_ne!(check.show(&ctx,&p,&queue,true),Some(true));};
            for _ in 0..2 {frame(&mut duplicate);}
            visible(&frame(&mut duplicate),"Уже в очереди");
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
            for label in ["Записи", "Экспорт", "Закрыть", "Продолжить очередь",
                "№1 · Первая задача", "№2 · Вторая задача"] {
                visible(&out, label);
            }
        }
        drop(queue);
        worker.join().unwrap();
    }

    #[test]
    fn gate31_queue_buttons_and_short_batch_stay_in_place_until_closed() {
        let dir = testkit::temporary();
        let (source, worker) = testkit::held_queue(&dir.0.join("queue"));
        source.pause_all(true);
        source.submit(["Первый", "Второй"].map(|name| {
            let mut job = testkit::request(&dir.0, name);
            job.clip.title = name.into();
            job
        }).into()).unwrap();
        testkit::settle(&source);
        let mut data = (*source.dashboard()).clone();
        drop(source);
        worker.join().unwrap();
        assert_eq!(data.rows.len(), 2);

        // Drive only the view. Hand-off times do not depend on disk or codec speed.
        let queue = Queue::default();
        for (width, height) in [(920., 610.), (1480., 900.)] {
            let ctx = Context::default();
            let p = w::palette("dark");
            w::setup_fonts(&ctx);
            w::apply_style(&ctx, &p);
            let mut panel = Panel { open: true, ..Default::default() };
            let render = |panel: &mut Panel, snapshot: &Dashboard| {
                *queue.view.current.lock().unwrap() = std::sync::Arc::new(snapshot.clone());
                let mut out = egui::FullOutput::default();
                for _ in 0..4 {
                    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
                    out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |_| {
                        panel.show(&ctx, &p, &queue);
                    });
                    out.textures_delta.clear();
                }
                out
            };
            let button = |label| w::test_button_rect(&ctx, label).unwrap_or_else(|| panic!("missing {label}"));
            let order = |out: &egui::FullOutput| {
                let position = |name| out.shapes.iter().find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text == name => Some(t.pos.y),
                    _ => None,
                }).unwrap_or_else(|| panic!("missing {name}"));
                position("№1 · Первый") < position("№2 · Второй")
            };
            data.paused = true;
            for row in &mut data.rows {
                row.record.status = Status::Waiting;
                row.progress = None;
            }
            assert!(order(&render(&mut panel, &data)));
            let close = button("Закрыть");
            let resume = button("Продолжить очередь");
            let cancel = button("Отменить все");
            let single = button("Отменить");
            let pause = button("Пауза");
            let click_again = |panel: &mut Panel, expected_pause: bool| {
                let pos = egui::pos2(resume.right() - 8., resume.center().y);
                for pressed in [true, false] {
                    let events = vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                        pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default(),
                    }];
                    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, height));
                    let input = egui::RawInput { screen_rect: Some(screen), events, focused: true, ..Default::default() };
                    ctx.run_ui(input, |_| { panel.show(&ctx, &p, &queue); }).textures_delta.clear();
                }
                assert!(!panel.confirm_cancel);
                let cmd = queue.rx.lock().unwrap().as_ref().unwrap().try_recv().unwrap();
                assert!(matches!(cmd, Command::Control(Action::PauseAll(state)) if state == expected_pause));
                queue.view.pending.fetch_sub(1, Ordering::AcqRel);
            };
            click_again(&mut panel, false);
            data.paused = false;
            data.rows[0].record.status = Status::Running;
            let progress = std::sync::Arc::new(Progress::default());
            data.rows[0].progress = Some(progress.clone());
            render(&mut panel, &data);
            assert_eq!(single, button("Отменить"), "starting a stage must not move the next action");
            progress.begin(Stage::Encode);
            progress.fraction(0.42);
            let active = render(&mut panel, &data);
            assert!(active.shapes.iter().any(|s| matches!(&s.shape,
                egui::Shape::Text(t) if t.galley.job.text == "42%")));
            assert_eq!(resume, button("Пауза очереди"));
            assert_eq!(cancel, button("Отменить все"));
            assert!(!resume.intersects(button("Отменить все")));
            click_again(&mut panel, true);
            assert_eq!(single, button("Отменить"));
            assert_eq!(pause, button("Пауза"));
            assert_eq!(close, button("Закрыть"));
            data.rows[0].record.status = Status::Paused;
            data.rows[0].progress = None;
            assert!(order(&render(&mut panel, &data)));
            assert_eq!(single, button("Отменить"), "an individual pause must not move the next action");
            assert_eq!(pause, button("Пауза"));
            data.rows[0].record.status = Status::Done;
            data.rows[1].record.status = Status::Running;
            data.rows[1].progress = Some(progress);
            assert!(order(&render(&mut panel, &data)));
            assert_eq!(single, button("Отменить"));
            assert_eq!(pause, button("Пауза"));
            panel.confirm_cancel = true;
            data.rows[1].record.status = Status::Done;
            data.rows[1].progress = None;
            assert!(order(&render(&mut panel, &data)));
            assert_eq!(single.y_range(), button("Убрать").y_range());
            assert_eq!(single.right(), button("Убрать").right());
            assert!(!panel.confirm_cancel);
            assert_eq!(close, button("Закрыть"));
            assert!(!resume.intersects(button("Убрать завершённые")));
            panel.open = false;
            render(&mut panel, &data);
            panel.focus_exports();
            assert!(!order(&render(&mut panel, &data)), "reopened history lists recent exports first");
            assert!(button("Закрыть").top() > close.top());
        }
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
