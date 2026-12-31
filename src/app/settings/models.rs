//! Settings follow the tasks people use in the editor. Package names and
//! sizes are secondary, and an external installation is never removed.
use super::*;

impl App {
    pub(super) fn settings_models(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut Config, active: bool) {
        use crate::edit::clip_review::SemanticAvailability;
        use crate::upscale::Availability;
        section(ui, p, crate::t("Нейросети"), |ui| {
            if !cfg.neural_enabled && self.settings_anchor.is_some() {
                self.settings_anchor = None;
                ui.scroll_to_cursor(Some(egui::Align::Min));
            }
            ui.horizontal_wrapped(|ui|{
                w::toggle(ui,p,&mut cfg.neural_enabled);
                w::title(ui,p,crate::t("Использовать нейросети"),w::T_TEXT);
                if cfg.neural_enabled {
                    ui.add_space(w::GAP_L);
                    w::label(ui,p,crate::t("Обработка"),w::T_HINT,true);
                    let mut device=usize::from(cfg.neural_cpu);
                    let pick=ui.scope(|ui|w::seg_fit(ui,p,"neural_device",&["GPU","CPU"],&mut device));
                    if pick.inner {cfg.neural_cpu=device==1;}
                    pick.response.on_hover_text(crate::t("Вебка, размытие и оценка клипов. Если видеокарта недоступна, анализ продолжится на CPU."));
                }
            });
            store::set_neural(cfg.neural_enabled, cfg.neural_cpu);
            let detail = if !cfg.neural_enabled {
                crate::t(
                    "Включи нейросети, чтобы выбрать функции и скачать модели. Для обычного монтажа они не нужны.",
                )
            } else if !cfg.neural_cpu && crate::camfind::gpu_fallback() {
                crate::t("Последний поиск вебки перешёл на CPU")
            } else {
                crate::t(
                    "Скачай только то, что пригодится. Видео обрабатывается на этом компьютере.",
                )
            };
            w::wrap(ui, p, detail, w::T_HINT, true);
            self.components.model_activity(ui, p);
        });
        let enabled = cfg.neural_enabled;
        let semantic = self.editor.semantic_probe.poll(ui.ctx(), enabled);
        let upscale = crate::upscale::capability_status(ui.ctx());
        self.components.extra_sources(
            semantic == Some(SemanticAvailability::Ready)
                && !crate::review::EmbeddingSession::installed(),
            upscale.installed == Some(true)
                && crate::review::install::tool("realesrgan-ncnn-vulkan.exe").is_none(),
        );
        section(ui, p, crate::t("Речь и поиск"), |ui| {
            if matches!(
                self.settings_anchor,
                Some(SettingsAnchor::Speech | SettingsAnchor::SubtitleSearch)
            ) {
                self.settings_anchor = None;
                ui.scroll_to_cursor(Some(egui::Align::Min));
            }
            self.components.speech_and_search(ui, p, enabled);
            if enabled
                && matches!(
                    semantic,
                    Some(
                        SemanticAvailability::OfflineInstalled | SemanticAvailability::Unregistered
                    )
                )
            {
                ui.horizontal_wrapped(|ui|{
                    w::label(ui,p,crate::t("Нашлась своя BGE-M3. Запусти Ollama, чтобы использовать её без загрузки."),w::T_HINT,true);
                    if w::setup_link(ui,p,"Проверить снова").clicked(){self.editor.semantic_probe.retry();ui.ctx().request_repaint();}
                });
            }
        });
        section(ui, p, crate::t("Изображение"), |ui| {
            if self.settings_anchor == Some(SettingsAnchor::Upscale) {
                self.settings_anchor = None;
                ui.scroll_to_cursor(Some(egui::Align::Min));
            }
            self.components.picture_models(ui, p, enabled);
            if enabled
                && !upscale.offers_install()
                && matches!(
                    upscale.state,
                    Availability::NoDevice | Availability::Unknown | Availability::Unsupported
                )
            {
                if let Some(reason) = upscale.state.reason() {
                    w::wrap(ui, p, reason, w::T_HINT, true);
                }
                ui.horizontal_wrapped(|ui| {
                    if upscale.state == Availability::NoDevice {
                        w::setup_hyperlink(ui, p, "О Vulkan", crate::upscale::DRIVER_URL);
                    }
                    if w::setup_link(ui, p, "Проверить снова").clicked() {
                        crate::upscale::refresh_capability();
                        ui.ctx().request_repaint();
                    }
                });
            }
        });
        section(ui, p, crate::t("Анализ клипов"), |ui| {
            if self.settings_anchor == Some(SettingsAnchor::Review) {
                self.settings_anchor = None;
                ui.scroll_to_cursor(Some(egui::Align::Min));
            }
            self.components.rating_model(ui, p, enabled);
            self.review_settings(ui, p, cfg);
        });
        section(ui, p, crate::t("Звук и монтаж"), |ui| {
            crate::moments::model_controls(ui, p, &self.eng, active);
            if self.settings_anchor == Some(SettingsAnchor::Speaker) {
                self.settings_anchor = None;
                ui.scroll_to_cursor(Some(egui::Align::Min));
            }
            self.storage_panel.model_controls(ui, p, active, enabled);
        });
        section(
            ui,
            p,
            crate::t("Управление моделями"),
            |ui| {
                self.components.model_summary_controls(ui, p, enabled);
                ui.collapsing(crate::t("Подробнее об установке"),|ui|{
                w::model_heading(ui,p,crate::t("Поиск вебки на процессоре"),"SeetaFace v1.0");
                w::wrap(ui,p,crate::t("Встроено · 1,2 МБ. На CPU поиск вебки доступен сразу."),w::T_HINT,true);
                w::wrap(ui,p,crate::t("Системная Ollama и файлы, добавленные вручную, остаются на месте. Для общего поиска достаточно модели BGE-M3 в FastClipper."),w::T_HINT,true);
                ui.horizontal_wrapped(|ui|{
                    if w::setup_link(ui,p,"Проверить Ollama").clicked(){
                        self.model_check.start();
                        self.editor.semantic_probe.retry();
                        ui.ctx().request_repaint();
                    }
                    w::setup_hyperlink(ui,p,"Страница bge-m3",crate::edit::clip_review::BGE_SETUP);
                    w::setup_hyperlink(ui,p,"Real-ESRGAN",crate::upscale::SETUP_URL);
                    if w::setup_link(ui,p,"Скопировать путь установки").clicked(){
                        ui.ctx().copy_text(crate::upscale::dir().to_string_lossy().into_owned());
                    }
                });
            });
            },
        );
    }
}
