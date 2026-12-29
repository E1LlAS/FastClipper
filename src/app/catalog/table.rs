//! Layout and input handling for the sortable library list.
use super::*;

const ROW_HEIGHT: f32 = 42.;
type Column = (Col, &'static str, f32);
struct Columns {
    fields: Vec<Column>,
    gutter: f32,
}

impl Columns {
    fn new(full: f32, li: usize, p: &Pal) -> Self {
        let live = li == 1;
        let mut cols: Vec<Column> = {
            let small = full < 760.;
            let mut fields = vec![
                (Col::Title, crate::t("Название"), 0.),
                (
                    Col::Login,
                    if li == VIDEO_LIST {
                        crate::t("Автор")
                    } else {
                        crate::t("Стример")
                    },
                    if small { 93. } else { 132. },
                ),
            ];
            if !live {
                fields.push((Col::Source, crate::t("Источник"), if small { 84. } else { 118. }));
            }
            fields.push((Col::Score, crate::t("Оценка"), if full < 900. { 96. } else { 140. }));
            fields.push((Col::Dur, crate::t("Длина"), 70.));
            fields.push((Col::Created, crate::t("Когда"), 99.));
            fields
        };
        let fixed: f32 = cols.iter().map(|c| c.2).sum();
        let (gutter, margin) = if p.glass { (20., 43.) } else { (10., 24.) };
        let tw = (full - fixed - margin).max(122.);

        cols[0].2 = tw;
        Self { fields: cols, gutter }
    }
    fn header(&self, inner: &mut Ui, p: &Pal, li: usize, list: &mut ClipList) {
        // заголовки
        let (hr, _) = inner.allocate_exact_size(vec2(inner.available_width(), 32.0), Sense::hover());
        cards::table_heading(inner, p, hr);
        let mut x = hr.left() + self.gutter;
        for c in &self.fields {
            let r = Rect::from_min_size(pos2(x, hr.top()), vec2(c.2, hr.height()));
            let resp = inner.interact(r, Id::unique(("head", li, c.1)), Sense::click());
            let arrow = list
                .sort
                .and_then(|(key, desc)| (key == c.0).then_some(if desc { '\u{e136}' } else { '\u{e13c}' }));
            let right = p.glass && matches!(c.0, Col::Dur | Col::Created);
            let (at, align) = if right {
                (r.right_center() - vec2(8., 0.), Align2::RIGHT_CENTER)
            } else {
                (r.left_center() + vec2(4., 0.), Align2::LEFT_CENTER)
            };
            let ink = if resp.hovered() || (p.glass && arrow.is_some()) {
                p.text
            } else {
                p.muted
            };
            let font = w::fb(w::T_HINT);
            let tr = if let Some(glyph) = arrow {
                // Reserve the original string width, including its two spaces. Only the caret moves.
                let full = inner
                    .painter()
                    .layout_no_wrap(format!("{}  {glyph}", c.1), font.clone(), ink);
                let tr = align.anchor_size(at, full.size());
                let width = full
                    .rows
                    .first()
                    .and_then(|row| row.glyphs.last())
                    .map_or(font.size, |last| full.size().x - last.pos.x);
                inner
                    .painter()
                    .text(tr.left_center(), Align2::LEFT_CENTER, c.1, font.clone(), ink);
                w::icon_hover_for(
                    inner,
                    tr.right_center() - vec2(width * 0.5, 0.),
                    glyph,
                    font.size,
                    ink,
                    resp.id.with("sort"),
                    resp.hovered() || resp.has_focus(),
                );
                tr
            } else {
                inner.painter().text(at, align, c.1, font, ink)
            };
            // у оценки рядом знак вопроса: наведи на заголовок, и подсказка покажет шкалу и за что даются баллы
            let resp = if c.0 == Col::Score {
                w::help_at(
                    inner,
                    p,
                    pos2(tr.right() + 13.0, r.center().y),
                    resp.id,
                    resp.hovered(),
                );
                resp.on_hover_text(crate::tf!(
                    "Оценка клипа от 0 до 100.\n{SCALE_TEXT}\n\nНажми на заголовок для сортировки.",
                    SCALE_TEXT = crate::t(SCALE_TEXT)
                ))
            } else {
                resp
            };
            if resp.clicked() {
                list.sort = next_sort(list.sort, c.0);
            }
            if resp.hovered() {
                inner.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            x += c.2;
        }
    }
}

fn next_sort(current: Option<(Col, bool)>, key: Col) -> Option<(Col, bool)> {
    let num = matches!(key, Col::Score | Col::Dur | Col::Created);
    match current {
        Some((k, d)) if k == key && d == num => Some((k, !d)),
        Some((k, _)) if k == key => None,
        _ => Some((key, num)),
    }
}

impl App {
    pub(super) fn table(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        clips: &[Clip],
        li: usize,
        h: f32,
        decoration: &moments::Decorations,
    ) {
        let full = ui.available_width();
        let (outer, _) = ui.allocate_exact_size(vec2(full, h.max(120.0)), Sense::hover());
        if !clips.is_empty() && !p.glass {
            ui.painter().rect_filled(outer, CornerRadius::same(12), p.field);
        }
        let mut inner = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(outer.shrink(6.0))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        if clips.is_empty() {
            self.empty_library(&mut inner, p, li);
            return;
        }

        let columns = Columns::new(full, li, p);
        columns.header(&mut inner, p, li, &mut self.lists[li]);
        let mods = inner.input(|i| i.modifiers);
        let mut clicked: Option<(usize, bool)> = None;
        egui::ScrollArea::vertical()
            .id_salt(("clips", li))
            .auto_shrink([false, false])
            .show_rows(&mut inner, ROW_HEIGHT, clips.len(), |ui, range| {
                for i in range {
                    let row = TableRow {
                        p,
                        li,
                        c: &clips[i],
                        decoration,
                    };
                    if let Some(open) = row.show(self, ui, &columns, i, i + 1 == clips.len(), mods) {
                        clicked = Some((i, open));
                    }
                }
            });
        self.select_clips(clips, li, mods, clicked);
    }
}

struct TableRow<'a> {
    p: &'a Pal,
    li: usize,
    c: &'a Clip,
    decoration: &'a moments::Decorations,
}

impl TableRow<'_> {
    fn show(
        &self,
        app: &mut App,
        ui: &mut Ui,
        columns: &Columns,
        i: usize,
        last: bool,
        mods: egui::Modifiers,
    ) -> Option<bool> {
        let (p, li, c, decoration) = (self.p, self.li, self.c, self.decoration);
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
        let selected = app.lists[li].sel.contains(&c.id);

        let (bg, secondary) = self.background(ui, &resp, selected, i, last);
        let mut x = r.left() + columns.gutter;
        let mut handled = false;
        for &(kind, _, width) in &columns.fields {
            let mut cell = Rect::from_min_size(pos2(x, r.top()), vec2(width - 8., r.height()));
            x += width;
            if kind == Col::Score {
                self.score(app, ui, &resp, cell, bg, secondary);
                if c.displayed_rating().is_some() {
                    app.score_button(ui, p, c, cell, ui.scope_id().with(("score-cell", li)));
                }
                continue;
            }
            if kind == Col::Title {
                let (reserve, activated) = app.moment_buttons(ui, p, c, li, cell, false, decoration);
                cell.max.x -= reserve;
                handled = activated;
                if cell.width() >= 110. {
                    cell.min.x = self.thumbnail(app, ui, &resp, cell);
                }
            }
            self.text(app, ui, &resp, cell, kind, secondary);
        }
        let clicked = resp.clicked();
        resp.context_menu(|ui| app.clip_menu(ui, c, li));
        if !handled
            && !mods.shift
            && !mods.command
            && ((selected && resp.double_clicked())
                || (resp.has_focus() && ui.input(|i| i.key_pressed(Key::Enter))))
        {
            Some(true)
        } else {
            (!handled && clicked).then_some(false)
        }
    }

    fn background(
        &self,
        ui: &Ui,
        resp: &egui::Response,
        selected: bool,
        i: usize,
        last: bool,
    ) -> (Color32, Color32) {
        let (p, li, c) = (self.p, self.li, self.c);
        let r = resp.rect;
        if p.glass {
            let ink = cards::table_row(ui, p, resp, selected, last);
            (ink.limit, ink.secondary)
        } else {
            let id = ui.scope_id().with(("row", li, &c.id));
            let hov = w::glide(ui, id.with("hv"), f32::from(resp.hovered()), 0.1);
            let sel_t = w::glide(ui, id.with("sl"), f32::from(selected), 0.13);
            let base = if i % 2 == 1 { p.stripe } else { p.field };
            let bg = w::lerp(w::lerp(base, p.soft_hover, hov * 0.8), p.sel, sel_t);
            ui.painter()
                .rect_filled(r.shrink2(vec2(0.0, 1.5)), CornerRadius::same(8), bg);
            if sel_t > 0.01 {
                let bar = Rect::from_min_size(
                    pos2(r.left() + 1.0, r.top() + 9.0),
                    vec2(3.0, (r.height() - 18.0) * sel_t),
                );
                ui.painter().rect_filled(bar, CornerRadius::same(2), p.accent);
            }
            (bg, p.muted)
        }
    }

    fn thumbnail(&self, app: &mut App, ui: &Ui, resp: &egui::Response, cell: Rect) -> f32 {
        let (p, c) = (self.p, self.c);
        app.want_thumb(c);
        let media = clip_table_thumb_rect(cell);
        let painter = ui.painter().with_clip_rect(cell.intersect(ui.clip_rect()));
        painter.rect_filled(media, CornerRadius::same(5), Color32::BLACK);
        if let Some(Thumb::Ready(t, _)) = app.thumbs.get(&c.id) {
            let sz = t.size_vec2();
            let fitted = Rect::from_center_size(
                media.center(),
                sz * (media.width() / sz.x.max(1.0)).min(media.height() / sz.y.max(1.0)),
            );
            egui::Image::new((t.id(), fitted.size()))
                .corner_radius(5)
                .paint_at(ui, fitted);
        } else {
            let failed = matches!(app.thumbs.get(&c.id), Some(Thumb::Failed(_)));
            let icon_ink = if p.glass { Color32::from_gray(224) } else { p.muted };
            w::icon_hover_for(
                ui,
                media.center(),
                if failed { '\u{eae0}' } else { '\u{e3d0}' },
                14.0,
                icon_ink,
                resp.id.with(("media", &c.id)),
                resp.hovered() || resp.has_focus(),
            );
            if failed {
                ui.ctx().request_repaint_after(std::time::Duration::from_secs(15));
            }
        }
        media.right() + 5.0
    }

    fn score(&self, app: &App, ui: &Ui, resp: &egui::Response, cell: Rect, bg: Color32, secondary: Color32) {
        let (p, c) = (self.p, self.c);

        let pending = app.eng.reviews.pending(&c.id);
        let viewer_mark = c.rest.get("viewer_mark").and_then(|v| v.as_bool()) == Some(true);
        let grade = c.rating_grade().to_string();
        let gc = cards::rating_ink(w::grade_color(p, &grade), bg);
        // иконка, число и слово стоят в своих местах: числа в столбце не прыгают
        let pnt = ui.painter().with_clip_rect(cell.intersect(ui.clip_rect()));
        let cy = cell.center().y;
        if c.displayed_rating().is_none() {
            let status = if pending {
                crate::t("В очереди ИИ")
            } else if viewer_mark {
                crate::t("Метка чата")
            } else {
                "—"
            };
            pnt.text(
                pos2(cell.left() + if p.glass { 4. } else { 5. }, cy),
                Align2::LEFT_CENTER,
                status,
                w::f(w::T_HINT),
                secondary,
            );
        } else {
            let label = if viewer_mark {
                crate::t("Метка чата")
            } else if pending {
                crate::t("В очереди ИИ")
            } else if c.neural_review.is_some() {
                crate::t("Оценка ИИ")
            } else if c.score > 0 && crate::score::sound_only_details(&c.why).is_some() {
                crate::t("Только звук")
            } else {
                ""
            };
            if p.glass {
                cards::score_cell(
                    ui,
                    resp,
                    cell,
                    &grade,
                    &c.rating().to_string(),
                    label,
                    (gc, secondary),
                );
            } else {
                let score_y = if !label.is_empty() { cy - 7.0 } else { cy };
                cards::grade_mark(
                    ui,
                    pos2(cell.left() + 13.0, score_y),
                    &grade,
                    17.,
                    gc,
                    resp.id.with(("grade", &c.id)),
                    resp.hovered() || resp.has_focus(),
                );
                pnt.text(
                    pos2(cell.left() + 30.0, score_y),
                    Align2::LEFT_CENTER,
                    c.rating().to_string(),
                    w::fb(w::T_TEXT),
                    gc,
                );
                if cell.width() >= 122. {
                    pnt.text(
                        pos2(cell.left() + 60.0, score_y),
                        Align2::LEFT_CENTER,
                        &grade,
                        w::f(w::T_HINT),
                        gc,
                    );
                }
                if !label.is_empty() {
                    pnt.text(
                        pos2(cell.left() + 6.0, cy + 10.0),
                        Align2::LEFT_CENTER,
                        label,
                        w::f(w::T_HINT),
                        p.muted,
                    );
                }
            }
        }
    }

    fn text(&self, app: &App, ui: &Ui, resp: &egui::Response, cell: Rect, col: Col, secondary: Color32) {
        let (p, c, li, decoration) = (self.p, self.c, self.li, self.decoration);
        let (text, color, font) = match col {
            Col::Score => return,
            Col::Login => (
                if c.login.is_empty() {
                    "—".into()
                } else {
                    fit_text(
                        ui.painter(),
                        &crate::kick::show(&c.login),
                        w::f(w::T_TEXT),
                        cell.width() - 6.,
                        false,
                    )
                },
                p.text,
                w::f(w::T_TEXT),
            ),
            Col::Source => {
                let name = match c.source.as_str() {
                    _ if li == VIDEO_LIST => video::Filter::display(c),
                    "Полная запись" if c.url.is_empty() => crate::t("Файл"),
                    "Полная запись" | "Запись стрима" => crate::t("Запись"),
                    "Клип зрителей" if cell.width() < 102.0 => crate::t("Зрители"),
                    _ => crate::t(&c.source),
                };
                (
                    fit_text(ui.painter(), name, w::f(w::T_TEXT), cell.width() - 6., false),
                    secondary,
                    w::f(w::T_TEXT),
                )
            }
            Col::Title => {
                let font = if p.glass {
                    w::fb(w::T_TEXT)
                } else {
                    w::f(w::T_TEXT)
                };
                let name = c.library_title();
                let title = fit_text(ui.painter(), &name, font.clone(), cell.width() - 10.0, true);
                if title != name && ui.rect_contains_pointer(cell) {
                    resp.clone().on_hover_text(name.as_ref());
                }
                (title, p.text, font)
            }
            Col::Dur => (
                media_duration(app.editor.library_duration(c)),
                secondary,
                w::f(w::T_TEXT),
            ),
            Col::Created => (
                match (c.created.get(8..10), c.created.get(5..7), c.created.get(11..16)) {
                    (Some(d), Some(m), Some(t)) => format!("{d}.{m} {t}"),
                    _ => c.created.clone(),
                },
                secondary,
                w::f(w::T_HINT),
            ),
        };
        let galley = ui.painter().layout(text, font, color, f32::INFINITY);
        let painter = ui.painter().with_clip_rect(cell.intersect(ui.clip_rect()));
        let label = if col == Col::Title {
            match (decoration.episode(c), c.moment_label()) {
                (Some(episode), Some(time)) => Some(format!("{episode} · {time}")),
                (Some(episode), None) => Some(episode.to_owned()),
                (_, time) => time,
            }
        } else {
            None
        };
        let tx = if p.glass && matches!(col, Col::Dur | Col::Created) {
            cell.right() - galley.size().x
        } else {
            cell.left() + 4.
        };
        painter.galley(
            pos2(
                tx,
                cell.center().y - galley.size().y / 2.0 - if label.is_some() { 8.0 } else { 0.0 },
            ),
            galley,
            color,
        );
        if let Some(mark) = label {
            let text = mark
                .replace("Момент эфира ", "")
                .replace("Момент в записи ", "")
                .replace("Начало в записи ", "С ");
            let short = fit_text(&painter, &text, w::f(w::T_HINT), cell.width() - 8.0, false);
            if ui.rect_contains_pointer(cell) {
                resp.clone().on_hover_text(mark);
            }
            painter.text(
                pos2(cell.left() + 4.0, cell.center().y + 9.0),
                Align2::LEFT_CENTER,
                short,
                w::f(w::T_HINT),
                secondary,
            );
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn header_order_uses_numeric_or_text_direction_then_reverses_then_clears() {
        for col in [
            Col::Score,
            Col::Login,
            Col::Title,
            Col::Source,
            Col::Dur,
            Col::Created,
        ] {
            let first = matches!(col, Col::Score | Col::Dur | Col::Created);
            let order = next_sort(None, col);
            assert!(order == Some((col, first)));
            let reversed = next_sort(order, col);
            assert!(reversed == Some((col, !first)));
            assert!(next_sort(reversed, col).is_none());
        }
    }
}
