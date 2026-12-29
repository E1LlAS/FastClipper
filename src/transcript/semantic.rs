//! Optional local Ollama embeddings. Only installed, non-remote embedding models
//! are eligible. No automatic pull, proxy, redirects, public host or cloud fallback.
use super::{Hit, Transcript, catalog::Control};
use crate::store;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::time::Duration;

const NEED_MODEL: &str = "Скачай BGE-M3 в разделе «Настройки → Нейросети» или запусти Ollama с моделью для поиска.";
fn client() -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(2)))
        .timeout_global(Some(Duration::from_secs(90)))
        .build()
        .into()
}
fn local(v: &Value) -> Option<(String, String)> {
    let models = v["models"].as_array()?;
    for wanted in [
        "bge-m3",
        "qwen3-embedding",
        "embeddinggemma",
        "nomic-embed-text",
        "mxbai-embed-large",
        "all-minilm",
    ] {
        for m in models {
            let Some(name) = m["name"].as_str().or_else(|| m["model"].as_str()) else {
                continue;
            };
            let Some(digest) = m["digest"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            if name.split(':').next() != Some(wanted)
                || !name.bytes().all(|c| {
                    c.is_ascii_lowercase()
                        || c.is_ascii_digit()
                        || matches!(c, b'-' | b':' | b'.' | b'_')
                })
                || name.contains("cloud")
                || name.contains("remote")
                || ["remote_host", "remote_model"]
                    .iter()
                    .any(|key| !m[*key].is_null() && m[*key].as_str() != Some(""))
            {
                continue;
            }
            return Some((name.into(), digest.into()));
        }
    }
    None
}
fn quantize(row: &Value) -> Result<Vec<i8>, String> {
    let x = row
        .as_array()
        .filter(|x| (32..=16384).contains(&x.len()))
        .ok_or(crate::t("Недопустимый размер вектора Ollama."))?;
    let scale = x
        .iter()
        .filter_map(Value::as_f64)
        .map(f64::abs)
        .fold(0., f64::max);
    if scale < 1e-12 || !scale.is_finite() {
        return Err(crate::t("Пустой вектор Ollama.").into());
    }
    x.iter()
        .map(|n| {
            n.as_f64()
                .filter(|x| x.is_finite())
                .map(|x| (127. * x / scale).round() as i8)
                .ok_or(crate::t("Некорректный ответ Ollama.").into())
        })
        .collect()
}
fn cosine(a: &[i8], b: &[i8]) -> Option<f32> {
    if a.len() != b.len() || a.is_empty() {
        return None;
    }
    let (mut aa, mut bb, mut ab) = (0f64, 0f64, 0f64);
    for (&x, &y) in a.iter().zip(b) {
        let (x, y) = (x as f64, y as f64);
        aa += x * x;
        bb += y * y;
        ab += x * y;
    }
    (aa > 0. && bb > 0.).then(|| (ab / (aa * bb).sqrt()).clamp(-1., 1.) as f32)
}
pub(super) struct Query {
    runtime: crate::review::EmbeddingSession,
    client: ureq::Agent,
    name: String,
    digest: String,
    vector: Vec<i8>,
    phrase: String,
}
impl Query {
    pub fn new(phrase: &str, task: &Control) -> Result<Self, String> {
        store::require_neural()?;
        let client = client();
        let runtime=crate::review::EmbeddingSession::open(&task.stop)?;
        let data = client
            .get(runtime.url("tags"))
            .call()
            .map_err(|_| NEED_MODEL)?
            .body_mut()
            .with_config()
            .limit(2 * 1024 * 1024)
            .read_json::<Value>()
            .map_err(|_| NEED_MODEL)?;
        let (name, digest) = local(&data).ok_or(NEED_MODEL)?;
        let mut query = Self {
            runtime,
            client,
            name,
            digest,
            vector: vec![],
            phrase: phrase.chars().take(400).collect(),
        };
        query.vector = query
            .embed(&[phrase.to_owned()], true, task)?
            .pop()
            .ok_or(crate::t("Пустой ответ Ollama."))?;
        Ok(query)
    }
    fn embed(&self, texts: &[String], query: bool, task: &Control) -> Result<Vec<Vec<i8>>, String> {
        task.wait()?;
        let _ai = crate::performance::acquire_ai(&task.stop)?;
        let prefix = match (self.name.split(':').next(), query) {
            (Some("nomic-embed-text"), true) => "search_query: ",
            (Some("nomic-embed-text"), false) => "search_document: ",
            (Some("mxbai-embed-large"), true) => {
                "Represent this sentence for searching relevant passages: "
            }
            _ => "",
        };
        let inputs = texts
            .iter()
            .map(|t| format!("{prefix}{t}"))
            .collect::<Vec<_>>();
        let output = self
            .client
            .post(self.runtime.url("embed"))
            .send_json(json!({"model":self.name,"input":inputs,"truncate":true,"keep_alive":0,"options":crate::performance::ollama_options()}))
            .map_err(|_| crate::t("Локальная Ollama не смогла вычислить эмбеддинги."))?
            .body_mut()
            .with_config()
            .limit(16 * 1024 * 1024)
            .read_json::<Value>()
            .map_err(|_| crate::t("Ошибка чтения ответа Ollama."))?;
        output["embeddings"]
            .as_array()
            .filter(|a| a.len() == texts.len())
            .ok_or(crate::t("Не все фразы проиндексированы."))?
            .iter()
            .map(quantize)
            .collect()
    }
    pub fn find(
        &self,
        key: &str,
        text: &Transcript,
        task: &Control,
    ) -> Result<Vec<(Hit, f32)>, String> {
        let spans = spans(text);
        let id = vector_key(key, &self.name, &self.digest, text, &spans);
        let root = crate::storage::transcripts().join("vectors");
        let path = root.join(format!("{id}.vec.gz"));
        if spans.is_empty() {
            return Ok(vec![]);
        }
        let vectors = if let Some(cached) =
            store::read_packed::<Vec<Vec<i8>>>(&path, 256 * 1024 * 1024).filter(|vectors| {
                vectors.len() == spans.len() && vectors.iter().all(|v| v.len() == self.vector.len())
            }) {
            cached
        } else {
            let mut rows = Vec::with_capacity(spans.len());
            for group in spans.chunks(16) {
                task.wait()?;
                task.report(
                    crate::tf!(
                        "Смысловой индекс · {} · {} / {}",
                        self.name,
                        rows.len(),
                        spans.len()
                    ),
                    rows.len() as f64 / spans.len() as f64,
                );
                let texts = group
                    .iter()
                    .map(|h| {
                        text.words[h.first..=h.last]
                            .iter()
                            .map(|w| w.text.as_str())
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .collect::<Vec<_>>();
                rows.extend(self.embed(&texts, false, task)?);
            }
            task.wait()?;
            std::fs::create_dir_all(&root).map_err(|e| e.to_string())?;
            store::write_packed(&path, &rows).map_err(|e| e.to_string())?;
            rows
        };
        let min = if self.name.starts_with("bge-m3") {
            crate::edit::clip_review::SEMANTIC_MIN_SCORE as f32
        } else {
            0.55
        };
        let mut scored = spans
            .into_iter()
            .zip(vectors)
            .filter_map(|(h, v)| cosine(&self.vector, &v).map(|s| (h, s)))
            .filter(|(_, sim)| *sim >= min)
            .collect::<Vec<_>>();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut top: Vec<(Hit, f32)> = vec![];
        for (h, score) in scored {
            let passage = text.words[h.first..=h.last]
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            if crate::edit::clip_review::combine_search(&self.phrase, &[passage], vec![0])
                .is_empty()
            {
                continue;
            }
            if top
                .iter()
                .all(|(m, _)| m.last < h.first || m.first > h.last)
            {
                top.push((h, score));
            }
            if top.len() == 40 {
                break;
            }
        }
        Ok(top)
    }
}
// Timings affect embeddings only when a word moves across a phrase boundary.
// Two different segmentations can have the same number of phrases.
fn vector_key(key: &str, name: &str, digest: &str, text: &Transcript, hits: &[Hit]) -> String {
    let mut fingerprint = Sha256::new();
    fingerprint.update(format!("v3\0{key}\0{name}\0{digest}\0"));
    fingerprint.update((text.words.len() as u64).to_le_bytes());
    for word in &text.words {
        fingerprint.update((word.text.len() as u64).to_le_bytes());
        fingerprint.update(word.text.as_bytes());
    }
    for hit in hits {
        fingerprint.update((hit.first as u64).to_le_bytes());
        fingerprint.update((hit.last as u64).to_le_bytes());
    }
    format!("{:x}", fingerprint.finalize())
}

fn spans(t: &Transcript) -> Vec<Hit> {
    let mut hits = vec![];
    let mut start = 0;
    while start < t.words.len() {
        let mut end = start;
        while end + 1 < t.words.len()
            && end - start < 31
            && t.words[end + 1].t0 - t.words[end].t1 < 3.
            && t.words[end + 1].t0 - t.words[start].t0 < 22.
        {
            end += 1;
        }
        hits.push(Hit {
            first: start,
            last: end,
        });
        if end + 1 == t.words.len() {
            break;
        }
        start = if end - start >= 24 && t.words[end + 1].t0 - t.words[end].t1 < 3. {
            end - 5
        } else {
            end + 1
        };
    }
    hits
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cloud_and_generation_models_never_receive_the_transcript() {
        assert_eq!(
            local(
                &json!({"models":[{"name":"bge-m3:cloud","digest":"x"},{"name":"qwen3-embedding:1b","digest":"x","remote_model":"private"},{"name":"qwen3-vl:2b","digest":"y"}]})
            ),
            None
        );
        assert_eq!(
            local(&json!({"models":[{"name":"bge-m3:latest","digest":"abc"}]})),
            Some(("bge-m3:latest".into(), "abc".into()))
        );
        assert_eq!(cosine(&[1, 2], &[2, 4]), Some(1.));
        assert_eq!(cosine(&[1, 2], &[2, -1]), Some(0.));
        assert_eq!(cosine(&[1, 2], &[1]), None);
    }
    #[test]
    fn resegmenting_the_same_words_invalidates_only_the_changed_index() {
        let estimate = |times: [f64; 4]| {
            let text = Transcript {
                duration: 12.,
                words: times.into_iter().enumerate().map(|(index, t0)| super::super::Word {
                    t0, t1: t0 + 0.5, text: format!("слово{index}"),
                }).collect(),
            };
            let hits = spans(&text);
            assert_eq!(hits.len(), 2);
            vector_key("clip", "local", "revision", &text, &hits)
        };
        let original = estimate([0., 1., 7., 8.]);
        assert_ne!(original, estimate([0., 5., 6., 7.]));
        assert_eq!(original, estimate([0.1, 1.1, 7.1, 8.1]));
    }

    #[test]
    fn never_join_distant_utterances_into_one_search_result() {
        let words = [0., 1., 7430., 7431.]
            .into_iter()
            .map(|t0| super::super::Word {
                t0,
                t1: t0 + 0.5,
                text: "слово".into(),
            })
            .collect();
        let hits = spans(&Transcript {
            duration: 9000.,
            words,
        });
        assert_eq!(hits, [Hit { first: 0, last: 1 }, Hit { first: 2, last: 3 }]);
    }
}
