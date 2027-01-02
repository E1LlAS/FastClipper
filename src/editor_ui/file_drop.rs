//! Explorer drops share the same catalog, overlays and undo history as the file pickers.
use super::*;
mod captions;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Target { Editor, Clips, Desktop, Timeline, Media, Stock, Music, Subtitles }
use Target::*;
fn kind(file:&Path, exts:&[&str])->bool {
    file.extension().and_then(|e|e.to_str()).is_some_and(|s|exts.iter().any(|e|s.eq_ignore_ascii_case(e)))
}
impl Target{
    pub(crate) fn accepts(self,file:&Path)->bool{
        match self {
            Editor | Clips | Desktop => crate::cinema::import::supported(file),
            Timeline => crate::cinema::import::supported(file)||kind(file,edit::AUD_EXT)||Media.accepts(file)||Subtitles.accepts(file),
            Media => kind(file,edit::IMG_EXT)||kind(file,&["gif","apng","tgs"])||kind(file,edit::VID_EXT),
            Music => kind(file,edit::AUD_EXT)||crate::cinema::import::supported(file),
            Stock => kind(file,edit::VID_EXT),
            Subtitles => kind(file,&["srt","vtt"]),
        }
    }
    pub(crate) fn resolve(self,path:&Path)->Self {
        if self==Timeline || self==Editor {
            if kind(path,edit::AUD_EXT){return Music}
            if Subtitles.accepts(path){return Subtitles}
            if !crate::cinema::import::supported(path) && Media.accepts(path){return Media}
        }
        self
    }
    pub(crate) fn action(self)->&'static str {
        match self{
            Editor=>crate::t("Открыть в редакторе"),Clips=>crate::t("Добавить в клипы"),Desktop=>crate::t("Добавить на рабочий стол"),
            Timeline=>crate::t("Вставить видео у курсора"),Media=>crate::t("Добавить поверх видео"),Stock=>crate::t("Установить фоновое видео"),
            Music=>crate::t("Добавить звук"),Subtitles=>crate::t("Импортировать субтитры"),
        }
    }
    pub(crate) fn formats(self)->&'static str {
        match self {
            Timeline=>crate::t("видео, аудио, изображения, GIF, SRT или VTT"), Media=>crate::t("PNG, JPG, WebP, GIF, TGS или видео"),
            Stock=>crate::t("MP4, MOV, MKV или WebM"), Music=>crate::t("аудио или видео со звуком"), Subtitles=>crate::t("SRT или VTT"),_=>crate::t("видеофайлы"),
        }
    }
    pub(crate) fn single(self)->bool{matches!(self,Music|Subtitles|Stock)}
}

#[derive(Default)]
pub(super) struct Areas(Vec<(Target,Rect)>,Option<egui::LayerId>);
pub(crate) struct Stamp {
    project: (Option<String>, String, String),
    banner: BannerPlacement,
}
impl PartialEq for Stamp {
    // Moving the playhead during a drop must not invalidate the project.
    fn eq(&self, other: &Self) -> bool { self.project == other.project }
}
impl Eq for Stamp {}
impl EditorUi{
    pub(crate) fn begin_drop_frame(&mut self){self.drop_areas.0.clear();self.drop_areas.1=None;}
    fn register_target(&mut self,target:Target,r:Rect){
        if r.is_finite()&&r.is_positive(){self.drop_areas.0.push((target,r));}
    }
    pub(super) fn register_timeline(&mut self,r:Rect){self.register_target(Timeline,r)}
    pub(super) fn register_sound(&mut self,r:Rect){self.register_target(Music,r)}
    pub(super) fn register_sound_modal(&mut self,ui:&Ui){
        self.drop_areas.1=Some(ui.layer_id());
        self.register_sound(ui.max_rect().intersect(ui.clip_rect()));
    }
    pub(crate) fn drop_modal_allowed(&self,layer:egui::LayerId,target:Target)->bool{
        // The source strip is now part of the editor. An actual modal above it
        // must never pass through a drop to the hidden project.
        target==Music && self.drop_areas.1==Some(layer)
    }
    pub(super) fn register_tool(&mut self,ui:&Ui){
        let t=match (self.time_sel,self.tool) {
            (Some(TimeSel::Music),_)=>Music,
            (None,2)=>Subtitles,(None,3)=>Media,(None,4)=>Stock,
            _=>return
        };
        self.register_target(t,ui.clip_rect().intersect(ui.max_rect()));
    }
    pub(crate) fn file_target(&self,point:Option<Pos2>,fallback:Rect)->(Target,Rect){
        if self.e.path.is_empty(){return (Editor,fallback)}
        if self.board.is_some(){return (Timeline,fallback)}
        self.drop_areas.0.iter().rev().copied().find(|(_,r)|point.is_some_and(|p|r.contains(p))).unwrap_or((Editor,fallback))
    }
    pub(crate) fn drop_stamp(&self)->Stamp{
        Stamp {
            project: (self.clip.as_ref().map(|c|c.id.clone()),self.e.path.clone(),draft_stamp(&self.e,&self.desc)),
            banner: self.banner_settings(),
        }
    }
    pub(crate) fn confirm_drop(&self,target:Target)->Option<&'static str>{
        match target {
            Editor if !self.e.path.is_empty() && self.draft_baseline!=draft_stamp(&self.e,&self.desc)=>Some(crate::t("В проекте есть правки. Сохранить их в черновике и открыть выбранное видео?")),
            Subtitles if self.e.subs.iter().any(|cue|cue.translation.is_some())=>Some(crate::t("Заменить текущие субтитры и перевод? Обе версии можно вернуть через «Отменить».")),
            Subtitles if !self.e.subs.is_empty()=>Some(crate::t("Заменить текущие субтитры? Предыдущие фразы можно вернуть через «Отменить».")),
            Music if self.e.music.is_some()=>Some(crate::t("Заменить добавленную звуковую дорожку?")),
            Stock if self.e.sdvg&&self.e.stock.is_some()=>Some(crate::t("Заменить фоновое видео?")),
            _=>None,
        }
    }
    pub(crate) fn drop_timeline(&mut self,files:Vec<PathBuf>)->Result<(),String>{
        if self.board.is_none(){self.start_board();}
        let board=self.board.as_mut().ok_or(crate::t("Сначала открой видео и выбери место вставки."))?;
        board.insert_files(self.ctx.clone(),files)
    }
    pub(crate) fn on_board(&self)->bool{self.board.is_some()}
    pub(crate) fn apply_drop(&mut self,payload:Payload,stamp:Option<Stamp>)->String{
        self.commit_step();
        self.stop_player();
        self.time_sel=None;
        self.output_options=false;
        let msg=match payload{
            Payload::Sound(path,dur)=>{
                self.add_sound(path,dur);
                crate::t("Аудиодорожка добавлена").to_owned()
            }
            Payload::Captions(cues)=>{
                self.e.subs=cues;
                self.clear_translation();
                self.e.words.clear();
                self.e.speech_origin=None;
                self.censor_matches=None;
                self.tool=2;self.sub_sel=None;
                let msg=crate::tf!("Импортировано фраз · {}",self.e.subs.len());
                self.sub_note=(msg.clone(),false);
                msg
            }
            Payload::Background(media,files)=>{
                self.stock_revision=self.stock_revision.wrapping_add(1);
                self.previews.cancel_stock();
                self.stock_files=files;
                self.e.stock=Some(media.path.clone());
                self.e.sdvg=true;
                self.set_stock_frame(media);
                self.e.refit();
                self.tool=4;
                if matches!(self.e.mode.as_str(),"wide"|"frame"){crate::t("Фон добавлен. Чтобы увидеть его, выбери 9:16.")}else{crate::t("Фоновое видео добавлено")}.to_owned()
            }
            Payload::Overlays(media,files,skipped)=>{
                let settings=stamp.map(|s|s.banner).unwrap_or_else(||self.banner_settings());
                self.banner_files=files;
                self.tool=3;
                let n=media.len();
                for m in media {
                    if let Some(i)=self.banner_files.iter().position(|f|Path::new(&m.path).file_name()==Some(std::ffi::OsStr::new(f))){self.banner_pick=i;}
                    self.place_banner(m.path,m.aspect,m.duration,m.sound,&settings);
                }
                if skipped==0{crate::tf!("Добавлено на видео · {n}")}else{crate::tf!("Добавлено · {n}   Пропущено · {skipped}")}
            }
        };
        self.commit_step();
        self.ctx.request_repaint();
        msg
    }
}

pub(crate) enum Payload{
    Sound(String,f64),Captions(Vec<Phrase>),
    Background(asset_preview::Prepared,Vec<String>),
    Overlays(Vec<Overlay>,Vec<String>,usize),
}
pub(crate) struct Overlay{
    path:String,aspect:f64,duration:Option<f64>,sound:bool,
}
#[cfg(test)]
impl Overlay {
    pub(super) fn test_image(path: &str) -> Self {
        Self { path: path.into(), aspect: 2., duration: None, sound: false }
    }
}
fn overlay(file:&Path,dir:&Path,stopped:&dyn Fn()->bool)->Result<Overlay,String>{
    if kind(file,&["gif","webp","apng","tgs"]){
        let a=crate::library::prepare_local(file)?;
        return Ok(Overlay{path:a.path.to_string_lossy().into_owned(),aspect:a.aspect,duration:a.duration,sound:false})
    }
    let media=asset_preview::import(file,asset_preview::Kind::Banner,dir,stopped)?;
    Ok(Overlay{path:media.path,aspect:media.frame.aspect,duration:media.frame.duration,sound:media.frame.sound})
}

pub(crate) fn prepare(target:Target,files:Vec<PathBuf>,store:&Shared,duration:f64,stopped:impl Fn()->bool)->Result<Payload,String>{
    let file=files.first().ok_or(crate::t("Выбери файл."))?;
    let path=file.to_str().ok_or(crate::t("Не удалось прочитать имя файла."))?;
    if stopped(){return Err(crate::t("Импорт отменён.").into())}
    if target.single() && files.len()!=1{return Err(crate::t("Выбери один файл для этой дорожки.").into())}
    if target.single() && !file.is_file(){return Err(crate::t("Файл перемещён или недоступен.").into())}
    match target{
        Music=>{
            let (dur,_,has)=crate::ff::probe(path);
            if !has || !dur.is_finite() || dur<=0.{return Err(crate::t("Звук в этом файле не найден.").into())}
            Ok(Payload::Sound(path.to_owned(),dur))
        }
        Stock=>{
            let dir=folder(store,"стоки");
            let media=asset_preview::import(file,asset_preview::Kind::Stock,&dir,&stopped)?;
            Ok(Payload::Background(media,list_files(&dir,edit::VID_EXT)))
        }
        Subtitles=>captions::read(file,duration).map(Payload::Captions),
        Media=>{
            let count=files.len();
            let dir=folder(store,"баннеры");
            let mut media=Vec::new();
            let mut last_error=None;
            for file in files{
                if stopped(){return Err(crate::t("Импорт отменён.").into())}
                if !file.is_file(){continue}
                match overlay(&file,&dir,&stopped){
                    Ok(o)=>media.push(o),Err(err)=>last_error=Some(err),
                }
            }
            if stopped(){return Err(crate::t("Импорт отменён.").into())}
            if media.is_empty(){return Err(last_error.unwrap_or_else(||crate::t("Файлы недоступны.").into()))}
            let skipped=count-media.len();
            let names=list_files(&dir,&[edit::IMG_EXT,edit::VID_EXT,&["gif","apng","tgs"]].concat());
            Ok(Payload::Overlays(media,names,skipped))
        }
        _=>Err(crate::t("Выбери подходящую область для импорта.").into()),
    }
}

#[cfg(test)]mod tests{
    use super::*;
    #[test]fn target_matters_for_ambiguous_types(){
        let mov=Path::new("клип 1.MOV");
        for t in [Editor,Stock,Media,Music,Timeline,Desktop,Clips]{
            assert_eq!(t.resolve(mov),t);assert!(t.accepts(mov));
        }
        assert_eq!(Timeline.resolve(Path::new("глава 1.SRT")),Subtitles);
        assert_eq!(Timeline.resolve(Path::new("фоновая музыка.ogg")),Music);
        assert_eq!(Editor.resolve(Path::new("Девиз.gif")),Media);
        assert!(!Subtitles.accepts(mov));assert!(!Music.accepts(Path::new("форма.exe")));
    }
}
