//! Score clicks never use the catalog's selection, which can include other clips.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Pending,
    Unavailable,
    Setup,
    Ready,
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Recalculate(String),
    Settings,
}

impl App {
    pub(in crate::app) fn score_button(
        &mut self,
        ui: &Ui,
        p: &Pal,
        clip: &Clip,
        rect: Rect,
        parent: Id,
    ) {
        let action = popup(ui, p, clip, rect, parent, || {
            if self.eng.reviews.pending(&clip.id) {
                State::Pending
            } else if !review::eligible(clip) {
                State::Unavailable
            } else if !self.rating_ready() {
                State::Setup
            } else {
                State::Ready
            }
        });
        match action {
            Some(Action::Recalculate(id)) => self.start_rating(vec![id]),
            Some(Action::Settings) => request_dependency_settings(ui.ctx(), SettingsAnchor::Review),
            None => {}
        }
    }
}

fn popup(
    ui: &Ui,
    p: &Pal,
    clip: &Clip,
    rect: Rect,
    parent: Id,
    state: impl FnOnce() -> State,
) -> Option<Action> {
    let points = clip.displayed_rating()?;
    let resp = ui
        .interact(rect, parent.with(("review", &clip.id)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let kind = if clip.neural_review.is_some() {
        crate::t("Оценка ИИ")
    } else {
        crate::t("Первичная оценка")
    };
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            true,
            crate::tf!("{kind} · {points} из 100. Показать разбор"),
        )
    });
    let menu = egui::Popup::from_toggle_button_response(&resp)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    if !menu.is_open() && !resp.clicked() {
        resp.on_hover_text(crate::t("Нажми, чтобы посмотреть разбор и пересчитать оценку"));
    }
    let mut action = None;
    menu.show(|ui| {
        let screen = ui.ctx().content_rect();
        ui.set_width((screen.width() - 48.).clamp(180., 332.));
        w::title(ui, p, crate::tf!("{kind} · {points} из 100"), w::T_HEAD);
        ui.add_space(3.);
        egui::ScrollArea::vertical()
            .max_height((screen.height() - 160.).clamp(72., 258.))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if let Some(review) = &clip.neural_review {
                    w::wrap(ui, p, review.evidence(), w::T_TEXT, false);
                    ui.add_space(4.);
                    w::wrap(ui, p, review.breakdown(), w::T_HINT, true);
                } else {
                    w::wrap(ui, p, clip.rating_hint(), w::T_TEXT, false);
                }
            });
        ui.separator();
        match state() {
            State::Pending => w::wrap(ui, p, crate::t("Клип уже в очереди на оценку."), w::T_TEXT, true),
            State::Unavailable => {
                let why = if clip.duration > review::MAX_SECONDS + 0.5 {
                    crate::t("ИИ оценивает клипы длиной до трёх минут.")
                } else {
                    crate::t("Для пересчёта нужен исходный файл клипа.")
                };
                w::wrap(ui, p, why, w::T_HINT, true);
            }
            State::Setup => {
                w::wrap(
                    ui,
                    p,
                    crate::t("Для пересчёта включи оценку клипов и установи модель в настройках."),
                    w::T_HINT,
                    true,
                );
                if w::button(ui, p, "Настройки оценки", Kind::Soft).clicked() {
                    action = Some(Action::Settings);
                }
            }
            State::Ready => {
                let label = if clip.neural_review.is_some() {
                    crate::t("Пересчитать")
                } else {
                    crate::t("Оценить ИИ")
                };
                if w::button(ui, p, label, Kind::Accent)
                    .on_hover_text(
                        crate::t("Повторно разобрать только этот клип. При ошибке прежний балл сохранится."),
                    )
                    .clicked()
                {
                    action = Some(Action::Recalculate(clip.id.clone()));
                }
            }
        }
        if action.is_some() {
            ui.close();
        }
    });
    action
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::cards;
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Shape};

    #[test]
    fn score_click_targets_only_the_hit_clip_and_does_not_select_its_card() {
        let clip: Clip = serde_json::from_value(serde_json::json!({
            "id": "clicked", "duration": 33.0, "files": ["clip.mp4"],
            "neural_review": { "marks": [4,4,3,4,3], "frames": 12, "speech": true,
                "evidence": "Участник ответил на вопрос." }
        }))
        .unwrap();
        for (theme, list) in [("dark", false), ("glass_light", false), ("dark", true)] {
            let ctx = egui::Context::default();
            w::setup_fonts(&ctx);
            let pal = w::palette(theme);
            w::apply_style(&ctx, &pal);
            let frame = |at: Option<Pos2>, state: State| {
                let mut input = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(690., 490.))),
                    ..Default::default()
                };
                if let Some(pos) = at {
                    input.events.push(Event::PointerMoved(pos));
                    for pressed in [true, false] {
                        input.events.push(Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        });
                    }
                }
                let mut action = None;
                let mut hit = Pos2::ZERO;
                let mut out = ctx.run_ui(input, |ui| {
                    let rect = Rect::from_min_size(pos2(368., 218.), vec2(300., 220.));
                    let row_id = ui.scope_id().with("row");
                    let (resp, zone) = if list {
                        let row = Rect::from_min_size(
                            rect.left_bottom() - vec2(0., 42.),
                            vec2(300., 42.),
                        );
                        (
                            ui.interact(row, row_id, Sense::click()),
                            Rect::from_min_size(row.min, vec2(96., 42.)),
                        )
                    } else {
                        let (response, zone) = cards::Card {
                            id: row_id,
                            title: "Клип",
                            meta: "Эфир",
                            score: Some(("ИИ · 94".into(), pal.text)),
                            viewer_mark: false,
                            multi_select: true,
                            duration: 33.,
                            selected: false,
                            cover: None,
                        }
                        .draw(ui, &pal, rect);
                        (response, zone.unwrap())
                    };
                    hit = zone.center();
                    if let Some(a) = popup(ui, &pal, &clip, zone, row_id, || state) {
                        action = Some(a);
                    }
                    assert!(!resp.clicked(), "score changed the parent selection");
                });
                out.textures_delta.clear();
                let mut button = None;
                let mut evidence = false;
                for shape in out.shapes {
                    if let Shape::Text(t) = shape.shape {
                        let text = &t.galley.job.text;
                        evidence |= text.contains("ответил на вопрос");
                        if text.contains("Пересчитать") {
                            button = Some(t.galley.rect.translate(t.pos.to_vec2()).center());
                        }
                    }
                }
                (hit, button, action, evidence)
            };
            let hit = frame(None, State::Ready).0;
            frame(Some(hit), State::Ready);
            frame(None, State::Ready);
            let (_, button, _, evidence) = frame(None, State::Ready);
            assert!(evidence, "{theme} {list}");
            let button = button.expect("recalculation action");
            let action = frame(Some(button), State::Ready).2;
            assert_eq!(action, Some(Action::Recalculate(clip.id.clone())));
            frame(None, State::Pending);
            frame(Some(hit), State::Pending);
            frame(None, State::Pending);
            let (_, button, action, evidence) = frame(None, State::Pending);
            assert!(evidence && button.is_none() && action.is_none());
        }
    }
}
