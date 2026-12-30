use super::*;
use follow::{Focus, Lost, Pace};
use portrait::Background;

impl EditorUi {
    pub(in crate::editor_ui) fn camera_studio(&mut self, ui: &mut Ui, p: &Pal) {
        let split = self.e.mode == "split";
        let slot = if split { self.e.active } else { 0 };
        if split && slot >= self.e.rects.len() {
            return;
        }
        let camera = !split || self.e.rects[slot].name.starts_with("Камера");
        ui.push_id(("studio-frame", slot), |ui| {
            self.animate_controls(ui, p, Target::Frame(slot));
            let tracked = self.e.studio.follows.iter().any(|t| t.slot == slot);
            if self.reveal_favorite(ui, Favorite::Follow) {
                self.studio.open_follow = true;
            }
            if disclosure(
                ui,
                p,
                crate::t("Автокадрирование"),
                &mut self.studio.open_follow,
                tracked,
            ) {
                ui.push_id("follow", |ui| self.follow_controls(ui, p, slot));
            }
            let removed = self.e.studio.cutouts.iter().any(|t| t.slot == slot);
            if (camera || removed)
                && disclosure(
                    ui,
                    p,
                    crate::t("Удалить фон"),
                    &mut self.studio.open_portrait,
                    removed,
                )
            {
                ui.push_id("portrait", |ui| self.portrait_controls(ui, p, slot));
            }
        });
    }

    fn follow_controls(&mut self, ui: &mut Ui, p: &Pal, slot: usize) {
        self.favorite_detail(ui, Favorite::Follow);
        self.first_tip(ui, p, "follow", crate::t("Остановись на чётком кадре, нажми «Найти людей» и выбери, кого оставить в кадре."));
        let at = self.player.now_pos();
        let s = &mut self.studio.settings;
        let mode = combo(
            ui,
            p,
            crate::t("В кадре"),
            &mut s.focus,
            &[
                (Focus::Face, crate::t("Лицо")),
                (Focus::Torso, crate::t("По пояс")),
                (Focus::Body, crate::t("В полный рост")),
            ],
        );
        let region = w::check(ui, p, &mut s.restrict, "Искать только в рамке").changed();
        if mode || region {
            self.studio.current = None;
            self.studio.candidate_tex = None;
        }
        let (from, to) = self.scope(ui, p, Task::Follow);
        let found = self
            .studio
            .current
            .as_ref()
            .filter(|c| {
                c.slot == slot && c.focus == self.studio.settings.focus && c.at >= from && c.at < to
            })
            .cloned();
        if let Some(c) = &found {
            self.show_candidates(ui, p, c);
            let s = &mut self.studio.settings;
            combo(
                ui,
                p,
                crate::t("Движение"),
                &mut s.pace,
                &[
                    (Pace::Slow, crate::t("Плавное")),
                    (Pace::Normal, crate::t("Обычное")),
                    (Pace::Fast, crate::t("Быстрое")),
                ],
            );
            w::check(ui, p, &mut s.automatic, "Масштаб автоматически");
            if !s.automatic {
                number(ui, p, crate::t("Масштаб"), &mut s.zoom, 25., 500., 1., " %");
            }
            number(ui, p, crate::t("Сдвиг X"), &mut s.x, -100., 100., 1., " %");
            number(ui, p, crate::t("Сдвиг Y"), &mut s.y, -100., 100., 1., " %");
            number(
                ui,
                p,
                crate::t("Чувствительность"),
                &mut s.sensitivity,
                0.,
                100.,
                1.,
                " %",
            );
            number(ui, p, crate::t("Мёртвая зона"), &mut s.dead, 0., 45., 1., " %");
            combo(
                ui,
                p,
                crate::t("При потере"),
                &mut s.lost,
                &[
                    (Lost::Hold, crate::t("Замереть")),
                    (Lost::Return, crate::t("Вернуться с задержкой")),
                    (Lost::Reset, crate::t("Вернуться сразу")),
                ],
            );
        }
        if self.studio.settings.focus != Focus::Face {
            model_note(ui, p, Model::Person);
        }
        let ready = self.studio_progress(ui, p, Task::Follow, true);
        let in_range = at >= from && at < to;
        if !in_range && found.is_none()
            && w::button(ui, p, "К началу отрезка", Kind::Soft).clicked() {
            self.seek_preview(from);
            }
        ui.horizontal_wrapped(|ui| {
            let title = if found.is_none() {
                crate::t("Найти людей")
            } else {
                crate::t("Новый кадр")
            };
            if btn_if(
                ui,
                p,
                title,
                if found.is_none() {
                    Kind::Accent
                } else {
                    Kind::Soft
                },
                ready && in_range,
            )
            .clicked()
            {
                let settings = self.studio.settings.clone();
                self.studio_start(Task::Follow, true, move |e, work| {
                    follow::candidates(e, slot, at, &settings, work).map(Outcome::People)
                });
            }
            if let Some(c) = found
                && btn_if(ui, p, crate::t("Кадрировать"), Kind::Accent, ready).clicked()
            {
                let i = self.studio.candidate;
                let settings = self.studio.settings.clone();
                self.studio_start(Task::Follow, true, move |e, work| {
                    follow::analyze(e, &c, i, from, to, &settings, work).map(Outcome::Motion)
                });
            }
        });
        if self.e.studio.follows.iter().any(|track| track.slot == slot) {
            let hit = self
                .e
                .studio
                .follows
                .iter()
                .rposition(|t| t.slot == slot && at >= t.from && at < t.to);
            w::wrap(
                ui,
                p,
                crate::t("Для поправки задай рамку на исходнике и запомни её на текущем кадре."),
                w::T_HINT,
                true,
            );
            ui.horizontal_wrapped(|ui| {
                if btn_if(ui, p, crate::t("Запомнить рамку"), Kind::Soft, hit.is_some()).clicked()
                    && let Some(i) = hit
                {
                    let crop = match self.e.mode.as_str() {
                        "split" => self.e.rects[slot].rect,
                        "fill" => self.e.fill_rect(),
                        _ => self.e.crop.unwrap_or(effects::WHOLE),
                    };
                    self.e.studio.follows[i].correct(at, crop);
                    self.studio.preview.invalidate();
                }
                if let Some(i) = hit
                    && w::button(ui, p, "Убрать отрезок", Kind::Ghost).clicked()
                {
                    self.e.studio.follows.remove(i);
                }
                if w::button(ui, p, "Сбросить автокадрирование", Kind::Ghost).clicked() {
                    self.e.studio.follows.retain(|t| t.slot != slot);
                    self.studio.current = None;
                    self.studio.candidate_tex = None;
                }
            });
        }
        w::line(ui, p);
    }

    fn show_candidates(&mut self, ui: &mut Ui, p: &Pal, c: &follow::Candidates) {
        let (cw, ch, rgb) = &c.frame;
        let tex = self.studio.candidate_tex.get_or_insert_with(|| {
            ui.ctx().load_texture(
                "follow-candidates",
                ColorImage::from_rgb([*cw, *ch], rgb),
                TextureOptions::LINEAR,
            )
        });
        let aspect = *cw as f32 / *ch as f32;
        let width = ui.available_width().min(230. * aspect).max(1.);
        let (r, resp) = ui.allocate_exact_size(vec2(width, width / aspect), Sense::click());
        let painter = ui.painter_at(r);
        painter.image(
            tex.id(),
            r,
            Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
            Color32::WHITE,
        );
        let candidate = &mut self.studio.candidate;
        let pos = |x: f64, y: f64| r.min + vec2(x as f32 * r.width(), y as f32 * r.height());
        for (i, b) in c.boxes.iter().enumerate() {
            let bounds = Rect::from_min_max(pos(b[0], b[1]), pos(b[2], b[3]));
            let over = resp
                .hover_pos()
                .is_some_and(|p| bounds.expand(2.).contains(p));
            if resp.clicked()
                && resp
                    .interact_pointer_pos()
                    .is_some_and(|p| bounds.expand(2.).contains(p))
            {
                *candidate = i;
            }
            let color = if *candidate == i || over {
                p.accent
            } else {
                Color32::WHITE
            };
            painter.rect_stroke(bounds, 2., Stroke::new(1.7, color), StrokeKind::Inside);
            let center = (bounds.min + vec2(8., 8.)).min((r.max - vec2(9., 9.)).max(r.min));
            painter.circle_filled(center, 9., Color32::from_black_alpha(185));
            painter.text(
                center,
                Align2::CENTER_CENTER,
                (i + 1).to_string(),
                w::fb(11.),
                color,
            );
        }
        ui.horizontal_wrapped(|ui| {
            w::label(ui, p, crate::tf!("Человек · {}", t_fmt(c.at)), w::T_HINT, true);
            for i in 0..c.boxes.len() {
                if w::button(
                    ui,
                    p,
                    &(i + 1).to_string(),
                    if i == *candidate {
                        Kind::Accent
                    } else {
                        Kind::Soft
                    },
                )
                .clicked()
                {
                    *candidate = i;
                }
            }
        });
    }

    fn portrait_controls(&mut self, ui: &mut Ui, p: &Pal, slot: usize) {
        self.first_tip(ui, p, "portrait", crate::t("Выбери фон и задай границы отрезка. После обработки проверь края силуэта в движении."));
        let at = self.player.now_pos();
        let hit = self
            .e
            .studio
            .cutouts
            .iter()
            .rposition(|c| c.active(slot, at));
        if let Some(i) = hit {
            let c = &self.e.studio.cutouts[i];
            w::label(
                ui,
                p,
                crate::tf!("Маска · {} – {}", t_fmt(c.from), t_fmt(c.to)),
                w::T_HINT,
                true,
            );
            if w::button(ui, p, "Настройки этой маски", Kind::Soft).clicked() {
                self.studio.portrait = c.options.clone();
                self.studio.scope[Task::Portrait as usize] = Scope {
                    mode: 2,
                    custom: Some((c.from, c.to)),
                };
            }
        }
        let o = &mut self.studio.portrait;
        if combo(
            ui,
            p,
            crate::t("Фон"),
            &mut o.bg,
            &[
                (Background::Transparent, crate::t("Прозрачный")),
                (Background::Blur, crate::t("Размытый")),
                (Background::Color, crate::t("Цвет")),
                (Background::Image, crate::t("Изображение")),
                (Background::Video, crate::t("Видео")),
            ],
        ) {
            o.file.clear();
        }
        if o.bg == Background::Transparent {
            w::wrap(
                ui,
                p,
                crate::t("Человек останется поверх игры. Положение и размер меняются на превью результата."),
                w::T_HINT,
                true,
            );
        }
        if o.bg == Background::Color {
            swatch(ui, p, "Цвет фона", &mut o.color);
        }
        if o.file_bg() {
            let (title, ext) = if o.bg == Background::Video {
                (crate::t("Видео"), edit::VID_EXT)
            } else {
                (crate::t("Изображение"), edit::IMG_EXT)
            };
            if w::button(ui, p, "Выбрать файл фона", Kind::Soft).clicked()
                && let Some(file) = rfd::FileDialog::new().add_filter(title, ext).pick_file()
            {
                o.file = file.to_string_lossy().into_owned();
            }
            if let Some(name) = Path::new(&o.file).file_name() {
                w::wrap(ui, p, name.to_string_lossy(), w::T_HINT, true);
            }
        }
        combo(
            ui,
            p,
            crate::t("Качество"),
            &mut o.quality,
            &[
                (0, crate::t("Черновое · 15 к/с")),
                (1, crate::t("Обычное · 24 к/с")),
                (2, crate::t("Высокое · 30 к/с")),
            ],
        );
        knob(ui, p, crate::t("Мягкость краёв"), &mut o.softness, 0., 7., 0.1, "");
        knob(ui, p, crate::t("Сглаживание"), &mut o.temporal, 0., 95., 1., " %");
        knob(
            ui,
            p,
            crate::t("Чувствительность"),
            &mut o.threshold,
            0.,
            100.,
            1.,
            " %",
        );
        knob(ui, p, crate::t("Тень"), &mut o.shadow, 0., 100., 1., " %");
        knob(ui, p, crate::t("Обводка"), &mut o.outline, 0., 14., 0.5, "");
        if o.outline > 0. {
            swatch(ui, p, "Цвет линии", &mut o.stroke);
        }
        knob(ui, p, crate::t("Отступ"), &mut o.padding, 0., 40., 1., " %");
        let valid = !o.file_bg() || !o.file.is_empty();
        let (from, to) = self.scope(ui, p, Task::Portrait);
        model_note(ui, p, Model::Portrait);
        let ready = self.studio_progress(ui, p, Task::Portrait, true);
        ui.horizontal_wrapped(|ui| {
            if btn_if(ui, p, crate::t("Обработать фон"), Kind::Accent, ready && valid).clicked()
            {
                let options = self.studio.portrait.clone();
                self.studio_start(Task::Portrait, true, move |e, work| {
                    portrait::remove(e, slot, from, to, &options, work).map(Outcome::Cutout)
                });
            }
            if let Some(i) = hit
                && w::button(ui, p, "Убрать маску", Kind::Ghost).clicked()
            {
                self.e.studio.cutouts.remove(i);
            }
            if self.e.studio.cutouts.iter().any(|c| c.slot == slot)
                && w::button(ui, p, "Вернуть фон везде", Kind::Ghost).clicked()
            {
                self.e.studio.cutouts.retain(|c| c.slot != slot);
            }
        });
        w::line(ui, p);
    }
}
fn swatch(ui: &mut Ui, p: &Pal, title: &str, color: &mut [u8; 3]) {
    ui.horizontal_wrapped(|ui| {
        let label = w::label(ui, p, title, w::T_HINT, true);
        ui.color_edit_button_srgb(color).labelled_by(label.id);
    });
}
