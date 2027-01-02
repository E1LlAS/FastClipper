//! An explicit, model-specific confirmation above the original settings or editor.
use super::*;

pub(super) struct Dialog {
    index: usize,
    attempted: bool,
    started: bool,
}

fn detail(ui: &mut Ui, p: &Pal, label: &str, value: String) {
    ui.horizontal(|ui| {
        w::label(ui, p, crate::t(label), w::T_TEXT, true);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            w::title(ui, p, value, w::T_TEXT);
        });
    });
}

impl App {
    pub(super) fn take_speech_request(&mut self, ctx: &egui::Context) {
        let request =
            ctx.data_mut(|d| d.remove_temp::<usize>(egui::Id::unique("speech_install_request")));
        if let Some(index) = request
            && index < crate::subs::MODELS.len()
            && self.speech_install.is_none()
        {
            self.speech_install = Some(Dialog {
                index,
                attempted: false,
                started: false,
            });
        }
    }

    pub(super) fn show_speech_install(&mut self, ui: &mut Ui, p: &Pal) {
        let Some(mut dialog) = self.speech_install.take() else {
            return;
        };
        let size = ui.ctx().content_rect().size();
        let index = dialog.index;
        let view = egui::Modal::new(egui::Id::unique("speech-install-confirm"))
            .backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(20))
            .show(ui.ctx(), |ui| {
                ui.set_width((size.x - 60.).clamp(228., 416.));
                ui.spacing_mut().item_spacing.y = 8.;
                let info = self.components.speech_install_info(ui, index);
                let name = info.name;
                let enabled = self.cfg(|c| c.neural_enabled);
                let active = dialog.started && info.busy;
                let heading = if active {
                    crate::tf!("Установка {name}")
                } else if info.installed {
                    crate::tf!("{name} готов к работе")
                } else {
                    crate::tf!("Установить {name}?")
                };
                w::title(ui, p, heading, w::T_HEAD);
                if active {
                    self.components.model_progress(ui, p);
                    w::wrap(
                        ui,
                        p,
                        crate::t("Если закрыть окно, установка продолжится."),
                        w::T_HINT,
                        true,
                    );
                    return w::button(ui, p, "Закрыть", Kind::Soft).clicked();
                }
                if info.installed {
                    w::wrap(
                        ui,
                        p,
                        crate::t("Модель можно выбрать в списке. Текущий выбор сохранён."),
                        w::T_TEXT,
                        false,
                    );
                    return w::button(ui, p, "Готово", Kind::Accent).clicked();
                }
                if info.name.is_empty() || info.disk == 0 {
                    w::wrap(
                        ui,
                        p,
                        crate::t(
                            "Не удалось определить размер установки. Проверь модель в настройках.",
                        ),
                        w::T_TEXT,
                        false,
                    );
                    return w::button(ui, p, "Закрыть", Kind::Soft).clicked();
                }
                let description = if info.download == 0 {
                    crate::t("TinyASR уже в комплекте FastClipper. Интернет не нужен.")
                } else if info.needs_cli
                    && info.download > crate::review::install::speech_download_bytes()
                {
                    crate::t("FastClipper скачает модель и программу для распознавания речи.")
                } else if info.needs_cli {
                    crate::t("Модель уже есть. Осталось скачать программу для распознавания речи.")
                } else {
                    crate::t("Программа распознавания уже есть. Осталось скачать модель.")
                };
                w::modal_scroll((size.y - 179.).clamp(92., 335.))
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        w::wrap(ui, p, description, w::T_TEXT, false);
                        ui.add_space(3.);
                        if info.download > 0 {
                            detail(
                                ui,
                                p,
                                "Объём загрузки",
                                components::model_size(info.download),
                            );
                        }
                        detail(ui, p, "Место на диске", components::model_size(info.disk));
                        if info.download > 0 {
                            w::wrap(
                                ui,
                                p,
                                crate::t("После загрузки Фастик проверит файлы перед установкой."),
                                w::T_HINT,
                                true,
                            );
                        }
                        if !enabled {
                            w::wrap(
                                ui,
                                p,
                                crate::t(
                                    "Для установки включатся нейросети в настройках FastClipper.",
                                ),
                                w::T_HINT,
                                true,
                            );
                        }
                        if info.busy {
                            w::wrap(
                                ui,
                                p,
                                crate::t("Дождись завершения текущей установки."),
                                w::T_HINT,
                                true,
                            );
                        } else if dialog.attempted
                            && let Some(message) = self.components.speech_install_result(index)
                        {
                            w::wrap(ui, p, message, w::T_HINT, false);
                        }
                    });
                ui.add_space(2.);
                let action = if !enabled {
                    "Включить и установить"
                } else if info.download > 0 {
                    "Скачать и установить"
                } else {
                    "Установить"
                };
                let mut close = false;
                ui.horizontal_wrapped(|ui| {
                    let confirm = ui
                        .add_enabled_ui(!info.busy, |ui| w::button(ui, p, action, Kind::Accent))
                        .inner;
                    if confirm.clicked() && !info.busy {
                        if !enabled {
                            self.set_cfg(|c| c.neural_enabled = true);
                            store::set_neural(true, self.cfg(|c| c.neural_cpu));
                        }
                        dialog.attempted = true;
                        dialog.started = self.components.install_speech_choice(ui, index);
                    }
                    close = w::button(ui, p, "Отмена", Kind::Soft).clicked();
                });
                close
            });
        if !view.inner && !view.should_close() {
            self.speech_install = Some(dialog);
        }
    }
}

#[cfg(test)]
mod tests;
