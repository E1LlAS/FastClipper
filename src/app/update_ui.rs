use super::{reveal, w, App, Event, Kind, Pal, Ui};
use crate::update;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum UpdateState {
    Idle,
    StartupCheck,
    ManualCheck,
    Installing,
    Installed,
    Failed,
}

#[derive(Debug, PartialEq)]
enum Action {
    Check,
    Checking,
    Install,
    Downloading,
    Restart,
    Browser,
}

impl UpdateState {
    fn action(self, release: Option<&update::Release>, direct: bool) -> Action {
        match self {
            Self::StartupCheck | Self::ManualCheck => Action::Checking,
            Self::Installing => Action::Downloading,
            Self::Installed => Action::Restart,
            Self::Idle | Self::Failed => match release {
                None => Action::Check,
                Some(rel)
                    if self == Self::Idle
                        && direct
                        && !rel.url.is_empty()
                        && rel.sha256.len() == 64 =>
                {
                    Action::Install
                }
                Some(_) => Action::Browser,
            },
        }
    }
}

impl App {
    pub(super) fn check_for_update(&mut self, manual: bool) {
        self.update_state = if manual {
            UpdateState::ManualCheck
        } else {
            UpdateState::StartupCheck
        };
        let tx = self.eng.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Event::Update(update::check()));
        });
    }

    pub(super) fn update_action(&mut self, ui: &mut Ui, p: &Pal, width: f32) {
        let direct = self.cfg(|c| c.direct_update);
        let release = self.update.as_ref();
        let version = release.map_or("", |r| r.version.as_str());
        match self.update_state.action(release, direct) {
            Action::Check => {
                if w::button(ui, p, "Проверить обновления", Kind::Soft).clicked()
                {
                    self.check_for_update(true);
                }
            }
            Action::Checking => {
                w::label(ui, p, "Проверяю обновления…", w::T_HINT, true);
            }
            Action::Install => {
                if w::button_sized(
                    ui,
                    p,
                    &format!("Обновить до {version}"),
                    Kind::Accent,
                    width,
                )
                .on_hover_text("Скачать и установить обновление. Настройки и клипы сохранятся.")
                .clicked()
                {
                    let Some(rel) = release.cloned() else { return };
                    self.update_state = UpdateState::Installing;
                    self.say(format!("Скачиваю версию {}…", rel.version));
                    let tx = self.eng.tx.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(Event::Updated(update::install(&rel, |_| {})));
                    });
                }
            }
            Action::Downloading => {
                w::label(
                    ui,
                    p,
                    &format!("Скачиваю версию {version}…"),
                    w::T_HINT,
                    true,
                );
            }
            Action::Restart => {
                if w::button_sized(ui, p, "Перезапустить", Kind::Accent, width)
                    .on_hover_text("Остановить запись и открыть новую версию")
                    .clicked()
                {
                    self.eng.stop_all();
                    self.editor.leave();
                    self.store.lock().unwrap().save();
                    std::thread::sleep(std::time::Duration::from_millis(1500));
                    update::restart();
                }
            }
            Action::Browser => {
                if w::button_sized(
                    ui,
                    p,
                    &format!("Скачать {version} с GitHub"),
                    Kind::Accent,
                    width,
                )
                .on_hover_text("Открыть страницу релиза и папку с программой")
                .clicked()
                {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(format!(
                        "https://github.com/{}/releases/latest",
                        update::REPO
                    )));
                    if let Ok(me) = std::env::current_exe() {
                        reveal(&me.to_string_lossy());
                    }
                    self.say_hint(format!("Скачай версию {version}, закрой программу и замени старый файл. Настройки и клипы останутся."));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_offer_install_after_check_and_restart_after_install() {
        let mut rel = update::Release {
            version: "0.9.0.2".into(),
            url: "https://github.com/E1LlAS/FastClipper/releases/download/v0.9.0.2/FastClipper.exe"
                .into(),
            size: 100,
            sha256: "a".repeat(64),
        };
        use UpdateState::*;
        assert_eq!(Idle.action(None, true), Action::Check);
        for state in [StartupCheck, ManualCheck] {
            assert_eq!(state.action(None, true), Action::Checking);
        }
        let found = Some(&rel);
        assert_eq!(Idle.action(found, true), Action::Install);
        assert_eq!(Idle.action(found, false), Action::Browser);
        assert_eq!(Failed.action(found, true), Action::Browser);
        for direct in [true, false] {
            assert_eq!(Installing.action(found, direct), Action::Downloading);
            assert_eq!(Installed.action(found, direct), Action::Restart);
        }
        rel.sha256.clear();
        assert_eq!(Idle.action(Some(&rel), true), Action::Browser);
    }
}
