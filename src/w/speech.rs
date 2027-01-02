//! One comparison for subtitles, recordings, live commands and model setup.
use super::{GlassCombo, GlassUi, Kind, Pal, T_HEAD, T_HINT, T_TEXT, adaptive_picker, help_at, label, title, wrap};
use crate::subs::{WHISPER, tiny};
use egui::{Response, Sense, Ui, vec2};

/// Reference runs on the same mono WAV, not an estimate of the user's error rate.
/// Keep the fixture details together with the values in docs/speech.md.
fn comparison(ui: &mut Ui, p: &Pal) {
    egui::Frame::NONE
        .inner_margin(6)
        .show(ui, |ui| comparison_table(ui, p));
}

fn comparison_table(ui: &mut Ui, p: &Pal) {
    let width = (ui.ctx().content_rect().width() - 54.).clamp(246., 310.);
    ui.set_width(width);
    ui.spacing_mut().item_spacing.y = 5.;
    ui.spacing_mut().interact_size.y = 18.;
    title(ui, p, crate::t("Сравнение моделей"), T_HEAD);
    ui.add_space(2.);
    let row = |ui: &mut Ui, name: &str, time: &str, errors: &str, header: bool| {
        ui.horizontal(|ui| {
            let at = ui.cursor().left();
            let size = if header { T_HINT } else { T_TEXT };
            let mut field = |offset: f32, value: &str, emphasis: bool| {
                ui.add_space((at + offset * width - ui.cursor().left()).max(0.));
                if emphasis {
                    title(ui, p, value, size);
                } else {
                    label(ui, p, value, size, header);
                }
            };
            field(0., name, !header);
            field(0.34, time, false);
            field(0.76, errors, false);
        });
    };
    row(ui, crate::t("Модель"), crate::t("Время"), crate::t("Ошибки"), true);
    for (sample, fast, precise) in [
        (
            crate::t("Стримы · 45,8 с · 78 слов"),
            (crate::t("1,60 с"), "11"),
            (crate::t("1 мин 53 с"), "21"),
        ),
        (
            crate::t("Синтезированная речь · 61,9 с · 107 слов"),
            (crate::t("2,15 с"), "3"),
            (crate::t("3 мин 25 с"), "2"),
        ),
        (crate::t("Та же запись с шумом"), (crate::t("2,85 с"), "7"), (crate::t("2 мин 48 с"), "1")),
    ] {
        ui.separator();
        label(ui, p, sample, T_HINT, true);
        row(ui, tiny::NAME, fast.0, fast.1, false);
        row(ui, WHISPER, precise.0, precise.1, false);
    }
    ui.add_space(3.);
    wrap(
        ui,
        p,
        crate::t("Ошибки — замены, пропуски и лишние слова.\n\nТест на русском языке. Время и число ошибок могут отличаться."),
        T_HINT,
        true,
    );
}

/// Hover for a quick look. Click or press Enter to keep the figures open.
pub(crate) fn speech_help(ui: &mut Ui, p: &Pal) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(22., 24.), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Button,
            response.enabled(),
            crate::t("Сравнить TinyASR и Whisper"),
        )
    });
    let popup = egui::Popup::menu(&response)
        .id(response.id.with("speech-compare"))
        .align(egui::RectAlign::BOTTOM_END)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let active = popup.is_open() || response.clicked();
    help_at(
        ui,
        p,
        rect.center(),
        response.id,
        response.hovered() || response.has_focus() || active,
    );
    if response.has_focus() {
        ui.painter()
            .rect_stroke(rect, 5, egui::Stroke::new(1.0, p.text), egui::StrokeKind::Inside);
    }
    if !active {
        response.clone().on_hover_ui(|ui| comparison(ui, p));
    }
    popup.show(|ui| comparison(ui, p));
    response
}

/// The bundled runtime has a cheap presence check. Only look up an external
/// whisper-cli on PATH when weights exist but the managed runtime is absent.
pub(crate) fn speech_ready(ui: &Ui, model: &str) -> bool {
    if model != WHISPER {
        return crate::subs::ready(model);
    }
    if !crate::subs::have_model(WHISPER) {
        return false;
    }
    if crate::review::install::speech_tool("whisper-cli.exe").is_some() {
        return true;
    }
    let id = egui::Id::unique("external-whisper-ready");
    let now = ui.input(|i| i.time);
    if let Some((at, ready)) = ui.ctx().data(|d| d.get_temp::<(f64, bool)>(id))
        && (0.0..1.0).contains(&(now - at))
    {
        return ready;
    }
    let ready = crate::subs::ready(WHISPER);
    ui.ctx().data_mut(|d| d.insert_temp(id, (now, ready)));
    ready
}

pub(crate) fn speech_picker(ui: &mut Ui, p: &Pal, id: &'static str, selected: &mut usize) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.;
        speech_help(ui, p);
        speech_choices(ui, p, id, selected);
    });
}

/// Grid forms place the comparison icon in their shared help column.
pub(crate) fn speech_choices(ui: &mut Ui, p: &Pal, id: &'static str, selected: &mut usize) {
    let ready = [tiny::installed(), speech_ready(ui, WHISPER)];
    model_choices(ui, p, id, selected, ready);
}

/// The name and trailing download arrow share one focusable button.
fn install_button(ui: &mut Ui, p: &Pal, name: &str, width: f32) -> Response {
    let action = if name == tiny::NAME {
        crate::tf!("Установить {name}")
    } else {
        crate::tf!("Скачать {name}")
    };
    let response = super::compact_action(ui, p, &action, "", width);
    if ui.is_rect_visible(response.rect) {
        let center = response.rect.center();
        let icon = 14.;
        let gap = 3.;
        let text = super::icon_label(
            ui.painter(), center - vec2((icon + gap) * 0.5, 0.), egui::Align2::CENTER_CENTER,
            name, super::fb(T_TEXT), p.text,
        );
        super::paint_ui_icon(
            ui, center + vec2((text.width() + gap) * 0.5, 0.), '\u{e20c}', icon, p.text,
            Some((response.id, response.hovered() || response.has_focus())),
        );
    }
    response.on_hover_text(crate::tf!("{name} не установлен. Нажми, чтобы посмотреть размер и подтвердить установку."))
}

/// Only an installed model can replace the current choice. The confirmation
/// dialog owns the download, including when both models are missing.
fn model_choices(ui: &mut Ui, p: &Pal, id: &'static str, selected: &mut usize, ready: [bool; 2]) {
    let names = [tiny::NAME, WHISPER];
    if ready == [true, true] {
        adaptive_picker(ui, p, id, &names, selected);
        return;
    }
    if !ready.get(*selected).copied().unwrap_or(false) {
        *selected = ready.iter().position(|&ok| ok).unwrap_or((*selected).min(1));
    }
    let gray = Pal {
        text: egui::Color32::from_gray(if p.dark { 177 } else { 92 }),
        soft: egui::Color32::from_gray(if p.dark { 49 } else { 231 }),
        soft_hover: egui::Color32::from_gray(if p.dark { 62 } else { 219 }),
        ..*p
    };
    // Keep the installed picker's width and breakpoint when the icon disappears.
    let widths = super::segment_widths(ui, &names, 12.);
    let mut install = None;
    if widths.iter().sum::<f32>() + 6. <= ui.available_width() {
        for (i, &name) in names.iter().enumerate() {
            if ready[i] {
                super::button_exact(ui, p, name, Kind::Accent, widths[i]);
            } else if install_button(ui, &gray, name, widths[i]).clicked() {
                install = Some(i);
            }
        }
    } else {
        let width = ui.available_width().clamp(90., 260.);
        egui::ComboBox::from_id_salt(id)
            .selected_text(if ready[*selected] { names[*selected] } else { crate::t("Установить") })
            .width(width)
            .show_combo(ui, |ui| {
                for (i, &name) in names.iter().enumerate() {
                    if ready[i] {
                        ui.fc_value(selected, i, name);
                    } else if install_button(ui, &gray, name, widths[i].max(width - 12.)).clicked() {
                        install = Some(i);
                        ui.close();
                    }
                }
            });
    }
    if let Some(index) = install {
        crate::app::request_speech_install(ui.ctx(), index);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Event, Modifiers, PointerButton, Pos2, Rect, Shape};
    fn has_text(shape: &Shape, text: &str) -> bool {
        match shape {
            Shape::Text(t) => t.galley.text().contains(text),
            Shape::Vec(group) => group.iter().any(|item| has_text(item, text)),
            _ => false,
        }
    }

    #[test]
    fn speech_missing_model_has_a_download_icon_inside_the_button_after_its_name() {
        for theme in ["dark", "light", "glass_dark", "glass_light"] {
            let ctx = egui::Context::default();
            crate::w::setup_fonts(&ctx);
            let p = crate::w::palette(theme);
            crate::w::apply_style(&ctx, &p);
            for ready in [[true, false], [false, true], [false, false], [true, true]] {
                let mut selected = usize::from(ready == [false, true]);
                let mut frame = ctx.run_ui(Default::default(), |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.;
                        model_choices(ui, &p, "icon-test", &mut selected, ready);
                    });
                });
                frame.textures_delta.clear();
                for (i, name) in [tiny::NAME, WHISPER].into_iter().enumerate() {
                    let text = frame.shapes.iter().find_map(|s| {
                        let Shape::Text(t) = &s.shape else { return None };
                        (t.galley.text() == name).then(|| t.visual_bounding_rect())
                    }).expect("model name");
                    let icon = frame.shapes.iter().filter_map(|s| {
                        if !matches!(&s.shape, Shape::LineSegment { .. } | Shape::Path(_)) {
                            return None;
                        }
                        let r = s.shape.visual_bounding_rect();
                        (r.left() > text.right() && r.right() <= text.right() + 26.
                            && (r.center().y - text.center().y).abs() <= 10.).then_some(r)
                    }).fold(Rect::NOTHING, Rect::union);
                    assert_eq!(icon.is_positive() && icon.width() > 7. && icon.height() > 7.,
                        !ready[i], "{theme} {name} {ready:?} {icon:?}");
                    if !ready[i] {
                        let action = if i == 0 { crate::tf!("Установить {name}") } else { crate::tf!("Скачать {name}") };
                        let button = crate::w::test_button_rect(&ctx, &action).expect("download action");
                        assert!(button.shrink(2.).contains_rect(text.union(icon)), "{name} {button:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn speech_missing_model_name_and_trailing_icon_request_the_same_install_without_selecting() {
        for (index, name) in [tiny::NAME, WHISPER].into_iter().enumerate() {
            for on_icon in [false, true] {
                let ctx = egui::Context::default();
                crate::w::setup_fonts(&ctx);
                let p = crate::w::palette("dark");
                crate::w::apply_style(&ctx, &p);
                let mut selected = 1 - index;
                let mut draw = |events| {
                    let mut frame = ctx.run_ui(egui::RawInput { events, focused: true, ..Default::default() }, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.;
                            model_choices(ui, &p, "install-test", &mut selected, [index != 0, index != 1]);
                        });
                    });
                    frame.textures_delta.clear();
                    let text = frame.shapes.iter().find_map(|s| {
                        let Shape::Text(t) = &s.shape else { return None };
                        (t.galley.text() == name).then(|| t.visual_bounding_rect())
                    }).unwrap();
                    let install = ctx.data_mut(|d| d.remove_temp::<usize>(egui::Id::unique("speech_install_request")));
                    assert_eq!(selected, 1 - index);
                    (text, install)
                };
                let (text, request) = draw(vec![]);
                assert_eq!(request, None);
                let pos = if on_icon { text.right_center() + vec2(12., 0.) } else { text.center() };
                let button = |pressed| Event::PointerButton {
                    pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
                };
                assert_eq!(draw(vec![Event::PointerMoved(pos), button(true)]).1, None);
                assert_eq!(draw(vec![button(false)]).1, Some(index), "{name} icon={on_icon}");
                assert_eq!(draw(vec![]).1, None);
            }
        }
    }

    #[test]
    fn speech_missing_model_narrow_menu_keeps_previous_choice_when_neither_is_installed() {
        let ctx = egui::Context::default();
        crate::w::setup_fonts(&ctx);
        let p = crate::w::palette("glass_light");
        crate::w::apply_style(&ctx, &p);
        let mut selected = 1;
        let mut draw = |events| {
            let mut menu = Rect::NOTHING;
            let input = egui::RawInput {
                focused: true, events,
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(320., 240.))),
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                ui.set_width(132.);
                menu = ui.horizontal(|ui| {
                    model_choices(ui, &p, "narrow", &mut selected, [false, false]);
                }).response.rect;
            }).textures_delta.clear();
            assert!(menu.width() <= 133., "{menu:?}");
            assert_eq!(selected, 1);
            let install = ctx.data_mut(|d| d.remove_temp::<usize>(egui::Id::unique("speech_install_request")));
            (menu, install)
        };
        let (menu, request) = draw(vec![]);
        assert_eq!(request, None);
        let mut click = |pos| {
            let button = |pressed| Event::PointerButton {
                pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE,
            };
            assert_eq!(draw(vec![Event::PointerMoved(pos), button(true)]).1, None);
            let result = draw(vec![button(false)]).1;
            assert_eq!(draw(vec![]).1, None);
            result
        };
        assert_eq!(click(menu.center()), None);
        let name = tiny::NAME;
        let tiny = crate::w::test_button_rect(&ctx, &crate::tf!("Установить {name}")).expect("TinyASR action");
        let name = WHISPER;
        let whisper = crate::w::test_button_rect(&ctx, &crate::tf!("Скачать {name}")).expect("Whisper action");
        assert!(tiny.bottom() <= whisper.top());
        assert_eq!(click(tiny.center()), Some(0));
    }

    #[test]
    fn speech_missing_model_button_accepts_enter_and_space_once() {
        for key in [egui::Key::Enter, egui::Key::Space] {
            let ctx = egui::Context::default();
            crate::w::setup_fonts(&ctx);
            let p = crate::w::palette("dark");
            let draw = |events, focus: bool| {
                let mut clicked = false;
                let input = egui::RawInput { focused: true, events, ..Default::default() };
                ctx.run_ui(input, |ui| {
                    let r = install_button(ui, &p, WHISPER, 100.);
                    if focus { r.request_focus(); }
                    clicked = r.clicked();
                }).textures_delta.clear();
                clicked
            };
            assert!(!draw(vec![], true));
            let event = |pressed| Event::Key {
                key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE,
            };
            assert!(draw(vec![event(true)], false));
            assert!(!draw(vec![event(false)], false));
        }
    }

    #[test]
    fn whisper_click_opens_setup_until_installed() {
        for theme in ["light", "dark", "oled", "glass_light", "glass_dark"] {
            let ctx = egui::Context::default();
            crate::w::setup_fonts(&ctx);
            let pal = crate::w::palette(theme);
            crate::w::apply_style(&ctx, &pal);
            let mut selected = 0;
            let mut frame = |ready, events| {
                let input = egui::RawInput {
                    events,
                    focused: true,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(480., 160.))),
                    ..Default::default()
                };
                let mut target = Pos2::ZERO;
                let mut output = ctx.run_ui(input, |ui| {
                    let row = ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.;
                        model_choices(ui, &pal, "model-test", &mut selected, ready)
                    });
                    target = row.response.rect.right_center() - vec2(32., 0.);
                });
                output.textures_delta.clear();
                let request = ctx.data_mut(|d| d.remove_temp::<usize>(egui::Id::unique("speech_install_request")));
                (target, request, selected)
            };
            for installed in [false, true] {
                let ready = [true, installed];
                let (at, setup, current) = frame(ready, vec![]);
                assert!(setup.is_none() && current == 0);
                let click = |pressed| Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                };
                frame(ready, vec![Event::PointerMoved(at), click(true)]);
                let (_, setup, current) = frame(ready, vec![click(false)]);
                assert_eq!((setup, current), ((!installed).then_some(1), usize::from(installed)), "{theme}");
            }
            // Removing the optional model never leaves it highlighted.
            let (_, setup, current) = frame([true, false], vec![]);
            assert!(setup.is_none() && current == 0);
        }
    }

    #[test]
    fn question_opens_a_comparison_without_changing_the_selected_model() {
        for theme in ["light", "dark", "oled", "glass_light", "glass_dark"] {
            let ctx = egui::Context::default();
            crate::w::setup_fonts(&ctx);
            let pal = crate::w::palette(theme);
            crate::w::apply_style(&ctx, &pal);
            let mut model = 0;
            let mut draw = |time, events| {
                let mut center = Pos2::ZERO;
                let input = egui::RawInput {
                    time: Some(time),
                    events,
                    focused: true,
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(760., 590.))),
                    ..Default::default()
                };
                let mut frame = ctx.run_ui(input, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(408.);
                        let r = speech_help(ui, &pal);
                        center = r.rect.center();
                        assert!(ui.cursor().left() >= r.rect.right());
                        adaptive_picker(ui, &pal, "speech_test", &[tiny::NAME, WHISPER], &mut model);
                    });
                });
                frame.textures_delta.clear();
                let shown = |key| frame.shapes.iter().any(|s| has_text(&s.shape, key));
                (
                    center,
                    shown("Сравнение моделей") && shown("1 мин 53 с") && shown("2,85 с"),
                )
            };
            let (at, open) = draw(1., vec![]);
            assert!(!open);
            draw(1.05, vec![Event::PointerMoved(at)]);
            draw(1.25, vec![]);
            assert!(draw(1.30, vec![]).1, "hover {theme}");
            let press = |pressed| Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            draw(1.35, vec![press(true)]);
            draw(1.4, vec![press(false)]);
            assert!(
                draw(1.55, vec![Event::PointerMoved(egui::pos2(16., 450.))]).1,
                "click {theme}"
            );
            assert_eq!(model, 0);
        }
    }
}
