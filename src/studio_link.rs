//! Optional streamer connections. No OBS worker or network access before opt-in.
//! Each generation owns its settings. Disconnect invalidates the old channels.
use crate::{
    engine::{Engine, Event},
    store::{self, Clip},
    w::{self, Kind, Pal},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    path::Path,
    sync::{
        Arc, LazyLock, Mutex, Weak,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};
mod controls;
pub(crate) use controls::{Quick, QuickAction};
mod geometry;
mod obs;
pub(crate) use obs::ImportRetry;
mod process;
mod replay_file;
mod scenes;
pub(crate) mod shortcuts;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
struct Obs {
    enabled: bool,
    port: u16,
    password: String,
    source: String,
    login: String,
    seconds: u32,
    mode: usize,
    signals: [bool; 4],
    global: bool,
    key: u32,
    modifiers: u32,
}
impl Default for Obs {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 4455,
            password: String::new(),
            source: String::new(),
            login: String::new(),
            seconds: 60,
            mode: 0,
            signals: [false; 4],
            global: false,
            key: 0x78,
            modifiers: 3,
        }
    }
}
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
struct Vault {
    obs: Obs,
}
fn vault_path() -> std::path::PathBuf {
    store::app_dir().join("obs-connection.dat")
}
impl Vault {
    fn load() -> Result<Self, ()> {
        let path = vault_path();
        let Some(b) = store::read_connection(&path).map_err(|_| ())? else {
            return Ok(Self::default());
        };
        Self::decode(&b)
    }
    fn decode(b: &[u8]) -> Result<Self, ()> {
        let encrypted: Vec<u8> = serde_json::from_slice(b).map_err(|_| ())?;
        let data = store::connection_vault(&encrypted, false).map_err(|_| ())?;
        let mut v: Self = serde_json::from_slice(data.strip_prefix(b"FC-LINKS-1\0").ok_or(())?)
            .map_err(|_| ())?;
        v.obs.seconds = v.obs.seconds.clamp(1, 120);
        if v.obs.mode > 2 || v.obs.port == 0 {
            return Err(());
        }
        Ok(v)
    }
    fn save(&self) -> Result<(), ()> {
        if store::NO_SAVE.load(Relaxed) {
            return Err(());
        }
        if self.obs == Obs::default() {
            return store::remove_document(&vault_path()).map_err(|_| ());
        }
        let mut data = b"FC-LINKS-1\0".to_vec();
        serde_json::to_writer(&mut data, self).map_err(|_| ())?;
        let protected = store::connection_vault(&data, true).map_err(|_| ())?;
        // Never replace a readable vault with one our size limit rejects.
        if serde_json::to_vec_pretty(&protected).map_err(|_| ())?.len() > 65536 {
            return Err(());
        }
        store::write_json(&vault_path(), &protected).map_err(|_| ())
    }
}
#[derive(Default, Clone)]
struct State {
    obs: obs::State,
    hotkey: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Route {
    Platform,
    Local,
    Obs,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reply {
    Refused,
    Saved,
    Uncertain,
}
/// Only automatically requested replays carry live signal metadata. Manual
/// replays must not inherit the previous viewer vote or a voice command.
#[derive(Clone, Debug)]
pub(crate) struct Signal {
    pub at: u64,
    pub viewers: u32,
    pub word: Option<String>,
    pub trigger: String,
    pub score: i32,
    pub why: String,
    pub start: Option<u64>,
}
impl Signal {
    fn stamp(&self, c: &mut Clip) {
        c.score = self.score;
        c.why = self.why.clone();
        c.rest
            .insert("moment_trigger".into(), self.trigger.clone().into());
        if let Ok(at) = i64::try_from(self.at)
            && let Some(t) = chrono::DateTime::from_timestamp(at, 0)
        {
            c.rest.insert(
                "moment_clock".into(),
                t.with_timezone(&chrono::Local)
                    .format("%H:%M:%S")
                    .to_string()
                    .into(),
            );
        }
        if self.viewers > 0 {
            c.rest.insert("viewer_mark".into(), true.into());
            c.rest.insert(
                "viewer_mark_id".into(),
                crate::live::marks::Mark::key(&c.login, self.at).into(),
            );
            c.rest.insert("viewer_votes".into(), self.viewers.into());
        }
        if let Some(word) = &self.word {
            c.rest.insert("voice_command".into(), word.clone().into());
        }
        if let Some(zero) = self.start.filter(|&start| start > 0 && start <= self.at) {
            c.rest
                .insert("moment_offset".into(), (self.at - zero).into());
        }
    }
}
struct SavePermit(Arc<AtomicBool>);
impl Drop for SavePermit {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::Release);
    }
}
#[derive(PartialEq, Eq, Clone, Copy)]
enum Command {
    Save,
    StartBuffer,
    StopBuffer,
}

struct Replay {
    command: Command,
    seconds: Option<u32>,
    answer: Option<mpsc::Sender<Reply>>,
    until: Instant,
    profile_generation: u64,
    buffer_generation: u64,
    signal: Option<Signal>,
    permit: Option<SavePermit>,
}
impl Replay {
    fn new(answer: Option<mpsc::Sender<Reply>>) -> Self {
        Self {
            command: Command::Save,
            seconds: None,
            answer,
            until: Instant::now() + Duration::from_secs(2),
            profile_generation: 0,
            buffer_generation: 0,
            signal: None,
            permit: None,
        }
    }
    fn start_buffer() -> Self {
        Self {
            command: Command::StartBuffer,
            ..Self::new(None)
        }
    }
    fn stop_buffer() -> Self {
        Self {
            command: Command::StopBuffer,
            ..Self::new(None)
        }
    }
    fn with_seconds(seconds: u32) -> Self {
        Self {
            seconds: Some(seconds.clamp(1, 120)),
            ..Self::new(None)
        }
    }
    fn answer(self, value: Reply) {
        if let Some(tx) = self.answer {
            let _ = tx.send(value);
        }
    }
}
struct Runtime {
    stop: AtomicBool,
    saving: Arc<AtomicBool>,
    state: Mutex<State>,
    config: Vault,
    replay: mpsc::SyncSender<Replay>,
}
impl Runtime {
    fn running(&self) -> bool {
        !self.stop.load(Relaxed)
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    /// Serialize the last accepted save with changes to the connection.
    /// No waiting for a reconnect or a network round trip on the UI thread.
    fn stop_if_idle(&self) -> bool {
        let _guard = self.lock();
        if self.saving.load(std::sync::atomic::Ordering::Acquire) {
            return false;
        }
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        true
    }
    fn enqueue(&self, mut request: Replay) -> Result<(), &'static str> {
        if !self.running() {
            return Err(crate::t("Подключение OBS выключено."));
        }
        // Keep this guard until try_send returns. Once a disconnect marks
        // the session offline and drains the queue no old request may slip in.
        let state = self.lock();
        if !self.running() {
            return Err(crate::t("Подключение OBS выключено."));
        }
        if !state.obs.connected {
            return Err(crate::t("Нет связи с OBS. Проверь подключение."));
        }
        if state.obs.changing {
            return Err(crate::t("Дождись завершения смены профиля или коллекции OBS."));
        }
        if state.obs.buffer_changing {
            return Err(crate::t("Дождись завершения запуска или остановки буфера OBS."));
        }
        match request.command {
            Command::StartBuffer if state.obs.replay => return Err(crate::t("Буфер повтора уже работает.")),
            Command::StartBuffer if !state.obs.buffer_available => {
                return Err(crate::t("Включи буфер повтора в настройках вывода OBS."));
            }
            Command::StopBuffer if !state.obs.replay || !state.obs.buffer_available => {
                return Err(crate::t("Буфер повтора уже выключен."));
            }
            Command::Save if !state.obs.replay => {
                return Err(crate::t("Буфер повтора выключен. Запусти его в OBS."));
            }
            Command::Save if state.obs.paused => {
                return Err(crate::t("Возобнови запись в OBS перед сохранением повтора."));
            }
            _ => {}
        }
        if self.saving.swap(true, std::sync::atomic::Ordering::AcqRel) {
            return Err(crate::t("Дождись завершения предыдущей операции с повтором."));
        }
        request.profile_generation = state.obs.profile_generation;
        request.buffer_generation = state.obs.buffer_generation;
        request.permit = Some(SavePermit(self.saving.clone()));
        self.replay
            .try_send(request)
            .map_err(|_| crate::t("Не удалось отправить запрос повтора."))
    }
}
// Fail closed during startup, after vault errors and throughout a reconnect.
// A disabled integration and an unreadable configuration are different states.
#[derive(Default)]
enum Connection {
    #[default]
    Unknown,
    Disabled,
    LocalOnly {
        login: String,
        signals: [bool; 4],
    },
    Enabled(Weak<Runtime>),
}
impl Connection {
    fn offline(config: &Obs) -> Self {
        if config.mode == 1 && !config.login.is_empty() && config.signals.contains(&true) {
            Self::LocalOnly {
                login: config.login.clone(),
                signals: config.signals,
            }
        } else {
            Self::Disabled
        }
    }
    fn for_event(&self, login: &str, kind: &str) -> Result<Arc<Runtime>, Route> {
        match self {
            Self::Unknown => Err(Route::Local),
            Self::Disabled => Err(Route::Platform),
            Self::LocalOnly {
                login: owner,
                signals,
            } => Err(if signal_selected(owner, signals, login, kind) {
                Route::Local
            } else {
                Route::Platform
            }),
            Self::Enabled(weak) => {
                let r = weak.upgrade().filter(|r| r.running()).ok_or(Route::Local)?;
                if r.config.obs.matches(login, kind) {
                    Ok(r)
                } else {
                    Err(Route::Platform)
                }
            }
        }
    }
}
static CURRENT: LazyLock<Mutex<Connection>> = LazyLock::new(Default::default);
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
fn set_route(c: Connection) {
    let mut slot = CURRENT.lock().unwrap_or_else(|e| e.into_inner());
    *slot = c;
    GENERATION.fetch_add(1, std::sync::atomic::Ordering::Release);
}
pub(crate) fn generation() -> u64 {
    GENERATION.load(std::sync::atomic::Ordering::Acquire)
}
pub(crate) fn trigger(login: &str, kind: &str, signal: impl FnOnce() -> Signal) -> Route {
    let decision = CURRENT
        .lock()
        .map_or(Err(Route::Local), |c| c.for_event(login, kind));
    match decision {
        Ok(r) => trigger_for(&r, Some(signal())),
        Err(route) => route,
    }
}
fn trigger_for(r: &Runtime, signal: Option<Signal>) -> Route {
    let fallback = if r.config.obs.mode == 2 {
        Route::Platform
    } else {
        Route::Local
    };
    if !r.running() {
        return Route::Local;
    }
    {
        let state = r.lock();
        if state.obs.buffer_changing || state.obs.changing || r.saving.load(Relaxed) {
            return Route::Local;
        }
        if !state.obs.replay {
            return if r.running() { fallback } else { Route::Local };
        }
    }
    let (a, b) = mpsc::channel();
    let mut request = Replay::new(Some(a));
    request.signal = signal;
    if r.enqueue(request).is_err() {
        return Route::Local;
    }
    match b.recv_timeout(Duration::from_secs(13)) {
        Ok(Reply::Saved) => Route::Obs,
        Ok(Reply::Refused) if r.running() => fallback,
        _ => Route::Local,
    }
}
fn signal_selected(owner: &str, signals: &[bool; 4], login: &str, kind: &str) -> bool {
    !owner.is_empty()
        && owner.eq_ignore_ascii_case(login)
        && ["voice", "chat", "emotion", "command"]
            .iter()
            .position(|s| *s == kind)
            .is_some_and(|i| signals[i])
}
impl Obs {
    fn matches(&self, login: &str, kind: &str) -> bool {
        self.enabled && self.mode != 0 && signal_selected(&self.login, &self.signals, login, kind)
    }
}
pub(crate) fn remove_saved_connection() -> std::io::Result<()> {
    let path = vault_path();
    let Some(bytes) = store::observed_connection(&path)? else {
        return Ok(());
    };
    if Vault::decode(&bytes).is_err() {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    store::remove_document(&path)
}

pub(crate) struct Panel {
    runtime: Option<Arc<Runtime>>,
    saved: Vault,
    form: Vault,
    error: String,
    locked: bool,
    selected_scene: String,
    allow_reset: bool,
    key_listening: bool,
    custom_length: bool,
    vault_job: Option<VaultJob>,
    imports: obs::Imports,
}
struct VaultJob {
    write: bool,
    task: std::thread::JoinHandle<Result<Vault, ()>>,
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.end();
        // Close only after an explicitly requested local settings write. Never
        // wait on OBS, the reconnect timer, a vault read, or replay processing.
        if let Some(job) = self.vault_job.take().filter(|j| j.write) {
            let _ = job.task.join();
        }
    }
}
impl Panel {
    pub fn new(_eng: &Engine) -> Self {
        let mut panel = Self {
            custom_length: false,
            runtime: None,
            form: Vault::default(),
            saved: Vault::default(),
            error: String::new(),
            locked: false,
            selected_scene: String::new(),
            allow_reset: false,
            key_listening: false,
            vault_job: None,
            imports: Default::default(),
        };
        panel.vault(false);
        panel
    }
    fn vault(&mut self, write: bool) {
        if self.vault_job.is_some() {
            return;
        }
        if !self.suspend() {
            self.error = crate::t("Дождись сохранения повтора. Подключение OBS останется активным.").into();
            return;
        }
        self.error.clear();
        self.key_listening = false;
        let settings = write.then(|| self.form.clone());
        let task = std::thread::Builder::new()
            .name("obs-settings".into())
            .spawn(move || match settings {
                Some(v) => {
                    v.save()?;
                    Ok(v)
                }
                None => Vault::load(),
            });
        match task {
            Ok(task) => self.vault_job = Some(VaultJob { write, task }),
            Err(_) => {
                self.locked = true;
                self.error = crate::t("Не удалось открыть настройки OBS. Повтори попытку.").into();
            }
        }
    }
    /// Called even when the OBS settings pane is hidden. True requests another
    /// repaint while the profile worker is still running.
    pub(crate) fn tick(&mut self, eng: &Engine) -> bool {
        let Some(job) = &self.vault_job else {
            return false;
        };
        if !job.task.is_finished() {
            return true;
        }
        let job = self.vault_job.take().unwrap();
        match job.task.join().unwrap_or(Err(())) {
            Ok(saved) => {
                self.locked = false;
                self.allow_reset = false;
                self.custom_length = ![30, 60, 90, 120].contains(&saved.obs.seconds);
                self.form = saved.clone();
                self.saved = saved;
                self.selected_scene.clear();
                self.start(eng);
            }
            Err(()) if job.write => {
                self.error=crate::t("Не удалось сохранить подключение OBS. Клипы сохраняются только на компьютере. Проверь доступ к папке профиля и повтори попытку.").into();
                eng.emit(Event::Notice(crate::engine::Notice::Warning(
                    self.error.clone(),
                )));
            }
            Err(()) => {
                self.locked = true;
                eng.emit(Event::Notice(crate::engine::Notice::Warning(
                    crate::t("Не удалось прочитать настройки OBS. Клипы сохраняются только на компьютере. Открой «Настройки → OBS Studio» и повтори подключение.").into(),
                )));
            }
        }
        false
    }
    fn end(&mut self) {
        if let Some(r) = self.runtime.take() {
            r.stop.store(true, Relaxed);
        }
    }
    fn start(&mut self, eng: &Engine) {
        set_route(Connection::Unknown);
        self.end();
        if self.locked {
            return;
        }
        let v = self.saved.clone();
        if !v.obs.enabled || std::env::var_os("FC_TEST").is_some() {
            set_route(Connection::offline(&v.obs));
            return;
        }
        let (replay, rx) = mpsc::sync_channel(1);
        let r = Arc::new(Runtime {
            stop: AtomicBool::new(false),
            saving: Default::default(),
            state: Default::default(),
            config: v,
            replay,
        });
        set_route(Connection::Enabled(Arc::downgrade(&r)));
        if r.config.obs.global {
            shortcuts::start(r.clone(), eng.clone());
        }
        let (worker, e) = (r.clone(), eng.clone());
        std::thread::spawn(move || obs::run(&worker, &e, rx));
        self.runtime = Some(r);
    }
    pub(crate) fn receive_import_failure(&mut self, failed: Box<ImportRetry>) {
        self.imports.retain(failed);
    }
    fn import_status(&mut self, ui: &mut egui::Ui, p: &Pal, eng: &Engine) {
        let enabled = !self.saving_replay() && self.vault_job.is_none();
        self.imports.controls(ui, p, eng, enabled);
    }
    pub(crate) fn saving_replay(&self) -> bool {
        self.imports.busy()
            || self
                .runtime
                .as_ref()
                .is_some_and(|r| r.saving.load(std::sync::atomic::Ordering::Acquire))
    }
    pub(crate) fn finishing(&self) -> bool {
        self.saving_replay() || self.vault_job.as_ref().is_some_and(|j| j.write)
    }
    pub(crate) fn suspend(&mut self) -> bool {
        if self.vault_job.is_some()
            || self.imports.busy()
            || self.runtime.as_ref().is_some_and(|r| !r.stop_if_idle())
        {
            return false;
        }
        set_route(Connection::Unknown);
        self.end();
        true
    }
    pub(crate) fn resume(&mut self) {
        self.vault(false);
    }
    /// If closing races with a hotkey, either the hotkey gets through first
    /// and is drained, or this stops further commands on the same connection.
    pub(crate) fn settle_close(&mut self) -> bool {
        if self.finishing() {
            return false;
        }
        if self.vault_job.is_some() {
            return true;
        } // a read cannot save a replay
        self.suspend()
    }
    pub(crate) fn capture_active(&self) -> bool {
        self.imports.busy()
            || self.vault_job.is_some()
            || self.locked
            || self.saved.obs.enabled
                && self.runtime.as_ref().is_none_or(|r| {
                    !r.running() || r.saving.load(Relaxed) || r.lock().obs.blocks_shutdown()
                })
    }
    pub(crate) fn global(&self) -> Option<(u32, u32)> {
        let opt = &self.saved.obs;
        (opt.enabled && opt.global).then_some((opt.key, opt.modifiers))
    }
    pub(crate) fn global_text(&self) -> Option<String> {
        self.global().map(|(k, m)| shortcuts::label(k, m))
    }
    fn apply(&mut self, eng: &Engine) {
        let cfg = &self.form.obs;
        if cfg.enabled && cfg.global {
            if crate::bindings::system_shortcut(cfg.key, cfg.modifiers) {
                self.error =
                    crate::t("Это сочетание мешает работе Windows или вводу текста. Выбери другое.").into();
                return;
            }
            let Ok(store) = eng.store.try_lock() else {
                self.error =
                    crate::t("Настройки пока заняты. Повтори сохранение через несколько секунд.").into();
                return;
            };
            if let Some(action) = store.cfg.shortcuts.global_conflict(cfg.key, cfg.modifiers) {
                self.error = crate::tf!("Это сочетание занято действием «{action}». Выбери другое.");
                return;
            }
        }
        if self.locked {
            return;
        }
        self.vault(true);
    }
}

pub(crate) fn layouts(c: &Clip) -> Vec<(f64, crate::camfind::Layout)> {
    obs::layouts(c)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn obs_only_survives_disconnect_for_selected_signals_only() {
        let mut o = Obs {
            login: "channel".into(),
            mode: 1,
            signals: [true, true, true, true],
            ..Default::default()
        };
        for (i, kind) in ["voice", "chat", "emotion", "command"].iter().enumerate() {
            let offline = Connection::offline(&o);
            assert_eq!(offline.for_event("Channel", kind).err(), Some(Route::Local));
            assert_eq!(
                offline.for_event("other", kind).err(),
                Some(Route::Platform)
            );
            o.signals[i] = false;
            assert_eq!(
                Connection::offline(&o).for_event("channel", kind).err(),
                Some(Route::Platform)
            );
            o.signals[i] = true;
        }
        for mode in [0, 2] {
            o.mode = mode;
            assert_eq!(
                Connection::offline(&o)
                    .for_event("channel", "command")
                    .err(),
                Some(Route::Platform)
            );
        }
    }
    #[test]
    fn capture_requires_login_choice_and_signal() {
        let mut o = Obs {
            enabled: true,
            login: "me".into(),
            signals: [true, false, false, true],
            ..Default::default()
        };
        assert!(!o.matches("me", "command"));
        o.mode = 2;
        assert!(o.matches("Me", "command"));
        assert!(!o.matches("me", "emotion"));
        assert!(!o.matches("other", "voice"));
    }
    #[test]
    fn shutdown_cannot_overtake_a_hotkey_or_enable_late_saves() {
        let (tx, rx) = mpsc::sync_channel::<Replay>(1);
        let rt = Runtime {
            stop: Default::default(),
            saving: Default::default(),
            state: Default::default(),
            config: Vault::default(),
            replay: tx,
        };
        rt.lock().obs.connected = true;
        assert!(rt.enqueue(Replay::start_buffer()).is_err());
        rt.lock().obs.buffer_available = true;
        rt.enqueue(Replay::start_buffer()).unwrap();
        assert!(!rt.stop_if_idle());
        let start = rx.try_recv().unwrap();
        assert!(start.command == Command::StartBuffer && start.signal.is_none());
        drop(start);
        rt.lock().obs.replay = true;
        rt.lock().obs.paused = true;
        assert!(rt.enqueue(Replay::new(None)).is_err());
        rt.lock().obs.paused = false;
        rt.enqueue(Replay::new(None)).unwrap();
        assert!(!rt.stop_if_idle());
        drop(rx.try_recv().unwrap());
        assert!(rt.stop_if_idle());
        assert!(rt.enqueue(Replay::new(None)).is_err());
    }
    #[test]
    fn disconnect_cannot_escalate_to_twitch() {
        for mode in [1, 2] {
            let (tx, rx) = mpsc::sync_channel::<Replay>(1);
            let mut cfg = Vault::default();
            cfg.obs.mode = mode;
            cfg.obs.enabled = true;
            let rt = Arc::new(Runtime {
                stop: AtomicBool::new(false),
                saving: Default::default(),
                state: Default::default(),
                config: cfg,
                replay: tx,
            });
            rt.lock().obs.replay = true;
            rt.lock().obs.connected = true;
            let worker = rt.clone();
            let handle = std::thread::spawn(move || {
                let request = rx.recv_timeout(Duration::from_secs(2)).unwrap();
                worker.stop.store(true, Relaxed);
                request.answer(Reply::Refused);
            });
            assert_eq!(trigger_for(&rt, None), Route::Local);
            handle.join().unwrap();
        }
    }
    #[test]
    fn missing_or_unreadable_vault_never_selects_twitch() {
        let route = |c: Connection| c.for_event("test", "command").err();
        assert_eq!(route(Connection::Unknown), Some(Route::Local));
        assert_eq!(route(Connection::Enabled(Weak::new())), Some(Route::Local));
        assert_eq!(route(Connection::Disabled), Some(Route::Platform));
    }
    #[test]
    fn viewer_replay_keeps_votes_and_signal_but_manual_does_not() {
        let signal = Signal {
            at: 200,
            viewers: 8,
            word: None,
            trigger: "chat".into(),
            score: 67,
            why: "votes".into(),
            start: Some(110),
        };
        let mut c = Clip {
            login: "demo".into(),
            source: "OBS".into(),
            ..Default::default()
        };
        signal.stamp(&mut c);
        assert_eq!(c.score, 67);
        assert_eq!(c.rest["moment_offset"], 90);
        assert_eq!(c.rest["viewer_votes"], 8);
        assert_eq!(
            c.rest["viewer_mark_id"],
            crate::live::marks::Mark::key("demo", 200)
        );
        assert!(Replay::new(None).signal.is_none());
    }
    #[test]
    fn secrets_not_config() {
        let c = serde_json::to_string(&store::Config::default()).unwrap();
        for word in ["obs_password", "obs-connection.dat"] {
            assert!(!c.contains(word));
        }
    }
}
