use super::*;
use crate::{camfind, edit::camera_motion};

pub(super) struct MotionJob {
    path: String,
    edit_stamp: String,
    audio_words: Vec<crate::subs::Word>,
    file: Option<(u64, std::time::SystemTime)>,
    camera: usize,
    stop: Arc<AtomicBool>,
    result: std::sync::mpsc::Receiver<Vec<(f64, Rect4)>>,
}
impl Drop for MotionJob {
    fn drop(&mut self) { self.stop.store(true, Ordering::Relaxed); }
}

impl EditorUi {
    pub(super) fn camera_motion_controls(&mut self, ui: &mut Ui, p: &Pal) {
        if self.e.mode != "split" {
            let (_,help)=w::feature_button_help(ui,p,crate::t("Движение камеры"),Kind::Soft,
                Some((crate::t("Для слежения нужен отдельный кадр камеры. Выбери «Вебка + игра»."),crate::t("К виду клипа"))));
            if help { self.camera_mode_help(ui); }
            return;
        }
        if self.motion_job.is_some() {
            if w::button(ui,p,"Остановить анализ камеры",Kind::Soft).clicked() {
                self.motion_job=None;
                self.say(crate::t("Анализ камеры остановлен. Рамки не изменились."));
            }
            return;
        }
        let has_auto_blur=self.e.blurs.iter().any(|r| r.auto);
        if self.e.scenes.get(self.e.scene).is_some_and(|scene|scene.camera_tween.is_some()) {
            let unavailable=has_auto_blur.then_some((crate::t("Старые автоматические маски могут не совпасть с изменившимся кадром."),crate::t("К дорожке «Размытие»")));
            let (transition,help)=w::feature_button_help(ui,p,crate::t("Переход камеры: плавный"),Kind::Soft,unavailable);
            if help {self.set_tool(BLUR_TOOL,ui.input(|i|i.time));}
            if transition.on_hover_text(crate::t("Сделать текущий переход резкой склейкой. Отмена: Ctrl+Z.")).clicked() {
                self.commit_step();
                if self.e.make_camera_transition_cut() {
                    self.make_blur();
                    self.commit_step();
                    self.say(crate::t("Этот переход теперь резкая склейка."));
                }
            }
            return;
        }
        let unavailable = if has_auto_blur {
            Some((crate::t("Старые маски 18+ могут не совпасть с новым кадрированием. Ручные маски не удаляются."),crate::t("К дорожке «Размытие»")))
        } else if self.cam_job.is_some() {
            Some((crate::t("Идёт поиск вебки. Новое слежение станет доступно после него."),crate::t("К виду клипа")))
        } else if !self.e.scenes.is_empty() {
            Some((crate::t("В проекте есть сцены. Автослежение не заменяет ручную раскладку."),crate::t("К дорожкам")))
        } else if !(1.0..=camera_motion::MAX_SPAN).contains(&self.e.span()) {
            Some((crate::t("Для анализа нужен отрывок от 1 до 120 секунд."),crate::t("К дорожкам")))
        } else if !self.e.rects.iter().any(|r| r.name.starts_with("Камера")) {
            Some((crate::t("В раскладке нет отдельной рамки камеры."),crate::t("К виду клипа")))
        } else {
            None
        };
        if let Some((reason,label))=unavailable {
            let (_,help)=w::feature_button_help(ui,p,crate::t("Движение камеры"),Kind::Soft,Some((reason,label)));
            if help {
                match label {
                    "К дорожке «Размытие»" => self.set_tool(BLUR_TOOL,ui.input(|i|i.time)),
                    "К дорожкам" => {
                        self.narrow_page=0;
                        self.preview_mode(None);
                        self.set_tracks_expanded(true);
                    }
                    _ => self.camera_mode_help(ui),
                }
            }
            return;
        }
        ui.fc_menu(crate::t("Движение камеры"), |ui| {
            if ui.fc_button(crate::t("Следить за лицом")).on_hover_text(
                crate::t("Камера движется плавно между редактируемыми точками на дорожке сцен.")
            ).clicked() {
                ui.close();
                self.start_camera_motion(true,false,false);
            }
            let reason=(!self.e.has_audio).then_some((crate::t("У этого клипа нет аудиодорожки. Для зума нужен звук; слежение за лицом доступно."),crate::t("Открыть другое видео")));
            for (label,track,needs_motion) in [
                (crate::t("Акценты: звук + вебка"),false,true),
                (crate::t("Зум на пиках звука"),false,false),
                (crate::t("Слежение и зум по звуку"),true,false),
            ] {
                let (action,help)=w::feature_button_help(ui,p,label,Kind::Soft,reason);
                if help {
                    crate::app::request_video_sources(ui.ctx());
                    ui.close();
                }
                let hint=if needs_motion {
                    crate::t("Предлагает зум, когда пик звука совпал с заметным движением лица. Это возможная реакция, а не распознавание эмоции.")
                } else {
                    crate::t("Подбирает редактируемый зум по пику звука и видимому лицу. Пик может быть из игры, музыки или микрофона; реакция человека не подтверждена.")
                };
                if action.on_hover_text(hint).clicked() {
                    ui.close();
                    self.start_camera_motion(track,true,needs_motion);
                }
            }
        });
    }

    fn camera_mode_help(&self, ui: &mut Ui) {
        ui.ctx().data_mut(|d|d.insert_temp(egui::Id::unique("camera_mode_help"),true));
        ui.ctx().request_repaint();
    }

    fn start_camera_motion(&mut self, track: bool, zoom: bool, needs_motion: bool) {
        if self.motion_job.is_some() || !self.e.scenes.is_empty() || self.e.blurs.iter().any(|r| r.auto) { return; }
        let Some(camera) = self.e.rects.get(self.e.active).filter(|r| r.name.starts_with("Камера"))
            .map(|_| self.e.active).or_else(|| self.e.rects.iter().position(|r| r.name.starts_with("Камера")))
        else { return; };
        let base=self.e.rects[camera].rect;
        let mut limit=base;
        let a=self.e.a;
        let b=self.e.b;
        if b-a < 1. || b-a > camera_motion::MAX_SPAN { return; }
        let path=self.e.path.clone();
        let file=cam_file(&path);
        if let Some((_, camfind::Layout::Split { cam, .. }))=self.cam_cache.get(&path)
            .filter(|(signature,_)| Some(*signature)==file)
        {
            // Use wider detected bounds only when they contain this crop.
            // A manually selected second webcam never inherits the first one.
            if cam[0]<=base[0] && cam[1]<=base[1] && cam[2]>=base[2] && cam[3]>=base[3] {
                limit = *cam;
            }
        }
        let (tx,result)=std::sync::mpsc::channel();
        let ctx=self.ctx.clone();
        let stop=Arc::new(AtomicBool::new(false));
        let running=stop.clone();
        let source=path.clone();
        let audio=self.e.audio_track;
        let words:Vec<_>=self.verified_words().iter().filter(|word| word.t0<b && word.t1>a).cloned().collect();
        std::thread::spawn(move || {
            let accents=if zoom && !running.load(Ordering::Relaxed) {
                let db=crate::ff::levels_on_track(&source,Some(a),Some(b-a),audio,Some(&running), |_| {});
                camera_motion::accent_times_with_words(&db,a,&words)
            } else { vec![] };
            let mut times=if track {camera_motion::sample_times(a,b)} else {vec![]};
            let probes=if needs_motion { camera_motion::reaction_probe_times(a,b,&accents) }
                else { camera_motion::accent_probe_times(a,b,&accents) };
            times.extend(probes);
            times.sort_by(f64::total_cmp);
            times.dedup_by(|x,y| (*x-*y).abs()<0.06);
            let faces=camfind::track_window(&source,&times,limit,&running);
            if !running.load(Ordering::Relaxed) {
                let accents=if needs_motion { camera_motion::visible_accents(a,&accents,&faces) } else { accents };
                let _=tx.send(camera_motion::camera_rects(a,b,base,limit,&faces,track,&accents));
            }
            ctx.request_repaint();
        });
        self.motion_job=Some(MotionJob { path,edit_stamp:stamp(&self.e),audio_words:self.verified_words().to_vec(),file,camera,stop,result });
        self.say(crate::t("Ищу лицо и моменты для движения камеры…"));
    }

    pub(super) fn poll_camera_motion(&mut self) {
        let Some(job)=self.motion_job.as_ref() else { return; };
        let keys=match job.result.try_recv() {
            Ok(keys)=>keys,
            Err(std::sync::mpsc::TryRecvError::Empty)=>return,
            Err(_)=>{
                self.motion_job=None;
                self.say(crate::t("Анализ камеры прервался. Рамки не изменились."));
                return;
            }
        };
        let job=self.motion_job.take().unwrap();
        if self.e.path != job.path || stamp(&self.e) != job.edit_stamp
            || self.verified_words() != job.audio_words || cam_file(&self.e.path) != job.file {
            self.say(crate::t("Монтаж изменился во время анализа. Рамки не заменены."));
            return;
        }
        if keys.len() < 2 {
            self.say(crate::t("Не нашёл уверенного движения лица или подходящего звукового акцента."));
            return;
        }
        self.commit_step();
        if self.e.install_camera_motion(job.camera,keys) {
            self.sync_scene(self.player.now_pos());
            self.make_blur();
            self.commit_step();
            self.say(crate::t("Готово. Точки движения можно поправить в дорожке сцен или отменить."));
        }
    }
}
