use super::*;
use crate::{edit::{Banner,BlurRegion}, export_queue::{Options,Quality,Resolution},store::ExportFormat};

fn settings(preset:Preset)->Settings{
    Settings{fields:Default::default(),template:preset,model:0,language:0,per:2,
        depth:VisualMode::Quick,sound:Default::default(),logo:None,corner:3,directory:PathBuf::new(),gpu:false}
}

#[test]
fn modal_layout_shows_the_whole_preview_and_actions_after_preparation() {
    use crate::{engine::Engine,export_queue::testkit};
    let ctx=egui::Context::default();
    w::setup_fonts(&ctx);
    let p=w::palette("ny_dark");
    w::apply_style(&ctx,&p);
    let shared=Arc::new(std::sync::Mutex::new(store::Store{cfg:Default::default(),clips:vec![]}));
    let mut editor=EditorUi::new(shared.clone(),Engine::new(shared,crossbeam_channel::unbounded().0),ctx.clone());
    let mut request=testkit::request(Path::new("batch-layout"),"preview");
    request.clip.title="Первый клип".into();
    let draft=Draft{recording:None,source:Some(request.source.clone()),edit:request.edit.clone(),
        desc:String::new(),baseline:String::new(),position:0.,sub_per:2};
    let list=(0..2).map(|_|Item{input:Input{clip:request.clip.clone(),draft:None},include:true,
        stage:String::new(),error:String::new(),output:None}).collect();
    let mut batch=Batch{list,templates:vec![Preset::default()],selected:0,settings:settings(Preset::default()),
        job:None,report:String::new(),inspected:None,playback:None,configured:true};
    let mut frame=|batch:&mut Batch,width,height| {
        let rect=egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(width,height));
        let input=egui::RawInput{screen_rect:Some(rect),..Default::default()};
        let mut out=ctx.run_ui(input,|_|{batch.show(&ctx,&p,&mut editor);});
        out.textures_delta.clear();
        out
    };
    let visible=|out:&egui::FullOutput,label:&str| {
        out.shapes.iter().find_map(|s|match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text==label => {
                let rect=t.galley.rect.translate(t.pos.to_vec2());
                s.clip_rect.expand(1.).contains_rect(rect).then_some(rect)
            }
            _=>None,
        }).unwrap_or_else(||panic!("clipped {label}"))
    };
    for _ in 0..3 {frame(&mut batch,920.,610.);}
    visible(&frame(&mut batch,920.,610.),"Подготовить и проверить");
    batch.configured=false;
    for _ in 0..3 {frame(&mut batch,920.,610.);}
    batch.inspected=Some(0);
    let image=egui::ColorImage::filled([640,360],egui::Color32::BLUE);
    batch.list[0].output=Some(ResultItem{privacy_review:false,request,draft,image:Some(image),texture:None,note:String::new(),
        saved:false,sent:false,ticket:None,queue_error:String::new()});
    for (width,height) in [(920.,610.),(1100.,680.),(1480.,900.)] {
        for _ in 0..3 {frame(&mut batch,width,height);}
        let out=frame(&mut batch,width,height);
        let id=batch.list[0].output.as_ref().unwrap().texture.as_ref().unwrap().id();
        let image=out.shapes.iter().find(|s|s.shape.texture_id()==id).expect("preview texture");
        let rect=image.shape.visual_bounding_rect();
        assert!(rect.height()>170. && image.clip_rect.expand(1.).contains_rect(rect),
            "preview {rect:?} clipped by {:?} at {width} x {height}",image.clip_rect);
        for label in ["Сохранить черновики","В очередь экспорта","Изменить параметры","Закрыть"] {visible(&out,label);}
    }

    // Long queues must give up rows, not crop the bottom of a portrait frame.
    let note="Проверь положение вебки.\nФормат изменён на вертикальный.\nГраницы кадра пересчитаны.";
    let sample=batch.list[0].output.as_ref().unwrap();
    let mut portrait=sample.request.clone();
    portrait.edit.size=(360,640);
    portrait.edit.mode="fill".into();
    let mut draft=sample.draft.clone();
    draft.edit=portrait.edit.clone();
    batch.list=(0..10).map(|i|{
        let mut request=portrait.clone();
        request.clip.id=format!("clip-{i}");
        request.clip.title=format!("Вертикальный клип {}",i+1);
        let image=(i==0).then(||egui::ColorImage::filled([168,300],egui::Color32::BLUE));
        Item{input:Input{clip:request.clip.clone(),draft:None},include:true,error:String::new(),stage:String::new(),
            output:Some(ResultItem{privacy_review:false,request,draft:draft.clone(),image,texture:None,note:note.into(),
                saved:false,sent:false,ticket:None,queue_error:String::new()})}
    }).collect();
    batch.report="Подготовлено · 10. Ошибок · 0. Выбери клип, чтобы проверить кадр.".into();
    for width in [920.,560.] {
        for _ in 0..3 {frame(&mut batch,width,610.);}
        let out=frame(&mut batch,width,610.);
        let screen=egui::Rect::from_min_size(egui::Pos2::ZERO,egui::vec2(width,610.));
        let id=batch.list[0].output.as_ref().unwrap().texture.as_ref().unwrap().id();
        let image=out.shapes.iter().find(|s|s.shape.texture_id()==id).expect("portrait");
        let rect=image.shape.visual_bounding_rect();
        assert!(rect.height()>=209. && (rect.width()/rect.height()-168./300.).abs()<0.01);
        assert!(image.clip_rect.intersect(screen).expand(1.).contains_rect(rect),"{width}: {rect:?}");
        visible(&out,&batch.report);
        visible(&out,"Вертикальный клип 2");
        assert!(visible(&out,note).left()>rect.right());
        for label in ["Сохранить черновики","В очередь экспорта","Изменить параметры","Закрыть"] {
            let action=visible(&out,label);
            assert!(screen.contains_rect(action) && action.top()>rect.bottom(),"{width} {label}");
        }
    }
}

#[test]
fn legacy_templates_keep_compatible_defaults() {
    let old:Preset=serde_json::from_str(r#"{"name":"старый","mode":"wide","volume":1.25}"#).unwrap();
    assert_eq!(old.output,Options::default());
    let mut edit=Edit{a:0.,b:20.,dur:20.,..Default::default()};
    template::apply(&mut edit,&settings(old)).unwrap();
    assert_eq!(edit.mode,"wide");
    assert_eq!(edit.volume,1.25);
    assert_eq!(edit.output.size(edit.out_size()),(1920,1080));
}

#[test]
fn selective_transfer_preserves_other_settings_and_scales_time_per_clip(){
    let mut template=Edit{mode:"wide".into(),a:2.,b:22.,dur:24.,volume:0.,..Default::default()};
    template.output=Options{quality:Quality::High,resolution:Resolution::Hd,format:ExportFormat::Mkv};
    template.blurs.push(BlurRegion{at:4.,length:Some(6.),rect:[0.1,0.2,0.5,0.6],strength:65.,feather:false,auto:false,review:false});
    template.blurs.push(BlurRegion{auto:true,..template.blurs[0].clone()});
    let mut params=settings(template.to_preset("Test"));
    params.fields.quality=false;
    params.fields.style=false;
    let mut a=Edit{a:1.,b:11.,dur:13.,..Default::default()};
    let mut b=Edit{a:0.,b:30.,dur:30.,..Default::default()};
    template::apply(&mut a,&params).unwrap();
    template::apply(&mut b,&params).unwrap();
    assert_eq!(a.blurs.len(),1);
    assert_eq!((a.blurs[0].at,a.blurs[0].length),(2.,Some(3.)));
    assert_eq!((b.blurs[0].at,b.blurs[0].length),(6.,Some(9.)));
    assert_eq!(a.volume,0.);
    assert_eq!(a.output.quality,Quality::Standard);
    assert_eq!(a.output.format,ExportFormat::Mkv);
    assert_eq!(a.output.size(a.out_size()),(1280,720));
    assert_eq!(template.blurs[0].at,4.);
}

#[test]
fn missing_banner_only_blocks_a_selected_category(){
    let mut preset=Preset{mode:"fill".into(),..Default::default()};
    preset.banners.push(Banner{path:"missing-batch-asset.png".into(),x:0.5,y:0.5,w:0.5,t:0.,d:1.,max:2.,
        chroma:None,video:false,pause:false,aspect:1.,anim:String::new(),out:String::new(),vol:0.,sound:false,blur:false});
    let mut params=settings(preset);
    let mut a=Edit{b:10.,dur:10.,..Default::default()};
    assert!(template::apply(&mut a,&params).is_err());
    params.fields.banners=false;
    assert!(template::apply(&mut a,&params).is_ok());
}

#[test]
fn only_unaccepted_batch_rows_are_resubmitted_after_partial_failure() {
    use crate::export_queue::testkit;
    let dir=testkit::temporary();
    let (queue,thread)=testkit::held_queue(&dir.0.join("queue"));
    let list=(0..4).map(|id|{
        let mut request=testkit::request(&dir.0,&id.to_string());
        let draft=Draft{recording:None,source:Some(request.source.clone()),edit:request.edit.clone(),
            desc:String::new(),baseline:String::new(),position:0.,sub_per:2};
        if id==1 {request.edit.b=0.;}
        Item{
            input:Input{clip:request.clip.clone(),draft:None},include:id!=3,stage:String::new(),error:String::new(),
            output:Some(ResultItem{privacy_review:false,request,draft,image:None,texture:None,note:String::new(),
                saved:false,sent:false,ticket:None,queue_error:String::new()}),
        }
    }).collect();
    let mut batch=Batch{list,templates:vec![],selected:0,settings:settings(Preset::default()),job:None,
        report:String::new(),inspected:None,playback:None,configured:false};
    batch.list[3].output.as_mut().unwrap().privacy_review=true;
    batch.list[3].include=true;
    batch.send_to(&queue);
    assert!(batch.pending_mask_review() && !batch.busy());
    assert_eq!(queue.active_count(),0);
    assert!(batch.report.contains("масок"));
    batch.list[3].include=false;
    assert!(!batch.pending_mask_review());
    batch.send_to(&queue);
    assert!(batch.busy());
    assert!(batch.list.iter().all(|row|!row.output.as_ref().unwrap().sent));
    batch.send_to(&queue); // A second click while waiting cannot duplicate the package.
    testkit::settle(&queue);
    batch.receive_tickets();
    assert!(!batch.busy());
    assert_eq!(queue.active_count(),2);
    let accepted=|batch:&Batch|batch.list.iter().map(|row|row.output.as_ref().unwrap().sent).collect::<Vec<_>>();
    assert_eq!(accepted(&batch),[true,false,true,false]);
    let retry=batch.list[1].output.as_mut().unwrap();
    assert!(!retry.queue_error.is_empty());
    retry.request.edit.b=15.;
    batch.send_to(&queue);
    testkit::settle(&queue);
    batch.receive_tickets();
    assert_eq!(accepted(&batch),[true,true,true,false]);
    assert!(batch.list[1].output.as_ref().unwrap().queue_error.is_empty());
    assert_eq!(queue.active_count(),3);
    drop(queue);
    thread.join().unwrap();
}

#[test]
fn single_and_batch_templates_agree_on_mute_voice_and_optional_audio() {
    let source=Edit {b:8.,dur:8.,volume:0.,improve_audio:true,..Default::default()};
    let preset=source.to_preset("С голосом");
    let mut target=Edit{b:8.,dur:8.,volume:1.75,..Default::default()};
    assert!(target.apply_preset(&preset).is_empty());
    assert_eq!(target.volume,0.);
    assert!(target.improve_audio);
    let mut cfg=settings(preset);
    cfg.template.template_music=Some(crate::edit::Music {
        path:"missing-test-bed.wav".into(),vol:0.4,at:0.,from:0.,dur:8.,repeat:false,length:None,
    });
    let mut edit=Edit{b:8.,dur:8.,volume:1.75,improve_audio:false,..Default::default()};
    cfg.fields.audio=false;
    template::apply(&mut edit,&cfg).unwrap();
    assert_eq!(edit.volume,1.75);
    assert!(!edit.improve_audio && edit.music.is_none());
    cfg.fields.audio=true;
    assert!(template::apply(&mut edit,&cfg).is_err());
    let old:Preset=serde_json::from_str(r#"{"name":"old","mode":"fill"}"#).unwrap();
    edit.apply_preset(&old);
    assert_eq!(edit.volume,1.);
    template::apply(&mut edit,&settings(old)).unwrap();
    assert_eq!(edit.volume,1.);
}

#[test]
fn template_does_not_transplant_detections_or_erase_destination_masks_and_keys() {
    use crate::edit::{VideoTrack,studio::keys::{Target,Track,Param,Key}};
    let mask=|auto:bool, x:f64| BlurRegion{rect:[x,0.1,x+0.1,0.7],strength:66.,feather:false,auto,review:false,at:0.,length:None};
    let curve=|index:usize,level:f64|Track{target:Target::Blur(index),param:Param::Strength,
        keys:vec![Key{at:0.,value:level,curve:Default::default()}]};
    let mut source=Edit{b:6.,dur:6.,blurs:vec![mask(true,0.1),mask(false,0.2)],..Default::default()};
    source.studio.tracks=vec![curve(0,40.),curve(1,60.)];
    source.track_order=vec![VideoTrack::Blur(1),VideoTrack::Subs,VideoTrack::Blur(0)];
    let clean=source.to_preset("Чистый");
    assert_eq!(clean.blurs,vec![mask(false,0.2)]);
    assert_eq!(clean.studio.tracks,vec![curve(0,60.)]);
    assert_eq!(clean.track_order,vec![VideoTrack::Blur(0),VideoTrack::Subs]);
    let legacy=Preset{blurs:source.blurs.clone(),track_order:source.track_order.clone(),
        studio:source.studio.clone(),..clean.clone()};
    let mut original=Edit{b:6.,dur:6.,blurs:vec![mask(true,0.5)],..Default::default()};
    original.studio.tracks=vec![curve(0,80.)];
    for pr in [clean,legacy] {
        let mut e=original.clone();
        let mut batch=original.clone();
        e.apply_preset(&pr);
        template::apply(&mut batch,&settings(pr)).unwrap();
        for edit in [e,batch] {
            assert_eq!(edit.blurs.len(),2);
            assert_eq!(edit.blurs[0],mask(false,0.2));
            assert_eq!(edit.blurs[1].rect,mask(true,0.5).rect);
            assert!(edit.blurs[1].auto && edit.blurs[1].review);
            assert!(edit.visual_coverage.is_none());
            assert_eq!(edit.studio.tracks,vec![curve(0,60.),curve(1,80.)]);
        }
    }
}

#[test]
fn saved_batch_baseline_does_not_pin_a_regular_autosave() {
    let edit = Edit::from_probe("source.mp4", (7., (320,180), vec![])).0;
    let mut draft = Draft {
        recording: Some(Clip { id: "ordinary".into(), ..Default::default() }),
        source: None, baseline: draft_stamp(&edit, ""), edit, desc: String::new(),
        position: 0., sub_per: 2,
    };
    assert!(!draft.baseline.is_empty());
    assert_eq!(draft.opened_baseline(), draft.baseline);
    draft.desc = "Новая подпись".into();
    assert_eq!(draft.opened_baseline(), draft.baseline);
    draft.recording.as_mut().unwrap().id = crate::editor_ui::new_clean_project_id();
    assert_eq!(draft.opened_baseline(), draft.baseline);
    draft.desc.clear();
    assert_eq!(draft.opened_baseline(), draft_stamp(&draft.edit, &draft.desc));
}

#[test]
fn unchanged_saved_batch_copy_survives_leave_and_restart() {
    saved_batch_copy_round_trip(false);
}

#[test]
fn legacy_saved_batch_copy_survives_reverting_description_and_restart() {
    saved_batch_copy_round_trip(true);
}

fn saved_batch_copy_round_trip(revert_description: bool) {
    let Some(_) = crate::editor_ui::isolated_draft_test() else { return };
    let id = String::from("local-project-saved-copy");
    let clip = Clip { id: id.clone(), source: "Файл".into(), ..Default::default() };
    let edit = Edit::from_probe("source.mp4", (7., (320,180), vec![])).0;
    let desc = String::from("Копия с тем же шаблоном");
    let draft = Draft { baseline: draft_stamp(&edit, &desc), recording: Some(clip.clone()),
        source: None, edit, desc: if revert_description { "Новая подпись".into() } else { desc.clone() },
        position: 0., sub_per: 2 };
    work::save(&draft).unwrap();
    store::verify_project_files(&store::app_dir()).unwrap();

    let mut ed = crate::editor_ui::censor_ui_tests::editor();
    let saved = ed.drafts.get(&id).unwrap().clone();
    ed.draft_baseline = saved.opened_baseline();
    ed.clip = Some(clip);
    ed.e = saved.edit;
    ed.desc = saved.desc;
    ed.draft_last = draft_stamp(&ed.e, &ed.desc);
    assert_eq!(ed.draft_last != saved.baseline, revert_description);
    ed.desc = desc.clone();
    ed.remember_draft(true);
    assert!(draft_path(&id).is_file(), "leaving an explicitly saved copy removed its file");
    drop(ed);
    let reopened = crate::editor_ui::censor_ui_tests::editor();
    assert_eq!(reopened.drafts[&id].desc, desc);
    assert!(reopened.drafts[&id].baseline.is_empty());
    assert!(reopened.recording_drafts().any(|clip| clip.id == id));
}

#[test]
#[ignore = "requires isolated FC_PROFILE_DIR"]
fn batch_draft_can_be_edited_immediately_without_adopting_an_external_file() {
    use crate::editor_ui::autosave;
    assert_eq!(store::app_dir(),PathBuf::from(std::env::var_os("FC_PROFILE_DIR").unwrap()));
    let make = || {
        let id=format!("local-project-{:032x}",rand::random::<u128>());
        let clip=Clip{id,source:"Файл".into(),..Default::default()};
        Draft {recording:Some(clip),source:None,
            edit:Edit::from_probe("source.mp4",(7.,(320,180),vec![])).0,
            desc:"До пакета Б".into(),baseline:"baseline".into(),position:0.,sub_per:2}
    };
    let drafts=[make(),make()];
    for draft in &drafts {work::save(draft).unwrap();}
    store::verify_project_files(&store::app_dir()).unwrap();
    let id0=&drafts[0].recording.as_ref().unwrap().id;
    let sibling=std::fs::read(draft_path(id0)).unwrap();
    let mut edited=drafts[1].clone();
    let id=edited.recording.as_ref().unwrap().id.clone();
    let path=draft_path(&id);
    edited.position=3.2;
    edited.desc="После пакета Б".into();
    assert!(work::save(&edited).is_err(),"a second batch save must never replace a file");
    assert_eq!(store::read_json::<Draft>(&path).unwrap().desc,"До пакета Б");
    autosave::persist(&id,Some(&edited)).unwrap();
    let restored=store::read_user_json::<Draft>(&path).unwrap();
    assert_eq!(restored.desc,"После пакета Б");
    assert_eq!(restored.position,3.2);
    assert_eq!(std::fs::read(draft_path(id0)).unwrap(),sibling);
    store::verify_project_files(&store::app_dir()).unwrap();
    autosave::persist(id0,None).unwrap();
    autosave::persist(&id,None).unwrap();
    assert!(!path.exists());
    let other=make();
    let original=draft_path(&other.recording.as_ref().unwrap().id);
    std::fs::write(&original,b"external project").unwrap();
    assert!(work::save(&other).is_err());
    assert_eq!(std::fs::read(&original).unwrap(),b"external project");
    std::fs::remove_file(original).unwrap();
}
