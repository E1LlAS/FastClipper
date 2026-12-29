//! OBS Studio 28+, WebSocket 5.x. Connect exclusively to IPv4 loopback.
//! Starting and stopping the buffer require a direct click. Saving requires a
//! button, a registered hotkey or an explicitly enabled event on this channel.
use super::*;
use super::{
    geometry::finite,
    scenes::{Catalogue, List},
};
use crate::engine::Notice;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::net::{SocketAddr, TcpStream};
use tungstenite::{Message, WebSocket, client::client_with_config, protocol::WebSocketConfig};
type R<T> = Result<T, &'static str>;
const LOST: &str = "Связь с OBS прервалась";
const WAIT: &str = "OBS не отвечает. Проверь сервер WebSocket и порт в OBS.";
const DECLINED: &str = "OBS отклонила запрос";
const OFF: &str = "В OBS выключен буфер повтора. Включи его в панели управления OBS.";
const PAUSE: &str = "OBS переключает коллекцию сцен или профиль.";
const UNCERTAIN: &str = "OBS не подтвердила сохранение. Проверь папку повторов OBS.";
const TIME: Duration = Duration::from_secs(3);
const EVENTS: u32 = 1 | 2 | 4 | 8 | 64 | 128 | (1 << 19);
#[cfg(test)]
#[path = "obs_tests.rs"]
mod ws_tests;

#[derive(Default, Clone)]
pub(super) struct State {
    pub connected: bool,
    pub recording: bool,
    pub paused: bool,
    pub streaming: bool,
    pub replay: bool,
    pub buffer_available: bool,
    pub buffer_changing: bool,
    pub(super) buffer_generation: u64,
    pub status: String,
    pub message: String,
    pub changing: bool,
    pub profile_generation: u64,
    confirmed: Option<Instant>,
    pending: bool,
    pub scene: String,
    pub scenes: List,
    pub canvas: [f64; 2],
}
impl State {
    pub(super) fn blocks_shutdown(&self) -> bool {
        !self.connected
            || self.pending
            || self.buffer_changing
            || self.recording
            || self.streaming
            || self.changing
            || self
                .confirmed
                .is_none_or(|t| t.elapsed() > Duration::from_secs(10))
    }
    fn lost(&mut self, reason: String) {
        self.connected = false;
        self.confirmed = None;
        self.replay = false;
        self.buffer_available = false;
        self.buffer_changing = false;
        self.pending = false;
        self.changing = false;
        self.status = reason;
        self.scene.clear();
        self.scenes = Default::default();
    }
    fn record(&mut self, on: bool, paused: bool, announce: bool) {
        if announce && self.recording != on {
            self.message = crate::tf!(
                "{} · Запись {}",
                chrono::Local::now().format("%H:%M:%S"),
                if on {
                    crate::t("началась")
                } else {
                    crate::t("завершена")
                }
            );
        }
        self.recording = on;
        self.paused = on && paused;
    }
}
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Cue {
    at: f64,
    scene: String,
    cam: Option<[f64; 4]>,
}
type History = VecDeque<(Instant, String, Option<[f64; 4]>)>;

#[cfg(test)]
fn transform(t: &Value, w: f64, h: f64) -> Option<[f64; 4]> {
    super::geometry::Frame::read(t)?.rect(w, h, &[])
}
fn valid(r: &[f64; 4]) -> bool {
    r.iter().all(|n| (0.0..=1.0).contains(n)) && r[2] - r[0] > 0.01 && r[3] - r[1] > 0.01
}
fn cues(history: &History, at: Instant, duration: f64) -> Vec<Cue> {
    let mut out = Vec::new();
    if !duration.is_finite() || duration <= 0. {
        return out;
    }
    for (when, scene, cam) in history.iter().filter(|(t, _, _)| *t <= at) {
        let start = duration - at.saturating_duration_since(*when).as_secs_f64();
        if start <= 0. {
            out.clear()
        }
        if out
            .last()
            .is_some_and(|cue: &Cue| cue.scene == *scene && cue.cam == *cam)
        {
            continue;
        }
        out.push(Cue {
            at: start.max(0.),
            scene: scene.clone(),
            cam: *cam,
        });
    }
    out
}
pub(super) fn layouts(c: &Clip) -> Vec<(f64, crate::camfind::Layout)> {
    use crate::camfind::Layout;
    if c.edited() || c.duration <= 0. || !c.duration.is_finite() {
        return Vec::new();
    }
    let Some(items) = c
        .rest
        .get("obs_scenes_v1")
        .and_then(Value::as_array)
        .filter(|v| v.len() <= 256)
    else {
        return Vec::new();
    };
    let mut results = vec![];
    for v in items {
        let Ok(cue) = serde_json::from_value::<Cue>(v.clone()) else {
            return vec![];
        };
        if !(0.0..c.duration).contains(&cue.at) || results.last().is_some_and(|(t, _)| *t >= cue.at)
        {
            continue;
        }
        let layout = match cue.cam.filter(valid) {
            None => Layout::NoCam,
            Some(r) if (r[2] - r[0]) * (r[3] - r[1]) > 0.8 => Layout::Full,
            Some(r) => Layout::Split {
                cam: r,
                face: r,
                player: None,
            },
        };
        results.push((cue.at, layout));
    }
    if !results
        .iter()
        .any(|(_, l)| matches!(l, Layout::Full | Layout::Split { .. }))
    {
        return Vec::new();
    }
    // Do not place a camera on footage from before the first observation,
    // e.g. after reconnecting to a replay buffer which was already full.
    if results[0].0 > 0. {
        results.insert(0, (0., Layout::NoCam));
    }
    results
}
fn authentication(password: &str, salt: &str, challenge: &str) -> String {
    let secret = STANDARD.encode(Sha256::digest(format!("{password}{salt}").as_bytes()));
    STANDARD.encode(Sha256::digest(format!("{secret}{challenge}").as_bytes()))
}

struct Session {
    ws: WebSocket<TcpStream>,
    next: u64,
    dirty: bool,
    last_save: Option<String>,
    state: State,
    history: History,
    catalogue: Catalogue,
    source: String,
    updated: bool,
    transition: u8,
    paused_since: Option<Instant>,
    revision: u64,
    runtime: Option<Weak<Runtime>>,
}
impl Session {
    fn connect(config: &Obs, runtime: Option<Weak<Runtime>>) -> R<Self> {
        let target = SocketAddr::from(([127, 0, 0, 1], config.port));
        let stream =
            TcpStream::connect_timeout(&target, Duration::from_millis(450)).map_err(|_| WAIT)?;
        stream.set_read_timeout(Some(TIME)).map_err(|_| LOST)?;
        stream.set_write_timeout(Some(TIME)).map_err(|_| LOST)?;
        let _ = stream.set_nodelay(true);
        let options = WebSocketConfig::default()
            .max_message_size(Some(2_000_000))
            .max_frame_size(Some(2_000_000));
        let (ws, _) = client_with_config(format!("ws://{target}"), stream, Some(options))
            .map_err(|_| WAIT)?;
        let mut s = Self {
            ws,
            next: 0,
            dirty: true,
            last_save: None,
            state: State::default(),
            history: Default::default(),
            catalogue: Default::default(),
            source: config.source.clone(),
            updated: false,
            transition: 0,
            paused_since: None,
            revision: 0,
            runtime,
        };
        s.ws.get_mut()
            .set_read_timeout(Some(Duration::from_millis(125)))
            .map_err(|_| LOST)?;
        let mut data = json!({"rpcVersion":1,"eventSubscriptions":EVENTS});
        let hello = s.read(Instant::now() + TIME)?;
        if hello["op"] != 0 {
            return Err(crate::t("Сервер не поддерживает OBS WebSocket 5"));
        }
        let auth = &hello["d"]["authentication"];
        if !auth.is_null() {
            if config.password.is_empty() {
                return Err(crate::t("Укажи пароль сервера OBS WebSocket"));
            }
            data["authentication"] = authentication(
                &config.password,
                auth["salt"].as_str().ok_or(LOST)?,
                auth["challenge"].as_str().ok_or(LOST)?,
            )
            .into();
        }
        s.send(json!({"op":1,"d":data}))?;
        let answer = s
            .read(Instant::now() + TIME)
            .map_err(|_| crate::t("OBS отклонила подключение. Проверь пароль."))?;
        if answer["op"] != 2 || answer["d"]["negotiatedRpcVersion"] != 1 {
            return Err(crate::t("OBS не подтвердила подключение"));
        }
        // A minimized UI can miss every disconnected frame. On reconnect
        // invalidate held actions even when the new buffer looks identical.
        if let Some(runtime) = s.runtime.as_ref().and_then(Weak::upgrade) {
            s.state.profile_generation = runtime.lock().obs.profile_generation.wrapping_add(1);
        }
        s.state.connected = true;
        Ok(s)
    }
    fn running(&self) -> bool {
        self.runtime
            .as_ref()
            .is_none_or(|weak| weak.upgrade().is_some_and(|r| r.running()))
    }
    fn publish(&self) {
        if let Some(runtime) = self.runtime.as_ref().and_then(Weak::upgrade) {
            // Only swap an immutable scene snapshot under the UI lock.
            let state = self.state.clone();
            let old = std::mem::replace(&mut runtime.lock().obs, state);
            drop(old);
        }
    }
    fn send(&mut self, v: Value) -> R<()> {
        if !self.running() {
            return Err(LOST);
        }
        self.ws
            .send(Message::Text(v.to_string().into()))
            .map_err(|_| LOST)
    }
    fn read(&mut self, deadline: Instant) -> R<Value> {
        while Instant::now() < deadline {
            if !self.running() {
                return Err(LOST);
            }
            match self.ws.read() {
                Ok(Message::Text(txt)) => return serde_json::from_str(&txt).map_err(|_| LOST),
                Ok(Message::Close(_)) => return Err(LOST),
                Ok(_) => continue,
                Err(tungstenite::Error::Io(e))
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                }
                Err(_) => return Err(LOST),
            }
        }
        Err(WAIT)
    }
    fn track(&mut self, now: Instant) {
        let current = &self.state.scene;
        if current.is_empty() || self.state.changing {
            return;
        }
        let cam = self.catalogue.camera(current, &self.source);
        if self
            .history
            .back()
            .is_none_or(|(_, s, c)| s != current || *c != cam)
        {
            self.history.push_back((now, current.clone(), cam));
        }
        while self.history.len() > 256
            || self.history.get(1).is_some_and(|(at, _, _)| {
                now.saturating_duration_since(*at) > Duration::from_secs(130)
            })
        {
            self.history.pop_front();
        }
    }
    fn invalidate_profile(&mut self) {
        self.state.profile_generation = self.state.profile_generation.wrapping_add(1);
        self.history.clear();
        self.last_save = None;
        self.state.confirmed = None;
        self.state.replay = false;
        self.state.buffer_available = false;
        self.state.buffer_changing = false;
        self.catalogue = Default::default();
        self.state.scene.clear();
        self.state.scenes = Default::default();
    }
    fn event(&mut self, v: &Value) -> R<()> {
        if v["op"] != 5 {
            return Ok(());
        }
        let d = &v["d"];
        let event = &d["eventData"];
        let kind = d["eventType"].as_str().unwrap_or("");
        let output = event["outputState"].as_str().unwrap_or("");
        let active = || event["outputActive"].as_bool().ok_or(LOST);
        match kind {
            "ExitStarted" => return Err(LOST),
            "CurrentSceneCollectionChanging" | "CurrentProfileChanging" => {
                self.invalidate_profile();
                self.transition |= if kind == "CurrentSceneCollectionChanging" {
                    1
                } else {
                    2
                };
                self.paused_since.get_or_insert_with(Instant::now);
                self.state.changing = true;
                self.dirty = true;
            }
            "CurrentSceneCollectionChanged" | "CurrentProfileChanged" => {
                self.invalidate_profile();
                self.transition &= if kind == "CurrentSceneCollectionChanged" {
                    !1
                } else {
                    !2
                };
                if self.transition == 0 {
                    self.paused_since = None;
                    self.state.changing = false;
                    self.dirty = true;
                }
            }
            "ReplayBufferSaved" if self.state.pending => {
                let path = event["savedReplayPath"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or(UNCERTAIN)?;
                if self.last_save.is_some() {
                    return Err(UNCERTAIN);
                }
                self.last_save = Some(path.to_owned());
            }
            "StreamStateChanged" => {
                self.state.streaming = match output {
                    "OBS_WEBSOCKET_OUTPUT_STARTING"
                    | "OBS_WEBSOCKET_OUTPUT_STOPPING"
                    | "OBS_WEBSOCKET_OUTPUT_RECONNECTING" => true,
                    "OBS_WEBSOCKET_OUTPUT_STOPPED" => false,
                    _ => active()?,
                }
            }
            "RecordStateChanged" => match output {
                "OBS_WEBSOCKET_OUTPUT_PAUSED" => self.state.record(true, true, true),
                "OBS_WEBSOCKET_OUTPUT_STARTED" | "OBS_WEBSOCKET_OUTPUT_RESUMED" => {
                    self.state.record(true, false, true)
                }
                "OBS_WEBSOCKET_OUTPUT_STOPPED" => self.state.record(false, false, true),
                // STARTING and STOPPING do not mean the file has been opened
                // or finalized yet. Block shutdown until a confirmed status.
                "OBS_WEBSOCKET_OUTPUT_STARTING" | "OBS_WEBSOCKET_OUTPUT_STOPPING" => {
                    self.state.confirmed = None
                }
                _ => self.state.record(active()?, false, true),
            },
            "ReplayBufferStateChanged" if !self.state.changing => {
                self.state.buffer_available = true;
                let (replay, moving) = match output {
                    "OBS_WEBSOCKET_OUTPUT_STARTING" | "OBS_WEBSOCKET_OUTPUT_STOPPING" => {
                        (false, true)
                    }
                    "OBS_WEBSOCKET_OUTPUT_STOPPED" => (false, false),
                    "OBS_WEBSOCKET_OUTPUT_STARTED" => (true, false),
                    _ => (active()?, false),
                };
                if (self.state.replay, self.state.buffer_changing) != (replay, moving) {
                    // A queued action must not cross an external stop/start cycle.
                    self.state.buffer_generation = self.state.buffer_generation.wrapping_add(1);
                }
                self.state.replay = replay;
                self.state.buffer_changing = moving;
            }
            "CurrentProgramSceneChanged" if !self.state.changing => {
                self.state.scene = event["sceneName"]
                    .as_str()
                    .filter(|n| !n.is_empty() && n.len() <= 1024)
                    .ok_or(LOST)?
                    .into();
                self.revision = self.revision.wrapping_add(1);
                self.dirty |= !self.catalogue.contains(&self.state.scene);
                self.track(Instant::now());
            }
            "SceneItemEnableStateChanged" | "SceneItemTransformChanged" if !self.state.changing => {
                if self.catalogue.update(event).is_some() {
                    self.updated = true;
                    self.track(Instant::now());
                } else {
                    self.dirty = true;
                }
            }
            "SceneCreated"
            | "SceneRemoved"
            | "SceneNameChanged"
            | "SceneListChanged"
            | "SceneItemCreated"
            | "SceneItemRemoved"
            | "SceneItemListReindexed"
            | "InputNameChanged"
            | "InputSettingsChanged" => self.dirty = true,
            _ => return Ok(()),
        }
        self.publish();
        Ok(())
    }
    fn request(&mut self, kind: &str, data: Value) -> R<Value> {
        if self.state.changing {
            return Err(PAUSE);
        }
        self.next += 1;
        let id = self.next.to_string();
        self.send(json!({"op":6,"d":{"requestType":kind,"requestId":id,"requestData":data}}))?;
        let deadline = Instant::now() + TIME;
        loop {
            let v = self.read(deadline)?;
            self.event(&v)?;
            if self.state.changing {
                return Err(PAUSE);
            }
            if v["op"] == 7 && v["d"]["requestId"] == id {
                if v["d"]["requestType"].as_str().is_some_and(|k| k != kind) {
                    return Err(LOST);
                }
                let status = &v["d"]["requestStatus"];
                if !status["result"].as_bool().ok_or(LOST)? {
                    if matches!(status["code"].as_u64(), Some(501 | 504 | 604)) {
                        // OBS returns InvalidResourceState if replay support is
                        // disabled in Output settings. Scenes are still usable.
                        if kind == "GetReplayBufferStatus" {
                            self.state.buffer_available = false;
                            return Ok(json!({"outputActive":false}));
                        }
                        if kind == "SaveReplayBuffer" {
                            self.state.replay = false;
                            return Err(OFF);
                        }
                    }
                    return Err(DECLINED);
                }
                if kind == "GetReplayBufferStatus" {
                    self.state.buffer_available = true;
                }
                return Ok(v["d"]["responseData"].clone());
            }
        }
    }
    fn outputs(&mut self) -> R<()> {
        let record = self.request("GetRecordStatus", json!({}))?;
        self.state.record(
            record["outputActive"].as_bool().ok_or(LOST)?,
            record["outputPaused"] == true,
            self.state.confirmed.is_some(),
        );
        let stream = self.request("GetStreamStatus", json!({}))?;
        self.state.streaming =
            stream["outputActive"].as_bool().ok_or(LOST)? || stream["outputReconnecting"] == true;
        self.buffer_status()?;
        self.state.confirmed = Some(Instant::now());
        Ok(())
    }
    fn refresh(&mut self) -> R<()> {
        self.dirty = false;
        self.outputs()?;
        let dim = self.request("GetVideoSettings", json!({}))?;
        let canvas = [
            finite(&dim, "baseWidth").ok_or(LOST)?,
            finite(&dim, "baseHeight").ok_or(LOST)?,
        ];
        if canvas.iter().any(|v| *v < 1.) {
            return Err(LOST);
        }
        let revision = self.revision;
        let scenes = self.request("GetSceneList", json!({}))?;
        let current = scenes["currentProgramSceneName"]
            .as_str()
            .filter(|n| !n.is_empty() && n.len() <= 1024)
            .ok_or(LOST)?;
        let mut names = vec![current.to_owned()];
        for item in scenes["scenes"].as_array().ok_or(LOST)? {
            if names.len() >= 128 {
                break;
            }
            if let Some(name) = item["sceneName"]
                .as_str()
                .filter(|n| !n.is_empty() && n.len() <= 1024)
                && !names.iter().any(|n| n == name)
            {
                names.push(name.to_owned())
            }
        }
        let mut todo: VecDeque<_> = names.iter().cloned().map(|name| (name, false)).collect();
        let mut catalogue = Catalogue::new(canvas, names);
        let until = Instant::now() + TIME;
        self.updated = false;
        let mut requests = 0;
        while let Some((name, group)) = todo.pop_front() {
            if catalogue.contains(&name) {
                continue;
            }
            // A pathological scene collection must not postpone output status
            // and user actions indefinitely.
            if Instant::now() > until || requests >= 256 {
                break;
            }
            requests += 1;
            let kind = if group {
                "GetGroupSceneItemList"
            } else {
                "GetSceneItemList"
            };
            let rows = match self.request(kind, json!({"sceneName":name})) {
                Ok(data) => data,
                Err(DECLINED) => continue, // a source can disappear during the scan
                Err(e) => return Err(e),
            };
            for group in catalogue.insert(name, rows["sceneItems"].as_array().ok_or(LOST)?) {
                if todo.len() < 512 && !catalogue.contains(&group) {
                    todo.push_front((group, true));
                }
            }
        }
        if revision == self.revision {
            self.state.scene = current.to_owned();
        }
        self.state.canvas = canvas;
        self.state.scenes = catalogue.list();
        self.catalogue = catalogue;
        self.dirty |= self.updated;
        self.updated = false;
        self.track(Instant::now());
        self.state.status = crate::t("Подключено").into();
        Ok(())
    }
    fn buffer_status(&mut self) -> R<()> {
        let profile = self.state.profile_generation;
        let buffer = self.state.buffer_generation;
        let status = self.request("GetReplayBufferStatus", json!({}))?;
        if self.state.profile_generation != profile {
            self.state.buffer_available = false;
            return Err(PAUSE);
        }
        // The reply may reflect an earlier sample than an in-flight transition.
        // Do not reopen the controls while STARTING or STOPPING is still fresh.
        if self.state.buffer_generation != buffer && self.state.buffer_changing {
            return Ok(());
        }
        self.state.replay = status["outputActive"].as_bool().ok_or(LOST)?;
        self.state.buffer_changing = false;
        Ok(())
    }

    // Both operations are explicit. Never toggle the output, including after
    // a timeout, profile change, disconnect or failure to save a replay.
    fn start_buffer(&mut self) -> R<()> {
        self.set_buffer(true)
    }
    fn stop_buffer(&mut self) -> R<()> {
        self.set_buffer(false)
    }
    fn set_buffer(&mut self, start: bool) -> R<()> {
        if self.state.changing || self.state.buffer_changing {
            return Err(PAUSE);
        }
        if !self.state.buffer_available || (!start && !self.state.replay) {
            return Err(OFF);
        }
        if start && self.state.replay {
            return Ok(());
        }
        let profile = self.state.profile_generation;
        let result = if start {
            self.request("StartReplayBuffer", json!({}))
        } else {
            self.request("StopReplayBuffer", json!({}))
        };
        if self.state.profile_generation != profile {
            return Err(PAUSE);
        }
        if let Err(reason) = result
            && reason != DECLINED
        {
            return Err(reason);
        }
        let deadline = Instant::now() + TIME;
        while result.is_ok() && (self.state.replay != start || self.state.buffer_changing) {
            match self.read(deadline) {
                Ok(event) => self.event(&event)?,
                Err(WAIT) => break,
                Err(err) => return Err(err),
            }
            if self.state.profile_generation != profile {
                return Err(PAUSE);
            }
        }
        // STOPPING is not STOPPED. Verify the terminal state even if the
        // notification arrived before the server acknowledged our request.
        if !start || result.is_err() || !self.state.replay || self.state.buffer_changing {
            self.buffer_status()?;
        }
        if self.state.buffer_changing {
            return Err(PAUSE);
        }
        if !self.state.buffer_available {
            return Err(OFF);
        }
        if self.state.replay != start || (!start && result.is_err()) {
            return Err(DECLINED);
        }
        Ok(())
    }
    fn save(&mut self) -> R<String> {
        if self.state.changing {
            return Err(PAUSE);
        }
        if self.state.buffer_changing || !self.state.replay {
            return Err(OFF);
        }
        let profile = self.state.profile_generation;
        let buffer = self.state.buffer_generation;
        self.last_save = None;
        self.state.pending = true;
        self.publish();
        let result = (|| {
            let reply = self.request("SaveReplayBuffer", json!({}));
            if self.state.profile_generation != profile
                || self.state.buffer_generation != buffer
                || (reply.is_err() && self.last_save.is_some())
            {
                return Err(UNCERTAIN);
            }
            reply?;
            let deadline = Instant::now() + Duration::from_secs(7);
            while self.last_save.is_none() {
                let v = self.read(deadline).map_err(|_| UNCERTAIN)?;
                self.event(&v)?;
                if self.state.changing
                    || self.state.profile_generation != profile
                    || self.state.buffer_generation != buffer
                {
                    return Err(UNCERTAIN);
                }
            }
            self.last_save.take().ok_or(UNCERTAIN)
        })();
        self.last_save = None;
        self.state.pending = false;
        self.publish();
        result
    }
    fn session(&mut self, r: &Arc<Runtime>, eng: &Engine, rx: &mpsc::Receiver<Replay>) -> R<()> {
        let mut check = Instant::now();
        let mut render = check;
        while r.running() {
            if let Some(since) = self.paused_since {
                // OBS explicitly forbids polling during collection changes.
                if since.elapsed() > Duration::from_secs(30) {
                    return Err(WAIT);
                }
            } else {
                let scan = check.elapsed() >= Duration::from_secs(30)
                    || self.dirty
                        && (self.history.is_empty()
                            || check.elapsed() > Duration::from_millis(300));
                if scan {
                    match self.refresh() {
                        Err(PAUSE) => continue,
                        other => other?,
                    }
                    check = Instant::now();
                } else if self
                    .state
                    .confirmed
                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(5))
                {
                    match self.outputs() {
                        Err(PAUSE) => continue,
                        other => other?,
                    }
                }
                if self.updated && render.elapsed() >= Duration::from_millis(200) {
                    self.state.scenes = self.catalogue.list();
                    self.updated = false;
                    render = Instant::now();
                }
            }
            self.publish();
            if let Ok(request) = rx.try_recv() {
                if Instant::now() >= request.until
                    || !r.running()
                    || self.state.changing
                    || self.state.buffer_changing
                    || request.profile_generation != self.state.profile_generation
                    || request.buffer_generation != self.state.buffer_generation
                {
                    request.answer(Reply::Uncertain);
                    if r.running() {
                        eng.emit(Event::Notice(Notice::Warning(
                            crate::t("Состояние OBS изменилось. Запрос отменён.").into(),
                        )));
                    }
                    continue;
                }
                // A buffer control does not read or write FastClipper media.
                let _saving = if request.command == Command::Save {
                    let Some(permit) = eng.files.processing() else {
                        request.answer(Reply::Refused);
                        eng.emit(Event::Notice(Notice::Warning(
                            crate::t("Хранилище занято. Повтори сохранение после окончания операции.").into(),
                        )));
                        continue;
                    };
                    Some(permit)
                } else {
                    None
                };
                // Drain stale notifications before opening a new save window.
                match self.buffer_status() {
                    Ok(()) => {}
                    Err(PAUSE) => {
                        request.answer(Reply::Uncertain);
                        continue;
                    }
                    Err(reason) => {
                        request.answer(Reply::Uncertain);
                        return Err(reason);
                    }
                }
                let at = Instant::now();
                if at >= request.until
                    || !r.running()
                    || self.state.buffer_changing
                    || request.profile_generation != self.state.profile_generation
                    || request.buffer_generation != self.state.buffer_generation
                {
                    self.publish();
                    request.answer(Reply::Uncertain);
                    if r.running() {
                        eng.emit(Event::Notice(Notice::Warning(
                            crate::t("OBS ответила поздно или буфер изменился. Запрос отменён.").into(),
                        )));
                    }
                    continue;
                }
                if matches!(request.command, Command::StartBuffer | Command::StopBuffer) {
                    let start = request.command == Command::StartBuffer;
                    let result = if start {
                        self.start_buffer()
                    } else {
                        self.stop_buffer()
                    };
                    self.publish();
                    let notice = match result {
                        Ok(()) if start => Notice::Success(
                            crate::t("Буфер работает. Через несколько секунд можно сохранить первый повтор.").into(),
                        ),
                        Ok(()) => Notice::Success(crate::t("Буфер повтора остановлен.").into()),
                        Err(OFF | DECLINED) if start => Notice::Warning(
                            crate::t("OBS не запустила буфер. Проверь «Настройки → Вывод → Включить буфер повтора» в OBS и попробуй снова.").into(),
                        ),
                        Err(OFF) => Notice::Warning(crate::t("Буфер повтора уже выключен или недоступен.").into()),
                        Err(DECLINED) => Notice::Warning(crate::t("OBS не подтвердила остановку буфера.").into()),
                        Err(PAUSE) => Notice::Warning(crate::t("Состояние OBS изменилось. Проверь буфер.").into()),
                        Err(reason) => {
                            eng.emit(Event::Notice(Notice::Warning(
                                crate::t("OBS не подтвердила команду. Проверь состояние буфера.").into(),
                            )));
                            return Err(reason);
                        }
                    };
                    eng.emit(Event::Notice(notice));
                    continue;
                }
                if self.state.paused {
                    request.answer(Reply::Refused);
                    eng.emit(Event::Notice(Notice::Warning(
                        crate::t("Возобнови запись в OBS перед сохранением повтора.").into(),
                    )));
                    continue;
                }
                // Events after the user request do not belong to this replay.
                let history = self.history.clone();
                let result = self.save();
                if !r.running() {
                    return Ok(());
                }
                match result {
                    Ok(path) => {
                        // Only the clip settings belong on the import worker.
                        let cfg = Obs {
                            login: r.config.obs.login.clone(),
                            seconds: request.seconds.unwrap_or(r.config.obs.seconds),
                            source: r.config.obs.source.clone(),
                            ..Default::default()
                        };
                        eng.start(move |e| {
                            if let Err(error) = import(&e, &cfg, &path, history, at, request) {
                                e.emit(Event::Notice(Notice::Error(error)));
                            }
                        });
                    }
                    Err(msg) => {
                        // Only an explicit refusal can select Twitch. A socket
                        // failure, a malformed response or a missing saved event
                        // leaves the result unknown, even if the buffer stopped.
                        let refused = matches!(msg, OFF | DECLINED);
                        request.answer(if refused {
                            Reply::Refused
                        } else {
                            Reply::Uncertain
                        });
                        eng.emit(Event::Notice(Notice::Warning(
                            if refused { msg } else { UNCERTAIN }.into(),
                        )));
                        if !refused {
                            // Saved events carry no request ID. Never reuse
                            // this connection for a second save after timeout.
                            return Err(UNCERTAIN);
                        }
                    }
                }
            }
            match self.read(Instant::now() + Duration::from_millis(100)) {
                Ok(v) => self.event(&v)?,
                Err(WAIT) => {}
                Err(other) => return Err(other),
            }
        }
        let _ = self.ws.close(None);
        Ok(())
    }
}
pub(super) fn run(r: &Arc<Runtime>, eng: &Engine, rx: mpsc::Receiver<Replay>) {
    let mut delay = 1;
    while r.running() {
        let result = Session::connect(&r.config.obs, Some(Arc::downgrade(r))).and_then(|mut s| {
            let result = s.session(r, eng, &rx);
            if !s.history.is_empty() {
                delay = 1
            }
            result
        });
        if !r.running() {
            break;
        }
        if let Err(e) = result {
            let reason = if e == WAIT {
                let found = if cfg!(test) || std::env::var_os("FC_TEST").is_some() {
                    None
                } else {
                    process::running()
                };
                process::status(found)
            } else {
                crate::t(e)
            };
            r.lock()
                .obs
                .lost(crate::tf!("{reason} Повтор через {delay} с."));
            // A pending action is tied to this session and must never be
            // replayed after another OBS instance starts on the same port.
            while let Ok(request) = rx.try_recv() {
                request.answer(Reply::Uncertain);
            }
        }
        for _ in 0..(delay * 10) {
            if !r.running() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        delay = (delay * 2).min(15);
    }
}

#[path = "import.rs"]
mod recovery;
use recovery::import;
pub(crate) use recovery::{ImportRetry, Imports};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unconfirmed_capture_or_lost_connection_blocks_power_off() {
        let mut s = State::default();
        assert!(s.blocks_shutdown());
        s.connected = true;
        assert!(s.blocks_shutdown());
        s.confirmed = Some(Instant::now());
        assert!(!s.blocks_shutdown());
        s.pending = true;
        assert!(s.blocks_shutdown());
        s.pending = false;
        s.streaming = true;
        s.lost("offline".into());
        assert!(s.streaming);
        assert!(s.blocks_shutdown());
        s.streaming = false;
        assert!(s.blocks_shutdown());
        s.connected = true;
        s.confirmed = Some(Instant::now() - Duration::from_secs(90));
        assert!(s.blocks_shutdown());
    }
    #[test]
    fn bottom_right_aligned_crop() {
        let r = transform(
            &json!({"positionX":1920,"positionY":1080,"width":480,"height":270,"alignment":10}),
            1920.,
            1080.,
        )
        .unwrap();
        assert_eq!(r, [0.75, 0.75, 1., 1.]);
        assert!(transform(&json!({"width":1,"height":2}), 0., 0.).is_none());
        let cropped = json!({"sourceWidth":600,"height":270,"scaleX":1,"cropLeft":90,"cropRight":30,"positionX":1920,"positionY":1080,"alignment":10});
        assert_eq!(transform(&cropped, 1920., 1080.).unwrap(), r);
    }
    #[test]
    fn buffer_clamps_older_cues() {
        let now = Instant::now();
        let q = VecDeque::from([
            (now - Duration::from_secs(45), "one".into(), None),
            (
                now - Duration::from_secs(33),
                "two".into(),
                Some([0., 0., 0.3, 0.3]),
            ),
            (now - Duration::from_secs(4), "three".into(), None),
        ]);
        let items = cues(&q, now, 30.);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].scene, "two");
        assert_eq!(items[1].at, 26.);
        let mut c = Clip {
            duration: 30.,
            ..Default::default()
        };
        c.rest.insert("obs_scenes_v1".into(), json!(items));
        assert_eq!(layouts(&c).len(), 2);
        c.source = "Редактор".into();
        assert!(layouts(&c).is_empty());
    }
    #[test]
    fn authenticated_server_events_and_replay() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (tcp, _) = server.accept().unwrap();
            tcp.set_read_timeout(Some(TIME)).unwrap();
            let mut socket = tungstenite::accept(tcp).unwrap();
            let send = |w: &mut WebSocket<TcpStream>, j: Value| {
                w.send(Message::Text(j.to_string().into())).unwrap()
            };
            send(
                &mut socket,
                json!({"op":0,"d":{"authentication":{"challenge":"x","salt":"y"}}}),
            );
            let identify: Value =
                serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap();
            assert_eq!(
                identify["d"]["authentication"],
                authentication("demo", "y", "x")
            );
            send(&mut socket, json!({"op":2,"d":{"negotiatedRpcVersion":1}}));
            for _ in 0..7 {
                let req: Value =
                    serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap();
                let kind = req["d"]["requestType"].as_str().unwrap();
                let data = match kind {
                    "GetRecordStatus" | "GetStreamStatus" | "GetReplayBufferStatus" => {
                        json!({"outputActive":true})
                    }
                    "GetVideoSettings" => json!({"baseWidth":1920,"baseHeight":1080}),
                    "GetSceneList" => {
                        json!({"currentProgramSceneName":"A","scenes":[{"sceneName":"A"}]})
                    }
                    "GetSceneItemList" => {
                        json!({"sceneItems":[{"sceneItemEnabled":true,"sourceName":"cam","sceneItemTransform":{"positionX":0,"positionY":0,"width":480,"height":270}}]})
                    }
                    "SaveReplayBuffer" => {
                        send(
                            &mut socket,
                            json!({"op":5,"d":{"eventType":"ReplayBufferSaved","eventData":{"savedReplayPath":"fixture.mkv"}}}),
                        );
                        json!({})
                    }
                    _ => panic!("unexpected request"),
                };
                send(
                    &mut socket,
                    json!({"op":7,"d":{"requestId":req["d"]["requestId"],"requestStatus":{"result":true},"responseData":data}}),
                );
            }
        });
        let config = Obs {
            port,
            password: "demo".into(),
            source: "cam".into(),
            ..Default::default()
        };
        let mut c = Session::connect(&config, None).unwrap();
        c.refresh().unwrap();
        assert!(c.state.recording && c.state.replay && c.state.streaming);
        assert_eq!(c.history[0].2, Some([0., 0., 0.25, 0.25]));
        assert_eq!(c.save().unwrap(), "fixture.mkv");
        handle.join().unwrap();
        assert!(c.read(Instant::now() + TIME).is_err());
    }
}
