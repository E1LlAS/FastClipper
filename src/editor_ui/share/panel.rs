//! The preview and the checklist live independently of the editor selection.
use super::*;
use super::{accounts::Label, form::Creator, outbox::Outbox, preview::Preview, schedule::When};
use crossbeam_channel::{Receiver, TryRecvError};

pub(super) struct Target {
    pub label: Label,
    pub checked: bool,
    pub form: PostForm,
    pub own_time: Option<When>,
    pub editing_time: Option<When>,
    initial_time: Option<When>,
    pub time_actions_visible: bool,
    pub error: Option<String>,
    pub job: Option<u64>,
    pub loading: Option<Receiver<Result<Creator, String>>>,
}
impl Target {
    pub fn new(label: Label, template: &PostForm) -> Self {
        Self {
            label,
            checked: false,
            form: template.clone(),
            own_time: None,
            editing_time: None,
            initial_time: None,
            time_actions_visible: false,
            error: None,
            job: None,
            loading: None,
        }
    }
    pub fn when<'a>(&'a self, common: &'a When) -> &'a When {
        self.own_time.as_ref().unwrap_or(common)
    }
    pub fn toggle_time(&mut self, common: &When) {
        if self.editing_time.is_none() {
            let current = self.when(common);
            self.editing_time = Some(if current.later {
                current.clone()
            } else {
                When::from_due(0)
            });
            self.initial_time = self.editing_time.clone();
        } else {
            self.discard_time();
        }
    }
    pub fn discard_time(&mut self) {
        self.editing_time = None;
        self.initial_time = None;
        self.time_actions_visible = false;
    }
    /// Navigation may dismiss an untouched picker, but must never silently
    /// turn an edited posting time back into an immediate upload.
    pub fn leave_time(&mut self) {
        if self.editing_time == self.initial_time {
            self.discard_time();
        }
    }
    pub fn apply_time(&mut self, common: &When, now: i64) -> Result<(), String> {
        let Some(draft) = self.editing_time.as_ref() else {
            return Ok(());
        };
        let due = draft.due(now)?;
        self.own_time = (common.due(now).ok() != Some(due)).then(|| draft.clone());
        self.discard_time();
        if self.form.account.is_some() {
            self.error = None;
        }
        Ok(())
    }
    pub fn set_checked(&mut self, checked: bool, ctx: &egui::Context) {
        self.checked = checked;
        if !checked {
            self.discard_time();
        }
        self.error = None;
        self.form.select(None);
        self.loading = None;
        if checked {
            let label = self.label.clone();
            self.loading = Some(task(ctx, move || {
                accounts::resolve(label.site, &label.id).map(|p| p.0)
            }));
        }
    }
    fn poll(&mut self) {
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(Ok(user)) => {
                    self.label.name = user.name.clone();
                    self.form.select(Some(user));
                }
                Ok(Err(message)) => self.error = Some(message),
                Err(TryRecvError::Disconnected) => {
                    self.error = Some(crate::t("Не удалось проверить аккаунт.").into())
                }
                Err(TryRecvError::Empty) => return,
            }
            self.loading = None;
        }
    }
    pub fn check(&self, media: &Media, common: &When, now: i64) -> Result<Option<i64>, String> {
        if self.editing_time.is_some() {
            return Err(crate::t("Сохрани время или закрой поле ввода.").into());
        }
        if self.loading.is_some() {
            return Err(crate::t("Проверяю профиль…").into());
        }
        if self.job.is_some() {
            return Err(crate::t("Уже в очереди.").into());
        }
        if !self.checked {
            return Err(crate::t("Отметь аккаунт.").into());
        }
        if self.form.account.is_none()
            && let Some(message) = &self.error
        {
            return Err(message.clone());
        }
        self.form.validate(media)?;
        self.when(common).due(now)
    }
}
pub(super) struct Section {
    pub site: Platform,
    pub expanded: bool,
    pub return_to_time: Option<usize>,
    pub direct: bool,
    pub setup: super::setup::Setup,
    pub template: PostForm,
    pub targets: Vec<Target>,
    pub focus: Option<usize>,
    pub error: Option<String>,
    pub remove: Option<usize>,
    pub disconnecting: Option<(String, Receiver<Result<(), String>>)>,
    pub private_only: bool,
}
impl Section {
    pub fn new(site: Platform, c: &Clip, selected: Platform) -> Self {
        let config = auth::Config::for_site(site);
        Self {
            site,
            expanded: site == selected,
            return_to_time: None,
            direct: config.is_some(),
            setup: Default::default(),
            template: PostForm::new(site, c),
            targets: Vec::new(),
            focus: None,
            error: None,
            remove: None,
            disconnecting: None,
            private_only: config.is_some_and(|c| c.private_only()),
        }
    }
    pub fn checked(&self) -> usize {
        self.targets
            .iter()
            .filter(|t| t.checked && t.job.is_none())
            .count()
    }
    pub fn display_names(&self) -> Vec<String> {
        self.targets
            .iter()
            .map(|t| {
                let repeated = self
                    .targets
                    .iter()
                    .any(|other| other.label.id != t.label.id && other.label.name == t.label.name);
                accounts::display_name(&t.label.name, &t.label.id, repeated)
            })
            .collect()
    }
    fn finish_disconnect(&mut self) {
        let Some((id, rx)) = &self.disconnecting else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(())) => {
                self.targets.retain(|t| t.label.id != *id);
                self.error = None;
                self.remove = None;
                self.focus = None;
                self.select_editor();
            }
            Ok(Err(message)) => self.error = Some(message),
            Err(TryRecvError::Disconnected) => {
                self.error = Some(crate::t("Не удалось отключить аккаунт.").into())
            }
            Err(TryRecvError::Empty) => return,
        }
        self.disconnecting = None;
    }
    pub fn add(&mut self, label: Label) -> usize {
        if let Some(i) = self.targets.iter().position(|t| t.label.id == label.id) {
            self.targets[i].label = label;
            return i;
        }
        let i = self.targets.len();
        self.targets.push(Target::new(label, &self.template));
        i
    }
    pub fn select_editor(&mut self) {
        if self.focus.is_none_or(|i| {
            self.targets
                .get(i)
                .is_none_or(|t| !t.checked || t.job.is_some())
        }) {
            self.focus = self
                .targets
                .iter()
                .position(|t| t.checked && t.job.is_none());
        }
    }
}
pub(super) struct Connect {
    pub site: Platform,
    pub stop: Arc<AtomicBool>,
    rx: Receiver<Result<Creator, String>>,
}
impl Drop for Connect {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release)
    }
}

pub(super) struct Dialog {
    pub clip: Clip,
    pub project: Option<Clip>,
    pub edit: Option<Clip>,
    pub closed: bool,
    pub preview: Preview,
    pub sections: [Section; 2],
    pub common: When,
    pub connect: Option<Connect>,
    pub notice: Option<String>,
    pub problem: Option<String>,
    pub confirming: bool,
    pub return_to: Option<Platform>,
    pub accepted: bool,
    pub sent: usize,
    pub export: Option<Box<DraftExport>>,
    pub media: Option<Media>,
    pub preparing: Option<Receiver<Result<Media, String>>>,
    pub connect_requested: Option<Platform>,
}
pub(super) fn task<T: Send + 'static>(
    ctx: &egui::Context,
    f: impl FnOnce() -> T + Send + 'static,
) -> Receiver<T> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    let ctx = ctx.clone();
    let _ = std::thread::Builder::new()
        .name("publish-prepare".into())
        .spawn(move || {
            let result = f();
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    rx
}
impl Dialog {
    pub fn new(clip: Clip, project: Option<Clip>, site: Platform, ctx: &egui::Context) -> Self {
        let mut dialog = Self::base(clip, project, site);
        dialog.attach(dialog.clip.clone(), ctx);
        dialog
    }
    /// Receipts replace only the file. The account list, consent, schedule and
    /// any edits the creator made while rendering belong to this dialog.
    pub fn attach(&mut self, clip: Clip, ctx: &egui::Context) {
        let path = clip.tracked_video().cloned().unwrap_or_default();
        self.clip = clip;
        self.preparing = Some(task(ctx, move || Media::open(path)));
        if let Some(export) = self.export.as_mut() {
            export.ready();
        }
    }
    pub fn base(clip: Clip, project: Option<Clip>, site: Platform) -> Self {
        let mut sections = Platform::ALL.map(|s| Section::new(s, &clip, site));
        let mut problem = None;
        if sections.iter().any(|s| s.direct) {
            match accounts::labels() {
                Ok(labels) => {
                    for label in labels {
                        let section = &mut sections[label.site.index()];
                        if section.direct {
                            section.add(label);
                        }
                    }
                }
                Err(e) => problem = Some(e),
            }
        }
        Self {
            clip,
            project,
            edit: None,
            closed: false,
            preview: Preview::default(),
            media: None,
            export: None,
            preparing: None,
            sections,
            common: When::default(),
            connect: None,
            notice: None,
            problem,
            confirming: false,
            return_to: None,
            accepted: false,
            sent: 0,
            connect_requested: None,
        }
    }
    fn media_error(&mut self, message: String) {
        self.preparing = None;
        if let Some(export) = self.export.as_mut() {
            export.failed(message);
        } else {
            self.problem = Some(message);
        }
    }
    pub fn pending_changes(&self) -> bool {
        self.export.as_ref().is_some_and(|e| e.start || e.preflight.share_changed())
    }
    pub fn busy(&self) -> bool {
        self.connect.is_some()
            || self
                .sections
                .iter()
                .any(|s| s.disconnecting.is_some() || s.targets.iter().any(|t| t.loading.is_some()))
    }
    pub fn tick(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.preparing {
            match rx.try_recv() {
                Ok(Ok(media)) => {
                    self.preview.player.open(&media.path, media.size);
                    self.media = Some(media);
                    self.preparing = None;
                }
                Ok(Err(e)) => {
                    self.media_error(e);
                }
                Err(TryRecvError::Disconnected) => {
                    self.media_error(crate::t("Не удалось открыть клип.").into());
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        self.preview.poll(ctx);
        for section in &mut self.sections {
            section.finish_disconnect();
            for target in &mut section.targets {
                target.poll();
            }
        }
        if let Some(connection) = &self.connect {
            let section = &mut self.sections[connection.site.index()];
            match connection.rx.try_recv() {
                Ok(Ok(user)) => {
                    let i = section.add(Label {
                        site: section.site,
                        id: user.id.clone(),
                        name: user.name.clone(),
                    });
                    let t = &mut section.targets[i];
                    t.form.select(Some(user));
                    t.error = None;
                    self.notice =
                        Some(crate::t("Аккаунт подключён. Отметь его для публикации.").into());
                    self.connect = None;
                }
                Ok(Err(e)) => {
                    section.error = Some(e);
                    self.connect = None;
                }
                Err(TryRecvError::Disconnected) => {
                    section.error = Some(crate::t("Вход прерван.").into());
                    self.connect = None;
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        if self.busy() || self.preparing.is_some() {
            ctx.request_repaint_after(Duration::from_millis(180));
        }
    }
    pub fn start_connect(&mut self, ctx: &egui::Context) {
        if let Some(site) = self.connect_requested.take()
            && self.connect.is_none()
        {
            self.preview.player.stop();
            self.sections[site.index()].error = None;
            let stop = Arc::new(AtomicBool::new(false));
            let (cancel, browser) = (stop.clone(), ctx.clone());
            self.connect = Some(Connect {
                site,
                stop,
                rx: task(ctx, move || accounts::add(site, browser, &cancel)),
            });
        }
    }
    pub fn count(&self) -> usize {
        self.sections.iter().map(Section::checked).sum()
    }
    pub fn send(&mut self, ctx: &egui::Context, outbox: &mut Outbox) {
        if !self.confirming || !self.accepted || self.pending_changes() {
            return;
        }
        let Some(media) = self.media.as_ref() else {
            return;
        };
        let now = auth::now() as i64;
        let mut plans = Vec::new();
        let mut targets = Vec::new();
        for (i, s) in self.sections.iter_mut().enumerate() {
            for (j, t) in s
                .targets
                .iter_mut()
                .enumerate()
                .filter(|(_, t)| t.checked && t.job.is_none())
            {
                match t.check(media, &self.common, now) {
                    Ok(time) => {
                        targets.push((i, j));
                        plans.push((t.form.clone(), time));
                    }
                    Err(e) => t.error = Some(e),
                }
            }
        }
        if !plans.is_empty() {
            let results = outbox.submit(ctx, media, plans, self.preview.cover.as_ref());
            for ((i, j), answer) in targets.into_iter().zip(results) {
                let t = &mut self.sections[i].targets[j];
                match answer {
                    Ok(id) => {
                        t.own_time = Some(t.when(&self.common).clone());
                        t.job = Some(id);
                        t.checked = false;
                        t.error = None;
                        self.sent += 1;
                    }
                    Err(e) => t.error = Some(e),
                }
            }
        }
        for s in &mut self.sections {
            s.select_editor();
        }
        self.confirming = false;
        self.accepted = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn individual_override_never_changes_other_accounts() {
        let tmpl = PostForm::new(Platform::YouTube, &Clip::default());
        let target = |id: &str| {
            Target::new(
                Label {
                    site: Platform::YouTube,
                    id: id.into(),
                    name: "Алекс".into(),
                },
                &tmpl,
            )
        };
        let mut a = target("a");
        let b = target("b");
        let mut common = When {
            later: true,
            date: "25.12.2031".into(),
            clock: "19:30".into(),
        };
        assert_eq!(a.when(&common), b.when(&common));
        a.own_time = Some(When {
            clock: "10:00".into(),
            ..common.clone()
        });
        common.clock = "21:30".into();
        assert_eq!(a.when(&common).clock, "10:00");
        assert_eq!(b.when(&common).clock, "21:30");
        a.own_time.as_mut().unwrap().later = false;
        assert_eq!(a.when(&common).due(0).unwrap(), None);
        a.own_time = None;
        assert_eq!(a.when(&common), b.when(&common));
    }
}
