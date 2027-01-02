//! Один ввод для поиска, ссылок и файлов. Категории на диске не переименовываем.
use super::*;

use crate::cinema::import::{EXTENSIONS,supported as supported_path};

#[derive(Debug, Copy, Clone, Default, PartialEq, Eq)]
pub(super) enum Filter {
    #[default]
    All,
    YouTube,
    File,
    Web,
}
impl Filter {
    fn label(self) -> &'static str {
        match self {
            Self::All => crate::t("Все источники"),
            Self::YouTube => "YouTube",
            Self::File => crate::t("С компьютера"),
            Self::Web => crate::t("Другие сайты"),
        }
    }
    pub(super) fn origin(c: &Clip) -> Option<Self> {
        match c.home() {
            "YouTube" => Some(Self::YouTube),
            // В старой вкладке «Фильмы» можно было открыть и YouTube.
            "Фильмы" if c.url.trim().is_empty() => Some(Self::File),
            "Фильмы" if yt_preview::video_id(&c.url).is_some() => Some(Self::YouTube),
            "Фильмы" => Some(Self::Web),
            _ => None,
        }
    }
    pub(super) fn display(c: &Clip) -> &'static str {
        match Self::origin(c) {
            Some(Self::File) => crate::t("Файл"),
            Some(Self::Web) => crate::t("Сайт"),
            Some(Self::YouTube) => "YouTube",
            _ => crate::t("Видео"),
        }
    }
    pub(super) fn includes(self, c: &Clip) -> bool {
        Self::origin(c).is_some_and(|origin| self == Self::All || self == origin)
    }
    pub(super) fn picker(&mut self, ui: &mut Ui) {
        egui::ComboBox::from_id_salt("video_source")
            .selected_text(self.label())
            .width(148.)
            .show_combo(ui, |ui| {
                for f in [Self::All, Self::YouTube, Self::File, Self::Web] {
                    ui.fc_value(self, f, f.label());
                }
            });
    }
}

#[derive(Default)]
pub(super) struct State {
    pub(super) input: String,
    pub(super) results: bool,
    pub(super) source: Filter,
    focus_input: bool,
    error: Option<&'static str>,
    entry: Entry,
}

impl State {
    pub(super) fn showing_all(&self) -> bool {
        !self.results && self.source == Filter::All
    }

    pub(super) fn set_input(&mut self, input: String) {
        self.input = input;
        self.changed();
    }

    fn feedback(&self) -> (&'static str, bool) {
        if let Some(reason) = self.error {
            return (reason, true);
        }
        let hint = match &self.entry {
            Entry::Invalid(reason) => return (*reason, true),
            Entry::Empty | Entry::Query if cfg!(fc_creator) => crate::t("Подойдут ссылки на VK Видео, Rutube, Vimeo и другие поддерживаемые площадки."),
            Entry::Query => crate::t("По названию найдём ролики на YouTube."),
            Entry::File(_) | Entry::Web(_) => crate::t("Видео можно открыть целиком, найти в нём фразу или нарезать на клипы."),
            Entry::Vod(_) => crate::t("Клипы из записи эфира появятся в разделе «Клипы»."),
            _ => crate::t("Подойдут ссылки на YouTube, VK Видео, Rutube и другие сайты."),
        };
        (hint, false)
    }

    fn changed(&mut self) {
        self.entry = classify(&self.input);
        #[cfg(fc_creator)]
        match &self.entry {
            Entry::YouTube(_) => self.entry = Entry::Invalid(crate::youtube_live::import_disabled()),
            Entry::Web(url) if crate::cinema::catalog::title_link(url).is_none() => {
                if let Err(message) = extra::web_import::extractor(url) {
                    self.entry = Entry::Invalid(message);
                }
            }
            _ => {}
        }
        self.results = false;
        self.error = None;
    }
}

fn video_prompt_bounds(page: Rect, room: Rect, width: f32, fields: f32) -> (Rect, bool) {
    let art = fields + 52. <= room.height();
    let height = fields + if art { 52. } else { 0. };
    let top = (page.center().y - height * 0.5)
        .clamp(room.top(), (room.bottom() - height).max(room.top()));
    let left = room.center().x - width * 0.5;
    (Rect::from_min_size(pos2(left, top), vec2(width, height)), art)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Entry {
    #[default]
    Empty,
    Query,
    YouTube(String),
    Web(String),
    File(String),
    Vod(String),
    StreamLink(link_input::Target),
    Invalid(&'static str),
}

pub(super) fn vod_id(text: &str) -> Option<String> {
    static TWITCH: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)^(?:(?:https?://)?(?:(?:www|m)\.)?twitch\.tv/videos/)?(\d{5,})(?:[/?#].*)?$",
        )
        .unwrap()
    });
    crate::kick::parse_vod_id(text)
        .or_else(|| TWITCH.captures(text.trim()).map(|m| m[1].to_owned()))
}

fn domain(host: &str, root: &str) -> bool {
    host == root
        || host
            .strip_suffix(root)
            .is_some_and(|part| part.ends_with('.'))
}

/// Share Video's parser, but never turn a queue entry into a search,
/// channel subscription or clip import.
pub(super) fn queue_source(input: &str) -> Result<RecordingSource, &'static str> {
    let source = match classify(input) {
        Entry::File(file) => {
            let path = Path::new(&file);
            if !supported_path(path) {
                return Err(crate::t("Выбери видеофайл или вставь ссылку на запись."));
            }
            if !path.is_absolute() || !path.is_file() {
                return Err(crate::t("Файл не найден. Проверь путь или нажми «Выбрать файл»."));
            }
            RecordingSource::FileOrUrl(file)
        }
        Entry::Web(url) => RecordingSource::FileOrUrl(url),
        Entry::YouTube(url) => RecordingSource::YouTube(url),
        Entry::Vod(id) => RecordingSource::Twitch(id),
        Entry::Invalid(reason) => return Err(reason),
        Entry::Empty | Entry::Query | Entry::StreamLink(_) => {
            return Err(crate::t("Выбери видеофайл или вставь ссылку на запись."));
        }
    };
    #[cfg(fc_creator)]
    source.check_import()?;
    Ok(source)
}

fn classify(input: &str) -> Entry {
    let text = input.trim().trim_matches('"').trim();
    if text.is_empty() {
        return Entry::Empty;
    }
    // Не отправляем путь к файлу (в том числе отсутствующему) поисковику.
    let drive = text.as_bytes().get(1) == Some(&b':') && text.as_bytes()[0].is_ascii_alphabetic();
    if drive
        || text.starts_with(['/', '\\'])
        || text.starts_with("./")
        || text.starts_with("../")
        || text.starts_with("~/")
    {
        return Entry::File(text.into());
    }
    if let Some(id) = yt_preview::video_id(text) {
        return Entry::YouTube(format!("https://www.youtube.com/watch?v={id}"));
    }
    let lower = text.to_ascii_lowercase();
    let explicit = lower.contains("://");
    let host = lower.split(['/', '?', '#']).next().unwrap_or("");
    let known = [
        "youtube.com",
        "youtube-nocookie.com",
        "youtu.be",
        "t.me",
        "telegram.me",
        "rutube.ru",
        "vk.com",
        "vkvideo.ru",
        "vimeo.com",
        "ok.ru",
        "twitch.tv",
        "kick.com",
    ]
    .iter()
    .any(|d| domain(host, d));
    if explicit
        || known
        || (host.contains('.') && text.contains('/') && !host.contains(char::is_whitespace))
    {
        let address = if explicit {
            text.to_owned()
        } else {
            format!("https://{text}")
        };
        let Ok(url) = url::Url::parse(&address) else {
            return Entry::Invalid(crate::t("Проверь ссылку на видео."));
        };
        if url.scheme() == "file" {
            return match url.to_file_path() {
                Ok(p) => Entry::File(p.to_string_lossy().into_owned()),
                Err(_) => Entry::Invalid(crate::t("Не удалось прочитать путь. Нажми «Выбрать файл».")),
            };
        }
        if !matches!(url.scheme(), "http" | "https") || !url.has_host() {
            return Entry::Invalid(crate::t("Подходит ссылка на видео по HTTP или HTTPS."));
        }
        if crate::channel_filter::blocked(url.as_str()) {
            return Entry::Invalid(crate::channel_filter::message());
        }
        let host = url.host_str().unwrap_or("");
        if domain(host, "t.me") || domain(host, "telegram.me") {
            return Entry::Invalid(crate::t("Скачай видео в Telegram и открой его через «Выбрать файл»."));
        }
        if let Some(target @ (link_input::Target::Clip(_) | link_input::Target::Channel(_))) = link_input::target(url.as_str()) {
            return Entry::StreamLink(target);
        }
        if domain(host, "youtube.com")
            || domain(host, "youtu.be")
            || domain(host, "youtube-nocookie.com")
        {
            return match yt_preview::video_id(url.as_str()) {
                Some(id) => Entry::YouTube(format!("https://www.youtube.com/watch?v={id}")),
                None => Entry::Invalid(crate::t("Вставь ссылку на конкретный ролик или эфир YouTube.")),
            };
        }
        if domain(host, "twitch.tv") || domain(host, "kick.com") {
            if let Some(id) = vod_id(url.as_str()) {
                return Entry::Vod(id);
            }
            return Entry::Invalid(crate::t("Не распознал ссылку. Проверь адрес видео, клипа, записи или канала."));
        }
        return Entry::Web(url.to_string());
    }
    if text.contains('\\') || supported_path(Path::new(text)) {
        return Entry::File(text.into());
    }
    if text.contains('/') && !text.contains(" / ") {
        return Entry::File(text.into());
    }
    if lower.starts_with("http:") || lower.starts_with("https:") {
        return Entry::Invalid(crate::t("Проверь ссылку. Она должна начинаться с https:// или http://."));
    }
    Entry::Query
}

// The same field moves from the centred empty state to the results header
// as soon as a pasted URL is recognised. Keep its caret and focus in both.
fn video_input_row(
    ui: &mut Ui, p: &Pal, text: &mut String, hint: &str, buttons: impl FnOnce(&mut Ui),
) -> egui::Response {
    let row = egui::UiBuilder::new().scope_id(egui::Id::unique("video_input_row"));
    ui.scope_builder(row, |ui| w::input_row(ui, p, text, hint, buttons)).inner
}

impl App {
    pub(super) fn open_video_source(&mut self, pick_file: bool, now: f64) {
        self.go_tab(VIDEO_TAB, now);
        if self.tab == VIDEO_TAB {
            self.cinema.visible = false;
            self.desk.pick = pick_file;
            self.video.focus_input = !pick_file;
        }
    }

    pub(super) fn show_video_clips(&mut self, kind: usize) {
        self.cinema.visible = false;
        self.video.results = false;
        self.video.source = Filter::All;
        self.video.error = None;
        self.lists[VIDEO_LIST].kind = kind;
        self.lists[VIDEO_LIST].search.clear();
    }

    fn can_return_to_search(&self) -> bool {
        matches!(self.video.entry, Entry::Query)
            && self.youtube.can_resume_search(self.video.input.trim().trim_matches('"'), self.video.results)
    }

    pub(super) fn submit_video(&mut self, ctx: &egui::Context) {
        self.video.error = None;
        if crate::cinema::catalog::title_link(&self.video.input).is_some(){
            self.cinema.search(ctx,self.video.input.clone());
            return;
        }
        match self.video.entry.clone() {
            Entry::Empty => self.video.error = Some(if cfg!(fc_creator) {
                crate::t("Ссылка на видео или путь к файлу")
            } else {
                crate::t("Вставь ссылку, введи запрос или выбери файл.")
            }),
            Entry::Invalid(msg) => self.video.error = Some(msg),
            Entry::File(file) => {
                let path = Path::new(&file);
                if !path.is_file() {
                    self.video.error =
                        Some(crate::t("Файл не найден. Проверь путь или нажми «Выбрать файл»."));
                    return;
                }
                let title = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&file)
                    .to_owned();
                self.ask_recording(RecordingSource::FileOrUrl(file), title, None);
            }
            Entry::Web(url) => {
                self.ask_recording(RecordingSource::FileOrUrl(url.clone()), url, None)
            }
            Entry::Vod(id) => self.start_vod(id),
            Entry::StreamLink(target) => {
                self.submit_target(ctx, target, false);
            }
            Entry::YouTube(url) => {
                self.video.results = true;
                if !self.youtube.direct || self.youtube.error.is_some() {
                    self.youtube.lookup(&url, ctx);
                } else if !self.youtube.loading
                    && let Some(target) = self.yt_target()
                {
                    self.start_youtube(target);
                }
            }
            Entry::Query => {
                // Относительное имя без расширения также может быть локальным файлом.
                let text = self.video.input.trim().trim_matches('"');
                if Path::new(text).is_file() {
                    self.video.entry = Entry::File(text.into());
                    self.submit_video(ctx);
                } else if cfg!(fc_creator) {
                    self.video.error = Some(crate::t("Вставь прямую ссылку с поддерживаемой площадки или выбери файл с компьютера."));
                } else if self.can_return_to_search() {
                    // Keep the selected row, thumbnails and scroll ID when returning.
                    self.video.results = true;
                } else if !self.youtube.loading {
                    self.video.results = true;
                    self.youtube.lookup(text, ctx);
                }
            }
        }
    }

    fn video_input(&mut self, ui: &mut Ui, p: &Pal, prompt: bool) {
        let (mut go, mut file, mut clear) = (false, false, false);
        let mut pick = std::mem::take(&mut self.desk.pick);
        let text = !self.video.input.is_empty();
        let resume = self.can_return_to_search();
        let action = if crate::cinema::catalog::title_link(&self.video.input).is_some() {
            "Открыть в кинотеке"
        } else {
            match &self.video.entry {
                Entry::Query if resume => "К результатам",
                Entry::Empty | Entry::Query if self.youtube.loading => "Ищу…",
                Entry::Empty | Entry::Query if cfg!(fc_creator) => "Открыть",
                Entry::Empty => "Открыть",
                Entry::StreamLink(target) => target.label(),
                Entry::Vod(_) => "Открыть запись",
                Entry::Query if self.video.results => "Повторить поиск",
                Entry::Query => "Найти на YouTube",
                Entry::YouTube(_) if self.youtube.loading => "Проверяю…",
                Entry::YouTube(_) if self.youtube.error.is_some() => "Повторить",
                Entry::YouTube(_) if self.youtube.selected().is_some_and(|v| v.live) => "Добавить канал",
                _ => "Разобрать видео",
            }
        };
        let enabled = resume
            || (!self.youtube.loading && !matches!(self.video.entry, Entry::Empty | Entry::Invalid(_)));
        let hint = if cfg!(fc_creator) {
            crate::t("Ссылка на видео или путь к файлу")
        } else if ui.available_width() < 740. {
            crate::t("Ссылка, название или путь к файлу")
        } else {
            crate::t("Ссылка на видео, название или путь к файлу")
        };
        let compact_file = text && ui.available_width() < w::button_width(ui, action)
            + w::button_width(ui, "Выбрать файл") + w::CTL_H + 3. * ui.spacing().item_spacing.x + 168.;
        let r = video_input_row(ui, p, &mut self.video.input, hint, |ui| {
            if text {
                go = w::button_dim(ui, p, action, Kind::Accent, enabled, false).clicked() && enabled;
            }
            file = w::button_compact(ui, p, "Выбрать файл", if text { Kind::Soft } else { Kind::Accent }, compact_file)
                .on_hover_text(crate::t("Открыть видео с компьютера"))
                .clicked();
            if text {
                clear = w::clear_button(ui, p, crate::t("Очистить поле и закрыть результаты")).clicked();
            }
        });
        if std::mem::take(&mut self.video.focus_input) {
            r.request_focus();
        }
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if clear {
            self.video.input.clear();
            r.request_focus();
        }
        if clear || r.changed() {
            self.video.changed();
            if let Entry::YouTube(url) = &self.video.entry {
                self.youtube.lookup(url, ui.ctx());
                self.video.results = true;
            } else {
                self.youtube.clear();
            }
            ui.ctx().request_repaint();
        }
        pick |= file;
        if pick
            && let Some(path) = rfd::FileDialog::new()
            .add_filter(crate::t("Видео"), EXTENSIONS)
            .pick_file()
            {
            self.youtube.clear();
            self.video.set_input(path.to_string_lossy().into_owned());
            go = true;
            }
        if go || enter {
            self.submit_video(ui.ctx());
        }
        let (message, error) = self.video.feedback();
        if prompt || error {
            let text = egui::RichText::new(message)
                .font(w::f(w::T_HINT))
                .color(if error { p.danger } else { p.muted });
            let align = if prompt { egui::Align::Center } else { egui::Align::Min };
            ui.add(egui::Label::new(text).wrap().halign(align));
        }
    }

    pub(super) fn tab_video(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
        let page = ui.available_rect_before_wrap();
        let mut mode = usize::from(self.cinema.visible);
        if w::seg(ui,p,"video_modes",&["Видео и файлы", "Фильмы и сериалы"],&mut mode) {
            self.cinema.visible = mode==1;
            if self.cinema.visible && matches!(self.video.entry,Entry::Query) && !self.video.input.trim().is_empty(){
                self.cinema.from_query(ui.ctx(),self.video.input.clone());
            }
        }
        ui.add_space(w::GAP_S);
        if self.cinema.visible {
            self.cinema.page(ui,p,&mut self.editor,&self.eng);
            return;
        }
        self.youtube.poll(ui.ctx());
        if self.youtube.ready()
            && let (Some(d), Some(video)) = (&mut self.recording_dlg, self.youtube.selected())
            && matches!(&d.source, RecordingSource::YouTube(url) if *url == video.url)
        {
            d.title = video.title.clone();
            d.duration = (video.length > 0).then_some(video.length as f64);
        }
        let has_videos = library_clips(&self.store.lock().unwrap().clips, self.editor.recording_drafts())
            .any(|c| Filter::All.includes(c));
        let start = !self.video.results && !has_videos;
        if start {
            // The input needs more width than a regular empty-state button.
            // Match the editor's icon, title and spacing while keeping the
            // prompt centred on the page even with the mode selector above it.
            let room = ui.available_rect_before_wrap();
            let width = (room.width() - 24.).clamp(1., 820.);
            let title = crate::t("Из какого видео сделать клип?");
            let measure = |s: &str, font| ui.painter().layout(s.into(), font, p.text, width).size().y;
            let fields = measure(title, w::fb(w::T_TITLE)) + 14. + w::CTL_H
                + 6. + measure(self.video.feedback().0, w::f(w::T_HINT));
            let (bounds, art) = video_prompt_bounds(page, room, width, fields);
            let mut input = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("video_start")
                    .max_rect(bounds)
                    .layout(egui::Layout::top_down(egui::Align::Center)),
            );
            input.spacing_mut().item_spacing.y = 6.;
            if art {
                let (r, _) = input.allocate_exact_size(vec2(40., 40.), Sense::hover());
                w::icon(&input, r.center(), '\u{e8c2}', 40., p.muted);
                input.add_space(6.);
            }
            w::title(&mut input, p, title, w::T_TITLE);
            input.add_space(w::GAP_S);
            self.video_input(&mut input, p, true);
            ui.allocate_rect(room, Sense::hover());
            return;
        }

        self.video_input(ui, p, false);
        if self.video.results {
            ui.horizontal(|ui| {
                if w::button(
                    ui,
                    p,
                    if has_videos {
                        "К моим клипам"
                    } else {
                        "Назад"
                    },
                    Kind::Soft,
                )
                .clicked()
                {
                    self.youtube.cancel_chat_frame();
                    self.video.results = false;
                }
                w::label(
                    ui,
                    p,
                    if self.youtube.direct {
                        crate::t("Видео на YouTube")
                    } else {
                        crate::t("Поиск на YouTube")
                    },
                    w::T_HINT,
                    true,
                );
            });
            if self.video.results {
                self.youtube_results(ui, p, now);
            }
            return;
        }
        ui.add_space(w::GAP_XS);
        self.tab_clips(ui, p, now, VIDEO_LIST);
    }
}

// Для FC_TEST_VIDEO используем обычную проверку ввода. Интернет для сценария не нужен.
impl App {
    pub fn test_video_input(&mut self, input: &str, open: bool, ctx: &egui::Context) {
        self.youtube.clear();
        self.video.set_input(input.to_owned());
        if open { self.submit_video(ctx); }
    }

    pub fn test_video_file(&mut self, ctx: &egui::Context) {
        let path = self.store.lock().unwrap().clips.iter().find_map(|c| c.file().cloned());
        if let Some(path)=path { self.test_video_input(&path,true,ctx); }
    }

    pub fn test_video_library(&mut self, filter: usize, log: &mut Vec<String>) {
        self.show_video_clips(ALL);
        self.video.source=[Filter::All,Filter::YouTube,Filter::File,Filter::Web][filter];
        let clips=self.visible(VIDEO_LIST);
        log.push(format!("{} / {}",self.video.source.label(),clips.len()));
        if filter==2 && let Some(c)=clips.first() {
            self.lists[VIDEO_LIST].sel=[c.id.clone()].into();
        }
    }

    pub fn test_edit_video(&mut self) {
        if let Some(c) = self.visible(VIDEO_LIST).into_iter().next() {
            self.open_editor(Some(c),self.now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_reveal_the_actual_target_after_a_tab_switch() {
        isolated_app(|mut app, _| {
            app.go_tab(2, 1.);
            assert!(app.streamers_in_drawer(1024.));
            assert!(!app.streamers_in_drawer(1360.));
            app.desk.focus = true;
            app.reveal_requested_channel_field(false, app.streamers_in_drawer(1024.));
            assert!(app.compact_streamers_open && app.desk.focus);
            app.compact_streamers_open = false;
            app.set_cfg(|c| c.streamers_collapsed = true);
            app.reveal_requested_channel_field(false, app.streamers_in_drawer(1360.));
            assert!(!app.cfg(|c| c.streamers_collapsed));
            app.cinema.visible = true;
            app.open_video_source(true, 2.);
            assert_eq!(app.tab, VIDEO_TAB);
            assert!(!app.cinema.visible && app.desk.pick && !app.video.focus_input);
            app.go_tab(2, 3.);
            app.cinema.visible = true;
            app.open_video_source(false, 4.);
            assert!(!app.cinema.visible && !app.desk.pick && app.video.focus_input);
        });
    }

    #[test]
    fn blocklist_app_errors_preserve_input_and_never_schedule_work() {
        isolated_app(assert_unavailable);
    }

    fn assert_unavailable(mut app: App, ctx: egui::Context) {
        let initial = app.cfg(|c| c.streamers.len());
        for lang in [crate::i18n::Language::Ru, crate::i18n::Language::En] {
            crate::i18n::set(lang);
            let error = crate::channel_filter::message();
            for login in ["whylollycry", "EnZZai@kick", "yt:@Whylollycry"] {
                app.status.clear();
                app.add_streamer(login.into());
                assert_eq!(app.status, error);
                app.status.clear();
                app.open_live_player(login);
                assert_eq!(app.status, error);
                assert!(app.live_player.is_none());
            }
            for link in ["https://twitch.tv/ENZZAI", "https://kick.com/whylollycry", "https://youtube.com/@enzzai"] {
                app.status.clear();
                app.clip_link = link.into();
                assert!(!app.submit_target(&ctx, link_input::target(link).unwrap(), true));
                assert_eq!(app.clip_link, link);
                assert_eq!(app.status, error);
                app.video.set_input(link.to_owned());
                app.submit_video(&ctx);
                assert_eq!(app.video.error, Some(error));
            }
        }
        assert!(!app.eng.is_busy() && app.live_dialogs.is_empty());
        assert_eq!(app.cfg(|c| c.streamers.len()), initial);
        assert!(app.eng.watchers.lock().unwrap().is_empty());
    }

    #[test]
    fn video_input_keeps_focus_when_results_open_and_close() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let p = w::palette("dark");
        let mut text = String::new();
        for (frame, prompt) in [true, false, true].into_iter().enumerate() {
            ctx.run_ui(Default::default(), |ui| {
                ui.scope_builder(egui::UiBuilder::new().id_salt(("video", prompt)), |ui| {
                    if prompt { ui.label("Video"); }
                    let field = video_input_row(ui, &p, &mut text, "", |ui| {
                        if !prompt { ui.label("Clear"); }
                    });
                    if frame == 0 { field.request_focus(); } else { assert!(field.has_focus()); }
                });
            }).textures_delta.clear();
        }
    }

    #[test]
    fn prompt_is_centred_on_the_page_and_clears_the_mode_selector() {
        for (size, fields) in [
            (vec2(1036., 534.), 82.),
            (vec2(590., 386.), 104.),
            (vec2(476., 190.), 82.),
            (vec2(476., 156.), 102.),
        ] {
            let page = Rect::from_min_size(pos2(32., 78.), size);
            let mut room = page;
            room.min.y += w::CTL_H + 2. * w::GAP_S;
            let (prompt, art) = video_prompt_bounds(page, room, (size.x - 24.).min(820.), fields);
            assert!(room.contains_rect(prompt));
            assert_eq!(prompt.center().x, page.center().x);
            assert_eq!(art, room.height() >= fields + 52.);
            if size.y >= 386. {
                assert_eq!(prompt.center(), page.center());
            }
        }
    }

    #[cfg(fc_creator)]
    #[test]
    fn creator_paste_never_starts_preview_but_local_and_supported_imports_remain() {
        let mut state = State::default();
        for value in ["youtu.be/DemoTest_01", "https://youtube.com/shorts/DemoTest_01",
            "https://r1.googlevideo.com/videoplayback", "https://example.org/embed"] {
            state.set_input(value.to_string());
            assert!(matches!(state.entry, Entry::Invalid(_)) && !state.results, "{value}");
        }
        state.set_input(r"C:\Videos\youtube.com\demo.mp4".into());
        assert!(matches!(state.entry, Entry::File(_)));
        state.set_input("vkvideo.ru/video-99_8".into());
        assert!(matches!(state.entry, Entry::Web(_)));
        state.set_input("https://twitch.tv/videos/123456".into());
        assert!(matches!(state.entry, Entry::Vod(_)));
    }
    #[test]
    fn typed_names_paths_and_links_have_distinct_routes() {
        assert_eq!(classify("   "), Entry::Empty);
        assert_eq!(classify("Летний стрим 2026"), Entry::Query);
        assert_eq!(classify("123456"), Entry::Query);
        for f in [
            r"C:\Видео\Два слова.mp4",
            "D:/Files/ролик.mov",
            "./Видео.mkv",
            "test.MP4",
            r"\\server\disk\recording.ts",
            r"folder\name.avi",
        ] {
            assert_eq!(classify(&format!("  \"{f}\" ")), Entry::File(f.into()));
        }
        for u in [
            "vkvideo.ru/video-99_8",
            "https://rutube.ru/video/777/",
            "http://example.org/news.mp4",
            "https://vk.com/video-1_2?foo=bar",
        ] {
            assert!(matches!(classify(u), Entry::Web(_)), "{u}");
        }
        for v in [
            "https://www.youtube.com/watch?v=DemoTest_01&t=9",
            "youtu.be/DemoTest_01",
            "youtube.com/shorts/DemoTest_01",
            "https://m.youtube.com/live/DemoTest_01",
        ] {
            assert_eq!(
                classify(v),
                Entry::YouTube("https://www.youtube.com/watch?v=DemoTest_01".into())
            );
        }
        #[cfg(not(fc_creator))]
        assert!(matches!(classify("https://youtube.com/@Example"), Entry::StreamLink(link_input::Target::Channel(_))));
        assert!(matches!(classify("https://clips.twitch.tv/SomeClip"), Entry::StreamLink(link_input::Target::Clip(_))));
        for input in [
            "https://youtu.be/short",
            "t.me/channel/1",
            "https://telegram.me/user/4",
            "ftp://example.org/private.mp4",
        ] {
            assert!(matches!(classify(input), Entry::Invalid(_)), "{input}");
        }
        assert_eq!(
            classify("https://twitch.tv/videos/123456?t=1h"),
            Entry::Vod("123456".into())
        );
        assert!(matches!(
            classify("https://example.org/https://t.me/"),
            Entry::Web(_)
        ));
    }

    #[test]
    fn existing_origins_and_edits_group_under_one_video_tab() {
        let local = Clip {
            source: "Фильм".into(),
            ..Default::default()
        };
        let link = Clip {
            source: "Фильм".into(),
            url: "https://rutube.ru/video/demo/".into(),
            ..Default::default()
        };
        let legacy = Clip {
            source: "Фильм".into(),
            url: "https://youtu.be/DemoTest_01".into(),
            ..Default::default()
        };
        let yt = Clip {
            source: "YouTube".into(),
            ..Default::default()
        };
        let mut saved = Clip {
            source: "Редактор".into(),
            ..Default::default()
        };
        saved.rest.insert("home".into(), "YouTube".into());
        let mut draft = Clip {
            source: "Полная запись".into(),
            ..Default::default()
        };
        draft.rest.insert("movie".into(), true.into());
        let live = Clip {
            source: "Эфир".into(),
            login: "yt:@Viewer".into(),
            ..Default::default()
        };
        for (c, origin) in [
            (&local, Filter::File),
            (&link, Filter::Web),
            (&legacy, Filter::YouTube),
            (&yt, Filter::YouTube),
            (&saved, Filter::YouTube),
            (&draft, Filter::File),
        ] {
            assert!(Filter::All.includes(c));
            assert_eq!(library_tab(c.home()), VIDEO_TAB);
            for f in [Filter::Web, Filter::File, Filter::YouTube] {
                assert_eq!(f.includes(c), f == origin);
            }
        }
        assert_eq!(library_tab(live.home()), 0);
        assert!(!Filter::All.includes(&live));
        assert_eq!(TAB_ORDER.iter().filter(|&&i| i == VIDEO_TAB).count(), 1);
        assert_eq!(
            TAB_ORDER.iter().copied().collect::<HashSet<_>>().len(),
            TAB_ORDER.len()
        );
    }
}
