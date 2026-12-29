//! Two ordinary, independently recoverable jobs, with one editable source.
use super::*;
use crate::edit::studio::keys::Target;

impl Request {
    pub(super) fn pair_hint(&self) -> &'static str {
        if self.edit.portrait_canvas() {
            crate::t("9:16 — текущая разметка. 16:9 — весь исходник с размытыми краями.")
        } else if self.edit.mode == "wide" {
            if self.has_portrait() {
                crate::t("16:9 — текущий кадр. 9:16 — сохранённые вертикальные сцены.")
            } else {
                crate::t("16:9 — текущий кадр. 9:16 — весь исходник с размытыми краями.")
            }
        } else if self.has_portrait() {
            crate::t("9:16 — сохранённые вертикальные сцены. 16:9 — весь исходник.")
        } else {
            crate::t("В обоих файлах будет весь исходник. Свободные края заполнятся размытым фоном.")
        }
    }

    fn has_portrait(&self) -> bool {
        self.edit.portrait.is_some() || !self.edit.scenes.is_empty()
    }

    pub(super) fn pair_camera_note(&self) -> Option<&'static str> {
        if self.edit.mode == "wide" && self.has_portrait() { return None; }
        let camera = self.edit.studio.tracks.iter().any(|t| matches!(t.target, Target::Frame(_)))
            || !self.edit.studio.follows.is_empty() || !self.edit.studio.cutouts.is_empty();
        match (camera, self.edit.has_sdvg()) {
            (true, true) => Some(crate::t("На полном исходнике виден фон камеры. Эффекты камеры и дополнительное видео отключены.")),
            (true, false) => Some(crate::t("На полном исходнике эффекты камеры отключены. Фон камеры может стать виден.")),
            (false, true) => Some(crate::t("В версии с полным исходником нет дополнительного видео.")),
            _ => None,
        }
    }

    fn full_source(&mut self, mode: &str) {
        let e = &mut self.edit;
        e.set_framing(mode);
        e.reset_framing();
        // Per-camera curves/mattes describe the old slots, not the new
        // full-frame source. Keep all non-camera overlays and privacy masks.
        e.sdvg = false;
        e.studio.tracks.retain(|t| !matches!(t.target, Target::Frame(_)));
        e.studio.follows.clear();
        e.studio.cutouts.clear();
    }

    /// Keep the source identity and draft stamp on both jobs. The active
    /// canvas is submitted last so normal revision handling prefers its path.
    pub(crate) fn jobs(self) -> Vec<Self> {
        if !self.paired { return vec![self]; }
        let title: String = self.title().chars().take(165).collect();
        let portrait_first = self.edit.mode == "wide";
        let mut portrait = self.clone();
        let mut wide = self;
        if !portrait.edit.portrait_canvas() {
            if portrait.has_portrait() { portrait.edit.restore_portrait(); }
            else { portrait.full_source("fit"); }
        }
        if wide.edit.mode != "wide" { wide.full_source("wide"); }
        portrait.clip.title = format!("{title} · 9:16");
        wide.clip.title = format!("{title} · 16:9");
        if portrait_first { vec![portrait, wide] } else { vec![wide, portrait] }
    }

    pub(super) fn aspect_suffix(&self) -> &'static str {
        if !self.paired { "" } else if self.edit.mode == "wide" { "_16x9" } else { "_9x16" }
    }
}

impl forecast::Estimate {
    pub(super) fn combined(self, other: Self) -> Self {
        Self {
            bytes: self.bytes.saturating_add(other.bytes),
            output_budget: self.output_budget.saturating_add(other.output_budget),
            temporary: self.temporary.saturating_add(other.temporary),
            fragments: self.fragments.saturating_add(other.fragments),
            seconds: self.seconds + other.seconds,
            samples: self.samples.min(other.samples),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queue_pair_keeps_both_canvases_and_the_original_draft() {
        let dir=testkit::temporary();
        let mut request=testkit::request(&dir.0,"pair");
        assert_eq!(request.clone().jobs().len(),1);
        request.paired=true;
        request.edit.set_framing("split");
        request.edit.sdvg=true;
        assert!(request.pair_camera_note().is_some());
        assert!(request.edit.split_scene(2.));
        request.edit.set_framing("fit");
        request.edit.crop=Some([0.12,0.2,0.6,0.8]);
        request.edit.set_placement(0,Some([0.32,0.4,1.3]));
        request.edit.save_scene();
        let original=serde_json::to_value(&request.edit).unwrap();
        let pair=request.clone().jobs();
        assert_eq!(pair.len(),2);
        assert!(!pair[0].edit.sdvg && pair[1].edit.sdvg);
        assert_eq!(pair[0].edit.out_size(),(1920,1080));
        assert_eq!(pair[0].edit.crop,None);
        assert_eq!(pair[0].edit.placement(0),None);
        assert_eq!(pair[1].edit.out_size(),(1080,1920));
        assert_eq!(serde_json::to_value(&pair[1].edit).unwrap(),original);
        assert_eq!(serde_json::to_value(&request.edit).unwrap(),original);
        request.edit.set_framing("wide");
        assert!(request.pair_camera_note().is_none());
        request.edit.crop=Some([0.1,0.,0.9,1.]);
        let pair=request.clone().jobs();
        assert_eq!(pair[0].edit.crop,Some([0.12,0.2,0.6,0.8]));
        assert_eq!(pair[0].edit.placement(0),Some([0.32,0.4,1.3]));
        assert_eq!(pair[1].edit.crop,request.edit.crop);
        for job in &pair {
            assert_eq!(job.stamp, request.stamp);
            assert_eq!(job.clip.id, request.clip.id);
        }
    }

    #[test]
    fn queue_pair_without_portrait_uses_the_entire_source() {
        let dir=testkit::temporary();
        let mut request=testkit::request(&dir.0,"pair");
        request.paired=true;
        request.edit.mode="wide".into();
        request.edit.crop=Some([0.1,0.1,0.8,0.8]);
        let pair=request.jobs();
        assert_eq!(pair[0].edit.mode,"fit");
        assert!(pair[0].edit.crop.is_none());
        assert_ne!(pair[0].aspect_suffix(),pair[1].aspect_suffix());
    }
}
