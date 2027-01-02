use super::*;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Default)]
pub(in crate::app) struct SpeechInstallInfo {
    pub(in crate::app) name: &'static str,
    pub(in crate::app) download: u64,
    pub(in crate::app) disk: u64,
    pub(in crate::app) needs_cli: bool,
    pub(in crate::app) installed: bool,
    pub(in crate::app) busy: bool,
}

#[derive(Default)]
struct Plan {
    info: SpeechInstallInfo,
    items: Vec<Spec>,
}

fn plan(index: usize, model_ready: bool, cli_ready: bool, busy: bool) -> Plan {
    let Some(&(name, file, ..)) = subs::MODELS.get(index) else {
        return Plan::default();
    };
    let needs_cli = name == subs::WHISPER && !cli_ready;
    let mut info = SpeechInstallInfo {
        name,
        needs_cli,
        installed: model_ready && !needs_cli,
        busy,
        ..Default::default()
    };
    let mut items = Vec::new();
    if !info.installed {
        let models = catalog();
        for component in [needs_cli.then_some(SPEECH), (!model_ready).then_some(file)]
            .into_iter()
            .flatten()
        {
            let Some(model) = models.iter().find(|m| m.spec.name == component) else {
                return Plan::default();
            };
            items.push(model.spec);
            info.disk += model.bytes;
            info.download += match component {
                subs::tiny::FILE => 0,
                SPEECH => pack::speech_download_bytes(),
                _ => model.bytes,
            };
        }
    }
    Plan { info, items }
}

fn current_plan(index: usize, busy: bool) -> Plan {
    let Some(&(name, ..)) = subs::MODELS.get(index) else {
        return Plan::default();
    };
    let cli = name == subs::WHISPER && subs::whisper_cli_available();
    plan(index, subs::have_model(name), cli, busy)
}

impl Panel {
    pub(in crate::app) fn speech_install_info(
        &mut self,
        ui: &mut Ui,
        index: usize,
    ) -> SpeechInstallInfo {
        // The CLI lookup also checks PATH. Never repeat it on each animation frame.
        const REFRESH: Duration = Duration::from_secs(2);
        let busy = self.tasks();
        if let Some((cached, at, info)) = self.models.speech_info
            && cached == index
            && info.busy == busy
            && at.elapsed() < REFRESH
        {
            return info;
        }
        let info = current_plan(index, busy).info;
        self.models.speech_info = Some((index, Instant::now(), info));
        ui.ctx().request_repaint_after(REFRESH);
        info
    }

    pub(in crate::app) fn install_speech_choice(&mut self, ui: &mut Ui, index: usize) -> bool {
        if self.tasks() || !store::neural() {
            return false;
        }
        let Some(&(_, file, ..)) = subs::MODELS.get(index) else {
            return false;
        };
        let Plan { info, items } = current_plan(index, false);
        let previous = self
            .models
            .speech_info
            .replace((index, Instant::now(), info));
        ui.ctx().request_repaint();
        // If a file disappeared since the dialog opened, show the revised cost first.
        if items.is_empty()
            || previous.is_some_and(|(choice, _, old)| {
                choice == index && (info.download > old.download || info.disk > old.disk)
            })
        {
            return false;
        }
        let free = crate::twitch::download_space::available_on(&store::models_dir())
            .ok()
            .flatten();
        if !self.models.bundle_fits(free, info.disk) {
            self.models.origin = Some(file);
            return false;
        }
        self.start_models(ui, items, false);
        self.models.origin = Some(file);
        true
    }

    pub(in crate::app) fn speech_install_result(&self, index: usize) -> Option<&str> {
        let file = subs::MODELS.get(index)?.1;
        (!self.tasks() && self.models.origin == Some(file) && !self.models.message.is_empty())
            .then_some(self.models.message.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(plan: &Plan) -> Vec<&'static str> {
        plan.items.iter().map(|spec| spec.name).collect()
    }

    #[test]
    fn speech_choice_tiny_is_offline_and_only_counts_missing_files() {
        let fresh = plan(0, false, false, false);
        assert_eq!(fresh.info.name, subs::tiny::NAME);
        assert_eq!(
            (fresh.info.download, fresh.info.disk),
            (0, subs::tiny::BYTES)
        );
        assert!(!fresh.info.needs_cli && !fresh.info.installed && !fresh.info.busy);
        assert_eq!(names(&fresh), [subs::tiny::FILE]);
        let ready = plan(0, true, false, false);
        assert!(ready.info.installed && ready.items.is_empty());
        assert_eq!((ready.info.download, ready.info.disk), (0, 0));
    }

    #[test]
    fn speech_choice_whisper_counts_archive_and_unpacked_cli_separately() {
        let fresh = plan(1, false, false, false);
        assert_eq!(fresh.info.name, subs::WHISPER);
        assert!(fresh.info.needs_cli && !fresh.info.installed);
        assert_eq!(fresh.info.download, subs::WHISPER_BYTES + 9_168_428);
        assert_eq!(fresh.info.disk, subs::WHISPER_BYTES + pack::bytes(SPEECH));
        assert_eq!(names(&fresh), [SPEECH, subs::MODELS[1].1]);
    }

    #[test]
    fn speech_choice_whisper_reuses_external_cli_or_existing_weights() {
        let external = plan(1, false, true, false);
        assert_eq!(names(&external), [subs::MODELS[1].1]);
        assert!(!external.info.needs_cli && !external.info.installed);
        assert_eq!(
            (external.info.download, external.info.disk),
            (subs::WHISPER_BYTES, subs::WHISPER_BYTES)
        );
        let weights = plan(1, true, false, false);
        assert_eq!(names(&weights), [SPEECH]);
        assert!(weights.info.needs_cli && !weights.info.installed);
        assert_eq!(
            (weights.info.download, weights.info.disk),
            (9_168_428, pack::bytes(SPEECH))
        );
        let ready = plan(1, true, true, false);
        assert!(ready.info.installed && !ready.info.needs_cli && ready.items.is_empty());
        assert_eq!((ready.info.download, ready.info.disk), (0, 0));
    }

    #[test]
    fn speech_choice_preserves_busy_job_and_reports_only_its_own_result() {
        let mut panel = Panel::default();
        let (tx, rx) = mpsc::channel();
        panel.models.job = Some((Arc::new(Progress::default()), rx));
        panel.models.origin = Some(subs::MODELS[1].1);
        egui::Context::default()
            .run_ui(egui::RawInput::default(), |ui| {
                assert!(!panel.install_speech_choice(ui, 0));
            })
            .textures_delta
            .clear();
        assert!(panel.model_active());
        assert!(panel.speech_install_result(1).is_none());
        tx.send(Completion::Message("error".into(), true)).unwrap();
        assert!(panel.model_poll());
        assert_eq!(panel.take_model_failure().as_deref(), Some("error"));
        assert_eq!(panel.speech_install_result(1), Some("error"));
        assert!(panel.speech_install_result(0).is_none());
        assert!(plan(1, false, false, true).info.busy);
        assert!(plan(usize::MAX, false, false, false).items.is_empty());
    }
}
