//! Read the chat on the source clock. This view never creates an overlay on its own.
use super::*;

const GAP: f32 = 2.;
const MIN_ROW: f32 = 32.;
const SIDE: f32 = 29.; // space after the timestamp and before the checkbox

#[derive(Clone, Copy)]
struct Row {
    index: usize,
    top: f32,
    height: f32,
}
impl Row {
    fn bottom(self) -> f32 {
        self.top + self.height
    }

    fn visible(self, viewport: Rect, current: Option<usize>, follow: bool, playing: bool) -> bool {
        !follow
            || current == Some(self.index)
            || (self.top >= viewport.min.y - 4.
                && (playing || self.bottom() <= viewport.max.y + 4.))
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Metrics {
    start: f64,
    end: f64,
    stamp: f32,
    width: f32,
    max_lines: usize,
    scale: f32,
    font_width: f32,
}

impl Metrics {
    fn new(ui: &Ui, start: f64, end: f64, height: f32) -> Self {
        let measure = |text: String, size| {
            ui.painter()
                .layout_no_wrap(text, w::f(size), Color32::WHITE)
                .size()
        };
        let stamp = (measure(t_fmt(end), 11.5).x.ceil() + 14.).max(49.);
        let sample = measure("Сова Ww".into(), 12.5);
        // Keep a stable wrapping width even when a scrollbar first appears.
        let width = (ui.available_width() - ui.spacing().scroll.allocated_width() - stamp - SIDE)
            .floor()
            .max(1.);
        Self {
            start,
            end,
            stamp,
            width,
            max_lines: ((height - 10.) / sample.y.max(1.)).floor().clamp(1., 12.) as usize,
            scale: ui.ctx().pixels_per_point(),
            font_width: sample.x,
        }
    }

    fn text(&self, ui: &Ui, p: &Pal, line: &ChatLine, background: Color32) -> Arc<egui::Galley> {
        let mut job = crate::chat_lines::view::message_job(p, line, background);
        job.wrap.max_width = self.width;
        job.wrap.max_rows = self.max_lines;
        ui.painter().layout_job(job)
    }

    fn layout(
        &self,
        ui: &Ui,
        p: &Pal,
        lines: &[ChatLine],
        query: &str,
        mut cuts: &[(f64, f64)],
    ) -> Arc<[Row]> {
        let query = query.to_lowercase();
        let begin = lines.partition_point(|line| line.at < self.start);
        let mut y = 0.;
        let mut rows = Vec::new();
        for (index, line) in lines
            .iter()
            .enumerate()
            .skip(begin)
            .take_while(|(_, line)| line.at < self.end)
        {
            // Both inputs are sorted. Cut bounds are relative to the trimmed start.
            while cuts
                .first()
                .is_some_and(|&(_, end)| self.start + end <= line.at)
            {
                cuts = &cuts[1..];
            }
            if cuts
                .first()
                .is_some_and(|&(start, _)| self.start + start <= line.at)
            {
                continue;
            }
            if !query.is_empty()
                && !line.author.to_lowercase().contains(&query)
                && !line.text.to_lowercase().contains(&query)
            {
                continue;
            }
            let height = (self.text(ui, p, line, p.card).size().y.ceil() + 10.).max(MIN_ROW);
            rows.push(Row {
                index,
                top: y,
                height,
            });
            y += height + GAP;
        }
        rows.into()
    }
}

struct CachedRows {
    metrics: Metrics,
    query: String,
    cuts: Vec<(f64, f64)>,
    rows: Arc<[Row]>,
}

#[derive(Default)]
pub(super) struct Follow {
    manual: bool,
    layout: Option<CachedRows>,
    last_target: Option<f32>,
    previous_offset: Option<f32>,
}

impl Follow {
    pub(super) fn enabled(&self, query: &str) -> bool {
        !self.manual && query.trim().is_empty()
    }

    fn guide(&mut self, ui: &Ui, target: f32, playing: bool) -> f32 {
        // Only ease a few new messages. Seeks, large bursts and returning
        // from reading older messages must land at the right second at once.
        let smooth = playing
            && self
                .last_target
                .is_some_and(|last| (0.0..=96.).contains(&(target - last)));
        self.last_target = Some(target);
        w::glide(
            ui,
            ui.scope_id().with("follow-offset"),
            target,
            if smooth { 0.12 } else { 0. },
        )
    }
}

impl Panel {
    fn feed_rows(&mut self, ui: &Ui, p: &Pal, edit: &Edit, metrics: Metrics) -> (Arc<[Row]>, bool) {
        let query = self.query.trim();
        // Compare raw bounds without allocating or merging on every video frame.
        // Source swaps and archive refreshes already reset Follow.
        let cuts = edit.ranges.iter().filter(|r| r.cut).map(|r| (r.t0, r.t1));
        if let Some(old) = &self.follow.layout
            && old.metrics == metrics
            && old.query == query
            && old.cuts.iter().copied().eq(cuts.clone())
        {
            return (old.rows.clone(), false);
        }
        let rows = metrics.layout(ui, p, self.lines(), query, &edit.cuts());
        self.follow.layout = Some(CachedRows {
            metrics,
            query: query.to_owned(),
            cuts: cuts.collect(),
            rows: rows.clone(),
        });
        self.follow.last_target = None;
        self.follow.previous_offset = None;
        (rows, true)
    }

    fn chat_controls(&mut self, ui: &mut Ui, p: &Pal) {
        let width = ui.available_width();
        let checkbox_width = |label: &str| {
            26. + ui
                .painter()
                .layout_no_wrap(crate::t(label).into(), w::f(w::T_TEXT), p.text)
                .size()
                .x
                .ceil()
        };
        let label = if width - checkbox_width("Автопрокрутка") >= 162. {
            "Автопрокрутка"
        } else {
            "Авто"
        };
        let button_width = checkbox_width(label).max(w::button_width(ui, "К видео"));
        let field = (width - button_width - 8.).max(56.);
        let hint = if field >= 200. {
            "Поиск по нику и тексту"
        } else if field >= 130. {
            "Поиск по чату"
        } else {
            "Поиск"
        };
        ui.horizontal(|ui|{
            ui.spacing_mut().item_spacing.x=8.;
            let search=ui.allocate_ui_with_layout(vec2(field,w::CTL_H),egui::Layout::top_down(egui::Align::Min),|ui|{
                source::input(ui,p,&mut self.query,hint,100)
            }).inner;
            if search.lost_focus() && ui.input(|i|i.key_pressed(egui::Key::Escape)) {
                self.query.clear();
            }
            if self.follow.enabled(&self.query) {
                let mut on=true;
                let follow=w::check(ui,p,&mut on,label);
                #[cfg(debug_assertions)]
                crate::selftest::usability::track(ui.ctx(),"ux-chat-auto",follow.rect);
                if follow.on_hover_text(crate::t("Показывать сообщения по ходу видео. Прокрути чат вручную, чтобы остановиться на реплике.")).changed(){
                    self.follow.manual=!on;
                }
            } else {
                let title = if self.query.trim().is_empty() {
                    if w::button_width(ui, "К текущему кадру") <= button_width {
                        "К текущему кадру"
                    } else {
                        "К видео"
                    }
                } else if w::button_width(ui, "Сбросить поиск") <= button_width {
                    "Сбросить поиск"
                } else if w::button_width(ui,"Сбросить") <= button_width {
                    "Сбросить"
                } else {
                    "К видео"
                };
                let back=w::button_exact(ui,p,title,Kind::Soft,button_width);
                #[cfg(debug_assertions)]
                crate::selftest::usability::track(ui.ctx(),"ux-chat-sync",back.rect);
                let explanation=if self.query.trim().is_empty(){
                    crate::t("Вернуться к текущей секунде и включить автопрокрутку.")
                }else{crate::t("Сбросить поиск и вернуться к текущей секунде видео.")};
                #[cfg(test)]
                ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("chat_resume"),back.rect));
                if back.on_hover_text(explanation).clicked(){
                    self.query.clear();
                    self.follow.manual=false;
                    self.follow.last_target=None;
                    self.follow.previous_offset=None;
                }
            }
            #[cfg(debug_assertions)]
            crate::selftest::usability::track(ui.ctx(),"ux-chat-query",search.rect);
        });
    }
}

impl EditorUi {
    pub(super) fn messages(&mut self, ui: &mut Ui, p: &Pal, bottom: f32) {
        self.feed_at(ui, p, bottom, self.player.now_pos(), self.watching());
    }

    pub(super) fn feed_at(&mut self, ui: &mut Ui, p: &Pal, bottom: f32, at: f64, playing: bool) {
        self.chat.chat_controls(ui, p);
        let follow = self.chat.follow.enabled(&self.chat.query);
        if self.chat.archive_active {
            if follow
                && self
                    .chat
                    .archive
                    .as_ref()
                    .is_some_and(|((a, b), _)| at < *a || (at >= *b && self.e.b > *b))
            {
                w::label(
                    ui,
                    p,
                    crate::t("Этот момент за пределами загруженного чата. Нажми «Обновить»."),
                    w::T_TEXT,
                    true,
                );
                return;
            }
            if self.chat.lines().len() == 400 {
                w::label(
                    ui,
                    p,
                    crate::t("Показаны 400 сообщений. Сузь отрезок для более точного выбора."),
                    w::T_HINT,
                    true,
                );
            }
        }
        let space = (bottom - ui.next_widget_position().y).max(MIN_ROW);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = GAP;
            ui.spacing_mut().scroll.fade.strength = 0.;
            ui.spacing_mut().scroll.floating = false;
            let metrics = Metrics::new(ui, self.e.a, self.e.b, space);
            let (rows, changed) = self.chat.feed_rows(ui, p, &self.e, metrics);
            let searching = !self.chat.query.trim().is_empty();
            if rows.is_empty() {
                let reason = if !searching {
                    crate::t("В этом отрезке нет сообщений.")
                } else {
                    crate::t("Ничего не найдено")
                };
                w::label(ui, p, reason, w::T_TEXT, true);
                return;
            }
            let elapsed = rows.partition_point(|r| self.chat.lines()[r.index].at <= at);
            // Pausing exposes the rest of the transcript for editing, while
            // playback only reveals messages which have already arrived.
            let shown = if follow && playing {
                &rows[..elapsed]
            } else {
                &rows[..]
            };
            if shown.is_empty() {
                let first = self.chat.lines()[rows[0].index].at;
                let label = crate::tf!("Первое сообщение в {}", t_fmt(first));
                if w::setup_link(ui, p, &label)
                    .on_hover_text(crate::t("Перейти к сообщению"))
                    .clicked()
                {
                    self.show_chat_at(first);
                }
                return;
            }
            let last = elapsed.checked_sub(1).map(|i| rows[i]);
            let current = last.map(|row| row.index);
            let height = shown.last().unwrap().bottom();
            let mut list = egui::ScrollArea::vertical()
                .id_salt(("chat_feed_rows", self.chat.archive_active, searching))
                .animated(false)
                .auto_shrink([false, true])
                .min_scrolled_height(MIN_ROW)
                .max_height(space);
            let mut directed = None;
            if follow {
                let target = last.map_or(0., |row| (row.bottom() - space).max(0.));
                let area = Rect::from_min_size(
                    ui.next_widget_position(),
                    vec2(ui.available_width(), space),
                );
                let y = if playing
                    && crate::chat_lines::view::pressing_chat(ui, area)
                    && let Some(y) = self.chat.follow.previous_offset
                {
                    y.min(target)
                } else {
                    self.chat.follow.guide(ui, target, playing)
                }
                .min((height - space).max(0.));
                self.chat.follow.previous_offset = Some(y);
                list = list.vertical_scroll_offset(y);
                directed = Some(y);
            } else {
                self.chat.follow.last_target = None;
                self.chat.follow.previous_offset = None;
                if changed && searching {
                    list = list.vertical_scroll_offset(0.);
                }
            }
            let out = list.show_viewport(ui, |ui, viewport| {
                ui.set_height(height);
                let origin = ui.max_rect().min;
                let start = shown.partition_point(|row| row.bottom() <= viewport.min.y);
                for row in shown[start..].iter().take_while(|r| r.top < viewport.max.y) {
                    if !row.visible(viewport, current, follow, playing) {
                        continue;
                    }
                    let rect = Rect::from_min_size(
                        origin + vec2(0., row.top),
                        vec2(ui.available_width(), row.height),
                    );
                    self.chat_row(ui, p, rect, &metrics, row.index, current == Some(row.index));
                }
            });
            #[cfg(test)]
            ui.ctx().data_mut(|d| {
                d.insert_temp(
                    egui::Id::unique("chat_probe"),
                    (
                        out.inner_rect,
                        out.state.clamped_offset().y,
                        shown.len(),
                        current,
                    ),
                )
            });
            // The scroll area consumes wheel, trackpad and scrollbar drags.
            // Compare against the actual clamped viewport, not a global wheel
            // event (e.g. scrolling the properties pane must not stop chat).
            if let Some(y) = directed {
                let max = (out.content_size.y - out.inner_rect.height()).max(0.);
                if (out.state.clamped_offset().y - y.min(max)).abs() > 0.75 {
                    self.chat.follow.manual = true;
                    ui.ctx().request_repaint();
                }
            }
        });
    }

    fn chat_row(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        r: Rect,
        metrics: &Metrics,
        idx: usize,
        current: bool,
    ) {
        let line = &self.chat.lines()[idx];
        let picked = self
            .chat_layer()
            .and_then(|i| self.e.texts[i].chat.as_ref())
            .and_then(|g| g.entries.iter().position(|e| e.line.matches(line)));
        let stamp = t_fmt(line.at);
        let time = Rect::from_min_size(r.min, vec2(metrics.stamp, r.height()));
        let body = Rect::from_min_max(time.right_top(), r.max);
        let time_btn = ui
            .interact(time, ui.scope_id().with(("time", idx)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let tick = ui
            .interact(body, ui.scope_id().with(("pick", idx)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        #[cfg(debug_assertions)]
        if let Some(key) = ["ux-chat-first", "ux-chat-second", "ux-chat-third"].get(idx) {
            crate::selftest::usability::track(ui.ctx(), key, body);
        }
        let selected = picked.is_some();
        let picking = tick.hovered() || (tick.has_focus() && !time_btn.hovered());
        let seeking = time_btn.hovered() || (time_btn.has_focus() && !tick.hovered());
        let fill = if selected {
            p.sel
        } else if picking || seeking {
            p.soft_hover
        } else if current {
            w::lerp(p.card, p.sel, 0.55)
        } else {
            p.card
        };
        if selected || picking || seeking || current {
            ui.painter().rect_filled(r, 6, fill);
        }
        let color = w::legible_ink(w::link_ink(p), fill);
        if current {
            ui.painter().rect_filled(
                Rect::from_center_size(r.left_center() + vec2(2., 0.), vec2(3., 16.)),
                2,
                color,
            );
        }
        let stamp_rect = ui.painter().text(
            time.center(),
            Align2::CENTER_CENTER,
            &stamp,
            if current { w::fb(11.5) } else { w::f(11.5) },
            color,
        );
        if seeking {
            ui.painter().line_segment(
                [stamp_rect.left_bottom(), stamp_rect.right_bottom()],
                Stroke::new(1., color),
            );
        }
        let check = Rect::from_center_size(pos2(r.right() - 13., r.center().y), vec2(16., 16.));
        if selected {
            ui.painter().rect_filled(check, 4, p.accent);
            let middle = check.center() + vec2(-1., 3.);
            let stroke = Stroke::new(1.8, p.on_accent);
            ui.painter()
                .line_segment([middle - vec2(3., 3.), middle], stroke);
            ui.painter()
                .line_segment([middle, middle + vec2(5., -6.)], stroke);
        } else if picking {
            let stroke = Stroke::new(1.5, color);
            ui.painter().rect_stroke(check, 4, stroke, StrokeKind::Inside);
            for offset in [vec2(4., 0.), vec2(0., 4.)] {
                ui.painter().line_segment([check.center() - offset, check.center() + offset], stroke);
            }
        } else {
            ui.painter()
                .rect_stroke(check, 4, Stroke::new(1., p.muted), StrokeKind::Inside);
        }
        let text = metrics.text(ui, p, line, fill);
        let area = Rect::from_min_max(body.min + vec2(2., 0.), body.max - vec2(27., 0.));
        let at = pos2(area.left(), (area.center().y - text.size().y * 0.5).round());
        let cut = text.elided;
        ui.painter_at(area).galley(at, text, p.text);
        let detail = format!("{} · {}", line.author, line.text);
        tick.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::CheckBox, tick.enabled(), selected, &detail)
        });
        time_btn.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, time_btn.enabled(), &stamp)
        });
        let action = if selected { crate::t("Убрать из кадра") } else { crate::t("Добавить в кадр") };
        let tick = crate::chat_lines::view::message_hint(tick, action, &detail, cut);
        if time_btn.on_hover_text(crate::t("Перейти к этому моменту видео")).clicked() {
            self.show_chat_at(line.at);
        } else if tick.clicked() {
            if let Some(i) = picked {
                self.remove_chat_line(i);
            } else {
                self.add_line(line.clone());
            }
        }
    }
}

#[test]
fn feed_excludes_internal_cuts_during_search_and_restores_rows_on_undo() {
    let ctx = egui::Context::default();
    w::setup_fonts(&ctx);
    let pal = w::palette("dark");
    let mut output = ctx.run_ui(Default::default(), |ui| {
        let mut edit = Edit::default();
        edit.a = 2.;
        edit.b = 24.;
        let mut panel = Panel::default();
        panel.live = [4., 5., 7., 14., 14.99, 15., 18.]
            .into_iter()
            .enumerate()
            .map(|(i, at)| ChatLine::new(at, &format!("user{i}"), "hello", None).unwrap())
            .collect();
        let metrics = Metrics::new(ui, edit.a, edit.b, 200.);
        let read = |panel: &mut Panel, edit: &Edit| panel.feed_rows(ui, &pal, edit, metrics);
        let (original, _) = read(&mut panel, &edit);
        assert_eq!(original.len(), 7);
        edit.ranges.push(crate::edit::Range {
            t0: 3.,
            t1: 13.,
            cut: false,
            beep: 0.,
            sound: Default::default(),
        });
        assert!(Arc::ptr_eq(&original, &read(&mut panel, &edit).0));
        edit.ranges[0].cut = true;
        let (cut, changed) = read(&mut panel, &edit);
        assert!(changed);
        assert_eq!(cut.iter().map(|r| r.index).collect::<Vec<_>>(), [0, 5, 6]);
        assert!(Arc::ptr_eq(&cut, &read(&mut panel, &edit).0));
        panel.query = "USER2".into();
        assert!(read(&mut panel, &edit).0.is_empty());
        edit.ranges.clear();
        let (found, _) = read(&mut panel, &edit);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].index, 2);
        panel.query.clear();
        assert_eq!(read(&mut panel, &edit).0.len(), original.len());
    });
    output.textures_delta.clear();
}

#[test]
fn paused_follow_hides_partial_rows_but_preserves_the_current_message_and_manual_scroll() {
    let viewport = Rect::from_min_max(pos2(0., 10.), pos2(250., 110.));
    let first = Row {
        index: 0,
        top: 0.,
        height: 32.,
    };
    let next = Row {
        index: 2,
        top: 90.,
        height: 32.,
    };
    for row in [first, next] {
        assert!(!row.visible(viewport, Some(1), true, false));
        assert!(row.visible(viewport, Some(row.index), true, false));
        assert!(row.visible(viewport, Some(1), false, false));
    }
    assert!(next.visible(viewport, Some(1), true, true));
}
