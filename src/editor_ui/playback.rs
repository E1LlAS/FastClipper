//! Отрисовка нового кадра, воспроизведение и синхронизация пауз.
use super::*;

impl EditorUi {
    pub(super) fn pull_frame(&mut self) {
        self.banner_hold();
        self.media_tick();
        let mut fresh = self.player.poll().inspect(|f| {
            self.frame_raw = Some((f.w, f.h, f.rgb.clone()));
        });
        // на паузе передвинули ползунок цвета или кожи: тот же кадр заново
        let now_look = (self.e.look.clone(), self.e.skin_rect());
        if fresh.is_none() && now_look != self.look_seen
            && let Some((w, h, rgb)) = self.frame_raw.clone() {
            fresh = Some(crate::player::Frame {
                generation: 0,
                pos: 0.0,
                w,
                h,
                rgb,
            });
            }
        self.look_seen = now_look;
        if let Some(mut f) = fresh {
            // цвет и кожа видны сразу: кадр правится до того, как попасть на экран
            if self.e.look.color_on() || (self.e.look.skin && self.e.look.skin_k > 0) {
                let r = self.e.skin_rect();
                self.e.look.apply_rgb(f.w, f.h, &mut f.rgb, Some(r));
            }
            let ci = ColorImage::from_rgb([f.w, f.h], &f.rgb);
            match &mut self.frame_tex {
                Some(t) if t.size() == [f.w, f.h] => t.set(ci, TextureOptions::LINEAR),
                _ => self.frame_tex = Some(self.ctx.load_texture("frame", ci, TextureOptions::LINEAR)),
            }
            self.frame_img = Some((f.w, f.h, f.rgb));
            self.studio.preview.invalidate();
            self.blur_preview.invalidate();
            for backdrop in &mut self.frame_blurs {
                backdrop.invalidate();
            }
        }
        if self.player.ended {
            self.player.ended = false;
            self.seek_preview(self.e.a);
        }
        // СДВГ-видео идёт по часам клипа: раньше здесь стоял один неподвижный кадр футажа
        if !self.e.has_sdvg() || self.e.stock.is_none() {
            self.stock_play.reset();
        } else {
            if let Some(path) = self.e.stock.clone()
                && let Some(duration) = self.previews.duration(&path)
            {
                let t = (self.player.now_pos() - self.e.a).max(0.0);
                if let Some(f) = self.stock_play.update(
                    &path,
                    self.e.stock_size,
                    duration,
                    t,
                    self.e.span() - t,
                    self.player.playing,
                    self.e.speed,
                ) {
                    let ci = ColorImage::from_rgb([f.w, f.h], &f.rgb);
                    match &mut self.stock_tex {
                        Some(tx) if tx.size() == [f.w, f.h] => tx.set(ci, TextureOptions::LINEAR),
                        _ => {
                            self.stock_tex = Some(self.ctx.load_texture("stock", ci, TextureOptions::LINEAR))
                        }
                    }
                    self.stock_img = Some((f.w, f.h, f.rgb));
                    self.studio.preview.invalidate();
                    self.blur_preview.invalidate();
                }
                if self.stock_play.waiting() {
                    self.ctx
                        .request_repaint_after(std::time::Duration::from_millis(40));
                }
            }
        }
    }

    /// Размытая копия кадра нужна для «С фоном», свободных рамок и баннеров с размытием фона.
    pub(super) fn need_blur(&self) -> bool {
        (self.e.edges.blurred() && self.e.has_edge_background())
            || self.e.banners.iter().any(|b| b.pause && b.blur)
    }

    pub(super) fn make_blur(&mut self) {
        self.blur_preview.invalidate();
        for backdrop in &mut self.frame_blurs {
            backdrop.invalidate();
        }
    }

    /// Идёт ли просмотр: сам ролик или остановка под баннер посреди просмотра.
    pub(super) fn watching(&self) -> bool {
        self.player.playing || self.bn_hold.is_some_and(|hold| hold.running_since.is_some())
    }

    pub(super) fn set_preview_speed(&mut self, speed: f64) {
        let speed = edit::bounded_speed(speed);
        if let Some(hold) = &mut self.bn_hold {
            hold.elapsed = hold.time(self.e.speed);
            if hold.running_since.is_some() {
                hold.running_since = Some(std::time::Instant::now());
            }
        }
        self.e.speed = speed;
        self.player.set_speed(speed);
        self.music_audio = None;
    }

    /// Остановки под баннеры в просмотре, как в сохранённом клипе: дошли до баннера — ролик замер,
    /// баннер отыграл своё время, ролик пошёл дальше.
    fn banner_hold(&mut self) {
        let rel = self.player.now_pos() - self.e.a;
        if let Some(hold) = self.bn_hold {
            let i = hold.index;
            let bn = self.e.banners.get(i).filter(|b| b.pause).cloned();
            // баннер убрали, остановку сняли или человек сам перемотал или запустил ролик: остановки больше нет
            let Some(bn) = bn.filter(|b| !self.player.playing && (rel - b.t).abs() < 0.05) else {
                self.bn_hold = None;
                self.bn_prev = rel;
                return;
            };
            if hold.running_since.is_none() {
                return;
            }
            if hold.time(self.e.speed) >= bn.d {
                // следующий баннер с остановкой в том же месте идёт сразу за этим
                let next = (i + 1..self.e.banners.len())
                    .find(|&j| self.e.banners[j].pause && (self.e.banners[j].t - bn.t).abs() < 1e-6);
                self.bn_hold = next.map(BannerHold::new);
                if next.is_none() {
                    let at = self.e.a + bn.t;
                    self.bn_prev = bn.t + 0.00001;
                    self.last_hold_end = Some(at);
                    self.player.play(at, self.e.b);
                }
            }
            self.ctx.request_repaint();
            return;
        }
        if !self.player.playing {
            // чуть раньше места: просмотр, начатый прямо с баннера, тоже на нём встанет
            self.bn_prev = rel - 0.001;
            return;
        }
        let span = self.e.b - self.e.a;
        let hit = (0..self.e.banners.len())
            .filter(|&i| {
                let b = &self.e.banners[i];
                b.pause && b.t < span && !self.e.cut_inside(b.t) && self.bn_prev < b.t && b.t <= rel
            })
            .min_by(|&a, &b| self.e.banners[a].t.total_cmp(&self.e.banners[b].t));
        // только вперёд: после остановки ролик стартует с места баннера, и из-за округления оно бывает на
        // волосок раньше — без этого остановка срабатывала снова и снова. Перемотка назад идёт через паузу.
        self.bn_prev = self.bn_prev.max(rel);
        if let Some(i) = hit {
            let at = self.e.a + self.e.banners[i].t;
            self.player.stop();
            self.player.seek(at);
            self.bn_hold = Some(BannerHold::new(i));
            self.bn_prev = self.e.banners[i].t;
            self.ctx.request_repaint();
        }
    }

    pub(super) fn sync_studio_sound(&mut self) {
        let mix = self.e.studio.mix.as_ref().filter(|m| m.applies(&self.e));
        if self.player.studio_mix.as_ref() != mix {
            self.player.studio_mix = mix.cloned();
            if self.player.playing {
                self.player.play(self.player.now_pos(), self.e.b);
            }
        }
        self.player.set_volume(self.e.preview_gain(self.player.now_pos()));
    }

    pub(super) fn toggle_play(&mut self) {
        self.audio_ab = None;
        censor::stop_audition();
        self.audition_end = None;
        if let Some(hold) = &mut self.bn_hold {
            if hold.running_since.is_some() {
                hold.elapsed = hold.time(self.e.speed);
                hold.running_since = None;
            } else {
                hold.running_since = Some(std::time::Instant::now());
            }
            return;
        }
        if self.player.playing {
            let pos = self.player.now_pos();
            self.player.stop();
            self.player.seek(pos);
            return;
        }
        let mut from = self.player.now_pos();
        if from < self.e.a || from >= self.e.b - 0.2 {
            from = self.e.a;
            self.last_hold_end = None;
        }
        // отсчёт для остановок под баннер — от места, с которого реально пошёл просмотр: он может начаться
        // раньше места паузы (стояли в конце клипа, нажали «Смотреть» или «Показать»)
        let just_finished_hold = self.last_hold_end.is_some_and(|at| (at - from).abs() < 0.00001);
        self.bn_prev = from - self.e.a + if just_finished_hold { 0.00001 } else { -0.001 };
        self.sync_studio_sound();
        self.player.sound_edits(self.e.a, &self.e.ranges);
        self.player.play(from, self.e.b);
    }

    pub(super) fn seek_preview(&mut self, pos: f64) {
        self.audio_ab = None;
        self.audition_end = None;
        self.bn_hold = None;
        self.last_hold_end = None;
        self.player.seek(pos);
        self.sync_scene(pos);
    }

    pub(super) fn first_frame_status(&self, painter: &egui::Painter, rect: Rect) {
        let text = if self.player.pending_frame() || self.player.playing {
            crate::t("Читаю кадр…")
        } else if rect.width() > 300.0 {
            crate::t("Нет кадра. Выбери момент на шкале.")
        } else {
            crate::t("Нет кадра")
        };
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            w::f(w::T_HINT),
            Color32::LIGHT_GRAY,
        );
    }
}
