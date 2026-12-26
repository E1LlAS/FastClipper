//! Keep egui's native controls for accessibility and input. Only replace
//! their visual shell in the widget's own paint range.
use super::motion::travel;
use super::*;
use std::{cell::Cell, rc::Rc};

fn scope() -> Id {
    Id::unique("liquid-controls")
}
pub(in crate::w) fn configure(ctx: &egui::Context, p: &Pal) {
    ctx.data_mut(|d| {
        if p.glass {
            d.insert_temp(scope(), *p);
        } else {
            d.remove::<Pal>(scope());
        }
    });
}

struct Native {
    p: Pal,
    slot: egui::layers::ShapeIdx,
}
impl Native {
    fn reserve(ui: &Ui) -> Option<Self> {
        let p = ui.ctx().data(|d| d.get_temp::<Pal>(scope()))?;
        Some(Self {
            p,
            slot: ui.painter().add(Shape::Noop),
        })
    }
    fn finish(self, ui: &Ui, resp: &Response, selected: bool) {
        let r = resp.rect;
        if !visible(ui.painter(), r) || r.height() < 10. {
            return;
        }
        let id = ui.layer_id();
        // Buttons can emit padding or a text placeholder before their frame.
        // Match only the first untextured rectangle at control size.
        ui.ctx().graphics_mut(|g| {
            let Some(list) = g.get_mut(id) else { return };
            let mut found = false;
            for k in (self.slot.0 + 1)..list.next_idx().0 {
                list.mutate_shape(egui::layers::ShapeIdx(k), |entry| {
                    if let Shape::Rect(frame) = &entry.shape
                        && frame.brush.is_none()
                        && (frame.rect.size() - r.size()).length() < 4.
                        && frame.rect.center().distance(r.center()) <= 1.5
                    {
                        found = true;
                        entry.shape = Shape::Noop;
                    }
                });
                if found {
                    break;
                }
            }
        });
        let p = &self.p;
        let v = Optical::read(ui, resp, r);
        let t = travel(
            ui,
            resp.id.with("native-choice"),
            f32::from(selected),
            30.,
            0.9,
        )
        .clamp(0., 1.);
        let face = if !resp.enabled() {
            Face::Disabled
        } else if selected || t > 0.005 {
            Face::Choice(t)
        } else {
            Face::Button
        };
        let rect = r
            .expand2(vec2(v.flow[2], 0.7 * v.flow[2]))
            .shrink(0.9 * v.motion[1]);
        let radius = if rect.height() > 40. {
            14.
        } else {
            rect.height() * 0.5
        };
        ui.painter()
            .set(self.slot, face.shape(ui.painter(), p, rect, radius, v));
        focus(ui, p, resp, rect);
    }
}

// egui lays out the icon before returning the actual button ID. Retain the
// original painter (including its clip and disabled opacity) for this pass.
struct MenuArrow {
    painter: egui::Painter,
    rect: Rect,
    ink: Color32,
}

impl MenuArrow {
    fn submenu_atom(width: f32, place: Rc<Cell<Option<Self>>>) -> egui::Atom<'static> {
        egui::Atom::paint(Vec2::splat(width), move |ui, args| {
            place.set(Some(Self {
                painter: ui.painter().clone(),
                rect: args.rect,
                ink: args.fallback_text_color,
            }));
        })
    }

    fn shape(&self, hover: f32, turn: Option<f32>) -> Shape {
        let lift = crate::w::icon_transition::ease(hover);
        let bend = 4. * lift * (1. - lift);
        // The native resting dimensions are 70% x 45% and 55% x 35%.
        // Narrow the shoulders first, then extend the tip on the same axis.
        let (width, height, angle) = match turn {
            Some(open) => (0.70, 0.45, std::f32::consts::PI * open),
            None => (0.55, 0.35, -std::f32::consts::FRAC_PI_2),
        };
        let size = self.rect.size().min_elem();
        let extent = vec2(width + 0.05 * lift - 0.07 * bend, height + 0.08 * lift + 0.09 * bend);
        Shape::rotated_triangle(Rect::from_center_size(self.rect.center(), extent * size), angle, self.ink)
    }

    fn pose(ui: &Ui, id: Id, enabled: bool, over: bool, popup: Option<bool>) -> (f32, Option<f32>) {
        let allowed = crate::w::ui_icons::Skin::load(ui.ctx()).hover(ui, enabled);
        let id = id.with("native-arrow");
        let hover = crate::w::icon_transition::phase(ui, id, allowed, over, 0.18);
        let turn = popup.map(|open| {
            crate::w::glide(ui, id.with("turn"), f32::from(open), if allowed { 0.17 } else { 0. })
        });
        (hover, turn)
    }

    fn paint(self, ui: &Ui, resp: &Response, combo: bool, open: bool) {
        if !self.painter.is_visible() || !visible(&self.painter, self.rect) {
            return;
        }
        let over = resp.hovered() || resp.has_focus() || (!combo && open);
        let (hover, turn) = Self::pose(ui, resp.id, resp.enabled(), over, combo.then_some(open));
        self.painter.add(self.shape(hover, turn));
    }
}

pub(crate) trait GlassCombo {
    fn show_combo<R>(
        self,
        ui: &mut Ui,
        contents: impl FnOnce(&mut Ui) -> R,
    ) -> egui::InnerResponse<Option<R>>;
}

impl GlassCombo for egui::ComboBox<'_> {
    fn show_combo<R>(
        self,
        ui: &mut Ui,
        contents: impl FnOnce(&mut Ui) -> R,
    ) -> egui::InnerResponse<Option<R>> {
        let slot = Native::reserve(ui);
        let arrow = Rc::new(Cell::new(None));
        let place = Rc::clone(&arrow);
        let out = self.icon(move |ui, rect, visuals, _| {
            // egui expands the stock arrow in flat themes. Only animate it once.
            let rect = rect.shrink(visuals.expansion);
            let preferred = visuals.fg_stroke.color;
            let ink = if visuals.weak_bg_fill.a() == 255 {
                crate::w::legible_ink(preferred, visuals.weak_bg_fill)
            } else {
                preferred
            };
            place.set(Some(MenuArrow { painter: ui.painter().clone(), rect, ink }));
        }).show_ui(ui, contents);
        if let Some(slot) = slot {
            slot.finish(ui, &out.response, out.inner.is_some());
        }
        if let Some(arrow) = arrow.take() {
            let open = egui::ComboBox::is_open(ui.ctx(), out.response.id);
            arrow.paint(ui, &out.response, true, open);
        }
        out
    }
}

#[cfg(test)]
mod arrow_tests {
    use super::*;

    #[test]
    fn arrow_keeps_its_slot_and_points_to_the_requested_side() {
        let ctx = egui::Context::default();
        let center = pos2(43.25, 30.5);
        let arrow = MenuArrow {
            painter: ctx.layer_painter(egui::LayerId::background()),
            rect: Rect::from_center_size(center, Vec2::splat(14.)),
            ink: Color32::WHITE,
        };
        let points = |hover, turn| {
            let Shape::Path(path) = arrow.shape(hover, turn) else { panic!("expected triangle") };
            assert_eq!(path.points.len(), 3);
            assert_eq!(path.fill, arrow.ink);
            assert!(path.points.iter().all(|&pt| arrow.rect.contains(pt)));
            path.points
        };
        for i in 0..=20 {
            let hover = i as f32 / 20.;
            for step in 0..=50 {
                points(hover, Some(step as f32 / 50.));
            }
            let down = points(hover, Some(0.))[2] - center;
            let up = points(hover, Some(1.))[2] - center;
            let right = points(hover, None)[2] - center;
            assert!(down.y > 0. && up.y < 0. && (up + down).length() < 0.001);
            assert!(right.x > 0. && right.y.abs() < 0.001);
        }
        assert!(points(0.5, Some(0.))[2].y > points(0., Some(0.))[2].y + 0.5);
    }

    #[test]
    fn arrow_hover_and_open_are_independent_and_reduced_motion_snaps() {
        let ctx = egui::Context::default();
        let frame = |time, over, open, duration| {
            let mut pose = (0., None);
            let input = egui::RawInput { time: Some(time), focused: true, ..Default::default() };
            ctx.run_ui(input, |ui| {
                ui.style_mut().animation_time = duration;
                pose = MenuArrow::pose(ui, Id::unique("first"), true, over, Some(open));
                let other = MenuArrow::pose(ui, Id::unique("second"), true, false, Some(false));
                assert_eq!(other, (0., Some(0.)));
            }).textures_delta.clear();
            pose
        };
        assert_eq!(frame(0., false, false, 0.2), (0., Some(0.)));
        frame(0.01, true, false, 0.2);
        assert_eq!(frame(0.3, true, false, 0.2), (1., Some(0.)));
        frame(0.31, true, true, 0.2);
        let turn = frame(0.36, true, true, 0.2).1.unwrap();
        assert!(turn > 0. && turn < 1.);
        assert_eq!(frame(0.37, true, true, 0.), (0., Some(1.)));
        assert_eq!(frame(0.38, true, false, 0.), (0., Some(0.)));
    }

    #[test]
    fn native_and_animated_arrow_widgets_have_identical_ids_and_hit_areas() {
        for theme in ["dark", "light", "glass_dark", "glass_light"] {
            let ctx = egui::Context::default();
            crate::w::apply_style(&ctx, &crate::w::palette_with(theme, "", ""));
            let frame = |custom| {
                let mut hits = Vec::new();
                ctx.run_ui(egui::RawInput::default(), |ui| {
                    hits.clear();
                    let combo = egui::ComboBox::from_id_salt("fields").selected_text("Пример").width(176.);
                    let out = if custom { combo.show_combo(ui, |_| ()) } else { combo.show_ui(ui, |_| ()) };
                    hits.push((out.response.id, out.response.rect));
                    let label = "Цветная метка";
                    let button = if custom {
                        let atom = MenuArrow::submenu_atom(ui.spacing().icon_width, Rc::default());
                        egui::Button::new(label).right_text(atom)
                    } else {
                        egui::containers::menu::SubMenuButton::new(label).button
                    };
                    let response = ui.add(button);
                    hits.push((response.id, response.rect));
                }).textures_delta.clear();
                hits
            };
            assert_eq!(frame(false), frame(true), "{theme}");
        }
    }
}

pub(crate) trait GlassUi {
    fn fc_button<'a>(&mut self, text: impl egui::IntoAtoms<'a>) -> Response;
    fn fc_menu<'a, R>(
        &mut self,
        text: impl egui::IntoAtoms<'a>,
        contents: impl FnOnce(&mut Ui) -> R,
    ) -> egui::InnerResponse<Option<R>>;
    fn fc_add(&mut self, enabled: bool, button: egui::Button<'_>, selected: bool) -> Response;
    fn fc_choice<'a>(&mut self, selected: bool, text: impl egui::IntoAtoms<'a>) -> Response;
    fn fc_value<'a, T: PartialEq>(
        &mut self,
        current: &mut T,
        value: T,
        text: impl egui::IntoAtoms<'a>,
    ) -> Response;
}

impl GlassUi for Ui {
    fn fc_button<'a>(&mut self, text: impl egui::IntoAtoms<'a>) -> Response {
        let slot = Native::reserve(self);
        let out = self.button(text);
        if let Some(slot) = slot {
            slot.finish(self, &out, false);
        }
        out
    }

    fn fc_menu<'a, R>(
        &mut self,
        text: impl egui::IntoAtoms<'a>,
        contents: impl FnOnce(&mut Ui) -> R,
    ) -> egui::InnerResponse<Option<R>> {
        let slot = Native::reserve(self);
        // Follow Ui::menu_button's dispatch. Only a nested menu has a right
        // arrow. Keep egui's submenu widget, keyboard handling and popup intact.
        let out = if egui::containers::menu::is_in_menu(self) {
            let arrow = Rc::new(Cell::new(None));
            let atom = MenuArrow::submenu_atom(self.spacing().icon_width, Rc::clone(&arrow));
            let button = egui::Button::new(text).right_text(atom);
            let (response, inner) = egui::containers::menu::SubMenuButton::from_button(button)
                .ui(self, contents);
            if let Some(arrow) = arrow.take() {
                arrow.paint(self, &response, false, inner.is_some());
            }
            egui::InnerResponse::new(inner.map(|r| r.inner), response)
        } else {
            self.menu_button(text, contents)
        };
        if let Some(slot) = slot {
            slot.finish(self, &out.response, out.inner.is_some());
        }
        out
    }

    fn fc_add(&mut self, enabled: bool, button: egui::Button<'_>, selected: bool) -> Response {
        let slot = Native::reserve(self);
        let out = self.add_enabled(enabled, button);
        if let Some(slot) = slot {
            slot.finish(self, &out, selected);
        }
        out
    }

    fn fc_choice<'a>(&mut self, selected: bool, text: impl egui::IntoAtoms<'a>) -> Response {
        let slot = Native::reserve(self);
        let out = self.selectable_label(selected, text);
        if let Some(slot) = slot {
            slot.finish(self, &out, selected);
        }
        out
    }

    fn fc_value<'a, T: PartialEq>(
        &mut self,
        current: &mut T,
        value: T,
        text: impl egui::IntoAtoms<'a>,
    ) -> Response {
        let selected = *current == value;
        let slot = Native::reserve(self);
        let out = self.selectable_value(current, value, text);
        if let Some(slot) = slot {
            slot.finish(self, &out, selected);
        }
        out
    }
}

pub(crate) fn number(ui: &mut Ui, widget: impl egui::Widget) -> Response {
    let Some(native) = Native::reserve(ui) else {
        return ui.add(widget);
    };
    let resp = ui.add(widget);
    if !ui.is_rect_visible(resp.rect) {
        return resp;
    }
    let id = ui.layer_id();
    // Markers may be circles, rectangles or narrow capsules. The rail
    // determines which part is a thumb, as opposed to a numeric entry.
    let parts = ui.ctx().graphics_mut(|g| {
        let Some(list) = g.get_mut(id) else {
            return Vec::new();
        };
        let mut parts = Vec::new();
        for i in native.slot.0 + 1..list.next_idx().0 {
            let at = egui::layers::ShapeIdx(i);
            list.mutate_shape(at, |item| {
                let r = match &item.shape {
                    Shape::Rect(rect)
                        if rect.brush.is_none() && rect.fill != Color32::TRANSPARENT =>
                    {
                        rect.rect
                    }
                    Shape::Circle(circle) => {
                        Rect::from_center_size(circle.center, Vec2::splat(circle.radius * 2.))
                    }
                    _ => return,
                };
                if r.is_positive() && resp.rect.expand(4.).contains_rect(r) {
                    parts.push((at, r));
                }
            });
        }
        parts
    });
    let p = &native.p;
    let track = parts
        .iter()
        .filter(|(_, r)| r.height() < 12. && r.width() > 30.)
        .max_by(|a, b| a.1.width().total_cmp(&b.1.width()))
        .map(|(_, r)| *r);
    let handle = track.and_then(|bar| {
        parts
            .iter()
            .find(|(_, r)| {
                r.height() >= 12.
                    && r.width() < 1.25 * r.height()
                    && bar.expand(3.).contains(r.center())
            })
            .map(|(_, r)| *r)
    });
    let painter = ui.painter();
    for (at, r) in parts {
        if let (Some(bar), Some(knob)) = (track, handle) {
            if r == bar {
                let track = Rect::from_center_size(r.center(), vec2(r.width(), 6.));
                let base = Face::Field(0.).shape(painter, p, track, 3., Optical::default());
                painter.set(at, base);
                let from = track.left_center() + vec2(2., 0.);
                let to = knob.center() - vec2(7.5, 0.);
                if to.x > from.x {
                    painter.line_segment([from, to], Stroke::new(2.2, p.text.gamma_multiply(0.86)));
                }
                continue;
            }
            if r.height() < 12. && bar.expand(0.5).contains_rect(r) {
                painter.set(at, Shape::Noop);
                continue;
            }
            if r == knob {
                let v = Optical::read(ui, &resp, knob);
                let d = 18. + 1.8 * v.flow[2] + 2.1 * v.motion[1];
                let cap = Rect::from_center_size(knob.center(), Vec2::splat(d));
                painter.set(at, Face::Thumb.shape(painter, p, cap, d * 0.5, v));
                painter.circle_filled(cap.center(), 2.55, p.text);
                focus(ui, p, &resp, cap.expand(4.));
                continue;
            }
        }
        if r.height() >= 20. && r.width() >= 18. {
            let field = Face::Field(f32::from(resp.has_focus()));
            painter.set(at, field.control(ui, p, r, Some(&resp)));
            focus(ui, p, &resp, r);
        }
    }
    resp
}

/// Replace only the outer window frame. A queued popup may share a layer
/// with its shadow, backdrop or child controls. Match the area's geometry
/// and its solid fallback colour. Never process other fills or nested clips.
/// Work in two stages: Room::new needs egui memory outside the graphics lock.
pub(crate) fn paint_overlay_surfaces(ctx: &egui::Context, p: &Pal) {
    if !active(p) {
        return;
    }
    let frames = ctx.memory(|m| {
        m.layer_ids()
            .filter(|layer| matches!(layer.order, egui::Order::Foreground | egui::Order::Tooltip))
            .filter_map(|layer| Some((layer, m.area_rect(layer.id)?)))
            .collect::<Vec<_>>()
    });
    for (layer, bounds) in frames {
        if bounds.width() < 24. || bounds.height() < 16. {
            continue;
        }
        let info = ctx.graphics(|g| {
            let paint = g.get(layer)?;
            // Area paints background first, or immediately after a modal backdrop.
            paint.all_entries().take(6).enumerate().find_map(|(idx, entry)| {
                let Shape::Rect(frame) = (match &entry.shape {
                    Shape::Vec(group) => group.last()?,
                    shape => shape,
                }) else { return None };
                let rect = frame.rect;
                if frame.brush.is_some() || frame.fill != p.card ||
                    (rect.size()-bounds.size()).length() > 5. ||
                    rect.center().distance(bounds.center()) > 2.5 {
                    return None;
                }
                Some((egui::layers::ShapeIdx(idx), rect, frame.corner_radius.nw))
            })
        });
        let Some((at, rect, radius)) = info else { continue };
        let painter = ctx.layer_painter(layer);
        let surface = Face::Surface(0.88).shape(
            &painter, p, rect, f32::from(radius), Optical::default()
        );
        ctx.graphics_mut(|g| {
            if let Some(list)=g.get_mut(layer) {
                list.mutate_shape(at, |item| match &mut item.shape {
                    Shape::Vec(group) => {
                        if let Some(outer)=group.last_mut() {
                            *outer=surface;
                        }
                    }
                    other => *other=surface,
                });
            }
        });
    }
}
