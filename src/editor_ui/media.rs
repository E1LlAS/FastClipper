//! Наложения, анимация и настройка звуковых сигналов.
use super::*;

impl EditorUi {
    pub(super) fn sel_banner(&self) -> Option<usize> {
        match self.e.layer {
            Some(Layer::Banner(i)) if i < self.e.banners.len() => Some(i),
            _ => None,
        }
    }

    pub(super) fn tool_banner(&mut self, ui: &mut Ui, p: &Pal) {
        self.asset_progress(ui, p);
        ui.horizontal_wrapped(|ui| {
            if !self.banner_files.is_empty() {
                let cw = (ui.available_width() - w::button_width(ui, "Добавить в клип") - ui.spacing().item_spacing.x - 16.0).clamp(120.0, 240.0);
                egui::ComboBox::from_id_salt("bfile").selected_text(self.banner_files.get(self.banner_pick).map(|name| media_label(Path::new(name),true)).unwrap_or_default())
                    .width(cw).truncate().show_combo(ui, |ui| {
                        for (i, n) in self.banner_files.iter().enumerate() {
                            ui.fc_value(&mut self.banner_pick, i, media_label(Path::new(n),true)).on_hover_text(n);
                        }
                    }).response.on_hover_text(crate::t("Файлы из папки «баннеры»"));
                if w::button(ui, p, "Добавить в клип", Kind::Accent).on_hover_text(crate::t("Поставить выбранный файл в клип")).clicked() {
                    self.add_banner();
                }
            }
            if w::button_dim(ui, p, if self.library.busy() { "Добавляю…" } else { "Файл…" },
                Kind::Accent, !self.library.busy(), false)
                .on_hover_text(crate::t("Выбрать картинку, GIF или видео на компьютере")).clicked() && !self.library.busy()
            {
                self.pick_picture();
            }
            if w::button(ui, p, "Библиотека…", Kind::Soft).on_hover_text(crate::t("GIF, эмодзи Twitch и стикеры Telegram")).clicked() {
                self.library.open = true;
            }
            let folder_hint = if self.banner_files.is_empty() {
                crate::t("Открыть папку «баннеры». В ней пока нет файлов. Медиа из библиотеки и с компьютера можно добавлять напрямую.")
            } else { crate::t("Открыть папку «баннеры»") };
            if w::button_compact(ui, p, "Открыть папку", Kind::Soft, true).on_hover_text(folder_hint).clicked() {
                crate::app::open_path(&folder(&self.store, "баннеры").to_string_lossy());
            }
        });
        let span = (self.e.span() - 0.1).max(0.0);
        // Если в клипе уже есть баннеры, а ни один не выделен, настройки относятся к последнему добавленному,
        // и он сам выделяется. Раньше они молча уходили в заготовку «для следующего баннера»: человек ставил
        // галочку «останавливать видео», а на уже добавленный баннер она не действовала.
        if self.sel_banner().is_none() && !self.e.banners.is_empty() {
            self.e.layer = Some(Layer::Banner(self.e.banners.len() - 1));
        }
        let idx = self.sel_banner();
        if let Some(i) = idx {
            self.animate_controls(ui, p, edit::studio::keys::Target::Banner(i));
        }
        let whose = match idx {
            Some(i) if self.e.banners.len() > 1 => crate::tf!("Настройки медиа «{}». Другое выбирается кликом по нему на клипе или на шкале.", media_label(Path::new(&self.e.banners[i].path),true)),
            Some(i) => crate::tf!("В клипе · {}", media_label(Path::new(&self.e.banners[i].path),true)),
            None => crate::t("Добавь фото, GIF или видео. Слой появится на шкале у красной линии. Выбери его, чтобы изменить размер, время или убрать фон.").to_string(),
        };
        w::wrap(ui, p, whose, w::T_HINT, true);
        if idx.is_none() {
            w::check(ui, p, &mut self.bn_prepare, "Настроить до добавления");
            if !self.bn_prepare {
                return;
            }
        }
        let mut bn = idx
            .map(|i| self.e.banners[i].clone())
            .unwrap_or(self.bn_next.clone());
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            w::form_label(ui, p, "Размер", 61., true);
            let mut v = bn.w * 100.0;
            if w::stepper(ui, p, &mut v, 5.0, 5.0, 100.0, 0, " %") {
                bn.w = v / 100.0;
                changed = true;
            }
            let mut s = (bn.w * 100.0) as f32;
            tools::fit_plain_slider(ui);
            if crate::w::number(ui, egui::Slider::new(&mut s, 5.0..=100.0).show_value(false)).changed() {
                bn.w = s as f64 / 100.0;
                changed = true;
            }
        });
        let before = bn.chroma;
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Фон", TOOL_LABEL, true);
            let kind = if bn.chroma.is_some() {
                Kind::Accent
            } else {
                Kind::Soft
            };
            if w::button(ui, p, "Хромакей", kind)
                .on_hover_text(crate::t("Убрать однотонный фон. Нажми ещё раз, чтобы вернуть фон."))
                .clicked()
            {
                self.picking_bg = None;
                bn.chroma = if bn.chroma.is_some() {
                    None
                } else {
                    Some(Default::default())
                };
            }
            if let Some(key) = &mut bn.chroma {
                ui.color_edit_button_srgb(&mut key.color)
                    .on_hover_text(crate::t("Цвет фона, который нужно убрать"));
            }
        });
        if let Some(key) = &mut bn.chroma {
            for (label, value, min) in [
                (crate::t("Допуск"), &mut key.tolerance, 1),
                (crate::t("Мягкость"), &mut key.softness, 0),
            ] {
                ui.horizontal(|ui| {
                    w::form_label(ui, p, label, TOOL_LABEL, true);
                    tools::fit_value_slider(ui, 0.);
                    crate::w::number(ui, egui::Slider::new(value, min..=100).suffix(" %"));
                });
            }
        }
        changed |= bn.chroma != before;
        if let Some(i) = idx {
            let picking = self.picking_bg == Some(i);
            ui.horizontal(|ui| {
                ui.add_space(TOOL_LABEL);
                let label = if picking {
                    crate::t("Отмена · Esc")
                } else {
                    crate::t("Пипетка")
                };
                if w::button(ui, p, label, Kind::Soft)
                    .on_hover_text(crate::t("Выбрать цвет на самом баннере и убрать его"))
                    .clicked()
                {
                    if picking {
                        self.picking_bg = None;
                    } else if bn.t >= self.e.span() || self.e.cut_inside(bn.t) {
                        self.say(crate::t("Перемести медиа на видимую часть клипа."));
                    } else {
                        if self.watching() {
                            self.toggle_play();
                        }
                        let start = self.e.a + bn.t + self.e.shift(i);
                        if !(start..start + bn.d).contains(&self.timeline_position()) {
                            self.seek_timeline(start, self.e.a + bn.t, true);
                            self.scrub = None;
                        }
                        self.tracks_preview = 1;
                        if self.large_preview == Some(0) {
                            self.preview_mode(Some(1));
                        }
                        self.picking_bg = Some(i);
                    }
                }
            });
            if self.picking_bg == Some(i) {
                w::wrap(
                    ui,
                    p,
                    crate::t("Нажми на цвет фона баннера в окне «Что получится»."),
                    w::T_HINT,
                    true,
                );
            }
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            if ui.available_width() < 318.0 && span >= 3600.0 {
                w::form_label(ui, p, "С", 30.0, true);
            } else {
                w::form_label(ui, p, "Начало", 61., true);
            }
            if w::stepper(ui, p, &mut bn.t, 0.1, 0.0, span, 2, crate::t(" с")) {
                changed = true;
            }
            let compact = ui.available_width() < w::button_width(ui, "Здесь");
            if w::button_compact(ui, p, "Здесь", Kind::Soft, compact)
                .on_hover_text(crate::t("Медиа появится там, где сейчас стоит просмотр"))
                .clicked()
            {
                bn.t = Timing::new(self.player.now_pos() - self.e.a, self.e.span()).at;
                changed = true;
            }
        });
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Длина", 61., true);
            if w::stepper(ui, p, &mut bn.d, 0.1, 0.1, bn.max.max(0.1), 2, crate::t(" с")) {
                changed = true;
            }
        });
        ui.horizontal(|ui| {
            ui.add_space(61.);
            let duration = if idx.is_none() {
                crate::t("Видео добавится целиком.").into()
            } else if bn.video {
                crate::tf!("Длина видео {}", w::time_label(bn.max, 1))
            } else {
                crate::t("Картинку можно показать до 60 с.").into()
            };
            w::wrap(ui, p, duration, w::T_HINT, true);
        });
        ui.horizontal_wrapped(|ui| {
            w::form_label(ui, p, "Анимация", TOOL_LABEL, true);
            let room = ui.available_rect_before_wrap().width();
            let preview = w::button_width(ui, "Показать") + ui.spacing().item_spacing.x;
            let combo = if idx.is_some() && room >= preview + 132. { room - preview } else { room };
            egui::ComboBox::from_id_salt("banim")
                .selected_text(crate::t(&bn.anim))
                .width(combo)
                .truncate()
                .show_combo(ui, |ui| {
                    for a in edit::BANNER_ANIMS {
                        if ui.fc_choice(bn.anim == *a, crate::t(a)).clicked() && bn.anim != *a {
                            bn.anim = a.to_string();
                            changed = true;
                        }
                    }
                });
            if let Some(i) = idx
                && w::button(ui, p, "Показать", Kind::Soft)
                .on_hover_text(crate::t("Проиграть клип с момента появления медиа"))
                .clicked()
                {
                let t = self.e.a + (self.e.banners[i].t - 0.3).max(0.0);
                self.seek_preview(t);
                if !self.player.playing {
                    self.toggle_play();
                }
                }
        });
        ui.horizontal(|ui| {
            w::form_label(ui, p, "Уход", TOOL_LABEL, true);
            egui::ComboBox::from_id_salt("bout")
                .selected_text(crate::t(&bn.out))
                .width(ui.available_width())
                .truncate()
                .show_combo(ui, |ui| {
                    for a in edit::BANNER_OUTS {
                        if ui.fc_choice(bn.out == *a, crate::t(a)).clicked() && bn.out != *a {
                            bn.out = a.to_string();
                            changed = true;
                        }
                    }
                })
                .response
                .on_hover_text(crate::t("Как медиа уходит в конце"));
        });
        if idx.is_none() || bn.video {
            ui.horizontal_wrapped(|ui| {
                w::form_label(ui, p, "Звук", 61., true);
                if idx.is_some() && !bn.sound {
                    w::label(ui, p, crate::t("в этом ролике нет звука"), w::T_HINT, true);
                } else {
                    let mut v = (bn.vol * 100.0).round() as f64;
                    if w::stepper(ui, p, &mut v, 10.0, 0.0, 200.0, 0, " %") {
                        bn.vol = (v / 100.0) as f32;
                        changed = true;
                    }
                    let mut sl = bn.vol * 100.0;
                    tools::fit_plain_slider(ui);
                    if crate::w::number(ui, egui::Slider::new(&mut sl, 0.0..=200.0).show_value(false))
                        .changed()
                    {
                        bn.vol = (sl / 5.0).round() * 5.0 / 100.0;
                        changed = true;
                    }
                }
            });
        }
        if w::check(ui, p, &mut bn.pause, "Останавливать видео, пока идёт медиа")
            .on_hover_text(crate::t("Клип замирает на этом кадре, пока идёт медиа, и становится длиннее на его время"))
            .changed()
        {
            changed = true;
        }
        if bn.pause {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                if w::check(ui, p, &mut bn.blur, "Размывать фон").changed() {
                    changed = true;
                }
                tracks::blur_hint(ui, p);
            });
        }
        ui.horizontal_wrapped(|ui| {
            if w::button(ui, p, "По центру", Kind::Soft)
                .on_hover_text(crate::t("Поставить медиа посередине по ширине"))
                .clicked()
            {
                bn.x = 0.5;
                changed = true;
            }
            if btn_if(ui, p, "Удалить", Kind::Ghost, idx.is_some())
                .on_hover_text(crate::t("Убрать выбранное медиа из клипа: клавиша Delete"))
                .clicked()
            {
                match idx {
                    Some(i) => {
                        self.remove_track(VideoTrack::Banner(i));
                        self.e.banners.remove(i);
                        self.e.layer = None;
                        changed = false;
                    }
                    None => self.say(crate::t("Сначала кликни по медиа на клипе.")),
                }
            }
        });
        if changed {
            let blur_now = bn.pause && bn.blur;
            match idx {
                Some(i) if i < self.e.banners.len() => {
                    // следующий баннер унаследует эти же настройки
                    self.bn_next = bn.clone();
                    self.bn_next.chroma = None;
                    self.e.banners[i] = bn;
                }
                None => self.bn_next = bn,
                _ => {}
            }
            if blur_now {
                self.make_blur();
            }
        }
        hint_help(
            ui,
            p,
            crate::t("Медиа двигается мышью на окне «Что получится», за уголок меняется размер."),
            crate::t("«Добавить файл…» ставит картинку или видео в клип. Полоску медиа на шкале можно тянуть, чтобы выбрать момент появления. У видео со звуком есть своя громкость."),
        );
    }

    /// «Добавить файл…»: обычные медиа копируются в «баннеры», анимации подготавливаются для монтажа.
    fn pick_picture(&mut self) {
        let extensions = [edit::IMG_EXT, edit::VID_EXT, &["gif", "apng", "tgs"]].concat();
        let Some(f) = rfd::FileDialog::new()
            .add_filter(crate::t("Картинки, GIF и видео"), &extensions)
            .pick_file()
        else {
            return;
        };
        if f.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| {
            ["gif", "webp", "apng", "tgs"]
                .iter()
                .any(|kind| ext.eq_ignore_ascii_case(kind))
        }) {
            self.import_banner_animation(f);
            return;
        }
        self.request_banner(f, true);
    }

    pub(super) fn add_banner(&mut self) {
        let Some(name) = self.banner_files.get(self.banner_pick).cloned() else {
            self.say(crate::t("Файлов пока нет. Нажми «Добавить файл…» или положи картинки и видео в папку «баннеры» (кнопка с папкой)."));
            return;
        };
        let file = folder(&self.store, "баннеры").join(&name);
        let lower_name = name.to_ascii_lowercase();
        if [".gif", ".webp", ".apng", ".tgs"]
            .iter()
            .any(|ext| lower_name.ends_with(ext))
        {
            self.import_banner_animation(file);
            return;
        }
        self.request_banner(file, false);
    }

    pub(super) fn banner_settings(&self) -> BannerPlacement {
        let mut settings = self.bn_next.clone();
        let manual = self.bn_prepare && self.e.banners.is_empty();
        if !manual {
            settings.t = Timing::new(self.player.now_pos() - self.e.a, self.e.span()).at;
        }
        BannerPlacement { settings, manual }
    }

    pub(super) fn import_banner_animation(&mut self, file: PathBuf) {
        if !self.library.busy() {
            self.bn_library = Some(self.banner_settings());
            self.library.import_file(&self.ctx, file);
        }
    }

    pub(super) fn place_banner(
        &mut self,
        path: String,
        aspect: f64,
        duration: Option<f64>,
        sound: bool,
        placement: &BannerPlacement,
    ) {
        let n = &placement.settings;
        let video = duration.is_some();
        let mx = duration.unwrap_or(60.0).min(60.0);
        let span = (self.e.span() - 0.1).max(0.0);
        // Fit only a new overlay. The preview uses fractional pixels and the
        // exporter rounds both dimensions to even pixels. Keep both in bounds.
        let (ow, oh) = self.e.out_size();
        let (ow, oh) = (f64::from(ow), f64::from(oh));
        let ratio = aspect.max(0.01);
        let fit = (oh * ratio / 2.0).floor() * 2.0 / ow;
        let width = if placement.manual {
            n.w
        } else {
            n.w.min(fit.max(0.05))
        };
        let preview_h = width * ow / ratio;
        let export_h = f64::from(edit::even(f64::from(edit::even(width * ow)) / ratio));
        let y = (1.0 - preview_h.max(export_h) / (2.0 * oh)).clamp(0.5, 0.78);
        self.e.banners.push(Banner {
            path,
            x: 0.5,
            y,
            w: width,
            t: n.t.min(span),
            max: mx,
            d: if video { mx } else { n.d.min(mx) },
            video,
            pause: n.pause,
            aspect,
            anim: n.anim.clone(),
            out: n.out.clone(),
            vol: n.vol,
            sound,
            blur: n.blur,
            chroma: n.chroma,
        });
        self.e.layer = Some(Layer::Banner(self.e.banners.len() - 1));
    }

    /// Вырезанные участки, участки без звука и своё аудио в окне просмотра — так же, как в сохранённом клипе.
    pub(super) fn media_tick(&mut self) {
        self.sync_studio_sound();
        let playing = self.player.playing;
        if let Some(end) = self
            .audition_end
            .filter(|&end| playing && self.player.now_pos() >= end)
        {
            self.player.stop();
            self.seek_preview(end);
            return;
        }
        let rel = self.player.now_pos() - self.e.a;
        if playing
            && let Some(end) = self.e.cut_at(rel) {
            // дошли до вырезанного: перескакиваем на его конец
            let to = self.e.a + end;
            if to >= self.e.b - 0.05 {
                self.player.stop();
                self.seek_preview(self.e.a);
            } else {
                self.bn_prev = end - 0.001;
                self.player.play(to, self.e.b);
            }
            return;
            }
        // громкость ставится каждый кадр: её же меняет ползунок, и запоминать прошлое значение ненадёжно
        self.player.sound_edits(self.e.a, &self.e.ranges);
        self.player.set_volume(self.e.preview_gain(self.player.now_pos()));
        let elapsed = self.timeline_position() - self.e.a - (rel - self.e.cm(rel));
        let want = self.e.audible_music().filter(|(music, start, end)| {
            self.watching() && elapsed >= *start - 0.02 && elapsed < *end && Path::new(&music.path).is_file()
        });
        match want {
            Some((m, start, end)) => {
                self.music_vol
                    .store(m.vol.clamp(0.0, 3.0).to_bits(), Ordering::Relaxed);
                if self.music_audio.is_none() {
                    // место в треке считается по времени готового клипа: вырезанное в него не входит
                    let offset = (elapsed - start).max(0.0);
                    let off = if m.repeat && m.dur > 0.0 {
                        (m.from + offset) % m.dur
                    } else {
                        m.from + offset
                    };
                    let remaining = (end - elapsed).max(0.01);
                    self.music_audio = Some(crate::audio::Audio::start_under(
                        &m.path,
                        off,
                        remaining,
                        self.music_vol.clone(),
                        m.repeat,
                        self.e.speed,
                    ));
                }
            }
            None => self.music_audio = None,
        }
    }

    pub(super) fn apply_beep_sound_to_all(&mut self, sound: Sound) {
        for r in &mut self.e.ranges {
            if !r.cut && r.beep > 0.0 {
                r.sound = sound;
            }
        }
        self.beep_sound = sound;
        self.player.sound_edits(self.e.a, &self.e.ranges);
    }

    pub(super) fn signal_settings(&mut self, ui: &mut Ui, p: &Pal, i: usize, r: &mut edit::Range) {
        let sound = self.sound_picker(ui, p, r.sound, r.beep);
        if sound != r.sound {
            r.sound = sound;
            self.beep_sound = sound;
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            w::form_label(ui, p, "Громкость", 74., true);
            tools::fit_value_slider(ui, 0.);
            let mut percent = (r.beep * 100.).round() as u32;
            if w::slider_u32(ui, &mut percent, 1, 100, "%") {
                r.beep = percent as f32 / 100.;
            }
        });
        let mut signals: Vec<_> = self
            .e
            .ranges
            .iter()
            .enumerate()
            .filter(|(idx, other)| *idx == i || (!other.cut && other.beep > 0.))
            .map(|(idx, other)| (idx, other.t0))
            .collect();
        let len = signals.len();
        if len <= 1 {
            return;
        }
        signals.sort_by(|a, b| a.1.total_cmp(&b.1));
        let Some(at) = signals.iter().position(|(idx, _)| *idx == i) else {
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            let step = |ui: &mut Ui, base, tip: &str| {
                let btn = w::button_sized(ui, p, "", Kind::Soft, w::CTL_H).on_hover_text(tip);
                btn.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, btn.enabled(), tip));
                w::icon_hover_for(
                    ui,
                    btn.rect.center(),
                    base,
                    14.,
                    p.text,
                    btn.id,
                    btn.enabled() && (btn.hovered() || btn.has_focus()),
                );
                btn.clicked()
            };
            let prev = step(ui, '\u{e138}', "Предыдущий сигнал");
            w::label(ui, p, crate::tf!("{} из {len}", at + 1), w::T_HINT, true)
                .on_hover_text(crate::t("Номер сигнала в клипе"));
            let next = step(ui, '\u{e13a}', "Следующий сигнал");
            if prev || next {
                let (id, t) = signals[if prev {
                    (at + len - 1) % len
                } else {
                    (at + 1) % len
                }];
                censor::stop_audition();
                self.select_beep(id);
                self.seek_preview(self.e.a + t);
                self.zoom_timeline(1.0, self.timeline_position(), Some(0.5));
            }
            let changed = signals
                .iter()
                .any(|&(idx, _)| idx != i && self.e.ranges[idx].sound != r.sound);
            let hint = if changed {
                crate::t("Заменить только звук всех сигналов клипа. Громкость и границы каждого сохранятся.")
            } else {
                crate::t("У всех сигналов клипа уже выбран этот звук.")
            };
            if w::button_dim(ui, p, "Применить ко всем", Kind::Soft, changed, false)
                .on_hover_text(hint)
                .clicked()
                && changed
            {
                self.apply_beep_sound_to_all(r.sound);
                self.say(crate::tf!(
                    "Сигнал «{}» применён ко всем участкам. Громкость и время сохранены.",
                    r.sound.label()
                ));
            }
        });
    }
}
