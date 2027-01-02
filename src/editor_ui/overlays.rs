//! Общие границы надписей и локального размытия, редактор областей результата.
use super::*;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Timing {
    pub at: f64,
    pub length: Option<f64>,
}

impl Timing {
    pub fn new(now: f64, span: f64) -> Self {
        let at = (now * 100.).round() / 100.;
        let at = at.clamp(0., (span - 0.1).max(0.));
        Self { at, length: Some((span - at).clamp(0., 3.)) }
    }

    pub fn bounds(self, span: f64) -> (f64, f64) {
        let end = self.length.map_or(span, |d| self.at + d);
        (self.at.clamp(0., span), end.clamp(0., span))
    }

    pub fn active(self, edit: &Edit, time: f64) -> bool {
        let (a,b) = self.bounds(edit.span().max(0.));
        time >= edit.mapped_time(a) && time < edit.mapped_time(b)
    }

    /// The pointer follows the visible left edge. Preserve any hidden prefix
    /// after a trim, and allow groups longer than the clip to slide through it.
    pub fn move_chat(self, value: f64, span: f64) -> Self {
        let visible_start = self.bounds(span).0;
        let last = span - self.length.unwrap_or(span);
        let left = self.at.min(last).min(0.);
        let right = self.at.max(last).max(0.);
        Self { at: (self.at + (value - visible_start)).clamp(left, right), ..self }
    }

    pub fn drag(self, mode: u8, value: f64, span: f64) -> Self {
        let (a,b) = self.bounds(span);
        let (at,len) = drag_interval(a,b,mode,value,span,span);
        if mode == 0 && self.length.is_none() && value >= a {
            // «До конца» позволяет сдвинуть начало даже у старых полноразмерных надписей.
            return Self { at: value.clamp(0., (span-0.1).max(0.)), length: None };
        }
        let length = if mode == 1 && self.length.is_none() { None } else { Some(len) };
        Self { at, length }
    }

    // Введённую границу ставим точно. Если она пересекла противоположный край,
    // сначала переносим интервал целиком, затем пользователь может уточнить второй край.
    fn set_edge(self, end: bool, value: f64, span: f64) -> Self {
        let (a,b) = self.bounds(span);
        let min = 0.1_f64.min(span);
        let len = (b-a).max(min);
        let v = (value * 100.).round() / 100.;
        if end {
            let b = v.clamp(min, span);
            let at = if a > b - min { (b-len).max(0.) } else { a };
            Self { at, length: Some(b-at) }
        } else {
            let at = v.clamp(0., span-min);
            let b = if b < at + min { (at+len).min(span) } else { b };
            Self { at, length: self.length.map(|_| b-at) }
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct BlurDrag {
    index: Option<usize>,
    part: Part,
    initial: Rect4,
    origin: Pos2,
}

impl EditorUi {
    pub(super) fn timing(&self, layer: Layer) -> Option<Timing> {
        match layer {
            Layer::Text(i) => self.e.texts.get(i).map(|t| Timing { at:t.at, length:t.length }),
            Layer::Blur(i) => self.e.blurs.get(i).map(|b| Timing { at:b.at, length:b.length }),
            _ => None,
        }
    }

    pub(super) fn set_timing(&mut self, layer: Layer, time: Timing) {
        match layer {
            Layer::Text(i) => if let Some(t) = self.e.texts.get_mut(i) {
                t.at = time.at;
                if let Some(chat) = &t.chat {
                    if let Some(reel) = self.e.reel.as_ref() {
                        t.length = Some(chat.length_on(self.e.a + t.at, Some(reel)));
                    }
                } else {
                    t.length = time.length;
                }
            },
            Layer::Blur(i) => if let Some(b) = self.e.blurs.get_mut(i) { (b.at,b.length) = (time.at,time.length); },
            _ => return,
        }
        self.ctx.request_repaint();
    }

    pub(super) fn select_overlay(&mut self, layer: Layer) {
        self.time_sel = None;
        self.tracks_sidebar_tab = 0;
        match layer {
            Layer::Text(i) => self.select_text(i),
            Layer::Blur(_) => {
                self.e.layer = Some(layer);
                self.studio.private_edit=false;
                self.tool = BLUR_TOOL;
                if self.tracks_expanded { self.tracks_preview = 1; }
            }
            _ => {}
        }
    }

    pub(super) fn jump_overlay(&mut self, layer: Layer, end: bool) {
        let Some(time) = self.timing(layer) else { return };
        let (a,b) = time.bounds(self.e.span().max(0.));
        let target = self.e.a + if end { (b - 1./30.).max(a) } else { a };
        if self.timeline_zoom > 1. {
            let at = inserted_time(target,self.e.a,&self.e.pauses());
            self.zoom_timeline(1., at, None);
        }
        self.seek_preview(target.min((self.e.b-0.001).max(self.e.a)));
    }

    pub(super) fn overlay_times(&mut self, ui: &mut Ui, p: &Pal, layer: Layer) -> [Rect; 3] {
        let mut fields = [Rect::NOTHING; 3];
        let Some(mut time) = self.timing(layer) else { return fields };
        let span = self.e.span().max(0.);
        let now = (self.player.now_pos() - self.e.a).clamp(0., span);
        let original = time;
        let mut show_end = false;
        let mut play = false;
        let width = ui.available_width();
        // По той же системе отсчёта, что и у субтитров, даже после обрезки начала.
        ui.push_id(("overlay_time", self.tool, match layer { Layer::Text(i) | Layer::Blur(i) => i, _=>0 }), |ui| {
            for (row, label) in [crate::t("Начало"),crate::t("Конец"),crate::t("Длина")].iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.;
                    w::form_label(ui,p,label,if width >= 294. { 74. } else { 54. },true);
                    let (a,b) = time.bounds(span);
                    let mut value = [self.e.a + a, self.e.a + b, b-a][row];
                    let field_w = (ui.available_width()-96.).clamp(85.,146.);
                    let input = ui.add_sized(vec2(field_w,w::CTL_H), w::time_field(&mut value,2).speed(0.01))
                        .on_hover_text(crate::t("Нажми и введи секунды или время в формате 1:23,45. Можно потянуть мышью."));
                    fields[row] = input.rect;
                    if input.changed() && value.is_finite() {
                        time = if row == 2 { time.drag(2, a+value, span) }
                            else { time.set_edge(row == 1, value-self.e.a, span) };
                        show_end = row != 0;
                    }
                    if row < 2 {
                        let compact = ui.available_width() < w::button_width(ui,"Здесь");
                        let hint = if row == 0 { crate::t("Начать с текущего кадра") } else { crate::t("Закончить на текущем кадре") };
                        if w::button_compact(ui,p,"Здесь",Kind::Soft,compact).on_hover_text(hint).clicked() {
                            time = time.set_edge(row == 1, now, span);
                            show_end = row == 1;
                        }
                    } else if w::button(ui,p,"До конца",Kind::Soft).on_hover_text(crate::t("Продлить до конца отрезка")).clicked() {
                        time.at = time.at.min((span-0.1).max(0.));
                        time.length = None;
                    }
                });
            }
        });
        if original != time {
            self.set_timing(layer, time);
            if !ui.input(|i| i.pointer.primary_down()) { self.jump_overlay(layer,show_end); }
        }
        ui.horizontal_wrapped(|ui| {
            play = w::button(ui,p,"Показать",Kind::Soft).on_hover_text(crate::t("Проиграть с начала эффекта")).clicked();
            if matches!(layer, Layer::Text(_)) && w::button(ui,p,"По центру",Kind::Soft)
                .on_hover_text(crate::t("Выровнять надпись по горизонтали")).clicked()
                && let Layer::Text(i) = layer { self.e.texts[i].x = 0.5; }
            let compact = ui.available_size_before_wrap().x < w::button_width(ui,"Удалить");
            if w::button_compact(ui,p,"Удалить",Kind::Ghost,compact).on_hover_text(crate::t("Удалить выбранный слой · Delete")).clicked() {
                self.delete_selected();
            }
        });
        if play {
            self.jump_overlay(layer,false);
            if !self.player.playing { self.toggle_play(); }
        }
        fields
    }

    pub(super) fn add_text_at_cursor(&mut self) {
        let fonts = paint::available();
        if self.text_input.trim().is_empty() {
            self.say(crate::t("Впиши текст надписи."));
            return;
        }
        if fonts.is_empty() {
            self.say(crate::t("Не нашёл системных шрифтов."));
            return;
        }
        let n = self.e.texts.len();
        let now = self.player.now_pos() - self.e.a;
        let time = Timing::new(now, self.e.span());
        let mut text = Text {
            chat: None,
            text: self.text_input.trim().into(),
            font: if fonts.contains(&self.text_font) { self.text_font.clone() } else { fonts[0].clone() },
            size: self.text_size,
            color: self.text_hex.clone().unwrap_or_else(|| paint::COLORS[self.text_color].0.into()),
            x: 0.5, y: 0.18 + 0.1 * (n % 5) as f64,
            anim: TEXT_ANIMS[self.text_anim].into(),
            out: edit::TEXT_OUTS[self.text_out].into(),
            at: time.at, length: time.length,
        };
        text.avoid_overlap(&self.e.texts, self.e.out_size());
        self.e.texts.push(text);
        self.select_text(n);
        self.jump_overlay(Layer::Text(n),false);
    }

    pub(super) fn add_blur(&mut self, rect: Rect4) {
        let time = Timing::new(self.player.now_pos()-self.e.a,self.e.span());
        let layer = Layer::Blur(self.e.blurs.len());
        self.e.blurs.push(edit::BlurRegion { auto:false,review:false,feather:false, rect, strength: 65., at:time.at, length:time.length });
        self.select_overlay(layer);
        self.jump_overlay(layer,false);
    }

    pub(super) fn tool_blurs(&mut self, ui: &mut Ui, p: &Pal) {
        self.auto_blur_ui(ui,p);
        ui.push_id("studio-privacy",|ui|self.studio_privacy(ui,p));
        let mut selected = match self.e.layer {
            Some(Layer::Blur(i)) if i < self.e.blurs.len() => Some(i),
            _ => None,
        };
        ui.horizontal_wrapped(|ui| {
            if w::button(ui,p,"Добавить область",Kind::Accent).clicked() {
                self.add_blur([0.22,0.38,0.78,0.62]);
                selected = self.e.blurs.len().checked_sub(1);
            }
            if !self.e.blurs.is_empty() {
                let mut index = selected;
                egui::ComboBox::from_id_salt("blur_items")
                    .selected_text(index.map_or_else(||crate::t("Выбрать").into(),|i|crate::tf!("Область {}",i+1)))
                    .width(112.).show_combo(ui,|ui| {
                        for i in 0..self.e.blurs.len() {
                            ui.fc_value(&mut index,Some(i),crate::tf!("Область {}",i+1));
                        }
                    });
                if let Some(i) = index.filter(|_| index != selected) {
                    self.select_overlay(Layer::Blur(i));
                    self.jump_overlay(Layer::Blur(i),false);
                    selected = index;
                }
            }
        });
        w::wrap(ui,p,crate::t("Обведи участок на превью результата. Тяни за середину, чтобы переместить, за края — чтобы изменить размер."), w::T_HINT,true);
        w::wrap(ui,p,crate::t("Размываются видео и дорожки ниже этой области. Перетащи надпись выше, чтобы она осталась чёткой."),w::T_HINT,true);
        if (self.large_preview == Some(0)
            || (self.large_preview.is_none() && self.tracks_expanded && self.tracks_preview == 0))
            && w::button(ui,p,"Показать результат",Kind::Soft).clicked() {
                if self.large_preview.is_some() { self.preview_mode(Some(1)); }
                else { self.tracks_preview = 1; }
            }
        if let Some(i) = selected {
            w::line(ui,p);
            ui.horizontal(|ui| {
                w::form_label(ui,p,"Сила",74.,true);
                tools::fit_value_slider(ui, 0.);
                crate::w::number(ui,egui::Slider::new(&mut self.e.blurs[i].strength,1.0..=100.0).integer().suffix(" %"));
            });
            w::check(ui,p,&mut self.e.blurs[i].feather,"Мягкие края");
            self.overlay_times(ui,p,Layer::Blur(i));
            self.animate_controls(ui,p,edit::studio::keys::Target::Blur(i));
        }
    }

    /// Мышь действует в координатах итоговой картинки. Пока рисуем новую
    /// область, в историю ничего не попадает, короткий клик её не создаёт.
    pub(super) fn blur_canvas(&mut self, ui:&Ui, p:&Pal, r:Rect, resp:&egui::Response, active:&[usize]) {
        let painter = ui.painter_at(r);
        let point = |x:f64,y:f64| r.min+vec2(x as f32*r.width(),y as f32*r.height());
        let screen = |q:Rect4| Rect::from_two_pos(point(q[0],q[1]),point(q[2],q[3]));
        let norm = |q:Rect| [
            ((q.left()-r.left())/r.width()).clamp(0.,1.) as f64,
            ((q.top()-r.top())/r.height()).clamp(0.,1.) as f64,
            ((q.right()-r.left())/r.width()).clamp(0.,1.) as f64,
            ((q.bottom()-r.top())/r.height()).clamp(0.,1.) as f64,
        ];
        let selected = match self.e.layer {
            Some(Layer::Blur(i)) if active.contains(&i) => Some(i),
            _ => None,
        };
        let hit = |pos:Pos2| {
            if let Some(i) = selected {
                let b = screen(self.e.blurs[i].rect);
                if let Some(part) = region_part(b,pos) { return Some((i,part)); }
            }
            active.iter().rev().copied().find(|&i| screen(self.e.blurs[i].rect).contains(pos))
                .map(|i|(i,Part::Body))
        };
        let hovered = resp.hover_pos().and_then(hit);
        let (pressed,down,cursor,origin) = ui.input(|i|(i.pointer.primary_pressed(),i.pointer.primary_down(),
            i.pointer.interact_pos(),i.pointer.press_origin()));
        if ((pressed && resp.is_pointer_button_down_on()) || (resp.drag_started() && self.blur_drag.is_none()))
            && let Some(pos) = origin.or(cursor).filter(|pos| r.contains(*pos)) {
                let pick = hit(pos);
                if self.watching() { self.seek_preview(self.player.now_pos()); }
                let drag = if let Some((i,part)) = pick {
                    self.e.layer = Some(Layer::Blur(i));
                    BlurDrag { index:Some(i), part, initial:self.e.blurs[i].rect, origin:pos }
                } else {
                    BlurDrag { index:None, part:Part::Body, initial:[0.;4], origin:pos }
                };
                self.blur_drag = Some(drag);
            }
        let release = !down || resp.drag_stopped();
        if let (Some(d),Some(pos)) = (self.blur_drag,cursor) {
            let pos = pos.clamp(r.min,r.max);
            if let Some(i) = d.index {
                if let Some(b) = self.e.blurs.get_mut(i)
                    && (pos.distance(d.origin) > 0.1 || resp.dragged() || resp.drag_stopped()) {
                        let rect = region_drag(screen(d.initial),d.part,pos-d.origin,r);
                        b.rect = norm(rect);
                    }
            } else {
                let draft = Rect::from_two_pos(d.origin,pos);
                if draft.width() >= 5. && draft.height() >= 5. {
                    if release { self.add_blur(norm(draft)); }
                    else {
                        painter.rect_filled(draft,0.,p.accent.gamma_multiply(0.23));
                        frame_stroke(&painter,draft,p.accent,1.5);
                    }
                }
            }
            ui.ctx().request_repaint();
        }
        if release { self.blur_drag = None; }
        if !self.watching()
            && let Some(b) = selected.and_then(|i| self.e.blurs.get(i)) {
            let rect = screen(b.rect);
            frame_stroke(&painter,rect,p.accent,1.5);
            for (i,c) in [rect.left_top(),rect.right_top(),rect.left_bottom(),rect.right_bottom()].into_iter().enumerate() {
                handle(&painter,c,vec2(8.,8.),p,hovered.is_some_and(|(_,part)|part==Part::Corner(i)));
            }
            }
        if resp.hovered() || self.blur_drag.is_some() {
            let part = match self.blur_drag {
                Some(d) => d.index.map(|_|d.part),
                None => hovered.map(|(_,part)|part),
            };
            ui.ctx().set_cursor_icon(match part {
                Some(Part::Body) if down => egui::CursorIcon::Grabbing,
                Some(Part::Body) => egui::CursorIcon::Grab,
                Some(Part::Corner(0|3)) => egui::CursorIcon::ResizeNwSe,
                Some(Part::Corner(_)) => egui::CursorIcon::ResizeNeSw,
                Some(Part::Edge(0|1)) => egui::CursorIcon::ResizeHorizontal,
                Some(Part::Edge(_)) => egui::CursorIcon::ResizeVertical,
                None => egui::CursorIcon::Crosshair,
            });
        }
    }
}

pub(super) fn region_part(b:Rect, pos:Pos2) -> Option<Part> {
    if !b.expand(7.).contains(pos) { return None; }
    let near = |x:f32,a:f32,b:f32| {
        let radius = ((b-a)*0.25).clamp(1.,7.);
        if (x-a).abs() <= radius { Some(0) }
        else if (x-b).abs() <= radius { Some(1) }
        else { None }
    };
    match (near(pos.x,b.left(),b.right()),near(pos.y,b.top(),b.bottom())) {
        (Some(x),Some(y)) => Some(Part::Corner(x+2*y)),
        (Some(x),None) => Some(Part::Edge(x)),
        (None,Some(y)) => Some(Part::Edge(y+2)),
        _ => b.contains(pos).then_some(Part::Body),
    }
}

pub(super) fn region_drag(mut b:Rect, part:Part, delta:Vec2, canvas:Rect) -> Rect {
    if part == Part::Body {
        let shift = |v:f32,lo:f32,hi:f32| v.clamp(lo,hi.max(lo));
        return b.translate(vec2(shift(delta.x,canvas.left()-b.left(),canvas.right()-b.right()),
            shift(delta.y,canvas.top()-b.top(),canvas.bottom()-b.bottom())));
    }
    let dx = b.width().min(9.);
    let dy = b.height().min(9.);
    if matches!(part,Part::Edge(0) | Part::Corner(0|2)) {
        b.min.x = (b.min.x+delta.x).min(b.max.x-dx).max(canvas.left());
    }
    if matches!(part,Part::Edge(1) | Part::Corner(1|3)) {
        b.max.x = (b.max.x+delta.x).max(b.min.x+dx).min(canvas.right());
    }
    if matches!(part,Part::Edge(2) | Part::Corner(0|1)) {
        b.min.y = (b.min.y+delta.y).min(b.max.y-dy).max(canvas.top());
    }
    if matches!(part,Part::Edge(3) | Part::Corner(2|3)) {
        b.max.y = (b.max.y+delta.y).max(b.min.y+dy).min(canvas.bottom());
    }
    b
}
