//! Native uploads to the two platform APIs. There is no API call on export,
//! on selecting a cover, or before confirmation except account discovery.
use super::form::Creator;
use super::media::Cover;
use super::transport::{Net, Payload, Transport, required};
use super::*;
use serde_json::{Value, json};
use std::io::Read;
use url::Url;

const YOUTUBE: &str =
    "https://www.googleapis.com/youtube/v3/channels?part=snippet&mine=true&maxResults=2";
const YT_START: &str =
    "https://www.googleapis.com/upload/youtube/v3/videos?uploadType=resumable&part=snippet,status";
const TT_USER: &str = "https://open.tiktokapis.com/v2/user/info/?fields=open_id,display_name";
const TT_PROFILE: &str = "https://open.tiktokapis.com/v2/post/publish/creator_info/query/";
const TT_START: &str = "https://open.tiktokapis.com/v2/post/publish/video/init/";
const TT_STATUS: &str = "https://open.tiktokapis.com/v2/post/publish/status/fetch/";

pub(super) fn creator(
    http: &impl Transport,
    site: Platform,
    token: &str,
) -> Result<Creator, String> {
    match site {
        Platform::YouTube => {
            let r = http.request(YOUTUBE, Some(token), Payload::Get)?;
            r.success()?;
            let items = r.data["items"]
                .as_array()
                .ok_or(crate::t("Не найден канал YouTube."))?;
            if items.len() != 1 {
                return Err(crate::t("Выбери один канал при входе в Google. Если канала ещё нет, создай его на YouTube.").into());
            }
            let name = required(&items[0], "/snippet/title")?;
            let handle = items[0]
                .pointer("/snippet/customUrl")
                .and_then(Value::as_str)
                .filter(|s| s.starts_with('@') && *s != name && !s.chars().any(char::is_control));
            Ok(Creator {
                id: required(&items[0], "/id")?,
                name: handle.map_or_else(|| name.clone(), |h| format!("{name} · {h}")),
                privacy: ["public", "unlisted", "private"].map(str::to_owned).into(),
                max_seconds: 180,
                allowed: [false; 3],
            })
        }
        Platform::TikTok => {
            let user = http.request(TT_USER, Some(token), Payload::Get)?.tiktok()?;
            let settings = http
                .request(TT_PROFILE, Some(token), Payload::Json(json!({})))?
                .tiktok()?;
            let private_only = auth::Config::for_site(site).is_none_or(|c| c.private_only());
            creator_tiktok(&user, &settings, private_only)
        }
    }
}

fn creator_tiktok(user: &Value, settings: &Value, private_only: bool) -> Result<Creator, String> {
    let id = required(user, "/user/open_id")?;
    let nickname = required(settings, "/creator_nickname")
        .or_else(|_| required(user, "/user/display_name"))?;
    let handle = required(settings, "/creator_username").ok();
    let name = if let Some(h) = handle {
        format!("{nickname} · @{}", h.trim_start_matches('@'))
    } else {
        nickname
    };
    let privacy: Vec<_> = settings["privacy_level_options"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| {
            matches!(
                *s,
                "SELF_ONLY"
                    | "PUBLIC_TO_EVERYONE"
                    | "MUTUAL_FOLLOW_FRIENDS"
                    | "FOLLOWER_OF_CREATOR"
            )
        })
        .filter(|s| !private_only || *s == "SELF_ONLY")
        .map(str::to_owned)
        .collect();
    let max_seconds = settings["max_video_post_duration_sec"]
        .as_u64()
        .unwrap_or_default()
        .min(600);
    if privacy.is_empty() || max_seconds == 0 {
        return Err(crate::t("Этот профиль TikTok сейчас не может публиковать видео.").into());
    }
    let allowed = ["comment_disabled", "duet_disabled", "stitch_disabled"]
        .map(|k| settings[k].as_bool() == Some(false));
    Ok(Creator {
        id,
        name,
        privacy,
        max_seconds,
        allowed,
    })
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(super) enum Receipt {
    Accepted {
        message: String,
        link: Option<String>,
    },
    Uncertain,
}
fn youtube_post(form: &PostForm) -> Value {
    json!({"snippet":{"title":form.title.trim(),"description":form.text,"categoryId":"22"},
           "status":{"privacyStatus":form.controls.privacy,"selfDeclaredMadeForKids":form.controls.for_kids,
                     "containsSyntheticMedia":form.controls.artificial}})
}
fn tiktok_post(form: &PostForm, bytes: u64, cover_ms: Option<u64>) -> Value {
    let c = &form.controls;
    let mut post = json!({"title":form.tiktok_caption(),"privacy_level":c.privacy,
        "disable_comment":!c.interactive[0],"disable_duet":!c.interactive[1],"disable_stitch":!c.interactive[2],
        "brand_organic_toggle":c.promo&&c.own,"brand_content_toggle":c.promo&&c.paid,"is_aigc":c.artificial});
    if let Some(ms) = cover_ms {
        post["video_cover_timestamp_ms"] = json!(ms)
    }
    let (size, count) = chunks(bytes, Platform::TikTok);
    json!({"post_info":post,"source_info":{"source":"FILE_UPLOAD","video_size":bytes,"chunk_size":size,"total_chunk_count":count}})
}

// TikTok folds an undersized tail into its previous chunk. YouTube accepts
// a separate final chunk; earlier chunks are multiples of 256 KiB.
fn chunks(total: u64, site: Platform) -> (u64, u64) {
    const BLOCK: u64 = 8 * 1024 * 1024;
    match site {
        Platform::TikTok if total < 2 * BLOCK => (total, 1),
        Platform::TikTok => (BLOCK, total / BLOCK),
        Platform::YouTube => (BLOCK.min(total), total.div_ceil(BLOCK)),
    }
}
fn checked_endpoint(raw: &str, site: Platform) -> Result<&str, String> {
    let Ok(url) = Url::parse(raw) else {
        return Err(crate::t("Площадка вернула неполный адрес загрузки.").into());
    };
    let host = url.host_str().unwrap_or_default();
    let ok = match site {
        Platform::YouTube => {
            matches!(
                host,
                "www.googleapis.com"
                    | "youtube.googleapis.com"
                    | "upload.youtube.com"
                    | "upload.googleapis.com"
            ) && url.path().starts_with("/upload/youtube/")
        }
        Platform::TikTok => {
            (host == "open-upload.tiktokapis.com"
                || (host.starts_with("open-upload-") && host.ends_with(".tiktokapis.com")))
                && url.path().starts_with("/video/")
        }
    };
    if !ok
        || url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err(
            crate::t("Не удалось подтвердить адрес загрузки. Клип остался на компьютере.").into(),
        );
    }
    Ok(raw)
}
fn video_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

pub(super) fn publish(
    form: &PostForm,
    media: &Media,
    cover: Option<&Cover>,
    stop: &AtomicBool,
    progress: &dyn Fn(u8),
) -> Result<Receipt, String> {
    let chosen = form.validate(media)?;
    let (current, grant) = accounts::resolve(form.site, &chosen.id)?;
    if chosen.id != current.id || chosen.name != current.name {
        return Err(crate::t("Аккаунт изменился. Сними галочку и выбери его заново.").into());
    }
    form.controls.legal(form.site, &current)?;
    media.supports(form.site, current.max_seconds)?;
    let mut file = media.upload_file()?;
    let job = Upload {
        form,
        token: &grant.access,
        total: media.length,
        mime: media.mime,
        cover,
        ms: cover.map(|c| media.clamp_ms(c.ms)),
        stop,
        progress,
    };
    job.send(&Net, &mut file)
}

struct Upload<'a> {
    form: &'a PostForm,
    token: &'a str,
    total: u64,
    mime: &'static str,
    cover: Option<&'a Cover>,
    ms: Option<u64>,
    stop: &'a AtomicBool,
    progress: &'a dyn Fn(u8),
}
impl Upload<'_> {
    fn send(&self, http: &impl Transport, file: &mut impl Read) -> Result<Receipt, String> {
        let site = self.form.site;
        if self.total == 0 {
            return Err(crate::t("Файл пуст.").into());
        }
        let (size, count) = chunks(self.total, site);
        self.check()?;
        let (endpoint, publish_id) = match site {
            Platform::YouTube => {
                let r = http.request(
                    YT_START,
                    Some(self.token),
                    Payload::Begin(youtube_post(self.form), self.total, self.mime),
                )?;
                r.success()?;
                (
                    r.location
                        .ok_or(crate::t("YouTube не вернул адрес загрузки."))?,
                    String::new(),
                )
            }
            Platform::TikTok => {
                let info = http
                    .request(
                        TT_START,
                        Some(self.token),
                        Payload::Json(tiktok_post(self.form, self.total, self.ms)),
                    )?
                    .tiktok()?;
                (
                    required(&info, "/upload_url")?,
                    required(&info, "/publish_id")?,
                )
            }
        };
        let url = checked_endpoint(&endpoint, site)?;
        let mut bytes = Vec::new();
        for n in 0..count {
            self.check()?;
            let last = n + 1 == count;
            let start = n * size;
            let end = if last { self.total } else { start + size };
            bytes.resize((end - start) as usize, 0);
            file.read_exact(&mut bytes)
                .map_err(|_| crate::t("Не удалось прочитать весь видеофайл."))?;
            self.check()?;
            let range = format!("bytes {start}-{}/{}", end - 1, self.total);
            // TikTok's upload host gets only a signed URL, never the API grant.
            let auth = (site == Platform::YouTube).then_some(self.token);
            let r = match http.request(url, auth, Payload::Video(&bytes, self.mime, range)) {
                Ok(r) => r,
                Err(_) if last => return Ok(Receipt::Uncertain),
                Err(message) => return Err(message),
            };
            if !last {
                let progress_ok = match site {
                    Platform::YouTube => {
                        r.code == 308 && r.range.as_deref() == Some(&format!("bytes=0-{}", end - 1))
                    }
                    Platform::TikTok => r.code == 206,
                };
                if !progress_ok {
                    if r.code == 200 || r.code == 201 {
                        return Ok(Receipt::Uncertain);
                    }
                    return Err(crate::t(
                        "Сервис не подтвердил часть видео. Загрузка остановлена.",
                    )
                    .into());
                }
                (self.progress)((end * 100 / self.total) as u8);
                continue;
            }
            if r.code >= 500 {
                return Ok(Receipt::Uncertain);
            }
            r.success()?;
            (self.progress)(100);
            match site {
                Platform::YouTube => {
                    validate_youtube_status(&r.data)?;
                    if !matches!(r.code, 200 | 201) {
                        return Ok(Receipt::Uncertain);
                    }
                    let Ok(id) = required(&r.data, "/id") else {
                        return Ok(Receipt::Uncertain);
                    };
                    if !video_id(&id) {
                        return Ok(Receipt::Uncertain);
                    }
                    return self.youtube_result(http, &id);
                }
                Platform::TikTok if r.code == 201 => return self.tiktok_result(http, &publish_id),
                _ => return Ok(Receipt::Uncertain),
            }
        }
        Err(crate::t("Загрузка не началась.").into())
    }
    fn check(&self) -> Result<(), String> {
        if self.stop.load(Ordering::Acquire) {
            Err(crate::t("Загрузка отменена.").into())
        } else {
            Ok(())
        }
    }
    fn wait(&self, round: usize) -> bool {
        if round > 0 {
            for _ in 0..30 {
                if self.stop.load(Ordering::Acquire) {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        !self.stop.load(Ordering::Acquire)
    }
    fn youtube_result(&self, http: &impl Transport, id: &str) -> Result<Receipt, String> {
        let link = Some(format!("https://www.youtube.com/shorts/{id}"));
        let accepted = |s: &str| {
            Ok(Receipt::Accepted {
                message: s.into(),
                link: link.clone(),
            })
        };
        let Some(cover) = self.cover else {
            return accepted(crate::t(
                "YouTube принял клип. Обработка может занять несколько минут.",
            ));
        };
        let url = format!(
            "https://www.googleapis.com/youtube/v3/videos?part=processingDetails,status&id={id}"
        );
        for n in 0..20 {
            if !self.wait(n) {
                break;
            }
            let Ok(r) = http.request(&url, Some(self.token), Payload::Get) else {
                break;
            };
            if r.success().is_err() {
                break;
            }
            validate_youtube_status(&r.data["items"][0])?;
            match r
                .data
                .pointer("/items/0/processingDetails/processingStatus")
                .and_then(Value::as_str)
            {
                Some("succeeded") => {
                    if self.stop.load(Ordering::Acquire) {
                        break;
                    }
                    let url = format!(
                        "https://youtube.googleapis.com/upload/youtube/v3/thumbnails/set?videoId={id}&uploadType=media"
                    );
                    if http
                        .request(&url, Some(self.token), Payload::Cover(&cover.jpeg))
                        .is_ok_and(|r| r.success().is_ok())
                    {
                        return accepted(crate::t("YouTube принял клип и обложку."));
                    }
                    break;
                }
                _ => {}
            }
        }
        accepted(crate::t(
            "YouTube принял клип. Обложку не удалось применить. Добавь её в Studio.",
        ))
    }
    fn tiktok_result(&self, http: &impl Transport, id: &str) -> Result<Receipt, String> {
        for n in 0..15 {
            if !self.wait(n) {
                break;
            }
            let status = http
                .request(
                    TT_STATUS,
                    Some(self.token),
                    Payload::Json(json!({"publish_id":id})),
                )
                .and_then(|r| r.tiktok());
            let Ok(status) = status else { break };
            match status["status"].as_str() {
                Some("PUBLISH_COMPLETE") => {
                    return Ok(Receipt::Accepted {
                        message: crate::t("Клип опубликован в TikTok.").into(),
                        link: None,
                    });
                }
                Some("FAILED") => {
                    return Err(match status["fail_reason"].as_str() {
                        Some("duration_check_failed") => {
                            crate::t("TikTok отклонил длительность клипа.")
                        }
                        Some("file_format_check_failed" | "frame_rate_check_failed") => {
                            crate::t("TikTok не поддерживает параметры файла. Экспортируй в MP4.")
                        }
                        _ => crate::t("TikTok отклонил публикацию. Проверь уведомления аккаунта."),
                    }
                    .into());
                }
                Some("PROCESSING_UPLOAD" | "PROCESSING_DOWNLOAD") => {}
                _ => break,
            }
        }
        Ok(Receipt::Accepted {
            message: crate::t("TikTok принял файл. Проверь результат обработки в TikTok Studio.")
                .into(),
            link: None,
        })
    }
}
fn validate_youtube_status(data: &Value) -> Result<(), String> {
    if matches!(
        data.pointer("/status/uploadStatus").and_then(Value::as_str),
        Some("failed" | "rejected" | "deleted")
    ) || matches!(
        data.pointer("/processingDetails/processingStatus")
            .and_then(Value::as_str),
        Some("failed" | "terminated")
    ) {
        return Err(crate::t(
            "YouTube отклонил клип или не смог его обработать. Проверь причину в Studio.",
        )
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests;

#[cfg(test)]
#[path = "probe_b.rs"]
mod probe_b;
