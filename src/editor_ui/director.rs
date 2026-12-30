//! Non-destructive automatic assembly. All suggestions enter one undo step.
use super::*;
use crate::ff;
use super::{analysis_scope::VisualMode, auto_blur::ScanOutput};
use std::sync::mpsc::{self, TryRecvError};
use std::time::Duration;

#[derive(Default)]
pub(super) struct Director {
    job: Option<Job>,
    note: String,
    choices: Choices,
    pub(super) choosing: bool,
    pub(super) report: Vec<String>,
    pub(super) reporting: bool,
}

#[derive(Clone, Copy)]
struct Choices {
    layout: bool, motion: bool, volume: bool, pauses: bool,
    captions: bool, beeps: bool, visual: bool,
}
impl Default for Choices {
    fn default() -> Self {
        Self {layout:true, motion:true, volume:true, pauses:true, captions:true, beeps:true, visual:true}
    }
}
impl Choices {
    fn speech(self) -> bool { self.pauses || self.captions || self.beeps }
    fn any(self) -> bool { self.layout || self.volume || self.speech() || self.visual }
}

impl Director {
    pub(super) fn running(&self) -> bool { self.job.is_some() }
}

struct Job {
    rx: mpsc::Receiver<Stage>,
    stop: Arc<AtomicBool>,
    path: String,
    id: String,
    baseline: String,
    words: Vec<subs::Word>,
    speech_origin: Option<SpeechOrigin>,
    mode: VisualMode,
    source_stamp: Option<(u64, std::time::SystemTime)>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

enum Stage {
    Working(String),
    Done(Box<Proposal>),
}

#[derive(Default)]
struct Proposal {
    choices: Choices,
    words: Option<(SpeechOrigin,Vec<subs::Word>)>,
    cuts: Vec<(f64, f64)>,
    volume: Option<f32>,
    layout: Option<crate::camfind::Layout>,
    motion: Option<(usize, Vec<(f64, Rect4)>)>,
    visual: Option<Result<ScanOutput,VisualMode>>,
    speech_checked: bool,
    warnings: Vec<&'static str>,
}

fn finite_value(line: &str, marker: &str) -> Option<f64> {
    let n: f64 = line.split_once(marker)?.1.split_whitespace().next()?.parse().ok()?;
    n.is_finite().then_some(n)
}

fn audio_suggestions(log: &str, span: f64) -> (Vec<(f64, f64)>, Option<f32>) {
    let mut silences = Vec::new();
    let mut start = None;
    let (mut mean, mut peak) = (None, None);
    for line in log.lines() {
        if let Some(t) = finite_value(line, "silence_start:") { start = Some(t); }
        if let Some(end) = finite_value(line, "silence_end:")
            && let Some(begin) = start.take() { silences.push((begin, end)); }
        mean = finite_value(line, "mean_volume:").or(mean);
        peak = finite_value(line, "max_volume:").or(peak);
    }
    if let Some(begin) = start { silences.push((begin, span)); }
    let cuts = silences.into_iter().filter_map(|(a, b)| {
        let a = a.clamp(0., span);
        let b = b.clamp(0., span);
        // Keep a little context by the spoken words, but trim silence at file boundaries.
        let (a, b) = (if a < 0.02 {0.} else {a+0.18}, if b > span-0.02 {span} else {b-0.18});
        (b-a >= 0.5).then_some((a,b))
    }).collect::<Vec<_>>();
    let cuts = if cuts.iter().map(|(a,b)| b-a).sum::<f64>() < span*0.65 {cuts} else {vec![]};
    let gain = mean.zip(peak).and_then(|(mean, peak)| {
        // An entirely silent track has no meaningful average. Never boost into clipping.
        (mean > -65.).then(|| (-18.-mean).clamp(-8.,8.).min(-1.-peak))
            .filter(|db| db.abs() >= 0.6)
            .map(|db| 10f32.powf(db as f32/20.))
    });
    (cuts, gain)
}

fn overlaps(a: f64, b: f64, c: f64, d: f64) -> bool {
    a < d && c < b
}

impl EditorUi {
    pub(super) fn director_row(&mut self, ui: &mut Ui, p: &Pal) {
        ui.horizontal_wrapped(|ui|self.director_controls(ui,p,false));
    }

    pub(super) fn director_controls(&mut self,ui:&mut Ui,p:&Pal,timeline_header:bool) {
        let busy = self.director.job.is_some();
        let unavailable = if busy { None }
            else if self.clip.is_none() { Some((crate::t("Открой клип, который хочешь смонтировать."),"Открыть видео")) }
            else if self.is_exporting() { Some((crate::t("Идёт экспорт. Режиссёр не меняет клип во время записи файла."),"К дорожкам")) }
            else if self.sub_busy { Some((crate::t("Распознавание речи уже запущено. Дождись его завершения или останови в «Субтитрах»."),"К субтитрам")) }
            else if self.auto_blur.is_running() { Some((crate::t("Сначала дождись уже запущенного авторазмытия или останови его."),"К размытию")) }
            else if !(1.0..=900.).contains(&self.e.span()) { Some((crate::t("Режиссёр работает с отрывками от 1 секунды до 15 минут."),"К дорожкам")) }
            else {None};
        let label = if busy && timeline_header { "Остановить анализ" }
            else if busy { "Остановить" } else { "Режиссёр" };
        let tip = if busy {crate::t("Остановить анализ. Он ещё не менял монтаж.").into()}
            else {crate::tf!("Выбери автоправки перед запуском. Их можно отменить одним шагом. 18+ режим: «{}». Не заменяет просмотр перед экспортом. До 15 минут; недостающие модели загрузятся один раз.",self.auto_blur.requested_mode().label())};
        let (action,help)=w::feature_button_help(ui,p,label,Kind::Soft,unavailable);
        if help {
            // setup_link translates the caption; route using its language-independent key.
            match unavailable.map(|(_,label)|label) {
                Some("Открыть видео")=>crate::app::request_video_sources(ui.ctx()),
                Some("К размытию")=>{
                    self.set_tool(BLUR_TOOL,ui.input(|i|i.time));
                    self.narrow_page=1;
                }
                Some("К субтитрам")=>{
                    self.set_tool(2,ui.input(|i|i.time));
                    self.narrow_page=1;
                }
                _=>{
                    self.narrow_page=0;
                    self.preview_mode(None);
                    self.set_tracks_expanded(true);
                }
            }
        }
        if action.on_hover_text(tip).clicked() {
            if busy {
                self.director.job.take();
                self.director.note = crate::t("Анализ остановлен. Монтаж не изменился.").into();
            } else {
                self.director.choosing=true;
            }
        }

    }

    fn can_reframe(&self,id:&str)->bool {
        !self.has_draft(id) && self.undo.is_empty()
            && !matches!(self.e.mode.as_str(),"wide"|"frame") && self.e.scenes.len() <= 1
            && self.e.size.0 > self.e.size.1 && self.e.blurs.is_empty()
    }

    pub(super) fn director_dialog(&mut self,ui:&mut Ui,p:&Pal) {
        let choosing=self.director.choosing;
        if !choosing && !self.director.reporting { return; }
        let Some(id)=self.clip.as_ref().map(|c|c.id.clone()) else {return};
        let can_frame=choosing && self.can_reframe(&id);
        let audio=self.e.has_audio;
        let gain=audio && (self.e.volume-1.).abs()<0.01;
        let captions=audio && self.e.subs.is_empty();
        let motion=can_frame && self.e.span()<=edit::camera_motion::MAX_SPAN && self.e.scenes.is_empty();
        let mode=self.auto_blur.requested_mode();
        let available=!self.is_exporting() && !self.sub_busy && !self.auto_blur.is_running()
            && !self.director.running() && (1.0..=900.).contains(&self.e.span());
        let mut start=false;
        let dialog=egui::Modal::new(egui::Id::unique("director_dialog"))
            .backdrop_color(w::backdrop(p)).frame(w::card(p).inner_margin(w::GAP_L as i8)).show(ui.ctx(),|ui|{
            let bounds=ui.ctx().content_rect();
            ui.set_width((bounds.width()-64.).clamp(200.,380.));
            w::title(ui,p,if choosing {crate::t("Режиссёр")} else {crate::t("Отчёт режиссёра")},w::T_HEAD);
            ui.add_space(w::GAP_S);
            w::modal_scroll((bounds.height()-160.).max(90.)).show(ui,|ui|{
                ui.spacing_mut().item_spacing.y=w::GAP_S;
                if choosing {
                    self.first_tip(ui, p, "director", crate::t("Оставь только нужные правки и нажми «Запустить». В конце откроется отчёт об изменениях."));
                    let opts=&mut self.director.choices;
                    if can_frame {
                        w::check(ui,p,&mut opts.layout,"Найти вебку и игру");
                        if motion && opts.layout {w::check(ui,p,&mut opts.motion,"Добавить движение камеры");}
                    } else {ui.label(crate::t("Текущие рамки и формат сохранятся."));}
                    if audio {
                        if gain {w::check(ui,p,&mut opts.volume,"Выровнять громкость");}
                        else {ui.label(crate::t("Сохранится ручная громкость."));}
                        w::check(ui,p,&mut opts.pauses,"Вырезать паузы между фразами");
                        if captions {w::check(ui,p,&mut opts.captions,"Создать субтитры");}
                        else {ui.label(crate::t("Готовые субтитры сохранятся."));}
                        w::check(ui,p,&mut opts.beeps,"Запикать слова из списка");
                    } else {ui.label(crate::t("В клипе нет звука."));}
                    w::check(ui,p,&mut opts.visual,&crate::tf!("Размыть 18+ · {}",mode.label()));
                    ui.separator();
                    ui.label(crate::t("Правки применятся сразу. Их можно отменить одним шагом."));
                    if opts.visual || (audio && (opts.beeps || opts.pauses || (captions && opts.captions))) {
                        ui.label(crate::t("Если моделей нет, они загрузятся при запуске."));
                    }
                } else {
                    for line in &self.director.report {ui.label(line);}
                    ui.separator();
                    ui.label(crate::t("Проверь монтаж перед экспортом."));
                }
            });
            ui.add_space(10.);
            ui.horizontal_wrapped(|ui|{
                if choosing {
                    let opts=self.director.choices;
                    let enabled=available && (opts.visual || (can_frame && opts.layout) || (gain && opts.volume)
                        || (captions && opts.captions) || (audio && (opts.beeps || opts.pauses)));
                    start=btn_if(ui,p,"Запустить",Kind::Accent,enabled).clicked();
                }
                if w::button(ui,p,if choosing {"Отмена"} else {"Закрыть"},Kind::Soft).clicked(){ui.close();}
            });
        });
        if start || dialog.should_close() {
            self.director.choosing=false;
            self.director.reporting=false;
        }
        if start {self.start_director(id);}
    }

    pub(super) fn director_status(&self,ui:&mut Ui,p:&Pal) {
        let mode=self.auto_blur.requested_mode();
        let note=if self.director.running() {crate::tf!("Режиссёр · {}",self.director.note)}
            else if let Some(warning)=self.visual_review_note(mode) {
                if self.director.note.is_empty() {warning.into()} else {format!("{} {warning}",self.director.note)}
            } else {self.director.note.clone()};
        if note.is_empty() {return;}
        ui.add(egui::Label::new(egui::RichText::new(&note).font(w::f(w::T_HINT)).color(p.text)).truncate())
            .on_hover_text(&note);
    }

    fn start_director(&mut self, id: String) {
        self.commit_step();
        // Keep existing manual layouts and drafts. No earlier auto-layout may race this job.
        let mut choices=self.director.choices;
        choices.layout &= self.can_reframe(&id);
        choices.motion &= choices.layout && self.e.scenes.is_empty() && self.e.span()<=edit::camera_motion::MAX_SPAN;
        choices.volume &= self.e.has_audio && (self.e.volume-1.).abs()<0.01;
        choices.pauses &= self.e.has_audio;
        choices.captions &= self.e.has_audio && self.e.subs.is_empty();
        choices.beeps &= self.e.has_audio;
        if !choices.any() {return;}
        self.director.report.clear();
        self.cam_job = None;
        let mode=self.auto_blur.requested_mode();
        let reusable=self.cached_transcript().map(<[subs::Word]>::to_vec);
        let speech_request=SpeechOrigin::capture(&self.e);
        let e = self.e.clone();
        let path = e.path.clone();
        let baseline = stamp(&e);
        let words = e.words.clone();
        let speech_origin=e.speech_origin.clone();
        let source_stamp = cam_file(&e.path);
        let stop = Arc::new(AtomicBool::new(false));
        let running = stop.clone();
        let (tx, rx) = mpsc::channel();
        let q = subs::MODELS[self.sub_quality].0;
        let lang = subs::LANGS[self.sub_lang].0;
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let step = |msg: String| { let _ = tx.send(Stage::Working(msg)); ctx.request_repaint(); };
            let mut answer = Proposal {choices,..Default::default()};
            if choices.layout {
                step("Ищу вебку…".into());
                let layout = crate::camfind::analyze_while(&e.path, e.dur, || !running.load(Ordering::Relaxed));
                if layout != crate::camfind::Layout::Unknown { answer.layout = Some(layout); }
                else { answer.warnings.push(crate::t("рамки оставлены без изменений")); }
            }
            if running.load(Ordering::Relaxed) { return; }
            if choices.volume || choices.pauses {
                step("Проверяю звук…".into());
                let time = format!("{:.6}", e.a);
                let length = format!("{:.6}",e.span());
                let mut args = vec!["-loglevel","info","-nostats","-ss",&time,"-i",&e.path,"-t",&length,"-vn","-sn","-dn"];
                let mapping = format!("0:a:{}",e.audio_track.unwrap_or(0));
                if e.audio_track.is_some() { args.extend(["-map",&mapping]); }
                args.extend(["-af","silencedetect=n=-42dB:d=0.85,volumedetect","-f","null","-"]);
                let out = ff::run_for_audio_analysis(&args,&running,Duration::from_secs(90));
                if ff::ok(&out) {
                    (answer.cuts,answer.volume) = audio_suggestions(&String::from_utf8_lossy(&out.stderr), e.span());
                } else {
                    answer.warnings.push(crate::t("не удалось проверить звук"));
                }
                if running.load(Ordering::Relaxed) { return; }
            }
            if choices.speech() {
                answer.speech_checked=reusable.as_ref().is_some_and(|words|!words.is_empty());
                if reusable.is_none() {
                    if let Some(origin)=speech_request {
                        let report = |t:String,_:f64| step(t);
                        step("Распознаю выбранную дорожку…".into());
                        match subs::transcribe_track(&e.path,e.a,e.b,q,lang,&running,&report,e.audio_track) {
                            Ok(words) => {
                                answer.speech_checked = !words.is_empty();
                                if words.is_empty() { answer.warnings.push(crate::t("модель не распознала речь")); }
                                answer.words = Some((origin, words));
                            }
                            Err(_) => answer.warnings.push(crate::t("речь для текущей дорожки не проверена")),
                        }
                    } else { answer.warnings.push(crate::t("не удалось подтвердить источник звука")); }
                }
            }
            if running.load(Ordering::Relaxed) { return; }
            if let Some(layout @ crate::camfind::Layout::Split { cam, .. }) = &answer.layout
                && choices.motion && e.scenes.is_empty() && e.span() <= edit::camera_motion::MAX_SPAN
            {
                let mut framed = e.clone();
                framed.apply_layout(layout);
                if let Some((i, frame)) = framed.rects.iter().enumerate().find(|(_,r)|r.name.starts_with("Камера")) {
                    step("Ищу акценты для камеры…".into());
                    let base = frame.rect;
                    let limit = if cam[0]<=base[0] && cam[1]<=base[1] && cam[2]>=base[2] && cam[3]>=base[3] {*cam} else {base};
                    let peaks = if e.has_audio && !running.load(Ordering::Relaxed) {
                        let levels=ff::levels_on_track(&e.path,Some(e.a),Some(e.span()),e.audio_track,Some(&running), |_| {});
                        let words=answer.words.as_ref().map(|(_,words)|words.as_slice())
                            .or(reusable.as_deref()).unwrap_or_default();
                        edit::camera_motion::accent_times_with_words(&levels,e.a,words)
                    } else {vec![]};
                    let mut times=edit::camera_motion::sample_times(e.a,e.b);
                    times.extend(edit::camera_motion::reaction_probe_times(e.a,e.b,&peaks));
                    times.sort_by(f64::total_cmp);
                    times.dedup_by(|a,b|(*a-*b).abs()<0.02);
                    let faces=crate::camfind::track_window(&e.path,&times,limit,&running);
                    let peaks=edit::camera_motion::visible_accents(e.a,&peaks,&faces);
                    let motion=edit::camera_motion::camera_rects(e.a,e.b,base,limit,&faces,true,&peaks);
                    if motion.len()>1 {answer.motion=Some((i,motion));}
                }
            }
            if running.load(Ordering::Relaxed) { return; }
            if choices.visual {
            step(format!("Проверяю изображение: режим «{}»…",mode.label()));
            // The stored areas can be hand-edited, old, or partial, so they
            // never count as coverage. Only exact validated chunks may be reused.
            let mut visual_edit=e;
            if let Some(layout)=&answer.layout {visual_edit.apply_layout(layout);}
            if let Some((camera,motion))=&answer.motion {
                visual_edit.install_camera_motion(*camera,motion.clone());
            }
            answer.visual=Some(super::auto_blur::analyze_for_director(visual_edit,mode,running.clone()).map_err(|_|mode));
            if matches!(&answer.visual,Some(Err(_))) {
                // Do not apply geometry which we could not review.
                answer.layout=None;
                answer.motion=None;
            }
            }
            if !running.load(Ordering::Relaxed) { let _ = tx.send(Stage::Done(Box::new(answer))); ctx.request_repaint(); }
        });
        self.director.note = crate::t("Готовлю анализ…").into();
        self.director.job = Some(Job {rx,stop,path,id,baseline,words,speech_origin,mode,source_stamp});
    }

    pub(super) fn poll_director(&mut self) {
        let result = loop {
            let Some(job)=self.director.job.as_ref() else { return; };
            if self.clip.as_ref().is_none_or(|c|c.id!=job.id) || self.e.path!=job.path
                || self.is_exporting() || self.sub_busy || self.e.words!=job.words
                || self.e.speech_origin!=job.speech_origin || self.auto_blur.requested_mode()!=job.mode
                || stamp(&self.e)!=job.baseline || cam_file(&self.e.path)!=job.source_stamp {
                self.director.job.take();
                self.director.note = crate::t("Монтаж изменился. Автоправки не применены.").into();
                return;
            }
            match job.rx.try_recv() {
                Ok(Stage::Working(text)) => self.director.note=text,
                Ok(Stage::Done(result)) => break *result,
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    self.director.job.take();
                    self.director.note = crate::t("Анализ прервался. Монтаж не изменился.").into();
                    return;
                }
            }
        };
        self.director.job.take();
        self.apply_director_proposal(result);
    }

    fn apply_director_proposal(&mut self, result: Proposal) {
        self.commit_step();
        let mut details: Vec<String> = Vec::new();
        let opts=result.choices;
        if opts.layout && result.layout.is_none() {details.push(crate::t("Рамки оставлены без изменений").into());}
        let mut moved=false;
        if let Some(layout) = result.layout {
            self.e.apply_layout(&layout);
            self.make_blur();
            details.push(crate::t("вертикальные рамки").into());
        }
        if let Some((camera, keys)) = result.motion
            && self.e.install_camera_motion(camera, keys)
        {
            self.sync_scene(self.player.now_pos());
            self.make_blur();
            moved=true;
            details.push(crate::t("Добавлено движение камеры").into());
        }
        if opts.motion && !moved {details.push(crate::t("Движение камеры не добавлено").into());}
        if let Some((origin,words)) = result.words {
            self.e.words=words;
            self.e.speech_origin=Some(origin);
            self.censor_words=None;
        }
        if opts.captions && self.e.subs.is_empty() && !self.verified_words().is_empty() {
            self.rechunk();
            details.push(crate::tf!("субтитры: {}",self.e.subs.len()));
        }
        let before = self.e.ranges.len();
        for (t0,t1) in result.cuts.into_iter().filter(|_|opts.pauses && result.speech_checked) {
            if !t0.is_finite() || !t1.is_finite() || t0<0. || t1<=t0 || t1>self.e.span() {
                continue;
            }
            if self.e.ranges.iter().any(|r|overlaps(t0,t1,r.t0,r.t1))
                || self.verified_words().iter().any(|word|overlaps(t0+self.e.a,t1+self.e.a,word.t0,word.t1))
            {continue}
            self.e.ranges.push(edit::Range{t0,t1,cut:true,beep:0.,sound:Default::default()});
        }
        let n = self.e.ranges.len()-before;
        if opts.pauses && result.speech_checked { details.push(crate::tf!("Вырезано пауз: {n}")); }
        if let Some(gain) = result.volume.filter(|_|opts.volume && (self.e.volume-1.).abs()<0.01) {
            self.e.volume = gain;
            self.player.set_volume(gain);
            details.push(crate::tf!("Громкость: {:+.1} дБ",20.0*gain.log10()));
        }
        else if opts.volume { details.push(crate::t("Громкость без изменений").into()); }
        if opts.beeps && !self.verified_words().is_empty() {
            let mut found = censor::suggested(self.verified_words(),self.e.a,self.e.b,&self.e.ranges);
            let n = found.len();
            for r in &mut found { r.sound=self.beep_sound; }
            if let Some(origin)=self.e.speech_origin.clone() { self.tag_speech_signals(&origin,&found); }
            self.e.add_speech_beeps(found,None);
            details.push(crate::tf!("Запикано слов: {n}"));
        }
        if let Some(visual) = result.visual {
            let mode=self.auto_blur.requested_mode();
            match visual {
                Ok(ScanOutput{coverage,zones}) if coverage.is_current(&self.e,mode)=>{
                    let detected=zones.len();
                    let pending=uncovered(zones,&self.e.blurs,self.e.span());
                    let added=pending.len();
                    self.e.visual_coverage=Some(coverage);
                    if detected>0 { crate::logo::job_scenes::shield(); }
                    self.e.blurs.extend(pending);
                    details.push(if detected==0 {
                        crate::tf!("18+ «{}»: модель ничего не отметила",mode.label())
                    } else {
                        crate::tf!("18+ «{}»: предложено областей {detected}, добавлено {added}; прежние сохранены",mode.label())
                    });
                }
                Ok(_) | Err(_) => details.push(crate::tf!("18+ «{}»: проверка не завершена, прежние области сохранены",mode.label())),
            }
        }
        self.censor_matches = None;
        self.commit_step();
        self.remember_draft(true);
        if opts.speech() && !result.speech_checked {
            details.push(crate::t("Речь не подтверждена. Правки по речи пропущены.").into());
        }
        if opts.visual {details.push(crate::t("18+ · Возможны пропуски и ложные срабатывания.").into());}
        details.extend(result.warnings.into_iter().map(|s|crate::tf!("Пропущено · {s}")));
        self.director.note=crate::t("Режиссёр завершил анализ.").into();
        self.director.report=details;
        self.director.reporting=true;
    }
}

/// Retain human work and avoid duplicating a sufficiently strong mask
/// already covering the entire proposal. Partial overlaps still need work.
fn uncovered(zones:Vec<edit::BlurRegion>, prior:&[edit::BlurRegion], span:f64)->Vec<edit::BlurRegion> {
    zones.into_iter().filter_map(|mut z| {
        let covered=prior.iter().any(|b| {
            let end=b.at+b.length.unwrap_or(span-b.at);
            let z_end=z.at+z.length.unwrap_or(span-z.at);
            b.at<=z.at+0.001 && end>=z_end-0.001 && b.strength>=z.strength
                && b.rect[0]<=z.rect[0] && b.rect[1]<=z.rect[1] && b.rect[2]>=z.rect[2] && b.rect[3]>=z.rect[3]
        });
        if covered {None} else {z.review=true;Some(z)}
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn director_cuts_trim_edges_keep_room_near_speech_and_dont_clip() {
        let log = "silence_start: 0\nsilence_end: 1.2\nsilence_start: 3\nsilence_end: 5\nsilence_start: 8.5\nsilence_end: 10\nmean_volume: -25 dB\nmax_volume: -3 dB";
        let (cuts, gain) = audio_suggestions(log,10.);
        assert_eq!(cuts,[(0.,1.02),(3.18,4.82),(8.68,10.)]);
        assert!((gain.unwrap()-1.259).abs()<0.01);
    }
    #[test]
    fn director_volume_only_skips_speech_cuts_and_masks() {
        let ctx=egui::Context::default();
        let shared=Arc::new(std::sync::Mutex::new(store::Store {cfg:Default::default(),clips:vec![]}));
        let mut ed=EditorUi::new(shared.clone(),Engine::new(shared,crossbeam_channel::unbounded().0),ctx);
        ed.e.dur=10.;
        ed.e.a=1.;
        ed.e.b=8.;
        ed.e.volume=1.0;
        ed.e.ranges.push(edit::Range{t0:1.,t1:1.5,cut:false,beep:0.,sound:Default::default()});
        let file=std::env::temp_dir().join(format!("fc-director-source-{:x}",rand::random::<u64>()));
        std::fs::write(&file,b"synthetic source").unwrap();
        ed.e.path=file.to_string_lossy().into_owned();
        ed.e.words.push(subs::Word{alignment: None, t0:5.0,t1:5.5,text:"Фраза".into()});
        ed.e.speech_origin=SpeechOrigin::capture(&ed.e);
        ed.hist_base=ed.e.clone();
        ed.hist_stamp=stamp(&ed.e);

        let choices=Choices{layout:false,motion:false,volume:true,pauses:false,captions:false,beeps:false,visual:false};
        assert!(!choices.speech());
        assert!(!Choices{volume:false,..choices}.any());
        ed.apply_director_proposal(Proposal{choices,volume:Some(1.5),speech_checked:true,
            cuts:vec![(2.,3.)],..Default::default()});
        assert_eq!(ed.e.volume,1.5);
        assert!(ed.e.subs.is_empty());
        assert_eq!(ed.e.ranges.len(),1);
        assert!(ed.director.reporting);
        assert_eq!(ed.director.report,["Громкость: +3.5 дБ"]);
        ed.undo_step();
        assert_eq!(ed.e.volume,1.);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn director_is_one_undo_and_keeps_manual_audio_and_spoken_words() {
        let ctx=egui::Context::default();
        let shared=Arc::new(std::sync::Mutex::new(store::Store {cfg:Default::default(),clips:vec![]}));
        let mut ed=EditorUi::new(shared.clone(),Engine::new(shared,crossbeam_channel::unbounded().0),ctx);
        ed.e.dur=10.;
        ed.e.a=1.;
        ed.e.b=8.;
        ed.e.volume=0.76;
        ed.e.ranges.push(edit::Range{t0:1.,t1:1.5,cut:false,beep:0.,sound:Default::default()});
        let file=std::env::temp_dir().join(format!("fc-director-source-{:x}",rand::random::<u64>()));
        std::fs::write(&file,b"synthetic source").unwrap();
        ed.e.path=file.to_string_lossy().into_owned();
        ed.e.words.push(subs::Word{alignment: None, t0:5.0,t1:5.5,text:"Фраза".into()});
        ed.e.speech_origin=SpeechOrigin::capture(&ed.e);
        ed.hist_base=ed.e.clone();
        ed.hist_stamp=stamp(&ed.e);
        ed.apply_director_proposal(Proposal {
            cuts: vec![(0.0,0.8),(1.2,2.0),(3.8,4.2),(6.0,7.0),(7.0,9.0)],
            volume: Some(1.7), speech_checked:true,
            ..Default::default()
        });
        assert_eq!(ed.e.volume,0.76); // Manual gain survives.
        assert_eq!(ed.e.ranges.iter().map(|r|(r.t0,r.t1,r.cut)).collect::<Vec<_>>(),
                   [(1.,1.5,false),(0.,0.8,true),(6.,7.,true)]);
        assert_eq!(ed.e.subs.len(),1);
        assert_eq!(ed.undo.len(),1);
        ed.undo_step();
        assert_eq!(ed.e.ranges.len(),1);
        assert!(ed.e.subs.is_empty());
        assert_eq!(ed.e.words[0].text,"Фраза");
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn director_does_not_remove_partial_previous_masks_or_apply_unchecked_pauses() {
        let ctx=egui::Context::default();
        let shared=Arc::new(std::sync::Mutex::new(store::Store {cfg:Default::default(),clips:vec![]}));
        let mut ed=EditorUi::new(shared.clone(),Engine::new(shared,crossbeam_channel::unbounded().0),ctx);
        let file=std::env::temp_dir().join(format!("fc-director-cover-{:x}",rand::random::<u64>()));
        std::fs::write(&file,b"test visuals").unwrap();
        ed.e=Edit { path:file.to_string_lossy().into_owned(), b:3.,dur:3.,..Default::default() };
        let area=edit::BlurRegion {at:0.3,length:Some(0.2),rect:[0.1,0.1,0.4,0.5],
            strength:100.,auto:true,review:false,feather:true};
        let manual=edit::BlurRegion {auto:false,rect:[0.5,0.5,0.7,0.7],..area.clone()};
        ed.e.blurs=vec![area.clone(),manual.clone()];
        ed.hist_base=ed.e.clone(); ed.hist_stamp=stamp(&ed.e);
        let mode=ed.auto_blur.requested_mode();
        let old=area.clone();
        let extra=edit::BlurRegion {at:1.2,..area.clone()};
        let complete=VisualCoverage::capture(&ed.e,mode).unwrap().confirm(18).unwrap();
        ed.apply_director_proposal(Proposal { cuts:vec![(1.,1.9)],visual:Some(Ok(ScanOutput{
            coverage:complete,zones:vec![old,extra],
        })),..Default::default() });
        assert_eq!(ed.e.blurs.len(),3);
        assert_eq!(ed.e.blurs[0].rect,area.rect);
        assert_eq!(ed.e.blurs[1].rect,manual.rect);
        assert!(!ed.e.blurs[1].auto);
        assert!(ed.e.blurs[2].review);
        assert!(ed.e.ranges.is_empty());
        assert!(ed.e.visual_coverage.as_ref().unwrap().is_current(&ed.e,mode));
        assert!(ed.director.report.join(" ").contains("областей 2, добавлено 1"));
        ed.e.fill_x=0.8;
        assert!(ed.visual_review_note(mode).is_some());
        ed.apply_director_proposal(Proposal{visual:Some(Err(mode)),..Default::default()});
        assert!(ed.director.report.join(" ").contains("проверка не завершена"));
        assert_eq!(ed.e.blurs.len(),3);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn compact_header_can_stop_synthetic_director_job() {
        let ctx=egui::Context::default();
        w::setup_fonts(&ctx);
        let shared=Arc::new(std::sync::Mutex::new(store::Store {cfg:Default::default(),clips:vec![]}));
        let mut ed=EditorUi::new(shared.clone(),Engine::new(shared,crossbeam_channel::unbounded().0),ctx.clone());
        ed.e.path="test-director-synthetic.mp4".into();
        let id="test-director-synthetic";
        ed.clip=Some(Clip{id:id.into(),..Default::default()});
        ed.e.dur=10.;
        ed.e.b=10.;
        let before=stamp(&ed.e);
        let (tx,rx)=mpsc::channel();
        let stop=Arc::new(AtomicBool::new(false));
        ed.director.job=Some(Job{rx,stop:stop.clone(),path:ed.e.path.clone(),id:id.into(),
            baseline:before.clone(),words:vec![],speech_origin:None,mode:ed.auto_blur.requested_mode(),source_stamp:None});
        tx.send(Stage::Working("Проверяю дорожки".into())).unwrap();
        let size=Rect::from_min_size(Pos2::ZERO,vec2(740.,400.));
        let p=w::palette("dark");
        let frame=|ed:&mut EditorUi,events| {
            let mut out=ctx.run_ui(egui::RawInput {screen_rect:Some(size),events,..Default::default()},|ui|ed.show(ui,&p,false));
            out.textures_delta.clear();
            out
        };
        let locate=|out:&egui::FullOutput,needle:&str|out.shapes.iter().find_map(|s|match &s.shape {
            egui::Shape::Text(text) if text.galley.job.text.contains(needle) => {
                let center=text.pos+text.galley.rect.center().to_vec2();
                s.clip_rect.contains(center).then_some(center)
            },
            _=>None,
        });
        let first=frame(&mut ed,vec![]);
        let at=locate(&first,"Остановить анализ").expect("visible stop action");
        assert!(locate(&first,"Проверяю дорожки").is_some());
        for pressed in [true,false] { frame(&mut ed,vec![egui::Event::PointerMoved(at),
            egui::Event::PointerButton{pos:at,button:egui::PointerButton::Primary,pressed,modifiers:egui::Modifiers::NONE}]); }
        assert!(stop.load(Ordering::SeqCst));
        assert!(!ed.director.running());
        assert_eq!(stamp(&ed.e),before);
        drop(tx);
        ed.e.mode="wide".into();
        ed.e.has_audio=true;
        ed.director.choosing=true;
        for _ in 0..3 {frame(&mut ed,vec![]);}
        let modal=frame(&mut ed,vec![]);
        assert!(locate(&modal,"Текущие рамки").is_some());
        assert!(locate(&modal,"Запустить").is_some());
        assert!(!ed.director.running());
        ed.director.choosing=false;
        ed.director.report=vec!["Вырезано пауз: 2".into()];
        ed.director.reporting=true;
        for _ in 0..3 {frame(&mut ed,vec![]);}
        let report=frame(&mut ed,vec![]);
        assert!(locate(&report,"Вырезано пауз: 2").is_some());
    }

    #[test]
    fn director_keeps_mostly_silent_material() {
        let log = "silence_start: 0\nsilence_end: 19.8\nmean_volume: -91 dB\nmax_volume: -91 dB";
        assert_eq!(audio_suggestions(log,20.),(vec![],None));
        assert_eq!(audio_suggestions("noise",20.),(vec![],None));
    }
}

#[cfg(test)]
mod media_output_qa;

#[cfg(test)]
mod real_flow_qa;
