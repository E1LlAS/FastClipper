//! Model inventory and per-feature configuration.
use super::*;

impl App {
    pub(super) fn settings_models(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut Config) {
        section(ui, p, crate::t("Нейросети"), |ui| {
            if !cfg.neural_enabled && self.settings_anchor == Some(SettingsAnchor::Speech) {
                self.settings_anchor = None;
                ui.scroll_to_cursor(Some(egui::Align::Min));
            }
            ui.horizontal_wrapped(|ui| {
                w::toggle(ui, p, &mut cfg.neural_enabled);
                w::title(ui, p, crate::t("Использовать нейросети"), w::T_TEXT);
            });
            if cfg.neural_enabled {
                ui.horizontal_wrapped(|ui|{
                        w::label(ui,p,crate::t("Вебка, размытие и оценка"),w::T_TEXT,false);
                        let mut device=usize::from(cfg.neural_cpu);
                        let selector=ui.scope(|ui|w::seg_fit(ui,p,"neural_device",&["GPU","CPU"],&mut device));
                        if selector.inner {cfg.neural_cpu=device==1;}
                        selector.response.on_hover_text(crate::t("GPU — видеокарта. CPU — центральный процессор. Если видеокарта недоступна, анализ продолжится на CPU."));
                        if !cfg.neural_cpu {
                            let note=if !store::models_dir().join("ultraface-rfb640-8f4c6592.onnx").is_file() {crate::t("Вебка на CPU · для GPU установи UltraFace")}
                            else if crate::camfind::gpu_fallback() {crate::t("Последний поиск вебки перешёл на CPU")}
                            else {crate::t("При сбое GPU анализ продолжится на CPU")};
                            w::label(ui,p,note,w::T_HINT,true);
                        }
                    });
            }
            store::set_neural(cfg.neural_enabled, cfg.neural_cpu);
            w::wrap(
                ui,
                p,
                crate::t("Выбери нужные модели ниже. Для обычного монтажа скачивать их не нужно."),
                w::T_HINT,
                true,
            );
        })
    }

    pub(super) fn settings_model_sizes(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut Config, active: bool) {
        {
            section(ui, p, crate::t("Место на диске"), |ui| {
                self.components.model_summary(ui, p, cfg.neural_enabled)
            });
            section(ui, p, crate::t("Модели FastClipper"), |ui| {
                if self.settings_anchor == Some(SettingsAnchor::Speech) {
                    self.settings_anchor = None;
                    ui.scroll_to_cursor(Some(egui::Align::Center));
                }
                self.components.models_ui(ui, p, cfg.neural_enabled)
            });
            section(ui, p, crate::t("Анализ звука и монтаж"), |ui| {
                crate::moments::model_controls(ui, p, &self.eng, active);
                self.storage_panel
                    .model_controls(ui, p, active, cfg.neural_enabled);
            });
        }
    }

    pub(super) fn settings_extra_models(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut Config) {
        section(ui, p, crate::t("Отдельные компоненты"), |ui| {
            w::wrap(
                ui,
                p,
                crate::t("SeetaFace v1.0 · 1,2 МБ · поиск вебки на CPU. Встроена в программу. Общие модели Ollama и сторонние инструменты не входят в расчёт и удаление."),
                w::T_HINT,
                true,
            );
            if !cfg.neural_enabled {
                w::wrap(
                    ui,
                    p,
                    crate::t("BGE-M3 · ≈ 1,2 ГБ · поиск по смыслу через Ollama. Real-ESRGAN AnimeVideo v3 ×2 · улучшение видео через Vulkan. Проверка отключена."),
                    w::T_HINT,
                    true,
                );
                return;
            }
            if self.settings_anchor == Some(SettingsAnchor::SubtitleSearch) {
                self.settings_anchor = None;
                ui.scroll_to_cursor(Some(egui::Align::Center));
            }
            w::title(ui, p, crate::t("Поиск по смыслу · BGE-M3 · ≈ 1,2 ГБ · Ollama"), w::T_TEXT);
            let semantic = self.editor.semantic_probe.poll(ui.ctx(), true);
            if matches!(
                semantic,
                Some(crate::edit::clip_review::SemanticAvailability::Offline)
            ) {
                w::setup_hyperlink(ui, p, "Установить Ollama", "https://ollama.com/download/windows");
            }
            let message = match semantic {
                Some(crate::edit::clip_review::SemanticAvailability::Ready) => {
                    crate::t("Ollama и модель bge-m3 готовы. Поиск работает на этом компьютере.")
                }
                Some(status) => status.reason().unwrap_or(crate::t("Проверяю Ollama и модель bge-m3.")),
                None => crate::t("Проверяю Ollama и модель bge-m3."),
            };
            w::wrap(ui, p, message, w::T_HINT, true);
            w::label(ui, p, crate::t("Поиск по словам доступен без модели."), w::T_HINT, true);
            ui.horizontal_wrapped(|ui| {
                if semantic.is_some_and(|s| s.offers_install()) {
                    w::setup_hyperlink(ui, p, "Страница bge-m3", crate::edit::clip_review::BGE_SETUP);
                    if w::setup_link(ui, p, "Скопировать команду установки модели").clicked()
                    {
                        ui.ctx().copy_text("ollama pull bge-m3".into());
                    }
                }
                if semantic.is_some_and(|s| s.reason().is_some())
                    && w::setup_link(ui, p, "Проверить снова").clicked()
                {
                    self.editor.semantic_probe.retry();
                    ui.ctx().request_repaint();
                }
            });
            ui.add_space(w::GAP_S);
            if self.settings_anchor == Some(SettingsAnchor::Upscale) {
                self.settings_anchor = None;
                ui.scroll_to_cursor(Some(egui::Align::Center));
            }
            w::title(
                ui,
                p,
                crate::t("Чётче нейросетью · Real-ESRGAN AnimeVideo v3 ×2 · Vulkan"),
                w::T_TEXT,
            );
            let upscale = crate::upscale::capability_status(ui.ctx());
            if upscale.state == crate::upscale::Availability::Ready {
                let bytes = crate::upscale::exe().and_then(|path| {
                    let dir = path.parent()?.join("models");
                    Some(
                        dir.join("realesr-animevideov3-x2.bin").metadata().ok()?.len()
                            + dir.join("realesr-animevideov3-x2.param").metadata().ok()?.len(),
                    )
                });
                if let Some(size) = bytes {
                    w::label(
                        ui,
                        p,
                        crate::tf!("Веса модели · {:.2} МБ", size as f64 / 1e6),
                        w::T_HINT,
                        true,
                    );
                }
            }
            let message = if upscale.offers_install() {
                crate::t("Скачай архив для Windows и распакуй его по пути установки. Файл .exe и папка models должны лежать рядом. Затем нажми «Проверить снова».")
            } else if let Some(reason) = upscale.state.reason() {
                reason
            } else {
                crate::t("Real-ESRGAN и Vulkan готовы.")
            };
            w::wrap(ui, p, message, w::T_HINT, true);
            w::label(ui, p, crate::t("Обычный экспорт работает без модели."), w::T_HINT, true);
            ui.horizontal_wrapped(|ui| {
                use crate::upscale::Availability;
                if upscale.offers_install() {
                    w::setup_hyperlink(
                        ui,
                        p,
                        "Скачать Real-ESRGAN для Windows",
                        crate::upscale::SETUP_URL,
                    );
                    if w::setup_link(ui, p, "Скопировать путь установки").clicked() {
                        ui.ctx()
                            .copy_text(crate::upscale::dir().to_string_lossy().into_owned());
                    }
                } else if upscale.state == Availability::NoDevice {
                    w::setup_hyperlink(ui, p, "О Vulkan", crate::upscale::DRIVER_URL);
                }
                if matches!(
                    upscale.state,
                    Availability::Missing
                        | Availability::NoDevice
                        | Availability::Unknown
                        | Availability::Ready
                ) && w::setup_link(ui, p, "Проверить снова").clicked()
                {
                    crate::upscale::refresh_capability();
                    ui.ctx().request_repaint();
                }
            });
        })
    }
}
