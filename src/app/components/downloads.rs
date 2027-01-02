//! Network installs are deliberate. The old local scanner stays local-only.
//! Never pick an unverified EXE simply because its filename matched a scan.
use super::*;
use crate::review::install as pack;

const VIDEO: &[&str] = &[pack::VIDEO, pack::LINKS];
const ALL: &[&str] = &[pack::VIDEO, pack::LINKS, pack::SPEECH, pack::UPSCALE];
const REPAIR_HINT: &str = "При проверке FastClipper может заново скачать повреждённые копии FFmpeg (120 МБ) и yt-dlp (24 МБ).";

/// A presence check for labels only. The installer checks hashes in its worker
/// even if these files are already on disk. Never run or trust a file here.
#[derive(Clone, Copy)]
pub(super) struct Programs([bool; 4]);

impl Programs {
    fn read(root: &Path) -> Self {
        let list = specs();
        Self(std::array::from_fn(|i| {
            let key = ALL[i];
            if pack::installed(root, key).is_some() {
                return true;
            }
            let mut imported = list
                .iter()
                .filter(|s| pack::package_for(s.name) == Some(key))
                .peekable();
            imported.peek().is_some()
                && imported.all(|s| {
                    let folder = s.target(root);
                    let file = folder.join(s.name);
                    local(&folder)
                        && local(&file)
                        && file.is_file()
                        && (s.name != REAL || REAL_FILES.iter().all(|f| folder.join(f).is_file()))
                })
        }))
    }

    fn hint(self) -> &'static str {
        match self.0 {
            [true, true, true, true] => {
                REPAIR_HINT
            }
            [true, true, false, false] => {
                "Найдены все 4 программы для видео. Дополнительно доступны Whisper CLI для речи и Real-ESRGAN для повышения чёткости."
            }
            [true, true, true, false] => {
                "Для повышения чёткости можно добавить Real-ESRGAN · 46 МБ."
            }
            [true, true, false, true] => {
                "Для распознавания речи можно добавить Whisper CLI · 10 МБ. Модель выбирается в «Нейросетях»."
            }
            [true, false, ..] => {
                "В FastClipper нет yt-dlp · 24 МБ."
            }
            [false, true, ..] => {
                "В FastClipper есть yt-dlp. Комплект FFmpeg, FFprobe и FFplay · 120 МБ."
            }
            _ => {
                "Для FastClipper · FFmpeg, FFprobe, FFplay и yt-dlp до 144 МБ. С Whisper CLI и Real-ESRGAN до 198 МБ."
            }
        }
    }
}

fn packages(root: &Path, selection: &[&str], progress: &Progress, ctx: &egui::Context) -> Vec<Row> {
    let mut rows: Vec<_> = specs()
        .into_iter()
        .filter(|s| pack::package_for(s.name).is_some_and(|k| selection.contains(&k)))
        .map(|s| Row::new(s, root, progress))
        .collect();
    for (i, key) in selection.iter().enumerate() {
        if progress.stop.load(Relaxed) {
            break;
        }
        let mut group: Vec<_> = rows
            .iter_mut()
            .filter(|r| pack::package_for(r.spec.name) == Some(*key))
            .collect();
        if group.is_empty() || group.iter().all(|r| r.installed) {
            continue;
        }
        let label = group[0].spec.label;
        let step = |info: String| {
            if let Ok(mut text) = progress.current.lock() {
                *text = crate::tf!("{} из {} · {label} · {info}", i + 1, selection.len());
            }
            ctx.request_repaint();
        };
        step(crate::t("Подготовка").into());
        let result = if group.iter().any(|r| r.repair) {
            Err(crate::t("Проверь установленную копию в разделе «На компьютере».").to_owned())
        } else {
            pack::install_report(root, key, &progress.stop, &step)
        };
        match result {
            Ok(mut backup) => {
                ff::refresh_path();
                for row in group.into_iter().filter(|r| !r.installed) {
                    row.installed = true;
                    // Report the shared FFmpeg package backup only once.
                    row.status = if let Some(path) = backup.take() {
                        row.repair = true;
                        crate::tf!("Восстановлено · копия в {}", path.display())
                    } else {
                        crate::t("Установлено и проверено").to_owned()
                    };
                    progress.copied.fetch_add(1, Relaxed);
                }
            }
            Err(e) => {
                if !progress.stop.load(Relaxed) {
                    progress.failed.fetch_add(1, Relaxed);
                }
                // One FFmpeg archive covers all three video programs. Show a
                // single actionable diagnostic if that transfer did not finish.
                if let Some(row) = group.iter_mut().find(|r| !r.installed) {
                    row.status = crate::tf!("Не установлено · {e}");
                }
            }
        }
        ctx.request_repaint();
    }
    rows
}
impl Panel {
    pub(super) fn fetch(&mut self, ctx: &egui::Context, selection: &'static [&'static str]) {
        if self.tasks() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(Progress::default());
        progress.copying.store(true, Relaxed);
        if let Ok(mut text) = progress.current.lock() {
            *text = crate::t("Проверяю установленные программы…").to_owned();
        }
        self.job = Some((progress.clone(), rx, true));
        self.download_report = true;
        self.programs = None;
        self.summary.clear();
        self.rows.clear();
        self.models.confirm.clear();
        let ctx = ctx.clone();
        ctx.request_repaint();
        std::thread::spawn(move || {
            let rows = packages(&store::tools_dir(), selection, &progress, &ctx);
            let _ = tx.send(rows);
            ctx.request_repaint();
        });
    }
    pub(in crate::app) fn downloading(&self) -> bool {
        self.download_report && self.job.is_some()
    }
    pub(in crate::app) fn download_result(&self, ui: &mut Ui, p: &Pal) {
        if !self.download_report || self.job.is_some() || self.summary.is_empty() {
            return;
        }
        w::wrap(ui, p, &self.summary, w::T_HINT, true);
        for row in self
            .rows
            .iter()
            .filter(|r| r.repair || (!r.installed && r.status != crate::t("Не найдено")))
        {
            w::wrap(
                ui,
                p,
                format!("{} · {}", row.spec.label, row.status),
                w::T_HINT,
                false,
            );
        }
    }
    pub(in crate::app) fn basic_button(&mut self, ui: &mut Ui, p: &Pal, only_editor: bool) -> bool {
        if self.tasks() {
            return false;
        }
        let title = if only_editor {
            "Скачать FFmpeg · 120 МБ"
        } else {
            "Скачать для видео"
        };
        let clicked = w::button(ui, p, title, Kind::Accent).clicked();
        if clicked {
            self.fetch(ui.ctx(), if only_editor { &[pack::VIDEO] } else { VIDEO });
        }
        clicked
    }
    pub(in crate::app) fn basic_progress(&mut self, ui: &mut Ui, p: &Pal) -> bool {
        self.progress_ui(ui, p, true)
    }
    pub(super) fn quick_choices(&mut self, ui: &mut Ui, p: &Pal) {
        // Cache file metadata across repaints. Installing and rescanning invalidate it immediately.
        let mut found = match self.programs {
            Some((when, status)) if when.elapsed().as_secs() < 2 => status,
            _ => {
                let status = Programs::read(&store::tools_dir());
                self.programs = Some((std::time::Instant::now(), status));
                status
            }
        };
        // An unusable executable can still pass a names-only inventory. Keep
        // the download action referenced by the editor and queue available.
        found.0[0] &= !self.ffmpeg_missing;
        let Programs([video, links, speech, upscale]) = found;
        ui.horizontal_wrapped(|ui| {
            if video && links {
                let label = match (speech, upscale) {
                    (false, false) => "Добавить ещё 2 программы",
                    (true, false) => "Добавить Real-ESRGAN",
                    (false, true) => "Добавить Whisper CLI",
                    (true, true) => "Проверить все 6 программ",
                };
                let kind = if speech && upscale {
                    Kind::Soft
                } else {
                    Kind::Accent
                };
                if w::button(ui, p, label, kind).clicked() {
                    self.fetch(ui.ctx(), ALL);
                }
                if !(speech && upscale)
                    && w::button(ui, p, "Проверить и восстановить", Kind::Soft)
                        .on_hover_text(crate::t(REPAIR_HINT))
                        .clicked()
                {
                    self.fetch(ui.ctx(), VIDEO);
                }
            } else {
                self.basic_button(ui, p, false);
                if !(speech && upscale) && w::button(ui, p, "Все 6 программ", Kind::Soft).clicked()
                {
                    self.fetch(ui.ctx(), ALL);
                }
            }
            if w::setup_link(
                ui,
                p,
                if self.individual {
                    "Свернуть"
                } else {
                    "По отдельности"
                },
            )
            .clicked()
            {
                self.individual = !self.individual;
            }
        });
        w::wrap(ui, p, crate::t(found.hint()), w::T_HINT, true);
        if self.individual {
            ui.horizontal_wrapped(|ui| {
                for (title, pkg) in [
                    (
                        if video {
                            "Проверить FFmpeg"
                        } else {
                            "FFmpeg · 120 МБ"
                        },
                        &[pack::VIDEO] as &'static [&'static str],
                    ),
                    (
                        if links {
                            "Проверить yt-dlp"
                        } else {
                            "yt-dlp · 24 МБ"
                        },
                        &[pack::LINKS],
                    ),
                    (
                        if speech {
                            "Проверить Whisper CLI"
                        } else {
                            "Whisper CLI · 10 МБ"
                        },
                        &[pack::SPEECH],
                    ),
                    (
                        if upscale {
                            "Проверить Real-ESRGAN"
                        } else {
                            "Real-ESRGAN · 46 МБ"
                        },
                        &[pack::UPSCALE],
                    ),
                ] {
                    let button = w::button(ui, p, title, Kind::Soft);
                    let button = if (video && pkg.contains(&pack::VIDEO)) || (links && pkg.contains(&pack::LINKS)) {
                        button.on_hover_text(crate::t(REPAIR_HINT))
                    } else {
                        button
                    };
                    if button.clicked() {
                        self.fetch(ui.ctx(), pkg);
                    }
                }
            });
            w::wrap(
                ui,
                p,
                crate::t(
                    "FFmpeg включает FFprobe и FFplay. Модель речи для Whisper можно выбрать в «Нейросетях».",
                ),
                w::T_HINT,
                true,
            );
        }
        self.download_result(ui, p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Network install using synthetic UI clicks in a fresh FC_TEST_PACKAGES profile only"]
    fn empty_profile_uses_install_buttons_without_a_filesystem_scan() {
        let home = PathBuf::from(std::env::var_os("FC_TEST_PACKAGES").unwrap());
        assert!(home.is_absolute() && home.join("synthetic-only.flag").is_file());
        assert_eq!(store::app_dir(), home.join("profile"));
        assert!(store::tools_dir().starts_with(&home) && store::models_dir().starts_with(&home));
        assert!(ff::ffmpeg().is_none() && !crate::extra::ytdlp_path().is_file());
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let pal = w::palette("dark");
        w::apply_style(&ctx, &pal);
        let mut panel = Panel::default();
        for (label, expected, created) in [
            ("Скачать для видео", 4, 4),
            ("Добавить ещё 2 программы", 6, 2),
            ("Проверить все 6 программ", 6, 0),
        ] {
            let frame = |panel: &mut Panel, events| {
                let mut out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(740., 550.),
                        )),
                        focused: true,
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        panel.show(ui, &pal);
                    },
                );
                out.textures_delta.clear();
            };
            frame(&mut panel, vec![]);
            frame(&mut panel, vec![]);
            assert!(!panel.tasks());
            let pos = w::test_button_rect(&ctx, label).unwrap().center();
            frame(&mut panel, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame(
                    &mut panel,
                    vec![egui::Event::PointerButton {
                        pos,
                        pressed,
                        button: egui::PointerButton::Primary,
                        modifiers: Default::default(),
                    }],
                );
            }
            assert!(panel.downloading());
            let progress = panel.job.as_ref().unwrap().0.clone();
            let start = std::time::Instant::now();
            while panel.tasks() {
                if start.elapsed().as_secs() > 900 {
                    progress.stop.store(true, Relaxed);
                    panic!("Install timed out.");
                }
                panel.poll_tools();
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            assert_eq!(progress.count.load(Relaxed), 0);
            assert_eq!(
                progress.failed.load(Relaxed),
                0,
                "{:?}",
                panel.rows.iter().map(|r| &r.status).collect::<Vec<_>>()
            );
            assert_eq!(progress.copied.load(Relaxed), created);
            assert_eq!(panel.rows.len(), expected);
            assert!(
                panel
                    .rows
                    .iter()
                    .all(|r| r.installed && !r.chosen && r.found.is_empty())
            );
            assert!(
                ff::ffmpeg().unwrap().starts_with(&home)
                    && ff::ffprobe().unwrap().starts_with(&home)
            );
            assert!(
                ff::ffplay().unwrap().starts_with(&home)
                    && crate::extra::ytdlp_path().starts_with(&home)
            );
            assert!(!crate::subs::have_model(crate::subs::WHISPER));
            assert!(!crate::review::EmbeddingSession::installed());
            eprintln!("{label} · {}", panel.summary);
        }
    }

    #[test]
    fn gate31_existing_programs_change_actions_without_hiding_verification() {
        for (found, primary, hidden) in [
            ([false; 4], "Скачать для видео", "Проверить все 6 программ"),
            (
                [true, false, false, false],
                "Скачать для видео",
                "Добавить ещё 2 программы",
            ),
            (
                [true, true, false, false],
                "Добавить ещё 2 программы",
                "Скачать для видео",
            ),
            (
                [true, true, true, false],
                "Добавить Real-ESRGAN",
                "Скачать для видео",
            ),
            (
                [true, true, false, true],
                "Добавить Whisper CLI",
                "Скачать для видео",
            ),
            ([true; 4], "Проверить все 6 программ", "Скачать для видео"),
        ] {
            let ctx = egui::Context::default();
            w::setup_fonts(&ctx);
            let pal = w::palette("dark");
            w::apply_style(&ctx, &pal);
            let mut panel = Panel {
                programs: Some((std::time::Instant::now(), Programs(found))),
                individual: true,
                ..Default::default()
            };
            let mut frame = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(520., 440.),
                    )),
                    ..Default::default()
                },
                |ui| panel.quick_choices(ui, &pal),
            );
            frame.textures_delta.clear();
            let area = w::test_button_rect(&ctx, primary).expect(primary);
            assert!(area.right() <= 520.);
            assert!(w::test_button_rect(&ctx, hidden).is_none());
            assert!(
                w::test_button_rect(
                    &ctx,
                    if found[0] {
                        "Проверить FFmpeg"
                    } else {
                        "FFmpeg · 120 МБ"
                    }
                )
                .is_some()
            );
            assert_eq!(
                w::test_button_rect(&ctx, "Проверить yt-dlp").is_some(),
                found[1]
            );
            assert!(!panel.tasks() && panel.rows.is_empty());
        }
    }

    #[test]
    fn missing_ffmpeg_keeps_the_download_action_even_with_cached_files() {
        let ctx = egui::Context::default();
        w::setup_fonts(&ctx);
        let pal = w::palette("dark");
        w::apply_style(&ctx, &pal);
        for language in [crate::i18n::Language::Ru, crate::i18n::Language::En] {
            crate::i18n::set(language);
            for missing in [true, false] {
                let mut panel = Panel {
                    programs: Some((std::time::Instant::now(), Programs([true, true, false, false]))),
                    ffmpeg_missing: missing,
                    ..Panel::default()
                };
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(520., 320.))),
                    ..Default::default()
                };
                ctx.run_ui(input, |ui| panel.quick_choices(ui, &pal)).textures_delta.clear();
                let label = if missing { "Скачать для видео" } else { "Проверить и восстановить" };
                let button = w::test_button_rect(&ctx, label).expect(label);
                assert!(button.right() <= 520. && button.bottom() <= 320.);
                assert!(!panel.tasks() && panel.rows.is_empty());
                let (_, cached) = panel.programs.expect("cached inventory");
                assert!(cached.0[0]);
            }
        }
        crate::i18n::set(crate::i18n::Language::Ru);
    }

    #[test]
    fn gate31_partial_import_keeps_offer_and_presence_never_authorizes_a_tool() {
        let home = crate::live::SessionDir::new("program-choices").unwrap();
        let root = home.0.join("tools");
        for name in ["ffmpeg", "ffprobe", "ffplay", "yt-dlp"] {
            let target = root.join("imported").join(name);
            fs::create_dir_all(&target).unwrap();
            fs::write(target.join(format!("{name}.exe")), b"not a program").unwrap();
            let Programs([video, links, ..]) = Programs::read(&root);
            assert_eq!(video, matches!(name, "ffplay" | "yt-dlp"));
            assert_eq!(links, name == "yt-dlp");
        }
        // The labels only reflect presence. Installation always makes the full checks.
        assert!(!Row::new(specs()[0], &root, &Progress::default()).installed);
        fs::remove_file(root.join("imported/ffplay/ffplay.exe")).unwrap();
        assert_eq!(Programs::read(&root).0, [false, true, false, false]);
    }

    #[test]
    fn download_offers_four_video_tools_or_all_six_without_speech_weights() {
        for (requested, expected) in [(VIDEO, 4), (ALL, 6)] {
            let offered = specs()
                .into_iter()
                .filter(|s| pack::package_for(s.name).is_some_and(|key| requested.contains(&key)))
                .collect::<Vec<_>>();
            assert_eq!(offered.len(), expected);
            assert!(offered.iter().all(|s| !s.model()));
            assert!(!requested.contains(&pack::BGE) && !requested.contains(&pack::QWEN));
        }
    }
    #[test]
    fn quick_install_never_uses_local_candidates_or_overwrites_a_broken_tool() {
        let dir = crate::live::SessionDir::new("tools-preserve").unwrap();
        let root = dir.0.join("tools");
        let target = root.join("imported/yt-dlp/yt-dlp.exe");
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, b"partial").unwrap();
        let progress = Progress::default();
        let rows = packages(&root, &[pack::LINKS], &progress, &egui::Context::default());
        assert_eq!(rows.len(), 1);
        assert!(rows[0].repair && !rows[0].installed && rows[0].found.is_empty());
        assert_eq!(fs::read(target).unwrap(), b"partial");
        assert_eq!(progress.failed.load(Relaxed), 1);
        assert!(!pack::dir(&root, pack::LINKS).exists());
    }
}
