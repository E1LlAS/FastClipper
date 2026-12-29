//! A result is evidence for one media revision, one request, and one span.
//! Masks and captions are authored project layers, not evidence in themselves.
use crate::edit::Edit;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::time::SystemTime;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct MediaRevision {
    path: String,
    bytes: u64,
    modified: SystemTime,
}
impl MediaRevision {
    fn read(path: &str) -> Option<Self> {
        let m=std::fs::metadata(path).ok()?;
        m.is_file().then_some(Self { path:path.to_owned(), bytes:m.len(), modified:m.modified().ok()? })
    }
    fn is_current(&self,path:&str)->bool {
        path==self.path && Self::read(path).as_ref()==Some(self)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct SpeechOrigin {
    source: MediaRevision,
    track: Option<usize>,
    from: f64,
    to: f64,
}
impl SpeechOrigin {
    pub(crate) fn capture(edit:&Edit)->Option<Self> {
        if !bounds(edit) { return None; }
        Some(Self { source:MediaRevision::read(&edit.path)?, track:edit.audio_track, from:edit.a, to:edit.b })
    }
    pub(super) fn matches_request(&self,edit:&Edit)->bool {
        self.covers(edit) && self.from==edit.a && self.to==edit.b
    }
    pub(super) fn covers(&self,edit:&Edit)->bool {
        bounds(edit) && self.track==edit.audio_track && self.from<=edit.a && self.to>=edit.b
          && self.source.is_current(&edit.path)
    }
    pub(super) fn matches_track(&self, edit:&Edit)->bool {
        self.track==edit.audio_track && self.source.is_current(&edit.path)
    }
}

/// Recording where a suggested beep was added lets us flag it after a voice
/// switch even if a new recognition has already replaced the old transcript.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct SpeechSignal {
    origin: SpeechOrigin,
    #[serde(default,skip_serializing_if="is_false")]
    unverified: bool,
    from: f64,
    to: f64,
}
fn is_false(value:&bool)->bool { !*value }
impl SpeechSignal {
    pub(super) fn new(origin:&SpeechOrigin, edit:&Edit, range:&crate::edit::Range)->Self {
        Self {origin:origin.clone(),unverified:false,from:edit.a+range.t0,to:edit.a+range.t1}
    }
    pub(super) fn identifies(&self,edit:&Edit,range:&crate::edit::Range)->bool {
        !range.cut && range.beep>0. && (self.from-(edit.a+range.t0)).abs()<=0.02
            && (self.to-(edit.a+range.t1)).abs()<=0.02
    }
    pub(super) fn invalidate(&mut self) {self.unverified=true;}
    pub(super) fn belongs_to(&self, current:Option<&SpeechOrigin>)->bool {
        !self.unverified && current.is_some_and(|now|self.origin.track==now.track && self.origin.source==now.source)
    }
}

fn bounds(edit:&Edit)->bool { edit.a.is_finite() && edit.a>=0. && edit.b.is_finite() && edit.b>edit.a }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all="snake_case")]
pub(super) enum VisualMode {
    Quick,
    #[default]
    Accurate,
    Strict,
}
impl VisualMode {
    pub(super) fn label(self)->&'static str {
        match self { Self::Quick=>crate::t("Быстрый"), Self::Accurate=>crate::t("Точный"), Self::Strict=>crate::t("Строгий") }
    }
    pub(super) fn sample_hz(self)->u32 { if self==Self::Strict {15} else {6} }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct VisualCoverage {
    revision: u8,
    source: MediaRevision,
    mode: VisualMode,
    layout: String,
    from: f64,
    to: f64,
    samples: usize,
}
impl VisualCoverage {
    const REVISION:u8=1;
    pub(super) fn capture(edit:&Edit,mode:VisualMode)->Option<Self> {
        if !bounds(edit) {return None;}
        Some(Self { revision:Self::REVISION, source:MediaRevision::read(&edit.path)?,
            mode, layout:visual_layout_key(edit), from:edit.a, to:edit.b, samples:0 })
    }
    pub(super) fn matches_input(&self,edit:&Edit,mode:VisualMode)->bool {
        bounds(edit) && self.revision==Self::REVISION && self.mode==mode
            && self.from==edit.a && self.to==edit.b && self.layout==visual_layout_key(edit)
            && self.source.is_current(&edit.path)
    }
    pub(super) fn confirm(mut self, samples:usize)->Option<Self> {
        (samples==sample_count(self.to-self.from,self.mode.sample_hz())).then(|| {
            self.samples=samples;
            self
        })
    }
    pub(super) fn is_current(&self,edit:&Edit,mode:VisualMode)->bool {
        self.samples>0 && self.samples==sample_count(self.to-self.from,self.mode.sample_hz())
            && self.matches_input(edit, mode)
    }
}

pub(super) fn visual_layout_key(e:&Edit)->String {
    let frames=if e.scenes.is_empty(){&e.rects[..]}else{&[]};
    // No dependence on the current playhead/selected scene or authored masks.
    let (mode,shape,crop,x,placements,center)=e.stable_framing();
    let mut layout=format!("{:?}",(e.size,mode,shape,crop,(x,placements,center),frames,&e.scenes,e.sdvg,e.sdvg_top,e.sdvg_h,e.sdvg_pan,&e.stock));
    if !e.stable_edges().blurred() {layout.push_str("/black-edges");}
    if e.studio.needs_frames(){layout.push_str(&format!("/studio/{:016x}",e.studio.fingerprint(true)));}
    format!("{:x}", Sha256::digest(layout))
}

pub(super) fn sample_count(duration:f64,rate:u32)->usize {
    if !duration.is_finite() || duration<=0. || rate==0 {return 0;}
    ((duration*rate as f64-1e-7).ceil() as usize).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn proof_is_bound_to_audio_track_media_revision_and_cut() {
        let p=std::env::temp_dir().join(format!("fc-test-asr-origin-{:x}",rand::random::<u64>()));
        std::fs::write(&p,b"synthetic sample").unwrap();
        let mut e=Edit{path:p.to_string_lossy().into_owned(), a:2., b:6., audio_track:Some(0), ..Default::default()};
        let s=SpeechOrigin::capture(&e).unwrap();
        assert!(s.matches_request(&e));
        e.a=2.5;
        assert!(s.covers(&e));
        assert!(!s.matches_request(&e));
        e.b=7.;
        assert!(!s.covers(&e));
        e.b=5.;
        e.audio_track=Some(1);
        assert!(!s.covers(&e));
        e.audio_track=Some(0);
        std::fs::write(&p,b"new synthetic source revision").unwrap();
        assert!(!s.covers(&e));
        std::fs::remove_file(p).unwrap();
    }

    #[test]
    fn visual_proof_requires_all_frames_and_exact_layout_and_mode() {
        let p=std::env::temp_dir().join(format!("fc-test-visual-origin-{:x}",rand::random::<u64>()));
        std::fs::write(&p,b"synthetic source").unwrap();
        let mut e=Edit {path:p.to_string_lossy().into_owned(), b:2., ..Default::default()};
        let strict=VisualCoverage::capture(&e,VisualMode::Strict).unwrap();
        assert!(!strict.is_current(&e,VisualMode::Strict));
        assert!(strict.clone().confirm(29).is_none());
        let complete=strict.confirm(30).unwrap();
        assert!(complete.is_current(&e,VisualMode::Strict));
        assert!(!complete.is_current(&e,VisualMode::Quick));
        e.fill_x=0.7;
        assert!(!complete.is_current(&e,VisualMode::Strict));
        std::fs::remove_file(p).unwrap();
    }
}
