//! Настройки и буфер эфира. У стрима независимый порог, у команды чата своё окно.
use crate::{ff,store};
use serde::{Deserialize,Serialize};
use std::path::{Path,PathBuf};
use std::sync::{Arc,LazyLock,atomic::AtomicBool};
use std::collections::BTreeMap;

#[derive(Clone,Debug,Serialize,Deserialize)]
#[serde(default)]
pub struct Settings {
    pub pre:u32, pub post:u32,
    pub sensitivity:u32, pub min_score:u32,
    pub use_chat:bool, pub use_audio:bool,
    pub command:bool, pub command_pre:u32, pub command_post:u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self { pre:10, post:10, sensitivity:3, min_score:45, use_chat:true, use_audio:true,
            command:true, command_pre:40, command_post:10 }
    }
}

impl Settings {
    pub fn migrate(old:&store::Config) -> Self {
        Self { pre:old.pre, post:old.post, min_score:old.min_score, sensitivity:old.sensitivity,
            use_chat:old.use_chat, use_audio:old.use_audio, command:old.use_chat, ..Self::default() }
    }

    pub fn normalize(&mut self) {
        self.pre=self.pre.clamp(3,120);
        self.post=self.post.clamp(1,60);
        self.command_pre=self.command_pre.clamp(3,120);
        self.command_post=self.command_post.clamp(1,60);
        self.min_score=self.min_score.min(90);
        self.sensitivity=self.sensitivity.clamp(1,5);
    }

    pub fn window(&self, command:bool) -> (u32,u32) {
        if command { (self.command_pre,self.command_post) } else { (self.pre,self.post) }
    }
}

/// Слово должно быть целым. Не принимаем за команды ссылки, ники и «не клипай».
pub fn request(text:&str) -> Option<String> {
    static CLIP: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(
        r"^(?:за|на|вы|с|от)?кли+п+(?:ать|овать|нуть|ните|ни|ани|аните|айте|ай|уй|уйте|ануть|ируй(?:те)?|ан[её]те|ан[её]м|а[её]м|н[её]м|у[её]м|а|у|ом|е|ы|ов|ам|ами|ах|чик(?:а|и|ов)?)?$|^(?:clip+|clipping|clipit)$"
    ).unwrap());
    let mut negate = 0u8;
    for piece in text.split_whitespace() {
        if piece.starts_with('@') || piece.contains("://") || piece.contains("www.") || piece.contains('/') { continue; }
        for word in piece.split(|c:char| !c.is_alphanumeric() && c!='_').filter(|w| !w.is_empty()) {
            let w=word.to_lowercase();
            if matches!(w.as_str(),"не"|"нет"|"без"|"никаких"|"dont"|"don"|"never"|"no"|"not") {
                negate=3;
                continue;
            }
            if negate==0 && w.len() <= 48 && CLIP.is_match(&w) {
                return Some(w);
            }
            negate=negate.saturating_sub(1);
        }
    }
    None
}

#[derive(Clone,Debug)]
pub struct Pending {
    pub event:f64,
    pub due:f64,
    pub by:&'static str,
    pub word:Option<String>,
    pub pre:u32, pub post:u32,
}

impl Pending {
    pub fn new(event:f64,by:&'static str,word:Option<String>,settings:&Settings) -> Self {
        let (pre,post)=settings.window(word.is_some());
        Self { event, due:event+post as f64, by, word, pre, post }
    }
}

/// Один всплеск чата — один клип. У команды приоритет над автоматической реакцией.
pub fn enqueue_command(pending:&mut Vec<Pending>, last:&mut f64, time:f64, word:String, settings:&Settings) -> bool {
    if !settings.command || time-*last < 20.0 { return false; }
    pending.retain(|p| p.word.is_some() || (time-p.event).abs()>12.0);
    pending.push(Pending::new(time,"по команде чата",Some(word),settings));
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
    pub fn trim(&mut self,dir:&Path,keep:f64) {
        let Some((_,last))=self.closed.last_key_value() else { return };
        let limit=last.end-keep;
        while self.closed.first_key_value().is_some_and(|(_,s)|s.end<limit) {
            if let Some((idx,_))=self.closed.pop_first() { let _=std::fs::remove_file(segment(dir,idx)); }
        }
    }
    pub fn window(&self,m:&Pending)->Option<Window>{
        let origin=self.origin?;
        let a=(m.event-origin-m.pre as f64).max(self.closed.first_key_value()?.1.start);
        let b=(m.event-origin+m.post as f64).min(self.closed.last_key_value()?.1.end);
        if b-a < 0.04 { return None; }
        let parts:Vec<_>=self.closed.values().filter(|s|s.end>a && s.start<b).copied().collect();
        let seek=(a-parts.first()?.start).max(0.0);
        Some(Window { parts,seek,len:b-a, start:origin+a })
    }
}

pub struct Window { parts:Vec<Segment>, pub seek:f64, pub len:f64, pub start:f64 }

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
    pub fn materialize(&self,work:&SessionDir)->Result<PathBuf,String> {
        let tmp=work.0.join("window.mkv");
        let list=work.0.join("parts.ffconcat");
        let r=ff::run_stoppable(&["-f","concat","-safe","1","-i",&list.to_string_lossy(),
            "-map","0:v:0","-map","0:a:0?","-c","copy",&tmp.to_string_lossy()],
            &AtomicBool::new(false),std::time::Duration::from_secs(90));
        if !ff::ok(&r) { return Err(ff::err_text(&r)); }
        Ok(tmp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chat_variants_and_repeated_requests() {
        for text in ["КЛИП!", "дайте клип", "заклипуй", "клипните это", "клипуйте", "клипаните!!","Клипни","клипайте", "clip it", "!clip", "КЛИИИППП","клипчик"] {
            assert!(request(text).is_some(),"{text}");
        }
        for text in ["клипер", "клипборд", "клиповать123", "не клипайте", "не надо клипать", "не делай клип", "don't clip", "https://x.ru/clip", "@clip", "эклипс", "my_clip"] {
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
