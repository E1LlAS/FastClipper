//! Bound all responses and disable redirects. Neither bearer tokens nor signed
//! upload URLs can end up in the user-facing errors or the diagnostics log.
use super::*;
use serde_json::Value;

pub(super) enum Payload<'a> {
    Get,
    Json(Value),
    Begin(Value, u64, &'static str),
    Video(&'a [u8], &'static str, String),
    Cover(&'a [u8]),
}
pub(super) struct Response {
    pub code: u16,
    pub data: Value,
    pub location: Option<String>,
    pub range: Option<String>,
}
pub(super) trait Transport {
    fn request(
        &self,
        url: &str,
        token: Option<&str>,
        payload: Payload<'_>,
    ) -> Result<Response, String>;
}
pub(super) struct Net;
impl Transport for Net {
    fn request(
        &self,
        url: &str,
        token: Option<&str>,
        payload: Payload<'_>,
    ) -> Result<Response, String> {
        let local = super::auth::local_broker(url);
        if !url.starts_with("https://") && !local {
            return Err(crate::t("Площадка вернула неподдерживаемый адрес.").into());
        }
        let transfer = matches!(payload, Payload::Video(..) | Payload::Cover(..));
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(if transfer { 180 } else { 25 })))
            .timeout_connect(Some(Duration::from_secs(10)))
            .https_only(!local)
            .proxy(None)
            .build()
            .into();
        let bearer = token.map(|s| format!("Bearer {s}"));
        let response = match payload {
            Payload::Get => {
                let mut req = agent.get(url);
                if let Some(value) = bearer {
                    req = req.header("Authorization", value);
                }
                req.call()
            }
            Payload::Video(bytes, mime, range) => {
                let mut req = agent
                    .put(url)
                    .header("Content-Type", mime)
                    .header("Content-Range", range);
                if let Some(value) = bearer {
                    req = req.header("Authorization", value);
                }
                req.send(bytes)
            }
            _ => {
                let mut req = agent.post(url);
                if let Some(value) = bearer {
                    req = req.header("Authorization", value);
                }
                match payload {
                    Payload::Begin(json, size, mime) => req
                        .header("X-Upload-Content-Length", size.to_string())
                        .header("X-Upload-Content-Type", mime)
                        .send_json(json),
                    Payload::Json(json) => req
                        .header("Content-Type", "application/json; charset=UTF-8")
                        .send_json(json),
                    Payload::Cover(bytes) => req.header("Content-Type", "image/jpeg").send(bytes),
                    _ => unreachable!(),
                }
            }
        };
        let mut response = response
            .map_err(|_| crate::t("Нет ответа от сервиса. Проверь подключение к интернету."))?;
        let code = response.status().as_u16();
        let header = |key: &str| {
            response
                .headers()
                .get(key)
                .and_then(|v| v.to_str().ok())
                .map(str::to_owned)
        };
        let location = header("location");
        let range = header("range");
        let body = response
            .body_mut()
            .with_config()
            .limit(512 * 1024)
            .read_to_vec()
            .map_err(|_| crate::t("Не удалось прочитать ответ сервиса."))?;
        let data = serde_json::from_slice(&body).unwrap_or_default();
        Ok(Response {
            code,
            data,
            location,
            range,
        })
    }
}
impl Response {
    pub fn success(&self) -> Result<(), String> {
        match self.code {
            200..=299 => Ok(()),
            401 => Err(crate::t("Вход устарел. Подключи аккаунт заново.").into()),
            403 => Err(crate::t(
                "Сервис не разрешил действие. Проверь права приложения и доступ аккаунта.",
            )
            .into()),
            429 => Err(crate::t("Достигнут лимит запросов. Попробуй позже.").into()),
            500..=599 => Err(crate::t("Сервис временно недоступен. Попробуй позже.").into()),
            c => Err(crate::tf!("Сервис отклонил запрос (HTTP {c}).")),
        }
    }
    pub fn tiktok(self) -> Result<Value, String> {
        match self.data.pointer("/error/code").and_then(Value::as_str) {
            Some("ok") if (200..300).contains(&self.code) => {
                return self
                    .data
                    .get("data")
                    .cloned()
                    .ok_or(crate::t("TikTok не вернул данные.").into());
            }
            Some("unaudited_client_can_only_post_to_private_accounts") => {
                return Err(crate::t(
                    "Для тестирования TikTok нужен закрытый аккаунт и доступ «Только я».",
                )
                .into());
            }
            Some("privacy_level_option_mismatch") => {
                return Err(
                    crate::t("В профиле TikTok изменился доступ. Выбери аккаунт заново.").into(),
                );
            }
            Some(
                "spam_risk_too_many_posts"
                | "reached_active_user_cap"
                | "spam_risk_user_banned_from_posting",
            ) => {
                return Err(crate::t(
                    "TikTok ограничил публикацию. Проверь уведомления и дневной лимит.",
                )
                .into());
            }
            Some("scope_not_authorized" | "access_token_invalid") => {
                return Err(crate::t("Подключи TikTok заново и разреши публикацию видео.").into());
            }
            _ => {}
        }
        self.success()?;
        Err(crate::t("TikTok отклонил запрос. Проверь настройки профиля.").into())
    }
}
pub(super) fn required(data: &Value, key: &str) -> Result<String, String> {
    data.pointer(key)
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty() && s.len() <= 8192 && !s.chars().any(char::is_control))
        .map(str::to_owned)
        .ok_or(crate::t("Сервис вернул неполные данные.").into())
}
