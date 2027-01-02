use super::*;
use crate::{censor, ff};

fn check(stop:&AtomicBool)->Result<(),String> {
    if stop.load(Ordering::Acquire) {Err(crate::t("Обработка остановлена.").into())} else {Ok(())}
}

pub(super) fn prepare(input:Input,settings:&Settings,stop:&Arc<AtomicBool>,camera:&AtomicBool,step:&dyn Fn(String)) -> Result<ResultItem,String> {
    step("Проверяю исходник…".into());
    let path=crate::history::editor_path(&input.clip,input.draft.as_ref().map(|d|sequence::original(&d.edit)))
        .ok_or(crate::t("Исходник не найден. Верни его в папку и повтори."))?.to_owned();
    let media=PreparedMedia::read(&path,false,stop)?;
    let source=media.source().clone();
    let mut notes=Vec::new();
    let (mut e,description)=if let Some(mut draft)=input.draft {
        if draft.source.as_ref()!=Some(&source) || !sequence::media(&draft.edit).compatible(media.opened.size,media.opened.dur) {
            return Err(crate::t("Исходник черновика не подтверждён. Открой клип в редакторе и проверь его.").into());
        }
        if draft.edit.reel.is_none() {draft.edit.path=path.clone();}
        if !Path::new(&draft.edit.path).is_file(){return Err(crate::t("Промежуточный файл монтажа недоступен. Открой черновик в редакторе.").into());}
        (draft.edit,draft.desc)
    } else {(media.opened.clone(),input.clip.desc.clone())};
    check(stop)?;
    step("Применяю параметры шаблона…".into());
    template::apply(&mut e,settings)?;
    let fields=settings.fields;
    if fields.scenes {
        step("Проверяю смену сцен по кадрам…".into());
        let meter=std::sync::atomic::AtomicUsize::new(0);
        let shots=crate::camfind::scan_frames(&e.path,e.a,e.b,camera,&meter)?;
        check(stop)?;
        e.apply_cam_scenes(&shots);
        notes.push(crate::tf!("Сцен · {}",shots.len()));
    } else if fields.auto_camera {
        step("Ищу вебку…".into());
        let layout=crate::camfind::analyze_while(&e.path,e.dur,||camera.load(Ordering::Acquire));
        check(stop)?;
        if layout==crate::camfind::Layout::Unknown {
            notes.push(crate::t("Вебка не распознана, проверь рамки").into());
        } else {
            e.scenes.clear();e.scene=0;
            e.apply_layout(&layout);
        }
    }
    if fields.center {e.center_stack=settings.template.center_stack;}
    check(stop)?;
    if fields.censor || fields.transcribe {
        if !e.has_audio {
            notes.push(crate::t("Нет звуковой дорожки").into());
        } else {
            if !e.speech_origin.as_ref().is_some_and(|origin|origin.covers(&e)) {
                let origin=SpeechOrigin::capture(&e).ok_or(crate::t("Не удалось проверить источник звука."))?;
                let (model,_,mb,_)=subs::MODELS[settings.model];
                if !subs::ready(model) {
                    return Err(crate::tf!("Установи модель речи «{model}» ({mb} МБ) в настройках нейросетей."));
                }
                step("Распознаю речь…".into());
                let words=subs::transcribe_track(&e.path,e.a,e.b,model,subs::LANGS[settings.language].0,stop,&|msg,_|step(msg),e.audio_track)?;
                check(stop)?;
                if !origin.covers(&e) {return Err(crate::t("Во время анализа изменилась звуковая дорожка.").into());}
                e.words=words;
                e.speech_origin=Some(origin);
            }
            if e.words.is_empty(){notes.push(crate::t("Речь не распознана, проверь звук").into());}
            if fields.transcribe && !e.words.is_empty() {e.subs=subs::chunk(&e.words,settings.per+1);}
            if fields.censor {
                let mut found=censor::suggested(&e.words,e.a,e.b,&e.ranges);
                for r in &mut found {
                    r.sound=settings.sound;
                    if let Some(origin)=&e.speech_origin {e.speech_signals.push(SpeechSignal::new(origin,&e,r));}
                }
                notes.push(crate::tf!("Сигналов цензуры · {}",found.len()));
                e.add_speech_beeps(found,None);
            }
        }
    }
    if fields.visual {
        step(format!("Проверяю 18+ · {}",settings.depth.label()));
        let scan=auto_blur::analyze_for_director(e.clone(),settings.depth,stop.clone())?;
        check(stop)?;
        if !scan.coverage.is_current(&e,settings.depth) {return Err(crate::t("Не удалось проверить все кадры. Повтори анализ.").into());}
        notes.push(crate::tf!("Областей 18+ · {}",scan.zones.len()));
        // Never discard manually drawn masks while applying auto detection.
        let mut next=0;
        let mut indices=vec![None;e.blurs.len()];
        for (i,b) in e.blurs.iter().enumerate() {if !b.auto {indices[i]=Some(next);next+=1;}}
        e.blurs.retain(|b|!b.auto);
        e.studio.remap_blurs(&indices);
        e.track_order.retain_mut(|track|{
            if let crate::edit::VideoTrack::Blur(i)=track {
                if let Some(Some(n))=indices.get(*i) {*i = *n;} else {return false;}
            }
            true
        });
        e.blurs.extend(scan.zones);
        e.visual_coverage=Some(scan.coverage);
    }
    check(stop)?;
    e.save_scene();
    e.check_export_length()?;
    if e.out_dur()<0.5 || !e.out_dur().is_finite() {return Err(crate::t("После обрезки осталось меньше половины секунды.").into());}
    step("Готовлю кадр из монтажа…".into());
    let image=match preview(&e,stop,step) {
        Ok(image)=>Some(image),
        Err(error)=>{notes.push(crate::tf!("Кадр недоступен · {error}"));None}
    };
    check(stop)?;
    if !media.is_current() {return Err(crate::t("Исходник изменился во время работы. Проверь файл.").into());}
    let mut clip=input.clip;
    clip.clear_ownership();
    clip.rest.remove("project_id");
    clip.id=format!("local-project-{:032x}",rand::random::<u128>());
    clip.title=format!("{} · {}",clip.title,settings.template.name);
    clip.src=path.clone();
    clip.files=vec![path.clone()];
    clip.rest.insert("source_path".into(),path.into());
    clip.created=chrono::Local::now().format("%Y-%m-%d %H:%M").to_string();
    // Saving a batch result creates an independent project. Undoing edits to
    // the initial template must not turn it into a discardable autosave.
    let draft=Draft{
        recording:Some(clip.clone()),source:Some(source.clone()),edit:e.clone(),
        desc:description.clone(),baseline:String::new(),position:e.a,sub_per:settings.per,
    };
    // A new local project ID already isolates this result from the source.
    // Keep that same ID when exporting, even if the draft is saved afterwards.
    // linked_project resolves it only when the user has really saved the draft.
    let stamp=draft_stamp(&e,&description);
    let source=e.reel.as_ref().map(|r|r.proof.clone()).unwrap_or(source);
    let request=Request {clip,edit:e,source,description,directory:settings.directory.clone(),stamp,gpu:settings.gpu,paired:false,exact_directory:false};
    let privacy_review = request.edit.privacy_needs_review();
    Ok(ResultItem{privacy_review,request,draft,image,texture:None,note:notes.join(" · "),saved:false,sent:false,
        ticket:None,queue_error:String::new()})
}

pub(super) fn save(draft:&Draft)->Result<(),String> {
    let identity=&draft.recording.as_ref().ok_or(crate::t("Не найдена карточка проекта."))?.id;
    let path=draft_path(identity);
    let folder=path.parent().ok_or(crate::t("Папка черновика недоступна."))?;
    std::fs::create_dir_all(folder).map_err(|e|store::disk_hint(&e))?;
    store::create_draft_json(&path,draft).map_err(|e|store::disk_hint(&e))
}

fn preview_window(e:&Edit)->(Edit,f64) {
    let mut edit=e.clone();
    let mut layer=e.caption_preview_layer_time();
    if e.ranges.is_empty() && e.banners.iter().all(|b|!b.pause) {
        // A late first phrase needn't decode a long, plain intro. Move only
        // the preview copy, in whole seconds to preserve the 30 fps clock.
        // Relative overlays and camera movements keep their original origin.
        if let Some(t)=layer && t>7. && e.banners.is_empty() && e.texts.is_empty()
            && e.blurs.is_empty() && e.scenes.is_empty() && !e.has_sdvg() && e.studio.empty() {
            let skip=(t-1.).floor();
            edit.a+=skip;
            edit.src_ss=edit.src_ss.map(|ss|ss+skip);
            layer=Some(t-skip);
        }
        edit.b=edit.b.min(edit.a+8f64.max(layer.unwrap_or_default()+1.));
    }
    let pos=layer.map_or_else(||(edit.out_dur()*0.22).clamp(0.,0.75),|t|t/edit.speed);
    (edit,pos)
}

fn preview(e:&Edit,stop:&AtomicBool,step:&dyn Fn(String))->Result<egui::ColorImage,String>{
    let dir=crate::live::SessionDir::new("batch-preview")?;
    let (edit,pos)=preview_window(e);
    let inputs=edit.banners.iter().map(|b|Some(b.path.clone())).collect::<Vec<_>>();
    let (mut graph,additional,audio)=edit.try_graph_studio(&dir.0,&inputs,stop,step)?;
    if audio.starts_with('[') {graph+=&format!(";{audio}anullsink");}
    graph+=";[v]scale=400:300:force_original_aspect_ratio=decrease,setsar=1[preview]";
    let path=dir.0.join("frame.png");
    let script=dir.0.join("frame.txt");
    std::fs::write(&script,&graph).map_err(|err|store::disk_hint(&err))?;
    let mut head=vec!["-filter_complex_threads".into(),"2".into(),"-threads:v".into(),"2".into(),
        "-ss".into(),format!("{:.6}",edit.src_ss.unwrap_or(edit.a)),"-t".into(),format!("{:.6}",edit.span()),"-i".into(),edit.path.clone()];
    head.extend(additional);
    let mut success=false;
    for option in ["-/filter_complex","-filter_complex_script","-filter_complex"] {
        check(stop)?;
        let mut args=head.clone();
        let data=if option=="-filter_complex" {graph.clone()} else {script.to_string_lossy().into_owned()};
        args.extend([option.into(),data,"-map".into(),"[preview]".into(),"-ss".into(),format!("{pos:.6}"),
            "-frames:v".into(),"1".into(),"-an".into(),"-threads:v".into(),"1".into(),path.to_string_lossy().into_owned()]);
        let output=ff::run_stoppable(&args,stop,Duration::from_secs(90));
        if ff::ok(&output) && path.is_file() {success=true;break;}
        if !crate::edit::graph_option_unsupported(option,&output.stderr) {break;}
    }
    if !success {return Err(crate::t("Проверь монтаж в черновике.").into());}
    let frame=image::open(path).map_err(|_|crate::t("Не удалось прочитать кадр."))?.into_rgb8();
    Ok(egui::ColorImage::from_rgb([frame.width() as usize,frame.height() as usize],frame.as_raw()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subs::Phrase;

    #[test]
    fn batch_thumbnail_shows_each_projects_own_phrase_at_output_speed() {
        for (a,b,t0,t1,speed) in [(0.,24.,1.,2.8,1.),(0.995,6.005,2.41,3.91,2.),(5.,80.,65.,67.,0.5)] {
            let source=Edit {a,b,dur:b,speed,src_ss:Some(0.),
                subs:vec![Phrase{translation: None, speaker: 0, t0,t1,text:"Проверка стиля".into()}],..Default::default()};
            let (edit,pos)=preview_window(&source);
            let source_time=edit.a+pos*speed;
            assert!((t0..t1).contains(&source_time) && pos<edit.out_dur(),"{source_time}");
            assert!(edit.span()<=8. && (edit.src_ss.unwrap()-(edit.a-a)).abs()<1e-8);
            assert_eq!((source.a,source.b,source.src_ss),(a,b,Some(0.)));
        }
    }

    #[test]
    fn batch_thumbnail_without_a_visible_phrase_keeps_the_early_frame() {
        let e=Edit {a:1.,b:20.,dur:20.,subs:vec![Phrase{translation: None, speaker: 0, t0:0.,t1:1.,text:"За границей".into()}],..Default::default()};
        let (edit,pos)=preview_window(&e);
        assert_eq!((edit.a,edit.b,pos),(1.,9.,0.75));
    }
}
