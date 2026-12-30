use super::*;

pub(super) const BAR_INSET: f32 = 22.;

// Keep the existing variant, source and duration badges in their original
// locations. On a particularly narrow card use the line just above them.
pub(super) fn bar_rect(media: Rect, left: f32, right: f32) -> Rect {
    let bounds = media.shrink(6.);
    let (x, y, width) = if bounds.width() - left - right >= 106. {
        (
            bounds.left() + left,
            media.bottom() - BAR_INSET,
            bounds.width() - left - right,
        )
    } else {
        (bounds.left(), media.bottom() - 54., bounds.width())
    };
    Rect::from_min_size(pos2(x, y - 14.), vec2(width.min(188.), 28.))
}

impl HoverPreview {
    pub(in crate::app::catalog) fn controls(
        &mut self,
        ui: &Ui,
        media: Rect,
        left: f32,
        right: f32,
    ) -> egui::Response {
        let bar = bar_rect(media, left, right);
        let paint = ui.painter_at(bar);
        let y = bar.center().y;
        paint.rect_filled(bar, 7, Color32::from_black_alpha(209));
        if self.sound.unavailable {
            let label = crate::t("Звук недоступен");
            paint.text(
                bar.center(),
                Align2::CENTER_CENTER,
                label,
                w::fb(12.),
                Color32::WHITE,
            );
            // Keep the entire footprint reserved, even if the device or the
            // audio track disappears between two clicks on the speaker.
            let disabled = ui.interact(bar, self.owner.with("unavailable"), Sense::click());
            disabled.widget_info(|| egui::WidgetInfo::slider(false, 0., label));
            return disabled;
        }

        let icon = bar.with_max_x(bar.left() + 30.);
        let value_width = if bar.width() >= 148. { 42. } else { 0. };
        let slider_area = bar.with_min_x(icon.right());
        let track = slider_area.with_max_x(bar.right() - value_width);
        let rail = track.shrink2(vec2(8., 0.));
        #[cfg(debug_assertions)]
        crate::selftest::hover::controls(ui.ctx(), rail, icon);
        let mute = ui
            .interact(icon, self.owner.with("mute"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let slider = ui
            .interact(
                slider_area,
                self.owner.with("volume"),
                Sense::click_and_drag(),
            )
            .on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        if slider.has_focus() {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    slider.id,
                    egui::EventFilter {
                        horizontal_arrows: true,
                        ..Default::default()
                    },
                )
            });
        }
        let level = self.sound.volume();
        let mut next = level;
        if ui.input(|i| i.modifiers == egui::Modifiers::NONE) {
            if mute.clicked() {
                next = if level > 0. {
                    0.
                } else if self.sound.previous > 0. {
                    self.sound.previous
                } else {
                    0.35
                };
            } else if (slider.clicked_by(egui::PointerButton::Primary)
                || slider.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down()))
                && let Some(pos) = slider.interact_pointer_pos()
            {
                // The percentage focuses the slider. It must not turn a muted
                // preview up to full volume or pass a click through to the card.
                let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(pos);
                if origin.x <= track.right() {
                    next = ((pos.x - rail.left()) / rail.width()).clamp(0., 1.);
                }
                slider.request_focus();
            } else if slider.has_focus() {
                ui.input_mut(|i| {
                    if i.consume_key(egui::Modifiers::NONE, Key::ArrowLeft) {
                        next -= 0.05;
                    }
                    if i.consume_key(egui::Modifiers::NONE, Key::ArrowRight) {
                        next += 0.05;
                    }
                    if i.consume_key(egui::Modifiers::NONE, Key::Home) {
                        next = 0.;
                    }
                    if i.consume_key(egui::Modifiers::NONE, Key::End) {
                        next = 1.;
                    }
                });
            }
        }
        if next != level {
            self.sound.set((next * 100.).round() / 100.);
            ui.ctx().request_repaint();
        }
        let level = self.sound.volume();
        let percent = (level * 100.).round() as u32;
        let muted = level == 0.;
        let tip = if muted {
            crate::t("Включить звук предпросмотра")
        } else {
            crate::t("Выключить звук предпросмотра")
        };
        let label = crate::t("Громкость предпросмотра");
        mute.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, mute.enabled(), tip));
        slider.widget_info(|| egui::WidgetInfo::slider(slider.enabled(), percent as f64, label));
        for response in [&mute, &slider] {
            if response.has_focus() && !response.hovered() {
                paint.rect_stroke(
                    response.rect.shrink(1.),
                    5,
                    Stroke::new(1.5, Color32::WHITE),
                    StrokeKind::Inside,
                );
            }
        }
        w::icon_hover_for(
            ui,
            icon.center(),
            if muted { '\u{e456}' } else { '\u{e44a}' },
            17.,
            Color32::WHITE,
            mute.id,
            mute.hovered() || mute.has_focus(),
        );
        let x = rail.left() + rail.width() * level;
        paint.hline(
            rail.x_range(),
            y,
            Stroke::new(3., Color32::from_white_alpha(128)),
        );
        paint.hline(rail.left()..=x, y, Stroke::new(3., Color32::WHITE));
        paint.circle_filled(
            pos2(x, y),
            if slider.hovered() || slider.dragged() {
                6.
            } else {
                5.
            },
            Color32::WHITE,
        );
        if value_width > 0. {
            paint.text(
                bar.right_center() - vec2(7., 0.),
                Align2::RIGHT_CENTER,
                format!("{percent}%"),
                w::fb(12.),
                Color32::WHITE,
            );
        }
        let mute = mute.on_hover_text(tip);
        let slider = if value_width > 0. {
            slider
        } else {
            slider.on_hover_text(format!("{label} · {percent}%"))
        };
        mute.union(slider)
    }
}
