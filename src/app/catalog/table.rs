//! Layout and input handling for the sortable library list.
use super::*;

const ROW_HEIGHT: f32 = 42.;
const SELECT_GUTTER: f32 = 32.;
const CELL_PAD: f32 = 4.;
type Column = (Col, &'static str, f32);

fn column_content(row: Rect, x: f32, width: f32) -> Rect {
    Rect::from_min_size(
        pos2(x + CELL_PAD, row.top()),
        vec2((width - 2. * CELL_PAD).max(0.), row.height()),
    )
}

// The preview is a separate visual column. The title heading follows the
// text both with and without thumbnails, including while they are loading.
fn title_start(cell: Rect) -> f32 {
    if cell.width() >= 232. { clip_table_thumb_rect(cell).right() + 9. } else { cell.left() }
}

fn duration_label(paint: &egui::Painter, seconds: f64, width: f32) -> (String, egui::FontId) {
    let text = media_duration(seconds);
    for size in [w::T_TEXT, w::T_HINT] {
        let font = w::f(size);
        if paint.layout_no_wrap(text.clone(), font.clone(), egui::Color32::WHITE).size().x <= width {
            return (text, font);
        }
    }
    // On the narrowest rows keep the hours on their own line. Losing a
    // leading digit would make a recording look like a short clip.
    if let Some((hours, rest)) = text.split_once(':') && rest.contains(':') {
        return (format!("{hours} {}\n{rest}", crate::t("ч")), w::f(w::T_HINT));
    }
    (text, w::f(w::T_HINT))
}

struct Columns {
    fields: Vec<Column>,
    gutter: f32,
}

impl Columns {
    fn new(full: f32, li: usize, p: &Pal) -> Self {
        let live = li == 1;
        let mut cols: Vec<Column> = {
            // Grow secondary fields gradually. Crossing a window threshold
            // must not suddenly remove two words from the clip title.
            let extra = ((full - 736.) / 260.).clamp(0., 1.);
            let span = |compact: f32, wide: f32| compact + extra * (wide - compact);
            let mut fields = vec![
                (Col::Title, crate::t("Название"), 0.),
                (
                    Col::Login,
                    if li == VIDEO_LIST {
                        crate::t("Автор")
                    } else {
                        crate::t("Стример")
                    },
                    span(101., 138.),
                ),
            ];
            if !live {
                fields.push((Col::Source, crate::t("Источник"), span(74., 112.)));
            }
            fields.push((Col::Score, crate::t("Оценка"), span(124., 132.)));
            fields.push((Col::Dur, crate::t("Длина"), span(54., 70.)));
            fields.push((Col::Created, crate::t("Когда"), span(66., 99.)));
            fields
        };
        let fixed: f32 = cols.iter().map(|c| c.2).sum();
        // Keep titles and headers fixed when the first row is selected.
        let gutter = SELECT_GUTTER;
        let margin = gutter + if p.glass { 23. } else { 14. };
        // Labels can elide, but a score, its origin and the timestamps have
        // to be readable. Allocate their minimum widths before sharing slack.
        let body = (full - margin).max(0.);
        let room = ((full - 400.) / 240.).clamp(0., 1.);
        let minimum = |key| match key {
            Col::Score => 82. + 42. * room,
            Col::Dur => 44.,
            Col::Created => 44.,
            Col::Login => 31. + 36. * room,
            Col::Source => 22. + 24. * room,
            Col::Title => 0.,
        };
        let reserved: f32 = cols.iter().map(|c| minimum(c.0)).sum();
        let title = (body * 0.40).clamp(122., 270.).min((body - reserved).max(0.));
        let scale = ((body - title - reserved) / (fixed - reserved)).clamp(0., 1.);
        let available = (body / reserved).min(1.);
        for (key, _, width) in &mut cols[1..] {
            let min = minimum(*key);
            *width = (min * available + (*width - min) * scale).floor();
        }
        cols[0].2 = body - cols[1..].iter().map(|field| field.2).sum::<f32>();
        Self { fields: cols, gutter }
    }
    fn header(&self, inner: &mut Ui, p: &Pal, li: usize, list: &mut ClipList) {
        // заголовки
        let (hr, _) = inner.allocate_exact_size(vec2(inner.available_width(), 32.0), Sense::hover());
        cards::table_heading(inner, p, hr);
        let mut x = hr.left() + self.gutter;
        for c in &self.fields {
            let r = Rect::from_min_size(pos2(x, hr.top()), vec2(c.2, hr.height()));
            let resp = inner.interact(r, Id::unique(("head", li, c.1)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let arrow = list
                .sort
                .and_then(|(key, desc)| (key == c.0).then_some(if desc { '\u{e136}' } else { '\u{e13c}' }));
            let mut content = column_content(hr, x, c.2);
            if c.0 == Col::Title {
                content.min.x = title_start(content);
            }
            let at = content.left_center();
            let ink = if resp.hovered() || (p.glass && arrow.is_some()) {
                p.text
            } else {
                p.muted
            };
            let font = w::fb(w::T_HINT);
            let help_width = if c.0 == Col::Score { 22. } else { 0. };
            let arrow_width = if arrow.is_some() { font.size + 3. } else { 0. };
            let room = (content.width() - help_width - arrow_width).max(0.);
            let caption = fit_text(inner.painter(), c.1, font.clone(), room, false);
            let resp = if caption != c.1 && c.0 != Col::Score { resp.on_hover_text(c.1) } else { resp };
            let label = inner.painter().layout_no_wrap(caption, font.clone(), ink);
            let end = at.x + label.size().x + arrow_width;
            cards::column_text(inner.painter(), at, label, ink);
            if let Some(glyph) = arrow {
                w::icon_hover_for(
                    inner,
                    pos2(end - font.size * 0.5, at.y),
                    glyph,
                    font.size,
                    ink,
                    resp.id.with("sort"),
                    resp.hovered() || resp.has_focus(),
                );
            }
            // у оценки рядом знак вопроса: наведи на заголовок, и подсказка покажет шкалу и за что даются баллы
            let resp = if c.0 == Col::Score {
                w::help_at(
                    inner,
                    p,
                    pos2(end + 13.0, at.y),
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
        selecting: bool,
        reveal: Option<usize>,
    ) {
        let full = ui.available_width();
        let (outer, _) = ui.allocate_exact_size(vec2(full, h.max(40.)), Sense::hover());
        if !clips.is_empty() && !p.glass {
            ui.painter().rect_filled(outer, CornerRadius::same(12), p.field);
        }
        let mut inner = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(if clips.is_empty() { outer } else { outer.shrink(6.0) })
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        if clips.is_empty() {
            self.empty_library(&mut inner, p, li);
            return;
        }

        if p.festive {
            w::winter::ledge(ui, ui.scope_id().with(("clip-table", li)), outer, 14., 5.);
        }
        let columns = Columns::new(full, li, p);
        columns.header(&mut inner, p, li, &mut self.lists[li]);
        let mut mods = inner.input(|i| i.modifiers);
        let mut clicked: Option<(usize, bool)> = None;
        egui::ScrollArea::vertical()
            .id_salt(("clips", li))
            .auto_shrink([false, false])
            .show_rows(&mut inner, ROW_HEIGHT, clips.len(), |ui, range| {
                cards::reveal_row(ui, range.start, reveal, ROW_HEIGHT);
                for i in range {
                    let row = TableRow {
                        p,
                        li,
                        c: &clips[i],
                        decoration,
                        selecting,
                    };
                    if let Some(open) = row.show(self, ui, &columns, i, i + 1 == clips.len(), &mut mods) {
                        clicked = Some((i, open));
                    }
                }
            });
        self.select_clips(ui, clips, li, mods, clicked);
    }
}

struct TableRow<'a> {
    p: &'a Pal,
    li: usize,
    c: &'a Clip,
    decoration: &'a moments::Decorations,
    selecting: bool,
}

fn row_selection(
    ui: &Ui, p: &Pal, row: &egui::Response, id: Id, name: &str, selecting: bool, selected: bool,
) -> bool {
    let at = row.rect.left_center() + vec2(SELECT_GUTTER * 0.5, 0.);
    let slot = Rect::from_center_size(at, vec2(SELECT_GUTTER, w::CTL_H));
    let mark = ui.interact(slot, id, Sense::click());
    mark.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, mark.enabled(), selected, name));
    let active = mark.hovered() || mark.has_focus();
    if selecting || selected || active || cards::item_hovered(ui, row) || row.has_focus() {
        if p.glass {
            w::glass_card_mark(ui, p, &mark, slot, f32::from(selected), 1.);
        } else if selected {
            ui.painter().circle_filled(at, 10., p.accent);
            cards::tick(ui, &mark, at, p.on_accent);
        } else {
            let edge = if active { p.text } else { p.muted };
            ui.painter().circle_stroke(at, 9.5, Stroke::new(1.3, edge));
        }
        if mark.has_focus() && !mark.hovered() {
            ui.painter().circle_stroke(at, 13., Stroke::new(1.5, p.text));
        }
    }
    let hint = if selected { crate::t("Снять выделение") } else { crate::t("Добавить к выделению") };
    mark.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(hint).clicked()
}

// A row has room for a second line unless it already carries a time or
// episode. Wrap at a word boundary and keep the take number on the last line.
fn row_title(paint: &egui::Painter, name: &str, font: egui::FontId, width: f32, marked: bool) -> String {
    let clean;
    let name = if name.contains(['\n', '\r']) {
        clean = name.split_whitespace().collect::<Vec<_>>().join(" ");
        clean.as_str()
    } else { name };
    let measure = |s: &str| paint.layout_no_wrap(s.to_owned(), font.clone(), Color32::WHITE).size();
    let size = measure(name);
    if size.x <= width { return name.to_owned(); }
    if !marked && size.y * 2. <= ROW_HEIGHT - 3. {
        let split = name.match_indices(char::is_whitespace)
            .map(|(i, _)| i)
            .take_while(|&i| measure(&name[..i]).x <= width)
            .last();
        if let Some(i) = split {
            let first = cards::title_break(name[..i].trim_end());
            let rest = name[first.len()..].trim_start();
            if !first.is_empty() && !rest.is_empty() {
                let second = cards::clip_title(paint, rest, font.clone(), width);
                let wrapped = format!("{first}\n{second}");
                if !second.is_empty() && measure(&wrapped).y <= ROW_HEIGHT - 3. {
                    return wrapped;
                }
            }
        }
    }
    cards::clip_title(paint, name, font, width)
}

impl TableRow<'_> {
    fn show(
        &self,
        app: &mut App,
        ui: &mut Ui,
        columns: &Columns,
        i: usize,
        last: bool,
        mods: &mut egui::Modifiers,
    ) -> Option<bool> {
        let (p, li, c, decoration) = (self.p, self.li, self.c, self.decoration);
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
        let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
        let selected = app.lists[li].sel.contains(&c.id);

        let (bg, secondary) = self.background(ui, &resp, selected, i, last);
        let check = row_selection(
            ui, p, &resp, ui.scope_id().with(("select-clip", li, &c.id)),
            c.library_title().as_ref(), self.selecting, selected,
        );
        let mut x = r.left() + columns.gutter;
        let mut handled = false;
        for &(kind, _, width) in &columns.fields {
            let mut cell = column_content(r, x, width);
            x += width;
            if kind == Col::Score {
                let pending = app.eng.reviews.pending(&c.id);
                self.score(pending, ui, &resp, cell, bg, secondary);
                if c.displayed_rating().is_some() {
                    app.score_button(ui, p, c, cell, ui.scope_id().with(("score-cell", li)), pending);
                }
                continue;
            }
            if kind == Col::Title {
                let (reserve, activated) = app.moment_buttons(ui, p, c, li, cell, false, decoration);
                handled = activated;
                // Decide once per column width. Otherwise expanding a group
                // or changing a clip's state makes just that row jump left.
                let start = title_start(cell);
                if start > cell.left() {
                    self.thumbnail(app, ui, &resp, cell);
                    cell.min.x = start;
                }
                cell.max.x = (cell.max.x - reserve).max(cell.min.x);
            }
            self.text(app, ui, &resp, cell, kind, secondary);
        }
        if resp.has_focus() && !cards::item_hovered(ui, &resp) && ui.is_rect_visible(r) {
            let title = c.library_title();
            let login = crate::kick::show(&c.login);
            resp.show_tooltip_text(if login.is_empty() {
                title.into_owned()
            } else {
                format!("{title}\n{login}")
            });
        }
        let clicked = resp.clicked();
        resp.context_menu(|ui| app.clip_menu(ui, c, li));
        if check && !handled {
            // Same selection and Shift-range semantics as the card corner.
            mods.command = true;
            return Some(false);
        }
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
            let hov = w::glide(ui, id.with("hv"), f32::from(cards::item_hovered(ui, resp)), 0.1);
            let sel_t = w::glide(ui, id.with("sl"), f32::from(selected), 0.13);
            let base = if i % 2 == 1 { p.stripe } else { p.field };
            let bg = w::lerp(w::lerp(base, p.soft_hover, hov * 0.8), p.sel, sel_t);
            ui.painter()
                .rect_filled(r.shrink2(vec2(0.0, 1.5)), CornerRadius::same(8), bg);
            (bg, cards::rating_ink(p.muted, bg))
        }
    }

    fn thumbnail(&self, app: &mut App, ui: &Ui, resp: &egui::Response, cell: Rect) {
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
            let icon_ink = if p.glass { Color32::from_gray(224) } else { cards::rating_ink(p.muted, Color32::BLACK) };
            cards::cover_placeholder(ui, media, icon_ink, failed);
            if failed && ui.rect_contains_pointer(media) {
                resp.clone().on_hover_text(crate::t("Превью недоступно"));
            }
        }
        let id = ui.scope_id().with(("row-thumb", self.li, &c.id));
        app.thumbnail_panel(ui, c, id, media);
    }

    fn score(&self, pending: bool, ui: &Ui, resp: &egui::Response, cell: Rect, bg: Color32, secondary: Color32) {
        let (p, c) = (self.p, self.c);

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
            let font = w::f(w::T_HINT);
            let text = fit_text(&pnt, status, font.clone(), cell.width(), false);
            let label = pnt.layout_no_wrap(text, font, secondary);
            cards::column_text(&pnt, pos2(cell.left(), cy), label, secondary);
        } else {
            let status = if pending {
                if c.neural_review.is_some() { crate::t("повтор…") } else { crate::t("ИИ…") }
            } else if viewer_mark {
                crate::t("метка")
            } else if c.neural_review.is_none() && c.score > 0 && crate::score::sound_only_details(&c.why).is_some() {
                crate::t("звук")
            } else {
                ""
            };
            cards::score_cell(
                ui, resp, cell, &grade, &c.rating().to_string(), c.score_origin(), status, (gc, secondary),
            );
        }
    }

    fn text(&self, app: &App, ui: &Ui, resp: &egui::Response, cell: Rect, col: Col, secondary: Color32) {
        let (p, c, li, decoration) = (self.p, self.c, self.li, self.decoration);
        let label = if col == Col::Title {
            match (decoration.episode(c), c.moment_label()) {
                (Some(episode), Some(time)) => Some(format!("{episode} · {time}")),
                (Some(episode), None) => Some(episode.to_owned()),
                (_, time) => time,
            }
        } else {
            None
        };
        let (text, color, font) = match col {
            Col::Score => return,
            Col::Login => {
                let login = if c.login.is_empty() { "—".into() } else { crate::kick::show(&c.login) };
                let shown = fit_text(ui.painter(), &login, w::f(w::T_TEXT), cell.width() - 6., false);
                if shown != login && ui.rect_contains_pointer(cell) {
                    resp.clone().on_hover_text(login);
                }
                (shown, p.text, w::f(w::T_TEXT))
            }
            Col::Source => {
                let name = match c.source.as_str() {
                    _ if li == VIDEO_LIST => video::Filter::display(c),
                    "Полная запись" if c.url.is_empty() => crate::t("Файл"),
                    "Полная запись" | "Запись стрима" => crate::t("Запись"),
                    "Клип зрителей" if cell.width() < 102.0 => crate::t("Зрители"),
                    _ => crate::t(&c.source),
                };
                let shown = fit_text(ui.painter(), name, w::f(w::T_TEXT), cell.width() - 6., false);
                if shown != name && ui.rect_contains_pointer(cell) {
                    resp.clone().on_hover_text(name);
                }
                (shown, secondary, w::f(w::T_TEXT))
            }
            Col::Title => {
                let font = if p.glass {
                    w::fb(w::T_TEXT)
                } else {
                    w::f(w::T_TEXT)
                };
                let name = c.library_title();
                let title = row_title(ui.painter(), &name, font.clone(), cell.width() - 8., label.is_some());
                if title != name && ui.rect_contains_pointer(cell) {
                    resp.clone().on_hover_text(name.as_ref());
                }
                (title, p.text, font)
            }
            Col::Dur => {
                let (duration, font) = duration_label(ui.painter(), app.editor.library_duration(c), cell.width());
                (duration, secondary, font)
            }
            Col::Created => (
                match (c.created.get(8..10), c.created.get(5..7), c.created.get(11..16)) {
                    (Some(d), Some(m), Some(t)) if cell.width() < 77. => format!("{d}.{m}\n{t}"),
                    (Some(d), Some(m), Some(t)) => format!("{d}.{m} {t}"),
                    _ => c.created.clone(),
                },
                secondary,
                w::f(w::T_HINT),
            ),
        };
        let galley = ui.painter().layout(text, font, color, f32::INFINITY);
        let painter = ui.painter().with_clip_rect(cell.intersect(ui.clip_rect()));
        let y = cell.center().y - if label.is_some() { 8. } else { 0. };
        cards::column_text(&painter, pos2(cell.left(), y), galley, color);
        if let Some(mark) = label {
            let text = mark
                .replace("Момент эфира ", "")
                .replace("Момент в записи ", "")
                .replace("Начало в записи ", "С ");
            let short = fit_text(&painter, &text, w::f(w::T_HINT), cell.width() - 8.0, false);
            if ui.rect_contains_pointer(cell) {
                resp.clone().on_hover_text(mark);
            }
            let line = painter.layout_no_wrap(short, w::f(w::T_HINT), secondary);
            cards::column_text(&painter, pos2(cell.left(), cell.center().y + 9.), line, secondary);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_titles_use_spare_line_without_covering_markers() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        ctx.run_ui(Default::default(), |ui| {
            let name = "Большая гонка — решающие секунды финиша и повтор с другой камеры 178";
            for font in [w::f(w::T_TEXT), w::fb(w::T_TEXT)] {
                let title = row_title(ui.painter(), name, font.clone(), 180., false);
                let (top, bottom) = title.split_once('\n').expect("two readable lines");
                assert!(name.starts_with(&format!("{top} ")), "{title}");
                assert!(bottom.ends_with(" 178"), "{title}");
                let size = ui.painter().layout_no_wrap(title, font.clone(), Color32::WHITE).size();
                assert!(size.x <= 180. && size.y <= ROW_HEIGHT - 3.);
                assert!(!row_title(ui.painter(), name, font.clone(), 180., true).contains('\n'));
                assert_eq!(row_title(ui.painter(), "A\n\nB", font, 180., false), "A B");
            }
        }).textures_delta.clear();
    }

    #[test]
    fn row_marker_toggles_a_clip_without_opening_the_row() {
        for marker in [true, false] {
            let ctx = egui::Context::default();
            let p = w::palette("dark");
            let draw = |events| {
                let mut hit = (false, false, egui::Pos2::ZERO);
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(580., 120.))),
                    focused: true,
                    events,
                    ..Default::default()
                };
                ctx.run_ui(input, |ui| {
                    let (r, row) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_HEIGHT), Sense::click());
                    let toggle = row_selection(ui, &p, &row, row.id.with("check"), "Clip", true, false);
                    let pos = if marker { r.left_center() + vec2(SELECT_GUTTER * 0.5, 0.) } else { r.center() };
                    hit = (toggle, row.clicked(), pos);
                }).textures_delta.clear();
                hit
            };
            let (_, _, pos) = draw(Vec::new());
            for pressed in [true, false] {
                let (toggled, clicked, _) = draw(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default(),
                    },
                ]);
                assert_eq!((toggled, clicked), (marker && !pressed, !marker && !pressed));
            }
        }
    }

    #[test]
    fn compact_list_fits_the_streamer_and_grants_titles_more_space() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        ctx.run_ui(Default::default(), |ui| {
            let login = ui.painter().layout_no_wrap("studio_fixture".into(), w::f(w::T_TEXT), Color32::WHITE);
            for theme in ["dark", "light", "glass_dark", "ny", "ny_dark"] {
                let p = w::palette(theme);
                let columns = Columns::new(736., 0, &p);
                assert!(columns.fields[0].2 >= 265.);
                assert!(columns.fields[1].2 - 6. >= login.size().x);
                for width in [760., 900.] {
                    let before = Columns::new(width - 1., 0, &p);
                    let after = Columns::new(width, 0, &p);
                    assert!((before.fields[0].2 - after.fields[0].2).abs() <= 4.);
                }
            }
        }).textures_delta.clear();
    }

    #[test]
    fn column_headers_and_first_letters_share_one_left_edge_even_when_sorted() {
        use crate::i18n::{self, Language};
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        for language in [Language::Ru, Language::En] {
            i18n::set(language);
            for theme in ["dark", "glass_light"] {
                let p = w::palette(theme);
                for full in [720., 996.] {
                    let columns = Columns::new(full, 0, &p);
                    for order in [None, Some((Col::Score, true)), Some((Col::Created, false))] {
                        let mut anchors = Vec::new();
                        let mut output = ctx.run_ui(Default::default(), |ui| {
                            anchors.clear();
                            let mut list = ClipList { sort: order, ..Default::default() };
                            let start = ui.cursor().left();
                            columns.header(ui, &p, 0, &mut list);
                            let mut x = start + columns.gutter;
                            for &(key, text, width) in &columns.fields {
                                let row = Rect::from_min_size(pos2(start, 48.), vec2(full, ROW_HEIGHT));
                                let cell = column_content(row, x, width);
                                let edge = if key == Col::Title && cell.width() >= 232. {
                                    clip_table_thumb_rect(cell).right() + 9.
                                } else {
                                    cell.left()
                                };
                                anchors.push((text, edge));
                                if key == Col::Score {
                                    for (i, label) in ["Первичная", "Оценка ИИ"].iter().enumerate() {
                                        let label = crate::t(label);
                                        let rect = cell.translate(vec2(0., i as f32 * ROW_HEIGHT));
                                        let response = ui.interact(rect, ui.scope_id().with(("score-edge", i)), Sense::click());
                                        cards::score_cell(ui, &response, rect, "Огонь", if i == 0 { "9" } else { "100" },
                                            label, "", (p.text, p.muted));
                                        let digits = ui.painter().layout_no_wrap("100".into(), w::fb(w::T_TEXT), p.text);
                                        anchors.push((label, cell.left() + 18. + digits.size().x + 6.));
                                    }
                                }
                                x += width;
                            }
                        });
                        output.textures_delta.clear();
                        for (text, x) in anchors {
                            let ink = output.shapes.iter().find_map(|s| {
                                let egui::Shape::Text(t) = &s.shape else { return None };
                                (t.galley.job.text == text).then(|| t.visual_bounding_rect())
                            }).unwrap_or_else(|| panic!("missing {text} at {full} in {theme}"));
                            assert!((ink.left() - x).abs() <= 1., "{theme} {full} {text} {x} {ink:?}");
                        }
                    }
                }
            }
        }
        i18n::set(Language::Ru);
    }

    #[test]
    fn narrow_score_cells_keep_the_whole_origin_and_align_three_digit_numbers() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        for theme in ["dark", "glass_light"] {
            let p = w::palette(theme);
            for full in [400., 490., 674., 736., 996.] {
                let columns = Columns::new(full, 0, &p);
                let width = columns.fields.iter().find(|c| c.0 == Col::Score).unwrap().2 - 8.;
                let cell = Rect::from_min_size(pos2(32., 40.), vec2(width, ROW_HEIGHT));
                let mut right = None;
                let mut left = None;
                for (points, origin, status) in [
                    ("0", "Оценка ИИ", ""), ("89", "Первичная", "метка"), ("100", "Первичная", "ИИ…"),
                    ("94", "AI score", "retry…"), ("100", "Initial", "marker")
                ] {
                    let mut out = ctx.run_ui(Default::default(), |ui| {
                        let resp = ui.interact(cell, ui.scope_id().with("score-test"), Sense::click());
                        cards::score_cell(ui, &resp, cell, "Огонь", points, origin, status, (p.text, p.muted));
                    });
                    out.textures_delta.clear();
                    let (mut value, mut source) = (None, None);
                    for shape in out.shapes {
                        let egui::Shape::Text(text) = shape.shape else { continue };
                        let label = text.galley.job.text.as_str();
                        let mut bounds = text.galley.rect.translate(text.pos.to_vec2());
                        if label == points {
                            let expected = *right.get_or_insert(bounds.right());
                            assert!((expected - bounds.right()).abs() <= 1.);
                            assert!(bounds.left() >= cell.left() + 17., "{theme} {full} {label} {bounds:?}");
                            value = Some(bounds);
                        } else if label.starts_with(origin) {
                            bounds = text.visual_bounding_rect();
                            let expected = *left.get_or_insert(bounds.left());
                            assert!((expected - bounds.left()).abs() <= 1., "{theme} {full} {label} {bounds:?}");
                            source = Some(bounds);
                        } else {
                            continue;
                        }
                        assert!(cell.expand(1.).contains_rect(bounds), "{theme} {full} {label} {bounds:?} {cell:?}");
                    }
                    let (source, value) = (source.expect("score origin"), value.expect("score value"));
                    if source.center().y > value.center().y + 8. {
                        assert!((cell.left() - source.left()).abs() <= 1.);
                    } else {
                        assert!((source.left() - value.right() - 6.).abs() <= 1.);
                    }
                }
            }
        }
    }

    #[test]
    fn narrow_library_keeps_time_and_date_next_to_the_initial_score() {
        use crate::i18n::{self, Language};
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        ctx.run_ui(Default::default(), |ui| {
            for language in [Language::Ru, Language::En] {
                i18n::set(language);
                for width in [400., 476., 490., 576., 674., 736., 996.] {
                    let p = w::palette("glass_dark");
                    let columns = Columns::new(width, 0, &p);
                    let room = |key| columns.fields.iter().find(|c| c.0 == key).unwrap().2 - 8.;
                    let paint = ui.painter();
                    let size = |text, font| paint.layout_no_wrap(text, font, p.text).size();
                    for seconds in [0.2, 23., 3599., 3600., 45_296.] {
                        let (text, font) = duration_label(paint, seconds, room(Col::Dur));
                        if seconds >= 3600. && text.contains('\n') {
                            let unit = if language == Language::Ru { " ч\n" } else { " h\n" };
                            assert_eq!(text.replace(unit, ":"), media_duration(seconds));
                        } else {
                            assert_eq!(text, media_duration(seconds));
                        }
                        let bounds = size(text.clone(), font);
                        assert!(bounds.x <= room(Col::Dur) + 0.5 && bounds.y <= ROW_HEIGHT, "{width} {text} {bounds:?}");
                    }
                    let date = if room(Col::Created) < 77. { "29.12\n20:30" } else { "29.12 20:30" };
                    let bounds = size(date.into(), w::f(w::T_HINT));
                    assert!(bounds.x <= room(Col::Created) + 0.5 && bounds.y <= ROW_HEIGHT);
                }
            }
            i18n::set(Language::Ru);
        }).textures_delta.clear();
    }

    #[test]
    fn narrow_library_keeps_the_last_column_inside_the_panel() {
        for theme in ["dark", "glass_dark"] {
            let p = w::palette(theme);
            for width in [400., 476., 490., 576., 736., 996., 1296.] {
                for mode in [0, 1, VIDEO_LIST] {
                    let columns = Columns::new(width, mode, &p);
                    let used: f32 = columns.fields.iter().map(|col| col.2).sum();
                    assert!(columns.fields[0].2 >= 122.);
                    assert!(used + columns.gutter + 12. <= width);
                }
            }
        }
    }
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
