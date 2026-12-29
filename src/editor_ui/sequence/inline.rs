//! Inline, transactional editing of one source strip. No second editor or
//! output preview is painted while the original project is suspended.
use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Cmd {
    Apply,
    Exit,
    Discard,
    Resume,
    Undo,
    Redo,
    Play,
    Split,
    Add,
    Duplicate,
    Remove,
    First,
    Last,
    Step(i32),
    Left,
    Right,
    In,
    Out,
    Zoom(bool),
    Full,
}

impl Board {
    pub(super) fn pause(&mut self) {
        if self.player.playing {
            self.player.stop();
            self.shown = None;
        }
    }

    fn source_position(&self) -> (usize, u64) {
        let i = self.line.selection;
        let part = &self.line.parts[i];
        let offset = self
            .line
            .cursor
            .saturating_sub(self.line.start(i))
            .min(part.len - 1);
        (i, part.start + offset)
    }

    fn open_part(&mut self, play: bool) {
        let (i, at) = self.source_position();
        let part = &self.line.parts[i];
        if self.player.path != part.path {
            self.texture = None;
            self.player.open(&part.path, part.size);
        }
        self.player.audio_track = part.audio;
        if play {
            self.player.play(sec(at), sec(part.start + part.len));
        } else {
            self.player.seek(sec(at));
        }
        self.shown = Some((i, at));
    }

    fn toggle(&mut self) {
        if self.player.playing {
            self.pause();
            return;
        }
        if self.line.cursor >= self.line.total() {
            self.line.seek(0);
        }
        self.open_part(true);
    }

    fn preview(&mut self, ui: &mut Ui, p: &Pal, height: f32, edit: &Edit) -> bool {
        self.player
            .set_volume(if self.muted { 0. } else { edit.volume });
        if !self.player.playing && self.shown != Some(self.source_position()) {
            self.open_part(false);
        }
        let was_playing = self.player.playing;
        if let Some(f) = self.player.poll() {
            let frame = ColorImage::from_rgb([f.w, f.h], &f.rgb);
            match &mut self.texture {
                Some(t) if t.size() == [f.w, f.h] => t.set(frame, TextureOptions::LINEAR),
                _ => {
                    self.texture = Some(ui.ctx().load_texture(
                        "sequence_preview",
                        frame,
                        TextureOptions::LINEAR,
                    ))
                }
            }
        }
        if let Some(error) = self.player.play_error.take() {
            self.note = error;
            self.player.stop();
        } else if was_playing {
            let i = self.line.selection;
            if self.player.ended {
                let next = self.line.start(i) + self.line.parts[i].len;
                self.line.seek(next);
                if next < self.line.total() {
                    self.open_part(true);
                } else {
                    self.player.stop();
                    self.shown = None;
                }
            } else {
                let part = &self.line.parts[i];
                let offset = frame(self.player.now_pos())
                    .saturating_sub(part.start)
                    .min(part.len - 1);
                self.line.cursor = self.line.start(i) + offset;
                self.shown = Some((i, part.start + offset));
            }
        }
        if self.player.pending_frame() || self.player.playing {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(if self.player.playing {
                    16
                } else {
                    32
                }));
        }
        let (r, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::click());
        ui.painter().rect_filled(r, 9, Color32::BLACK);
        // Match the assembly canvas including letterboxing of unlike sources.
        let canvas = vec2(edit.size.0.max(1) as f32, edit.size.1.max(1) as f32);
        let size = canvas * (r.width() / canvas.x).min(r.height() / canvas.y);
        let output = Rect::from_center_size(r.center(), size);
        if let Some(t) = &self.texture {
            let s = t.size_vec2();
            let fit = s * (size.x / s.x).min(size.y / s.y);
            ui.painter().image(
                t.id(),
                Rect::from_center_size(r.center(), fit),
                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                Color32::WHITE,
            );
            if (fit - size).abs().max_elem() > 1. {
                ui.painter()
                    .rect_stroke(output, 0, Stroke::new(1., p.muted), StrokeKind::Inside);
            }
        } else {
            let text = if self.player.pending_frame() {
                crate::t("Открываю кадр…")
            } else {
                crate::t("Кадр недоступен")
            };
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                text,
                w::f(w::T_HINT),
                Color32::LIGHT_GRAY,
            );
        }
        let part = &self.line.parts[self.line.selection];
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::Role::Button,
                response.enabled(),
                crate::t("Просмотр исходных фрагментов"),
            )
        });
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(crate::tf!("Исходник · {}\nКлик для просмотра. Эффекты и итоговое кадрирование появятся после применения.\n{}",part.name(),part.path)).clicked()
    }

    fn shortcut(&self, ui: &mut Ui, keys: &crate::bindings::Bindings) -> Option<Cmd> {
        if !ui.is_enabled()
            || ui.ctx().text_edit_focused()
            || egui::Popup::is_any_open(ui.ctx())
            || !ui.memory(|m| m.is_above_modal_layer(ui.layer_id()))
        {
            return None;
        }
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            return Some(if self.confirm_discard {
                Cmd::Resume
            } else {
                Cmd::Exit
            });
        }
        if self.job.is_some() || self.confirm_discard || self.grab.is_some() {
            return None;
        }
        let focused = ui.memory(|m| m.focused().is_some());
        ui.input_mut(|input| {
            let mut action = None;
            input.events.retain(|event| {
                let Some(key) = keys.resolve(event) else {
                    return true;
                };
                if matches!(key, KeyAction::Play) && focused {
                    return true;
                }
                let next = match key {
                    KeyAction::Undo => Cmd::Undo,
                    KeyAction::Redo => Cmd::Redo,
                    KeyAction::Play => Cmd::Play,
                    KeyAction::Full => Cmd::Full,
                    KeyAction::Duplicate => Cmd::Duplicate,
                    KeyAction::Remove => Cmd::Remove,
                    KeyAction::Split => Cmd::Split,
                    KeyAction::In => Cmd::In,
                    KeyAction::Out => Cmd::Out,
                    KeyAction::Back => Cmd::Step(-1),
                    KeyAction::Forward => Cmd::Step(1),
                    KeyAction::Back5 => Cmd::Step(-150),
                    KeyAction::Forward5 => Cmd::Step(150),
                    // Never pass project-level actions to the suspended edit.
                    _ => return false,
                };
                action.get_or_insert(next);
                false
            });
            action
        })
    }

    fn header(
        &self,
        ui: &mut Ui,
        p: &Pal,
        keys: &crate::bindings::Bindings,
        cmd: &mut Option<Cmd>,
    ) {
        let width = ui.available_width();
        let busy = self.job.is_some();
        let can_apply = self.dirty() && self.grab.is_none();
        let tiny = width < 325.;
        ui.allocate_ui_with_layout(
            vec2(width, w::CTL_H),
            egui::Layout::right_to_left(egui::Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 6.;
                if let Some(job) = &self.job {
                    let stopped = job.stop.load(Ordering::Acquire);
                    if w::button_dim(ui, p, "Отмена", Kind::Soft, !stopped, false)
                        .on_hover_text(crate::t("Остановить обработку и вернуться к монтажу"))
                        .clicked()
                    {
                        job.stop.store(true, Ordering::Release);
                    }
                    let pct = job.percent.load(Ordering::Relaxed).min(100);
                    let label = if stopped {
                        crate::t("Останавливаю…").to_owned()
                    } else {
                        format!("{} · {pct}%", job.label)
                    };
                    w::label(ui, p, label, w::T_TEXT, false);
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(80));
                } else {
                    if w::button_dim(ui, p, "Применить", Kind::Accent, can_apply, false)
                        .on_hover_text(
                            crate::t("Собрать дорожку и вернуться в редактор. Ctrl+Z вернёт прежний монтаж."),
                        )
                        .on_disabled_hover_text(crate::t("Сначала измени основную дорожку."))
                        .clicked()
                        && can_apply
                    {
                        *cmd = Some(Cmd::Apply);
                    }
                    if !self.confirm_discard
                        && w::button(ui, p, "Выйти", Kind::Soft)
                            .on_hover_text(crate::t("Выйти из монтажа дорожки · Esc"))
                            .clicked()
                    {
                        *cmd = Some(Cmd::Exit);
                    }
                    if !tiny
                        && !self.confirm_discard
                        && let Some(key) = EditorUi::history_buttons(
                            ui,
                            p,
                            keys,
                            !self.undo.is_empty() && self.grab.is_none(),
                            !self.redo.is_empty() && self.grab.is_none(),
                        )
                    {
                        *cmd = Some(if key == KeyAction::Undo {
                            Cmd::Undo
                        } else {
                            Cmd::Redo
                        });
                    }
                }
                if ui.available_width() > 105. {
                    let part = &self.line.parts[self.line.selection];
                    let source = crate::tf!(
                        "Исходник · {} из {} · {}",
                        self.line.selection + 1,
                        self.line.parts.len(),
                        part.name()
                    );
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let name = if ui.available_width() < 180. {
                            crate::t("Дорожка")
                        } else {
                            crate::t("Основная дорожка")
                        };
                        w::title(ui, p, name, w::T_HEAD);
                        if !busy && ui.available_width() > 90. {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(source)
                                        .font(w::f(w::T_HINT))
                                        .color(p.muted),
                                )
                                .truncate(),
                            )
                            .on_hover_text(&part.path);
                        }
                    });
                }
            },
        );
    }

    fn more(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        keys: &crate::bindings::Bindings,
        cmd: &mut Option<Cmd>,
        inline_trim: bool,
        inline_edit: bool,
        zoom: bool,
        history: bool,
    ) {
        let i = self.line.selection;
        let last = self.line.parts.len() - 1;
        let offset = self.line.cursor - self.line.start(i);
        let length = self.line.parts[i].len;
        let response = w::button(ui, p, "Ещё", Kind::Soft)
            .on_hover_text(crate::t("Обрезка, порядок фрагментов, переход по кадрам и звук"));
        egui::Popup::menu(&response).align(egui::RectAlign::TOP_START).width(300.).show(|ui|{
            ui.set_width(286.);
            ui.spacing_mut().item_spacing=vec2(4.,4.);
            let mut pair=|ui:&mut Ui, a:(&str,bool,Cmd), b:(&str,bool,Cmd)|{
                ui.horizontal(|ui|{
                    for (label,enabled,next) in [a,b] {
                        if w::button_dim(ui,p,label,Kind::Soft,enabled,false).clicked() && enabled {
                            *cmd=Some(next); ui.close();
                        }
                    }
                });
            };
            if !inline_trim {pair(ui,(crate::t("Начало здесь"),offset>0 && offset<length,Cmd::In),(crate::t("Конец здесь"),offset+1<length,Cmd::Out));}
            pair(ui,(crate::t("Левее"),i>0,Cmd::Left),(crate::t("Правее"),i<last,Cmd::Right));
            if !inline_edit {pair(ui,(crate::t("Дублировать"),true,Cmd::Duplicate),(crate::t("Удалить"),last>0,Cmd::Remove));}
            pair(ui,(crate::t("В начало"),true,Cmd::First),(crate::t("В конец"),true,Cmd::Last));
            ui.horizontal(|ui|{
                for (arrow,t,action,hint) in [("‹",-1,KeyAction::Back,crate::t("На кадр назад")),("›",1,KeyAction::Forward,crate::t("На кадр вперёд"))] {
                    if w::button(ui,p,arrow,Kind::Soft).on_hover_text(keys.hint(action,hint)).clicked() {
                        *cmd=Some(Cmd::Step(t));ui.close();
                    }
                }
                if !zoom {
                    for (label,plus) in [("−",false),("+",true)] {
                        if w::button(ui,p,label,Kind::Soft).clicked() {*cmd=Some(Cmd::Zoom(plus));ui.close();}
                    }
                }
                if !history && let Some(key)=EditorUi::history_buttons(ui,p,keys,!self.undo.is_empty(),!self.redo.is_empty()) {
                    *cmd=Some(if key==KeyAction::Undo {Cmd::Undo} else {Cmd::Redo});ui.close();
                }
            });
            w::check(ui,p,&mut self.muted,"Без звука при просмотре").on_hover_text(crate::t("Звук в сборке останется без изменений."));
            w::wrap(ui,p,crate::t("Тяни края фрагментов для обрезки. Alt отключает привязку к стыкам. Сборка идёт с частотой 30 кадров/с."),w::T_HINT,true);
        });
    }

    fn action_row(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        keys: &crate::bindings::Bindings,
        cmd: &mut Option<Cmd>,
    ) {
        let width = ui.available_width();
        let i = self.line.selection;
        let offset = self.line.cursor - self.line.start(i);
        let length = self.line.parts[i].len;
        let split = offset > 0 && offset < length;
        let tiny = width < 350.;
        let compact = width < 650.;
        let inline_trim = width >= 745.;
        let inline_edit = width >= 1010.;
        let zoom = width >= 480.;
        if tiny {
            EditorUi::transport_clock(ui, p, sec(self.line.cursor), sec(self.line.total()));
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            let play = if self.player.playing {
                crate::t("Пауза")
            } else {
                crate::t("Смотреть")
            };
            if w::button_compact(ui, p, play, Kind::Accent, true)
                .on_hover_text(keys.hint(KeyAction::Play, play))
                .clicked()
            {
                *cmd = Some(Cmd::Play);
            }
            if !tiny {
                EditorUi::transport_clock(ui, p, sec(self.line.cursor), sec(self.line.total()));
            }
            if w::button_dim(ui, p, "Разделить", Kind::Soft, split, compact)
                .on_hover_text(keys.hint(KeyAction::Split, crate::t("Разделить в точке курсора")))
                .clicked()
                && split
            {
                *cmd = Some(Cmd::Split);
            }
            if w::button_compact(ui, p, "Вставить видео", Kind::Soft, compact)
                .on_hover_text(crate::t("Вставить в точку курсора со сдвигом правой части"))
                .clicked()
            {
                *cmd = Some(Cmd::Add);
            }
            if inline_trim {
                let icons = width < 950. || inline_edit && width < 1190.;
                if w::button_dim(ui, p, "Начало здесь", Kind::Soft, split, icons).clicked()
                {
                    *cmd = Some(Cmd::In);
                }
                if w::button_dim(ui, p, "Конец здесь", Kind::Soft, offset + 1 < length, icons)
                    .clicked()
                {
                    *cmd = Some(Cmd::Out);
                }
            }
            if inline_edit {
                if w::button(ui, p, "Дублировать", Kind::Soft).clicked() {
                    *cmd = Some(Cmd::Duplicate);
                }
                if w::button_dim(
                    ui,
                    p,
                    "Удалить",
                    Kind::Soft,
                    self.line.parts.len() > 1,
                    false,
                )
                .clicked()
                {
                    *cmd = Some(Cmd::Remove);
                }
            }
            self.more(
                ui,
                p,
                keys,
                cmd,
                inline_trim,
                inline_edit,
                zoom,
                width >= 325.,
            );
            if zoom {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 3.;
                    for (label, plus, hint) in [
                        ("+", true, crate::t("Приблизить шкалу")),
                        ("−", false, crate::t("Отдалить шкалу")),
                    ] {
                        let enabled = if plus {
                            self.zoom < 64.
                        } else {
                            self.zoom > 1.
                        };
                        if w::button_dim(ui, p, label, Kind::Soft, enabled, false)
                            .on_hover_text(hint)
                            .clicked()
                            && enabled
                        {
                            *cmd = Some(Cmd::Zoom(plus));
                        }
                    }
                });
            }
        });
    }

    fn run(&mut self, cmd: Cmd, ctx: &egui::Context, edit: &Edit) -> bool {
        if cmd == Cmd::Exit {
            return self.request_close();
        }
        if self.job.is_some() || self.grab.is_some() {
            return false;
        }
        if cmd == Cmd::Discard && self.confirm_discard {
            return true;
        }
        if self.confirm_discard && !matches!(cmd, Cmd::Apply | Cmd::Resume) {
            return false;
        }
        if !matches!(cmd, Cmd::Play | Cmd::Zoom(_)) {
            self.pause();
        }
        let i = self.line.selection;
        let offset = self.line.cursor - self.line.start(i);
        let part = &self.line.parts[i];
        match cmd {
            Cmd::Apply if self.dirty() => {
                self.confirm_discard = false;
                let edit = edit.clone();
                let line = self.line.clone();
                let dir = store::app_dir().join("timeline");
                self.worker(ctx.clone(), crate::t("Собираю"), move |stop, progress| {
                    assemble(edit, line, &dir, stop, progress).map(|e| Done::Built(Box::new(e)))
                });
            }
            Cmd::Resume => self.confirm_discard = false,
            Cmd::Undo => self.history(false),
            Cmd::Redo => self.history(true),
            Cmd::Play => self.toggle(),
            Cmd::Split if offset > 0 && offset < part.len => self.split_here(),
            Cmd::Add => {
                if let Some(files) = rfd::FileDialog::new()
                    .add_filter(crate::t("Видео"), edit::VID_EXT)
                    .pick_files()
                {
                    self.files(ctx.clone(), files);
                }
            }
            Cmd::Duplicate => self.change(|l| {
                l.parts.insert(i + 1, l.parts[i].clone());
                l.select(i + 1);
            }),
            Cmd::Remove => self.change(Line::remove),
            Cmd::First => self.line.seek(0),
            Cmd::Last => self.line.seek(self.line.total()),
            Cmd::Step(n) => self
                .line
                .seek(self.line.cursor.saturating_add_signed(i64::from(n))),
            Cmd::Left if i > 0 => self.change(|l| l.reorder(i - 1)),
            Cmd::Right if i + 1 < self.line.parts.len() => self.change(|l| l.reorder(i + 1)),
            Cmd::In if offset > 0 && offset < part.len => {
                let at = part.start + offset;
                self.change(|l| l.trim(true, at));
            }
            Cmd::Out if offset + 1 < part.len => {
                let at = part.start + offset + 1;
                self.change(|l| l.trim(false, at));
            }
            Cmd::Zoom(plus) => self.zoom = (self.zoom * if plus { 2. } else { 0.5 }).clamp(1., 64.),
            _ => {}
        }
        false
    }

    pub(super) fn controls(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        edit: &Edit,
        keys: &crate::bindings::Bindings,
        full: &mut bool,
    ) -> bool {
        let mut cmd = self.shortcut(ui, keys);
        ui.spacing_mut().item_spacing.y = 6.;
        self.header(ui, p, keys, &mut cmd);
        let tiny = ui.available_width() < 350.;
        let footer = if self.confirm_discard {
            98.
        } else {
            w::CTL_H * if tiny { 2. } else { 1. } + if self.note.is_empty() { 0. } else { 32. }
        };
        let height = (ui.available_height() - 84. - footer - 18.).max(60.);
        if self.preview(ui, p, height, edit) && self.job.is_none() && !self.confirm_discard {
            cmd = Some(Cmd::Play);
        }
        let busy = self.job.is_some() || self.confirm_discard;
        ui.add_enabled_ui(!busy, |ui| self.strip(ui, p));
        if self.confirm_discard {
            w::wrap(
                ui,
                p,
                crate::t("Выйти без сохранения? Изменения на основной дорожке будут потеряны."),
                w::T_TEXT,
                false,
            );
            ui.horizontal_wrapped(|ui| {
                if w::button(ui, p, "Продолжить монтаж", Kind::Soft).clicked() {
                    cmd = Some(Cmd::Resume);
                }
                let close = w::button(ui, p, "Закрыть без сохранения", Kind::Ghost);
                #[cfg(debug_assertions)]
                if std::env::var_os("FC_TEST_INTERACTION").is_some() {
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(egui::Id::unique("test-discard-track"), close.rect.center())
                    });
                }
                if close.clicked() {
                    cmd = Some(Cmd::Discard);
                }
            });
        } else {
            ui.add_enabled_ui(!busy, |ui| self.action_row(ui, p, keys, &mut cmd));
            if !self.note.is_empty() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(&self.note)
                            .font(w::f(w::T_HINT))
                            .color(p.text),
                    )
                    .truncate(),
                )
                .on_hover_text(&self.note);
            }
        }
        if let Some(op) = cmd {
            ui.ctx().request_repaint();
            if op == Cmd::Full {
                *full = true;
            } else {
                return self.run(op, ui.ctx(), edit);
            }
        }
        false
    }
}
