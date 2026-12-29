use super::super::transport::Response;
use super::*;
use std::cell::RefCell;

const YT: &str =
    "https://www.googleapis.com/upload/youtube/v3/videos?upload_id=test&uploadType=resumable";
const TT: &str = "https://open-upload.tiktokapis.com/video/?upload_id=one&upload_token=test";
fn result(code: u16, data: Value) -> Result<Response, String> {
    Ok(Response {
        code,
        data,
        location: None,
        range: None,
    })
}
struct Mock<F>(F);
impl<F: Fn(&str, Option<&str>, Payload<'_>) -> Result<Response, String>> Transport for Mock<F> {
    fn request(&self, url: &str, t: Option<&str>, p: Payload<'_>) -> Result<Response, String> {
        (self.0)(url, t, p)
    }
}
fn fake(f: &PostForm, total: u64, http: &impl Transport) -> Result<Receipt, String> {
    let c = Cover::new(1, 1, &[1, 2, 3], 1333).unwrap();
    let job = Upload {
        form: f,
        token: "fixture",
        total,
        mime: "video/mp4",
        cover: Some(&c),
        ms: Some(c.ms),
        stop: &AtomicBool::new(false),
        progress: &|_| {},
    };
    job.send(http, &mut std::io::repeat(23).take(total))
}
#[test]
fn tiktok_uses_signed_url_and_real_cover_time_without_bearer_after_init() {
    let mut f = PostForm::new(Platform::TikTok, &Clip::default());
    f.controls.privacy = "SELF_ONLY".into();
    let seen = RefCell::new(Vec::new());
    let transport = Mock(|url: &str, token: Option<&str>, p: Payload<'_>| {
        seen.borrow_mut().push(url.to_string());
        match (url, p) {
            (TT_START, Payload::Json(json)) => {
                assert_eq!(token, Some("fixture"));
                assert_eq!(json["post_info"]["video_cover_timestamp_ms"], 1333);
                assert_eq!(json["post_info"]["privacy_level"], "SELF_ONLY");
                assert_eq!(json["post_info"]["disable_duet"], true);
                assert_eq!(json["source_info"]["total_chunk_count"], 2);
                result(
                    200,
                    json!({"data":{"upload_url":TT,"publish_id":"p"},"error":{"code":"ok"}}),
                )
            }
            (TT, Payload::Video(bytes, mime, range)) => {
                assert!(token.is_none());
                assert_eq!(mime, "video/mp4");
                assert_eq!(bytes.first(), Some(&23));
                if range.starts_with("bytes 0-") {
                    assert_eq!(range, "bytes 0-8388607/16777229");
                    result(206, Value::Null)
                } else {
                    assert_eq!(range, "bytes 8388608-16777228/16777229");
                    result(201, Value::Null)
                }
            }
            (TT_STATUS, Payload::Json(json)) => {
                assert_eq!(token, Some("fixture"));
                assert_eq!(json["publish_id"], "p");
                result(
                    200,
                    json!({"data":{"status":"PUBLISH_COMPLETE"},"error":{"code":"ok"}}),
                )
            }
            _ => panic!("unexpected request"),
        }
    });
    let r = fake(&f, 16_777_229, &transport).unwrap();
    assert!(matches!(r, Receipt::Accepted { .. }));
    assert_eq!(&*seen.borrow(), &[TT_START, TT, TT, TT_STATUS]);
}
#[test]
fn youtube_sets_cover_only_after_processing_and_never_resends_video_for_a_bad_cover() {
    let f = PostForm::new(Platform::YouTube, &Clip::default());
    let seen = RefCell::new(Vec::new());
    let transport = Mock(|url: &str, token: Option<&str>, p: Payload<'_>| {
        assert_eq!(token, Some("fixture"));
        seen.borrow_mut().push(url.to_owned());
        match (url, p) {
            (YT_START, Payload::Begin(_, 100, "video/mp4")) => Ok(Response {
                code: 200,
                location: Some(YT.into()),
                data: Value::Null,
                range: None,
            }),
            (YT, Payload::Video(_, _, range)) => {
                assert_eq!(range, "bytes 0-99/100");
                result(201, json!({"id":"abc_def"}))
            }
            (_, Payload::Get) if url.contains("processingDetails") => result(
                200,
                json!({"items":[{"processingDetails":{"processingStatus":"succeeded"}}]}),
            ),
            (_, Payload::Cover(data)) if url.contains("thumbnails/set") => {
                assert!(data.starts_with(&[255, 216]));
                result(403, Value::Null)
            }
            _ => panic!("unexpected request"),
        }
    });
    let receipt = fake(&f, 100, &transport).unwrap();
    assert!(
        matches!(receipt,Receipt::Accepted{link:Some(_),message} if message.contains("Обложку"))
    );
    assert_eq!(seen.borrow().len(), 4);
}
#[test]
fn last_byte_network_failure_is_not_an_upload_retry() {
    let f = PostForm::new(Platform::YouTube, &Clip::default());
    let calls = std::cell::Cell::new(0);
    let response = Mock(|url: &str, _: Option<&str>, _: Payload<'_>| {
        calls.set(calls.get() + 1);
        if url == YT_START {
            Ok(Response {
                code: 200,
                location: Some(YT.into()),
                data: Value::Null,
                range: None,
            })
        } else {
            Err("offline".into())
        }
    });
    assert!(matches!(fake(&f, 42, &response), Ok(Receipt::Uncertain)));
    assert_eq!(calls.get(), 2);
}
#[test]
fn unaudited_tiktok_uses_creator_settings_and_private_viewership() {
    let profile=creator_tiktok(&json!({"user":{"open_id":"id"}}),
        &json!({"creator_nickname":"Ada","creator_username":"ada","privacy_level_options":["PUBLIC_TO_EVERYONE","NOT_VALID","SELF_ONLY"],
                "max_video_post_duration_sec":130,"duet_disabled":false,"stitch_disabled":true}),true).unwrap();
    assert_eq!(profile.privacy, ["SELF_ONLY"]);
    assert_eq!(profile.allowed, [false, true, false]);
    assert_eq!(profile.max_seconds, 130);
}
#[test]
fn no_redirects_or_unknown_upload_hosts() {
    for (url, site) in [
        (YT, Platform::TikTok),
        (TT, Platform::YouTube),
        (
            "https://open-upload.tiktokapis.com.example.org/video/",
            Platform::TikTok,
        ),
        (
            "http://www.googleapis.com/upload/youtube/v3/videos",
            Platform::YouTube,
        ),
        (
            "https://www.googleapis.com@local.invalid/upload/youtube/",
            Platform::YouTube,
        ),
    ] {
        assert!(checked_endpoint(url, site).is_err());
    }
}
#[test]
fn chunks_obey_each_platform() {
    for n in [
        1u64,
        5_000_000,
        8_388_608,
        10_000_000,
        16_777_215,
        16_777_216,
        64_000_001,
        4_000_000_000,
    ] {
        let (size, count) = chunks(n, Platform::TikTok);
        assert!(count >= 1 && count <= 1000);
        let last = n - (count - 1) * size;
        assert!(last <= 128_000_000 && last >= size);
        if n > 64_000_000 {
            assert!(count > 1)
        }
        if n < 5_000_000 {
            assert_eq!(size, n)
        }
        let (size, count) = chunks(n, Platform::YouTube);
        assert!(size * count >= n && (count - 1) * size < n);
    }
}
