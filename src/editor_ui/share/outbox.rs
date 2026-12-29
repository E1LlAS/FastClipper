//! Durable, per-account publication queue. The scheduler belongs to the
//! running app and does not rely on a repaint, open window or a signed-in tab.
//! Claim each item durably before any network side effect. Never re-send a
//! claimed item after a crash or a lost final response.
use super::*;
use super::{api::Receipt, media::Cover, schedule::When};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::io;
use std::sync::{Mutex, MutexGuard, Weak, atomic::AtomicU8};

#[cfg(test)]
mod tests;
mod view;

pub(crate) fn path() -> PathBuf {
    store::app_dir().join("publish-queue.dat")
}
const PREFIX: &[u8] = b"FC-PUBLISH-QUEUE-1\0";
const STORAGE: &str = "Очередь публикаций не сохранена. Проверь доступ к папке FastClipper. Новые отправки приостановлены.";
const UNREAD: &str = "Не удалось прочитать очередь публикаций. Сохрани файл publish-queue.dat и проверь профиль Windows.";
const MAX_FILE: usize = 48 * 1024 * 1024;
const PARALLEL: usize = 3;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(super) enum Phase {
    Waiting,
    Missed,
    Sending,
    Complete(Receipt),
    Failed(String),
    Cancelled,
}
impl Phase {
    fn protects(&self) -> bool {
        matches!(
            self,
            Self::Waiting | Self::Sending | Self::Missed | Self::Failed(_)
        )
    }
    pub fn label(&self) -> &str {
        match self {
            Self::Waiting => crate::t("В очереди"),
            Self::Missed => crate::t("Время прошло. Отправка приостановлена."),
            Self::Sending => crate::t("Загружаю…"),
            Self::Complete(Receipt::Accepted { message, .. }) => message,
            Self::Complete(Receipt::Uncertain) => {
                crate::t("Ответ потерян. Проверь публикацию на площадке перед повторной отправкой.")
            }
            Self::Failed(message) => message,
            Self::Cancelled => crate::t("Отменено"),
        }
    }
    fn retriable(&self) -> bool {
        matches!(self, Self::Missed | Self::Failed(_))
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Image {
    ms: u64,
    jpeg: String,
}
impl Image {
    fn cover(&self) -> Result<Cover, String> {
        let jpeg = STANDARD
            .decode(&self.jpeg)
            .map_err(|_| crate::t("Не удалось прочитать обложку."))?;
        Ok(Cover {
            ms: self.ms,
            jpeg: Arc::new(jpeg),
        })
    }
}
#[derive(Clone, Serialize, Deserialize)]
struct Job {
    id: u64,
    media: store::OwnedMedia,
    form: PostForm,
    cover: Option<Image>,
    created: i64,
    due: Option<i64>,
    phase: Phase,
}
impl Job {
    fn account(&self) -> &form::Creator {
        self.form.account.as_ref().expect("validated publication")
    }
    fn duplicate(&self, other: &Self) -> bool {
        self.form.site == other.form.site
            && self.account().id == other.account().id
            && self.media.video_revision() == other.media.video_revision()
            && matches!(
                self.phase,
                Phase::Waiting | Phase::Sending | Phase::Missed | Phase::Complete(_)
            )
    }
    fn run(&self, runtime: &Running) -> Result<Receipt, String> {
        let movie = Media::open(self.media.path.clone())?;
        if self.media.video_revision() != movie.revision.video_revision() {
            return Err(crate::t(
                "Файл изменился после подтверждения. Открой его заново и проверь предпросмотр.",
            )
            .into());
        }
        let cover = self.cover.as_ref().map(Image::cover).transpose()?;
        api::publish(
            &self.form,
            &movie,
            cover.as_ref(),
            &runtime.stop,
            &|percent| {
                runtime.percent.store(percent, Ordering::Relaxed);
            },
        )
    }
}
#[derive(Default, Serialize, Deserialize)]
struct Ledger(Vec<Job>);
impl Ledger {
    fn load(file: &Path) -> io::Result<Self> {
        match file.symlink_metadata() {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Ok(m) if m.is_file() && m.len() <= MAX_FILE as u64 => {}
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
        let encrypted: String = store::read_user_json(file).ok_or(io::ErrorKind::InvalidData)?;
        let bytes = STANDARD
            .decode(encrypted)
            .map_err(|_| io::ErrorKind::InvalidData)?;
        let clear = store::publication_vault(&bytes, false)?;
        let v: Self = serde_json::from_slice(
            clear
                .strip_prefix(PREFIX)
                .ok_or(io::ErrorKind::InvalidData)?,
        )?;
        let mut ids = std::collections::HashSet::new();
        if v.0
            .iter()
            .any(|j| j.form.account.is_none() || !ids.insert(j.id))
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(v)
    }
    fn persist(&self, file: &Path) -> io::Result<()> {
        if store::NO_SAVE.load(Ordering::Acquire) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let mut clear = PREFIX.to_vec();
        serde_json::to_writer(&mut clear, self)?;
        let data = STANDARD.encode(store::publication_vault(&clear, true)?);
        if data.len() + 4 > MAX_FILE {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        store::write_json(file, &data)
    }
    fn resume(&mut self, now: i64) -> bool {
        let mut changed = false;
        for job in &mut self.0 {
            match job.phase {
                Phase::Sending => {
                    job.phase = Phase::Complete(Receipt::Uncertain);
                    job.cover = None;
                    changed = true;
                }
                Phase::Waiting if job.due.is_none_or(|t| t <= now) => {
                    job.phase = Phase::Missed;
                    changed = true;
                }
                _ => {}
            }
        }
        changed
    }
    fn ready(&mut self, now: i64, interrupted: bool) -> Option<u64> {
        if interrupted {
            for j in &mut self.0 {
                if matches!(j.phase, Phase::Waiting) && j.due.is_some_and(|t| t < now - 1) {
                    j.phase = Phase::Missed;
                }
            }
        }
        self.0
            .iter()
            .filter(|j| matches!(j.phase, Phase::Waiting) && j.due.is_none_or(|t| t <= now))
            .min_by_key(|j| j.due.unwrap_or(j.created))
            .map(|j| j.id)
    }
    fn add(&mut self, job: Job) -> Result<u64, String> {
        if self.0.iter().any(|j| j.duplicate(&job)) {
            return Err(crate::t("Этот клип уже в очереди или отправлен в этот аккаунт. Проверь «Очередь → Публикации».").into());
        }
        let id = job.id;
        self.0.push(job);
        Ok(id)
    }
}
pub(crate) fn remove_history() -> io::Result<()> {
    let f = path();
    if f.try_exists()? {
        let v = Ledger::load(&f)?;
        if v.0
            .iter()
            .any(|j| matches!(j.phase, Phase::Waiting | Phase::Missed | Phase::Sending))
        {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        store::remove_document(&f)?;
    }
    Ok(())
}

#[derive(Default)]
struct Running {
    stop: AtomicBool,
    percent: AtomicU8,
}
#[derive(Default)]
struct State {
    ledger: Ledger,
    running: HashMap<u64, Arc<Running>>,
    error: Option<String>,
    last_wake: i64,
    unread: bool,
    closed: bool,
}
impl State {
    fn seal_if_idle(&mut self, now: i64) -> bool {
        if !self.running.is_empty()
            || (self.error.is_none()
                && self
                    .ledger
                    .0
                    .iter()
                    .any(|j| matches!(j.phase, Phase::Waiting) && j.due.is_none_or(|t| t <= now)))
        {
            return false;
        }
        self.closed = true;
        true
    }
    fn load() -> Self {
        let now = auth::now() as i64;
        match Ledger::load(&path()) {
            Ok(ledger) => {
                let mut s = State {
                    ledger,
                    last_wake: now,
                    ..Default::default()
                };
                if s.ledger.resume(now) {
                    let _ = s.save();
                }
                s
            }
            Err(_) => Self {
                error: Some(UNREAD.into()),
                unread: true,
                ..Default::default()
            },
        }
    }
    fn save(&mut self) -> Result<(), String> {
        if self.unread {
            return Err(UNREAD.into());
        }
        if self.ledger.persist(&path()).is_err() {
            self.error = Some(STORAGE.into());
            return Err(STORAGE.into());
        }
        self.error = None;
        Ok(())
    }
    fn lock_job(&mut self, now: i64) -> Option<(Job, Arc<Running>)> {
        if self.closed || self.error.is_some() {
            return None;
        }
        let gap = now - self.last_wake;
        self.last_wake = now;
        let interrupted = gap > 10;
        let id = self.ledger.ready(now, interrupted);
        if interrupted
            && self
                .ledger
                .0
                .iter()
                .any(|j| matches!(j.phase, Phase::Missed))
        {
            self.save().ok()?;
        }
        if self.running.len() >= PARALLEL {
            return None;
        }
        let id = id?;
        let i = self.ledger.0.iter().position(|j| j.id == id)?;
        self.ledger.0[i].phase = Phase::Sending;
        if self.save().is_err() {
            self.ledger.0[i].phase = Phase::Missed;
            return None;
        }
        let runtime = Arc::new(Running::default());
        self.running.insert(id, runtime.clone());
        Some((self.ledger.0[i].clone(), runtime))
    }
    fn finish(&mut self, id: u64, result: Result<Receipt, String>) {
        let Some(runtime) = self.running.remove(&id) else {
            return;
        };
        if let Some(job) = self.ledger.0.iter_mut().find(|job| job.id == id) {
            job.phase = match result {
                Ok(receipt) => {
                    job.cover = None;
                    Phase::Complete(receipt)
                }
                Err(_) if runtime.stop.load(Ordering::Acquire) => {
                    job.cover = None;
                    Phase::Cancelled
                }
                Err(message) => Phase::Failed(message),
            };
            let _ = self.save();
        }
    }
}
fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
pub(super) struct Outbox {
    state: Arc<Mutex<State>>,
    thread: Option<std::thread::Thread>,
    adjusting: Option<(u64, When)>,
    reconnect: Option<view::Reconnect>,
    connection_result: Option<(u64, Result<(), String>)>,
    message: Option<String>,
}
impl Drop for Outbox {
    fn drop(&mut self) {
        let mut s = lock(&self.state);
        s.closed = true;
        for runtime in s.running.values() {
            runtime.stop.store(true, Ordering::Release)
        }
        if let Some(t) = &self.thread {
            t.unpark()
        }
    }
}
impl Outbox {
    #[cfg(debug_assertions)]
    pub(super) fn demo_only(&mut self, media: &Media, forms: Vec<PostForm>) {
        if std::env::var_os("FC_TEST_PUBLISH").is_none() || self.thread.is_some() {
            return;
        }
        let now = auth::now() as i64;
        let mut s = lock(&self.state);
        s.closed = true;
        for (i, form) in forms.into_iter().enumerate() {
            let (due, phase) = match i {
                0 => (
                    None,
                    Phase::Complete(Receipt::Accepted {
                        message: crate::t("YouTube принял клип.").into(),
                        link: Some("https://www.youtube.com/shorts/demo_preview".to_owned()),
                    }),
                ),
                1 => (
                    None,
                    Phase::Failed(crate::t("Нужно заново подключить этот аккаунт.").into()),
                ),
                _ => (Some(now + 7200), Phase::Waiting),
            };
            s.ledger.0.push(Job {
                id: i as u64 + 1,
                media: media.revision.clone(),
                form,
                cover: None,
                created: now,
                due,
                phase,
            });
        }
    }
    fn start(&mut self, ctx: &egui::Context) {
        if self.thread.is_some() {
            return;
        }
        let mut s = lock(&self.state);
        *s = State::load();
        let weak = Arc::downgrade(&self.state);
        let repaint = ctx.clone();
        let worker = std::thread::Builder::new()
            .name("publish-timer".into())
            .spawn(move || service(weak, repaint));
        match worker {
            Ok(worker) => self.thread = Some(worker.thread().clone()),
            Err(_) => s.error = Some(crate::t("Не удалось запустить очередь публикаций.").into()),
        }
    }
    pub fn submit(
        &mut self,
        ctx: &egui::Context,
        media: &Media,
        plans: Vec<(PostForm, Option<i64>)>,
        cover: Option<&Cover>,
    ) -> Vec<Result<u64, String>> {
        #[cfg(debug_assertions)]
        if std::env::var_os("FC_TEST_PUBLISH").is_some() {
            return vec![
                Err(crate::t("Это тестовый экран. Отправка отключена.").into());
                plans.len()
            ];
        }
        self.start(ctx);
        let now = auth::now() as i64;
        let mut state = lock(&self.state);
        if let Some(e) = &state.error {
            return vec![Err(e.clone()); plans.len()];
        }
        let before = state.ledger.0.len();
        let mut results = Vec::with_capacity(plans.len());
        for (form, due) in plans {
            let result = (|| {
                form.validate(media)?;
                if due.is_some_and(|t| t <= now) {
                    return Err(crate::t("Время прошло. Выбери другое время.").into());
                }
                let cover = cover.map(|c| Image {
                    ms: c.ms,
                    jpeg: if form.site == Platform::YouTube {
                        STANDARD.encode(&*c.jpeg)
                    } else {
                        String::new()
                    },
                });
                state.ledger.add(Job {
                    id: rand::random(),
                    media: media.revision.clone(),
                    form,
                    cover,
                    created: now,
                    due,
                    phase: Phase::Waiting,
                })
            })();
            results.push(result)
        }
        if state.ledger.0.len() != before
            && let Err(e) = state.save()
        {
            state.ledger.0.truncate(before);
            for result in &mut results {
                if result.is_ok() {
                    *result = Err(e.clone());
                }
            }
        }
        drop(state);
        if let Some(worker) = &self.thread {
            worker.unpark()
        }
        results
    }
    pub fn active(&self) -> bool {
        !lock(&self.state).running.is_empty()
    }
    pub fn status(&self, id: u64) -> Option<(Phase, u8, Option<i64>)> {
        let s = lock(&self.state);
        let job = s.ledger.0.iter().find(|j| j.id == id)?;
        Some((
            job.phase.clone(),
            s.running
                .get(&id)
                .map_or(0, |r| r.percent.load(Ordering::Relaxed)),
            job.due,
        ))
    }
    pub fn uses(&self, site: Platform, id: &str) -> bool {
        lock(&self.state).ledger.0.iter().any(|j| {
            j.form.site == site
                && j.account().id == id
                && matches!(j.phase, Phase::Waiting | Phase::Sending | Phase::Missed)
        })
    }
}
fn service(weak: Weak<Mutex<State>>, ctx: egui::Context) {
    while let Some(state) = weak.upgrade() {
        let (next, idle) = {
            let mut s = lock(&state);
            if s.closed {
                break;
            }
            let next = s.lock_job(auth::now() as i64);
            let idle = s.running.is_empty()
                && !s.ledger.0.iter().any(|j| matches!(j.phase, Phase::Waiting));
            (next, idle)
        };
        if let Some((job, rt)) = next {
            let signal = std::thread::current();
            let id = job.id;
            let shared = state.clone();
            let repaint = ctx.clone();
            if std::thread::Builder::new()
                .name("publish-video".into())
                .spawn(move || {
                    let result =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job.run(&rt)))
                            .unwrap_or(Ok(Receipt::Uncertain));
                    lock(&shared).finish(id, result);
                    repaint.request_repaint();
                    signal.unpark();
                })
                .is_err()
            {
                lock(&state).finish(id, Err(crate::t("Не удалось запустить отправку.").into()))
            }
            ctx.request_repaint();
        } else {
            drop(state);
            if idle {
                std::thread::park()
            } else {
                std::thread::park_timeout(Duration::from_millis(500))
            }
        }
    }
}
impl EditorUi {
    pub(crate) fn start_publications(&mut self) {
        self.share.outbox.start(&self.ctx)
    }
    // Called at the last native close decision. Use the same lock as the timer
    // so the process never exits halfway through claiming a due post.
    pub(crate) fn seal_publications(&mut self) -> bool {
        let outbox = &self.share.outbox;
        if !lock(&outbox.state).seal_if_idle(auth::now() as i64) {
            return false;
        }
        if let Some(worker) = &outbox.thread {
            worker.unpark();
        }
        true
    }
    pub(crate) fn has_pending_posts(&self) -> bool {
        let s = lock(&self.share.outbox.state);
        s.unread
            || s.ledger
                .0
                .iter()
                .any(|j| matches!(j.phase, Phase::Waiting | Phase::Missed | Phase::Sending))
    }
    pub(crate) fn check_publication_storage(&self) -> Result<(), String> {
        let s = lock(&self.share.outbox.state);
        if let Some(message) = &s.error {
            return Err(message.clone());
        }
        if s.unread {
            return Err(UNREAD.into());
        }
        Ok(())
    }
    pub(crate) fn post_paths(&self) -> Vec<String> {
        lock(&self.share.outbox.state)
            .ledger
            .0
            .iter()
            .filter(|j| j.phase.protects())
            .map(|j| j.media.path.clone())
            .collect()
    }
    pub(crate) fn publications_panel(&mut self, ui: &mut Ui, p: &Pal) {
        self.share.outbox.panel(ui, p)
    }
}
