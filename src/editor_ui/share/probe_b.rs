//! Offline publishing regressions. Use in-memory readers and synthetic replies,
//! including for errors after the service has received the final video byte.
use super::super::{accounts::Label, panel::Section, schedule::When, transport::Response};
use super::*;
use std::cell::{Cell, RefCell};

const YT_UPLOAD: &str = "https://www.googleapis.com/upload/youtube/v3/videos?upload_id=fixture";
const TT_UPLOAD: &str = "https://open-upload.tiktokapis.com/video/?upload_id=fixture";
const BLOCK: u64 = 8 * 1024 * 1024;

struct Fake<F>(F);
impl<F> Transport for Fake<F>
where
    F: Fn(&str, Option<&str>, Payload<'_>) -> Result<Response, String>,
{
    fn request(&self, url: &str, token: Option<&str>, p: Payload<'_>) -> Result<Response, String> {
        (self.0)(url, token, p)
    }
}

fn reply(code: u16, data: Value) -> Result<Response, String> {
    Ok(Response {
        code,
        data,
        location: None,
        range: None,
    })
}

fn begin(site: Platform) -> Result<Response, String> {
    match site {
        Platform::YouTube => Ok(Response {
            code: 200,
            data: Value::Null,
            location: Some(YT_UPLOAD.into()),
            range: None,
        }),
        Platform::TikTok => reply(
            200,
            json!({
                "data":{"upload_url":TT_UPLOAD, "publish_id":"local-test"},
                "error":{"code":"ok"}
            }),
        ),
    }
}

fn upload<'a>(f: &'a PostForm, total: u64, stop: &'a AtomicBool) -> Upload<'a> {
    Upload {
        form: f,
        token: "fixture",
        total,
        mime: "video/mp4",
        cover: None,
        ms: None,
        stop,
        progress: &|_| {},
    }
}

#[test]
fn youtube_declared_rejection_overrides_http_success_and_video_id() {
    for reason in ["rejected", "failed"] {
        let f = PostForm::new(Platform::YouTube, &Clip::default());
        let http = Fake(
            |url: &str, _: Option<&str>, payload: Payload<'_>| match (url, payload) {
                (YT_START, Payload::Begin(..)) => begin(f.site),
                (YT_UPLOAD, Payload::Video(..)) => reply(
                    201,
                    json!({
                        "id":"fixture",
                        "status":{"uploadStatus":reason}
                    }),
                ),
                _ => panic!("a rejected video must not trigger more requests"),
            },
        );
        let result = upload(&f, 4, &AtomicBool::new(false)).send(&http, &mut &[1u8; 4][..]);
        assert!(result.is_err(), "{reason}: {result:?}");
    }
}

#[test]
fn processing_failure_is_not_a_thumbnail_failure_or_a_success() {
    for failure in ["failed", "terminated"] {
        let f = PostForm::new(Platform::YouTube, &Clip::default());
        let cover = Cover::new(1, 1, &[10, 20, 30], 0).unwrap();
        let http = Fake(
            |url: &str, _: Option<&str>, payload: Payload<'_>| match (url, payload) {
                (YT_START, Payload::Begin(..)) => begin(f.site),
                (YT_UPLOAD, Payload::Video(..)) => reply(201, json!({"id":"fixture"})),
                (_, Payload::Get) => reply(
                    200,
                    json!({"items":[{
                        "processingDetails":{"processingStatus":failure}
                    }]}),
                ),
                _ => panic!("a failed video cannot receive a cover"),
            },
        );
        let stop = AtomicBool::new(false);
        let mut job = upload(&f, 4, &stop);
        job.cover = Some(&cover);
        job.ms = Some(0);
        let result = job.send(&http, &mut &[1u8; 4][..]);
        assert!(result.is_err(), "{failure}: {result:?}");
    }
}

#[test]
fn cancellation_during_disk_read_prevents_the_final_put_for_both_sites() {
    struct CancelOnRead<'a>(&'a AtomicBool);
    impl Read for CancelOnRead<'_> {
        fn read(&mut self, data: &mut [u8]) -> std::io::Result<usize> {
            data.fill(42);
            self.0.store(true, Ordering::Release);
            Ok(data.len())
        }
    }
    for site in Platform::ALL {
        let f = PostForm::new(site, &Clip::default());
        let stop = AtomicBool::new(false);
        let http = Fake(|url: &str, _: Option<&str>, _: Payload<'_>| {
            assert!(
                matches!(url, YT_START | TT_START),
                "sent a cancelled upload"
            );
            begin(site)
        });
        let result = upload(&f, 123, &stop).send(&http, &mut CancelOnRead(&stop));
        assert!(stop.load(Ordering::Acquire));
        assert!(result.is_err());
    }
}

#[test]
fn final_server_errors_stop_after_one_put_and_explicit_refusals_remain_errors() {
    for site in Platform::ALL {
        let f = PostForm::new(site, &Clip::default());
        for code in [400, 401, 403, 429, 500, 503] {
            let sent = Cell::new(0);
            let http =
                Fake(
                    |url: &str, _: Option<&str>, payload: Payload<'_>| match (url, payload) {
                        (YT_START | TT_START, _) => begin(site),
                        (YT_UPLOAD | TT_UPLOAD, Payload::Video(..)) => {
                            sent.set(sent.get() + 1);
                            reply(code, Value::Null)
                        }
                        _ => panic!("unexpected request after final HTTP {code}"),
                    },
                );
            let receipt = upload(&f, 5, &AtomicBool::new(false)).send(&http, &mut &[7u8; 5][..]);
            assert_eq!(sent.get(), 1);
            if code >= 500 {
                assert!(matches!(receipt, Ok(Receipt::Uncertain)), "{site:?} {code}");
            } else {
                assert!(receipt.is_err(), "{site:?} {code}");
            }
        }
    }
}

#[test]
fn youtube_one_byte_tail_requires_an_exact_acknowledgement() {
    let f = PostForm::new(Platform::YouTube, &Clip::default());
    for first_end in [BLOCK - 2, BLOCK - 1] {
        let parts = Cell::new(0);
        let percentages = RefCell::new(Vec::new());
        let http = Fake(|url: &str, token: Option<&str>, payload: Payload<'_>| {
            assert_eq!(token, Some("fixture"));
            match (url, payload) {
                (YT_START, Payload::Begin(_, len, _)) => {
                    assert_eq!(len, BLOCK + 1);
                    begin(f.site)
                }
                (YT_UPLOAD, Payload::Video(data, _, range)) => {
                    parts.set(parts.get() + 1);
                    match parts.get() {
                        1 => {
                            assert_eq!(range, "bytes 0-8388607/8388609");
                            assert_eq!(data.len(), BLOCK as usize);
                            Ok(Response {
                                code: 308,
                                data: Value::Null,
                                location: None,
                                range: Some(format!("bytes=0-{first_end}")),
                            })
                        }
                        2 => {
                            assert_eq!(range, "bytes 8388608-8388608/8388609");
                            assert_eq!(data, &[66u8]);
                            reply(
                                201,
                                json!({"id":"fixture","status":{"uploadStatus":"processed"}}),
                            )
                        }
                        _ => panic!("unexpected additional PUT"),
                    }
                }
                (_, Payload::Get) => reply(
                    200,
                    json!({"items":[{"processingDetails":{"processingStatus":"succeeded"}}]}),
                ),
                _ => panic!("unexpected request"),
            }
        });
        let stop = AtomicBool::new(false);
        let mut job = upload(&f, BLOCK + 1, &stop);
        let record = |p| percentages.borrow_mut().push(p);
        job.progress = &record;
        let result = job.send(&http, &mut std::io::repeat(66).take(BLOCK + 1));
        if first_end == BLOCK - 1 {
            assert!(matches!(result, Ok(Receipt::Accepted { .. })));
            assert_eq!(&*percentages.borrow(), &[99, 100]);
            assert_eq!(parts.get(), 2);
        } else {
            assert!(result.is_err());
            assert!(percentages.borrow().is_empty());
            assert_eq!(parts.get(), 1);
        }
    }
}

#[test]
fn first_tiktok_profile_refused_second_completes_and_third_stays_unconfirmed() {
    let mut outcomes = Vec::new();
    for (index, status) in ["FAILED", "PUBLISH_COMPLETE", "unavailable"]
        .into_iter()
        .enumerate()
    {
        let mut f = PostForm::new(Platform::TikTok, &Clip::default());
        f.title = format!("title-{index}");
        f.text = format!("fixture-{index}");
        f.controls.privacy = "SELF_ONLY".into();
        let count = Cell::new(0);
        let http = Fake(
            |url: &str, _: Option<&str>, payload: Payload<'_>| match (url, payload) {
                (TT_START, Payload::Json(data)) => {
                    assert_eq!(
                        data["post_info"]["title"],
                        format!("title-{index}\nfixture-{index}")
                    );
                    assert!(data["post_info"].get("video_cover_timestamp_ms").is_none());
                    begin(f.site)
                }
                (TT_UPLOAD, Payload::Video(..)) => {
                    count.set(count.get() + 1);
                    reply(201, Value::Null)
                }
                (TT_STATUS, Payload::Json(data)) => {
                    assert_eq!(data["publish_id"], "local-test");
                    if status == "unavailable" {
                        return Err("offline".to_owned());
                    }
                    reply(
                        200,
                        json!({"data":{"status":status,"fail_reason":"duration_check_failed"},"error":{"code":"ok"}}),
                    )
                }
                _ => panic!("unexpected request"),
            },
        );
        outcomes.push(upload(&f, 3, &AtomicBool::new(false)).send(&http, &mut &[0u8; 3][..]));
        assert_eq!(count.get(), 1);
    }
    assert!(outcomes[0].is_err());
    assert!(
        matches!(&outcomes[1], Ok(Receipt::Accepted{ message, .. }) if message.contains("опубликован"))
    );
    match &outcomes[2] {
        Ok(Receipt::Uncertain) => {}
        Ok(Receipt::Accepted { message, .. }) => assert!(!message.contains("опубликован")),
        Err(e) => panic!("uploaded file incorrectly became retryable: {e}"),
    }
}

#[test]
fn tiktok_refusal_in_a_successful_http_envelope_aborts_before_upload() {
    let f = PostForm::new(Platform::TikTok, &Clip::default());
    for reason in [
        "privacy_level_option_mismatch",
        "spam_risk_too_many_posts",
        "scope_not_authorized",
        "unknown",
    ] {
        let calls = Cell::new(0);
        let http = Fake(|url: &str, _: Option<&str>, _: Payload<'_>| {
            assert_eq!(url, TT_START);
            calls.set(calls.get() + 1);
            reply(
                200,
                json!({"data":{"upload_url":TT_UPLOAD,"publish_id":"test"},"error":{"code":reason}}),
            )
        });
        let answer = upload(&f, 8, &AtomicBool::new(false)).send(&http, &mut &[9u8; 8][..]);
        assert!(answer.is_err(), "{reason}");
        assert_eq!(calls.get(), 1);
    }
}

#[test]
fn checked_profiles_with_equal_names_keep_independent_forms_and_times() {
    let mut sections =
        Platform::ALL.map(|site| Section::new(site, &Clip::default(), Platform::YouTube));
    let mut common = When {
        later: true,
        date: "29.02.2032".into(),
        clock: "14:30".into(),
    };
    let selected_time = common.due(0).unwrap().unwrap();
    for s in &mut sections {
        for i in 0..24 {
            let label = Label {
                site: s.site,
                id: i.to_string(),
                name: "Alex".into(),
            };
            assert_eq!(s.add(label.clone()), i);
            assert_eq!(s.add(label), i);
            let t = &mut s.targets[i];
            t.checked = true;
            t.form.title = format!("Title {}-{i}", s.site.name());
            t.form.text = format!("{}-{i}", s.site.name());
            assert_eq!(t.when(&common).due(0).unwrap(), Some(selected_time));
        }
    }
    sections[0].targets[7].own_time = Some(When {
        clock: "15:00".into(),
        ..common.clone()
    });
    sections[1].targets[7].own_time = Some(When {
        later: false,
        ..common.clone()
    });
    common.clock = "16:00".into();
    for s in &mut sections {
        assert_eq!(s.checked(), 24);
        for (i, t) in s.targets.iter().enumerate() {
            assert_eq!(t.form.title, format!("Title {}-{i}", s.site.name()));
            assert_eq!(t.form.text, format!("{}-{i}", s.site.name()));
            if i != 7 {
                assert_eq!(t.when(&common), &common);
            }
        }
        let t = &s.targets[7];
        if s.site == Platform::YouTube {
            assert_eq!(t.when(&common).due(0).unwrap(), Some(selected_time + 1800));
        } else {
            assert_eq!(t.when(&common).due(0).unwrap(), None);
        }
        s.targets[7].job = Some(7);
        s.focus = Some(7);
        s.select_editor();
        assert_eq!(s.focus, Some(0));
        assert_eq!(s.checked(), 23);
    }
}

#[test]
fn ambiguous_final_responses_never_claim_success_or_request_a_new_upload() {
    for site in Platform::ALL {
        let f = PostForm::new(site, &Clip::default());
        let cases = match site {
            Platform::YouTube => vec![
                (201, Value::Null),
                (201, json!({"id":""})),
                (206, json!({"id":"fixture"})),
            ],
            Platform::TikTok => vec![(200, Value::Null), (206, Value::Null)],
        };
        for (code, body) in cases {
            let count = Cell::new(0);
            let http =
                Fake(
                    |url: &str, _: Option<&str>, payload: Payload<'_>| match (url, payload) {
                        (YT_START | TT_START, _) => begin(site),
                        (YT_UPLOAD | TT_UPLOAD, Payload::Video(..)) => {
                            count.set(count.get() + 1);
                            reply(code, body.clone())
                        }
                        _ => panic!("a partial response is not a published video"),
                    },
                );
            let receipt = upload(&f, 4, &AtomicBool::new(false)).send(&http, &mut &[4u8; 4][..]);
            assert_eq!(count.get(), 1);
            assert!(
                matches!(receipt, Ok(Receipt::Uncertain)),
                "{site:?} {code}: {receipt:?}"
            );
        }
    }
}

#[test]
fn cancelling_the_thumbnail_keeps_the_accepted_video_and_skips_the_cover_request() {
    let f = PostForm::new(Platform::YouTube, &Clip::default());
    let cover = Cover::new(1, 1, &[20, 40, 60], 0).unwrap();
    let stop = AtomicBool::new(false);
    let http = Fake(
        |url: &str, _: Option<&str>, payload: Payload<'_>| match (url, payload) {
            (YT_START, Payload::Begin(..)) => begin(f.site),
            (YT_UPLOAD, Payload::Video(..)) => reply(201, json!({"id":"fixture"})),
            (_, Payload::Get) => {
                stop.store(true, Ordering::Release);
                reply(
                    200,
                    json!({"items":[{"processingDetails":{"processingStatus":"succeeded"}}]}),
                )
            }
            _ => panic!("a cancellation during processing must stop the cover"),
        },
    );
    let mut job = upload(&f, 4, &stop);
    job.cover = Some(&cover);
    job.ms = Some(0);
    let receipt = job.send(&http, &mut &[0u8; 4][..]).unwrap();
    assert!(stop.load(Ordering::Acquire));
    assert!(
        matches!(receipt,Receipt::Accepted{link:Some(ref link),..} if link.ends_with("/fixture"))
    );
}

#[test]
fn no_video_request_on_empty_short_or_already_cancelled_input() {
    for site in Platform::ALL {
        for (len, stopped, expected_inits) in [(0, false, 0), (9, false, 1), (4, true, 0)] {
            let f = PostForm::new(site, &Clip::default());
            let inits = Cell::new(0);
            let http = Fake(|url: &str, _: Option<&str>, _: Payload<'_>| {
                assert!(matches!(url, YT_START | TT_START));
                inits.set(inits.get() + 1);
                begin(site)
            });
            let receipt =
                upload(&f, len, &AtomicBool::new(stopped)).send(&http, &mut &[1u8; 4][..]);
            assert!(receipt.is_err());
            assert_eq!(inits.get(), expected_inits);
        }
    }
}

#[test]
fn youtube_requires_one_unambiguous_channel_and_uses_its_stable_identifier() {
    let first = json!({"id":"yt-1","snippet":{"title":"Same name","customUrl":"@one"}});
    let second = json!({"id":"yt-2","snippet":{"title":"Same name","customUrl":"@two"}});
    for items in [
        json!([]),
        json!([first, second]),
        json!([first]),
        json!([second]),
    ] {
        let http = Fake(|url: &str, token: Option<&str>, payload: Payload<'_>| {
            assert_eq!(url, YOUTUBE);
            assert_eq!(token, Some("fixture"));
            assert!(matches!(payload, Payload::Get));
            reply(200, json!({"items":items}))
        });
        let result = creator(&http, Platform::YouTube, "fixture");
        if items.as_array().unwrap().len() != 1 {
            assert!(result.is_err());
        } else {
            let selected = result.unwrap();
            assert_eq!(items[0]["id"], selected.id);
            assert!(
                selected
                    .name
                    .contains(items[0]["snippet"]["customUrl"].as_str().unwrap())
            );
        }
    }
}
