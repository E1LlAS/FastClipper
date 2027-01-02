//! Сценарии встроенной проверки редактора.
use super::*;

impl EditorUi {
    pub fn speed_test(&mut self, speed: f64, volume: f32) {
        self.set_preview_speed(speed);
        self.e.volume = volume;
        self.player.set_volume(volume);
    }

    pub fn speed_track_test(&mut self, show: bool) {
        self.e.music = show.then(|| edit::Music {
            path: self.e.path.clone(),
            vol: 0.0,
            at: 0.0,
            from: 0.0,
            dur: self.e.dur,
            repeat: false,
            length: None,
        });
        self.timeline_zoom = if show { 2.0 } else { 1.0 };
    }

    pub fn timeline_test_scene(&mut self) {
        self.speed_track_test(true);
        self.timeline_zoom = 1.0;
        self.e.banners = vec![Banner {
            path: self.e.path.clone(),
            video: true,
            d: 3.0,
            t: 2.0,
            max: self.e.dur,
            sound: self.e.has_audio,
            aspect: self.e.size.0 as f64 / self.e.size.1.max(1) as f64,
            ..self.bn_next.clone()
        }];
        self.e.texts = vec![Text {
            chat: None,
            text: "Надпись".into(),
            font: self.text_font.clone(),
            size: 56.0,
            color: "Белый".into(),
            x: 0.5,
            y: 0.4,
            anim: "Без анимации".into(),
            out: "Без анимации".into(),
            at: 1.0,
            length: Some(6.0),
        }];
        self.e.subs = vec![
            subs::Phrase {
                translation: None,
                speaker: 0,
                t0: 0.5,
                t1: 2.5,
                text: "Первая фраза".into(),
            },
            subs::Phrase {
                translation: None,
                speaker: 0,
                t0: 3.0,
                t1: 3.5,
                text: "Да".into(),
            },
            subs::Phrase {
                translation: None,
                speaker: 0,
                t0: 4.0,
                t1: self.e.dur.min(8.),
                text: "Вторая фраза".into(),
            },
        ];
        self.sub_sel = Some(1);
        self.tool = 2;
        self.e.layer = Some(Layer::Banner(0));
    }

    pub fn preview_test_scene(&mut self, step: usize) {
        match step {
            0 => self.preview_mode(Some(1)),
            1 => self.preview_mode(Some(0)),
            2 => {
                self.preview_mode(None);
                self.e.subs = (0..32)
                    .map(|i| subs::Phrase {
                        translation: None,
                        speaker: 0,
                        t0: i as f64 / 4.,
                        t1: (i + 1) as f64 / 4.,
                        text: format!("Фраза {}", i + 1),
                    })
                    .collect();
                self.sub_sel = Some(29);
                self.scroll_tools = true;
            }
            3 => {
                self.sub_sel = Some(0);
                self.scroll_tools = true;
            }
            _ => self.timeline_test_scene(),
        }
    }

    pub fn overlay_test_scene(&mut self, step: usize) {
        match step {
            0 => {
                self.e.texts.clear();
                self.e.blurs.clear();
                self.seek_preview(1.);
                self.text_input = "Важный момент".into();
                self.add_text_at_cursor();
            }
            1 => {
                self.add_blur([0.13, 0.35, 0.85, 0.56]);
                self.e.blurs[0].strength = 90.;
            }
            2 => {
                self.set_tracks_expanded(true);
                self.tracks_sidebar = true;
                self.tracks_preview = 1;
            }
            3 => {
                self.text_input = "Вторая надпись с длинным названием".into();
                self.add_text_at_cursor();
                self.select_text(0);
            }
            4 => self.seek_preview(5.),
            6 => self.preview_mode(Some(1)),
            7 => self.preview_mode(None),
            8 => {
                self.large_preview = None;
                self.e.blurs.clear();
                self.e.texts.truncate(1);
                self.e.texts[0].text = "Важный момент".into();
                self.e.texts[0].y = 0.26;
                self.e.texts[0].size = 105.;
                self.e.banners = vec![Banner {
                    path: self.e.path.clone(),
                    video: true,
                    d: 1.,
                    t: 2.,
                    pause: true,
                    blur: true,
                    x: 0.5,
                    y: 0.55,
                    w: 0.65,
                    aspect: 16. / 9.,
                    max: self.e.dur,
                    sound: self.e.has_audio,
                    anim: "Без анимации".into(),
                    out: "Без анимации".into(),
                    ..self.bn_next.clone()
                }];
                self.e.subs = vec![subs::Phrase {
                    translation: None,
                    speaker: 0,
                    t0: 1.,
                    t1: 4.,
                    text: "Проверка".into(),
                }];
                self.e.track_order.clear();
                self.e.layer = Some(Layer::Banner(0));
                self.tool_top_test(3);
                self.seek_preview(2.);
            }
            9 => self.e.track_order = vec![VideoTrack::Text(0), VideoTrack::Banner(0), VideoTrack::Subs],
            10 => self.select_text(1),
            11..=13 => {
                self.set_tracks_expanded(false);
                self.e.texts.truncate(1);
                self.e.blurs.clear();
                let t = &mut self.e.texts[0];
                t.text = if step == 12 {
                    "СверхдлиннаяНадписьБезПробелов1234567890".into()
                } else {
                    "Вторая надпись с длинным названием".into()
                };
                t.size = 180.;
                (t.x, t.y) = if step == 12 { (1., 0.) } else { (0.5, 0.5) };
                if step == 13 {
                    self.e.mode = "frame".into();
                    self.e.crop = None;
                }
                self.select_text(0);
            }
            _ => self.set_tracks_expanded(false),
        }
    }

    pub fn preset_test(&mut self) -> String {
        if let Err(err) = self.presets.put(self.e.to_preset("Вебка сверху")) {
            return format!("Шаблон не сохранён. {}", store::disk_hint(&err));
        }
        self.preset_pick = "Вебка сверху".into();
        let pr = self.presets.get("Вебка сверху").cloned().unwrap();
        self.e.mode = "fill".into();
        self.apply_preset_now(&pr)
    }

    pub fn seek_test(&mut self, t: f64) {
        self.seek_preview(t);
    }

    pub fn stop_export_test(&self) {
        self.eng.exports.cancel_all();
        if let Some(job) = &self.exporting {
            job.cancel();
        }
    }

    pub(crate) fn survey_test(&mut self, step: usize) {
        if step == 12 {
            self.player.seek(self.e.dur * 0.45);
            self.start_board();
            if let Some(b) = &mut self.board {
                b.split_here();
            }
            return;
        }
        if self.board.take().is_some() {
            self.resume_after_board();
        }
        self.director.choosing = step == 9;
        self.timeline_tools.open = match step {
            7 => Some(TimelineGroup::Audio),
            8 => Some(TimelineGroup::More),
            _ => None,
        };
        // Survey steps 7 and 8 exercise menu groups on the framing tab.
        self.set_tool(if step < CHAT_TOOL { step } else { 0 }, 0.);
        self.output_options = step == 10;
        if step == 11 {
            self.expand_tracks_test();
        }
    }

    pub(crate) fn test_output_options(&mut self) {
        self.output_options = true;
    }

    pub fn export_test(&mut self) {
        self.enqueue_export();
    }

    pub(crate) fn preview_test_state(&self) -> (bool, bool) {
        let frame = self.frame_tex.is_some() && self.frame_img.is_some();
        let pending = self.assets_pending() || self.player.pending_frame() || (self.player.playing && !frame);
        (frame && !pending, pending)
    }

    pub fn add_banner_test(&mut self) -> Option<String> {
        self.refresh_assets();
        if self.banner_files.is_empty() {
            return Some("баннеров в папке нет".into());
        }
        self.banner_pick = 0;
        self.bn_next.t = 1.0;
        self.bn_next.d = 1.5;
        self.bn_next.pause = true;
        let prev = std::mem::replace(&mut self.bn_prepare, true);
        self.add_banner();
        self.bn_prepare = prev;
        if self.previews.adding() {
            return Some("Загрузка баннера с остановкой начата.".into());
        }
        Some(format!(
            "баннеров: {}, остановки {:?}",
            self.e.banners.len(),
            self.e.pauses()
        ))
    }

    pub fn sub_drag_test(&mut self) -> String {
        let before = format!(
            "{:?}",
            self.e.subs.iter().map(|x| (x.t0, x.t1)).collect::<Vec<_>>()
        );
        self.drag_sub(1, 0, 2.6); // сдвиг второй фразы
        self.drag_sub(0, 2, 3.5); // растяжка первой упирается во вторую
        self.drag_sub(1, 1, 2.0); // начало второй не заходит на первую
        self.sub_sel = Some(1);
        format!(
            "фразы до {before} после {:?}",
            self.e.subs.iter().map(|x| (x.t0, x.t1)).collect::<Vec<_>>()
        )
    }

    /// Запускает просмотр с заданной громкостью (в проверке — 0, чтобы не шуметь).
    pub fn play_test(&mut self, volume: f32) {
        self.e.volume = volume;
        self.player.set_volume(volume);
        self.toggle_play();
    }

    pub fn clock_test(&self) -> String {
        format!(
            "{} источник {:.2} кадр {:.2} шкала {:.2} остановка под медиа {}",
            self.player.clock_name(),
            self.player.now_pos(),
            self.player.pos,
            self.timeline_position(),
            self.bn_hold.is_some()
        )
    }

    pub fn stop_test(&mut self) {
        if self.player.playing {
            self.toggle_play();
        }
        self.e.volume = 1.0;
        self.player.set_volume(1.0);
    }

    pub fn test_library(&mut self, open: bool) {
        self.tool = 3;
        self.library.open = open;
    }

    pub fn test_catalog(&mut self, tab: usize, query: &str) {
        self.test_library(true);
        self.library.test_search(&self.ctx, tab, query);
    }

    pub fn expand_tracks_test(&mut self) {
        self.set_tracks_expanded(true);
    }

    pub fn test_frame_option(&mut self, shape: FrameShape) {
        self.tool_top_test(0);
        if self.e.mode == "split" && !self.e.rects.is_empty() {
            self.e.active = 0;
            self.e.rects[0].shape = shape;
        } else {
            self.e.shape = shape;
        }
        self.make_blur();
    }

    pub fn test_shapes(&mut self, enable: bool) {
        if enable {
            self.tool_top_test(0);
            self.e.mode = "split".to_owned();
            self.e.default_rects();
            self.e.set_share(0, 35.0);
            self.e.rects[0].shape = FrameShape::Circle;
            self.e.rects[1].shape = FrameShape::Rounded;
            self.make_blur();
            self.commit_step();
        } else {
            self.undo_step();
        }
    }

    pub fn test_bleep(&mut self) {
        self.library.open = false;
        self.e.ranges.clear();
        let offset = if self.e.dur >= 600. { 570. } else { 0. };
        self.beep_sound = Sound::Low;
        self.test_set_beep_at(offset + 2.);
        self.beep_sound = Sound::Classic;
        self.test_set_beep_at(offset + 4.);
        if offset > 0. {
            self.timeline_zoom = 1.;
            self.zoom_timeline(self.e.dur / 11., offset + 4., Some(0.45));
        }
        self.expand_tracks_test();
    }

    fn test_set_beep_at(&mut self, time: f64) {
        self.seek_preview(time);
        self.add_beep();
    }

    /// Открывает инструмент: панель видна с самого верха.
    /// Открыть клип как в первый раз: без шаблона и без найденного раньше, чтобы сработал поиск вебки.
    pub fn cam_open_test(&mut self, c: &Clip) -> String {
        self.cam_cache.clear();
        self.presets.auto = None;
        self.e = Edit::default();
        self.clip = None;
        self.queue = vec![c.clone()];
        match self.load(c) {
            Ok(_) => format!("автопоиск: открыт «{}», вид {}", c.title, self.e.mode),
            Err(e) => e,
        }
    }

    pub fn cam_pending_test(&self) -> bool {
        self.cam_job.is_some()
    }

    pub fn cam_state_test(&self) -> String {
        format!(
            "автопоиск: вид {}, рамки {:?}",
            self.e.mode,
            self.e
                .rects
                .iter()
                .map(|r| (
                    r.name.clone(),
                    r.rect.map(|v| (v * 100.0).round() / 100.0),
                    r.weight.round()
                ))
                .collect::<Vec<_>>()
        )
    }

    pub fn look_test(&mut self) {
        self.e.look = edit::Look {
            bright: 12,
            contrast: 20,
            sat: 35,
            warm: 25,
            skin: true,
            skin_k: 60,
            sharp: true,
        };
    }

    pub fn tool_top_test(&mut self, tool: usize) {
        self.tool = tool;
        self.scroll_tools = false;
    }

    /// Открывает инструмент. У субтитров панель прокручена к списку фраз.
    /// Масштаба рабочей области больше нет: колонки сами делят окно, число оставлено ради прежнего вызова.
    /// Для проверки: вырезанный кусок, кусок без звука и аудио под клипом; what — что выбрать (0 — кусок, 1 — аудио).
    pub fn montage_test(&mut self, what: u8) {
        if self.e.ranges.is_empty() {
            self.e.ranges.push(edit::Range {
                t0: 3.0,
                t1: 4.5,
                cut: true,
                beep: 0.0,
                sound: Default::default(),
            });
            self.e.ranges.push(edit::Range {
                t0: 7.0,
                t1: 9.0,
                cut: false,
                beep: 0.0,
                sound: Default::default(),
            });
            let wav = std::env::temp_dir().join("fc_montage_test.wav");
            let _ = crate::ff::run(&[
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=330:duration=3",
                &wav.to_string_lossy(),
            ]);
            self.e.music = Some(edit::Music {
                path: wav.to_string_lossy().into(),
                vol: 0.5,
                at: 1.0,
                from: 0.0,
                dur: 3.0,
                repeat: false,
                length: None,
            });
        }
        self.time_sel = Some(if what == 0 {
            TimeSel::Range(0)
        } else {
            TimeSel::Music
        });
    }

    pub fn tool_test(&mut self, tool: usize, _scale: f32) {
        self.tool = tool;
        self.scroll_tools = tool == 2;
    }
}

#[cfg(debug_assertions)]
impl EditorUi {
    pub(crate) fn test_translation_setup(&mut self){
        self.tool_top_test(2);
        self.e.subs=["Доброе утро!", "Не открывай дверь 17.", "Осталось две минуты."].into_iter().enumerate()
            .map(|(i,s)|subs::Phrase{translation:None,speaker:0,t0:i as f64*2.,t1:i as f64*2.+1.9,text:s.into()}).collect();
        self.sub_lang=0;
        self.sub_sel=Some(0);
        self.seek_test(1.0);
        self.commit_step();
    }
    pub(crate) fn test_done_checking_translator(&self) -> bool {
        !self.translation.probe.running()
    }
    pub(crate) fn test_bilingual_mode(&mut self){
        self.translation.target=1;
        self.translation.mode=edit::CaptionMode::Both;
    }
    pub(crate) fn test_translation_status(&self)->String{
        let count=self.e.subs.iter().filter(|cue|self.e.current_translation(cue).is_some()).count();
        let visible=self.e.subs.first().map(|p|self.e.visible_caption(p).replace('\n'," / ")).unwrap_or_default();
        format!("translation dialog={} language={} mode={:?} count={count} text={visible:?} error={:?}",self.translation.open,self.e.caption_language,self.e.caption_mode,self.translation.note)
    }
    pub(crate) fn test_translation_result(&mut self,original:bool){
        if self.e.caption_language.is_empty() { return; }
        self.translation.editing_translation=!original;
        self.set_caption_mode(if original{edit::CaptionMode::Original}else{edit::CaptionMode::Translated});
    }
}
