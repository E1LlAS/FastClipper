use super::*;
use crate::{engine::RenderedClip, editor_ui, ff};
use sha2::{Digest,Sha256};
use std::io::Write;

pub(super) fn cache_filename(path:&Path)->Option<&str> {
    if path.parent()?.file_name()? != "editor" ||
        !matches!(path.extension()?.to_str()?, "fcm"|"wav") {return None;}
    let key=path.file_stem()?.to_str()?;
    if key.len()!=64 || !key.bytes().all(|v|v.is_ascii_hexdigit()){return None;}
    path.file_name()?.to_str()
}

// Keep the chat badge and its vote snapshot. Only the original recording
// has a viewer_mark_id so subsequent votes cannot be routed to an export.
const PUBLIC_METADATA:&[&str]=&["compilation","viewer_mark","viewer_votes","moment_offset","moment_clock","moment_trigger","source_offset",
    "source_clock","source_length","source_path","source_audio_track","slice_batch","chat_command","voice_command","clip_clock"];

use crate::store::publication_link;

fn reduce_metadata(clip:&mut Clip){
    // Durable snapshots do not need signed download URLs, catalog receipts,
    // extra files, channel credentials, analysis dumps or editing links.
    clip.files.truncate(1);
    clip.edit_url.clear();
    clip.neural_review=None;
    clip.desc.clear();
    if clip.source_audio_track().is_none() || !clip.rest.get("source_path").and_then(|v| v.as_str())
        .is_some_and(|s| !s.is_empty() && !s.contains("://")) {
        clip.rest.remove("source_audio_track");
    }
    clip.rest.retain(|key,_|PUBLIC_METADATA.contains(&key.as_str()) || matches!(key.as_str(),"movie"|"home"|"full_recording"));
    clip.url=publication_link(&clip.url);
    for value in clip.files.iter_mut().chain(std::iter::once(&mut clip.src)) {
        if value.contains("://") {*value=publication_link(value);}
    }
    if let Some(serde_json::Value::String(value))=clip.rest.get_mut("source_path") && value.contains("://") {
        *value=publication_link(value);
    }
}

#[derive(Serialize,Deserialize)]
pub(super) struct Stored {
    pub request: Request,
    /// File identity catches replacements made while a job is still waiting.
    assets: Vec<store::OwnedMedia>,
    #[serde(default)]
    missing: Vec<String>,
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    missing_slots:Vec<usize>,
    /// Studio's key identifies the processing inputs, not the output bytes.
    /// A cross-volume copy changes its file ID, so bind both key and contents
    /// in the immutable project. Never authorise a move by filename alone.
    #[serde(default,skip_serializing_if="std::collections::BTreeMap::is_empty")]
    editor_digests:std::collections::BTreeMap<String,[u8;32]>,
}

impl Request {
    /// Render a private preview using the same validators, timeline, audio
    /// filters and final decoder check as a queued export. Never enqueue it.
    pub(crate) fn render_preview(mut self, out: &Path, progress: &Progress) -> Result<store::PendingFile, String> {
        progress.check()?;
        progress.begin(Stage::Analyze);
        progress.allow_gpu(self.gpu);
        let size = self.edit.out_size();
        self.edit.output.resolution = if size.0.min(size.1) > 720 {
            super::Resolution::Hd
        } else {
            super::Resolution::Project
        };
        self.edit.output.quality = super::Quality::Small;
        self.edit.output.format = store::ExportFormat::Mp4;
        self.edit.look.sharp = false;
        let slots = self.media_slots();
        let stored = Stored::capture(self, slots)?;
        // Previews do not enter the queue's missing-file approval flow.
        if let Some(path) = stored.missing.first() {
            let name = Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_else(|| crate::t("Медиафайл"));
            return Err(crate::tf!("Для предпросмотра нужен файл «{name}». Верни его в исходную папку и повтори."));
        }
        let _assets = stored.lock_assets(progress)?;
        let e = &stored.request.edit;
        let _source = editor_ui::lock_source_tracked(Path::new(&e.path), Some(&stored.request.source),
            &progress.stop, &|part| progress.fraction(part))?;
        progress.check()?;
        let (file, _) = e.verified_export(out, &|_|{}, progress, None, None)?;
        progress.check()?;
        Ok(file)
    }
}

impl Stored {
    fn capture(mut req:Request,slots:Vec<(String,Option<String>)>)->Result<Self,String> {
        reduce_metadata(&mut req.clip);
        let mut assets=Vec::new();
        let mut missing=Vec::new();
        let mut missing_slots=Vec::new();
        let mut editor_digests=std::collections::BTreeMap::new();
        for (i,(path,key)) in slots.into_iter().enumerate().skip(1) {
            match store::OwnedMedia::inspect(Path::new(&path)) {
                Ok(media)=>{
                    if let Some(key)=key && !editor_digests.contains_key(&key) {
                        let file=fragments::read_locked(Path::new(&path)).map_err(|e|store::disk_hint(&e))?;
                        if !media.still_owned().unwrap_or(false) {
                            return Err(crate::t("Данные обработки изменились при добавлении. Повтори добавление.").into());
                        }
                        editor_digests.insert(key,fragments::signature(&file,&Progress::default())?.0);
                    }
                    assets.push(media);
                }
                Err(_)=>{missing_slots.push(i);missing.push(path);}
            }
        }
        Ok(Self{request:req,assets,missing,missing_slots,editor_digests})
    }

    pub fn write(req:Request,folder:&Path) -> Result<([u8;32],Vec<String>),String> {
        let slots=req.media_slots();
        Self::capture(req,slots)?.save(folder)
    }

    fn save(self,folder:&Path) -> Result<([u8;32],Vec<String>),String> {
        let bytes=serde_json::to_vec_pretty(&self).map_err(|_|crate::t("Не удалось сохранить параметры проекта."))?;
        let path=folder.join("request.json");
        let (pending,mut file)=store::PendingFile::create(&path,"tmp").map_err(|e|store::disk_hint(&e))?;
        file.write_all(&bytes).map_err(|e|store::disk_hint(&e))?;
        drop(file);
        pending.publish_new(&path).map_err(|e|store::disk_hint(&e))?;
        Ok((Sha256::digest(&bytes).into(),self.missing))
    }

    pub fn load(folder:&Path,record:&Record) -> Result<(Self,[u8;32]),String> {
        if !folder.symlink_metadata().is_ok_and(|m|m.file_type().is_dir()) {
            return Err(crate::t("Папка задачи недоступна. Верни её или открой сохранённый черновик.").into());
        }
        let path=folder.join("request.json");
        let unreadable=crate::t("Не удалось прочитать сохранённый проект. Проверь доступ к папке профиля или открой черновик.");
        if !path.symlink_metadata().is_ok_and(|m|m.file_type().is_file()){return Err(unreadable.into());}
        let bytes=std::fs::read(path).map_err(|_|unreadable)?;
        let digest:[u8;32]=Sha256::digest(&bytes).into();
        if record.project.is_some_and(|expected|digest!=expected) {
            return Err(crate::t("Сохранённый проект изменился. Открой черновик и создай задачу заново.").into());
        }
        let mut stored:Self=serde_json::from_slice(&bytes).map_err(|_|unreadable)?;
        if record.project.is_none() {stored.editor_digests.clear();}
        // A pre-upgrade request could silently omit unavailable dependencies.
        // Reject it if the reference set cannot be accounted for.
        if stored.assets.len()+stored.missing.len()+1!=stored.request.media().len() ||
            stored.missing!=record.missing {
            return Err(crate::t("Не все файлы проекта были проверены. Открой черновик и добавь клип заново.").into());
        }
        if !stored.missing.is_empty() {
            if record.approved.len()!=stored.missing.len() {
                return Err(crate::t("При добавлении часть медиа была недоступна. Верни файлы и подтверди их перед экспортом.").into());
            }
            stored.assets.extend(record.approved.iter().cloned());
        }
        Ok((stored,digest))
    }

    pub(super) fn lock_assets(&self, progress:&Progress)->Result<Vec<std::fs::File>,String> {
        self.lock_slots(self.request.media_slots(),progress)
    }

    fn lock_slots(&self,slots:Vec<(String,Option<String>)>,progress:&Progress)->Result<Vec<std::fs::File>,String> {
        let mut guard=Vec::new();
        let changed = crate::t("Состав медиа изменился. Проверь проект перед экспортом.");
        if self.assets.len().checked_add(1) != Some(slots.len()) {
            return Err(changed.into());
        }
        let split = self.assets.len().checked_sub(self.missing.len()).ok_or(changed)?;
        let (original,accepted)=self.assets.split_at(split);
        let mut originals=original.iter();
        let mut approved=accepted.iter();
        for (i,(path,key)) in slots.into_iter().enumerate().skip(1) {
            progress.check()?;
            let missing=if self.missing_slots.is_empty() {self.missing.contains(&path)} else {
                self.missing_slots.binary_search(&i).is_ok()
            };
            let asset=if missing {approved.next()} else {originals.next()}
                .ok_or(crate::t("Состав медиа изменился. Проверь проект перед экспортом."))?;
            let path=Path::new(&path);
            let file=fragments::read_locked(path).map_err(|_|crate::t("Добавленный файл недоступен. Проверь папку с медиа и повтори.").to_string())?;
            let original=Path::new(&asset.path);
            let unchanged=||path.canonicalize().is_ok_and(|actual|actual==original) && asset.still_owned().unwrap_or(false);
            if let Some(key)=key {
                let invalid=crate::t("Данные обработки изменились. Повтори обработку в редакторе и добавь клип заново.");
                if cache_filename(path)!=Some(key.as_str()) || !path.symlink_metadata().is_ok_and(|m|m.file_type().is_file()) {
                    return Err(invalid.into());
                }
                if let Some(expected)=self.editor_digests.get(&key) {
                    if fragments::signature(&file,progress)?.0!=*expected {return Err(invalid.into());}
                } else if !unchanged() {
                    // Legacy jobs have no digest. A rename may preserve the
                    // original file ID, size and mtime. A copy needs the old
                    // file to compare, otherwise there is no content proof.
                    if cache_filename(original)!=Some(key.as_str()) {return Err(invalid.into());}
                    let mut moved=asset.clone();
                    moved.path=path.to_string_lossy().into_owned();
                    if !moved.still_owned().unwrap_or(false) {
                        let old=fragments::read_locked(original).map_err(|_|invalid)?;
                        if !asset.still_owned().unwrap_or(false) ||
                            fragments::signature(&old,progress)?!=fragments::signature(&file,progress)? {
                            return Err(invalid.into());
                        }
                    }
                }
            } else if !unchanged() {
                return Err(crate::t("Добавленный файл изменился. Открой проект и проверь медиа перед повторным экспортом.").into());
            }
            guard.push(file);
        }
        if originals.next().is_some() || approved.next().is_some() {
            return Err(crate::t("Состав медиа изменился. Проверь проект перед экспортом.").into());
        }
        Ok(guard)
    }

    pub fn execute(&self, out: &Path, job: super::staging::Attempt<'_>, mut work: Option<&mut fragments::Workspace>, mut estimate:forecast::Estimate, progress:&Progress, events:&Sender<Event>) -> Result<RenderedClip,String> {
        let request=&self.request;
        let e=&request.edit;
        progress.begin(Stage::Analyze);
        progress.allow_gpu(request.gpu);
        progress.check()?;
        ff::ensure_ffmpeg(&|_|{})?;
        let _assets=self.lock_assets(progress)?;
        let root=if let Some(workspace)=work.as_deref_mut() {
            workspace.scan(e.out_dur(),progress,&mut estimate)?;
            workspace.folder.clone()
        } else {
            estimate.fragments=0;
            store::app_dir()
        };
        progress.check()?;
        let capacity=forecast::Space::check(&request.output_folder()?,&root,estimate)?;
        if let Some(reason)=capacity.issue {return Err(reason);}
        if work.is_some() {progress.begin(Stage::Analyze);}
        let _source=editor_ui::lock_source_tracked(Path::new(&e.path),Some(&request.source),&progress.stop,&|part|progress.fraction(part))?;
        progress.check()?;
        // No success event until the file passed the decoder and was
        // published under its final name without replacing another file.
        let step=|message|{let _=events.send(Event::Say(message));};
        let (pending,dur)=e.verified_export(out,&step,progress,work.as_deref(),Some(job))?;
        let finished=publication(&request.clip,e,&request.description,dur,out,job.publication);
        progress.check()?;
        publish(finished, pending, out)
    }
}

fn publication(clip:&Clip, e:&Edit, desc:&str, dur:f64, out:&Path, publication_id:&str) -> Clip {
    let stock_credits = e.stock.as_ref().filter(|_| e.has_sdvg())
        .and_then(|path| std::fs::read_to_string(Path::new(path).with_extension("credits.txt")).ok());
    let description = match stock_credits {
        Some(credits) => crate::tf!("{desc}\n\nФоновое видео\n{}", credits.trim()),
        None => desc.to_owned(),
    };
    let mut description = description;
    let mut credited = std::collections::HashSet::new();
    for banner in &e.banners {
        if let Some(credit)=crate::library::credit_for(&banner.path)
            && credited.insert(credit.clone()) {
            description.push_str("\n\nGIF · Openverse\n");
            description.push_str(credit.trim());
            }
    }
    let mut rest = serde_json::Map::new();
    for &key in PUBLIC_METADATA {
        if let Some(value) = clip.rest.get(key) {
            rest.insert(key.into(), value.clone());
        }
    }
    if Clip::valid_project_id(&clip.id) && clip.id != publication_id {
        rest.insert("project_id".into(), clip.id.clone().into());
    }
    // On the assembled timeline e.a refers to the joined file, not to the
    // original broadcast. Keep the project link, but never offer recovery
    // from just one of the source videos.
    let assembled=e.reel.is_some() || clip.is_compilation();
    if assembled {
        for key in ["source_offset","source_length","source_path","source_audio_track","source_clock",
            "moment_offset","moment_clock","moment_trigger","clip_clock","slice_batch"] {
            rest.remove(key);
        }
        rest.insert("compilation".into(),true.into());
    } else if clip.is_full_recording() {
        rest.insert("source_offset".into(),e.a.into());
        rest.insert("source_length".into(),e.span().into());
    }
    if clip.is_movie() {
        rest.insert("movie".into(), true.into());
    } else if clip.home() == "YouTube" {
        rest.insert("home".into(), "YouTube".into());
    }
    Clip {
        id: publication_id.to_owned(),
        files: vec![out.to_string_lossy().to_string()],
        // При удалении результата удаляется только экспорт, никогда пользовательский оригинал.
        src: if assembled || clip.is_full_recording() { out.to_string_lossy().into_owned() } else { clip.src.clone() },
        desc: description,
        login: clip.login.clone(),
        source: "Редактор".into(),
        title: crate::tf!("{} · правка", clip.title),
        duration: dur,
        score: clip.score,
        why: clip.why.clone(),
        url: clip.url.clone(),
        rest,
        ..Default::default()
    }
}

fn publish(mut finished:Clip, pending:store::PendingFile, out:&Path)->Result<RenderedClip,String>{
    // The verified video and its final name are in one directory. A rename
    // preserves its file ID. Recovery checks that ID at the final path,
    // including the window between the rename and writing the description.
    finished.rest.insert("sidecar_pending".into(),true.into());
    let bound=finished.claim_staged_output(pending.path(),out).is_ok();
    let mut has_recovery_record=bound && finished.remember_publication().is_ok();
    if let Err(e)=pending.publish_new(out) {
        if has_recovery_record {finished.abandon_publication();}
        return Err(crate::tf!("Не удалось записать готовое видео. {}",store::disk_hint(&e)));
    }
    let verified = bound || finished.claim_created_file(out).is_ok();
    let description_path = out.with_extension("txt");
    let description_error = store::write_description(&description_path, &finished.desc).err();
    if description_error.is_none() {
        let _ = finished.claim_created_file(&description_path);
        finished.rest.remove("sidecar_pending");
    }
    if !has_recovery_record && verified {
        has_recovery_record = finished.remember_publication().is_ok();
    }
    Ok(RenderedClip {
        clip: finished, has_recovery_record,
        description_warning: description_error.map(|error| store::disk_hint(&error)),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn exported_chat_moment_keeps_the_badge_but_not_its_live_subscription() {
        let mut c = super::Clip::default();
        c.rest.insert("viewer_mark".into(),true.into());
        c.rest.insert("viewer_votes".into(),8.into());
        c.rest.insert("viewer_mark_id".into(),"live".into());
        c.rest.insert("viewer_list".into(),"private".into());
        super::reduce_metadata(&mut c);
        assert_eq!(c.rest.len(),2);
        assert_eq!(c.rest["viewer_mark"],true);
        assert_eq!(c.rest["viewer_votes"],8);
    }
    use super::*;

    #[test]
    fn analysis_voice_keeps_source_stream_only_until_replacement_or_assembly() {
        let mut c = Clip::default();
        c.replace_editor_source("original.mkv");
        c.remember_source_audio(Some(1));
        c.src = "cut.mp4".into();
        reduce_metadata(&mut c);
        let build = |c: &Clip| publication(c, &Edit::default(), "", 3., Path::new("edited.mp4"), "one");
        assert_eq!(build(&c).source_audio_track(), Some(1));
        let mut reel = c.clone();
        reel.rest.insert("compilation".into(), true.into());
        assert_eq!(build(&reel).source_audio_track(), None);
        c.replace_editor_source("new.mp4");
        assert_eq!(c.source_audio_track(), None);
        assert_eq!(build(&c).source_audio_track(), None);
    }

    #[test]
    fn new_reel_does_not_turn_source_zero_into_a_false_broadcast_timestamp() {
        let mut source=Clip {id:"local-project-a1".into(),title:"Архив · 1ч02м03с".into(),
            source:"Полная запись".into(),url:"https://www.twitch.tv/videos/1234567".into(),
            src:"original.mkv".into(),..Default::default()};
        source.rest.insert("full_recording".into(),true.into());
        source.rest.insert("moment_offset".into(),110.into());
        source.rest.insert("source_path".into(),"original.mkv".into());
        let build=|clip:&Clip,e:&Edit| publication(clip,e,"",3.,Path::new("edit1.mp4"),"render-1");
        let mut edit=Edit::default();
        assert!(build(&source,&edit).moment_label().is_some());
        edit.reel=Some(serde_json::from_value(serde_json::json!({
            "original":"original.mkv","duration":12.,"parts":[],"proof":{"sha256":vec![0u8;32],"bytes":8}
        })).unwrap());
        let mut output=build(&source,&edit);
        assert!(output.is_compilation());
        assert_eq!(output.project_id(),Some("local-project-a1"));
        assert_eq!(output.src,"edit1.mp4");
        for key in ["moment_offset","source_offset","source_path"] {assert!(!output.rest.contains_key(key));}
        assert!(output.moment_label().is_none());
        assert!(crate::history::Source::from_clip(&output).is_none());
        reduce_metadata(&mut output);
        let reexport=build(&output,&Edit::default());
        assert!(reexport.moment_label().is_none() && reexport.is_compilation());
    }

    #[test]
    fn output_points_only_to_its_own_local_project() {
        let mut source=Clip { id: "local-project-a1".into(), ..Default::default() };
        source.rest.insert("project_id".into(), "stale".into());
        let build=|clip:&Clip| publication(clip,&Edit::default(),"",3.,Path::new("edit1.mp4"),"render-1");
        assert_eq!(build(&source).project_id(),Some("local-project-a1"));
        for invalid in ["", "render-1", "../local-project-x", "D:/clip", "https://example.com/secret", "a?token=b"] {
            source.id=invalid.into();
            let result=build(&source);
            assert!(result.project_id().is_none() && !result.rest.contains_key("project_id"));
        }
    }

    #[test]
    fn gate31_preview_reports_a_missing_soundtrack_without_starting_the_encoder() {
        let dir = testkit::temporary();
        let mut req = testkit::request(&dir.0, "missing-track");
        req.edit.music = Some(crate::edit::Music {
            path: dir.0.join("moved.wav").to_string_lossy().into_owned(),
            vol: 1., at: 0., from: 0., dur: 15., repeat: false, length: None,
        });
        let path = dir.0.join("preview.mp4");
        let err = req.render_preview(&path, &Progress::default()).err().unwrap();
        assert!(err.contains("moved.wav"), "{err}");
        assert!(!err.contains(&dir.0.to_string_lossy().to_string()));
        assert!(!path.exists());
    }

    fn slots_at(req:&Request,root:&Path)->Vec<(String,Option<String>)>{
        let mut slots=req.media_slots();
        for (path,key) in &mut slots {
            if let Some(key)=key { *path=root.join(key.as_str()).to_string_lossy().into_owned(); }
        }
        slots
    }

    #[test]
    fn failed_job_follows_only_verified_studio_files_after_cache_move() {
        use crate::edit::studio::{portrait::Cutout,stems::Mix};
        let dir=testkit::temporary();
        let old=dir.0.join("old/editor");
        let new=dir.0.join("new/editor");
        let external=dir.0.join("external/editor");
        for folder in [&old,&new,&external] {std::fs::create_dir_all(folder).unwrap();}
        let key="a".repeat(64);
        let wave=format!("{key}.wav");
        let mask=format!("{key}.fcm");
        for name in [&mask,&wave] {
            std::fs::write(old.join(name),b"original").unwrap();
            std::fs::copy(old.join(name),new.join(name)).unwrap();
        }
        // Even a user track named exactly like a Studio stem is external.
        let user=external.join(&wave);
        std::fs::write(&user,b"original").unwrap();
        let mut req=testkit::request(&dir.0,"relocated");
        req.edit.studio.cutouts.push(Cutout{slot:0,from:0.,to:15.,key:key.clone(),options:Default::default(),offset:0.,duration:15.});
        req.edit.studio.mix=Some(Mix{key,from:0.,to:15.,voice:1.,bed:1.,audio_track:0,enabled:true});
        req.edit.music=Some(crate::edit::Music{path:user.to_string_lossy().to_string(),vol:1.,at:0.,from:0.,dur:15.,repeat:false,length:None});
        let before=slots_at(&req,&old);
        assert_eq!(before.iter().filter(|(_,key)|key.is_some()).count(),2);
        let mut record=Record{id:1,ordinal:1,superseded:false,publication:None,batch:1,title:"QA".into(),source_id:req.clip.id.clone(),
            media:before.iter().map(|(p,_)|p.clone()).collect(),status:Status::Failed,error:"disk full".into(),
            output:None,forecast:forecast::Spec::from(&req),single_pass:false,saved_frames:0,
            project:None,approved:vec![],review:None,missing:vec![]};
        let (hash,missing)=Stored::capture(req,before).unwrap().save(&dir.0).unwrap();
        assert!(missing.is_empty());
        record.project=Some(hash);
        let (stored,_)=Stored::load(&dir.0,&record).unwrap();
        let mut legacy=Stored::load(&dir.0,&record).unwrap().0;
        legacy.editor_digests.clear();
        let check=|s:&Stored|s.lock_slots(slots_at(&s.request,&new),&Progress::default()).is_ok();
        assert!(check(&legacy));
        let renamed=dir.0.join("renamed/editor");
        std::fs::create_dir(dir.0.join("renamed")).unwrap();
        std::fs::rename(&old,&renamed).unwrap();
        assert!(legacy.lock_slots(slots_at(&legacy.request,&renamed),&Progress::default()).is_ok());
        assert!(!check(&legacy));
        assert!(check(&stored));
        for name in [&mask,&wave] {
            std::fs::write(new.join(name),b"originaL").unwrap();
            assert!(!check(&stored),"changed {name}");
            std::fs::write(new.join(name),b"original").unwrap();
            assert!(check(&stored));
        }
        std::fs::rename(&user,external.join("backup.wav")).unwrap();
        std::fs::write(&user,b"original").unwrap();
        assert!(!check(&stored),"external track was silently rebound");
    }

    #[test]
    fn queue_snapshot_retains_public_provenance_only(){
        let mut clip=Clip{
            url:"https://www.youtube.com/watch?v=Example&token=PRIVATE#PRIVATE".into(),
            edit_url:"https://youtube.com/PRIVATE".into(),
            src:"D:/qa.mp4".into(),
            files:vec!["D:/qa.mp4".into(),"PRIVATE".into()],
            ..Default::default()
        };
        clip.rest.insert("home".into(),"YouTube".into());
        clip.rest.insert("moment_offset".into(),33.into());
        clip.rest.insert("fastclipper_created_files_v1".into(),"PRIVATE".into());
        clip.rest.insert("signed_url".into(),"PRIVATE".into());
        reduce_metadata(&mut clip);
        assert_eq!(clip.home(),"YouTube");
        assert_eq!(clip.rest["moment_offset"],33);
        assert_eq!(clip.url,"https://www.youtube.com/watch?v=Example");
        assert_eq!(clip.src,"D:/qa.mp4");
        assert!(!serde_json::to_string(&clip).unwrap().contains("PRIVATE"));
        assert_eq!(publication_link("https://a:b@example.com/clip"),"");
    }
}
