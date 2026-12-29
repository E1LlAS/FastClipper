use super::*;
use crate::{edit::{Banner,VideoTrack,studio::keys::Target},ff};

fn adapt(at:&mut f64, length:&mut Option<f64>, scale:f64, span:f64) {
    *at=(*at*scale).clamp(0.,(span-1./30.).max(0.));
    if let Some(duration)=length {
        *duration=(*duration*scale).max(1./30.).min((span-*at).max(0.));
    }
}

fn adapted_template(p:&Preset, span:f64) -> Preset {
    let mut p=p.clone();
    let scale=if p.template_duration>0. {span/p.template_duration} else {1.};
    for scene in &mut p.scenes {
        scene.at*=scale;
        if let Some(motion)=&mut scene.camera_tween {
            motion.start=motion.start.map(|at|at*scale);
        }
    }
    for text in &mut p.texts {adapt(&mut text.at,&mut text.length,scale,span);}
    for region in &mut p.blurs {adapt(&mut region.at,&mut region.length,scale,span);}
    for banner in &mut p.banners {
        banner.t=(banner.t*scale).clamp(0.,(span-0.1).max(0.));
        let end=if banner.pause {banner.max.max(0.1)} else {(span-banner.t).max(0.01)};
        banner.d=(banner.d*scale).max(0.1).min(end);
        if banner.video {banner.d=banner.d.min(banner.max.max(0.01));}
        else {banner.max=banner.max.max(banner.d);}
    }
    if let Some(music)=&mut p.template_music {adapt(&mut music.at,&mut music.length,scale,span);}
    p.retain_manual_regions();
    for track in &mut p.studio.tracks {
        for key in &mut track.keys {key.at*=scale;}
    }
    if p.template_duration <= 0. && p.volume <= 0. { p.volume = 1.; }
    p.template_duration=span;
    p
}

pub(super) fn apply(e:&mut Edit,settings:&Settings) -> Result<(),String> {
    let flags=settings.fields;
    let before=e.clone();
    let mut p=adapted_template(&settings.template,e.span());
    if !flags.banners {p.banners.clear();}
    if !flags.texts {p.texts.clear();}
    if !flags.style {p.sub=None;}
    if !flags.background {p.stock=None;p.sdvg=false;}
    if !flags.masks {p.blurs.clear();}
    if flags.background && p.sdvg && p.stock.is_none(){return Err(crate::t("В шаблоне не выбрано фоновое видео.").into());}
    if p.sdvg && let Some(path)=p.stock.as_ref() {
        let (dur,size,_)=ff::probe(path);
        if dur<=0. {return Err(crate::t("Не удалось открыть фоновое видео.").into());}
        e.stock_size=size;
    }
    let missing=e.apply_preset_with_audio(&p,flags.audio);
    if !missing.is_empty() {return Err(crate::tf!("Для шаблона не найдено · {}",missing.join(", ")));}
    let template_edges = (!flags.layout && flags.backdrop).then(|| Edit {
        mode: e.mode.clone(), edges: e.edges, scenes: e.scenes.clone(), scene: e.scene, ..Default::default()
    });
    if !flags.aspect {e.mode=before.mode.clone();}
    if !flags.layout {
        e.rects=before.rects.clone();
        e.scenes=before.scenes.clone();
        e.scene=before.scene;
        e.active=before.active;
        e.placements=before.placements;
        if e.mode=="split" {e.mode=if matches!(before.mode.as_str(),"split"|"fit") {before.mode.clone()}else{"fill".into()};}
    }
    if !flags.center {e.center_stack=before.center_stack;}
    if !flags.crop {
        e.shape=before.shape;
        e.crop=before.crop;
        e.fill_x=before.fill_x;
    }
    if let Some(source) = template_edges { e.apply_edges_from(&source); }
    if !flags.backdrop {
        e.apply_edges_from(&before);
        if e.mode=="fit" && before.mode!="fit" {e.mode="fill".into();}
        else if e.mode=="fill" && before.mode=="fit" {e.mode="fit".into();}
    } else if matches!(e.mode.as_str(),"fill"|"fit") && matches!(p.mode.as_str(),"fill"|"fit") {
        e.mode=p.mode.clone();
    }
    if !flags.style {e.sub=before.sub.clone();}
    if !flags.texts {e.texts=before.texts.clone();}
    if !flags.banners {e.banners=before.banners.clone();}
    if !flags.background {
        e.stock=before.stock.clone();e.stock_size=before.stock_size;
        e.sdvg=before.sdvg;e.sdvg_h=before.sdvg_h;e.sdvg_top=before.sdvg_top;e.sdvg_pan=before.sdvg_pan;
    }
    if !flags.masks {e.blurs=before.blurs.clone();}
    if !flags.color {e.look=before.look.clone();}
    if flags.audio {
        if let Some(track)=p.template_music.as_ref() && (!Path::new(&track.path).is_file() || !ff::probe(&track.path).2) {
            return Err(crate::t("Не найдена аудиодорожка шаблона.").into());
        }
        if settings.template.template_duration <= 0. {
            e.music=before.music.clone();
            e.improve_audio=before.improve_audio;
        }
    }
    if !flags.resolution {e.output.resolution=before.output.resolution;}
    if !flags.format {e.output.format=before.output.format;}
    if !flags.quality {e.output.quality=before.output.quality;}
    let inherit=|target:Target|match target {
        Target::Frame(_)=>flags.layout && !(flags.auto_camera || flags.scenes),
        Target::Sound=>flags.audio, Target::Label(_)=>flags.texts,
        Target::Banner(_)=>flags.banners, Target::Blur(_)=>flags.masks,
    };
    e.studio_inherit(flags.layout,flags.audio,flags.banners||flags.texts,flags.masks);
    e.studio.tracks.retain(|track|inherit(track.target));
    e.studio.tracks.extend(before.studio.tracks.iter().filter(|track|!inherit(track.target) &&
        !(matches!(track.target,Target::Frame(_)) && (flags.auto_camera || flags.scenes))).cloned());
    let transferred=|track:&VideoTrack|match track {
        VideoTrack::Blur(_)=>flags.masks, VideoTrack::Banner(_)=>flags.banners,
        VideoTrack::Text(_)=>flags.texts,VideoTrack::Subs=>flags.style,
    };
    e.track_order.retain(&transferred);
    e.track_order.extend(before.track_order.into_iter().filter(|track|!transferred(track)));
    e.track_order=e.video_tracks();
    if flags.watermark {watermark(e,settings)?;}
    e.refit();
    Ok(())
}

fn watermark(e:&mut Edit,settings:&Settings)->Result<(),String> {
    let path=settings.logo.clone().ok_or(crate::t("Выбери изображение для водяного знака."))?;
    let (w,h)=image::image_dimensions(&path).map_err(|_|crate::t("Не удалось прочитать изображение водяного знака."))?;
    let (ow,oh)=e.out_size();
    let aspect=w as f64/h.max(1) as f64;
    let width=0.17f64.min(0.14*aspect*oh as f64/ow.max(1) as f64);
    let height=width*ow as f64/(aspect*oh.max(1) as f64);
    let x=0.035+width/2.;
    let y=0.035+height/2.;
    let index=e.banners.len();
    let span=e.span();
    e.banners.push(Banner{
        path,aspect,video:false,pause:false,t:0.,d:span,max:span,
        x:if settings.corner.is_multiple_of(2){x}else{1.-x},
        y:if settings.corner<2{y}else{1.-y},w:width,
        anim:"Без анимации".into(),out:"Без анимации".into(),chroma:None,
        vol:0.,sound:false,blur:false,
    });
    e.track_order.insert(0,VideoTrack::Banner(index));
    Ok(())
}
