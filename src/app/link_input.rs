//! Resolve links locally. Validation never looks up an account, reads the
//! clipboard or starts work. The action button is the only submit path.
use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Unavailable,
    Clip(String),
    Recording(String),
    Channel(String),
    Video(String),
}

impl Target {
    pub(super) fn label(&self) -> &'static str {
        match self {
            Self::Unavailable => "Открыть",
            Self::Clip(_) => "Скачать клип",
            Self::Recording(_) => "Открыть запись",
            Self::Channel(_) => "Добавить канал",
            Self::Video(_) => "Открыть видео",
        }
    }

    fn hint(&self) -> &'static str {
        crate::t(match self {
            Self::Unavailable => crate::channel_filter::message(),
            Self::Clip(_) => "Скачать видео и добавить в «Исходные»",
            Self::Recording(_) => "Открыть запись по ссылке для разбора",
            Self::Channel(_) => "Сначала проверим канал. Автоклипы включатся после подтверждения настроек.",
            Self::Video(_) => "Открыть видео по ссылке",
        })
    }
}

fn address(text: &str) -> Option<url::Url> {
    let text = text.trim();
    if text.len() > 4096
        || text.is_empty()
        || text.contains('\\')
        || text.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let url = if text.contains("://") {
        url::Url::parse(text).ok()?
    } else {
        url::Url::parse(&format!("https://{text}")).ok()?
    };
    (matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str()?.contains('.')
        && url.port().is_none())
    .then_some(url)
}

fn video_host(host: &str) -> bool {
    [
        "vk.com",
        "vk.ru",
        "vkvideo.ru",
        "rutube.ru",
        "vimeo.com",
        "ok.ru",
        "odnoklassniki.ru",
        "dailymotion.com",
        "dai.ly",
        "bilibili.com",
        "b23.tv",
        "tiktok.com",
        "instagram.com",
        "facebook.com",
        "fb.watch",
        "x.com",
        "twitter.com",
        "coub.com",
        "reddit.com",
    ]
    .iter()
    .any(|domain| host == *domain || host.strip_suffix(domain).is_some_and(|s| s.ends_with('.')))
}

pub(super) fn source_url(text: &str) -> bool {
    address(text).is_some_and(|url| supported_source(&url))
}

fn supported_source(url: &url::Url) -> bool {
    let host = url.host_str().unwrap_or_default();
    if matches!(host, "t.me" | "telegram.me")
        || host.ends_with(".t.me")
        || host.ends_with(".telegram.me")
    {
        return false;
    }
    matches!(
        host,
        "twitch.tv"
            | "www.twitch.tv"
            | "m.twitch.tv"
            | "clips.twitch.tv"
            | "kick.com"
            | "www.kick.com"
            | "youtube.com"
            | "www.youtube.com"
            | "m.youtube.com"
            | "music.youtube.com"
            | "youtube-nocookie.com"
            | "www.youtube-nocookie.com"
            | "youtu.be"
            | "www.youtu.be"
    ) || video_host(host)
        || crate::cinema::import::supported(std::path::Path::new(url.path()))
}

pub(super) fn target(text: &str) -> Option<Target> {
    let url = address(text)?;
    let host = url.host_str()?;
    let path = url.path().trim_matches('/');
    let normalized = url.as_str();
    if path.is_empty() {
        return None;
    }
    if crate::channel_filter::blocked(normalized) {
        return Some(Target::Unavailable);
    }
    match host {
        "twitch.tv" | "www.twitch.tv" | "m.twitch.tv" | "clips.twitch.tv" | "kick.com"
        | "www.kick.com" => {
            if let Some(id) = video::vod_id(normalized) {
                return Some(Target::Recording(id));
            }
            if let Some(slug) = crate::twitch::parse_clip_slug(normalized) {
                return Some(Target::Clip(slug));
            }
            if host == "clips.twitch.tv"
                || path.contains('/')
                || matches!(
                    path.to_lowercase().as_str(),
                    "videos"
                        | "video"
                        | "clip"
                        | "clips"
                        | "directory"
                        | "settings"
                        | "login"
                        | "signup"
                        | "downloads"
                        | "search"
                        | "subscriptions"
                        | "browse"
                        | "categories"
                        | "inventory"
                        | "following"
                        | "wallet"
                )
                || url.query_pairs().any(|(name, _)| name == "clip")
            {
                return None;
            }
            let login = live_options::channel(normalized, 0).ok()?;
            if host.ends_with("twitch.tv") && !login.eq_ignore_ascii_case(path) {
                return None;
            }
            Some(Target::Channel(login))
        }
        "youtube.com"
        | "www.youtube.com"
        | "m.youtube.com"
        | "music.youtube.com"
        | "youtube-nocookie.com"
        | "www.youtube-nocookie.com"
        | "youtu.be"
        | "www.youtu.be" => {
            if cfg!(fc_creator) {
                return None;
            }
            if let Some(id) = crate::yt_preview::video_id(normalized) {
                return Some(Target::Video(format!(
                    "https://www.youtube.com/watch?v={id}"
                )));
            }
            crate::youtube_live::parse_login(normalized).map(Target::Channel)
        }
        _ if supported_source(&url) => {
            #[cfg(fc_creator)]
            crate::extra::web_import::extractor(normalized).ok()?;
            Some(Target::Video(normalized.to_owned()))
        }
        _ => None,
    }
}

pub(super) const LINK_HINT: &str = "Вставь ссылку на видео YouTube, клип, запись или канал";
pub(super) const CLIP_PANEL: &str = "show_clip_import_url";
pub(super) const RECORDING_PANEL: &str = "show_recording_import_url";

pub(super) struct PendingClip {
    slug: String,
    link: String,
    recordings: bool,
}

pub(super) fn link_placeholder(ui: &Ui, action: &str) -> &'static str {
    let room = ui.available_width() - w::button_width(ui, action) - ui.spacing().item_spacing.x - 24.;
    for hint in [LINK_HINT, "Видео YouTube, клип или канал", "Ссылка на видео или канал"] {
        let label = ui.painter().layout_no_wrap(crate::t(hint).into(), w::f(w::T_TEXT), egui::Color32::WHITE);
        if label.size().x <= room { return hint; }
    }
    "Ссылка"
}

impl App {
    fn remember_clip_link(&mut self, slug: &str) {
        let recordings = self.tab == 2;
        // The Video tab keeps its own input, including direct links and retries.
        self.pending_clip_link = (self.tab != VIDEO_TAB).then(|| PendingClip {
            slug: slug.to_owned(),
            link: if recordings { self.vod_url.clone() } else { self.clip_link.clone() },
            recordings,
        });
    }

    // Busy and ClipAdded are shared by several workers. Only a committed clip
    // with the requested slug may consume the original, still unchanged field.
    pub(super) fn finish_clip_link(&mut self) {
        let Some(pending) = self.pending_clip_link.take() else { return };
        let (link, target, panel) = if pending.recordings {
            (&mut self.vod_url, &mut self.vod_target, RECORDING_PANEL)
        } else {
            (&mut self.clip_link, &mut self.clip_target, CLIP_PANEL)
        };
        if *link == pending.link
            && self.store.lock().unwrap().clips.iter().any(|c| c.slug == pending.slug)
        {
            link.clear();
            *target = None;
            self.editor.ctx().data_mut(|d| d.insert_temp(Id::unique(panel), false));
        }
    }

    // True means the caller can clear its input immediately.
    pub(super) fn submit_target(
        &mut self,
        ctx: &egui::Context,
        target: Target,
        library: bool,
    ) -> bool {
        if self.eng.is_busy() && matches!(target, Target::Clip(_)) {
            self.say_hint(crate::t(
                "Дождись завершения текущей задачи или останови её.",
            ));
            return false;
        }
        match target {
            Target::Unavailable => {
                self.say_err(crate::channel_filter::message());
                return false;
            }
            Target::Clip(slug) => {
                let existing = self.store.lock().unwrap().clips.iter().find(|c| c.slug == slug).cloned();
                if let Some(clip) = existing.as_ref().filter(|c| self.editor.editor_path(c).is_some()) {
                    self.go_tab(0, self.now());
                    self.reveal_existing_clip(clip);
                    self.say_hint(crate::t("Этот клип уже в списке."));
                    return true;
                }
                if !self.video_tools.available() {
                    if self.video_tools.missing() {
                        self.video_tools_hint(if existing.is_some() {
                            crate::t("Файл клипа не найден. Для восстановления нужен FFmpeg.")
                        } else {
                            crate::t("Чтобы скачать клип, нужен FFmpeg. Ссылка останется в поле.")
                        });
                    } else {
                        self.say_hint(crate::t("Проверяю FFmpeg…"));
                    }
                    return false;
                }
                if let Some(clip) = existing {
                    self.open_editor(Some(clip), self.now());
                    return false;
                }
                self.remember_clip_link(&slug);
                self.go_tab(0, self.now());
                self.eng.add_twitch_clip(slug);
                if !library || self.lists[0].kind != ALL {
                    self.lists[0].kind = ORIGINAL;
                }
                self.lists[0].search.clear();
                self.say(crate::t("Скачиваю клип в «Исходные»…"));
                return false;
            }
            Target::Recording(id) => self.start_vod(id),
            Target::Channel(login) => self.add_streamer(login),
            Target::Video(link) => {
                self.cinema.visible = false;
                self.youtube.clear();
                self.video.set_input(link);
                self.go_tab(VIDEO_TAB, self.now());
                self.submit_video(ctx);
            }
        }
        true
    }

    pub(super) fn clip_link_field(&mut self, ui: &mut Ui, p: &Pal, library: bool) {
        let mut add = false;
        let mut clear = false;
        let has_text = !self.clip_link.is_empty();
        let kind = self.clip_target.as_ref();
        let title = kind.map_or("Открыть", Target::label);
        let hint = kind.map_or(crate::t(LINK_HINT), Target::hint);
        let placeholder = link_placeholder(ui, title);
        let r = w::input_row(ui, p, &mut self.clip_link, placeholder, |ui| {
            if kind.is_some() {
                add = w::button(ui, p, title, Kind::Accent)
                    .on_hover_text(hint)
                    .clicked();
            } else {
                ui.add_enabled_ui(false, |ui| {
                    w::destination_button(ui, p, title, "По ссылке", Kind::Accent, false)
                        .on_disabled_hover_text(hint);
                });
            }
            if has_text {
                clear = w::clear_button(ui, p, crate::t("Очистить ссылку")).clicked();
            }
        });
        if clear {
            self.clip_link.clear();
            self.focus_clip_link = true;
        }
        if r.changed() || clear {
            self.clip_target = target(&self.clip_link);
            ui.ctx().request_repaint();
        }
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if std::mem::take(&mut self.focus_clip_link) {
            r.request_focus();
        }
        if (add || enter) && !clear {
            if let Some(selected) = self.clip_target.clone() {
                if self.submit_target(ui.ctx(), selected, library) {
                    self.clip_link.clear();
                    self.clip_target = None;
                }
            } else {
                self.focus_clip_link = true;
            }
        }
        if !self.clip_link.trim().is_empty() && self.clip_target.is_none() {
            ui.label(
                egui::RichText::new(crate::t(
                    "Не распознал ссылку. Проверь адрес видео, клипа, записи или канала.",
                ))
                .font(w::f(w::T_HINT))
                .color(p.danger),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clip_link_checks_tools_before_download_and_distinguishes_local_and_missing_copies() {
        isolated_app(|mut app, ctx| {
            let link = "https://clips.twitch.tv/FunnySlug-abc123";
            let slug = "FunnySlug-abc123";
            app.go_tab(2, 1.);
            app.vod_url = link.into();
            app.vod_target = target(link);
            app.lists[0].search = "round".into();
            app.lists[0].kind = DRAFT;
            app.video_tools = Default::default();
            assert!(!app.submit_target(&ctx, target(link).unwrap(), false));
            assert_eq!(app.status, crate::t("Проверяю FFmpeg…"));
            app.video_tools = video_tools::VideoTools::missing_for_test();
            assert!(!app.submit_target(&ctx, target(link).unwrap(), false));
            assert!(matches!(app.toast.as_ref().and_then(|t| t.action.as_ref()), Some(ToastAction::VideoTools)));
            assert_eq!((app.tab, app.lists[0].kind, app.lists[0].search.as_str()), (2, DRAFT, "round"));
            assert_eq!(app.vod_url, link);
            assert_eq!(app.vod_target, target(link));
            assert!(!app.eng.is_busy() && app.pending_clip_link.is_none());

            let path = store::app_dir().join("downloaded.mp4");
            app.store.lock().unwrap().clips.push(Clip {
                id: "local".into(), slug: slug.into(), source: "Клип зрителей".into(),
                title: "Турнир".into(),
                src: path.to_string_lossy().into_owned(), ..Default::default()
            });
            assert!(!app.submit_target(&ctx, target(link).unwrap(), false));
            assert_eq!(app.status, crate::t("Файл клипа не найден. Для восстановления нужен FFmpeg."));
            assert!(app.restore.is_none() && !app.eng.is_busy());
            std::fs::create_dir_all(store::app_dir()).unwrap();
            std::fs::write(&path, b"local fixture").unwrap();
            assert!(app.submit_target(&ctx, target(link).unwrap(), false));
            assert_eq!(app.status, crate::t("Этот клип уже в списке."));
            assert!(app.lists[0].sel.contains("local") && !app.eng.is_busy());
            assert!(app.lists[0].search.is_empty() && app.lists[0].reveal.is_some());
            app.lists[0].search = "турнир".into();
            assert!(app.submit_target(&ctx, target(link).unwrap(), true));
            assert_eq!(app.lists[0].search, "турнир");
            assert!(app.visible(0).iter().any(|c| c.id == "local"));
        });
    }

    #[test]
    fn clip_completion_only_consumes_the_unchanged_submitted_field_after_publication() {
        isolated_app(|mut app, _| {
            let link = "https://clips.twitch.tv/FunnySlug-abc123";
            let next = "https://twitch.tv/another_channel";
            let slug = "FunnySlug-abc123";
            app.go_tab(0, 1.);
            app.clip_link = link.into();
            app.clip_target = target(link);
            app.remember_clip_link(slug);
            app.finish_clip_link();
            assert_eq!(app.clip_link, link, "failed download stays editable");
            app.remember_clip_link(slug);
            app.clip_link = next.into();
            app.clip_target = target(next);
            app.store.lock().unwrap().clips.push(Clip { slug: slug.into(), ..Default::default() });
            app.finish_clip_link();
            assert_eq!(app.clip_link, next);
            assert_eq!(app.clip_target, target(next));

            app.go_tab(2, 2.);
            app.vod_url = link.into();
            app.vod_target = target(link);
            app.remember_clip_link(slug);
            app.go_tab(VIDEO_TAB, 3.);
            app.finish_clip_link();
            assert!(app.vod_url.is_empty() && app.vod_target.is_none());
            assert_eq!(app.tab, VIDEO_TAB);
            assert_eq!(app.clip_link, next);
        });
    }

    #[test]
    fn blocklist_recognizes_links_without_routing_them_as_downloads() {
        for input in ["https://twitch.tv/WHYLOLLYCRY", "https://twitch.tv/Enzzai/clip/SomeClip",
            "https://kick.com/ENZZAI/videos/01a2600e-d310-7dbf-9d68-746188d71edb",
            "youtube.com/@Whylollycry/live", "https://kick.com/en%7Azai"] {
            assert_eq!(target(input), Some(Target::Unavailable), "{input}");
        }
        assert_eq!(target("https://clips.twitch.tv/whylollycry"), Some(Target::Clip("whylollycry".into())));
        assert_eq!(target("https://www.twitch.tv/enzzai2"), Some(Target::Channel("enzzai2".into())));
    }

    #[test]
    fn alternate_video_domains_match_the_video_tab() {
        for url in [
            "https://vk.ru/video-99_88",
            "https://m.odnoklassniki.ru/video/1234",
            "https://b23.tv/abcdef",
            "https://rutube.ru/video/777/",
            "https://vimeo.com/501234",
        ] {
            assert!(source_url(url));
            assert_eq!(target(url), Some(Target::Video(url.into())));
        }
        assert_eq!(target("https://t.me/channel/clip.mp4"), None);
        assert_eq!(target("https://example.com/vk.ru/video-99_88"), None);
    }

    #[test]
    fn one_link_input_disambiguates_clips_recordings_and_channels() {
        for (link, result) in [
            (
                "clips.twitch.tv/MyClipName",
                Target::Clip("MyClipName".into()),
            ),
            (
                "https://www.twitch.tv/streamer/clip/MyClipName?foo=1",
                Target::Clip("MyClipName".into()),
            ),
            (
                "kick.com/artist/clips/clip_0123456789",
                Target::Clip("kick:clip_0123456789".into()),
            ),
            (
                "kick.com/artist?clip=clip_0123456789",
                Target::Clip("kick:clip_0123456789".into()),
            ),
            (
                "https://twitch.tv/videos/123456?t=2m",
                Target::Recording("123456".into()),
            ),
            ("twitch.tv/artist", Target::Channel("artist".into())),
            (
                "https://kick.com/artist/",
                Target::Channel("artist@kick".into()),
            ),
            (
                "vkvideo.ru/video-99_8",
                Target::Video("https://vkvideo.ru/video-99_8".into()),
            ),
        ] {
            assert_eq!(target(link), Some(result), "{link}");
        }
        assert!(matches!(
            target("kick.com/artist/videos/12345678-1234-1234-1234-1234567890ab"),
            Some(Target::Recording(_))
        ));
    }

    #[cfg(not(fc_creator))]
    #[test]
    fn one_link_input_never_treats_a_youtube_video_as_a_subscription() {
        for link in [
            "youtu.be/DemoTest_01",
            "youtube.com/live/DemoTest_01",
            "https://youtube.com/shorts/DemoTest_01",
            "youtube.com/watch?v=DemoTest_01&t=4",
        ] {
            assert_eq!(
                target(link),
                Some(Target::Video(
                    "https://www.youtube.com/watch?v=DemoTest_01".into()
                )),
                "{link}"
            );
        }
        assert_eq!(
            target("youtube.com/@Example"),
            Some(Target::Channel("yt:@Example".into()))
        );
        assert!(matches!(
            target("https://example.org/a.mp4?x=3"),
            Some(Target::Video(_))
        ));
    }

    #[test]
    fn one_link_input_never_classifies_an_unrelated_paste_as_a_clip_or_a_channel() {
        for link in [
            "abcde123",
            "C:\\Videos\\local.mp4",
            "https://youtube.com/watch?v=bad",
            "clips.twitch.tv/embed",
            "twitch.tv/videos",
            "twitch.tv/videos/12",
            "twitch.tv/a-b",
            "kick.com/a/videos/no",
            "twitch.tv/streamer?clip=bad",
            "https://twitch.tv@example.com/user",
            "https://other.invalid/twitch.tv/videos/123456",
            "https://twitch.tv.invalid/artist",
            "https://kick.com.invalid/abc",
            "ftp://twitch.tv/user",
            "http://localhost:5000/a.mp4",
            "not a link",
            "file:///test.mp4",
            "t.me/a/1",
        ] {
            assert_eq!(target(link), None, "{link}");
        }
    }
}
