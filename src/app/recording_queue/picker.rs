//! Small, transient entry point for the same recording dialog used by Video.
//! Neither the source being typed nor an unfinished form is persisted.
use super::*;

#[derive(Default)]
pub(super) struct Picker {
    text: String,
    error: Option<&'static str>,
    focus: bool,
    ready: Option<RecordingSource>,
}

impl RecordingQueue {
    pub(crate) fn add_button(&mut self, ui: &mut Ui, p: &Pal) {
        if self.picker.is_some() {
            if w::button(ui, p, "Свернуть", Kind::Soft)
                .on_hover_text(crate::t("Скрыть поле добавления записи"))
                .clicked()
            {
                self.picker = None;
            }
        } else {
            let kind = if self.visible() {
                Kind::Soft
            } else {
                Kind::Accent
            };
            if w::button(ui, p, "Добавить запись", kind)
                .on_hover_text(crate::t("Вставить ссылку или выбрать видео на компьютере"))
                .clicked()
            {
                self.picker = Some(Picker {
                    focus: true,
                    ..Default::default()
                });
            }
        }
    }

    pub(crate) fn clear_picker(&mut self) {
        self.picker = None;
    }

    pub(crate) fn picker_row(&mut self, ui: &mut Ui, p: &Pal) {
        let Some(form) = &mut self.picker else {
            return;
        };
        let mut pick = false;
        let mut submit = false;
        let enabled = !form.text.trim().is_empty();
        let compact = ui.available_width()
            < w::button_width(ui, "Выбрать файл") + w::button_width(ui, "Далее") + 210.;
        let field = w::input_row(
            ui,
            p,
            &mut form.text,
            crate::t("Ссылка или путь к видео"),
            |ui| {
                submit = w::button_dim(ui, p, "Далее", Kind::Accent, enabled, false).clicked()
                    && enabled;
                pick = w::button_compact(ui, p, "Выбрать файл", Kind::Soft, compact).clicked();
            },
        );
        if std::mem::take(&mut form.focus) {
            field.request_focus();
        }
        if field.changed() {
            form.error = None;
        }
        if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            submit = true;
        }
        if pick
            && let Some(file) = rfd::FileDialog::new()
                .add_filter(crate::t("Видео"), crate::cinema::import::EXTENSIONS)
                .pick_file()
        {
            if let Some(path) = file.to_str() {
                form.text = path.to_owned();
                submit = true;
            } else {
                form.error = Some(crate::t("Имя выбранного файла не удалось прочитать."));
            }
        }
        if submit {
            match video::queue_source(&form.text) {
                Ok(source) => {
                    form.error = None;
                    form.ready = Some(source);
                    field.surrender_focus();
                }
                Err(message) => {
                    form.error = Some(message);
                    form.focus = true;
                }
            }
        }
        if let Some(message) = form.error {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(message)
                        .font(w::f(w::T_HINT))
                        .color(p.danger),
                )
                .wrap(),
            );
        }
    }
}

impl App {
    pub(in crate::app) fn handle_recording_picker(&mut self) {
        let queue = &mut self.export_panel.recordings;
        let Some(source) = queue.picker.as_mut().and_then(|form| form.ready.take()) else {
            return;
        };
        if queue.contains(&source) {
            if let Some(form) = &mut queue.picker {
                form.error = Some(crate::t("Эта запись уже в очереди."));
                form.focus = true;
            }
            return;
        }
        queue.clear_picker();
        self.export_panel.open = false;
        match source {
            RecordingSource::Twitch(id) => self.start_vod(id),
            RecordingSource::YouTube(url) => {
                // A live channel is never added to Streamers through a queue action.
                if self
                    .youtube
                    .selected()
                    .is_some_and(|v| v.url == url && v.live)
                {
                    self.say_hint(crate::t("Для очереди нужна завершённая запись эфира."));
                } else {
                    self.start_youtube(url);
                }
            }
            RecordingSource::FileOrUrl(file) => {
                let title = if Path::new(&file).is_absolute() {
                    Path::new(&file)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&file)
                        .to_owned()
                } else {
                    url::Url::parse(&file)
                        .ok()
                        .and_then(|u| u.host_str().map(str::to_owned))
                        .unwrap_or_else(|| crate::t("Ролик по ссылке").to_owned())
                };
                self.ask_recording(RecordingSource::FileOrUrl(file), title, None);
            }
        }
        if let Some(dialog) = &mut self.recording_dlg {
            dialog.from_queue = true;
            dialog.mode = 0;
        } else {
            self.export_panel.focus_recordings();
        }
    }
}
