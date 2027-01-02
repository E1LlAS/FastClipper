//! First run uses the same pinned packages, cancellation and verification as
//! Settings. The initial local probe never starts a download.
use super::*;
use crate::review::install as pack;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Need {
    Video { editor_ready: bool },
    Links,
    Both { editor_ready: bool },
}

impl Need {
    fn missing(editor_ready: bool, companions: bool, links: bool) -> Option<Self> {
        match (editor_ready && companions, links) {
            (true, true) => None,
            (false, true) => Some(Self::Video { editor_ready }),
            (true, false) => Some(Self::Links),
            (false, false) => Some(Self::Both { editor_ready }),
        }
    }

    fn packages(self) -> &'static [&'static str] {
        match self {
            Self::Video { .. } => &[pack::VIDEO],
            Self::Links => &[pack::LINKS],
            Self::Both { .. } => &[pack::VIDEO, pack::LINKS],
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Video { .. } => "Скачать и начать · 120 МБ",
            Self::Links => "Скачать и начать · 24 МБ",
            Self::Both { .. } => "Скачать и начать · до 144 МБ",
        }
    }

    fn explanation(self) -> (&'static str, &'static str) {
        match self {
            Self::Video { .. } => ("Для работы с видео", "FFmpeg, FFprobe, FFplay"),
            Self::Links => ("Для работы со ссылками", "yt-dlp"),
            Self::Both { .. } => ("Для видео и ссылок", "FFmpeg, FFprobe, FFplay, yt-dlp"),
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Both { editor_ready: true } => "FFmpeg уже доступен для монтажа. Можно установить полный комплект для видео и добавить импорт по ссылке.",
            Self::Video { editor_ready: true } => "FFmpeg уже доступен для монтажа. Можно установить полный комплект для видео.",
            Self::Both { editor_ready: false } => "Для монтажа, экспорта и загрузки по ссылке нужны дополнительные программы. Их можно установить сейчас или позже в настройках.",
            Self::Video { editor_ready: false } => "Для открытия и экспорта видео нужен FFmpeg. Его можно установить сейчас или позже в настройках.",
            Self::Links => "Скачаем программу для импорта по ссылке. Монтаж уже доступен.",
        }
    }
}

#[derive(Default)]
pub(super) enum Setup {
    #[default]
    Initial,
    Checking(mpsc::Receiver<Option<Need>>),
    Ready,
    Offer(Need),
    Installing(Need),
    Retry(Need),
    Finished,
}

impl Setup {
    fn probe(&mut self, ctx: &egui::Context) {
        if matches!(self, Self::Initial) {
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            *self = Self::Checking(rx);
            std::thread::spawn(move || {
                let ready = ff::ffmpeg().is_some();
                let companions = ready && ff::ffprobe().is_some() && ff::ffplay().is_some();
                let _ = tx.send(Need::missing(ready, companions, crate::extra::ytdlp_path().is_file()));
                ctx.request_repaint();
            });
        }
        if let Self::Checking(rx) = self {
            match rx.try_recv() {
                Ok(None) => *self = Self::Ready,
                Ok(Some(need)) => *self = Self::Offer(need),
                Err(mpsc::TryRecvError::Disconnected) => *self = Self::Retry(Need::Both { editor_ready: false }),
                Err(mpsc::TryRecvError::Empty) => (),
            }
        }
    }

    pub(super) fn settle(&mut self, success: bool) {
        // Unrelated component jobs cannot complete this dialog.
        if let Self::Installing(need) = *self {
            *self = if success {
                Self::Finished
            } else {
                Self::Retry(need)
            };
        }
    }

    fn take_success(&mut self) -> bool {
        if matches!(self, Self::Finished) {
            *self = Self::Ready;
            return true;
        }
        false
    }
}

impl Panel {
    pub(in crate::app) fn setup_info(&mut self, ui: &mut Ui, p: &Pal, advanced: bool) {
        self.welcome.probe(ui.ctx());
        match self.welcome {
            Setup::Offer(need) | Setup::Retry(need) => {
                let (title, programs) = need.explanation();
                if matches!(self.welcome, Setup::Retry(_)) {
                    self.download_result(ui, p);
                }
                if advanced {
                    ui.horizontal_wrapped(|ui| {
                        w::label(ui, p, crate::t(title), w::T_TEXT, false);
                        w::label(ui, p, programs, w::T_HINT, true);
                    });
                } else {
                    w::wrap(ui, p, crate::t(need.description()), w::T_TEXT, true);
                }
            }
            Setup::Initial | Setup::Checking(_) => {
                w::label(
                    ui,
                    p,
                    crate::t("Проверяю программы для видео…"),
                    w::T_HINT,
                    true,
                );
            }
            _ => (),
        }
    }

    pub(in crate::app) fn setup_actions(&mut self, ui: &mut Ui, p: &Pal, enter: bool) -> bool {
        if self.welcome.take_success() {
            return true;
        }
        match self.welcome {
            Setup::Ready => w::button_sized(ui, p, "Начать", Kind::Accent, 140.).clicked() || enter,
            Setup::Offer(need) | Setup::Retry(need) => {
                let title = if matches!(self.welcome, Setup::Retry(_)) {
                    "Повторить"
                } else {
                    need.label()
                };
                let start = ui
                    .add_enabled_ui(!self.tasks(), |ui| {
                        w::button_sized(ui, p, title, Kind::Accent, 124.)
                    })
                    .inner;
                if start.clicked() {
                    self.fetch(ui.ctx(), need.packages());
                    if self.downloading() {
                        self.welcome = Setup::Installing(need);
                    }
                    return false;
                }
                w::setup_link(ui, p, "Продолжить без загрузки")
                    .on_hover_text(match need {
                        Need::Links => crate::t("Импорт по ссылке можно включить позже в разделе «Настройки → Программа»."),
                        Need::Video { editor_ready: true } | Need::Both { editor_ready: true } =>
                            crate::t("Монтаж уже доступен. Остальные программы можно установить позже в разделе «Настройки → Программа»."),
                        _ => crate::t("Монтаж станет доступен после установки FFmpeg в разделе «Настройки → Программа»."),
                    })
                    .clicked()
            }
            Setup::Installing(_) => {
                // video_tools_tick alone consumes the worker response so a
                // completed install always refreshes editor capabilities.
                if let Some((progress, _, _)) = &self.job {
                    if w::button(ui, p, "Остановить", Kind::Soft).clicked() {
                        progress.stop.store(true, Relaxed);
                    }
                    ui.spinner();
                    let label = if progress.stop.load(Relaxed) {
                        crate::t("Останавливаю…").to_owned()
                    } else {
                        progress
                            .current
                            .lock()
                            .ok()
                            .map(|t| t.clone())
                            .unwrap_or_default()
                    };
                    ui.add(egui::Label::new(&label).truncate())
                        .on_hover_text(label);
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(150));
                }
                false
            }
            _ => {
                ui.spinner();
                w::setup_link(ui, p, "Продолжить без загрузки").clicked()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn welcome_does_not_download_on_render_or_text_entry() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let p = w::palette("dark");
        w::apply_style(&ctx, &p);
        for state in [Setup::Offer(Need::Both { editor_ready: false }), Setup::Retry(Need::Links)] {
            let mut panel = Panel {
                welcome: state,
                ..Panel::default()
            };
            ctx.run_ui(Default::default(), |ui| {
                panel.setup_info(ui, &p, false);
                assert!(!panel.setup_actions(ui, &p, true));
            })
            .textures_delta
            .clear();
            assert!(!panel.tasks());
        }
    }

    #[test]
    #[ignore = "Downloads pinned video tools only in an empty FC_TEST_PACKAGES profile"]
    fn first_click_downloads_only_video_tools_and_finishes_after_verification() {
        let base = PathBuf::from(std::env::var_os("FC_TEST_PACKAGES").unwrap());
        assert!(base.is_absolute() && base.join("synthetic-only.flag").is_file());
        assert_eq!(store::app_dir(), base.join("profile"));
        assert!(store::tools_dir().starts_with(&base));
        assert!(ff::ffmpeg().is_none() && !crate::extra::ytdlp_path().is_file());
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let p = w::palette("dark");
        w::apply_style(&ctx, &p);
        let mut panel = Panel::default();
        let draw = |panel: &mut Panel, events| {
            let mut done = false;
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(580., 240.),
                    )),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    panel.setup_info(ui, &p, false);
                    ui.horizontal(|ui| {
                        done |= panel.setup_actions(ui, &p, false);
                    });
                },
            )
            .textures_delta
            .clear();
            done
        };
        let start = std::time::Instant::now();
        while !matches!(panel.welcome, Setup::Offer(Need::Both { editor_ready: false })) {
            assert!(!draw(&mut panel, vec![]));
            assert!(start.elapsed().as_secs() < 30);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!panel.tasks());
        let pos = w::test_button_rect(&ctx, Need::Both { editor_ready: false }.label())
            .unwrap()
            .center();
        assert!(!draw(&mut panel, vec![egui::Event::PointerMoved(pos)]));
        for pressed in [true, false] {
            assert!(!draw(
                &mut panel,
                vec![egui::Event::PointerButton {
                    pos,
                    pressed,
                    button: egui::PointerButton::Primary,
                    modifiers: Default::default(),
                }]
            ));
        }
        assert!(matches!(panel.welcome, Setup::Installing(_)));
        let progress = panel.job.as_ref().unwrap().0.clone();
        while panel.tasks() {
            if start.elapsed().as_secs() > 900 {
                progress.stop.store(true, Relaxed);
                panic!("Install timed out");
            }
            panel.poll_tools();
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        assert_eq!(
            progress.failed.load(Relaxed),
            0,
            "{:?}",
            panel.rows.iter().map(|r| &r.status).collect::<Vec<_>>()
        );
        assert!(draw(&mut panel, vec![]));
        assert!(!draw(&mut panel, vec![]));
        assert_eq!(progress.count.load(Relaxed), 0);
        assert_eq!(progress.copied.load(Relaxed), 4);
        for file in [
            ff::ffmpeg().unwrap(),
            ff::ffprobe().unwrap(),
            ff::ffplay().unwrap(),
            crate::extra::ytdlp_path(),
        ] {
            assert!(file.is_file() && file.starts_with(&base));
        }
        let mut again = Panel::default();
        while !matches!(again.welcome, Setup::Ready) {
            assert!(!draw(&mut again, vec![]));
            assert!(start.elapsed().as_secs() < 930);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(!again.tasks());
    }
    #[test]
    fn welcome_selects_only_missing_program_groups() {
        assert_eq!(Need::missing(true, true, true), None);
        assert_eq!(
            Need::missing(true, true, false).unwrap().packages(),
            &[pack::LINKS]
        );
        assert_eq!(
            Need::missing(false, false, true).unwrap().packages(),
            &[pack::VIDEO]
        );
        assert_eq!(
            Need::missing(false, false, false).unwrap().packages(),
            &[pack::VIDEO, pack::LINKS]
        );
    }

    #[test]
    fn welcome_keeps_editing_available_when_only_companions_are_missing() {
        for links in [true, false] {
            let partial = Need::missing(true, false, links).unwrap();
            let missing = Need::missing(false, false, links).unwrap();
            assert_eq!(partial.packages(), missing.packages());
            assert_eq!(partial.label(), missing.label());
            assert!(partial.description().contains("уже доступен для монтажа"));
            assert_ne!(partial.description(), missing.description());
        }
    }

    #[test]
    fn welcome_only_finishes_once_after_own_successful_install() {
        let mut state = Setup::Offer(Need::Links);
        state.settle(true);
        assert!(!state.take_success());
        state = Setup::Installing(Need::Links);
        state.settle(false);
        assert!(matches!(state, Setup::Retry(Need::Links)));
        assert!(!state.take_success());
        state = Setup::Installing(Need::Links);
        state.settle(true);
        assert!(state.take_success());
        assert!(!state.take_success());
        assert!(matches!(state, Setup::Ready));
    }

    #[test]
    fn welcome_cancelled_job_keeps_the_user_in_control() {
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(Progress::default());
        progress.stop.store(true, Relaxed);
        let mut panel = Panel {
            job: Some((progress, rx, true)),
            download_report: true,
            welcome: Setup::Installing(Need::Video { editor_ready: false }),
            ..Panel::default()
        };
        tx.send(Vec::new()).unwrap();
        assert!(panel.poll_tools());
        assert!(matches!(panel.welcome, Setup::Retry(Need::Video { editor_ready: false })));
    }
}
