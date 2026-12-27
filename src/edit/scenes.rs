use super::*;

/// Старт по времени исходника. Изменение границ клипа не сдвигает смену сцен.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrameScene {
    pub at: f64,
    pub rects: Vec<FrameRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) framing: Option<framing::Framing>,
    /// None is a hard cut (including all existing drafts / manual scenes).
    /// Only this camera's crop interpolates; game, shapes and weights stay put.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera_tween: Option<CameraTween>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct CameraTween {
    pub frame: usize,
    /// The first scene always starts at zero in the editor. Its motion can
    /// start at a later selected source time without jumping on clip open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
}

struct Tween {
    frame: usize,
    start: f64,
    end: f64,
    from: Rect4,
    to: Rect4,
}

fn linear_crop(from: Rect4, to: Rect4, elapsed: f64) -> Rect4 {
    let q = elapsed.clamp(0., 1.);
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * q)
}

fn crop_aspect(r: Rect4) -> Option<f64> {
    let (w,h) = (r[2]-r[0],r[3]-r[1]);
    (r.iter().all(|v| v.is_finite() && (0. ..=1.).contains(v)) && w > 0. && h > 0.).then(|| w/h)
}

impl Edit {
    pub fn save_scene(&mut self) {
        if !self.portrait_canvas() || self.scenes.is_empty() { return; }
        let view = self.scenes.get(self.scene).and_then(|s| s.framing.as_ref()).map(|_| self.framing());
        if let Some(scene) = self.scenes.get_mut(self.scene) {
            if self.mode == "split" { scene.rects.clone_from(&self.rects); }
            scene.framing = view;
        }
    }
    pub fn scene_at(&self, at: f64) -> usize {
        self.scenes
            .partition_point(|s| s.at <= at + 1e-7)
            .saturating_sub(1)
    }
    fn scene_rects(&self, index: usize) -> &[FrameRect] {
        if index == self.scene { &self.rects } else { &self.scenes[index].rects }
    }

    fn tween_at(&self, index: usize) -> Option<Tween> {
        let scene = self.scenes.get(index)?;
        let marker = scene.camera_tween?;
        let next = self.scenes.get(index + 1)?;
        if !self.compatible_camera_layout(index, index + 1) { return None; }
        let before = self.scene_rects(index);
        let after = self.scene_rects(index+1);
        let from = before.get(marker.frame)?;
        let to = after.get(marker.frame)?;
        let start = marker.start.unwrap_or(scene.at).max(scene.at);
        if !start.is_finite() || !next.at.is_finite() || next.at <= start
            || before.len() != after.len() || from.name != to.name || !from.name.starts_with("Камера")
            || from.shape != to.shape || from.free != to.free || from.rect == to.rect
        {
            return None;
        }
        // A free camera's UV aspect controls preview backdrop geometry; if the
        // user manually changes aspect mid-ramp, preserve it as a hard cut
        // rather than stretching an interpolated camera through that boundary.
        let (ar, br) = (crop_aspect(from.rect)?, crop_aspect(to.rect)?);
        if from.free && (ar/br - 1.).abs() > 0.01 { return None; }
        Some(Tween { frame:marker.frame,start,end:next.at,from:from.rect,to:to.rect })
    }

    /// An automatic point isn't a new shot when other frames and layout
    /// remain identical. Useful for the existing redaction tracker.
    pub(crate) fn same_camera_shot(&self, before:usize, after:usize) -> bool {
        if before==after { return true; }
        if !self.compatible_camera_layout(before, after) { return false; }
        before.checked_add(1)==Some(after) && self.scenes.get(before).and_then(|s|s.camera_tween).is_some_and(|marker| {
            let from=self.scene_rects(before);
            let to=self.scene_rects(after);
            if from.len()!=to.len() { return false; }
            let moved=self.tween_at(before).is_some();
            from.iter().zip(to).enumerate().all(|(i,(a,b))| {
                a.placement==b.placement && a.name==b.name && a.shape==b.shape && a.free==b.free && a.weight==b.weight
                    && (a.rect==b.rect || i==marker.frame && moved)
            })
        })
    }

    pub(super) fn preview_scene(&self, source_at: f64) -> std::borrow::Cow<'_, [FrameRect]> {
        use std::borrow::Cow;
        if self.scenes.is_empty() || !source_at.is_finite() { return Cow::Borrowed(&self.rects); }
        let index = self.scene_at(source_at);
        let rects = self.scene_rects(index);
        let Some(tween) = self.tween_at(index) else { return Cow::Borrowed(rects); };
        let mut result = rects.to_vec();
        result[tween.frame].rect = linear_crop(tween.from,tween.to,(source_at-tween.start)/(tween.end-tween.start));
        Cow::Owned(result)
    }

    pub(crate) fn make_camera_transition_cut(&mut self) -> bool {
        self.scenes.get_mut(self.scene).and_then(|s|s.camera_tween.take()).is_some()
    }

    pub fn select_scene(&mut self, at: f64) -> bool {
        if !self.portrait_canvas() || self.scenes.is_empty() || !at.is_finite() {
            return false;
        }
        let index = self.scene_at(at);
        if index == self.scene {
            return false;
        }
        self.save_scene();
        self.scene = index;
        self.restore_shot();
        true
    }
    pub fn can_split_scene(&self, at: f64) -> bool {
        let gap = 1. / 30. - 1e-7;
        self.portrait_canvas()
            && !self.rects.is_empty()
            && at >= self.a + gap
            && at <= self.b - gap
            && self.scenes.iter().all(|s| (at - s.at).abs() >= gap)
    }
    pub fn split_scene(&mut self, at: f64) -> bool {
        if !self.can_split_scene(at) {
            return false;
        }
        self.localize_framing();
        let tween = self.tween_at(self.scene_at(at));
        let rects = self.preview_scene(at).into_owned();
        if self.scenes.is_empty() {
            self.scenes.push(FrameScene {
                at: 0.,
                rects: self.rects.clone(),
                framing: Some(self.framing()),
                camera_tween: None,
            });
        }
        self.select_scene(at);
        self.save_scene();
        self.scene += 1;
        self.rects = rects.clone();
        self.scenes.insert(
            self.scene,
            FrameScene {
                at,
                rects,
                framing: Some(self.framing()),
                camera_tween: tween.map(|m| CameraTween { frame:m.frame, start:(m.start > at).then_some(m.start) }),
            },
        );
        true
    }
    pub fn merge_scene(&mut self) {
        if self.scene == 0 || self.scene >= self.scenes.len() {
            return;
        }
        self.scenes.remove(self.scene);
        self.scene -= 1;
        self.restore_shot();
        self.active = 0;
        if self.scenes.len() == 1 {
            self.scenes.clear();
        }
    }
    pub(super) fn preset_scenes(&self) -> Vec<FrameScene> {
        self.scene_window(self.a, self.b)
    }

    fn scene_window(&self, left:f64, right:f64) -> Vec<FrameScene> {
        if self.scenes.is_empty() || right <= left {
            return vec![];
        }
        let first = self.scene_at(left);
        let mut result: Vec<_> = self.scenes
            .iter()
            .enumerate()
            .skip(first)
            .take_while(|(_, s)| s.at < right)
            .map(|(i, s)| FrameScene {
                at: (s.at - left).max(0.),
                framing: if i == self.scene && self.portrait_canvas() && s.framing.is_some() {
                    Some(self.framing())
                } else { s.framing.clone() },
                rects: if i == first && self.tween_at(i).is_some() {
                    self.preview_scene(left).into_owned()
                } else {
                    self.scene_rects(i).to_vec()
                },
                camera_tween: s.camera_tween.map(|mut marker| {
                    marker.start = if i==first {
                        Some((marker.start.unwrap_or(s.at).max(s.at)-left).max(0.))
                    } else {
                        marker.start.map(|at| (at-left).max(0.))
                    };
                    marker
                }),
            })
            .collect();
        // Preserve the last visible sample of a trimmed ramp without
        // importing hidden hand-set scenes lying beyond the range.
        if let Some(last) = result.last_mut()
            && let Some(tween) = self.tween_at(self.scene_at((right-1e-6).max(left)))
            && tween.start < right && tween.end >= right
        {
            let at = (right-left-1./30.).max(0.);
            if at - last.at > 1./30. {
                let framing=last.framing.clone();
                result.push(FrameScene { at,rects:self.preview_scene(left+at).into_owned(),framing,camera_tween:None });
            } else {
                last.camera_tween = None;
            }
        }
        // The next clip may come from a different shot. A dangling camera
        // marker must never interpolate into it, even if its geometry fits.
        if let Some(last) = result.last_mut() {
            last.camera_tween = None;
        }
        result
    }

    /// Rebase the camera for each surviving shot, including duplicates.
    /// The frame at the end of one shot holds throughout an inserted video.
    pub(crate) fn remap_scenes(&mut self, spans:&[(f64,f64,f64)]) {
        if self.scenes.is_empty() { return; }
        self.save_scene();
        let mut scenes = Vec::new();
        for &(from,to,dst) in spans {
            for mut shot in self.scene_window(self.a+from, self.a+to) {
                shot.at += dst;
                if let Some(tween) = &mut shot.camera_tween
                    && let Some(start) = &mut tween.start {
                    *start += dst;
                }
                scenes.push(shot);
            }
        }
        if let Some(first) = scenes.first_mut() {
            first.at = 0.;
            self.rects.clone_from(&first.rects);
            self.active = self.active.min(self.rects.len().saturating_sub(1));
        }
        self.scenes = scenes;
        self.scene = 0;
        self.restore_shot();
    }

    pub(super) fn load_scenes(&mut self, saved: &[FrameScene]) {
        for sc in saved {
            if !(1..=4).contains(&sc.rects.len())
                || !sc.at.is_finite()
                || sc.at < 0.
                || sc.at >= self.span()
            {
                continue;
            }
            let at = if self.scenes.is_empty() {
                0.
            } else {
                self.a + sc.at
            };
            if self.scenes.last().is_some_and(|last| last.at >= at) {
                continue;
            }
            self.rects.clone_from(&sc.rects);
            self.refit();
            self.scenes.push(FrameScene {
                at,
                rects: self.rects.clone(),
                framing: sc.framing.clone(),
                camera_tween: sc.camera_tween.map(|mut marker| {
                    marker.start = marker.start.map(|at| self.a + at);
                    marker
                }),
            });
        }
        if !self.scenes.is_empty() {
            self.restore_shot();
            self.active = 0;
        }
        if self.scenes.len() == 1 {
            self.scenes.clear();
        }
    }

    fn shot_graph(&self, index: usize, mh: u32, motion: Option<(&Tween, &str)>) -> String {
        let geometry=self.scene_geometry(index);
        let shot=geometry.as_ref().unwrap_or(self);
        if shot.mode == "split" {
            shot.split_graph(mh, self.scene_rects(index), motion)
        } else {
            shot.layout_graph(mh)
        }
    }

    pub(super) fn scene_graph(&self, mh: u32) -> String {
        // Границы считаем после вырезок в кадрах, чтобы стык не дублировал кадр.
        let cuts = self.cuts();
        let cut_map = FrameCuts::new(&cuts);
        let mut spans: Vec<(u64, usize)> = Vec::new();
        for (i, sc) in self.scenes.iter().enumerate().skip(self.scene_at(self.a)) {
            if sc.at >= self.b { break; }
            let relative = (sc.at-self.a).max(0.);
            let frame = if sc.camera_tween.is_some() || i.checked_sub(1).is_some_and(|j| self.tween_at(j).is_some()) {
                let src_frame = (relative*30. - 1e-7).ceil() as u64;
                cut_map.to_visible(src_frame)
            } else {
                (self.cm(relative)*30. - 1e-5).ceil() as u64
            };
            let frame=spans.last().map_or(frame,|(prev,_)| frame.max(*prev));
            if spans.last().is_some_and(|(at,_)| *at == frame) { spans.pop(); }
            spans.push((frame,i));
        }
        if spans.is_empty() { return self.shot_graph(self.scene, mh, None); }
        let n=spans.len();
        if n == 1 {
            let (start,index)=spans[0];
            if let Some(motion)=self.tween_at(index) {
                // perspective's 'in' counter assumes one frame per 1/30 s.
                let mapped=cut_map.source_expression(start,None);
                let graph=self.shot_graph(index,mh,Some((&motion,&mapped)));
                return format!("[0:v]fps=30[fpsscene];{}",graph.replace("[0:v]","[fpsscene]"));
            }
            return self.shot_graph(index,mh,None);
        }
        let tags = |prefix: &str| (0..n).map(|i| format!("[{prefix}{i}]")).collect::<String>();
        let mut graph = format!("[0:v]fps=30,split={n}{}", tags("raw"));
        for (i, (start,index)) in spans.iter().copied().enumerate() {
            let end_frame = spans.get(i+1).map(|(frame,_)| *frame);
            let end = end_frame.map(|end| format!(":end_frame={end}")).unwrap_or_default();
            let mapped=cut_map.source_expression(start,end_frame);
            let motion=self.tween_at(index);
            let part = self
                .shot_graph(index, mh, motion.as_ref().map(|m| (m,mapped.as_str())))
                .replace("[", &format!("[s{i}_"));
            graph += &format!(
                ";[raw{i}]trim=start_frame={start}{end},setpts=PTS-STARTPTS[s{i}_0:v];{part};[s{i}_m]setsar=1[done{i}]"
            );
        }
        graph + &format!(";{}concat=n={n}:v=1:a=0[m]", tags("done"))
    }

    fn split_graph(&self, mh: u32, rects: &[FrameRect], motion: Option<(&Tween,&str)>) -> String {
        let n = rects.len();
        let cam = rects
            .iter()
            .position(|r| r.name.to_lowercase().contains("камер"));
        let skin = |k: usize| {
            if Some(k) == cam {
                self.look.skin_filter().map(|f| f + ",").unwrap_or_default()
            } else {
                String::new()
            }
        };
        let mut parts = if n == 1 {
            vec!["[0:v]null[i0]".to_string()]
        } else {
            vec![format!(
                "[0:v]split={n}{}",
                (0..n).map(|k| format!("[i{k}]")).collect::<String>()
            )]
        };
        if rects.iter().any(|r|r.placement.is_some()) {
            let layout=self.output_panels(rects,mh);
            for (k,(r,p)) in rects.iter().zip(&layout).enumerate() {
                let crop=motion.filter(|(m,_)|m.frame==k)
                    .and_then(|(m,source)|self.motion_crop(m,source,true))
                    .unwrap_or_else(||self.px(r.rect));
                let [x,y,right,bottom]=p.bounds;
                let (w,h)=((right-x) as u32,(bottom-y) as u32);
                let slot=p.slot;
                let q=even(slot as f64/4.).max(32);
                let shade=if r.shape.dim_backdrop() {"drawbox=color=black@0.14:t=fill,"}else{""};
                parts.push(format!("[i{k}]{crop},{}split[base{k}][front{k}];[base{k}]scale=270:{q}:force_original_aspect_ratio=increase,crop=270:{q},hflip,boxblur=8:2,eq=brightness=-0.08,{shade}scale=1080:{slot}:flags=bilinear,setsar=1[back{k}]",skin(k)));
                let mask_crop=r.shape.mask_aspect().map(|a|format!("crop='min(iw,ih*{a:.3})':'min(ih,iw/{a:.3})',")).unwrap_or_default();
                let scale=format!("[front{k}]{mask_crop}scale={w}:{h}:flags=lanczos,setsar=1");
                if r.shape==FrameShape::Rect {
                    parts.push(format!("{scale}[placed{k}]"));
                } else {
                    let distance=r.shape.alpha_distance(w,h);
                    parts.push(format!("{scale}[trimmed{k}];nullsrc=s={w}x{h}:r=1,format=gray,trim=end_frame=1,geq=lum='clip(({distance}+0.5)*255,0,255)'[mask{k}];[trimmed{k}][mask{k}]alphamerge[placed{k}]"));
                }
            }
            let stack=if n==1 {"null".to_owned()}else{format!("vstack=inputs={n}")};
            let backs=(0..n).map(|i|format!("[back{i}]")).collect::<String>();
            parts.push(format!("{backs}{stack}[canvas0]"));
            for (k,p) in layout.iter().enumerate(){
                let [x,y,..]=p.bounds;
                let out=if k+1==n {"m".into()}else{format!("canvas{}",k+1)};
                parts.push(format!("[canvas{k}][placed{k}]overlay={x}:{y}:shortest=1,setsar=1[{out}]"));
            }
            return parts.join(";");
        }
        let last = rects.len() - 1;
        let panels = self.centered_panels(rects,mh);
        for (k, (r, h)) in rects.iter().zip(Self::rect_heights(rects, mh)).enumerate() {
            let crop = motion.filter(|(m,_)| m.frame==k)
                .and_then(|(m,source)| self.motion_crop(m,source,r.free || r.shape!=FrameShape::Rect || !skin(k).is_empty()))
                .unwrap_or_else(||self.px(r.rect));
            let panel = panels.as_ref().map(|p|p[k]);
            let (fw,fh,h) = panel.unwrap_or((1080,h,h));
            let oy = if n == 1 { "(H-h)/2" } else if k < last { "H-h" } else { "0" };
            if r.shape != FrameShape::Rect {
                let input = format!("[i{k}]{crop},{}", skin(k));
                let fit = r.free.then(|| self.crop_size(r.rect));
                parts.push(r.shape.shaped_graph(
                    &input,
                    &format!("p{k}"),
                    (1080, h),
                    fit,
                    true,
                    "(W-w)/2", if !r.free && panel.is_none() { "(H-h)/2" } else { oy },
                    panel.map(|_|(fw,fh)),
                ));
            } else if r.free || fh<h {
                let scale = if panel.is_some() {format!("{fw}:{fh}")}
                    else {format!("1080:{h}:force_original_aspect_ratio=decrease")};
                // область целиком по центру, фон — она же: увеличена до краёв, отзеркалена и сильно размыта
                // boxblur не берёт радиус больше половины меньшей стороны, поэтому фон не ниже 32 точек
                let q = even(h as f64 / 4.0).max(32);
                parts.push(format!(
                            "[i{k}]{},{}split[fa{k}][fb{k}];[fa{k}]scale=270:{q}:force_original_aspect_ratio=increase,crop=270:{q},hflip,boxblur=8:2,scale=1080:{h}:flags=bilinear,eq=brightness=-0.08[bg{k}];[fb{k}]scale={scale}:flags=lanczos[fg{k}];[bg{k}][fg{k}]overlay=(W-w)/2:{oy},setsar=1[p{k}]",
                            crop,
                            skin(k)
                        ));
            } else {
                parts.push(format!(
                    "[i{k}]{},{}scale=1080:{h}:flags=lanczos,setsar=1[p{k}]",
                    crop,
                    skin(k)
                ));
            }
        }
        if n == 1 {
            parts.push("[p0]null[m]".into());
        } else {
            parts.push(format!(
                "{}vstack=inputs={n}[m]",
                (0..n).map(|k| format!("[p{k}]")).collect::<String>()
            ));
        }
        parts.join(";")
    }

    /// Perspective reevaluates source corners every frame, so the webcam can
    /// both pan and zoom. Warp only the union of the two camera crops, not
    /// the game frame, and keep the original downstream mask/scale graph.
    fn motion_crop(&self, m: &Tween, source: &str, restore_crop_size:bool) -> Option<String> {
        let (w,h)=(self.size.0 as f64,self.size.1 as f64);
        if w<4. || h<4. {return None;}
        let x=(m.from[0].min(m.to[0])*w/2.).floor()*2.;
        let y=(m.from[1].min(m.to[1])*h/2.).floor()*2.;
        let right=((m.from[2].max(m.to[2])*w/2.).ceil()*2.).min((w/2.).floor()*2.);
        let bottom=((m.from[3].max(m.to[3])*h/2.).ceil()*2.).min((h/2.).floor()*2.);
        if right-x<4. || bottom-y<4. {return None;}
        let phase=format!("clip((({source})/30+{:.9}-{:.9})/{:.9},0,1)",self.a,m.start,m.end-m.start);
        let coord=|i:usize, dim:f64, off:f64| format!(
            "({:.8}+({:.8})*{phase})", m.from[i]*dim-off, (m.to[i]-m.from[i])*dim
        );
        let (l,t,r,b)=(coord(0,w,x),coord(1,h,y),coord(2,w,x),coord(3,h,y));
        let (cw,ch)=self.crop_size(m.from);
        let (rw,rh)=(right-x,bottom-y);
        let restore=if restore_crop_size { format!(",scale={cw}:{ch}") } else { String::new() };
        Some(format!("crop={rw:.0}:{rh:.0}:{x:.0}:{y:.0},perspective=x0='{l}':y0='{t}':x1='{r}':y1='{t}':x2='{l}':y2='{b}':x3='{r}':y3='{b}':eval=frame{restore}"))
    }

}

// The cut select graph operates on a 30 fps stream and treats cut bounds as
// half-open with a 1 ms allowance. Reconstruct the original frame counter
// after cuts so the animation matches source time used by preview.
struct FrameCuts(Vec<(u64,u64,u64)>); // (source start, source end, visible start)
impl FrameCuts {
    fn new(cuts:&[(f64,f64)]) -> Self {
        let mut items=Vec::new();
        let mut removed=0_u64;
        for &(a,b) in cuts {
            let start=((a-0.001)*30.).ceil().max(0.) as u64;
            let end=((b-0.001)*30.).ceil().max(0.) as u64;
            if end<=start {continue;}
            items.push((start,end,start.saturating_sub(removed)));
            removed += end-start;
        }
        Self(items)
    }
    fn to_visible(&self, frame:u64) -> u64 {
        frame - self.0.iter().map(|&(a,b,_)| frame.min(b).saturating_sub(a)).sum::<u64>()
    }
    fn source_expression(&self, start:u64, end:Option<u64>) -> String {
        // FFmpeg perspective uses a 1-based input counter.
        let removed=self.0.iter().filter(|x| x.2<=start).map(|x| x.1-x.0).sum::<u64>();
        let mut expr=format!("in-1+{}",start+removed);
        for &(a,b,visible) in &self.0 {
            if visible>start && end.is_none_or(|end| visible<end) {
                expr += &format!("+{}*gte(in-1,{})",b-a,visible-start);
            }
        }
        expr
    }
}

impl Edit {
    pub(crate) fn apply_cam_scenes(&mut self, shots:&[(f64,crate::camfind::Layout)]) {
        use crate::camfind::Layout;
        if shots.is_empty(){return;}
        self.scenes.clear();
        self.scene=0;
        self.active=0;
        self.layer=None;
        self.crop=None;
        if shots.len()==1 {
            self.apply_layout(&shots[0].1);
            return;
        }
        let mut scenes=Vec::new();
        for (at,layout) in shots {
            self.mode="split".into();
            if matches!(layout,Layout::Split{..}) {
                self.apply_layout(layout);
            } else {
                self.rects=vec![FrameRect{placement:None,name:"Камера".into(),rect:[0.,0.,1.,1.],weight:100.,free:true,shape:FrameShape::Rect}];
            }
            scenes.push(FrameScene{at:*at,rects:self.rects.clone(),framing:Some(self.framing()),camera_tween:None});
        }
        self.rects.clone_from(&scenes[0].rects);
        self.scenes=scenes;
    }
}

#[cfg(test)]
#[test]
#[ignore="requires local test video and FFmpeg"]
fn webcam_scene_export() {
    use crate::camfind::Layout;
    let path=std::env::var("FC_CAM_TEST").unwrap();
    let mut edit=Edit::default();
    edit.size=(1280,720);
    edit.dur=1.;
    edit.a=0.;
    edit.b=1.;
    edit.apply_cam_scenes(&[(0.,Layout::Full),(0.5,Layout::Split{player:None,cam:[0.77,0.02,0.96,0.23],face:[0.86,0.06,0.91,0.16]})]);
    let graph=edit.scene_graph(1920)+";[m]scale=108:192[out]";
    let out=crate::ff::run(&["-threads","2","-i",&path,"-filter_complex_threads","2","-filter_complex",&graph,"-map","[out]","-an","-pix_fmt","gray","-f","rawvideo","-"]);
    assert!(out.status.success(),"{}",String::from_utf8_lossy(&out.stderr));
    assert_eq!(out.stdout.len(),108*192*30);
    let at=|i:usize| &out.stdout[i*108*192..(i+1)*108*192];
    let diff=|a:usize,b:usize|at(a).iter().zip(at(b)).map(|(x,y)|x.abs_diff(*y) as usize).sum::<usize>();
    assert!(diff(14,15)>diff(13,14)+diff(15,16)+108*192*10);
}

impl Edit {
    pub(crate) fn merge_selected(&mut self, first:usize,last:usize,keep:usize) {
        if first>=last || last>=self.scenes.len() || !(first..=last).contains(&keep) {return;}
        self.save_scene();
        self.scenes[first].rects=self.scenes[keep].rects.clone();
        self.scenes[first].framing=self.scenes[keep].framing.clone();
        self.scenes[first].camera_tween=None;
        self.scenes.drain(first+1..=last);
        self.scene=if self.scene>last {self.scene-(last-first)} else {self.scene.min(first)};
        self.restore_shot();
        if self.scenes.len()==1 {self.scenes.clear();}
    }
}

#[test]
fn merge_only_selected_webcam_scenes() {
    let mut e=Edit::default();
    e.mode="split".into();
    e.default_rects();
    e.scenes=(0..7).map(|i| {
        let mut rects=e.rects.clone();
        rects[0].name=format!("Камера {i}");
        FrameScene{at:i as f64,rects,framing:None,camera_tween:None}
    }).collect();
    e.scene=1;
    e.rects.clone_from(&e.scenes[1].rects);
    e.merge_selected(1,6,1);
    assert_eq!(e.scenes.len(),2);
    assert_eq!(e.scenes[0].rects[0].name,"Камера 0");
    assert_eq!(e.scenes[1].at,1.);
    assert_eq!(e.rects[0].name,"Камера 1");
    e.merge_selected(0,1,1);
    assert!(e.scenes.is_empty());
    assert_eq!(e.rects[0].name,"Камера 1");
}

#[test]
fn centered_stack_toggles_without_changing_crops() {
    let mut e=Edit::default();
    assert!(e.center_stack);
    e.size=(1920,1080);
    e.mode="split".into();
    e.default_rects();
    e.rects[1].free=true;
    e.rects[1].rect=[0.17,0.17,0.76,0.88];
    let frames=|e:&Edit| e.regions(1080.,1920.).into_iter().filter_map(|(r,s)|
        matches!(s,Src::Frame(_)).then_some(r)).collect::<Vec<_>>();
    let on=frames(&e);
    assert_eq!(on.len(),2);
    assert!(on[0][1]>100.);
    assert_eq!(on[0][3],on[1][1]);
    assert!((on[0][1]-(1920.-on[1][3])).abs()<=2.);
    let p=e.to_preset("center");
    e.center_stack=false;
    assert_eq!(frames(&e)[0][1],0.);
    e.apply_preset(&p);
    assert_eq!(frames(&e),on);
    let mut draft=serde_json::to_value(&e).unwrap();
    draft.as_object_mut().unwrap().remove("center_stack");
    assert!(!serde_json::from_value::<Edit>(draft).unwrap().center_stack);
}
