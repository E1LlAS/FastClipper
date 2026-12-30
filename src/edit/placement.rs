use super::*;

pub(super) struct Panel {
    pub bounds: [i32; 4],
    pub slot: u32,
}

fn aligned(center: f32, size: i32, canvas: i32) -> i32 {
    let visible=(size/4*2).min(canvas/10*2).max(2);
    let offset = (center * canvas as f32 - size as f32 * 0.5) / 2.;
    (offset.round().clamp((visible-size) as f32 / 2., (canvas-visible) as f32 / 2.) as i32) * 2
}

impl Edit {
    pub fn placement_slot(&self)->Option<usize>{
        match self.mode.as_str(){
            "fill"=>Some(0),"fit"=>Some(1),"frame"|"crop"=>Some(2),"wide"=>Some(3),_=>None,
        }
    }

    pub fn placement(&self,i:usize)->Option<[f32;3]>{
        let v=if let Some(slot)=self.placement_slot(){self.placements[slot]}else{self.rects.get(i)?.placement};
        v.filter(|p|p.iter().all(|n|n.is_finite()) && p[2]>=0.05 && p[2]<=16.)
    }

    pub fn set_placement(&mut self,i:usize,value:Option<[f32;3]>) {
        if let Some(slot)=self.placement_slot() {
            self.placements[slot]=value;
        }else if self.mode=="split" && let Some(frame)=self.rects.get_mut(i) {
            frame.placement=value;
            self.save_scene();
        }
    }

    // Same pixel rounding and visible bounds for the editor and FFmpeg.
    pub(super) fn single_layout(&self)->Option<((u32,u32),Rect4,[i32;4])>{
        self.placement_slot()?;
        let [cx,cy,scale]=self.placement(0)?;
        let (w,h)=if self.has_sdvg(){(1080,self.main_h())}else{self.out_size()};
        let crop=if matches!(self.mode.as_str(),"fill"|"crop"){self.fill_rect()}else{self.crop.unwrap_or([0.,0.,1.,1.])};
        let (mut fw,mut fh)=(w,h);
        if matches!(self.mode.as_str(),"fit"|"wide"){
            let (sw,sh)=self.crop_size(crop);
            let k=(w as f64/sw as f64).min(h as f64/sh as f64);
            fw=even(sw as f64*k).min(w);
            fh=even(sh as f64*k).min(h);
        }
        if let Some(a)=self.shape.mask_aspect(){
            fw=fw.min(even(fh as f64*a as f64));
            fh=fh.min(even(fw as f64/a as f64));
        }
        let k=(scale as f64).min(3.*w as f64/fw as f64).min(3.*h as f64/fh as f64);
        let width=even(fw as f64*k) as i32;
        let height=even(fh as f64*k) as i32;
        let x=aligned(cx,width,w as i32);
        let y=aligned(cy,height,h as i32);
        Some(((w,h),crop,[x,y,x+width,y+height]))
    }

    pub(super) fn placed_graph(&self,canvas:(u32,u32),crop:Rect4,bounds:[i32;4])->String {
        let [x,y,right,bottom]=bounds;
        let (fw,fh)=((right-x) as u32,(bottom-y) as u32);
        let skin=self.look.skin_filter().map(|s|s+",").unwrap_or_default();
        let src=format!("[0:v]{},{skin}",self.px(crop));
        let fitted = matches!(self.mode.as_str(),"fit"|"wide");
        let edges = if fitted || self.shape != FrameShape::Rect { self.edges } else { EdgeFill::Black };
        let bg = edges.filter(canvas, !fitted, self.shape, 6);
        if self.shape!=FrameShape::Rect {
            return self.shape.shaped_graph(&src,"m",canvas,None,&bg,&x.to_string(),&y.to_string(),Some((fw,fh)));
        }
        format!("{src}split[still][moving];[still]{bg}[bg];[moving]scale={fw}:{fh}:flags=lanczos,setsar=1[fg];[bg][fg]overlay={x}:{y}:shortest=1,setsar=1[m]")
    }

    pub fn panel_slots(&self) -> Vec<u32> {
        if self.rects.is_empty() {
            return vec![];
        }
        self.centered_panels(&self.rects, self.main_h())
            .map(|v| v.into_iter().map(|p| p.2).collect())
            .unwrap_or_else(|| self.heights(self.main_h()))
    }
    pub fn manual_layout(&self) -> bool {
        self.rects.iter().any(|r| r.placement.is_some())
    }

    pub(super) fn output_panels(&self, frames: &[FrameRect], total: u32) -> Vec<Panel> {
        let centered = self.centered_panels(frames, total);
        let mut start = 0;
        let last = frames.len().saturating_sub(1);
        frames
            .iter()
            .zip(Self::rect_heights(frames, total))
            .enumerate()
            .map(|(i, (r, h))| {
                let (width, height, slot) = if let Some(ref sizes) = centered {
                    sizes[i]
                } else {
                    let (width, height) = self.fitted_panel(r, h);
                    (width, height, h)
                };
                let top = start;
                start += slot;
                let (x, y, w, h) = if let Some([cx, cy, scale]) =
                    r.placement.filter(|v| v.iter().all(|n| n.is_finite()))
                {
                    let scale = scale
                        .clamp(0.05, 16.)
                        .min(3240. / width as f32)
                        .min(3. * total as f32 / height as f32);
                    let w = even(width as f64 * scale as f64) as i32;
                    let h = even(height as f64 * scale as f64) as i32;
                    (
                        aligned(cx, w, 1080),
                        aligned(cy, h, total as i32),
                        w,
                        h,
                    )
                } else {
                    let gap = slot - height;
                    let offset = if last == 0 || (!r.free && centered.is_none()) {
                        gap / 2
                    } else if i < last {
                        gap
                    } else {
                        0
                    };
                    (((1080 - width) / 4 * 2) as i32, (top + offset / 2 * 2) as i32, width as i32, height as i32)
                };
                Panel {
                    bounds: [x, y, x + w, y + h],
                    slot,
                }
            })
            .collect()
    }
}

#[test]
fn overscan_keeps_the_join_and_trims_both_sides() {
    check_overscan(false);
}

// Keep the test's PATH-only tool selection but use the same Windows launch
// mode as the editor. Closing a transient console would interrupt a render.
#[cfg(test)]
fn placement_ffmpeg() -> std::process::Command {
    let mut command = std::process::Command::new("ffmpeg");
    crate::ff::hide(&mut command);
    command
}

#[test]
#[ignore = "requires FFmpeg on PATH"]
fn overscan_export() {
    check_overscan(true);
}

#[cfg(test)]
fn check_overscan(export:bool) {
    let mut e = Edit::default();
    e.mode = "split".into();
    e.size = (1920,1080);
    e.default_rects();
    for (i,frame) in e.rects.iter_mut().enumerate() {
        frame.rect=[0.,0.,1.,1.];
        frame.free=true;
        frame.placement=Some([0.5,0.25+0.5*i as f32,960./608.]);
    }
    let panels=e.output_panels(&e.rects,1920);
    assert_eq!(panels[0].bounds,[-314,0,1392,960]);
    assert_eq!(panels[1].bounds,[-314,960,1392,1920]);
    assert_eq!(e.footage_at(108.,192.,1.,191.).unwrap().0,1);
    let graph=e.scene_graph(1920);
    assert!(graph.contains("overlay=-314:960"),"{graph}");
    if export {
        let out=placement_ffmpeg().args([
            "-v","error","-f","lavfi","-i","color=red:s=1920x1080:d=1,drawbox=y=540:h=540:color=lime:t=fill",
            "-filter_complex_threads","2","-filter_complex",&graph,"-map","[m]",
            "-frames:v","1","-pix_fmt","rgb24","-f","rawvideo","pipe:1"
        ]).output().unwrap();
        assert!(out.status.success(),"{} {}",out.status,String::from_utf8_lossy(&out.stderr));
        assert_eq!(out.stdout.len(),1080*1920*3);
        for y in [0,959,960,1919] {
            for x in [0,540,1079] {
                assert!(out.stdout[(1080*y+x)*3+usize::from(y%960>480)]>230,"{x} {y}");
            }
        }
    }
}

#[test]
fn manual_layout_survives_presets_and_keeps_source() {
    let mut e = Edit::default();
    e.mode = "split".into();
    e.size = (1920, 1080);
    e.default_rects();
    let crop = e.rects[0].rect;
    e.rects[0].placement = Some([0.25, 0.375, 0.5]);
    let p = e.to_preset("test");
    e.default_rects();
    e.apply_preset(&p);
    assert_eq!(e.rects[0].rect, crop);
    assert_eq!(
        e.output_panels(&e.rects, 1920)[0].bounds,
        [0, 480, 540, 960]
    );
    assert_eq!(e.footage_at(108., 192., 20., 75.).unwrap().0, 0);
    assert!(e.footage_at(108., 192., 80., 75.).is_none());
}

#[test]
#[ignore = "requires FFmpeg on PATH"]
fn preview_magnet_export() {
    let mut e = Edit::default();
    e.mode = "split".into();
    e.size = (320, 180);
    e.dur = 1.;
    e.b = 1.;
    e.default_rects();
    e.rects[0].rect = [0., 0., 0.5, 1.];
    e.rects[1].rect = [0.5, 0., 1., 1.];
    e.rects[0].placement = Some([0.25, 0.375, 0.5]);
    assert!(e.split_scene(0.5));
    e.rects[0].placement = Some([0.75, 0.375, 0.5]);
    e.rects[0].shape = FrameShape::Rounded;
    e.save_scene();
    let graph = e.scene_graph(1920) + ";[m]scale=270:480[proof]";
    let out = placement_ffmpeg()
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=red:s=320x180:d=1:r=30,drawbox=x=160:y=0:w=160:h=180:color=lime:t=fill",
            "-filter_complex_threads",
            "2",
            "-filter_complex",
            &graph,
            "-map",
            "[proof]",
            "-c:v",
            "libx264",
            "-threads",
            "2",
            "-preset",
            "ultrafast",
            "-movflags",
            "frag_keyframe+empty_moov",
            "-f",
            "mp4",
            "pipe:1",
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{} {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    use std::io::Write;
    use std::process::Stdio;
    let mut decoder = placement_ffmpeg()
        .args([
            "-loglevel",
            "error",
            "-i",
            "pipe:0",
            "-pix_fmt",
            "rgb24",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = decoder.stdin.take().unwrap();
    let writer = std::thread::spawn(move || input.write_all(&out.stdout));
    let decoded = decoder.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(decoded.status.success(), "{}", decoded.status);
    assert_eq!(decoded.stdout.len(), 270 * 480 * 3 * 30);
    for (i, frame) in decoded.stdout.chunks_exact(270 * 480 * 3).enumerate() {
        let pixel = |x: usize, y: usize| &frame[(y * 270 + x) * 3..][..3];
        let (x, other) = if i < 15 { (60, 200) } else { (200, 60) };
        let colors = [185,236,237,238,239,240,241,242,243].map(|y|pixel(x,y));
        assert!(pixel(x, 185)[0] > 230 && pixel(other, 185)[0] < 230, "frame {i} {colors:?} {:?}",pixel(other,185));
        assert!(pixel(x, 238)[0] > pixel(x, 238)[1] && pixel(x, 241)[1] > pixel(x, 241)[0], "frame {i} {colors:?}");
        if i==0 || i==15 {println!("{i} {colors:?}");}
    }
}
#[test]
fn single_modes_keep_independent_positions_and_reset() {
    let mut e=Edit::default();
    e.size=(640,360);
    e.rects.clear();
    for mode in ["fill","wide","frame","fit"] {
        e.mode=mode.into();
        assert_eq!(e.placement(0),None);
        e.set_placement(0,Some([0.3,0.6,1.5]));
        let ((w,h),_,bounds)=e.single_layout().unwrap();
        assert!(bounds[0]<0);
        let hit=e.footage_at(w as f32,h as f32,w as f32*0.3,h as f32*0.6).unwrap();
        assert_eq!(hit.1,bounds.map(|v|v as f32));
    }
    let mut restored:Edit=serde_json::from_slice(&serde_json::to_vec(&e).unwrap()).unwrap();
    assert_eq!(restored.placements,e.placements);
    restored.set_placement(0,None);
    assert!(restored.single_layout().is_none());
    restored.mode="frame".into();
    assert!(restored.single_layout().is_some());
    restored.apply_preset(&e.to_preset("test"));
    assert_eq!(restored.placements,e.placements);
}

#[test]
#[ignore="requires FFmpeg on PATH"]
fn single_output_matches_preview() {
    let mut e=Edit::default();
    e.size=(640,360);
    e.dur=1.;e.b=1.;
    for mode in ["fill","wide","frame","fit"] {
        e.mode=mode.into();
        for shape in [FrameShape::Rect,FrameShape::Rounded] {
            e.shape=shape;
            e.set_placement(0,Some([0.25,0.3,0.6]));
            let ((w,h),_,[x,y,right,bottom])=e.single_layout().unwrap();
            let (graph,_,_)=e.graph(&std::env::temp_dir(),&[]);
            let out=placement_ffmpeg().args(["-v","error","-f","lavfi","-i","color=white:s=640x360:r=30:d=1",
                "-filter_complex_threads","2","-filter_complex",&graph,"-map","[v]","-frames:v","1","-pix_fmt","gray","-f","rawvideo","pipe:1"]).output().unwrap();
            assert!(out.status.success(),"{mode} {shape:?} {} {} {graph}",out.status,String::from_utf8_lossy(&out.stderr));
            assert_eq!(out.stdout.len(),(w*h) as usize);
            let px=|i:i32,j:i32|out.stdout[(j*w as i32+i) as usize];
            let (cx,cy)=((x+right)/2,(y+bottom)/2);
            assert!(px(cx,cy)>245 && px(right-6,cy)>245 && px(cx,bottom-6)>245,"{mode}");
            assert!(px(right+6,cy)<245 && px(cx,bottom+6)<245,"{mode}");
        }
    }
}
