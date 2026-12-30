//! Score clicks never use the catalog's selection, which can include other clips.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Pending,
    Unavailable,
    Setup(&'static str),
    Ready,
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Recalculate(String),
    Settings,
}

fn readiness(neural: bool, scoring: bool, model: bool) -> State {
    match (neural, scoring, model) {
        (false, _, _) => State::Setup(crate::t("Включи нейросети в настройках.")),
        (true, false, false) => State::Setup(crate::t("Включи оценку клипов и установи модель ИИ.")),
        (true, false, true) => State::Setup(crate::t("Включи «Оценивать новые клипы».")),
        (true, true, false) => State::Setup(crate::t("Установи модель для оценки клипов.")),
        (true, true, true) => State::Ready,
    }
}

impl App {
    pub(in crate::app) fn score_button(
        &mut self,
        ui: &Ui,
        p: &Pal,
        clip: &Clip,
        rect: Rect,
        parent: Id,
        pending: bool,
    ) {
        let action = popup(ui, p, clip, rect, parent, pending, || {
            if !review::eligible(clip) {
                State::Unavailable
            } else {
                let (neural, scoring) = self.cfg(|c| (c.neural_enabled, c.rate_clips));
                readiness(neural, scoring, neural && self.rating_model_available())
            }
        });
        match action {
            Some(Action::Recalculate(id)) => self.start_rating(vec![id]),
            Some(Action::Settings) => request_dependency_settings(ui.ctx(), SettingsAnchor::Review),
            None => {}
        }
    }
}

fn show_base(ui: &mut Ui, p: &Pal, clip: &Clip) {
    let (observations, points) = clip.primary_breakdown();
    w::wrap(ui, p, observations, w::T_TEXT, false);
    if !points.is_empty() {
        ui.add_space(4.);
        w::title(ui, p, crate::t("Как сложилась оценка"), w::T_TEXT);
        w::wrap(ui, p, points, w::T_TEXT, false);
    }
}

fn popup(
    ui: &Ui,
    p: &Pal,
    clip: &Clip,
    rect: Rect,
    parent: Id,
    pending: bool,
    state: impl FnOnce() -> State,
) -> Option<Action> {
    let points = clip.displayed_rating()?;
    #[cfg(debug_assertions)]
    if clip.id == "library-fixture-2" {
        crate::selftest::usability::track(ui.ctx(), "ux-score", rect);
    }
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
        resp.on_hover_ui(|ui| {
            ui.set_max_width(380.);
            let hint = clip.rating_hint();
            if let Some((heading, details)) = hint.split_once('\n') {
                w::title(ui, p, heading, w::T_TEXT);
                w::wrap(ui, p, details, w::T_TEXT, false);
            } else {
                w::wrap(ui, p, hint, w::T_TEXT, false);
            }
            if pending {
                w::wrap(ui, p, crate::t("В очереди на оценку ИИ"), w::T_HINT, true);
            }
            if clip.neural_review.is_some() || !clip.why.trim().is_empty() {
                w::wrap(ui, p, crate::t("Нажми на балл для полного разбора."), w::T_HINT, true);
            }
        });
    }
    let mut action = None;
    menu.show(|ui| {
        let screen = ui.ctx().content_rect();
        ui.set_width((screen.width() - 48.).clamp(180., 332.));
        w::title(ui, p, clip.rating_question(), w::T_HEAD);
        w::wrap(ui, p, clip.rating_context(), w::T_HINT, true);
        ui.add_space(3.);
        let height = (screen.height() - 174.).clamp(72., 330.);
        egui::ScrollArea::vertical()
            .min_scrolled_height(height)
            .max_height(height)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if let Some(review) = &clip.neural_review {
                    w::wrap(ui, p, review.evidence(), w::T_TEXT, false);
                    ui.add_space(4.);
                    w::wrap(ui, p, review.breakdown(), w::T_HINT, true);
                    ui.collapsing(crate::t("Как ИИ считает баллы"), |ui| {
                        w::wrap(ui, p, crate::t(review::RULES), w::T_HINT, false);
                    });
                    if let Some(first) = clip.primary_rating() {
                        let label = format!("{} · {first}", clip.primary_context());
                        ui.collapsing(label, |ui| {
                            w::wrap(ui, p, crate::t("Первичный балл не входит в оценку ИИ."), w::T_HINT, true);
                            show_base(ui, p, clip);
                        });
                    }
                } else {
                    show_base(ui, p, clip);
                }
            });
        ui.separator();
        // Checking the installed model touches disk. Only do it in an open popup.
        match if pending { State::Pending } else { state() } {
            State::Pending => w::wrap(ui, p, crate::t("Клип уже в очереди на оценку."), w::T_TEXT, true),
            State::Unavailable => {
                let why = if clip.duration > review::MAX_SECONDS + 0.5 {
                    crate::t("ИИ оценивает клипы длиной до трёх минут.")
                } else {
                    crate::t("Для оценки ИИ нужен файл клипа.")
                };
                w::wrap(ui, p, why, w::T_HINT, true);
            }
            State::Setup(message) => {
                w::wrap(ui, p, message, w::T_HINT, true);
                if w::button(ui, p, "Настройки оценки", Kind::Soft).clicked() {
                    action = Some(Action::Settings);
                }
            }
            State::Ready => {
                let (label, hint) = if clip.neural_review.is_some() {
                    (crate::t("Пересчитать"), crate::t("Повторно разобрать только этот клип. При ошибке прежний балл сохранится."))
                } else {
                    (crate::t("Оценить с ИИ"), crate::t("ИИ оценит только этот клип. Первичная оценка сохранится отдельно."))
                };
                if w::button(ui, p, label, Kind::Accent)
                    .on_hover_text(hint)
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
    fn setup_only_asks_for_missing_scoring_requirements() {
        assert!(matches!(readiness(true, true, true), State::Ready));
        assert!(matches!(readiness(false, false, false), State::Setup("Включи нейросети в настройках.")));
        assert!(matches!(readiness(true, false, true), State::Setup("Включи «Оценивать новые клипы».")));
        assert!(matches!(readiness(true, true, false), State::Setup("Установи модель для оценки клипов.")));
        assert!(matches!(readiness(true, false, false), State::Setup("Включи оценку клипов и установи модель ИИ.")));
    }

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
                            score: Some(cards::ScoreBadge::for_clip(&clip, &pal, false)),
                            viewer_mark: false,
                            multi_select: true,
                            duration: 33.,
                            selected: false,
                            cover_failed: false,
                            cover: None,
                        }
                        .draw(ui, &pal, rect);
                        (response, zone.unwrap())
                    };
                    hit = zone.center();
                    if let Some(a) = popup(ui, &pal, &clip, zone, row_id, state == State::Pending, || state) {
                        action = Some(a);
                    }
                    assert!(!resp.clicked(), "score changed the parent selection");
                });
                out.textures_delta.clear();
                let mut button = None;
                let mut evidence = false;
                let mut question = false;
                for shape in out.shapes {
                    if let Shape::Text(t) = shape.shape {
                        let text = &t.galley.job.text;
                        evidence |= text.contains("ответил на вопрос");
                        question |= text.contains("Почему 94 из 100?");
                        if text.contains("Пересчитать") {
                            button = Some(t.galley.rect.translate(t.pos.to_vec2()).center());
                        }
                    }
                }
                (hit, button, action, evidence && question)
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

    #[test]
    fn pending_primary_popup_shows_its_evidence_without_touching_model_settings() {
        let clip = Clip {
            id: "waiting".into(), source: "Эфир".into(),
            score: 61, why: "Громкость 61.0 ≈ 61; громкость +19 дБ · активных секунд 5".into(), ..Default::default()
        };
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let pal = w::palette("dark");
        w::apply_style(&ctx, &pal);
        let zone = Rect::from_min_size(pos2(327., 386.), vec2(70., 42.));
        let frame = |click| {
            let mut input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(420., 450.))),
                ..Default::default()
            };
            if click {
                input.events.push(Event::PointerMoved(zone.center()));
                for pressed in [true, false] {
                    input.events.push(Event::PointerButton {
                        pos: zone.center(), button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
                    });
                }
            }
            let mut out = ctx.run_ui(input, |ui| {
                let action = popup(ui, &pal, &clip, zone, ui.scope_id(), true, || panic!("model lookup"));
                assert!(action.is_none());
            });
            out.textures_delta.clear();
            out.shapes.into_iter().filter_map(|s| match s.shape {
                Shape::Text(text) => Some(text.galley.job.text.clone()),
                _ => None,
            }).collect::<Vec<_>>().join("\n")
        };
        frame(false);
        frame(true);
        frame(false);
        let text = frame(false);
        assert!(text.contains("Почему 61 из 100?") && text.contains("Первичная оценка · Эфир"), "{text}");
        assert!(text.contains("Громкость выше обычной на 19 дБ.\nОбщее время повышенной громкости — 5 с.") && text.contains("в очереди"), "{text}");
        assert!(text.contains("Как сложилась оценка") && text.contains("Громкость — 61"), "{text}");
        assert!(!text.contains("Пересчитать") && !text.contains("Оценить с ИИ"));
    }
}
