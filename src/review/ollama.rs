//! Only the local Ollama process can receive a frame. The catalog query, pull
//! and inference all bypass system proxies and never follow redirects.
use super::{MODEL, Review, media::Sample};
use serde_json::{Value, json};

use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::Duration;

const PORT: u16 = 11434;
const INSTRUCTIONS: &str = include_str!("rating.txt");
const OFFLINE: &str = "Ollama не отвечает. Запусти её и проверь снова.";
const START_FAILED: &str = "Ollama не смогла запустить модель. Проверь свободную память.";
const MISSING: &str = "Установи Qwen3‑VL 2B Instruct в «Настройки → Нейросети».";
fn agent(seconds: u64) -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(3)))
        .timeout_global(Some(Duration::from_secs(seconds)))
        .timeout_per_read(Some(Duration::from_secs(seconds.min(210))))
        .build()
        .into()
}
fn url(port: u16, op: &str) -> String {
    format!("http://127.0.0.1:{port}/api/{op}")
}

pub(super) fn tags(text: &str) -> Option<bool> {
    let obj: Value = serde_json::from_str(text).ok()?;
    Some(obj.get("models")?.as_array()?.iter().any(|entry| {
        let local = entry
            .get("remote_host")
            .and_then(Value::as_str)
            .is_none_or(str::is_empty)
            && entry
                .get("remote_model")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty);
        local
            && entry
                .get("name")
                .or_else(|| entry.get("model"))
                .and_then(Value::as_str)
                == Some(MODEL)
    }))
}
pub(super) fn available(port: u16) -> Result<bool, String> {
    agent(4)
        .get(url(port, "tags"))
        .call()
        .ok()
        .and_then(|mut response| {
            let text = response
                .body_mut()
                .with_config()
                .limit(2 * 1024 * 1024)
                .read_to_string()
                .ok()?;
            tags(&text)
        })
        .ok_or_else(|| OFFLINE.to_owned())
}
fn rating_schema(visual: bool) -> Value {
    let mark = json!({"type":"integer","enum":(0..=super::rubric::SCALE).collect::<Vec<_>>()});
    // Keep the factual observation ahead of the marks and bound it so the
    // local model still has room to produce every mandatory numeric field.
    let mut schema = json!({"type":"object","properties":{
        "action":{"type":"string","maxLength":super::ACTION_LIMIT},
        "event":mark,"payoff":mark,"context":mark,"ending":mark,"pace":mark},
        "required":["action","event","payoff","context","ending","pace"],
        "additionalProperties":false});
    if visual {
        schema["properties"]["basis"] = json!({"type":"string","enum":["test","talk","routine","event"]});
        schema["required"]
            .as_array_mut()
            .unwrap()
            .insert(1, json!("basis"));
    }
    schema
}

pub(super) fn request(s: &Sample, gpu: bool) -> Value {
    let prompt = format!(
        "Кадров — {}, длительность {:.1} с. Читай слева направо, сверху вниз. Расшифровки нет.",
        s.count, s.seconds
    );
    let mut body = json!({
        "model":MODEL, "system":INSTRUCTIONS,"prompt":prompt,
        "images":[crate::kick::b64(&s.jpeg)],"format":rating_schema(true),
        "stream":false,"keep_alive":0,
        "options":{"temperature":0,"seed":42,"num_ctx":4096,"num_predict":256}
    });
    if !gpu {
        body["options"]["num_gpu"] = 0.into();
    }
    body
}

pub(super) fn speech_request(s: &Sample, gpu: bool) -> Value {
    let mut body = json!({
        "model":MODEL, "system":include_str!("speech.txt"),
        "prompt":format!("Слова из клипа: {}",json!(s.spoken)),"format":rating_schema(false),
        "stream":false,"keep_alive":0,
        "options":{"temperature":0,"seed":42,"repeat_penalty":1.09,"num_ctx":4096,"num_predict":256}
    });
    if !gpu {
        body["options"]["num_gpu"] = 0.into();
    }
    body
}

#[derive(Clone, Copy)]
pub(super) struct Local(pub(super) u16);
impl Default for Local {
    fn default() -> Self {
        Self(PORT)
    }
}
impl Local {
    pub(super) fn ready(self) -> Result<(), String> {
        if available(self.0)? {
            Ok(())
        } else {
            Err(MISSING.into())
        }
    }
    pub(super) fn review(self, sample: &Sample, gpu: bool, stop: &AtomicBool) -> Result<Review, String> {
        let mut gpu = gpu && crate::store::neural_gpu();
        let mut run = |speech: bool| {
            let make = |gpu| {
                if speech {
                    speech_request(sample, gpu)
                } else {
                    request(sample, gpu)
                }
            };
            let result = self.infer(make(gpu), sample.count, speech, stop);
            if gpu && result.as_ref().is_err_and(|e| e == START_FAILED) && !stop.load(Ordering::Acquire) {
                gpu = false;
                return self.infer(make(false), sample.count, speech, stop);
            }
            result
        };
        let visual = run(false);
        if stop.load(Ordering::Acquire) || sample.spoken.is_empty() {
            return visual;
        }
        let speech = run(true).map(|mut r| {
            super::speech::guard(&sample.spoken, &mut r);
            r
        });
        if stop.load(Ordering::Acquire) {
            return Err("Остановлено.".into());
        }
        match (visual, speech) {
            (Err(e), Err(_)) => Err(e),
            (v, s) => super::combine_reviews(v.ok(), s.ok()).ok_or_else(|| "Недостаточно данных.".into()),
        }
    }
    fn infer(self, body: Value, frames: u8, speech: bool, stop: &AtomicBool) -> Result<Review, String> {
        let raw = self.generate(body, stop)?;
        Review::parse(&raw, speech, frames)
    }

    pub(super) fn generate(self, mut body: Value, stop: &AtomicBool) -> Result<String, String> {
        if stop.load(Ordering::Acquire) || !crate::store::neural() {
            return Err("Остановлено.".into());
        }
        // A non-responsive external service cannot hold up a Stop or a queue restart.
        // This thread owns no file, store, process or queue handle.
        let ai = crate::performance::acquire_ai(stop)?;
        let slot = ai.0.clone();
        body["options"]["num_thread"] = crate::performance::ai_threads().into();
        // The bundled instance lives exclusively inside the current job. Keep
        // its weights warm for adjacent candidates and the speech pass. Leave
        // an independently running Ollama on its existing unload policy.
        if self.0 != PORT {
            body["keep_alive"] = "45s".into();
        }
        let (tx, rx) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("fc-model-response".into())
            .spawn(move || {
                // Stop can return before the local HTTP server responds.
                // Keep its slot reserved until this request actually finishes.
                let _slot = slot;
                let _ = tx.send(self.post(body));
            })
            .map_err(|_| "Не удалось отправить запрос локальной модели.")?;
        loop {
            if stop.load(Ordering::Acquire) {
                return Err("Остановлено.".into());
            }
            match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(result) => return result,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("Прерван локальный анализ.".into());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
    fn post(self, body: Value) -> Result<String, String> {
        let mut response = agent(240)
            .post(url(self.0, "generate"))
            .send_json(body)
            .map_err(|e| match e {
                ureq::Error::StatusCode(404) => MISSING,
                ureq::Error::StatusCode(500 | 503) => START_FAILED,
                _ => "Ollama не завершила разбор. Проверь подключение в «Нейросетях».",
            })?;
        let value: Value = response
            .body_mut()
            .with_config()
            .limit(512 * 1024)
            .read_json()
            .map_err(|_| "Неполный ответ Ollama.")?;
        if value["done"] != true || value["done_reason"] == "length" || value.get("error").is_some() {
            return Err("Модель не закончила разбор.".into());
        }
        Ok(value["response"].as_str().ok_or("Нет ответа модели.")?.to_owned())
    }
}

pub(crate) fn external_ready() -> bool {
    available(PORT) == Ok(true)
}
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub(crate) enum Availability {
    #[default]
    Unknown,
    Checking,
    Offline,
    Ready,
}
#[derive(Default)]
pub(crate) struct Installer {
    pub state: Availability,
    rx: Option<mpsc::Receiver<Availability>>,
}
impl Installer {
    pub(crate) fn running(&self) -> bool {
        self.rx.is_some()
    }
    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(state) => {
                    self.state = state;
                    self.rx = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.state = Availability::Offline;
                    self.rx = None;
                }
                Err(_) => ctx.request_repaint_after(Duration::from_millis(300)),
            }
        }
    }
    pub fn cancel(&mut self) {
        self.rx = None;
        self.state = Availability::Unknown;
    }
    pub fn start(&mut self) {
        if self.rx.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        self.state = Availability::Checking;
        let _ = std::thread::Builder::new()
            .name("fc-qwen-check".into())
            .spawn(move || {
                let ready = if external_ready() {
                    Availability::Ready
                } else {
                    Availability::Offline
                };
                let _ = tx.send(ready);
            });
    }
}
