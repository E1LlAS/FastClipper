//! Настройки и буфер эфира. Для голосовой команды есть своё окно.
pub mod voice;
pub(crate) mod replay;
pub mod marks;
pub(crate) mod commands;
use crate::{ff,store};
use serde::{Deserialize,Serialize};
use std::path::{Path,PathBuf};
use std::sync::{Arc,atomic::AtomicBool};
use std::collections::BTreeMap;

#[derive(Clone,Debug,PartialEq,Eq,Serialize,Deserialize)]
#[serde(default)]
pub struct Settings {
    pub pre:u32, pub post:u32,
    pub sensitivity:u32, pub min_score:u32,
    pub use_chat:bool, pub use_audio:bool,
    pub accurate:bool, pub command:bool, pub command_pre:u32, pub command_post:u32,
    pub viewer: marks::Rules,
    pub weights: crate::moments::Weights,
}

impl Default for Settings {
    fn default() -> Self {
        Self { pre:10, post:10, sensitivity:3, min_score:45, use_chat:true, use_audio:true,
            accurate:false, command:true, command_pre:40, command_post:10,
            viewer: Default::default(), weights: Default::default() }
    }
}

impl Settings {
    pub fn migrate(old:&store::Config) -> Self {
        Self { pre:old.pre, post:old.post, min_score:old.min_score, sensitivity:old.sensitivity,
            use_chat:old.use_chat, use_audio:old.use_audio, ..Self::default() }
    }

    pub fn normalize(&mut self) {
        self.pre=self.pre.clamp(3,120);
        self.post=self.post.clamp(1,60);
        self.command_pre=self.command_pre.clamp(3,120);
        self.command_post=self.command_post.clamp(1,60);
        self.min_score=self.min_score.min(90);
        self.sensitivity=self.sensitivity.clamp(1,5);
        self.viewer.normalize();
        self.weights.normalize();
    }

    pub fn accepts(&self, moment: &Pending) -> bool {
        if moment.word.is_some() { return self.command; }
        match moment.by {
            "чат" => self.use_chat,
            "звук" | "эмоция" => self.use_audio,
            marks::BY => self.viewer.enabled && !self.viewer.marker_only,
            _ => true,
        }
    }

    pub fn window(&self, command:bool) -> (u32,u32) {
        if command { (self.command_pre,self.command_post) } else { (self.pre,self.post) }
    }
}

#[cfg(test)]
pub fn request(text:&str)->Option<String>{
    let w=crate::subs::Word{alignment: None, t0:0.,t1:0.2,text:text.to_owned()};
    commands::detect(&[w]).into_iter().next().map(|(_,word)|word)
}

#[derive(Clone,Debug)]
pub struct Pending {
    pub event:f64,
    pub due:f64,
    pub by:&'static str,
    pub word:Option<String>,
    pub viewers:u32,
    pub events:crate::moments::Events,
    pub pre:u32, pub post:u32,
}

impl Pending {
    pub fn new(event:f64,by:&'static str,word:Option<String>,settings:&Settings) -> Self {
        let (pre,post)=settings.window(word.is_some());
        Self { event, due:event+post as f64, by, word, pre, post, viewers:0, events:Default::default() }
    }
}

/// Повтор команды (в том числе из перекрывающихся отрезков) не даёт второй клип.
pub fn enqueue_command(pending:&mut Vec<Pending>, last:&mut f64, time:f64, word:String, settings:&Settings) -> bool {
    if !settings.command || time-*last < 20.0 { return false; }
    pending.retain(|p| p.by==marks::BY || p.word.is_some() || (time-p.event).abs()>12.0);
    pending.push(Pending::new(time,"по голосу",Some(word),settings));
    *last=time;
    true
}

#[derive(Debug)]
pub struct SessionDir(pub PathBuf);
impl SessionDir {
    pub fn new(login:&str)->Result<Arc<Self>,String>{
        let dir=store::tmp_dir().join("live").join(format!("{}__{:016x}",store::safe_name(login),rand::random::<u64>()));
        std::fs::create_dir_all(&dir).map_err(|e|e.to_string())?;
        Ok(Arc::new(Self(dir)))
    }
}
impl Drop for SessionDir {
    fn drop(&mut self) { let _=std::fs::remove_dir_all(&self.0); }
}

#[derive(Clone,Copy,Debug)]
pub struct Segment { pub index:usize, pub start:f64,pub end:f64 }

impl Segment {
    fn follows(&self,prev:&Self)->bool {
        prev.index.checked_add(1)==Some(self.index) && (prev.end-self.start).abs()<=0.25
    }
}

fn parse_line(s:&str)->Option<Segment> {
    let mut fields=s.trim().rsplitn(3,',');
    let end=fields.next()?.parse::<f64>().ok()?;
    let start=fields.next()?.parse::<f64>().ok()?;
    let index=fields.next()?.trim_matches('"').rsplit(['/', '\\']).next()?.strip_prefix("seg_")?.strip_suffix(".ts")?.parse().ok()?;
    (end.is_finite() && start.is_finite() && end>start && start>=0.0).then_some(Segment{index,start,end})
}

/// В CSV ffmpeg публикует только закрытые сегменты, с реальными границами между ключевыми кадрами.
#[derive(Default)]
pub struct Segments {
    pub closed:BTreeMap<usize,Segment>,
    pub origin:Option<f64>,
    latest:Option<usize>,
}
pub fn segment(dir:&Path,i:usize)->PathBuf { dir.join(format!("seg_{i:06}.ts")) }
impl Segments {
    pub fn update(&mut self,dir:&Path,t:f64,done:bool)->Vec<Segment>{
        let csv=std::fs::read_to_string(dir.join("segments.csv")).unwrap_or_default();
        let mut added=Vec::new();
        for seg in csv.lines().filter_map(parse_line) {
            if self.latest.is_some_and(|latest|seg.index<=latest) { continue; }
            self.latest=Some(seg.index);
            self.closed.insert(seg.index,seg);
            added.push(seg);
        }
        // После обрыва/принудительной остановки ffmpeg может не успеть дописать последнюю строку.
        if done {
            let mut idx=self.latest.map_or(0,|i|i+1);
            while segment(dir,idx).is_file() {
                let file=segment(dir,idx);
                let dur=ff::media_duration(&file.to_string_lossy());
                if dur>0.0 && dur.is_finite() {
                    let start=self.closed.last_key_value().map_or(0.,|(_,s)|s.end);
                    let seg=Segment{index:idx,start,end:start+dur};
                    self.closed.insert(idx,seg);
                    self.latest=Some(idx);
                    added.push(seg);
                }
                idx+=1;
            }
        }
        if let Some(last)=added.last(){
            // HLS может сразу прислать несколько сегментов. Пакеты не должны иметь одно время.
            let origin=t-last.end;
            self.origin=Some(self.origin.map_or(origin,|prev| prev.min(origin)));
        }
        added
    }
    pub fn through(&self)->Option<f64> {
        Some(self.origin? + self.closed.last_key_value()?.1.end)
    }
    pub fn trim(&mut self,keep:f64,mut retire:impl FnMut(usize)) {
        let Some((_,last))=self.closed.last_key_value() else { return };
        let limit=last.end-keep;
        while self.closed.first_key_value().is_some_and(|(_,s)|s.end<limit) {
            if let Some((idx,_))=self.closed.pop_first() { retire(idx); }
        }
    }
    pub fn window(&self,m:&Pending)->Option<Window>{
        let at=m.event-self.origin?;
        // ffconcat склеивает части вплотную. Через разрыв время чата уже не совпадёт с видео.
        let mut segments=self.closed.values();
        let mut first=segments.next()?;
        let mut last=first;
        for next in segments {
            if !next.follows(last) {
                if at<next.start {
                    if at>=last.end { return None; }
                    break;
                }
                first=next;
            }
            last=next;
        }
        // A final flush can arrive after the stream stopped producing video.
        // Pre-roll alone is never a clip of the missing event.
        if !(first.start..last.end).contains(&at) { return None; }
        self.span_in(at-m.pre as f64,at+m.post as f64,first,last)
    }
    fn span(&self,from:f64,to:f64)->Option<Window>{
        self.span_in(from,to,self.closed.first_key_value()?.1,self.closed.last_key_value()?.1)
    }
    fn span_in(&self,from:f64,to:f64,first:&Segment,last:&Segment)->Option<Window>{
        let origin=self.origin?;
        let a=from.max(first.start);
        let b=to.min(last.end);
        if b-a < 0.04 { return None; }
        let parts:Vec<_>=self.closed.range(first.index..=last.index)
            .filter_map(|(_,s)|(s.end>a && s.start<b).then_some(*s)).collect();
        let seek=(a-parts.first()?.start).max(0.0);
        Some(Window { parts,seek,len:b-a, start:origin+a, chat_lines:Vec::new() })
    }
}

pub struct Window {
    parts:Vec<Segment>, pub seek:f64, pub len:f64, pub start:f64,
    pub(crate) chat_lines:Vec<crate::chat_lines::ChatLine>,
}

impl Window {
    /// Сразу закрепляем нужные файлы под именами задачи. Очистка кольцевого буфера им больше не мешает.
    pub fn pin(&self,dir:&Path)->Result<SessionDir,String> {
        let folder=dir.join(format!("cut_{:016x}",rand::random::<u64>()));
        std::fs::create_dir(&folder).map_err(|e|e.to_string())?;
        let work=SessionDir(folder);
        let mut list=String::from("ffconcat version 1.0\n");
        for (i,s) in self.parts.iter().enumerate(){
            let src=segment(dir,s.index);
            let name=format!("part_{i}.ts");
            let dest=work.0.join(&name);
            std::fs::hard_link(&src,&dest).or_else(|_| std::fs::copy(&src,&dest).map(|_|())).map_err(|e|e.to_string())?;
            list.push_str(&format!("file '{name}'\nduration {:.6}\n",s.end-s.start));
        }
        std::fs::write(work.0.join("parts.ffconcat"),list).map_err(|e|e.to_string())?;
        Ok(work)
    }
    pub fn materialize(&self,work:&SessionDir,stop:&AtomicBool)->Result<PathBuf,String> {
        let tmp=work.0.join("window.mkv");
        let list=work.0.join("parts.ffconcat");
        let r=ff::run_stoppable(&["-f","concat","-safe","1","-i",&list.to_string_lossy(),
            "-map","0:v:0","-map","0:a:0?","-c","copy",&tmp.to_string_lossy()],
            stop,std::time::Duration::from_secs(90));
        if !ff::ok(&r) { return Err(ff::err_text(&r)); }
        Ok(tmp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn voice_variants_and_repeated_requests() {
        for text in ["КЛИП!", "сделайте клип", "заклипуй", "клипните это", "клипуйте", "клипаните!!","Клипни","клипайте", "clip it", "!clip", "КЛИИИППП","клипчик"] {
            assert!(request(text).is_some(),"{text}");
        }
        for text in ["дайте клип", "клипер", "клипборд", "клиповать123", "не клипайте", "не надо клипать", "не делай клип", "don't clip", "https://x.ru/clip", "@clip", "эклипс", "my_clip"] {
            assert!(request(text).is_none(),"{text}");
        }
        let s=Settings::default();
        let mut list=vec![Pending::new(1.,"звук",None,&s)];
        let mut last=-100.;
        assert!(enqueue_command(&mut list,&mut last,5.,"клип".into(),&s));
        assert!(!enqueue_command(&mut list,&mut last,10.,"клипуй".into(),&s));
        assert_eq!(list.len(),1);
        assert_eq!((list[0].pre,list[0].post),(40,10));
        assert_eq!(s.window(false),(10,10));
    }
    #[test]
    fn auto_clip_stays_on_the_event_side_of_each_gap() {
        let mut parts=Segments::default();
        parts.origin=Some(100.);
        // A missing file with adjacent timestamps, then a timestamp gap with adjacent IDs.
        for (index,start) in [(0,0.),(2,4.),(3,8.),(4,16.),(5,20.)] {
            parts.closed.insert(index,Segment{index,start,end:start+4.});
        }
        let clip=|at|parts.window(&Pending::new(at,"чат",None,&Settings::default()));
        let before=clip(103.).unwrap();
        assert_eq!((before.seek,before.len,before.start),(0.,4.,100.));
        let middle=clip(104.).unwrap();
        assert_eq!((middle.seek,middle.len,middle.start),(0.,8.,104.));
        assert_eq!(middle.parts.iter().map(|s|s.index).collect::<Vec<_>>(),[2,3]);
        assert!(clip(112.).is_none());
        assert!(clip(114.).is_none());
        let after=clip(117.).unwrap();
        assert_eq!((after.seek,after.len,after.start),(0.,8.,116.));
        assert_eq!(after.parts.iter().map(|s|s.index).collect::<Vec<_>>(),[4,5]);
    }
    #[test]
    fn interrupted_recording_never_claims_an_event_outside_retained_video() {
        let mut parts = Segments {origin: Some(100.), ..Default::default()};
        parts.closed.insert(2, Segment {index: 2, start: 8., end: 40.});
        let clip = |event| {
            let mut item = Pending::new(event, marks::BY, None, &Settings::default());
            item.pre = 30;
            item.post = 10;
            parts.window(&item)
        };
        assert!(clip(150.).is_none(), "late chat after last video packet");
        assert!(clip(140.).is_none(), "the end of the last segment is exclusive");
        assert!(clip(107.).is_none(), "the original moment has already left the buffer");
        assert!(clip(108.).is_some());
        assert!(clip(139.96).is_some());
    }

    #[test]
    fn short_final_segment_is_saved_without_future_video(){
        let mut parts=Segments::default();
        parts.origin=Some(100.);
        parts.closed.insert(0,Segment{index:0,start:0.,end:2.2});
        let m=Pending::new(102.0,"чат",None,&Settings::default());
        let w=parts.window(&m).unwrap();
        assert_eq!((w.seek,w.len,w.start),(0.,2.2,100.));
        assert!(parse_line("seg_000000.ts,1.0,NaN").is_none());
    }
}
