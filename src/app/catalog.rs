//! Фильтры и действия библиотеки. Таблица и карточки используют одну выборку.
use super::*;
mod order;
mod table;

// A recovered draft becomes a regular catalog item again when its source
// is restored. Show the authoritative catalog row first and only once.
pub(super) fn library_clips<'a>(clips: &'a [Clip], drafts: impl Iterator<Item=&'a Clip>) -> impl Iterator<Item=&'a Clip> {
    let mut seen = HashSet::new();
    clips.iter().chain(drafts).filter(move |clip| seen.insert(clip.id.as_str()))
}

impl App {
    pub(super) fn tab_clips(&mut self, ui: &mut Ui, p: &Pal, now: f64, mode: usize) {
        if mode == 0 {
            self.clip_paste(ui);
            if self.first_home() {
                self.simple_home(ui, p, now);
                return;
            }
        }
        let live = mode == 1;
        let li = mode;
        let gallery = !live && ui.available_width() >= 490. && ui.available_height() >= 330.;
        if live {
            let status = self.eng.status.lock().unwrap().clone();
            let names: Vec<String> = self.cfg(|c| {
                c.streamers
                    .iter()
                    .filter(|s| s.watch && status.get(&s.login).is_some_and(|x| x.live))
                    .map(|s| {
                        if s.name.is_empty() {
                            s.login.clone()
                        } else {
                            s.name.clone()
                        }
                    })
                    .collect()
            });
            ui.horizontal(|ui| {
                w::title(
                    ui,
                    p,
                    if names.is_empty() {
                        crate::t("Сейчас никто из списка не в эфире").to_string()
                    } else {
                        crate::tf!("Сейчас в эфире: {}", names.join(", "))
                    },
                    w::T_HEAD,
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    w::label(
                        ui,
                        p,
                        crate::t("Здесь только клипы, пойманные во время эфира."),
                        w::T_HINT,
                        true,
                    );
                });
            });
        } else {
            self.library_header(ui, p, mode, gallery);
        }
        let projection = self.lists[li].moments.project(self.filtered_clips(mode));
        if self.lists[li].moments.toolbar(ui, p, mode, &projection) {
            self.lists[li].sel.clear();
            self.lists[li].anchor = None;
            ui.ctx().request_repaint();
        }
        let clips = projection.clips;
        let selected = clips
            .iter()
            .filter(|c| self.lists[li].sel.contains(&c.id))
            .take(2)
            .count();
        let has_sel = selected > 0;
        let batch_available = selected > 1;
        let actions_h = if batch_available {
            2. * (w::GAP_S + w::CTL_H)
        } else {
            w::GAP_S + w::CTL_H
        };
        // The batch toolbar describes the whole selection. Showing a second,
        // unrelated score for just its first clip displaced an entire row.
        let pk = w::glide(ui, Id::unique(("preview", li)), f32::from(selected == 1), 0.16);
        let strip_h = if ui.available_height() >= PREVIEW_H + w::GAP_S + actions_h + 168. {
            ((PREVIEW_H + w::GAP_S) * pk).round()
        } else {
            0.
        };
        let list_h = ui.available_height() - if has_sel { actions_h + strip_h } else { 0. };
        if gallery && !self.lists[li].rows && !clips.is_empty() {
            self.clip_grid(ui, p, &clips, li, list_h, &projection.decoration);
        } else {
            self.table(ui, p, &clips, li, list_h, &projection.decoration);
        }
        if !has_sel {
            if ui.ui_contains_pointer()
                && !ui.ctx().egui_wants_keyboard_input()
                && ui.input(|i| i.modifiers.command && i.key_pressed(Key::A))
            {
                self.lists[li].sel = clips.iter().map(|c| c.id.clone()).collect();
            }
            return;
        }
        let sel: Vec<Clip> = clips
            .iter()
            .filter(|c| self.lists[li].sel.contains(&c.id))
            .cloned()
            .collect();
        if strip_h >= 1.0 {
            let (sr, _) = ui.allocate_exact_size(
                vec2(ui.available_width(), (strip_h - w::GAP_S).max(0.0)),
                Sense::hover(),
            );
            if let Some(c) = sel.first() {
                self.preview_strip(ui, p, sr, c, pk);
            }
        }
        if sel.is_empty() {
            return;
        }
        if batch_available {
            ui.horizontal(|ui| {
                w::title(ui, p, crate::tf!("Выбрано клипов · {}", sel.len()), w::T_HEAD);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if w::button(ui, p, "Применить шаблон", Kind::Soft)
                        .on_hover_text(
                            crate::t("Настроить перенос, проверить каждый клип и сохранить отдельные проекты"),
                        )
                        .clicked()
                    {
                        self.editor.begin_batch(&sel);
                    }
                    if w::button(ui, p, "Снять выделение", Kind::Soft)
                        .on_hover_text("Esc")
                        .clicked()
                    {
                        self.lists[li].sel.clear();
                        self.lists[li].anchor = None;
                    }
                });
            });
        }
        let drafts = !live && self.lists[li].kind == DRAFT;
        // в узком окне кнопки второго плана сжимаются до иконок, подпись уходит в подсказку
        let extend = sel.len() == 1 && crate::extend::available(&sel[0]);
        let project = if sel.len() == 1 && !drafts {
            self.editor.linked_project(&sel[0])
        } else {
            None
        };
        let compact = ui.available_width()
            < if sel.len() > 1 || extend || project.is_some() {
                1250.0
            } else {
                1060.0
            };
        // кнопкам ниже нужен выбранный клип: без него они тусклые, а нажатие подсказывает, что сделать
        let has = !sel.is_empty();
        ui.horizontal(|ui| {
            let one = sel.first().cloned();
            let linked = project.is_some();
            if let Some(source) = project {
                let label = if ui.available_width() < 620. { crate::t("К проекту") } else { crate::t("Продолжить проект") };
                if w::button(ui,p,label,Kind::Accent)
                    .on_hover_text(crate::t("Последняя правка из «В работе» со всеми фрагментами и дорожками. Готовое видео не изменится."))
                    .clicked() {
                    self.open_editor(Some(source),now);
                }
            }
            let edit = if drafts { crate::t("Продолжить монтаж") } else if linked { crate::t("Монтаж файла") } else { crate::t("Редактор") };
            let hint = if linked { crate::t("Открыть готовое видео как один ролик. Для отдельных дорожек нажми «Продолжить проект».") }
                else if sel.len() > 1 { crate::t("Открыть выбранные клипы в отдельных вкладках редактора") }
                else { crate::t("Открыть клип в редакторе") };
            if w::button_dim(ui, p, edit, if linked {Kind::Soft} else {Kind::Accent}, has, linked && compact && ui.available_width() < 805.).on_hover_text(hint).clicked() {
                match &one {
                    // выбрано несколько: открываются все, в редакторе между ними листают стрелками
                    Some(_) if sel.len() > 1 => self.open_editor_group(sel.clone(), now),
                    Some(_) => self.open_editor(one.clone(), now),
                    None => self.say_hint(crate::t("Сначала выбери клип в списке, потом жми «Редактор».")),
                }
            }
            if extend && w::button(ui, p, if ui.available_width() < 660.0 { "Границы" } else { "Изменить границы" }, Kind::Soft)
                .on_hover_text(crate::t("Добавить секунды в начало и конец клипа из исходной записи. Сохранится отдельная копия.")).clicked() {
                if self.eng.is_busy() {
                    self.say_hint(crate::t("Дождись завершения текущей задачи или останови её."));
                } else {
                    self.extend_dlg = crate::extend::Dialog::new(sel[0].clone(), self.eng.cfg());
                }
            }
            if sel.len()>1 && w::button(ui,p,"Подборка",Kind::Soft).on_hover_text(crate::t("Выбрать порядок и собрать выделенные клипы в одно видео")).clicked() {
                self.open_compilation(sel.clone());
            }
            if w::button_dim(ui, p, "Смотреть", Kind::Soft, has, compact).on_hover_text(crate::t("Посмотреть клип в плеере")).clicked() {
                if let Some(f) = one.as_ref().and_then(|c| c.file().cloned()) {
                    open_path(&f);
                } else if one.is_some() {
                    self.say_err(crate::t("Файл клипа не найден: его удалили или переместили."));
                } else {
                    self.say_hint(crate::t("Сначала выбери клип в списке, потом жми «Смотреть»."));
                }
            }
            if has && w::button_compact(ui,p,"На стол",Kind::Soft,ui.available_width()<500.).on_hover_text(crate::t("Добавить выбранные клипы на рабочий стол или в папку")).clicked(){self.pin_videos(&sel);}
            if w::button_dim(ui, p, "В проводнике", Kind::Soft, has, compact).on_hover_text(crate::t("Показать файл клипа в проводнике")).clicked() {
                match one.as_ref().and_then(|c| c.file().cloned()) {
                    Some(f) => reveal(&f),
                    None if one.is_some() => self.say_err(crate::t("Файл клипа не найден: его удалили или переместили.")),
                    None => self.say_hint(crate::t("Сначала выбери клип в списке: кнопка покажет его файл в папке.")),
                }
            }
            let source = match one.as_ref() {
                Some(c) if c.home() == "YouTube" || crate::youtube_live::is(&c.login) || yt_preview::video_id(&c.url).is_some() => crate::t("На YouTube"),
                _ if mode == VIDEO_LIST => crate::t("Источник"),
                Some(c) if c.slug.starts_with(crate::kick::CLIP_PREFIX) || crate::kick::is(&c.login) => crate::t("На Kick"),
                _ => crate::t("На Twitch"),
            };
            if one.as_ref().is_some_and(|c| !c.url.trim().is_empty()) &&
               w::button_dim(ui, p, source, Kind::Soft, has, compact).on_hover_text(crate::t("Открыть исходное видео")).clicked() {
                match one.as_ref().filter(|c| !c.url.is_empty()) {
                    Some(c) => ui.ctx().open_url(egui::OpenUrl::new_tab(&c.url)),
                    None if one.is_some() => self.say_hint(crate::t("У клипа нет ссылки на источник.")),
                    None => self.say_hint(crate::t("Выбери клип, чтобы открыть источник.")),
                }
            }
            if let Some(c) = one.as_ref().filter(|c| !c.desc.trim().is_empty()) {
                let (copy, queued) = ui.push_id(("catalog_copy_clip", &c.id), |ui|
                    w::clipboard_button(ui, p, crate::t("Скопировать описание"), true, compact, || Some(c.desc.clone()))).inner;
                copy.on_hover_text(crate::t("Скопировать название и хештеги клипа, чтобы вставить при публикации"));
                if queued { self.say_ok(crate::t("Описание скопировано: название и хештеги.")); }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::button_dim(ui, p, if drafts { "Сбросить правки" } else { "Удалить" }, Kind::Danger, has, false).clicked() {
                    self.ask_delete(&sel, drafts);
                }
                if w::button_dim(ui, p, "Выбрать все", Kind::Soft, !clips.is_empty(), compact).on_hover_text(crate::t("Выбрать все клипы в списке (Ctrl+A)")).clicked() {
                    self.lists[li].sel = clips.iter().map(|c| c.id.clone()).collect();
                }
            });
        });
        if ui.ui_contains_pointer()
            && !ui.ctx().egui_wants_keyboard_input()
            && ui.ctx().memory(|m| m.top_modal_layer().is_none())
            && !egui::Popup::is_any_open(ui.ctx())
        {
            if ui.input(|i| i.key_pressed(Key::Escape)) {
                self.lists[li].sel.clear();
                self.lists[li].anchor = None;
            }
            if ui.input(|i| i.modifiers.command && i.key_pressed(Key::A)) {
                self.lists[li].sel = clips.iter().map(|c| c.id.clone()).collect();
            }
            if ui.input(|i| i.key_pressed(Key::Delete)) {
                self.ask_delete(&sel, drafts);
            }
        }
    }

    /// Лента открытых в редакторе клипов: кадр, название и состояние. Клик переключает клип, правки каждого держатся.
    pub(super) fn queue_strip(&mut self, ui: &mut Ui, p: &Pal) {
        const H: f32 = project_strip::HEIGHT;
        const TW: f32 = 64.0;
        let items = self.editor.queue_view();
        let active = items.iter().position(|(_, _, open)| *open).unwrap_or(0);
        let go = project_strip::show(ui, p, active, items.len(), |ui, i, wdt| {
            let (c, st, open) = &items[i];
            let (r, resp) = ui.allocate_exact_size(vec2(wdt, H), Sense::click());
            if !ui.is_rect_visible(r) {
                return false;
            }
            self.want_thumb(c);
            let font = if *open { w::fb(w::T_TEXT) } else { w::f(w::T_TEXT) };
            let mark = if *st > 0 { 18.0 } else { 6.0 };
            let name = fit_text(ui.painter(), &c.title, font.clone(), wdt - TW - 24. - mark, true);
            let galley = ui.painter().layout_no_wrap(
                name,
                font,
                if *open { p.text } else { p.text.gamma_multiply(0.8) },
            );
            let hov = resp.hovered() && !open;
            let pnt = ui.painter();
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, resp.enabled(), &c.title));
            if p.glass {
                w::choice_face(ui, p, &resp, r, *open);
            } else {
                pnt.rect_filled(r, CornerRadius::same(10), if hov { p.soft_hover } else { p.card });
                pnt.rect_stroke(
                    r,
                    CornerRadius::same(10),
                    if *open {
                        Stroke::new(2.0, p.accent)
                    } else {
                        Stroke::new(1.0, p.border)
                    },
                    StrokeKind::Inside,
                );
            }
            let tr = Rect::from_min_size(r.min + vec2(6.0, (H - 36.0) / 2.0), vec2(TW, 36.0));
            match self.thumbs.get(&c.id) {
                Some(Thumb::Ready(t, _)) => {
                    // кадр заполняет окошко 16:9, лишнее срезается поровну
                    let a = t.size_vec2().x / t.size_vec2().y.max(1.0);
                    let k = (16.0 / 9.0) / a;
                    let uv = if k < 1.0 {
                        Rect::from_min_max(pos2((1.0 - k) / 2.0, 0.0), pos2((1.0 + k) / 2.0, 1.0))
                    } else {
                        Rect::from_min_max(pos2(0.0, (1.0 - 1.0 / k) / 2.0), pos2(1.0, (1.0 + 1.0 / k) / 2.0))
                    };
                    egui::Image::new((t.id(), tr.size()))
                        .uv(uv)
                        .corner_radius(6)
                        .paint_at(ui, tr);
                }
                _ => {
                    pnt.rect_filled(tr, CornerRadius::same(6), p.soft);
                }
            }
            let ty = r.center().y - galley.size().y / 2.0;
            let tx = tr.right() + 10.0;
            let gw = galley.size().x;
            pnt.galley(pos2(tx, ty), galley, p.text);
            let mx = tx + gw + 10.0;
            match st {
                1 | 4 | 5 => {
                    pnt.circle_filled(
                        pos2(mx + 3.0, r.center().y),
                        4.0,
                        Color32::from_rgb(0xff, 0xcb, 0x47),
                    );
                }
                2 | 3 => {
                    let t = w::symbol_phase(
                        ui,
                        resp.id.with(("queue-check", &c.id)),
                        resp.hovered() || resp.has_focus(),
                    );
                    let dip = 4. * t * (1. - t);
                    let (a, b, c2) = (
                        pos2(mx - 1.0, r.center().y),
                        pos2(mx + 2.5, r.center().y + 3.5 + dip),
                        pos2(mx + 8.0, r.center().y - 4.0 - 1.5 * dip),
                    );
                    pnt.line_segment([a, b], Stroke::new(2.0, Color32::from_rgb(0x3d, 0xdc, 0x84)));
                    pnt.line_segment([b, c2], Stroke::new(2.0, Color32::from_rgb(0x3d, 0xdc, 0x84)));
                }
                _ => {}
            }
            let tip = match st {
                1 => crate::tf!("{}\nЕсть несохранённые правки", c.title),
                2 => crate::tf!("{}\nВидео экспортировано", c.title),
                3 => crate::tf!("{}\nЧерновик сохранён", c.title),
                4 => crate::tf!("{}\nСохраняю изменения", c.title),
                5 => crate::tf!("{}\nНе удалось записать изменения черновика", c.title),
                _ => c.title.clone(),
            };
            let resp = resp.on_hover_text(tip);
            !open && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
        });
        ui.add_space(w::GAP_S);
        if let Some(i) = go {
            self.editor.queue_go(i);
        }
    }

    fn preview_strip(&mut self, ui: &mut Ui, p: &Pal, r: Rect, c: &Clip, k: f32) {
        self.want_thumb(c);
        let pnt = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
        // всё содержимое обрезается по полосе: пока она выезжает, кадр и значки не торчат за её край
        let mut cu = ui.new_child(egui::UiBuilder::new().max_rect(r));
        cu.set_clip_rect(r.intersect(ui.clip_rect()));
        let fade = |col: Color32| col.gamma_multiply(k);
        if p.glass {
            let mut layer = pnt.clone();
            layer.multiply_opacity(k);
            w::paint_control_surface(&layer, r, p, 12);
        } else {
            pnt.rect_filled(r, CornerRadius::same(12), fade(p.field));
        }
        // кадр: по высоте полосы, ширина по пропорциям видео (вертикальный клип узкий, горизонтальный широкий)
        let th = PREVIEW_H - 16.0;
        let (tex, aspect) = match self.thumbs.get(&c.id) {
            Some(Thumb::Ready(t, _)) => (
                Some(t.id()),
                (t.size_vec2().x / t.size_vec2().y.max(1.0)).clamp(0.4, 1.9),
            ),
            _ => (None, 16.0 / 9.0),
        };
        let tr = Rect::from_min_size(r.min + vec2(8.0, 8.0), vec2((th * aspect).round(), th));
        let resp = ui.interact(tr, Id::unique(("thumb", &c.id)), Sense::click());
        match tex {
            Some(id) => {
                egui::Image::new((id, tr.size()))
                    .corner_radius(CornerRadius::same(8))
                    .tint(Color32::WHITE.gamma_multiply(k))
                    .paint_at(&cu, tr);
            }
            None => {
                pnt.rect_filled(tr, CornerRadius::same(8), fade(p.soft));
                let failed = matches!(self.thumbs.get(&c.id), Some(Thumb::Failed(_)));
                w::icon_hover_for(
                    &cu,
                    tr.center(),
                    if failed { '\u{eae0}' } else { '\u{e3d0}' },
                    18.0,
                    fade(p.idle),
                    resp.id,
                    resp.hovered() || resp.has_focus(),
                );
            }
        }
        if p.glass {
            if tex.is_some() {
                let lens = Rect::from_center_size(tr.center(), vec2(30., 30.));
                w::paint_named_button_frame(&cu, p, lens, &resp, "Смотреть клип", Kind::Soft, true);
                let centre = w::painted_rect(&cu, p, &resp, lens).center();
                w::icon_hover_for(
                    &cu,
                    centre + vec2(0.6, 0.),
                    '\u{e3d0}',
                    15.,
                    fade(p.text),
                    resp.id,
                    resp.hovered() || resp.has_focus(),
                );
            } else {
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, crate::t("Смотреть клип")));
            }
        } else if tex.is_some() {
            let hv = ui
                .ctx()
                .animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.12);
            pnt.circle_filled(
                tr.center(),
                13.0,
                Color32::from_black_alpha((120.0 + 80.0 * hv) as u8).gamma_multiply(k),
            );
            w::icon_hover_for(
                &cu,
                tr.center() + vec2(1.0, 0.0),
                '\u{e3d0}',
                14.0,
                Color32::WHITE.gamma_multiply(k),
                resp.id,
                resp.hovered() || resp.has_focus(),
            );
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if resp.on_hover_text(crate::t("Смотреть клип в плеере")).clicked() {
            match c.file().cloned() {
                Some(f) => open_path(&f),
                None => self.say_err(crate::t("Файл клипа не найден: его удалили или переместили.")),
            }
        }
        // подписи справа от кадра: три строки
        let x = tr.right() + 14.0;
        let tw = (r.right() - 12.0 - x).max(60.0);
        let text_clip = pnt.with_clip_rect(
            Rect::from_min_max(pos2(x, r.top()), pos2(r.right() - 12.0, r.bottom()))
                .intersect(ui.clip_rect()),
        );
        let rated = c.displayed_rating().is_some();
        let pending = self.eng.reviews.pending(&c.id);
        let cy = r.center().y + if !rated && !pending { 12. } else { 0. };
        let title = if c.title.trim().is_empty() {
            crate::t("Без названия").to_string()
        } else {
            c.library_title().into_owned()
        };
        let short_title = fit_text(&text_clip, &title, w::fb(w::T_HEAD), tw, false);
        text_clip.text(
            pos2(x, cy - 24.0),
            Align2::LEFT_CENTER,
            &short_title,
            w::fb(w::T_HEAD),
            fade(p.text),
        );
        let when = match (c.created.get(8..10), c.created.get(5..7), c.created.get(11..16)) {
            (Some(d), Some(m), Some(t)) => format!("{d}.{m} {t}"),
            _ => c.created.clone(),
        };
        let mark = c.moment_label().unwrap_or_default();
        let meta = [
            crate::kick::show(&c.login),
            crate::t(&c.source).to_owned(),
            media_duration(self.editor.library_duration(c)),
            mark.clone(),
            when,
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("  ·  ");
        let mut short_meta = fit_text(&text_clip, &meta, w::f(w::T_TEXT), tw, false);
        if short_meta != meta && !mark.is_empty() {
            short_meta = fit_text(
                &text_clip,
                &format!(
                    "{mark}  ·  {}  ·  {}",
                    media_duration(self.editor.library_duration(c)),
                    crate::kick::show(&c.login)
                ),
                w::f(w::T_TEXT),
                tw,
                false,
            );
        }
        if short_title != title || short_meta != meta {
            let info = Rect::from_min_max(pos2(x, r.top()), pos2(r.right(), cy + 10.0)).intersect(r);
            ui.interact(info, ui.scope_id().with("preview_text"), Sense::hover())
                .on_hover_text(format!("{title}\n{meta}"));
        }
        text_clip.text(
            pos2(x, cy),
            Align2::LEFT_CENTER,
            short_meta,
            w::f(w::T_TEXT),
            fade(p.muted),
        );
        if !rated {
            if pending {
                text_clip.text(
                    pos2(x, cy + 24.),
                    Align2::LEFT_CENTER,
                    crate::t("В очереди на оценку ИИ"),
                    w::f(w::T_HINT),
                    fade(p.muted),
                );
            }
            return;
        }
        let grade = c.rating_grade().to_string();
        let gc = fade(cards::rating_ink(w::grade_color(p, &grade), p.field));
        let score_area = Rect::from_min_max(pos2(x, cy + 10.), r.right_bottom());
        cards::grade_mark(
            &cu,
            pos2(x + 8.0, cy + 24.0),
            &grade,
            16.,
            gc,
            ui.scope_id().with(("preview-grade", &c.id)),
            cu.rect_contains_pointer(score_area),
        );
        let g = text_clip.layout_no_wrap(format!("{} {grade}", c.rating()), w::fb(w::T_TEXT), gc);
        let gw = g.size().x;
        text_clip.galley(pos2(x + 22.0, cy + 24.0 - g.size().y / 2.0), g, gc);
        self.score_button(ui, p, c, score_area, ui.scope_id().with("preview_score"));
        if let Some(review) = &c.neural_review {
            let tx = x + 22.0 + gw + 12.0;
            let text = fit_text(
                &text_clip,
                &crate::tf!("ИИ · {}", review.evidence()),
                w::f(w::T_HINT),
                (r.right() - tx - 14.).max(0.),
                false,
            );
            text_clip.text(
                pos2(tx, cy + 24.),
                Align2::LEFT_CENTER,
                text,
                w::f(w::T_HINT),
                fade(p.muted),
            );
        } else if !c.why.trim().is_empty() {
            // у слабого и среднего клипа сначала говорим, чего ему не хватило, потом разбор баллов
            let weak = crate::score::weak_points(&c.why);
            // «не хватило» тёплым цветом, разбор приглушённым; что не влезло до правого края, сворачивается в многоточие
            let (lead, rest) = if let Some(details) = (c.score > 0)
                .then(|| crate::score::sound_only_details(&c.why))
                .flatten()
            {
                (
                    String::new(),
                    format!("{} {}", crate::score::AUDIO_ONLY_EXPLANATION, details),
                )
            } else if c.score < 55 && !weak.is_empty() {
                (
                    crate::tf!("не хватило: {}", weak.join(", ")),
                    crate::tf!("  ·  разбор: {}", c.why.trim()),
                )
            } else {
                (String::new(), crate::tf!("за что: {}", c.why.trim()))
            };
            let mut tx = x + 22.0 + gw + 12.0;
            let right = r.right() - 14.0;
            let font = w::f(w::T_HINT);
            if !lead.is_empty() {
                let warm = fade(w::grade_color(p, "Средний"));
                let lead = fit_text(&text_clip, &lead, font.clone(), (right - tx).max(0.0), false);
                let g = text_clip.layout_no_wrap(lead, font.clone(), warm);
                let gw2 = g.size().x;
                text_clip.galley(pos2(tx, cy + 24.0 - g.size().y / 2.0), g, warm);
                tx += gw2;
            }
            if right - tx > 40.0 {
                let rest = fit_text(&text_clip, &rest, font.clone(), right - tx, false);
                let why = text_clip.layout_no_wrap(rest, font, fade(p.muted));
                text_clip.galley(pos2(tx, cy + 24.0 - why.size().y / 2.0), why, fade(p.muted));
            }
        }
        let _ = tw;
    }

    pub(super) fn open_compilation(&mut self, clips: Vec<Clip>) {
        match crate::compilation::Dialog::new(clips, &self.eng.cfg(), |id| self.editor.has_draft(id)) {
            Ok(dialog) => self.compilation_dlg = Some(dialog),
            Err(err) => self.say_err(err),
        }
    }

    pub(super) fn clip_kind(&self, c: &Clip) -> usize {
        if self.editor.has_draft(&c.id) {
            DRAFT
        } else if c.edited() {
            EDITED
        } else {
            ORIGINAL
        }
    }

    pub fn visible(&self, mode: usize) -> Vec<Clip> {
        self.lists[mode].moments.project(self.filtered_clips(mode)).clips
    }

    fn filtered_clips(&self, mode: usize) -> Vec<Clip> {
        let live = mode == 1;
        let s = self.store.lock().unwrap();
        let q = self.lists[mode]
            .search
            .trim()
            .trim_start_matches('@')
            .to_lowercase();
        let mut v: Vec<Clip> = library_clips(&s.clips, self.editor.recording_drafts())
            .filter(|c| {
                if live {
                    return c.source == "Эфир";
                }
                let ok_kind = self.lists[mode].kind == ALL || self.lists[mode].kind == self.clip_kind(c);
                let q_ok = q.is_empty()
                    || c.login.to_lowercase().contains(&q)
                    || c.title.to_lowercase().contains(&q)
                    || (c.edited() && c.library_title().to_lowercase().contains(&q));
                ok_kind && self.in_library(c, mode) && q_ok
            })
            .cloned()
            .collect();
        drop(s);
        if let Some((col, desc)) = self.lists[mode].sort {
            order::sort(&mut v, col, desc, mode, |c| self.editor.library_duration(c));
        }
        v
    }

    fn clip_grid(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        clips: &[Clip],
        li: usize,
        h: f32,
        decoration: &moments::Decorations,
    ) {
        let mut clicked = None;
        let mut mods = ui.input(|i| i.modifiers);
        cards::grid(ui, Id::unique(("grid", li)), clips.len(), h, |ui, i, rect| {
            let c = &clips[i];
            self.want_thumb(c);
            let name = c.library_title();
            let title = match (name.trim(), c.source.trim()) {
                ("", "") => crate::t("Без названия"),
                ("", source) => crate::t(source),
                (title, _) => title,
            };
            let source = if li == VIDEO_LIST {
                video::Filter::display(c)
            } else {
                crate::t(&c.source)
            };
            let meta = decoration.episode(c).map(str::to_owned).unwrap_or_else(|| {
                [crate::kick::show(&c.login), source.to_owned()]
                    .into_iter()
                    .filter(|v| !v.is_empty() && *v != title)
                    .collect::<Vec<_>>()
                    .join("  ·  ")
            });
            let grade = c.rating_grade();
            let pending = self.eng.reviews.pending(&c.id);
            let rated = c.displayed_rating().is_some();
            let score = if !rated {
                pending.then(|| (crate::t("ИИ…").to_string(), p.muted))
            } else {
                let score = if pending {
                    crate::tf!("ИИ… {}", c.rating())
                } else if c.neural_review.is_some() {
                    crate::tf!("ИИ · {}", c.rating())
                } else if crate::score::sound_only_details(&c.why).is_some() {
                    format!("♪ {}", c.rating())
                } else {
                    format!("{} {}", w::grade_icon(grade), c.rating())
                };
                Some((score, w::grade_color(p, grade)))
            };
            let is_selected = self.lists[li].sel.contains(&c.id);
            let (resp, score_rect) = cards::Card {
                id: ui.scope_id().with(("clip", li, &c.id)),
                title,
                meta: &meta,
                duration: self.editor.library_duration(c),
                selected: is_selected,
                score,
                viewer_mark: c.rest.get("viewer_mark").and_then(|v| v.as_bool()) == Some(true),
                multi_select: true,
                cover: match self.thumbs.get(&c.id) {
                    Some(Thumb::Ready(t, _)) => Some(t),
                    _ => None,
                },
            }
            .draw(ui, p, rect);
            if let Some(zone) = score_rect.filter(|_| rated) {
                self.score_button(ui, p, c, zone, resp.id);
            }
            let corner = cards::selection_zone(rect);
            let (_, handled) = self.moment_buttons(ui, p, c, li, rect, true, decoration);
            if !handled && resp.clicked() {
                let check = resp.interact_pointer_pos().is_some_and(|at| corner.contains(at));
                if check {
                    mods.command = true;
                }
                let keyboard = resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                clicked = Some((
                    i,
                    !mods.shift && !mods.command && (keyboard || (is_selected && resp.double_clicked())),
                ));
            }
            resp.context_menu(|ui| self.clip_menu(ui, c, li));
            if resp.hovered() {
                if ui.rect_contains_pointer(corner) {
                    resp.on_hover_text(if is_selected {
                        crate::t("Снять выделение")
                    } else {
                        crate::t("Добавить к выделению")
                    });
                } else {
                    resp.on_hover_ui(|ui| {
                        w::wrap(ui, p, title, w::T_TEXT, false);
                        let when = catalog_ui::date_label(&c.created);
                        if !when.is_empty() { w::label(ui, p, when, w::T_HINT, true); }
                        if rated { w::wrap(ui, p, c.rating_hint(), w::T_HINT, false); }
                        let tip = if c.project_id().is_some_and(|id| self.editor.has_draft(id)) {
                            crate::t("Двойной клик открывает готовый файл. Для работы с дорожками нажми правой кнопкой и выбери «Продолжить проект».")
                        } else { crate::t("Двойной клик — монтаж. Ctrl или Shift — выделить несколько.") };
                        w::wrap(ui, p, tip, w::T_HINT, true);
                    });
                }
            }
        });
        self.select_clips(clips, li, mods, clicked);
    }

    /// Both views act on the right-clicked item, even if a different clip
    /// was selected before the menu opened. Keep the output selected on return.
    fn clip_menu(&mut self, ui: &mut Ui, c: &Clip, li: usize) {
        let project = self.editor.linked_project(c);
        let mut open = None;
        let label = if project.is_some() {
            crate::t("Монтаж файла")
        } else {
            crate::t("Открыть в редакторе")
        };
        if let Some(source) = project
            && ui.fc_button(crate::t("Продолжить проект"))
                .on_hover_text(crate::t("Последняя правка из «В работе» со всеми фрагментами и дорожками. Готовое видео не изменится."))
                .clicked() {
            open = Some(source);
        }
        if ui
            .fc_button(label)
            .on_hover_text(if c.edited() {
                crate::t("Открыть готовое видео как один ролик")
            } else {
                crate::t("Открыть клип в редакторе")
            })
            .clicked()
        {
            open = Some(c.clone());
        }
        if ui.fc_button(crate::t("На рабочий стол…")).clicked() {
            self.pin_videos(std::slice::from_ref(c));
            ui.close();
        }
        if let Some(clip) = open {
            self.lists[li].sel = [c.id.clone()].into();
            self.lists[li].anchor = Some(c.id.clone());
            self.open_editor(Some(clip), self.now());
            ui.close();
        }
    }

    fn select_clips(
        &mut self,
        clips: &[Clip],
        li: usize,
        mods: egui::Modifiers,
        clicked: Option<(usize, bool)>,
    ) {
        if let Some((i, dbl)) = clicked {
            let id = clips[i].id.clone();
            let l = &mut self.lists[li];
            if dbl {
                l.sel = [id.clone()].into();
                let now = self.t_start.elapsed().as_secs_f64();
                self.open_editor(Some(clips[i].clone()), now);
                return;
            }
            if mods.shift {
                let a = l
                    .anchor
                    .as_ref()
                    .and_then(|a| clips.iter().position(|c| &c.id == a))
                    .unwrap_or(i);
                let (lo, hi) = (a.min(i), a.max(i));
                if !mods.command {
                    l.sel.clear();
                }
                for c in &clips[lo..=hi] {
                    l.sel.insert(c.id.clone());
                }
            } else if mods.command {
                if !l.sel.remove(&id) {
                    l.sel.insert(id.clone());
                }
                l.anchor = Some(id);
            } else {
                l.sel = [id.clone()].into();
                l.anchor = Some(id);
            }
        }
    }
}
