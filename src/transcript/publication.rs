//! A rendered clip and the catalogue transaction have separate lifetimes.
//! Keep the exact same ID and verified outputs when retrying registration.
use super::{Clip, Engine, Pal, store, w};
use std::io;

pub(super) enum Outcome {
    Added(Clip),
    Pending(Retry),
}

#[derive(Clone)]
pub(super) struct Retry {
    clip: Clip,
    receipt: bool,
    reason: String,
}

impl Retry {
    pub fn new(clip: Clip) -> Self {
        Self {
            clip,
            receipt: false,
            reason: String::new(),
        }
    }

    pub fn register(mut self, engine: &Engine) -> Outcome {
        if !self.clip.intact_outputs() {
            self.reason=crate::t("Файл клипа заменён или недоступен. Верни исходное видео для повторной регистрации.").into();
            return Outcome::Pending(self);
        }
        if !self.receipt {
            self.receipt = self.clip.remember_publication().is_ok();
        }
        let result = {
            let mut store = engine.store.lock().unwrap();
            if let Some(old) = store.clips.iter().find(|c| c.id == self.clip.id) {
                if old.files == self.clip.files && old.src == self.clip.src {
                    return Outcome::Added(old.clone());
                }
                Err(io::Error::from(io::ErrorKind::AlreadyExists))
            } else {
                store
                    .ensure_catalog_removal()
                    .and_then(|_| store.add_clip_checked(self.clip.clone()))
            }
        };
        match result {
            Ok(saved) => {
                engine.notify_clip_added(saved.clone());
                Outcome::Added(saved)
            }
            Err(error) => {
                self.reason = store::disk_hint(&error);
                Outcome::Pending(self)
            }
        }
    }
    pub fn ui(&self, ui: &mut egui::Ui, p: &Pal, enabled: bool) -> bool {
        w::wrap(
            ui,
            p,
            crate::tf!("Видео готово. Библиотека не обновлена. {}", self.reason),
            w::T_TEXT,
            false,
        );
        for path in &self.clip.files {
            ui.add(
                egui::Label::new(egui::RichText::new(path).color(p.text))
                    .selectable(true)
                    .wrap(),
            );
        }
        if !self.receipt {
            w::wrap(
                ui,
                p,
                crate::t("Запись для восстановления тоже недоступна. Скопируй путь перед закрытием."),
                w::T_HINT,
                true,
            );
        }
        w::button_dim(
            ui,
            p,
            "Повторить запись в библиотеку",
            w::Kind::Soft,
            enabled,
            false,
        )
        .on_hover_text(crate::t("Добавить готовое видео без повторной нарезки"))
        .clicked()
            && enabled
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires an empty, isolated FC_PROFILE_DIR and FC_TEST"]
    fn checked_registration_retries_same_video_once() {
        let root =
            std::path::PathBuf::from(std::env::var_os("FC_PROFILE_DIR").expect("isolated profile"));
        assert!(std::env::var_os("FC_TEST").is_some() && root == store::app_dir());
        std::fs::create_dir_all(&root).unwrap();
        let catalog = root.join("clips.json");
        std::fs::create_dir(&catalog).unwrap(); // Existing directory causes atomic replacement to fail.
        let file = root.join("retry-video.mp4");
        std::fs::File::create_new(&file).unwrap();
        let mut clip = Clip {
            id: "abc1234567890123".into(),
            source: "Поиск по тексту".into(),
            src: file.display().to_string(),
            files: vec![file.display().to_string()],
            ..Default::default()
        };
        clip.claim_created_file(&file).unwrap();
        let settings = std::sync::Arc::new(std::sync::Mutex::new(store::Store {
            cfg: Default::default(),
            clips: vec![],
        }));
        let engine = Engine::new(settings.clone(), crossbeam_channel::unbounded().0);
        let Outcome::Pending(retry) = Retry::new(clip).register(&engine) else {
            panic!("false success")
        };
        assert!(settings.lock().unwrap().clips.is_empty());
        assert!(file.exists() && retry.receipt);
        std::fs::remove_dir(catalog.as_path()).unwrap();
        assert!(matches!(retry.clone().register(&engine), Outcome::Added(_)));
        assert!(matches!(retry.register(&engine), Outcome::Added(_)));
        let saved = store::read_json::<Vec<Clip>>(&catalog).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].id, "abc1234567890123");
        assert!(saved[0].intact_outputs());
        std::fs::write(&file, b"different file").unwrap();
        assert!(!saved[0].intact_outputs());
    }
}
