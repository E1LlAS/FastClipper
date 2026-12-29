use super::*;
fn job(id: u64, site: Platform, account: &str, due: Option<i64>, phase: Phase) -> Job {
    let mut form = PostForm::new(site, &Clip::default());
    form.select(Some(form::Creator {
        id: account.into(),
        name: "Имя".into(),
        ..Default::default()
    }));
    let media = store::OwnedMedia::inspect(&std::env::current_exe().unwrap()).unwrap();
    Job {
        id,
        form,
        media,
        cover: None,
        created: 11,
        due,
        phase,
    }
}
#[test]
fn exit_stops_the_timer_only_when_no_upload_can_start() {
    let mut state = State::default();
    state
        .ledger
        .0
        .push(job(1, Platform::YouTube, "a", None, Phase::Waiting));
    assert!(!state.seal_if_idle(5));
    state.running.insert(1, Arc::new(Running::default()));
    state.ledger.0[0].phase = Phase::Sending;
    assert!(!state.seal_if_idle(5));
    state.ledger.0[0].phase = Phase::Waiting;
    state.ledger.0[0].due = Some(20);
    state.running.clear();
    assert!(state.seal_if_idle(5));
    assert!(state.lock_job(20).is_none());
}

#[test]
fn separate_times_are_due_in_order_for_independent_profiles() {
    let mut q = Ledger::default();
    for (id, site, user, t) in [
        (1, Platform::YouTube, "a", Some(500)),
        (2, Platform::YouTube, "b", None),
        (3, Platform::TikTok, "a", Some(300)),
    ] {
        assert_eq!(q.add(job(id, site, user, t, Phase::Waiting)), Ok(id));
    }
    assert!(
        q.add(job(4, Platform::TikTok, "a", None, Phase::Waiting))
            .is_err()
    );
    assert_eq!(q.ready(100, false), Some(2));
    q.0[1].phase = Phase::Failed("offline".into());
    assert_eq!(q.ready(299, false), None);
    assert_eq!(q.ready(300, false), Some(3));
    q.0[2].phase = Phase::Complete(Receipt::Uncertain);
    assert_eq!(q.ready(500, false), Some(1));
}
#[test]
fn interrupted_jobs_do_not_repeat_and_future_deliveries_survive() {
    let mut ledger = Ledger(vec![
        job(1, Platform::TikTok, "a", Some(40), Phase::Sending),
        job(2, Platform::TikTok, "b", Some(44), Phase::Waiting),
        job(3, Platform::TikTok, "c", Some(55), Phase::Waiting),
    ]);
    assert!(ledger.resume(50));
    assert!(!ledger.resume(50));
    assert!(matches!(
        ledger.0[0].phase,
        Phase::Complete(Receipt::Uncertain)
    ));
    assert!(matches!(ledger.0[1].phase, Phase::Missed));
    assert!(matches!(ledger.0[2].phase, Phase::Waiting));
    assert_eq!(ledger.ready(55, false), Some(3));
    assert!(ledger.ready(80, true).is_none());
}
#[test]
fn interrupted_transfer_is_not_retryable_automatically() {
    assert!(!Phase::Complete(Receipt::Uncertain).retriable());
    assert!(
        !Phase::Complete(Receipt::Accepted {
            message: "".into(),
            link: None
        })
        .retriable()
    );
    assert!(Phase::Failed("offline".into()).retriable());
}
#[cfg(windows)]
#[test]
fn queue_is_restored_from_an_encrypted_profile_document() {
    let d = std::env::temp_dir().join(format!("fc-publish-test-{:x}", rand::random::<u64>()));
    std::fs::create_dir(&d).unwrap();
    let path = d.join("queue.dat");
    let q = Ledger(vec![job(
        8,
        Platform::YouTube,
        "test-account",
        Some(500),
        Phase::Waiting,
    )]);
    q.persist(&path).unwrap();
    let encoded = std::fs::read_to_string(&path).unwrap();
    assert!(!encoded.contains("test-account"));
    let q = Ledger::load(&path).unwrap();
    assert_eq!(q.0[0].account().id, "test-account");
    assert_eq!(q.0[0].due, Some(500));
    std::fs::remove_file(path).unwrap();
    std::fs::remove_dir(&d).unwrap();
}
