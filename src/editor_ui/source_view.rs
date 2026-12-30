//! Рамки исходника, их границы и перетаскивание.
use super::*;

impl EditorUi {
    pub(super) fn source_view(&mut self, ui: &mut Ui, p: &Pal, vr: Rect, resp: &egui::Response) {
        let pnt = ui.painter_at(vr);
        pnt.rect_filled(vr, CornerRadius::same(10), Color32::BLACK);
        let (w0, h0) = (self.e.size.0 as f32, self.e.size.1 as f32);
        let k = (vr.width() / w0).min(vr.height() / h0);
        let img = Rect::from_center_size(vr.center(), vec2(w0 * k, h0 * k));
        if let Some(t) = &self.frame_tex {
            pnt.image(
                t.id(),
                img,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            self.first_frame_status(&pnt, vr);
        }
        // всё рисуется по целым пикселям экрана: линии в один пиксель остаются чёткими
        let ppp = ui.pixels_per_point();
        let px = |v: f32| (v * ppp).round() / ppp;
        let to = |r: edit::Rect4| {
            Rect::from_min_max(
                pos2(
                    px(img.left() + r[0] as f32 * img.width()),
                    px(img.top() + r[1] as f32 * img.height()),
                ),
                pos2(
                    px(img.left() + r[2] as f32 * img.width()),
                    px(img.top() + r[3] as f32 * img.height()),
                ),
            )
        };
        let pt = |pos: Pos2| {
            [
                ((pos.x - img.left()) / img.width()).clamp(0.0, 1.0) as f64,
                ((pos.y - img.top()) / img.height()).clamp(0.0, 1.0) as f64,
            ]
        };
        let (tx, ty) = (10.0 / img.width() as f64, 10.0 / img.height() as f64);
        // что под мышью или что сейчас тянем: это подсвечивается и задаёт курсор
        let hot: Option<(usize, Part)> = match self.grab {
            Some(Grab::Move(i, ..)) => Some((i, Part::Body)),
            Some(Grab::Size(i, a)) => self
                .e
                .editable()
                .into_iter()
                .find(|q| q.0 == i)
                .map(|(_, r)| (i, Part::Corner(far_corner(r, a)))),
            Some(Grab::Edge(i, s)) => Some((i, Part::Edge(s))),
            Some(Grab::New(_)) => None,
            None => resp.hover_pos().filter(|_| resp.hovered()).and_then(|hp| {
                let [x, y] = pt(hp);
                self.frame_hit(x, y, tx, ty).map(|(i, _, part)| (i, part))
            }),
        };
        // рамки на экране: (номер, место, подпись, выбрана, тянется ли за уголки, тянется ли за стороны)
        let mut frames: Vec<(usize, Rect, Option<String>, bool, bool, bool)> = vec![];
        match self.e.mode.as_str() {
            "fill" => frames.push((0, to(self.e.fill_rect()), None, true, false, false)),
            "crop" => frames.push((0, to(self.e.fill_rect()), None, true, true, false)),
            "split" => {
                let sh = self.e.shares();
                for (i, fr) in self.e.rects.iter().enumerate() {
                    let tag = format!(
                        "{} · {:.0}%{}",
                        crate::i18n::region_label(&fr.name),
                        sh[i],
                        if fr.free { crate::t(" · свободно") } else { "" }
                    );
                    frames.push((i, to(fr.rect), Some(tag), i == self.e.active, true, fr.free));
                }
                // выбранная рисуется последней, поверх остальных
                frames.sort_by_key(|f| f.3);
            }
            _ => {
                if let Some(c) = self.e.crop {
                    frames.push((0, to(c), None, true, true, true));
                } else if self.e.shape != FrameShape::Rect {
                    frames.push((0, img, None, true, false, false));
                }
            }
        }
        if !frames.is_empty() {
            let holes: Vec<Rect> = frames
                .iter()
                .filter(|f| self.e.frame_shape(f.0) == FrameShape::Rect)
                .map(|f| f.1)
                .collect();
            dim_outside(
                &pnt,
                to([0.0, 0.0, 1.0, 1.0]),
                &holes,
                Color32::from_black_alpha(DIM),
            );
            // Сначала возвращаем яркость внутри всех масок, потом рисуем ручки.
            // Пересекающиеся рамки не затеняют друг друга.
            if let Some(texture) = &self.frame_tex {
                for (i, dst, ..) in &frames {
                    let shape = self.e.frame_shape(*i);
                    if shape == FrameShape::Rect {
                        continue;
                    }
                    let uv = |pos: Pos2| {
                        let [u, v] = pt(pos);
                        pos2(u as f32, v as f32)
                    };
                    let src = Rect::from_min_max(uv(dst.min), uv(dst.max));
                    frame_ui::paint(&pnt, texture.id(), *dst, src, shape);
                }
            }
        }
        let busy = self.grab.is_some();
        // The image underneath is independent of the wallpaper. Glass can
        // have a near-black accent, so pair the dark backing with white.
        let frame_color = if p.glass { Color32::WHITE } else { p.accent };
        for (i, r, tag, on, by_corner, by_edge) in &frames {
            let (i, r) = (*i, *r);
            let mine = hot.filter(|h| h.0 == i).map(|h| h.1);
            let shape = self.e.frame_shape(i);
            if shape != FrameShape::Rect {
                frame_ui::outline(
                    &pnt,
                    r,
                    shape,
                    if *on {
                        frame_color
                    } else {
                        Color32::from_white_alpha(205)
                    },
                );
                if *on && (*by_corner || *by_edge) && (busy || mine.is_some()) {
                    let corners = [
                        r.left_top(),
                        r.right_top(),
                        r.right_bottom(),
                        r.left_bottom(),
                        r.left_top(),
                    ];
                    pnt.extend(egui::Shape::dashed_line(
                        &corners,
                        Stroke::new(1., Color32::from_white_alpha(148)),
                        4.,
                        4.,
                    ));
                }
            } else if *on {
                frame_stroke(&pnt, r, frame_color, 2.0);
            } else {
                // невыбранные рамки тихие: тонкая светлая линия, под мышью ярче
                frame_stroke(
                    &pnt,
                    r,
                    Color32::from_white_alpha(if mine.is_some() { 255 } else { 190 }),
                    1.0,
                );
            }
            if *on && busy {
                // пока рамку тянут, внутри видны трети: проще выровнять лицо или прицел
                for k in [1.0f32, 2.0] {
                    let (x, y) = (
                        px(r.left() + r.width() * k / 3.0),
                        px(r.top() + r.height() * k / 3.0),
                    );
                    for l in [
                        Rect::from_min_max(pos2(x, r.top()), pos2(x + 1.0, r.bottom())),
                        Rect::from_min_max(pos2(r.left(), y), pos2(r.right(), y + 1.0)),
                    ] {
                        pnt.rect_filled(l.expand(0.5), 0.0, Color32::from_black_alpha(40));
                        pnt.rect_filled(l, 0.0, Color32::from_white_alpha(90));
                    }
                }
            }
            if let Some(t) = tag {
                frame_tag(&pnt, p, r, img.intersect(vr), t, *on);
            }
            if *on {
                // ручки у края ролика сдвигаются внутрь, чтобы их не обрезало; хватать можно по-прежнему за сам угол
                let lim = vr.shrink(7.0);
                let keep = |q: Pos2| {
                    pos2(
                        q.x.clamp(lim.left(), lim.right().max(lim.left())),
                        q.y.clamp(lim.top(), lim.bottom().max(lim.top())),
                    )
                };
                if *by_edge {
                    let c = r.center();
                    for (s, q) in [
                        pos2(r.left(), c.y),
                        pos2(r.right(), c.y),
                        pos2(c.x, r.top()),
                        pos2(c.x, r.bottom()),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        // на короткой стороне ручка слилась бы с уголками; тянуть сторону можно и без неё
                        if (if s < 2 { r.height() } else { r.width() }) >= 48.0 {
                            handle(
                                &pnt,
                                keep(q),
                                if s < 2 { vec2(6.0, 18.0) } else { vec2(18.0, 6.0) },
                                p,
                                mine == Some(Part::Edge(s)),
                            );
                        }
                    }
                }
                if *by_corner {
                    for (k, q) in [r.left_top(), r.right_top(), r.left_bottom(), r.right_bottom()]
                        .into_iter()
                        .enumerate()
                    {
                        handle(&pnt, keep(q), vec2(10.0, 10.0), p, mine == Some(Part::Corner(k)));
                    }
                }
            }
        }
        // мышь
        if resp.drag_started() || (resp.clicked() && self.grab.is_none()) {
            // перетаскивание начинается там, где нажали: к моменту drag_started мышь уже ушла на порог и могла выйти из зоны ручки
            let from = if resp.drag_started() {
                ui.input(|i| i.pointer.press_origin())
                    .or(resp.interact_pointer_pos())
            } else {
                resp.interact_pointer_pos()
            };
            if let Some(pos) = from {
                let [x, y] = pt(pos);
                self.grab = Some(match self.frame_hit(x, y, tx, ty) {
                    Some((i, r, Part::Corner(k))) => {
                        Grab::Size(i, [[r[2], r[3]], [r[0], r[3]], [r[2], r[1]], [r[0], r[1]]][k])
                    }
                    Some((i, _, Part::Edge(s))) => Grab::Edge(i, s),
                    Some((i, r, Part::Body)) => Grab::Move(i, [x, y], r),
                    None => Grab::New([x, y]),
                });
                if let (Some(Grab::Size(i, _) | Grab::Edge(i, _) | Grab::Move(i, ..)), true) =
                    (self.grab, self.e.mode == "split")
                {
                    self.e.active = i;
                    self.e.layer = None;
                    self.time_sel = None;
                    self.tool = 0;
                }
                if resp.clicked() {
                    // клик без движения рамки не меняет и обрезку не убирает; только в «Заполнить» рамка встаёт под курсор
                    if matches!(self.grab, Some(Grab::New(_))) && self.e.mode == "fill" {
                        self.apply_grab(x, y);
                    }
                    self.grab = None;
                }
            }
        }
        if resp.dragged()
            && let Some(pos) = resp.interact_pointer_pos() {
            let [x, y] = pt(pos);
            self.apply_grab(x, y);
            }
        if resp.drag_stopped() {
            self.end_grab();
        }
        if resp.hovered() {
            use egui::CursorIcon as C;
            ui.ctx().set_cursor_icon(match (self.grab, hot) {
                (Some(Grab::Move(..)), _) => C::Grabbing,
                (Some(Grab::New(_)), _) => C::Crosshair,
                (_, Some((_, Part::Corner(k)))) => {
                    if k == 0 || k == 3 {
                        C::ResizeNwSe
                    } else {
                        C::ResizeNeSw
                    }
                }
                (_, Some((_, Part::Edge(s)))) => {
                    if s < 2 {
                        C::ResizeHorizontal
                    } else {
                        C::ResizeVertical
                    }
                }
                (_, Some((_, Part::Body))) => C::Grab,
                _ => C::Crosshair,
            });
        }
    }

    /// Что под точкой (x, y) ролика: номер рамки, сама рамка и за что её берут. tx, ty — зона захвата в 10 точек в долях ролика.
    /// Сначала уголки и стороны всех рамок (выбранная первой), потом середины от меньшей рамки к большей:
    /// иначе середина выбранной рамки закрывала бы уголки и середины рамок внутри неё.
    fn frame_hit(&self, x: f64, y: f64, tx: f64, ty: f64) -> Option<(usize, Rect4, Part)> {
        let split = self.e.mode == "split";
        let mut list = self.e.editable();
        for &(i, r) in &list {
            let [x0, y0, x1, y1] = r;
            if self.e.mode != "fill" {
                let mut hit = None;
                for (k, (cx, cy)) in [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].into_iter().enumerate() {
                    if (x - cx).abs() <= tx && (y - cy).abs() <= ty {
                        hit = Some(k);
                    }
                }
                if let Some(k) = hit {
                    return Some((i, r, Part::Corner(k)));
                }
                // за стороны тянется только то, что режется свободно: рамка со свободной обрезкой и вырезанная область.
                // Зона — вся сторона, по 7 точек в обе стороны от линии.
                if self.e.mode != "crop" && (!split || self.e.rects[i].free) {
                    let (ex, ey) = (tx * 0.7, ty * 0.7);
                    let (in_x, in_y) = (x0 <= x && x <= x1, y0 <= y && y <= y1);
                    for (s, on) in [
                        (x - x0).abs() <= ex && in_y,
                        (x - x1).abs() <= ex && in_y,
                        (y - y0).abs() <= ey && in_x,
                        (y - y1).abs() <= ey && in_x,
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        if on {
                            return Some((i, r, Part::Edge(s)));
                        }
                    }
                }
            }
        }
        // сортировка устойчивая: при равной площади выбранная рамка остаётся первой
        list.sort_by(|a, b| {
            ((a.1[2] - a.1[0]) * (a.1[3] - a.1[1])).total_cmp(&((b.1[2] - b.1[0]) * (b.1[3] - b.1[1])))
        });
        for (i, r) in list {
            let [x0, y0, x1, y1] = r;
            if x0 - tx <= x && x <= x1 + tx && y0 - ty <= y && y <= y1 + ty {
                return Some((i, r, Part::Body));
            }
        }
        None
    }

    fn apply_grab(&mut self, x: f64, y: f64) {
        let Some(g) = self.grab else { return };
        match g {
            Grab::Move(i, p0, r) => {
                let (dx, dy) = (x - p0[0], y - p0[1]);
                let (w, h) = (r[2] - r[0], r[3] - r[1]);
                let nx = (r[0] + dx).clamp(0.0, (1.0 - w).max(0.0));
                let ny = (r[1] + dy).clamp(0.0, (1.0 - h).max(0.0));
                self.e.set_rect(i, [nx, ny, nx + w, ny + h]);
            }
            Grab::Size(i, a) => {
                if self.e.mode == "split" && self.e.rects[i].free {
                    let r = [a[0].min(x), a[1].min(y), a[0].max(x), a[1].max(y)];
                    if r[2] - r[0] > 0.04 && r[3] - r[1] > 0.04 {
                        self.e.set_rect(i, r);
                    }
                } else if matches!(self.e.mode.as_str(), "split" | "crop") {
                    let hh = if self.e.mode == "crop" {
                        self.e.main_h()
                    } else {
                        self.e.heights(self.e.main_h())[i]
                    } as f64;
                    let r = self.e.anchored(a[0], a[1], x, y, 1080.0 / hh);
                    // якорь у края ролика, а тянут наружу: места нет, рамка схлопнулась бы в ноль
                    if r[2] - r[0] >= 0.04 && r[3] - r[1] > 0.0 {
                        self.e.set_rect(i, r);
                    }
                } else {
                    let r = [a[0].min(x), a[1].min(y), a[0].max(x), a[1].max(y)];
                    if r[2] - r[0] > 0.04 && r[3] - r[1] > 0.04 {
                        self.e.crop = Some(r);
                    }
                }
            }
            Grab::Edge(i, side) => {
                // едет одна сторона: меняется только ширина или только высота; x и y уже зажаты в границы ролика
                if let Some((_, mut r)) = self.e.editable().into_iter().find(|q| q.0 == i) {
                    match side {
                        // сторона не заходит за противоположную и не выходит за ролик
                        0 => r[0] = x.min(r[2] - 0.04).max(0.0),
                        1 => r[2] = x.max(r[0] + 0.04).min(1.0),
                        2 => r[1] = y.min(r[3] - 0.04).max(0.0),
                        _ => r[3] = y.max(r[1] + 0.04).min(1.0),
                    }
                    self.e.set_rect(i, r);
                }
            }
            Grab::New(p0) => {
                let r = [p0[0].min(x), p0[1].min(y), p0[0].max(x), p0[1].max(y)];
                match self.e.mode.as_str() {
                    "fill" => self.e.fill_x = x,
                    "crop" => {
                        if r[2] - r[0] > 0.02 && r[3] - r[1] > 0.02 {
                            self.e.crop = Some(self.e.portrait_crop(r));
                        }
                    }
                    "split" => {
                        if self.e.rects[self.e.active].free {
                            if r[2] - r[0] > 0.04 && r[3] - r[1] > 0.04 {
                                self.e.rects[self.e.active].rect = r;
                            }
                        } else if r[2] - r[0] > 0.04 {
                            let hh = self.e.heights(self.e.main_h())[self.e.active] as f64;
                            self.e.rects[self.e.active].rect = self.e.aspect(r, 1080.0 / hh);
                        }
                    }
                    _ => self.e.crop = Some(r),
                }
            }
        }
        if self.need_blur() {
            self.make_blur();
        }
    }

    fn end_grab(&mut self) {
        if let Some(Grab::New(_)) = self.grab
            && let Some(c) = self.e.crop {
            if !matches!(self.e.mode.as_str(), "fill" | "split" | "crop")
                && (c[2] - c[0] < 0.08 || c[3] - c[1] < 0.08)
            {
                self.e.crop = None;
            }
            }
        self.grab = None;
    }

    /// Сдвиг начала клипа. Вырезанные куски и куски без звука привязаны к содержимому ролика,
    /// а хранятся в секундах от начала клипа: пересчитываем, чтобы они остались на тех же кадрах.
    pub(super) fn move_start(&mut self, na: f64) {
        let d = na - self.e.a;
        self.e.a = na;
        if d.abs() > 1e-9 {
            for r in self.e.ranges.iter_mut() {
                r.t0 -= d;
                r.t1 -= d;
            }
            // Сохраняем привязку к исходному кадру и при обратной обрезке.
            for t in &mut self.e.texts {
                t.at -= d;
            }
            for b in &mut self.e.blurs {
                b.at -= d;
            }
        }
    }
}
