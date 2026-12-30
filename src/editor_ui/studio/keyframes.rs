use super::*;
use edit::studio::keys::SNAP;

#[derive(Default)]
pub(super) struct KeyUi {
    open: Option<Target>,
    active: Option<(Target, Param)>,
    curve: Curve,
    copied: Option<(Param, Key)>,
    drag: Option<(Target, Param, Key)>,
}
fn diamond(painter: &egui::Painter, c: Pos2, r: f32, ink: Color32, filled: bool, phase: f32) {
    // Keep the frame at c.x. Opening the horizontal diagonal never changes the keyed state.
    let half = r * (1. + 0.4 * phase * phase * (3. - 2. * phase));
    let points = vec![
        c + vec2(0., -r),
        c + vec2(half, 0.),
        c + vec2(0., r),
        c + vec2(-half, 0.),
    ];
    painter.add(egui::Shape::convex_polygon(
        points,
        if filled { ink } else { Color32::TRANSPARENT },
        Stroke::new(1.6, ink),
    ));
}
fn mark(ui: &mut Ui, p: &Pal, name: &str, on: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(vec2(25., 26.), Sense::click());
    let action = if on {
        crate::t("Удалить ключ")
    } else {
        crate::t("Поставить ключ")
    };
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            resp.enabled(),
            format!("{action} · {name}"),
        )
    });
    let color = if resp.hovered() || resp.has_focus() || on {
        crate::w::mark(p)
    } else {
        p.muted
    };
    let phase = w::symbol_phase(ui, resp.id, resp.enabled() && (resp.hovered() || resp.has_focus()));
    diamond(ui.painter(), r.center(), 6., color, on, phase);
    if resp.has_focus() {
        ui.painter().rect_stroke(
            r.shrink(1.),
            4.,
            Stroke::new(1., p.text),
            StrokeKind::Inside,
        );
    }
    resp.on_hover_text(format!("{action} · {name}"))
        .on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn key_position(e: &Edit, target: Target, at: f64) -> (f64, f64) {
    let Some(start) = target.object_start(e) else {
        return (at, inserted_time(at, e.a, &e.pauses()));
    };
    let composed = if let Target::Banner(i) = target {
        at + e.cm(start) + e.shift(i)
    } else {
        at + e.mapped_time(start.max(0.)) - (-start).max(0.)
    };
    let mut time = composed;
    for (p, d) in e.pauses() {
        let p = e.cm(p);
        if time < p {
            break;
        }
        if time < p + d {
            time = p;
            break;
        }
        time -= d;
    }
    let before_cuts = time;
    for (a, b) in e.cuts() {
        if time < a {
            break;
        }
        time += b - a;
    }
    (
        (e.a + time).clamp(0., e.dur.max(0.)),
        (e.a + composed + time - before_cuts).max(0.),
    )
}
fn lane_name(target: Target, param: Param) -> String {
    let object = match target {
        Target::Frame(i) => crate::tf!("Р{}", i.saturating_add(1)),
        Target::Blur(i) => crate::tf!("Б{}", i.saturating_add(1)),
        Target::Banner(i) => crate::tf!("М{}", i.saturating_add(1)),
        Target::Label(i) => crate::tf!("Т{}", i.saturating_add(1)),
        Target::Sound => crate::t("Звук").to_owned(),
    };
    let label = match param {
        Param::X => "X",
        Param::Y => "Y",
        Param::Opacity => crate::t("Видимость"),
        Param::Volume => crate::t("Уровень"),
        Param::Strength => crate::t("Размытие"),
        Param::Zoom => crate::t("Зум"),
        _ => param.info().0,
    };
    format!("{object} · {label}")
}
impl EditorUi {
    fn key_end(&self, target: Target) -> f64 {
        match target {
            Target::Banner(i) => self.e.banners.get(i).map_or(0., |b| b.d),
            Target::Label(_) | Target::Blur(_) => {
                target.layer().and_then(|l| self.timing(l)).map_or(0., |t| {
                    let (a, b) = t.bounds(self.e.span());
                    self.e.mapped_time(b) - self.e.mapped_time(a) + (-t.at).max(0.)
                })
            }
            _ => self.e.dur,
        }
    }
    fn key_time(&self, target: Target) -> f64 {
        let at = self.player.now_pos();
        let rel = at - self.e.a;
        let output = self.timeline_position() - self.e.a - (rel - self.e.cm(rel));
        target.local_time(&self.e, at, output)
    }
    fn jump_key(&mut self, target: Target, time: f64) {
        let (source, at) = key_position(&self.e, target, time);
        self.seek_timeline(at, source, true);
        self.scrub = None;
        if self.timeline_zoom > 1. {
            self.zoom_timeline(1., self.timeline_position(), None);
        }
        self.ctx.request_repaint();
    }
    pub(in crate::editor_ui) fn animate_controls(&mut self, ui: &mut Ui, p: &Pal, target: Target) {
        if matches!(target, Target::Frame(_)) && self.reveal_favorite(ui, Favorite::FrameKeys) {
            self.studio.key.open = Some(target);
        }
        let size = self
            .e
            .studio
            .tracks
            .iter()
            .filter(|t| t.target == target)
            .map(|t| t.keys.len())
            .sum::<usize>();
        let open = self.studio.key.open == Some(target);
        let title = if size == 0 {
            crate::t("Ключевые кадры").to_string()
        } else {
            crate::tf!("Ключевые кадры · {size}")
        };
        let toggle = ui
            .horizontal(|ui| {
                let (r, resp) = ui.allocate_exact_size(vec2(17., 25.), Sense::click());
                let button = w::button(ui, p, &title, Kind::Soft);
                let hot = resp.hovered() || resp.has_focus() || button.hovered() || button.has_focus();
                diamond(
                    ui.painter(),
                    r.center(),
                    5.,
                    if size > 0 { crate::w::mark(p) } else { p.muted },
                    size > 0,
                    w::symbol_phase(ui, resp.id, resp.enabled() && hot),
                );
                resp.clicked() || button.clicked()
            })
            .inner;
        if toggle {
            self.studio.key.open = (!open).then_some(target);
        }
        if self.studio.key.open != Some(target) {
            return;
        }
        if matches!(target, Target::Frame(_)) { self.favorite_detail(ui, Favorite::FrameKeys); }
        self.first_tip(ui, p, "keyframes", crate::t("Нажми ромб у параметра. Перемести курсор и задай следующее значение."));
        let at = self.key_time(target);
        let maximum = self.key_end(target);
        let editable = at >= -1e-6 && at <= maximum + 1e-6;
        if !editable {
            w::wrap(
                ui,
                p,
                crate::t("Перейди на участок с этим объектом."),
                w::T_HINT,
                true,
            );
            if w::button(ui, p, "К началу объекта", Kind::Soft).clicked() {
                self.jump_key(target, 0.);
            }
        }
        let at = at.max(0.);
        let focus = self
            .studio
            .key
            .active
            .filter(|(t, _)| *t == target)
            .map(|v| v.1)
            .or_else(|| {
                self.e
                    .studio
                    .tracks
                    .iter()
                    .find(|t| t.target == target)
                    .map(|t| t.param)
            })
            .unwrap_or(target.params()[0]);
        ui.add_enabled_ui(editable,|ui|{
            for &param in target.params(){
                let (name,min,max,_)=param.info();
                let track=self.e.studio.track(target,param);
                let index=track.and_then(|t|t.exact(at));
                let exact=track.zip(index).map(|(t,i)|t.keys[i]);
                let value=exact.map(|k|k.value).unwrap_or_else(||self.e.studio.value(target,param,at,target.rest(&self.e,param)));
                let mut next=value;
                let mut tapped=false;
                let mut selected=false;
                ui.horizontal_wrapped(|ui|{
                    ui.spacing_mut().item_spacing.x=3.;
                    tapped=mark(ui,p,name,index.is_some()).clicked();
                    let color=if focus==param{p.text}else{p.muted};
                    let name=ui.add(egui::Label::new(egui::RichText::new(name).color(color).font(w::f(w::T_HINT))).sense(Sense::click()));
                    selected=name.clicked();
                    let unit=if param==Param::Rotate{"°"}else{" %"};
                    let control=w::number(ui,egui::DragValue::new(&mut next).range(min..=max).speed(0.5).max_decimals(1).suffix(unit));
                    control.labelled_by(name.id).on_hover_text(crate::t("Потяни, чтобы изменить значение и поставить ключ. Нажми для точного ввода."));
                });
                if tapped||selected||next!=value{self.studio.key.active=Some((target,param));}
                if tapped&&index.is_some(){
                    self.remove_key(target,param,at);
                }else if tapped||next!=value{
                    let curve=exact.map_or(self.studio.key.curve,|k|k.curve);
                    self.e.studio.put_key(target,param,Key{at,value:next,curve});
                }
            }
        });
        let Some(track) = self.e.studio.track(target, focus) else {
            return;
        };
        let previous = track.keys.iter().rev().find(|k| k.at < at - SNAP).copied();
        let next = track.keys.iter().find(|k| k.at > at + SNAP).copied();
        let exact = track.exact(at).map(|i| track.keys[i]);
        w::line(ui, p);
        w::label(
            ui,
            p,
            crate::tf!("{} · {} с", focus.info().0, w::time_label(at, 2)),
            w::T_HINT,
            false,
        );
        let mut curve = exact.map_or(self.studio.key.curve, |k| k.curve);
        let curves = [
            Curve::Linear,
            Curve::Smooth,
            Curve::EaseIn,
            Curve::EaseOut,
            Curve::Hold,
        ]
        .map(|v| (v, v.label()));
        if combo(ui, p, crate::t("Переход"), &mut curve, &curves) {
            self.studio.key.curve = curve;
            if let Some(key) = exact {
                self.e.studio.put_key(target, focus, Key { curve, ..key });
            }
        }
        ui.horizontal_wrapped(|ui| {
            for (title, key) in [(crate::t("Назад"), previous), (crate::t("Вперёд"), next)] {
                if btn_if(ui, p, title, Kind::Soft, key.is_some()).clicked()
                    && let Some(k) = key
                {
                    self.jump_key(target, k.at);
                }
            }
            if btn_if(ui, p, "Копировать", Kind::Soft, exact.is_some()).clicked() {
                self.studio.key.copied = exact.map(|k| (focus, k));
            }
            let paste = self
                .studio
                .key
                .copied
                .filter(|(p, _)| *p == focus && editable);
            if btn_if(ui, p, "Вставить", Kind::Soft, paste.is_some()).clicked()
                && let Some((_, key)) = paste
            {
                self.e.studio.put_key(target, focus, Key { at, ..key });
            }
            if btn_if(ui, p, crate::t("Удалить ключ"), Kind::Ghost, exact.is_some()).clicked() {
                self.remove_key(target, focus, at);
            }
            if w::button(ui, p, "Сбросить параметр", Kind::Ghost).clicked() {
                self.e
                    .studio
                    .tracks
                    .retain(|t| t.target != target || t.param != focus);
            }
            if w::button(ui, p, "Сбросить анимацию", Kind::Ghost).clicked() {
                self.e.studio.tracks.retain(|t| t.target != target);
            }
        });
    }
    fn remove_key(&mut self, target: Target, param: Param, at: f64) {
        self.e.studio.tracks.retain_mut(|t| {
            if t.target == target
                && t.param == param
                && let Some(i) = t.exact(at)
            {
                t.keys.remove(i);
            }
            !t.keys.is_empty()
        });
    }
    pub(in crate::editor_ui) fn studio_lane_count(&self) -> usize {
        self.e.studio.tracks.len() + usize::from(!self.e.studio.privacy.areas.is_empty())
    }
    pub(in crate::editor_ui) fn studio_gutter(&self, ui: &Ui, p: &Pal, area: Rect, w: f32) {
        let end = area.bottom() - if self.has_scene_lane() { 28. } else { 0. };
        let y = end - 28. * self.studio_lane_count() as f32;
        let titles = self
            .e
            .studio
            .tracks
            .iter()
            .map(|t| lane_name(t.target, t.param))
            .chain((!self.e.studio.privacy.areas.is_empty()).then(|| crate::t("Личные данные").to_owned()));
        for (i, title) in titles.enumerate() {
            let r = Rect::from_min_size(
                pos2(area.left() + 3., y + 28. * i as f32),
                vec2(w - 5., 24.),
            );
            ui.painter_at(r).text(
                r.left_center(),
                Align2::LEFT_CENTER,
                title,
                w::f(10.5),
                p.text,
            );
        }
    }

    pub(in crate::editor_ui) fn studio_lanes(
        &mut self,
        ui: &Ui,
        p: &Pal,
        body: Rect,
        x: impl Fn(f64) -> f32,
        tt: impl Fn(f32) -> f64,
        display_x: impl Fn(f64) -> f32,
        display_time: impl Fn(f32) -> f64,
        begin: bool,
        down: bool,
        pointer: Option<Pos2>,
        origin: Option<Pos2>,
    ) -> bool {
        let count = self.studio_lane_count();
        if count == 0 {
            self.studio.key.drag = None;
            return false;
        }
        let bottom = body.bottom() - if self.has_scene_lane() { 28. } else { 0. };
        let top = bottom - 28. * count as f32;
        let row = |i: usize| {
            Rect::from_min_size(
                pos2(body.left() + 8., top + 28. * i as f32),
                vec2((body.width() - 16.).max(1.), 24.),
            )
        };
        let click = origin.or(pointer).filter(|p| ui.clip_rect().contains(*p));
        let mut hit = false;
        let mut select = None;
        let mut private = None;
        for (i, t) in self.e.studio.tracks.iter().enumerate() {
            let line = row(i);
            let painter = ui.painter_at(line);
            let active = self.studio.key.active == Some((t.target, t.param));
            if p.glass {
                crate::w::paint_control_surface(&painter,line,p,4);
                if active {painter.rect_filled(line,4.,p.text.gamma_multiply(0.14));}
            } else {
                painter.rect_filled(line, 4., if active { p.sel } else { p.soft });
            }
            let mut grab = None;
            let name = format!("{} · {}", t.target.title(), t.param.info().0);
            let mut best = 10.;
            for k in &t.keys {
                let c = pos2(
                    display_x(key_position(&self.e, t.target, k.at).1),
                    line.center().y,
                );
                if c.x < line.left() - 6. || c.x > line.right() + 6. {
                    continue;
                }
                let near = !down && ui.is_enabled() && pointer.is_some_and(|at|
                    (at.x - c.x).abs() < 10. && ui.rect_contains_pointer(line));
                let id = ui.scope_id().with(("key-diamond", t.target, t.param, k.at.to_bits()));
                let phase = w::symbol_phase(ui, id, near);
                diamond(&painter, c, 5., crate::w::mark(p), true, if down { 0. } else { phase });
                if let Some(pp) = click
                    && line.contains(pp)
                    && (pp.x - c.x).abs() < best
                {
                    best = (pp.x - c.x).abs();
                    grab = Some(*k);
                }
            }
            if pointer.is_some_and(|p| line.contains(p) && ui.clip_rect().contains(p)) {
                self.lane_hint = Some(crate::tf!("{name} · перетащи ромб, чтобы передвинуть ключ"));
            }
            if click.is_some_and(|p| line.contains(p)) {
                hit = true;
                if begin && self.studio.key.drag.is_none() {
                    select = Some((t.target, t.param, grab));
                }
            }
        }
        if !self.e.studio.privacy.areas.is_empty() {
            let line = row(count - 1);
            let painter = ui.painter_at(line);
            if p.glass {crate::w::paint_control_surface(&painter,line,p,4);}
            else {painter.rect_filled(line, 4., p.soft);}
            for (i, a) in self.e.studio.privacy.areas.iter().enumerate() {
                let region = Rect::from_min_max(
                    pos2(x(a.from), line.top()),
                    pos2(x(a.to).max(x(a.from) + 2.), line.bottom()),
                )
                .intersect(line);
                if !region.is_positive() {
                    continue;
                }
                let selected = self.studio.selected == Some(i) && self.studio.private_edit;
                painter.rect_filled(region, 4., if selected { crate::w::mark(p) } else { p.sel });
                painter.rect_stroke(region, 4., Stroke::new(1., crate::w::mark(p)), StrokeKind::Inside);
                lane_label(
                    &painter,
                    region,
                    a.kind.label(),
                    if selected { if p.glass {p.card} else {p.on_accent} } else {p.text},
                );
                if begin && click.is_some_and(|p| region.contains(p)) {
                    private = Some(i);
                }
            }
            if pointer.is_some_and(|p| line.contains(p)) {
                self.lane_hint = Some(crate::t("Личные данные · перейти к маске").into());
            }
            hit |= click.is_some_and(|p| line.contains(p));
        }
        if let Some(i) = private {
            self.select_private(i);
        }
        if let Some((target, param, key)) = select {
            self.studio.key.active = Some((target, param));
            self.studio.key.open = Some(target);
            self.time_sel = None;
            match target {
                Target::Frame(i) => {
                    self.set_tool(0, 0.);
                    if i < self.e.rects.len() {
                        self.e.active = i;
                    }
                }
                Target::Banner(i) => {
                    self.set_tool(3, 0.);
                    self.e.layer = Some(Layer::Banner(i));
                }
                Target::Label(i) => self.select_overlay(Layer::Text(i)),
                Target::Blur(i) => {
                    self.studio.private_edit = false;
                    self.select_overlay(Layer::Blur(i));
                }
                Target::Sound => {
                    if !down {
                        self.timeline_tools.open = Some(TimelineGroup::Audio);
                    }
                }
            }
            if let Some(key) = key {
                self.jump_key(target, key.at);
                if down {
                    self.studio.key.drag = Some((target, param, key));
                }
            } else if let Some(pp) = click {
                self.seek_timeline(display_time(pp.x), tt(pp.x), true);
                self.scrub = None;
            }
        }
        if let Some((target, param, key)) = self.studio.key.drag {
            hit = true;
            if let Some(pos) = pointer
                && origin.is_some_and(|start| (pos.x - start.x).abs() > 1.5)
            {
                let source = tt(pos.x).clamp(0., self.e.dur.max(0.));
                let elapsed = source - self.e.a;
                let output = display_time(pos.x) - self.e.a - (elapsed - self.e.cm(elapsed));
                let at = target
                    .local_time(&self.e, source, output)
                    .clamp(0., self.key_end(target).max(0.));
                let mut next = Key { at, ..key };
                if let Some(t) = self.e.studio.track(target, param)
                    && let Some(i) = t.exact(key.at)
                {
                    let lo = if i == 0 {
                        0.
                    } else {
                        t.keys[i - 1].at + SNAP * 1.1
                    };
                    let hi = t
                        .keys
                        .get(i + 1)
                        .map_or(f64::INFINITY, |k| k.at - SNAP * 1.1);
                    next.at = next.at.clamp(lo, hi.max(lo));
                }
                if let Some(t) = self
                    .e
                    .studio
                    .tracks
                    .iter_mut()
                    .find(|t| t.target == target && t.param == param)
                    && let Some(i) = t.exact(key.at)
                {
                    t.keys.remove(i);
                    t.put(next);
                    self.studio.key.drag = Some((target, param, next));
                    let (source, at) = key_position(&self.e, target, next.at);
                    self.seek_timeline(at, source, !down);
                }
            }
            if !down {
                self.scrub = None;
                self.studio.key.drag = None;
            }
            ui.ctx().request_repaint();
        }
        hit
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paused_banner_keys_survive_trim_cut_and_stacked_pauses() {
        let mut e = Edit {
            a: 10.,
            b: 20.,
            dur: 25.,
            ..Default::default()
        };
        e.ranges.push(edit::Range {
            t0: 1.,
            t1: 2.,
            cut: true,
            beep: 0.,
            sound: Default::default(),
        });
        for d in [0.5, 1.5] {
            e.banners.push(edit::Banner {
                chroma: None,
                path: String::new(),
                x: 0.5,
                y: 0.5,
                w: 0.5,
                t: 4.,
                d,
                max: d,
                video: false,
                pause: true,
                aspect: 1.,
                anim: String::new(),
                out: String::new(),
                vol: 0.,
                sound: false,
                blur: false,
            });
        }
        let first = Target::Banner(0);
        let second = Target::Banner(1);
        assert_eq!(key_position(&e, first, 0.25), (14., 14.25));
        assert_eq!(key_position(&e, second, 1.), (14., 15.5));
        assert_eq!(key_position(&e, Target::Frame(0), 16.5), (16.5, 18.5));
        for (target, at) in [
            (first, 0.1),
            (second, 0.3),
            (second, 1.45),
            (Target::Sound, 18.),
        ] {
            let (source, display) = key_position(&e, target, at);
            let rel = source - e.a;
            let output = display - e.a - (rel - e.cm(rel));
            assert!((target.local_time(&e, source, output) - at).abs() < 1e-8);
        }
    }
}
