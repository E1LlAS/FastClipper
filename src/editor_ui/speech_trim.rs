use super::*;

pub(super) struct TrimJob {
    path: String,
    edit_stamp: String,
    file: Option<(u64, std::time::SystemTime)>,
    stop: Arc<AtomicBool>,
    result: std::sync::mpsc::Receiver<Result<Vec<subs::Word>,String>>,
}
impl Drop for TrimJob {
    fn drop(&mut self) { self.stop.store(true, Ordering::Relaxed); }
}

impl EditorUi {
    pub(super) fn speech_trim_control(&mut self, ui: &mut Ui, p: &Pal, compact: bool) {
        if !self.e.has_audio { return; }
        if self.trim_job.is_some() {
            if w::button_compact(ui,p,"Остановить анализ речи",Kind::Soft,compact).clicked() {
                self.trim_job=None;
                self.say(crate::t("Анализ остановлен. Границы клипа не изменились."));
            }
        } else if btn_if(ui,p,crate::t("Целые фразы"),Kind::Soft,!self.sub_busy)
            .on_hover_text(crate::t("Если край попал в речь, захватить фразу целиком. Ctrl+Z отменяет изменение.")).clicked()
        {
            self.start_speech_trim();
        }
    }

    fn start_speech_trim(&mut self) {
        if self.trim_job.is_some() || self.sub_busy { return; }
        let quality=subs::MODELS[self.sub_quality].0.to_owned();
        if !subs::ready(&quality) {
            if self.verified_words().is_empty() {
                self.say(crate::t("Сначала загрузи модель речи в разделе «Субтитры»."));
            } else {
                self.apply_speech_trim(edit::speech_trim::expand(self.verified_words(),self.e.a,self.e.b,self.e.dur));
            }
            return;
        }
        let lang=subs::LANGS[self.sub_lang].0.to_owned();
        let audio=self.e.audio_track;
        let path=self.e.path.clone();
        let windows=edit::speech_trim::context_windows(self.e.a,self.e.b,self.e.dur);
        if windows.is_empty() { return; }
        let source=path.clone();
        let file=cam_file(&path);
        let stop=Arc::new(AtomicBool::new(false));
        let running=stop.clone();
        let ctx=self.ctx.clone();
        let (tx,result)=std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let read=|| {
                let mut words=Vec::new();
                for (from,to) in windows {
                    if running.load(Ordering::Relaxed) { return Err(crate::t("анализ остановлен").into()); }
                    words.extend(subs::transcribe_track(&source,from,to,&quality,&lang,&running,&|_,_|{},audio)?);
                }
                Ok(words)
            };
            let _=tx.send(read());
            ctx.request_repaint();
        });
        self.trim_job=Some(TrimJob { path,edit_stamp:stamp(&self.e),file,stop,result });
        self.say(crate::t("Распознаю речь только возле начала и конца клипа…"));
    }

    pub(super) fn poll_speech_trim(&mut self) {
        let Some(job)=self.trim_job.as_ref() else { return; };
        let result=match job.result.try_recv() {
            Ok(result)=>result,
            Err(std::sync::mpsc::TryRecvError::Empty)=>return,
            Err(_)=>Err(crate::t("анализ речи прервался").into()),
        };
        let job=self.trim_job.take().unwrap();
        if self.e.path != job.path || stamp(&self.e)!=job.edit_stamp || cam_file(&self.e.path)!=job.file {
            self.say(crate::t("Во время анализа монтаж изменился. Текущие границы оставлены."));
            return;
        }
        match result {
            Ok(words)=>self.apply_speech_trim(edit::speech_trim::expand(&words,self.e.a,self.e.b,self.e.dur)),
            Err(err)=>{
                if let Some(bounds)=edit::speech_trim::expand(self.verified_words(),self.e.a,self.e.b,self.e.dur) {
                    self.apply_speech_trim(Some(bounds));
                } else {
                    self.say(crate::tf!("Не удалось проверить края: {err}"));
                }
            }
        }
    }

    fn apply_speech_trim(&mut self, bounds: Option<(f64,f64)>) {
        if let Some((start,end))=bounds {
            self.commit_step();
            self.move_start(start);
            self.e.b=end;
            self.commit_step();
            self.say(crate::t("Подогнал края по фразам. Их можно поправить на шкале."));
        } else {
            self.say(crate::t("Рядом с краями нет обрезанных фраз или не хватает меток речи."));
        }
    }
}
