//! A portrait shot owns its camera setup. The project still has a single
//! output size. Wide and free-size canvases never overwrite the portrait track.
use super::*;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Framing {
    mode: String,
    shape: FrameShape,
    crop: Option<Rect4>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    alternate_crop: Option<Rect4>,
    fill_x: f64,
    placements: [Option<[f32; 3]>; 3],
    center_stack: bool,
    #[serde(default, skip_serializing_if = "EdgeFill::blurred")]
    pub(super) edges: EdgeFill,
}

fn portrait(mode: &str) -> bool {
    matches!(mode, "split" | "fill" | "fit" | "crop")
}

impl Framing {
    pub(super) fn restore(&self, edit: &mut Edit) {
        if !portrait(&self.mode) { return; }
        edit.mode.clone_from(&self.mode);
        edit.shape = self.shape;
        edit.edges = self.edges;
        edit.crop = self.crop;
        edit.alternate_crop = self.alternate_crop;
        edit.fill_x = self.fill_x;
        edit.placements[..3].copy_from_slice(&self.placements);
        edit.center_stack = self.center_stack;
        if self.mode == "crop" {
            edit.crop = Some(edit.portrait_crop(self.crop.unwrap_or([0., 0., 1., 1.])));
        }
    }
}

impl Edit {
    pub(crate) fn portrait_canvas(&self) -> bool { portrait(&self.mode) }

    pub(super) fn framing(&self) -> Framing {
        Framing {
            mode: self.mode.clone(), shape: self.shape, crop: self.crop,
            alternate_crop: self.alternate_crop,
            fill_x: self.fill_x, placements: std::array::from_fn(|i| self.placements[i]),
            center_stack: self.center_stack, edges: self.edges,
        }
    }

    // Old drafts only store split rectangles. Materialize the inherited
    // properties once, before the first local change, not on every seek.
    pub(crate) fn localize_framing(&mut self) {
        if self.portrait_canvas() && self.scenes.first().is_some_and(|s| s.framing.is_none()) {
            let current = self.framing();
            for scene in &mut self.scenes {
                scene.framing.get_or_insert_with(|| current.clone());
            }
        }
    }

    pub(super) fn restore_shot(&mut self) {
        if let Some(shot) = self.scenes.get(self.scene) {
            self.rects.clone_from(&shot.rects);
            self.active = self.active.min(self.rects.len().saturating_sub(1));
            if self.portrait_canvas() && let Some(view) = shot.framing.clone() {
                view.restore(self);
            }
        }
    }

    fn other_view(&self, index: usize) -> Option<&Framing> {
        if index == self.scene || !self.portrait_canvas() { return None; }
        self.scenes.get(index)?.framing.as_ref()
    }

    /// Resolve a source-clock shot without copying the footage, annotations,
    /// speech data, masks or the complete list of shots on every video frame.
    pub(super) fn scene_geometry(&self, index: usize) -> Option<Edit> {
        let view = self.other_view(index)?;
        // The common case is a moving webcam with only its UVs changing.
        if self.mode == "split" && view.mode == "split" && self.center_stack == view.center_stack
            && self.edges == view.edges {
            return None;
        }
        let mut shot = Edit {
            size: self.size, a: self.a, b: self.b, look: self.look.clone(),
            sdvg: self.sdvg, sdvg_h: self.sdvg_h, sdvg_top: self.sdvg_top,
            sdvg_pan: self.sdvg_pan, stock: self.stock.clone(), stock_size: self.stock_size,
            ..Default::default()
        };
        view.restore(&mut shot);
        Some(shot)
    }

    pub(super) fn mode_at_scene(&self, index: usize) -> &str {
        self.other_view(index).map_or(&self.mode, |s| &s.mode)
    }

    pub(super) fn compatible_camera_layout(&self, before: usize, after: usize) -> bool {
        let centered = |i| self.other_view(i).map_or(self.center_stack, |shot| shot.center_stack);
        after < self.scenes.len()
            && self.mode_at_scene(before) == "split" && self.mode_at_scene(after) == "split"
            && centered(before) == centered(after)
    }

    pub(crate) fn shape_at(&self, index: usize, at: f64) -> FrameShape {
        let i = self.scene_at(at);
        if self.mode_at_scene(i) == "split" && i != self.scene && let Some(shot) = self.scenes.get(i) {
            return shot.rects.get(index).map(|r| r.shape).unwrap_or_default();
        }
        self.other_view(i).map_or_else(|| self.frame_shape(index), |s| s.shape)
    }

    /// Batch presets can copy geometry without the edge treatment, or the reverse.
    pub(crate) fn apply_edges_from(&mut self, original: &Edit) {
        self.edges = original.edges;
        for shot in &mut self.scenes {
            if let Some(view) = &mut shot.framing {
                let i = original.scene_at(shot.at);
                view.edges = original.other_view(i).map_or(original.edges, |old| old.edges);
            }
        }
        if let Some(view) = self.scenes.get(self.scene).and_then(|s| s.framing.as_ref())
            && self.portrait_canvas() {
            self.edges = view.edges;
        }
    }

    pub(crate) fn stable_edges(&self) -> EdgeFill {
        self.other_view(0).map_or(self.edges, |first| first.edges)
    }

    pub(crate) fn crop_at(&self, at: f64) -> Option<Rect4> {
        self.other_view(self.scene_at(at)).map_or(self.crop, |s| s.crop)
    }

    // A selected scene mirrors its saved fields in Edit. Merely moving the
    // playhead must not create an undo step or invalidate a privacy review.
    pub(crate) fn stable_framing(&self) -> (&str, FrameShape, Option<Rect4>, f64, [Option<[f32; 3]>; 4], bool) {
        if self.portrait_canvas() && let Some(first) = self.scenes.first().and_then(|s| s.framing.as_ref()) {
            let mut placements = self.placements;
            placements[..3].copy_from_slice(&first.placements);
            (&first.mode, first.shape, first.crop, first.fill_x, placements, first.center_stack)
        } else {
            (&self.mode, self.shape, self.crop, self.fill_x, self.placements, self.center_stack)
        }
    }

    /// The largest crop inside a source rectangle matching the current
    /// portrait canvas. This also handles a separate stock-video strip.
    pub(crate) fn portrait_crop(&self, rect: Rect4) -> Rect4 {
        let rect = if rect.iter().all(|n| (0. ..=1.).contains(n)) && rect[2]>rect[0] && rect[3]>rect[1] {
            rect
        } else { [0.,0.,1.,1.] };
        let [l,t,r,b] = rect;
        let ratio = 1080. / self.main_h().max(1) as f64
            * self.size.1.max(1) as f64 / self.size.0.max(1) as f64;
        if ((r-l) - (b-t)*ratio).abs() <= 1e-10 { return rect; }
        let w = (r - l).min((b - t) * ratio);
        let h = w / ratio;
        [(l + r - w) * 0.5, (t + b - h) * 0.5, (l + r + w) * 0.5, (t + b + h) * 0.5]
    }

    pub(crate) fn set_framing(&mut self, mode: &str) {
        if self.mode == mode { return; }
        self.localize_framing();
        self.save_scene();
        if !portrait(mode) {
            if self.portrait_canvas() {
                self.portrait = Some(self.framing());
            }
            self.mode = mode.into();
            return;
        }
        if !self.portrait_canvas() {
            self.mode = "fit".into();
            if let Some(view) = self.portrait.take() { view.restore(self); }
            self.restore_shot();
            self.localize_framing();
        }
        // Fit and crop share the interactive source handles but not their UVs.
        // Switching back from a close-up must reveal the original fitted shot.
        if (self.mode=="crop") != (mode=="crop") {
            std::mem::swap(&mut self.crop,&mut self.alternate_crop);
        }
        self.mode = mode.into();
        if mode == "split" {
            if let Some(shot) = self.scenes.get(self.scene) { self.rects.clone_from(&shot.rects); }
            if self.rects.is_empty() { self.default_rects(); }
            self.active = self.active.min(self.rects.len().saturating_sub(1));
        } else if mode == "crop" {
            self.crop = Some(self.portrait_crop(self.crop.or(self.alternate_crop).unwrap_or([0., 0., 1., 1.])));
        }
        self.save_scene();
    }

    pub(crate) fn restore_portrait(&mut self) {
        if self.portrait_canvas() { return; }
        let mode = self.scenes.get(self.scene).and_then(|s| s.framing.as_ref())
            .or(self.portrait.as_ref()).map(|view| view.mode.clone())
            .unwrap_or_else(|| if self.scenes.is_empty() { "fit" } else { "split" }.to_owned());
        self.set_framing(&mode);
    }

    pub(crate) fn reset_framing(&mut self) {
        self.localize_framing();
        if self.mode == "split" {
            self.center_stack = true;
            self.default_rects();
        } else {
            if self.mode == "fill" { self.fill_x = 0.5; }
            else if self.mode == "crop" { self.crop = Some(self.portrait_crop([0., 0., 1., 1.])); }
            else { self.crop = None; }
            self.set_placement(0, None);
            self.shape = FrameShape::Rect;
        }
        self.save_scene();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setup() -> Edit {
        let mut e = Edit { size:(640,360), b:2., dur:2., has_audio:false, ..Default::default() };
        e.set_framing("split");
        e.rects[0].rect = [0.,0.,0.3,1.];
        e.rects[1].rect = [0.7,0.,1.,1.];
        e
    }

    fn mix(e: &mut Edit) {
        assert!(e.split_scene(0.5));
        e.set_framing("fit");
        assert!(e.split_scene(1.));
        e.set_framing("crop");
        e.set_rect(0,[0.72,0.,1.,1.]);
        assert!(e.split_scene(1.5));
        e.set_framing("fill");
        e.fill_x=0.15;
        e.save_scene();
    }

    #[test]
    fn dormant_split_survives_reset_and_center_is_local_in_old_drafts() {
        let mut e=setup();
        e.rects[1].placement=Some([0.63,0.84,1.13]);
        assert!(e.split_scene(1.));
        let mut old=serde_json::to_value(&e).unwrap();
        for scene in old["scenes"].as_array_mut().unwrap() { scene.as_object_mut().unwrap().remove("framing"); }
        let mut e:Edit=serde_json::from_value(old).unwrap();
        let saved=serde_json::to_value(&e.rects).unwrap();
        e.set_framing("fit");
        e.set_placement(0,Some([0.3,0.4,1.3]));
        e.reset_framing();
        assert!(e.placement(0).is_none());
        e.set_framing("split");
        assert_eq!(saved,serde_json::to_value(&e.rects).unwrap());
        e.center_stack=false;
        e.save_scene();
        assert!(e.select_scene(0.25));
        assert!(e.center_stack);
        assert!(e.select_scene(1.25));
        assert!(!e.center_stack);
    }

    #[test]
    fn a_mode_or_centering_change_interrupts_automatic_camera_tracking() {
        let mut e=setup();
        assert!(e.split_scene(1.));
        e.scenes[0].camera_tween=Some(scenes::CameraTween{frame:0,start:None});
        assert!(e.same_camera_shot(0,1));
        e.set_framing("fit");
        assert!(!e.same_camera_shot(0,1));
        e.set_framing("split");
        e.center_stack = !e.center_stack;
        assert!(!e.same_camera_shot(0,1));
    }

    #[test]
    fn fitted_frame_and_close_up_remember_independent_crops() {
        let mut e=setup();
        e.set_framing("fit");
        e.crop=Some([0.1,0.2,0.8,0.9]);
        let fit=e.crop;
        e.set_framing("crop");
        e.set_rect(0,[0.65,0.15,0.96,0.86]);
        let camera=e.crop;
        assert_ne!(fit,camera);
        e.set_framing("fit");
        assert_eq!(fit,e.crop);
        e.reset_framing();
        e.set_framing("crop");
        assert_eq!(camera,e.crop);
        e.set_framing("fit");
        assert!(e.crop.is_none());
    }

    #[test]
    fn source_clock_resolves_mixed_shots_across_seek_canvas_merge_and_preset() {
        let mut e=setup();
        mix(&mut e);
        let frames=|e:&Edit,t| e.regions_at(108.,192.,t).into_iter().filter_map(|(dst,s)| {
            if let Src::Frame(uv)=s { Some((dst,uv)) } else { None }
        }).collect::<Vec<_>>();
        let times=[0.49,0.5,1.,1.5];
        let initial=times.map(|at| frames(&e,at));
        assert_eq!(initial[0].len(),2);
        assert!(initial[1][0].0[1]>50.);
        assert!(initial[2][0].1[0]>0.7);
        assert!(initial[3][0].1[2]<0.34);
        let key=e.privacy_layout();
        for (t,mode) in times.into_iter().zip(["split","fit","crop","fill"]) {
            e.select_scene(t);
            assert_eq!(e.mode,mode);
            assert_eq!(key,e.privacy_layout());
            assert_eq!(times.map(|at|frames(&e,at)),initial);
            assert_eq!(e.out_size(),(1080,1920));
        }
        e.set_framing("wide");
        e.reset_framing();
        assert_eq!(e.out_size(),(1920,1080));
        assert!(!e.select_scene(0.2));
        e.restore_portrait();
        assert_eq!(times.map(|at|frames(&e,at)),initial);
        let reopened:Edit=serde_json::from_slice(&serde_json::to_vec(&e).unwrap()).unwrap();
        assert_eq!(times.map(|at|frames(&reopened,at)),initial);
        let mut dest=setup();
        dest.apply_preset(&e.to_preset("mix"));
        assert_eq!(dest.mode,"split");
        assert_eq!(dest.mode_at_scene(1),"fit");
        assert_eq!(dest.mode_at_scene(2),"crop");
        dest.merge_selected(0,2,1);
        assert_eq!(dest.mode,"fit");
        assert_eq!(dest.scenes.len(),2);
        dest.select_scene(1.7);
        dest.merge_scene();
        assert!(dest.scenes.is_empty());
        assert_eq!(dest.mode,"fit");
    }

    #[test]
    #[ignore="requires local FFmpeg"]
    fn mixed_shots_export_real_frames() {
        let dir=std::env::temp_dir().join(format!("fc_framing_{:016x}",rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let src=dir.join("color-bars.mp4");
        let out=dir.join("mixed.mp4");
        let video="color=red:s=640x360:r=30:d=2,drawbox=x=200:y=0:w=240:h=360:c=lime:t=fill,drawbox=x=440:y=0:w=200:h=360:c=blue:t=fill";
        assert!(ff::ok(&ff::run(&["-f","lavfi","-i",video,"-threads","1","-c:v","libx264",&src.to_string_lossy()])));
        let mut e=setup();
        e.path=src.to_string_lossy().into_owned();
        mix(&mut e);
        e.export(&out).unwrap();
        assert_eq!(ff::probe(&out.to_string_lossy()).1,(1080,1920));
        let bytes=ff::run(&["-i",&out.to_string_lossy(),"-vf","scale=18:32","-pix_fmt","rgb24","-f","rawvideo","-"]).stdout;
        assert_eq!(bytes.len(),60*18*32*3);
        let at=|n:usize,y:usize,c:usize| bytes[((n*32+y)*18+9)*3+c];
        assert!(at(14,8,0)>205 && at(14,24,2)>205);
        assert!(at(15,16,1)>205 && at(29,16,1)>205);
        assert!(at(30,16,2)>205 && at(44,16,2)>205);
        assert!(at(45,16,0)>205 && at(59,16,0)>205);
        println!("Verified all three edit boundaries in {}",out.display());
    }
}
