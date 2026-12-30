use super::*;
pub(super) struct Drag {
    index: Option<usize>,
    initial: Option<privacy::Area>,
    origin: Pos2,
    part: Part,
    at: f64,
}
impl EditorUi {
    pub(super) fn select_private(&mut self, i: usize) {
        let Some(area) = self.e.studio.privacy.areas.get(i) else {
            return;
        };
        let at = area.from;
        self.set_tool(BLUR_TOOL, 0.);
        self.tracks_sidebar_tab = 0;
        self.tracks_preview = 1;
        if self.large_preview == Some(0) {
            self.preview_mode(Some(1));
        }
        self.e.layer = None;
        self.studio.open_privacy = true;
        self.studio.private_edit = true;
        self.studio.selected = Some(i);
        self.seek_preview(at);
        if self.timeline_zoom > 1. {
            self.zoom_timeline(1., self.timeline_position(), None);
        }
    }
}

impl EditorUi {
    pub(in crate::editor_ui) fn studio_privacy(&mut self, ui: &mut Ui, p: &Pal) {
        if self.reveal_favorite(ui, Favorite::Privacy) {
            self.studio.open_privacy = true;
        }
        let count = self.e.studio.privacy.areas.len();
        let open = ui
            .horizontal_wrapped(|ui| {
                let open = disclosure(
                    ui,
                    p,
                    crate::t("Личные данные"),
                    &mut self.studio.open_privacy,
                    count > 0,
                );
                let (r, resp) = ui.allocate_exact_size(vec2(21., 24.), Sense::hover());
                ui.painter().circle_filled(r.center(), 9., p.danger);
                ui.painter()
                    .text(r.center(), Align2::CENTER_CENTER, "i", w::fb(14.), p.bg);
                resp.on_hover_text(privacy::WARNING);
                open
            })
            .inner;
        if !open {
            self.studio.private_edit = false;
            self.studio.private_drag = None;
            return;
        }
        self.favorite_detail(ui, Favorite::Privacy);
        w::wrap(ui, p, privacy::WARNING, w::T_HINT, true);
        self.first_tip(ui, p, "privacy", crate::t("Отметь, что скрыть, и нажми «Найти данные». Пропущенный участок можно закрыть своей маской."));
        let options = &mut self.studio.privacy;
        ui.horizontal_wrapped(|ui| {
            for (enabled, kind) in options.enabled.iter_mut().zip(privacy::CATEGORIES) {
                w::check(ui, p, enabled, kind.label());
            }
        });
        if options.enabled[privacy::Kind::Phrase as usize] {
            w::input(
                ui,
                p,
                &mut options.custom,
                "Слова или фразы через запятую",
                ui.available_width(),
            );
        }
        let mut sensitivity = options.sensitivity as f64;
        if number(
            ui,
            p,
            crate::t("Чувствительность"),
            &mut sensitivity,
            0.,
            100.,
            1.,
            " %",
        ) {
            options.sensitivity = sensitivity as u8;
        }
        if options.has_text() {
            w::wrap(
                ui,
                p,
                crate::t("Windows OCR работает локально. В проекте сохраняются маски без распознанного текста."),
                w::T_HINT,
                true,
            );
        }
        let shield = &mut self.e.studio.privacy;
        combo(
            ui,
            p,
            crate::t("Скрыть"),
            &mut shield.style,
            &[
                (privacy::Style::Blur, crate::t("Размытием")),
                (privacy::Style::Mosaic, crate::t("Мозаикой")),
                (privacy::Style::Fill, crate::t("Чёрной заливкой")),
            ],
        );
        if shield.style != privacy::Style::Fill {
            number(ui, p, crate::t("Сила"), &mut shield.strength, 1., 100., 1., " %");
        }
        number(ui, p, crate::t("Отступ"), &mut options.pad, 0., 80., 1., crate::t(" пкс"));
        number(
            ui,
            p,
            crate::t("До появления"),
            &mut options.before,
            0.,
            5.,
            0.05,
            crate::t(" с"),
        );
        number(
            ui,
            p,
            crate::t("После исчезновения"),
            &mut options.after,
            0.,
            5.,
            0.05,
            crate::t(" с"),
        );
        let ocr = options.has_text();
        let (from, to) = self.scope(ui, p, Task::Privacy);
        let ready = self.studio_progress(ui, p, Task::Privacy, ocr);
        ui.horizontal_wrapped(|ui| {
            if btn_if(ui, p, crate::t("Найти данные"), Kind::Accent, ready && from < to).clicked()
            {
                let options = self.studio.privacy.clone();
                self.studio_start(Task::Privacy, ocr, move |e, work| {
                    privacy::scan(e, from, to, &options, work)
                        .map(|found| Outcome::Privacy(from, to, found))
                });
            }
            if btn_if(ui, p, crate::t("Своя маска"), Kind::Soft, self.e.dur > 0.).clicked() {
                self.add_private([0.24, 0.43, 0.76, 0.57], self.player.now_pos());
            }
        });
        if w::check(
            ui,
            p,
            &mut self.studio.private_edit,
            "Править маски на результате",
        )
        .changed()
        {
            self.studio.private_drag = None;
            if self.studio.private_edit {
                self.e.layer = None;
                self.tracks_preview = 1;
                if self.large_preview == Some(0) {
                    self.preview_mode(Some(1));
                }
            }
        }
        if self.studio.private_edit {
            w::wrap(
                ui,
                p,
                crate::t("Обведи участок на результате или потяни за край маски. Поправка действует на всей её траектории."),
                w::T_HINT,
                true,
            );
        }
        self.private_controls(ui, p);
        w::line(ui, p);
    }

    fn add_private(&mut self, rect: Rect4, at: f64) {
        if self.e.dur <= 0. {
            return;
        }
        let at = at.clamp(0., (self.e.dur - 0.1).max(0.));
        let end = if self.e.b > at { self.e.b } else { self.e.dur };
        let mut area = privacy::Area::custom(rect, at, (at + 3.).min(end));
        area.layout = Some(self.e.privacy_layout());
        let list = &mut self.e.studio.privacy.areas;
        let index = list.partition_point(|a| a.from <= at);
        list.insert(index, area);
        self.select_private(index);
    }
    fn private_controls(&mut self, ui: &mut Ui, p: &Pal) {
        let count = self.e.studio.privacy.areas.len();
        if count == 0 {
            self.studio.selected = None;
            return;
        }
        let idx = self.studio.selected.unwrap_or(0).min(count - 1);
        let area = &self.e.studio.privacy.areas[idx];
        w::label(
            ui,
            p,
            crate::tf!("{} из {} · {}", idx + 1, count, area.kind.label()),
            w::T_HINT,
            false,
        );
        let mut range = (area.from, area.to);
        let layout = self.e.privacy_layout();
        if area.layout.as_ref() != Some(&layout) {
            ui.add(egui::Label::new(egui::RichText::new(
                crate::t("Проверь положение маски на всём отрезке. После изменения кадра она может не закрывать данные.")
            ).font(w::f(w::T_HINT)).color(p.danger)).wrap());
            ui.horizontal_wrapped(|ui| {
                if w::button(ui, p, "К маске", Kind::Soft).clicked() {
                    self.select_private(idx);
                }
                if w::button(ui, p, "Маска проверена", Kind::Soft).clicked() {
                    self.e.confirm_private_mask(idx);
                }
            });
        } else if let Some(next) = self.e.studio.privacy.areas.iter().position(|a| {
            a.from < self.e.b && a.to > self.e.a && a.layout.as_ref() != Some(&layout)
        }) && w::button(ui, p, "К непроверенной маске", Kind::Soft).clicked()
        {
            self.select_private(next);
        }
        let mut remove = false;
        let mut merge = false;
        ui.horizontal_wrapped(|ui| {
            let required = ["Назад", "Показать", "Вперёд"].iter()
                .map(|s| w::button_width(ui, s)).sum::<f32>() + 2. * ui.spacing().item_spacing.x;
            let compact = required > ui.available_width();
            if w::button_dim(ui, p, "Назад", Kind::Soft, idx > 0, compact).clicked() {
                self.select_private(idx.saturating_sub(1));
            }
            if w::button(ui, p, "Показать", Kind::Soft).clicked() {
                self.select_private(idx);
            }
            if w::button_dim(ui, p, "Вперёд", Kind::Soft, idx + 1 < count, compact).clicked() {
                self.select_private(idx + 1);
            }
        });
        let min = 0.034f64.min(self.e.dur.max(0.));
        let hi = (range.1 - min).max(0.);
        let lo = (range.0 + min).min(self.e.dur);
        for (title, v, start, end) in [
            (crate::t("С"), &mut range.0, 0., hi),
            (crate::t("До"), &mut range.1, lo, self.e.dur),
        ] {
            ui.horizontal_wrapped(|ui| {
                w::form_label(ui, p, title, 28., true);
                w::stepper(ui, p, v, 0.1, start, end, 2, crate::t(" с"));
                let compact = ui.available_rect_before_wrap().width() < w::button_width(ui, "Здесь");
                if w::button_compact(ui, p, "Здесь", Kind::Soft, compact).clicked() {
                    *v = self.player.now_pos().clamp(start, end);
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            merge = btn_if(
                ui,
                p,
                crate::t("Объединить со следующей"),
                Kind::Soft,
                idx + 1 < count,
            )
            .clicked();
            remove = w::button(ui, p, "Удалить маску", Kind::Ghost).clicked();
        });
        let masks = &mut self.e.studio.privacy;
        if remove {
            masks.areas.remove(idx);
            self.studio.selected = masks.areas.len().checked_sub(1).map(|i| idx.min(i));
            self.studio.private_drag = None;
        } else if merge {
            masks.merge_next(idx);
        } else if range != (masks.areas[idx].from, masks.areas[idx].to) {
            let mut edited = masks.areas.remove(idx);
            edited.from = range.0;
            edited.to = range.1;
            edited.edited = true;
            let new = masks.areas.partition_point(|a| a.from <= edited.from);
            masks.areas.insert(new, edited);
            self.studio.selected = Some(new);
        }
    }

    pub(in crate::editor_ui) fn private_canvas(
        &mut self,
        ui: &Ui,
        p: &Pal,
        r: Rect,
        resp: &egui::Response,
        at: f64,
    ) {
        let painter = ui.painter_at(r);
        let point = |x: f64, y: f64| r.min + vec2(x as f32 * r.width(), y as f32 * r.height());
        let screen = |q: Rect4| Rect::from_two_pos(point(q[0], q[1]), point(q[2], q[3]));
        let norm = |q: Rect| {
            [
                ((q.left() - r.left()) / r.width()).clamp(0., 1.) as f64,
                ((q.top() - r.top()) / r.height()).clamp(0., 1.) as f64,
                ((q.right() - r.left()) / r.width()).clamp(0., 1.) as f64,
                ((q.bottom() - r.top()) / r.height()).clamp(0., 1.) as f64,
            ]
        };
        let list = &self.e.studio.privacy.areas;
        let selected = self
            .studio
            .selected
            .filter(|i| list.get(*i).is_some_and(|a| a.active(at).is_some()));
        let hit = |pos: Pos2| {
            if let Some(i) = selected
                && let Some(rect) = list[i].active(at)
                && let Some(part) = overlays::region_part(screen(rect), pos)
            {
                return Some((i, part));
            }
            list.iter().enumerate().rev().find_map(|(i, a)| {
                screen(a.active(at)?)
                    .contains(pos)
                    .then_some((i, Part::Body))
            })
        };
        let hovered = resp.hover_pos().and_then(hit);
        let (pressed, down, cursor, origin) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.primary_down(),
                i.pointer.interact_pos(),
                i.pointer.press_origin(),
            )
        });
        if ((pressed && resp.is_pointer_button_down_on())
            || (resp.drag_started() && self.studio.private_drag.is_none()))
            && let Some(pos) = origin.or(cursor).filter(|pos| r.contains(*pos))
        {
            let (index, part) = hit(pos).map_or((None, Part::Body), |(i, part)| (Some(i), part));
            self.studio.private_drag = Some(Drag {
                index,
                initial: index.map(|i| list[i].clone()),
                origin: pos,
                part,
                at,
            });
            self.studio.selected = index;
            if self.watching() {
                self.seek_preview(at);
            }
        }
        let release = !down || resp.drag_stopped();
        if let (Some(d), Some(pos)) = (&self.studio.private_drag, cursor) {
            let pos = pos.clamp(r.min, r.max);
            if let Some(i) = d.index {
                if let Some(initial) = &d.initial
                    && let Some(old) = initial.active(d.at)
                    && let Some(mask) = self.e.studio.privacy.areas.get_mut(i)
                    && pos.distance(d.origin) > 0.1
                {
                    let rect = overlays::region_drag(screen(old), d.part, pos - d.origin, r);
                    mask.clone_from(initial);
                    mask.adjust(d.at, norm(rect));
                }
            } else {
                let draft = Rect::from_two_pos(d.origin, pos);
                if draft.width() >= 5. && draft.height() >= 5. {
                    if release {
                        self.add_private(norm(draft), d.at);
                    } else {
                        painter.rect_filled(draft, 0., p.accent.gamma_multiply(0.23));
                        frame_stroke(&painter, draft, p.accent, 1.5);
                    }
                }
            }
            ui.ctx().request_repaint();
        }
        if release {
            self.studio.private_drag = None;
        }
        if !self.watching()
            && let Some(q) = self
                .studio
                .selected
                .and_then(|i| self.e.studio.privacy.areas.get(i))
                .and_then(|a| a.active(at))
        {
            let rect = screen(q);
            frame_stroke(&painter, rect, p.accent, 1.5);
            for (i, c) in [
                rect.left_top(),
                rect.right_top(),
                rect.left_bottom(),
                rect.right_bottom(),
            ]
            .into_iter()
            .enumerate()
            {
                handle(
                    &painter,
                    c,
                    vec2(8., 8.),
                    p,
                    hovered.is_some_and(|(_, part)| part == Part::Corner(i)),
                );
            }
        }
        if resp.hovered() || self.studio.private_drag.is_some() {
            ui.ctx().set_cursor_icon(
                match self
                    .studio
                    .private_drag
                    .as_ref()
                    .and_then(|d| d.index.map(|_| d.part))
                    .or_else(|| hovered.map(|h| h.1))
                {
                    Some(Part::Body) if down => egui::CursorIcon::Grabbing,
                    Some(Part::Body) => egui::CursorIcon::Grab,
                    Some(Part::Corner(0 | 3)) => egui::CursorIcon::ResizeNwSe,
                    Some(Part::Corner(_)) => egui::CursorIcon::ResizeNeSw,
                    Some(Part::Edge(0 | 1)) => egui::CursorIcon::ResizeHorizontal,
                    Some(Part::Edge(_)) => egui::CursorIcon::ResizeVertical,
                    None => egui::CursorIcon::Crosshair,
                },
            );
        }
    }
}
