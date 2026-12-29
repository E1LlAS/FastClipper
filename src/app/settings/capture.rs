//! Output defaults, encoding, folders and selection from recordings.
use super::*;

impl App {
    pub(super) fn settings_clip_defaults(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut Config) {
        section(ui, p, crate::t("Формат и сохранение"), |ui| {
            let label_width = live_options::label_width(ui);
            egui::Grid::new("clipopts")
                .num_columns(2)
                .spacing([w::GAP_L, w::GAP_S])
                .show(ui, |ui| {
                    w::form_label(ui, p, "Формат", label_width, false);
                    let mut i = ["vertical", "horizontal", "both"]
                        .iter()
                        .position(|k| *k == cfg.format)
                        .unwrap_or(0);
                    if w::seg(ui, p, "fmt", &["9:16", "16:9", "Оба"], &mut i) {
                        cfg.format = ["vertical", "horizontal", "both"][i].into();
                    }
                    ui.end_row();
                    w::form_label(ui, p, "Вертикаль", label_width, false);
                    let mut i = if cfg.vertical_mode == "fill" { 0 } else { 1 };
                    if w::seg(ui, p, "vmode", &["На весь экран", "С размытым фоном"], &mut i)
                    {
                        cfg.vertical_mode = if i == 0 { "fill".into() } else { "fit".into() };
                    }
                    ui.end_row();
                    w::form_label(ui, p, "Качество видео", label_width, false);
                    // 1440 берётся, только если стример сам ведёт эфир в 2K; иначе программа возьмёт лучшее, что есть
                    let q = [480, 720, 1080, 1440];
                    let mut i = q.iter().position(|x| *x == cfg.quality).unwrap_or(2);
                    if w::seg(ui, p, "qual", &["480", "720", "1080", "2K"], &mut i) {
                        cfg.quality = q[i];
                    }
                    ui.end_row();
                    w::form_label(ui, p, "Называть клипы по речи", label_width, false);
                    ui.horizontal(|ui| {
                        w::toggle(ui, p, &mut cfg.speech_title);
                        let note = match crate::subs::available_model() {
                            Some(crate::subs::tiny::NAME) => crate::t("По речи в клипе · TinyASR"),
                            Some(_) => crate::t("По речи в клипе · Whisper"),
                            None => crate::t("Установи модель речи в «Настройки → Нейросети»."),
                        };
                        w::wrap(ui, p, note, w::T_HINT, true);
                    });
                    ui.end_row();
                });
        })
    }

    pub(super) fn settings_acceleration(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut Config) {
        section(ui, p, crate::t("Ускорение и совместимость"), |ui| {
            let focus_gpu = self.settings_anchor == Some(SettingsAnchor::Gpu);
            if focus_gpu {
                self.settings_anchor = None;
                ui.scroll_to_cursor(Some(egui::Align::Center));
            }
            ui.horizontal_wrapped(|ui| {
                let gpu = w::toggle(ui, p, &mut cfg.gpu_encode);
                if focus_gpu {
                    gpu.request_focus();
                }
                gpu.on_hover_text(
                    crate::t("Выбор устройства для экспорта. Нейросети и декодирование настраиваются отдельно."),
                );
                w::title(ui, p, crate::t("Кодировать видео на видеокарте"), w::T_TEXT);
            });
            crate::ff::GPU_ON.store(cfg.gpu_encode, std::sync::atomic::Ordering::Relaxed);
            let note = if !cfg.gpu_encode {
                crate::t("Кодирование на процессоре").to_string()
            } else {
                match crate::ff::gpu_known() {
                    Some(Some(e)) => crate::tf!("Доступен кодировщик · {}", crate::ff::gpu_name(e)),
                    Some(None) => {
                        crate::ff::editor_gpu_notice().unwrap_or_else(|| crate::t("Экспорт на процессоре.").into())
                    }
                    None => crate::t("Проверяю кодировщик…").to_string(),
                }
            };
            w::wrap(ui, p, note, w::T_HINT, true);
            ui.add_space(w::GAP_S);
            w::title(ui, p, crate::t("Совместимый FFmpeg"), w::T_TEXT);
            ui.vertical(|ui| {
                        ui.horizontal_wrapped(|ui| {
                            let disabled=(!cfg.gpu_encode).then_some((crate::t("Сначала включи ускорение на видеокарте. При отключённом ускорении выбирается CPU."),crate::t("К переключателю")));
                            let (pick,help)=w::feature_button_help(ui,p,crate::t("Выбрать FFmpeg…"),Kind::Soft,disabled);
                            if help { self.settings_anchor=Some(SettingsAnchor::Gpu); ui.ctx().request_repaint(); }
                            let pick=if cfg.gpu_encode {
                                pick.on_hover_text(crate::t("Выбирай только доверенную копию ffmpeg.exe. Она будет проверена перед NVENC-экспортом; основной FFmpeg не заменится.")).clicked()
                            } else { false };
                            if pick && cfg.gpu_encode
                                && let Some(file)=rfd::FileDialog::new().set_title(crate::t("Совместимый FFmpeg для экспорта"))
                                    .add_filter("FFmpeg", &["exe"]).pick_file()
                            {
                                if crate::ff::valid_export_ffmpeg_path(&file) {
                                    cfg.export_ffmpeg=file.to_string_lossy().into_owned();
                                    crate::ff::set_export_ffmpeg_path(&cfg.export_ffmpeg);
                                } else {
                                    self.say_err(crate::t("Нужен исполняемый файл FFmpeg на локальном диске."));
                                }
                            }
                            if !cfg.export_ffmpeg.is_empty() && w::button(ui,p,"Сбросить",Kind::Soft).clicked() {
                                cfg.export_ffmpeg.clear();
                                crate::ff::set_export_ffmpeg_path("");
                            }
                            ui.spacing_mut().item_spacing.x = w::GAP_L;
                            w::setup_hyperlink(ui,p,"Где скачать FFmpeg","https://ffmpeg.org/download.html#build-windows")
                                .on_hover_text(crate::t("Список поставщиков сборок Windows. Ссылка не устанавливает программу."));
                            if !crate::ff::gpu_why().is_empty() {
                                w::setup_hyperlink(ui,p,"Драйверы NVIDIA","https://www.nvidia.com/en-us/drivers/")
                                    .on_hover_text(crate::t("Открыть официальный выбор драйвера. Обновлять его для экспорта на CPU не нужно."));
                            }
                        });
                        if cfg.export_ffmpeg.is_empty() {
                            w::wrap(ui,p,crate::t("Обычно не нужно. Если текущий FFmpeg требует более новый драйвер, можно выбрать совместимую сборку только для экспорта."),w::T_HINT,true);
                        } else {
                            let name=std::path::Path::new(&cfg.export_ffmpeg).file_name().and_then(|v|v.to_str()).unwrap_or("FFmpeg");
                            w::wrap(ui,p,crate::tf!("Выбран {name}. NVENC проверится при экспорте."),w::T_HINT,true);
                        }
                    });
        })
    }

    pub(super) fn settings_save_folders(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut Config) {
        section(ui, p, crate::t("Папки на диске"), |ui| {
            {
                let v = cfg.out_dir.clone();
                let (mut pick, mut open) = (false, false);
                w::path_row(ui, p, &v, |ui| {
                    open = w::button(ui, p, "Открыть папку", Kind::Soft).clicked();
                    pick = w::button(ui, p, "Выбрать", Kind::Soft).on_hover_text(crate::t("В выбранном месте появится папка «FastClipper». Уже сохранённые клипы останутся на старом месте.")).clicked();
                });
                if pick
                    && let Some(d) = rfd::FileDialog::new().set_directory(&v).pick_folder() {
                    let root = store::root_in(&d);
                    cfg.out_dir = root.to_string_lossy().to_string();
                    cfg.edited_dir = String::new();
                    std::thread::spawn(move || {
                        if std::fs::create_dir_all(&root).is_ok() {
                            store::mark_own(&root);
                        }
                        for c in store::MEDIA_DIRS.iter().chain(store::CATEGORIES) {
                            let _ = std::fs::create_dir_all(root.join(c));
                        }
                    });
                    }
                if open {
                    let _ = std::fs::create_dir_all(&v);
                    open_path(&v);
                }
            }
            ui.horizontal_wrapped(|ui| {
                w::label(ui, p, crate::t("Открыть сразу:"), w::T_HINT, true);
                for c in store::MEDIA_DIRS {
                    let d = if *c == "Отредактированные" {
                        cfg.edited_root()
                    } else {
                        std::path::Path::new(&cfg.out_dir).join(c)
                    };
                    if w::button(
                        ui,
                        p,
                        if *c == "Отредактированные" {
                            "Готовые"
                        } else {
                            c
                        },
                        Kind::Soft,
                    )
                    .clicked()
                    {
                        let _ = std::fs::create_dir_all(&d);
                        open_path(&d.to_string_lossy());
                    }
                }
            });
        })
    }

    pub(super) fn settings_search(&mut self, ui: &mut Ui, p: &Pal, cfg: &mut Config, active: bool) {
        section(ui, p, crate::t("Записи и ролики"), |ui| {
            let label_width = live_options::label_width(ui);
            egui::Grid::new("findopts").num_columns(2).spacing([w::GAP_L, w::GAP_S]).show(ui, |ui| {
                    w::form_label(ui, p, "Секунд до момента", label_width, false);
                    w::slider_u32(ui, &mut cfg.pre, 3, 60, crate::t(" с"));
                    ui.end_row();
                    w::form_label(ui, p, "Секунд после момента", label_width, false);
                    w::slider_u32(ui, &mut cfg.post, 3, 30, crate::t(" с"));
                    ui.end_row();
                    w::form_label(ui, p, "Учитывать контекст", label_width, false);
                    w::check(ui, p, &mut cfg.context, "От начала фразы до конца реакции").on_hover_text(crate::t("Работает в записях стримов, YouTube и фильмах. Начало сдвигается назад до паузы в речи, конец — вперёд до тишины, каждое не больше чем на 8 секунд."));
                    ui.end_row();
                    w::form_label(ui, p, "Чувствительность поиска", label_width, false);
                    ui.horizontal(|ui| {
                        w::label(ui, p, crate::t("меньше"), w::T_HINT, true);
                        crate::w::number(ui,egui::Slider::new(&mut cfg.sensitivity, 1..=5).show_value(false)).on_hover_text(crate::t("Меньше: только самые явные моменты. Больше: ловить и слабые, клипов будет больше"));
                        w::label(ui, p, crate::t("больше"), w::T_HINT, true);
                    });
                    ui.end_row();
                    w::form_label(ui, p, "Минимальная оценка", label_width, false);
                    ui.horizontal(|ui| { w::slider_u32(ui, &mut cfg.min_score, 0, 90, ""); w::help(ui,p,"С оценкой 45 останутся моменты от 45 баллов из 100. Укажи 0, чтобы снять ограничение."); });
                    ui.end_row();
                    w::form_label(ui, p, "Максимум клипов из записи", label_width, false);
                    w::slider_u32(ui, &mut cfg.vod_top, 3, 100, "");
                    ui.end_row();
                    w::form_label(ui, p, "Учитывать чат и эмоции 7TV", label_width, false);
                    w::toggle(ui, p, &mut cfg.use_chat);
                    ui.end_row();
                    w::form_label(ui, p, "Учитывать громкость", label_width, false);
                    w::toggle(ui, p, &mut cfg.use_audio);
                    ui.end_row();
                });
            cfg.live.weights.controls(ui, p);
            crate::moments::model_controls(ui, p, &self.eng, active);
        })
    }
}
