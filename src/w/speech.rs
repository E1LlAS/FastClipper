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
    if model_choices(ui, p, id, selected, ready) {
        crate::app::request_dependency_settings(ui.ctx(), crate::app::SettingsAnchor::Speech);
    }
}

/// Gray choices open setup without selecting or downloading a missing model.
fn model_choices(ui: &mut Ui, p: &Pal, id: &'static str, selected: &mut usize, ready: [bool; 2]) -> bool {
    let names = [tiny::NAME, WHISPER];
    if ready == [true, true] {
        adaptive_picker(ui, p, id, &names, selected);
        return false;
    }
    if !ready.get(*selected).copied().unwrap_or(false) {
        *selected = ready.iter().position(|&ok| ok).unwrap_or(0);
    }
    let gray = Pal {
        text: egui::Color32::from_gray(if p.dark { 177 } else { 92 }),
        soft: egui::Color32::from_gray(if p.dark { 49 } else { 231 }),
        soft_hover: egui::Color32::from_gray(if p.dark { 62 } else { 219 }),
        ..*p
    };
    let setup = |r: Response, name: &str| {
        r.on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(crate::tf!("{name} не установлен. Нажми, чтобы открыть настройки нейросетей."))
            .clicked()
    };
    let widths = super::segment_widths(ui, &names, 12.);
    let mut install = false;
    if widths.iter().sum::<f32>() + 6. <= ui.available_width() {
        for (i, &name) in names.iter().enumerate() {
            if ready[i] {
                super::button_exact(ui, p, name, Kind::Accent, widths[i]);
            } else {
                let (r, resp) = ui.allocate_exact_size(vec2(widths[i], super::CTL_H), Sense::click());
                let label = crate::tf!("Настроить {name}");
                super::paint_button_glyph(ui, &gray, r, &resp, (name, &label), Kind::Soft, true, None);
                install |= setup(resp, name);
            }
        }
    } else {
        egui::ComboBox::from_id_salt(id)
            .selected_text(if ready[*selected] { names[*selected] } else { crate::t("Установить") })
            .width(ui.available_width().clamp(90., 260.))
            .show_combo(ui, |ui| {
                for (i, &name) in names.iter().enumerate() {
                    if ready[i] {
                        ui.fc_value(selected, i, name);
                    } else if setup(ui.fc_choice(false, egui::RichText::new(name).color(gray.text)), name) {
                        install = true;
                        ui.close();
                    }
                }
            });
    }
    install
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
                let mut setup = false;
                let mut target = Pos2::ZERO;
                let mut output = ctx.run_ui(input, |ui| {
                    let row = ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.;
                        model_choices(ui, &pal, "model-test", &mut selected, ready)
                    });
                    setup = row.inner;
                    target = row.response.rect.right_center() - vec2(32., 0.);
                });
                output.textures_delta.clear();
                (target, setup, selected)
            };
            for installed in [false, true] {
                let ready = [true, installed];
                let (at, setup, current) = frame(ready, vec![]);
                assert!(!setup && current == 0);
                let click = |pressed| Event::PointerButton {
                    pos: at,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                };
                frame(ready, vec![Event::PointerMoved(at), click(true)]);
                let (_, setup, current) = frame(ready, vec![click(false)]);
                assert_eq!((setup, current), (!installed, usize::from(installed)), "{theme}");
            }
            // Removing the optional model never leaves it highlighted.
            let (_, setup, current) = frame([true, false], vec![]);
            assert!(!setup && current == 0);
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
