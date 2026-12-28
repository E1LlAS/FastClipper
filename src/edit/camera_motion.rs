use super::{Edit, Rect4, FrameScene, scenes::CameraTween};

pub(crate) const MAX_SPAN: f64 = 120.0;
const MAX_SAMPLES: usize = 18;

pub(crate) fn sample_times(a: f64, b: f64) -> Vec<f64> {
    let count = (((b - a) / 0.6).ceil() as usize).clamp(2, MAX_SAMPLES);
    (0..count).map(|i| a + (b - a) * (i as f64 + 0.4) / count as f64).collect()
}

#[cfg(test)]
/// Prominent loudness peaks relative to both the clip and the nearby seconds.
/// A clap or game sound can also qualify: don't claim to recognize emotion.
pub(crate) fn accent_times(levels:&[f64]) -> Vec<f64> {
    accent_times_with_words(levels,0.,&[])
}

pub(crate) fn accent_times_with_words(levels: &[f64], start:f64, words:&[crate::subs::Word]) -> Vec<f64> {
    if levels.len() < 4 { return vec![]; }
    let mut audible: Vec<_> = levels.iter().copied().filter(|v| v.is_finite() && *v >= -58.).collect();
    if audible.len() < 4 { return vec![]; }
    audible.sort_by(f64::total_cmp);
    let median = audible[audible.len() / 2];
    let mut candidates: Vec<_> = levels.iter().copied().enumerate().filter_map(|(i, v)| {
        let before = i.checked_sub(1).map(|j| levels[j]).unwrap_or(f64::INFINITY);
        let after = levels.get(i + 1).copied().unwrap_or(f64::INFINITY);
        if !v.is_finite() || v < -26. || v < median + 7.5 || v < before + 2. || v < after + 2. {
            return None;
        }
        let at=start+i as f64;
        let has_speech=words.iter().any(|w| w.t0<at+1. && w.t1>at && !w.text.trim().is_empty());
        // Prioritize an existing speech cue over an equally loud game FX.
        // Leave room for nonverbal reactions; the transcript is optional.
        Some((i,v-median+if has_speech { 7.5 } else {0.}))
    }).collect();
    candidates.sort_by(|x,y| y.1.total_cmp(&x.1).then(x.0.cmp(&y.0)));
    let mut peaks: Vec<f64> = Vec::new();
    for (i, _) in candidates {
        let at = i as f64;
        if peaks.iter().all(|other| (at - other).abs() >= 4.) {
            peaks.push(at);
            if peaks.len() == 4 { break; }
        }
    }
    peaks.sort_by(f64::total_cmp);
    peaks
}

/// Sample around the selected RMS seconds, not only on the broad tracking
/// grid. Otherwise longer clips can miss the webcam at each chosen accent.
pub(crate) fn accent_probe_times(a:f64,b:f64,accents:&[f64]) -> Vec<f64> {
    accents.iter().flat_map(|t| [a+t+0.20,a+t+0.52,a+t+0.83])
        .filter(|&t| a<t && t<b).collect()
}

fn center(r: Rect4) -> [f64;2] { [(r[0] + r[2]) / 2., (r[1]+r[3])/2.] }

/// A conservative candidate rule, not an emotion detector. Require a sound
/// peak plus visible webcam movement; a missing face is not movement.
pub(crate) fn reaction_probe_times(a: f64, b: f64, accents: &[f64]) -> Vec<f64> {
    accents.iter().flat_map(|t| [a+t-0.42,a+t-0.15,a+t+0.20,a+t+0.52,a+t+0.83])
        .filter(|&t| a<t && t<b).collect()
}

pub(crate) fn visible_accents(start: f64, peaks: &[f64], faces: &[(f64,Option<Rect4>)]) -> Vec<f64> {
    let shape=|r:Rect4| {
        let w=r[2]-r[0];
        let h=r[3]-r[1];
        (r.iter().all(|v|v.is_finite()) && w>0.0 && h>0.0).then(|| (center(r),w.hypot(h),w*h))
    };
    peaks.iter().copied().filter(|t| {
        let at=start+*t;
        let prior:Vec<_>=faces.iter().filter_map(|(when,r)| {
            (at-0.55<=*when && *when<at-0.02).then(||shape((*r)?)).flatten()
        }).collect();
        let [one,two,..]=prior.as_slice() else { return false; };
        let norm=(one.1+two.1)*0.5;
        let before=[(one.0[0]+two.0[0])*0.5,(one.0[1]+two.0[1])*0.5];
        let area=(one.2+two.2)*0.5;
        // Don't interpret an already-moving or unstable face as a new reaction.
        if (one.0[0]-two.0[0]).hypot(one.0[1]-two.0[1]) / norm>0.16
            || !(0.78..=1.28).contains(&(one.2/two.2)) { return false; }
        let count=faces.iter().filter_map(|(when,r)| {
            (at+0.09<=*when && *when<=at+0.88).then(||shape((*r)?)).flatten()
        }).filter(|(pos,_,size)| {
            let movement=(pos[0]-before[0]).hypot(pos[1]-before[1])/norm;
            let ratio=*size/area;
            movement<=0.72 && (0.50..=1.75).contains(&ratio)
                && (movement>=0.18 || (ratio-1.0).abs()>=0.21)
        }).take(2).count();
        count==2
    }).collect()
}

fn crop_here(base: Rect4, limit: Rect4, location: [f64; 2], scale: f64) -> Option<Rect4> {
    let w = (base[2]-base[0])*scale;
    let h = (base[3]-base[1])*scale;
    if w <= 0. || h <= 0. || limit[2] - limit[0] < w || limit[3] - limit[1] < h { return None; }
    let x = (location[0]-w/2.).clamp(limit[0], (limit[2]-w).max(limit[0]));
    let y = (location[1]-h*0.42).clamp(limit[1], (limit[3]-h).max(limit[1]));
    Some([x,y,x+w,y+h])
}

/// Outputs bounded editable crop keyframes. Carry the last good face across a
/// failed sample instead of snapping to the default or an unrelated subject.
pub(crate) fn camera_rects(
    a: f64, b: f64, base: Rect4, limit: Rect4, faces: &[(f64, Option<Rect4>)],
    track: bool, accents: &[f64],
) -> Vec<(f64,Rect4)> {
    let Some((_, Some(first))) = faces.iter().find(|(_, r)| r.is_some()) else { return vec![]; };
    let schedule: Vec<_> = accents.iter().filter_map(|t| {
        let start=a+t+0.08;
        let peak=a+t+0.34;
        let hold=a+t+0.73;
        let end=a+t+1.08;
        if start<=a+0.03 || end+0.08>=b { return None; }
        let face=faces.iter().filter_map(|&(at,r)| r.map(|r| (at,r)))
            .filter(|(at,_)| (*at-(a+t+0.5)).abs()<=0.65)
            .min_by(|(x,_),(y,_)| (*x-(a+t+0.5)).abs().total_cmp(&(*y-(a+t+0.5)).abs()))
            .map(|(_,r)| r)?;
        Some((start,peak,hold,end,face))
    }).collect();
    if !track && schedule.is_empty() { return vec![]; }

    let mut at = vec![a];
    let mut end_of_gaps=Vec::new();
    if track {
        at.extend(faces.iter().skip(1).map(|(t,_)| *t));
        let mut had_face=false;
        for (i,&(t,face)) in faces.iter().enumerate() {
            if face.is_some() { had_face=true; }
            else if had_face && faces.get(i+1).is_some_and(|(_,r)|r.is_some()) {
                // Add a hold key before a reacquired face. Otherwise linear
                // interpolation invents movement throughout the whole gap.
                end_of_gaps.push(t);
            }
        }
    }
    at.extend(schedule.iter().flat_map(|&(start,peak,hold,end,_)| [start,peak,hold,end]));
    at.sort_by(f64::total_cmp);
    at.dedup_by(|x,y| (*x-*y).abs() < 1./30.);
    let mut samples = faces.iter().peekable();
    let mut aim = center(*first);
    let mut identity = aim;
    let mut last_detection = None;
    let mut keys = Vec::new();
    for t in at {
        while samples.peek().is_some_and(|(sample, _)| *sample <= t) {
            let (time, found) = samples.next().unwrap();
            if let Some(face) = found {
                let next = center(*face);
                if (next[0]-identity[0]).hypot(next[1]-identity[1]) <= 0.7*(limit[2]-limit[0]).max(limit[3]-limit[1]) {
                    aim = [aim[0]*0.5+next[0]*0.5, aim[1]*0.5+next[1]*0.5];
                    identity = next;
                    last_detection = Some((*time, *face));
                }
            }
        }
        let accent = schedule.iter().find(|&&(start,_,_,end,_)| start<=t && t<=end);
        let zoom = accent.map_or(0.,|&(start,peak,hold,end,_)| {
            ((t-start)/(peak-start)).min((end-t)/(end-hold)).clamp(0.,1.)
        });
        let backdrop = if track {0.87} else {1.};
        let rect = if zoom>0. {
            let face=accent.map(|k|k.4).unwrap_or(*first);
            let mut target=center(face);
            if track {
                target=[0.6*target[0]+0.4*aim[0],0.6*target[1]+0.4*aim[1]];
            }
            crop_here(base,limit,target,backdrop-0.18*zoom)
        } else if track {
            crop_here(base,limit,aim,backdrop)
        } else {
            Some(base)
        };
        let Some(rect) = rect else { continue; };
        let face = accent.map(|k|k.4).or_else(||last_detection.map(|(_,r)|r)).unwrap_or(*first);
        let rect = if rect[0] > face[0] || rect[1] > face[1] || rect[2] < face[2] || rect[3] < face[3] {
            if limit[0] <= face[0] && limit[1] <= face[1] && limit[2] >= face[2] && limit[3] >= face[3] {
                crop_here(base, limit, center(face), 1.).unwrap_or(base)
            } else {
                base
            }
        } else { rect };
        // Preserve the still points at ramp start and hold; removing a
        // repeated value makes interpolation begin too early.
        if accent.is_some() || end_of_gaps.iter().any(|&hold| (t-hold).abs()<1./30.)
            || keys.last().is_none_or(|&(_,last): &(f64, Rect4)| {
            (0..4).any(|i| (last[i]-rect[i]).abs() > 0.003)
        }) { keys.push((t,rect)); }
    }
    if keys.len() > 1 { keys } else { vec![] }
}

impl Edit {
    pub(crate) fn install_camera_motion(&mut self, camera: usize, keys: Vec<(f64, Rect4)>) -> bool {
        if self.mode != "split" || !self.scenes.is_empty() || camera >= self.rects.len() || keys.len() < 2 {
            return false;
        }
        let n=keys.len();
        self.scenes = keys.into_iter().enumerate().map(|(i, (at, rect))| {
            let mut rects = self.rects.clone();
            rects[camera].rect = rect;
            FrameScene {
                at:if i == 0 { 0. } else { at },
                framing:Some(self.framing()),
                rects,
                camera_tween:(i+1<n).then_some(CameraTween { frame:camera, start:(i==0).then_some(at) }),
            }
        }).collect();
        self.scene = 0;
        self.rects.clone_from(&self.scenes[0].rects);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires FFmpeg and ffprobe"]
    fn export_uses_editable_camera_scenes() {
        let dir = std::env::temp_dir().join(format!("fc_cam_motion_{:016x}",rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let input=dir.join("fixture.mp4");
        let output=dir.join("result.mp4");
        let ff=crate::ff::run(&[
            "-f","lavfi","-i","color=red:s=320x180:r=30:d=3",
            "-f","lavfi","-i","sine=frequency=440","-shortest",
            "-vf","drawbox=x=160:y=0:w=160:h=180:color=green:t=fill",
            "-c:v","libx264","-c:a","aac",&input.to_string_lossy(),
        ]);
        assert!(crate::ff::ok(&ff),"{}",crate::ff::err_text(&ff));
        let mut edit=Edit::open(&input.to_string_lossy());
        edit.mode="split".into();
        edit.default_rects();
        let camera=edit.rects.iter().position(|r| r.name.starts_with("Камера")).unwrap();
        let other_rects=edit.rects.iter().filter(|r| r.name!=edit.rects[camera].name)
            .map(|r| r.rect).collect::<Vec<_>>();
        let keys=vec![(0.,[0.05,0.05,0.30,0.60]),(1.5,[0.65,0.05,0.90,0.60])];
        assert!(edit.install_camera_motion(camera,keys.clone()));
        assert!(!edit.install_camera_motion(camera,keys));
        assert_eq!(edit.scenes[0].rects.iter().enumerate().filter(|(i,_)| *i!=camera)
            .map(|(_,r)| r.rect).collect::<Vec<_>>(),other_rects);
        edit.export(&output).unwrap();
        let sample=|at: &str| {
            let frame=crate::ff::run(&[
                "-ss",at,"-i",&output.to_string_lossy(),"-frames:v","1",
                "-vf","crop=2:2:540:300","-f","rawvideo","-pix_fmt","rgb24","-",
            ]);
            assert!(crate::ff::ok(&frame),"{}",crate::ff::err_text(&frame));
            frame.stdout
        };
        let red=sample("0.3");
        let green=sample("2.1");
        assert!(red[0] > 170 && red[1] < 30, "{red:?}");
        assert!(green[1] > 80 && green[0] < 30, "{green:?}");
        std::fs::remove_dir_all(dir).unwrap();
    }
    fn camera_preview(edit:&Edit,at:f64) -> [f32;4] {
        edit.regions_at(1080.,1920.,at).into_iter().find_map(|(_,s)| {
            if let crate::edit::Src::Frame(uv)=s { Some(uv) } else { None }
        }).unwrap()
    }

    #[test]
    fn preview_tweens_without_mutating_source_rects_and_old_scenes_stay_hard() {
        let mut edit=Edit::default();
        edit.mode="split".into();
        edit.size=(320,180);
        edit.a=1.; edit.b=4.; edit.dur=4.;
        edit.default_rects();
        let a=[0.1,0.12,0.4,0.6];
        let b=[0.45,0.16,0.65,0.48];
        let static_game=edit.rects[1].rect;
        assert!(edit.install_camera_motion(0,vec![(1.,a),(3.,b)]));
        assert_eq!(camera_preview(&edit,0.5),a.map(|x|x as f32));
        assert!((camera_preview(&edit,1.5)[0]-0.1875).abs()<1e-6);
        assert!(edit.split_scene(2.));
        assert!((camera_preview(&edit,1.5)[0]-0.1875).abs()<1e-6);
        assert!((camera_preview(&edit,2.5)[0]-0.3625).abs()<1e-6);
        assert_eq!(edit.rects[1].rect,static_game);
        assert_eq!(edit.scene,1);
        assert_eq!(edit.rects[0].rect,edit.scenes[1].rects[0].rect);
        let saved=serde_json::to_string(&edit).unwrap();
        let revived: Edit=serde_json::from_str(&saved).unwrap();
        assert_eq!(camera_preview(&revived,2.5),camera_preview(&edit,2.5));
        for scene in &mut edit.scenes { scene.camera_tween=None; }
        let old_json=serde_json::to_string(&edit).unwrap();
        assert!(!old_json.contains("camera_tween"));
        let old:Edit=serde_json::from_str(&old_json).unwrap();
        assert_eq!(camera_preview(&old,2.5),camera_preview(&old,2.));
        assert_eq!(camera_preview(&old,3.),b.map(|x|x as f32));
    }

    #[test]
    #[ignore="requires FFmpeg and ffprobe"]
    fn export_motion_matches_trimmed_preview_across_a_cut_and_leaves_game_fixed() {
        let dir = std::env::temp_dir().join(format!("fc_cam_tween_{:016x}",rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let input=dir.join("moving-gradient.mp4");
        let output=dir.join("tween.mp4");
        let ff=crate::ff::run(&[
            "-f","lavfi","-i","nullsrc=s=320x180:r=30:d=4,geq=lum=24+0.52*X+0.1*Y:cb=128:cr=128",
            "-f","lavfi","-i","sine=frequency=440","-shortest","-c:v","libx264","-crf","12","-c:a","aac",
            &input.to_string_lossy(),
        ]);
        assert!(crate::ff::ok(&ff),"{}",crate::ff::err_text(&ff));
        let mut edit=Edit::open(&input.to_string_lossy());
        edit.mode="split".into();
        edit.default_rects();
        edit.a=0.5;
        edit.b=3.5;
        edit.ranges.push(super::super::Range { t0:1.,t1:1.5,cut:true,beep:0.,sound:Default::default() });
        let from=[0.05,0.1,0.37,0.62];
        let to=[0.59,0.20,0.77,0.4925];
        assert!(edit.install_camera_motion(0,vec![(0.5,from),(3.0,to)]));
        let (before,before_right) = (camera_preview(&edit,1.0),camera_preview(&edit,2.5));
        assert!(before[2]-before[0]>before_right[2]-before_right[0]);
        edit.export(&output).unwrap();
        let sample=|at:f64,y:u32,x:u32| {
            let frame=crate::ff::run(&[
                "-ss",&format!("{at:.6}"),"-i",&output.to_string_lossy(),"-frames:v","1",
                "-vf",&format!("crop=2:2:{x}:{y}"),"-f","rawvideo","-pix_fmt","gray","-",
            ]);
            assert!(crate::ff::ok(&frame),"{}",crate::ff::err_text(&frame));
            frame.stdout[0] as f64
        };
        let observed_times=[(0.0,0.5),(0.5,1.0),(0.9,1.4),(1.0,2.0),(1.5,2.5),(2.0,3.0)];
        let mut preceding:Option<(f64,f64)>=None;
        for (at,source) in observed_times {
            let uv=camera_preview(&edit,source);
            let x=(f64::from(uv[0])+f64::from(uv[2]))*160.;
            let y=(f64::from(uv[1])+f64::from(uv[3]))*90.;
            let expected=(24.+0.52*x+0.1*y-16.)*255./219.;
            let actual=sample(at,480,540);
            assert!((actual-expected).abs()<6.,"at={at} source={source} actual={actual} expected={expected}");
            let game=sample(at,1440,540);
            if let Some((last_camera,last_game))=preceding {
                assert!(actual>last_camera,"camera did not advance at {at}");
                assert!((game-last_game).abs()<3.0,"game changed at {at}");
            }
            preceding=Some((actual,game));
        }
        let early=sample(0.5,480,810)-sample(0.5,480,270);
        let late=sample(2.,480,810)-sample(2.,480,270);
        assert!(late<early*0.8,"zoom was not applied: early={early} late={late}");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn tracking_holds_while_face_is_missing_and_preset_resumes_at_new_trim_start() {
        let r=[0.6,0.02,0.98,0.45];
        let f=[(1.,Some([0.65,0.1,0.7,0.2])),(2.,None),(3.,None),
            (4.,Some([0.91,0.1,0.96,0.2]))];
        let keys=camera_rects(0.,6.,r,r,&f,true,&[]);
        assert_eq!(keys[1],(3.,keys[0].1));
        assert_ne!(keys[2].1,keys[0].1);
        let mut edit=Edit::default();
        edit.mode="split".into();
        edit.size=(320,180);
        edit.a=0.;edit.b=20.;edit.dur=20.;
        edit.default_rects();
        edit.rects[0].free=true;
        let a=[0.1,0.1,0.3,0.5];
        let b=[0.4,0.1,0.6,0.5];
        let c=[0.7,0.1,0.9,0.5];
        assert!(edit.install_camera_motion(0,vec![(0.,a),(5.,b),(12.,c)]));
        edit.a=7.;
        let expected=camera_preview(&edit,edit.a);
        let saved=edit.preset_scenes();
        edit.scenes.clear();
        edit.scene=0;
        edit.a=11.;
        edit.load_scenes(&saved);
        let actual=camera_preview(&edit,edit.a);
        assert!(actual.iter().zip(expected).all(|(a,b)| (a-b).abs()<1e-6));
    }

    #[test]
    fn candidate_reactions_need_sound_and_consistent_webcam_motion() {
        let face=Some([0.60,0.10,0.70,0.20]);
        let moved=Some([0.635,0.10,0.735,0.20]);
        let other=Some([0.78,0.10,0.88,0.20]);
        let samples=|a,b,c,d,e|[(4.58,a),(4.85,b),(5.20,c),(5.52,d),(5.83,e)];
        assert!(visible_accents(0.,&[5.],&samples(face,face,face,face,face)).is_empty());
        assert_eq!(visible_accents(0.,&[5.],&samples(face,face,moved,moved,face)), vec![5.]);
        assert!(visible_accents(0.,&[5.],&samples(face,face,other,other,other)).is_empty());
        assert!(visible_accents(0.,&[5.],&samples(face,face,moved,None,face)).is_empty());
        assert!(visible_accents(0.,&[5.],&samples(face,moved,moved,moved,moved)).is_empty());
        assert!(visible_accents(0.,&[],&samples(face,face,moved,moved,face)).is_empty());
        assert_eq!(reaction_probe_times(0.,10.,&[5.]).len(),5);
    }
    #[test]
    fn peaks_require_contrast_and_do_not_cluster() {
        assert_eq!(accent_times(&[-31.,-32.,-15.,-31.,-16.,-30.,-30.,-30.,-13.,-31.]),vec![2.,8.]);
        assert!(accent_times(&[-21.;12]).is_empty());
        let words=[crate::subs::Word { alignment: None, t0:54.1,t1:54.8,text:"Ого".into() }];
        assert_eq!(accent_times_with_words(&[-31.,-32.,-15.,-31.,-19.,-30.,-30.,-30.,-13.,-31.],50.,&words),vec![4.,8.]);
    }
    #[test]
    fn tracks_inside_webcam_and_preserves_crop_shape() {
        let r=[0.6,0.02,0.98,0.45];
        let f=[(1.,Some([0.65,0.1,0.7,0.2])),(2.,Some([0.91,0.1,0.96,0.2])),(3.,None)];
        let k=camera_rects(0.,6.,r,r,&f,true,&[]);
        assert!(k.len() >= 2);
        for (_,v) in k {
            assert!(v[0]>=r[0] && v[1]>=r[1] && v[2]<=r[2] && v[3]<=r[3]);
            assert!(((v[2]-v[0])/(v[3]-v[1])-(r[2]-r[0])/(r[3]-r[1])).abs()<1e-8);
        }
    }
    #[test]
    fn zoom_returns_to_original_and_requires_a_nearby_face() {
        let r=[0.6,0.02,0.98,0.45];
        let face=Some([0.76,0.1,0.81,0.2]);
        assert!(camera_rects(0.,10.,r,r,&[(0.2,face)],false,&[5.]).is_empty());
        let keys=camera_rects(0.,10.,r,r,&[(4.8,face),(5.4,face)],false,&[5.]);
        assert_eq!(keys.len(),5);
        assert_eq!(keys[1].1,r);
        assert!(keys[2].1[2]-keys[2].1[0] < r[2]-r[0]);
        assert_eq!(keys[3].1,keys[2].1);
        assert_eq!(keys[4].1,r);
        assert!(sample_times(0.,120.).len()<=MAX_SAMPLES);
    }
}
