//! Drop targets follow the visible editor geometry, even in a scrolled layout.
//! The background worker never touches the open edit. Completion is bound to
//! both the clip and its exact draft to prevent late results replacing work.
use super::*;
use crate::editor_ui::file_drop::{self,Payload,Stamp,Target};
use std::path::PathBuf;
use std::sync::mpsc::{self,TryRecvError};

const DROP_CHOICE: &str = "Сначала подтверди или отмени добавление предыдущего файла.";

struct Request {
    target:Target,
    files:Vec<PathBuf>,
    stamp:Option<Stamp>,
    confirm:Option<&'static str>,
    selected:usize,
}
enum Ready { Assets(Payload), Clips{files:Vec<Clip>,added:usize,invalid:usize} }
struct Job {
    stamp:Option<Stamp>,
    rx:mpsc::Receiver<Result<Ready,String>>,
}
#[derive(Default)]
pub(super) struct Drops { prompt:Option<Request>, job:Option<Job> }
impl Drops{
    pub(super) fn preparing(&self)->bool{self.job.is_some()}
    pub(super) fn prompting(&self)->bool{self.prompt.is_some()}
    pub(super) fn active(&self)->bool{self.prompting()||self.job.is_some()}
}

fn routes(base:Target,files:&[PathBuf],loaded:bool,board:bool)->Result<Target,String>{
    let Some(first)=files.first() else{return Err(crate::t("Перетащи файл из Проводника.").into())};
    let route=|p:&Path| if (base==Target::Editor && !loaded)||board{base}else{base.resolve(p)};
    let target=route(first);
    for f in files{
        if route(f)!=target{return Err(crate::t("Добавляй разные типы дорожек по очереди.").into())}
        if !target.accepts(f) || (board&&!crate::cinema::import::supported(f)){
            return Err(if board{crate::t("Для вставки на дорожку выбери видео.").into()}else{crate::tf!("Поддерживаемые форматы — {}.",target.formats())})
        }
    }
    Ok(target)
}

fn unique(files:Vec<PathBuf>)->Vec<PathBuf>{
    let mut keys=HashSet::new();
    files.into_iter().filter(|path|keys.insert(path.clone())).collect()
}

// During an Explorer drag Windows does not always dispatch PointerMoved.
// The native cursor is sampled only while files are hovering or being dropped.
fn position(ui:&Ui)->Option<egui::Pos2>{
    #[cfg(windows)]
    if std::env::var_os("FC_TEST").is_none()
        && let Some(rect)=ui.input(|i|i.viewport().inner_rect){
        let mut pt=windows::Win32::Foundation::POINT::default();
        // SAFETY: user32 fills a valid local POINT, with no retained pointer.
        if unsafe {windows::Win32::UI::WindowsAndMessaging::GetCursorPos(&mut pt)}.is_ok(){
            return Some(pos2(pt.x as f32,pt.y as f32)/ui.ctx().pixels_per_point()-rect.min.to_vec2());
        }
    }
    ui.input(|i|i.pointer.hover_pos().or_else(||i.pointer.latest_pos()))
}
fn paint(ui:&Ui,p:&Pal,zone:Rect,action:&str,ok:bool){
    let painter=ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip,Id::unique("file_drop")));
    let color=if ok{w::mark(p)}else{p.danger};
    let area=zone.shrink(2.).intersect(ui.ctx().content_rect());
    if !area.is_positive(){return}
    painter.rect_filled(area,10,color.gamma_multiply(0.13));
    painter.rect_stroke(area,10,Stroke::new(2.,color),StrokeKind::Inside);
    let bounds=ui.ctx().content_rect().shrink(8.);
    let galley=painter.layout(action.to_owned(),egui::FontId::proportional(14.),p.text,(bounds.width()-40.).clamp(30.,440.));
    let size=galley.size()+vec2(34.,20.);
    let rect=Rect::from_center_size(area.center(),size);
    let hint=rect.translate(vec2(
        (bounds.left()-rect.left()).max(0.)-(rect.right()-bounds.right()).max(0.),
        (bounds.top()-rect.top()).max(0.)-(rect.bottom()-bounds.bottom()).max(0.)));
    if p.glass {
        w::paint_main_surface(&painter,hint,p,14);
    } else {
        painter.rect_filled(hint,11,p.card);
        painter.rect_stroke(hint,11,Stroke::new(1.3,color),StrokeKind::Inside);
    }
    painter.galley(hint.min+vec2(17.,10.),galley,p.text);
}

impl App {
    pub(super) fn import_clip_files(&mut self,ui:&Ui,paths:Vec<PathBuf>){
        if paths.is_empty(){return}
        if self.drops.prompting(){self.say_hint(DROP_CHOICE);return}
        if self.drops.preparing(){self.say_hint(crate::t("Дождись завершения импорта."));return}
        self.run_files(ui,Request{target:Target::Clips,files:unique(paths),stamp:None,confirm:None,selected:0});
    }
    pub(super) fn file_drops(&mut self,ui:&mut Ui,p:&Pal,rect:Rect,now:f64){
        self.apply_files(ui,now);
        self.prompt_files(ui,p);
        let (hovering,dropped)=ui.input(|i|(!i.raw.hovered_files.is_empty(),!i.raw.dropped_files.is_empty()));
        if !hovering&&!dropped{return}
        let scene=match self.tab{
            0=>(Target::Clips,rect),
            1=>self.editor.file_target(position(ui),rect),
            DESKTOP_TAB=>(Target::Desktop,rect),
            _=>{
                if dropped {self.say_hint(crate::t("Перетащи видео в «Клипы», на рабочий стол или в редактор."))}
                else{paint(ui,p,rect,crate::t("Выбери «Клипы», «Рабочий стол» или «Редактор»"),false)}
                return
            }
        };
        let (base,zone)=scene;
        let board=self.tab==1&&self.editor.on_board();
        let mut paths=unique(if dropped{
            ui.input_mut(|i|std::mem::take(&mut i.raw.dropped_files).into_iter().map(|f|f.path().to_path_buf()).collect())
        }else{
            ui.input(|i|i.raw.hovered_files.iter().filter_map(|f|f.path.clone()).collect())
        });
        let mut skipped = 0;
        let result=if self.drops.prompting(){
            Err(DROP_CHOICE.into())
        }else if self.drops.preparing() || self.opening_editor.is_some() || self.video_tools.prompting(){
            Err(crate::t("Дождись завершения импорта.").into())
        }else if ui.ctx().memory(|m|m.top_modal_layer()).is_some_and(|layer|self.tab!=1 || !self.editor.drop_modal_allowed(layer,base)){
            Err(crate::t("Закрой открытое окно перед импортом.").into())
        }else if base == Target::Desktop {
            self.desk.plan_drop(&mut paths).map(|count| {
                skipped = count;
                Target::Desktop
            })
        }else{
            routes(base,&paths,!self.editor.e.path.is_empty(),board)
        };
        if !dropped {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(32));
            match result {
                Ok(Target::Desktop) if skipped != 0 => {
                    let hint = crate::tf!("Добавить видео · {}   Пропустить · {skipped}", paths.len());
                    paint(ui, p, zone, &hint, true);
                }
                Ok(target)=>paint(ui,p,zone,target.action(),true),
                Err(message)=>paint(ui,p,zone,&message,false),
            }
            return;
        }
        let target=match result{
            Ok(t)=>t,Err(e)=>{self.say_hint(e);return}
        };
        if target == Target::Desktop {
            let parent = self.cfg(|c| c.desktop.drop_parent());
            self.check_desktop_tool(parent, paths);
            return;
        }
        let stamp=(self.tab==1).then(||self.editor.drop_stamp());
        let confirm=self.editor.confirm_drop(target);
        let request=Request{target,files:paths,stamp,confirm,selected:0};
        if confirm.is_some() || (target.single()&&request.files.len()>1){
            self.drops.prompt=Some(request);
            ui.ctx().request_repaint();
        }else{self.run_files(ui,request);}
    }

    fn prompt_files(&mut self,ui:&mut Ui,p:&Pal){
        let Some(mut req)=self.drops.prompt.take() else{return};
        if self.tab!=1 || req.stamp.as_ref()!=Some(&self.editor.drop_stamp()){
            self.say_hint(crate::t("Проект изменился. Перетащи файлы ещё раз."));return
        }
        let select=req.target.single() && req.files.len()>1;
        let mut accept=false;
        let mut cancel=false;
        let modal=egui::Modal::new(Id::unique("add_file_prompt")).frame(w::card(p).inner_margin(20)).backdrop_color(w::backdrop(p))
            .show(ui.ctx(),|ui|{
                ui.set_width((ui.ctx().content_rect().width()-60.).clamp(180.,420.));
                w::title(ui,p,req.target.action(),w::T_TITLE);
                if let Some(text)=req.confirm{w::wrap(ui,p,text,w::T_TEXT,false);}
                if select{
                    w::wrap(ui,p,crate::t("Для этой дорожки выбери один файл."),w::T_TEXT,true);
                    w::modal_scroll((ui.ctx().content_rect().height()-215.).clamp(64.,190.)).show(ui,|ui|{
                        for (i,path) in req.files.iter().enumerate(){
                            let name=path.file_name().unwrap_or_default().to_string_lossy();
                            if ui.fc_choice(req.selected==i,name.as_ref()).on_hover_text(path.display().to_string()).clicked(){req.selected=i;}
                        }
                    });
                }
                ui.add_space(w::GAP_S);
                ui.horizontal_wrapped(|ui|{
                    accept=w::button(ui,p,if req.target==Target::Editor{"Сохранить и открыть"}else if req.confirm.is_some(){"Заменить"}else{"Добавить"},Kind::Accent).clicked();
                    cancel=w::button(ui,p,"Отмена",Kind::Soft).clicked();
                });
            });
        if !accept && !cancel && !modal.should_close(){
            self.drops.prompt=Some(req);
            return;
        }
        if self.status==DROP_CHOICE {self.status.clear();}
        if self.toast.as_ref().is_some_and(|t|t.text==DROP_CHOICE){self.toast=None;}
        if accept{
            if select{req.files=vec![req.files.remove(req.selected)];}
            self.run_files(ui,req);
        }
    }

    fn run_files(&mut self,ui:&Ui,req:Request){
        let Request{target,files,stamp,..}=req;
        if matches!(target,Target::Editor|Target::Clips) {
            self.check_import_tool(target,files,stamp);
            return;
        }
        self.run_checked_files(ui,target,files,stamp);
    }

    pub(super) fn run_checked_files(&mut self,ui:&Ui,target:Target,files:Vec<PathBuf>,stamp:Option<Stamp>){
        if target==Target::Timeline{
            if let Err(e)=self.editor.drop_timeline(files){self.say_hint(e)}
            return;
        }
        if target==Target::Editor && !self.editor.prepare_close(){
            self.say_err(crate::t("Текущий проект пока нельзя закрыть. Проверь черновик и фоновые задачи."));return
        }
        if target==Target::Clips{
            self.lists[0].search.clear();self.lists[0].kind=ORIGINAL;
        }
        let duration=self.editor.e.dur;
        let (tx,rx)=mpsc::channel();
        self.editor.set_drop_pending(matches!(target,Target::Media|Target::Stock|Target::Music|Target::Subtitles));
        self.drops.job=Some(Job{stamp,rx});
        self.say(crate::tf!("Проверяю файлы · {}",files.len()));
        let ctx=ui.ctx().clone();
        self.eng.start(move|e|{
            let result=if matches!(target,Target::Editor|Target::Clips){
                catalog(&e,files)
            }else{
                file_drop::prepare(target,files,&e.store,duration,||e.stopped()).map(Ready::Assets)
            };
            let _=tx.send(result);
            ctx.request_repaint();
        });
    }

    fn apply_files(&mut self,ui:&Ui,now:f64){
        let Some(job)=self.drops.job.as_ref() else{return};
        let result=match job.rx.try_recv(){
            Ok(x)=>x,Err(TryRecvError::Disconnected)=>Err(crate::t("Импорт прервался. Попробуй ещё раз.").into()),
            Err(TryRecvError::Empty)=>{ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));return}
        };
        let job=self.drops.job.take().unwrap();
        self.editor.set_drop_pending(false);
        let open=job.stamp.is_some();
        let changed=job.stamp.as_ref().is_some_and(|s|self.tab!=1 || self.editor.on_board() || self.opening_editor.is_some() || self.video_tools.waiting() || self.draft_open_choice.is_some() || &self.editor.drop_stamp()!=s);
        match result {
            Err(message)=>self.say_err(message),
            Ok(Ready::Assets(_)) if changed=>self.say_hint(crate::t("Проект изменился. Чтобы добавить файл, перетащи его ещё раз.")),
            Ok(Ready::Assets(data))=>{let result=self.editor.apply_drop(data,job.stamp);self.say_ok(result);}
            Ok(Ready::Clips{files,added,invalid})=>{
                let mut msg=crate::tf!("Добавлено в «Клипы» · {added}");
                if files.len()>added{msg+=&crate::tf!("   Уже в библиотеке · {}",files.len()-added)}
                if invalid>0{msg+=&crate::tf!("   Недоступно · {invalid}")}
                if changed{self.say_hint(crate::tf!("{msg}. Текущий проект остался открыт."));return}
                if self.tab==1 && open{
                    if files.len()==1{self.open_editor(files.first().cloned(),now)}
                    else { self.open_editor_group(files, now); return; }
                }
                self.say_ok(msg)
            }
        }
    }
}

fn video_error(single: Option<&std::path::Path>, available:bool)->String {
    if !available {
        return crate::t("Не найден FFmpeg. Положи проверенный ffmpeg.exe рядом с FastClipper и повтори импорт.").into();
    }
    let Some(path)=single else {
        return crate::t("Не удалось открыть выбранные видео. Проверь доступ к файлам и формат.").into();
    };
    let name=path.file_name().unwrap_or_default().to_string_lossy();
    let mut label:String=name.chars().filter(|c|!c.is_control()).take(52).collect();
    if name.chars().count()>52 { label.push('…'); }
    let reason=match std::fs::File::open(path) {
        Err(err) if err.kind()==std::io::ErrorKind::NotFound=>crate::t("Файл перемещён или удалён. Выбери его заново."),
        Err(_)=>crate::t("Нет доступа к файлу. Проверь права и закрой приложения, которые его блокируют."),
        Ok(file) if file.metadata().is_ok_and(|m|m.len()==0)=>crate::t("Файл пуст. Дождись окончания записи или скачай видео заново."),
        Ok(_)=>crate::t("Не читается видеодорожка. Проверь, что файл скачан целиком и воспроизводится."),
    };
    format!("«{label}». {reason}")
}

fn catalog(engine:&Engine,files:Vec<PathBuf>)->Result<Ready,String>{
    let mut seen=std::collections::HashSet::new();
    let files=files.into_iter().take_while(|_| !engine.stopped())
        .filter(|p|seen.insert(crate::store::path_key(p))).collect::<Vec<_>>();
    let count=files.len();
    if engine.stopped(){return Err(crate::t("Импорт отменён.").into())}
    if crate::ff::ffmpeg().is_none(){return Err(video_error(None,false));}
    let single=if count==1{files.first().cloned()}else{None};
    let rows=desktop::desktop_imports(files.into_iter().take_while(|_|!engine.stopped()));
    if engine.stopped(){return Err(crate::t("Импорт отменён.").into())}
    let invalid=count-rows.len();
    if rows.is_empty(){return Err(video_error(single.as_deref(),true))}
    let keys=crate::store::ImportKeys::for_batch(&engine.store,&rows);
    if engine.stopped(){return Err(crate::t("Импорт отменён.").into())}
    let (clips, batch) = {
        let mut s = engine.store.lock().unwrap();
        let batch = s.import_batch(rows, &keys)
            .map_err(|e|crate::tf!("Не удалось сохранить импорт. {}",store::disk_hint(&e)))?;
        let by_id: std::collections::HashMap<_,_> = s.clips.iter().map(|c| (&c.id, c)).collect();
        let clips = batch.ids.iter().filter_map(|id| by_id.get(id).copied().cloned()).collect();
        (clips, batch)
    };
    let added = batch.added;
    engine.reviews.submit(&engine.store, batch.review);
    engine.emit(Event::Clips);
    Ok(Ready::Clips{files:clips,added,invalid})
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn failed_import_explains_the_specific_recovery_without_full_paths(){
        let dir=crate::live::SessionDir::new("bad-video").unwrap();
        let file=dir.0.join("Вставка 7с.mp4");
        let problem=||video_error(Some(&file),true);
        assert!(problem().contains("перемещён"));
        std::fs::write(&file,b"").unwrap();
        assert!(problem().contains("пуст"));
        std::fs::write(&file,b"invalid media").unwrap();
        assert!(problem().contains("Вставка 7с.mp4") && problem().contains("видеодорожка"));
        assert!(!problem().contains(dir.0.to_str().unwrap()));
        assert!(video_error(Some(&file),false).contains("ffmpeg.exe"));
    }

    #[test]fn file_groups_are_ordered_and_deduplicated(){
        let a=PathBuf::from("эпизод 3.mkv");let b=PathBuf::from("эпизод 5.mp4");
        let files=unique(vec![b.clone(),a.clone(),b.clone()]);
        assert_eq!(files,vec![b,a]);assert_eq!(routes(Target::Timeline,&files,true,false),Ok(Target::Timeline));
    }
    #[test]fn special_targets_do_not_replace_the_source(){
        let file=PathBuf::from("Дорожка.MP3");
        assert!(routes(Target::Editor,std::slice::from_ref(&file),false,false).is_err());
        assert_eq!(routes(Target::Editor,std::slice::from_ref(&file),true,false),Ok(Target::Music));
        assert!(routes(Target::Timeline,&[file.clone(),"песня.mp4".into()],true,false).is_err());
        assert!(routes(Target::Timeline,&[file],true,true).is_err());
        assert!(routes(Target::Media,&["скрипт.exe".into()],true,false).is_err());
    }
}
