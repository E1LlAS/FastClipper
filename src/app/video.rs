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

    fn changed(&mut self) {
        self.entry = classify(&self.input);
        self.results = false;
        self.error = None;
    }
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
        let host = url.host_str().unwrap_or("");
        if domain(host, "t.me") || domain(host, "telegram.me") {
            return Entry::Invalid(crate::t("Скачай видео в Telegram и открой его через «Выбрать файл»."));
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
            if crate::twitch::parse_clip_slug(url.as_str()).is_some() {
                return Entry::Invalid(
                    crate::t("Готовый клип Twitch или Kick можно скачать в разделе «Клипы»."),
                );
            }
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

impl App {
    pub(super) fn show_video_clips(&mut self, kind: usize) {
        self.cinema.visible = false;
        self.video.results = false;
        self.video.source = Filter::All;
        self.video.error = None;
        self.lists[VIDEO_LIST].kind = kind;
        self.lists[VIDEO_LIST].search.clear();
    }

    fn submit_video(&mut self, ctx: &egui::Context) {
        self.video.error = None;
        if crate::cinema::catalog::title_link(&self.video.input).is_some(){
            self.cinema.search(ctx,self.video.input.clone());
            return;
        }
        match self.video.entry.clone() {
            Entry::Empty => self.video.error = Some(crate::t("Вставь ссылку, введи запрос или выбери файл.")),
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
                } else if !self.youtube.loading {
                    self.video.results = true;
                    self.youtube.lookup(text, ctx);
                }
            }
        }
    }

    fn video_input(&mut self, ui: &mut Ui, p: &Pal) {
        let (mut go, mut file, mut clear) = (false, false, false);
        let mut pick = std::mem::take(&mut self.desk.pick);
        let text = !self.video.input.is_empty();
        let action = if crate::cinema::catalog::title_link(&self.video.input).is_some() { crate::t("Открыть в кинотеке") } else { match &self.video.entry {
            Entry::Empty | Entry::Query if self.youtube.loading => crate::t("Ищу…"),
            Entry::Empty => crate::t("Открыть"),
            Entry::Query => crate::t("Найти на YouTube"),
            Entry::YouTube(_) if self.youtube.loading => crate::t("Проверяю…"),
            Entry::YouTube(_) if self.youtube.error.is_some() => crate::t("Повторить"),
            Entry::YouTube(_) if self.youtube.selected().is_some_and(|v| v.live) => {
                crate::t("Следить за эфиром")
            }
            _ => crate::t("Разобрать видео"),
        }};
        let enabled =
            !self.youtube.loading && !matches!(self.video.entry, Entry::Empty | Entry::Invalid(_));
        let hint = if ui.available_width() < 740. {
            crate::t("Ссылка, название или путь к файлу")
        } else {
            crate::t("Ссылка на видео, название или путь к файлу")
        };
        let r = w::input_row(ui, p, &mut self.video.input, hint, |ui| {
            if text {go = w::button_dim(ui, p, action, Kind::Accent, enabled, false).clicked() && enabled;}
            file = w::button(ui, p, "Выбрать файл", if text {Kind::Soft}else{Kind::Accent})
                .on_hover_text(crate::t("Открыть видео с компьютера"))
                .clicked();
            if text {
                clear = w::clear_button(ui, p, "Очистить поле и закрыть результаты").clicked();
            }
        });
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
        if let Some(msg) = self.video.error.or(match &self.video.entry {
            Entry::Invalid(reason) => Some(*reason),
            _ => None,
        }) {
            ui.label(
                egui::RichText::new(msg)
                    .font(w::f(w::T_HINT))
                    .color(p.danger),
            );
        }
    }

    pub(super) fn tab_video(&mut self, ui: &mut Ui, p: &Pal, now: f64) {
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
            let frame = ui.available_rect_before_wrap();
            let size = vec2((frame.width() - 24.).min(820.), 200.);
            let mut input = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("video_start")
                    .max_rect(Rect::from_center_size(frame.center(), size))
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            input.vertical_centered(|ui| {
                let (r, mark) = ui.allocate_exact_size(vec2(44., 44.), Sense::hover());
                if p.glass {
                    w::icon_hover_for(ui, r.center(), '\u{e8c2}', 34., p.muted, mark.id, mark.hovered());
                } else {
                    ui.painter().circle_filled(r.center(), 22., p.accent);
                    let tint = w::accent_glyph_ink(p, p.on_accent, p.accent, true);
                    let c=r.center();
                    let paint=ui.painter();
                    let stroke=egui::Stroke::new(1.7,tint);
                    let body=Rect::from_center_size(c+vec2(0.,3.5),vec2(18.,11.));
                    paint.rect_stroke(body,2,stroke,egui::StrokeKind::Middle);
                    let t = w::symbol_phase(ui, mark.id.with("slate"), mark.hovered());
                    let arm = egui::emath::Rot2::from_angle(-0.41 * (4. * t * (1. - t)).powi(2));
                    let hinge = c + vec2(-8.3, -1.7);
                    let offset = arm * vec2(0.7, 3.3);
                    let a = hinge - offset;
                    let b = a + arm * vec2(17., -4.);
                    paint.add(egui::Shape::closed_line(vec![a,b,b+offset,a+offset],stroke));
                    for x in [0.2,0.5,0.8] {
                        let top=a+(b-a)*x;
                        paint.line_segment([top,top+offset+arm*vec2(2.,-0.45)],stroke);
                    }
                }
                w::title(ui, p, crate::t("Из какого видео сделать клип?"), w::T_TITLE);
            });
            input.add_space(w::GAP_S);
            self.video_input(&mut input, p);
            if self.video.error.is_none() && !matches!(self.video.entry, Entry::Invalid(_)) {
                input.vertical_centered(|ui| {
                    w::label(ui,p,match self.video.entry {
                        Entry::Query => crate::t("По названию найдём ролики на YouTube."),
                        Entry::File(_) | Entry::Web(_) => crate::t("Видео можно открыть целиком, найти в нём фразу или нарезать на клипы."),
                        Entry::Vod(_) => crate::t("Клипы из записи эфира появятся в разделе «Клипы»."),
                        _ => crate::t("Подойдут ссылки на YouTube, VK Видео, Rutube и другие сайты."),
                    },w::T_HINT,true);
                });
            }
            ui.allocate_rect(frame, Sense::hover());
            return;
        }

        self.video_input(ui, p);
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
        for input in [
            "https://youtube.com/@Example",
            "https://youtu.be/short",
            "t.me/channel/1",
            "https://telegram.me/user/4",
            "https://clips.twitch.tv/SomeClip",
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
