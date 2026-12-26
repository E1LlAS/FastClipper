//! Mock servers bind to fresh loopback ports. One opt-in test requires an
//! isolated Windows Sandbox. No test starts OBS or registers physical keys.
use super::*;
use std::{net::TcpListener, thread};
type Socket = WebSocket<TcpStream>;
fn socket(listener: &TcpListener) -> Socket {
    let (tcp, addr) = listener.accept().unwrap();
    assert!(addr.ip().is_loopback());
    tcp.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
    tcp.set_write_timeout(Some(TIME)).unwrap();
    tcp.set_nodelay(true).unwrap();
    let mut ws = tungstenite::accept(tcp).unwrap();
    send(&mut ws, json!({"op":0,"d":{"rpcVersion":1}}));
    let identify = receive(&mut ws);
    assert_eq!(identify["op"], 1);
    assert_eq!(identify["d"]["eventSubscriptions"], EVENTS);
    assert!(identify["d"].get("authentication").is_none());
    send(&mut ws, json!({"op":2,"d":{"negotiatedRpcVersion":1}}));
    ws
}
fn send(ws: &mut Socket, value: Value) {
    ws.send(Message::Text(value.to_string().into())).unwrap()
}
fn receive(ws: &mut Socket) -> Value {
    serde_json::from_str(ws.read().unwrap().to_text().unwrap()).unwrap()
}
fn expect_save(ws: &mut Socket) -> Value {
    let status = loop {
        let next = receive(ws);
        if next["d"]["requestType"] != "GetRecordStatus" {
            break next;
        }
        // A slow import can span a scheduled status poll on the same socket.
        response(ws, &next, 100, json!({"outputActive":false}));
        for (kind, active) in [("GetStreamStatus", false), ("GetReplayBufferStatus", true)] {
            let req = receive(ws);
            assert_eq!(req["d"]["requestType"], kind);
            response(ws, &req, 100, json!({"outputActive":active}));
        }
    };
    assert_eq!(status["d"]["requestType"], "GetReplayBufferStatus");
    // An unsolicited older save delivered during the status request must not
    // satisfy the save that FastClipper is about to send.
    send(
        ws,
        event("ReplayBufferSaved", json!({"savedReplayPath":"old.mkv"})),
    );
    response(ws, &status, 100, json!({"outputActive":true}));
    let save = receive(ws);
    assert_eq!(save["d"]["requestType"], "SaveReplayBuffer");
    assert_eq!(save["d"]["requestData"], json!({}));
    save
}
fn buffer_event(state: &str, active: bool) -> Value {
    event(
        "ReplayBufferStateChanged",
        json!({"outputActive":active,"outputState":format!("OBS_WEBSOCKET_OUTPUT_{state}")}),
    )
}
fn event(name: &str, data: Value) -> Value {
    json!({"op":5,"d":{"eventType":name,"eventData":data}})
}
fn response(ws: &mut Socket, req: &Value, code: u32, data: Value) {
    send(
        ws,
        json!({"op":7,"d":{"requestType":req["d"]["requestType"],"requestId":req["d"]["requestId"],
        "requestStatus":{"result":code==100,"code":code},"responseData":data}}),
    );
}
fn snapshot(ws: &mut Socket, buffer: u32) {
    snapshot_with_activity(ws, buffer, true);
}
fn snapshot_with_activity(ws: &mut Socket, buffer: u32, active: bool) {
    for _ in 0..8 {
        let req = receive(ws);
        assert_eq!(req["op"], 6);
        let mut code = 100;
        let data = match req["d"]["requestType"].as_str().unwrap() {
            "GetRecordStatus" | "GetStreamStatus" => json!({"outputActive":false}),
            "GetReplayBufferStatus" => {
                code = buffer;
                json!({"outputActive":active})
            }
            "GetVideoSettings" => json!({"baseWidth":1000,"baseHeight":500}),
            "GetSceneList" => {
                json!({"currentProgramSceneName":"A","scenes":[{"sceneName":"A"},{"sceneName":"B"}]})
            }
            "GetSceneItemList" if req["d"]["requestData"]["sceneName"] == "A" => {
                json!({"sceneItems":[{"sceneItemId":1,"sceneItemEnabled":true,"sourceName":"group","isGroup":true,
                    "sceneItemTransform":{"positionX":700,"positionY":300,"width":300,"height":200}}]})
            }
            "GetSceneItemList" => json!({"sceneItems":[]}),
            "GetGroupSceneItemList" => {
                json!({"sceneItems":[{"sceneItemId":9,"sceneItemEnabled":true,"sourceName":"cam",
                "sceneItemTransform":{"positionX":100,"positionY":0,"width":200,"height":200}}]})
            }
            _ => panic!("only snapshot requests are allowed before a user action"),
        };
        response(ws, &req, code, data);
    }
}
fn listener() -> (TcpListener, Obs) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let config = Obs {
        port: listener.local_addr().unwrap().port(),
        source: "cam".into(),
        enabled: true,
        mode: 2,
        ..Default::default()
    };
    (listener, config)
}
fn engine() -> Engine {
    let mut cfg = store::Config::default();
    cfg.out_dir = store::app_dir().join("media").to_string_lossy().into();
    cfg.speech_title = false;
    Engine::new(
        Arc::new(Mutex::new(store::Store { cfg, clips: vec![] })),
        crossbeam_channel::unbounded().0,
    )
}
fn runtime(config: Obs) -> (Arc<Runtime>, mpsc::Receiver<Replay>) {
    let (tx, rx) = mpsc::sync_channel(1);
    let runtime = Arc::new(Runtime {
        config: Vault { obs: config },
        stop: Default::default(),
        saving: Default::default(),
        state: Default::default(),
        replay: tx,
    });
    (runtime, rx)
}
fn worker(config: Obs) -> (Arc<Runtime>, thread::JoinHandle<()>) {
    let (runtime, rx) = runtime(config);
    let worker = runtime.clone();
    let background = thread::spawn(move || run(&worker, &engine(), rx));
    (runtime, background)
}
fn wait_for(check: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(8);
    while !check() {
        assert!(
            Instant::now() < deadline,
            "timed out waiting for isolated worker"
        );
        thread::sleep(Duration::from_millis(10));
    }
}
fn start_with_changed_buffer(status_code: u32, active: bool) {
    let (listener, config) = listener();
    let server = thread::spawn(move || {
        let mut ws = socket(&listener);
        snapshot_with_activity(&mut ws, 100, false);
        let status = receive(&mut ws);
        assert_eq!(status["d"]["requestType"], "GetReplayBufferStatus");
        response(
            &mut ws,
            &status,
            status_code,
            json!({"outputActive":active}),
        );
        // The preflight status supersedes the stale UI state. There must be
        // no Start, Toggle, Stop or Save call after this response.
        assert!(!matches!(ws.read(), Ok(Message::Text(_))));
    });
    let (r, background) = worker(config);
    wait_for(|| r.lock().obs.buffer_available);
    assert!(!r.lock().obs.replay);
    r.enqueue(Replay::start_buffer()).unwrap();
    wait_for(|| !r.saving.load(Relaxed));
    assert!(r.lock().obs.connected);
    assert_eq!(r.lock().obs.replay, active);
    assert_eq!(r.lock().obs.buffer_available, status_code == 100);
    assert!(r.enqueue(Replay::start_buffer()).is_err());
    r.stop.store(true, Relaxed);
    background.join().unwrap();
    server.join().unwrap();
}
#[test]
fn start_preflight_already_active_never_toggles_the_buffer() {
    start_with_changed_buffer(100, true);
}
#[test]
fn start_preflight_unavailable_suppresses_command_and_preserves_connection() {
    for code in [501, 504, 604] {
        start_with_changed_buffer(code, false);
    }
}
#[test]
fn start_rejected_after_external_start_confirms_status_without_retry() {
    let (listener, config) = listener();
    let server = thread::spawn(move || {
        let mut ws = socket(&listener);
        snapshot_with_activity(&mut ws, 100, false);
        let start = receive(&mut ws);
        assert_eq!(start["d"]["requestType"], "StartReplayBuffer");
        response(&mut ws, &start, 500, json!({}));
        let check = receive(&mut ws);
        assert_eq!(check["d"]["requestType"], "GetReplayBufferStatus");
        response(&mut ws, &check, 100, json!({"outputActive":true}));
        assert!(!matches!(ws.read(), Ok(Message::Text(_))));
    });
    let mut client = Session::connect(&config, None).unwrap();
    client.refresh().unwrap();
    assert!(!client.state.replay && client.state.buffer_available);
    client.start_buffer().unwrap();
    assert!(client.state.replay);
    client.start_buffer().unwrap();
    drop(client);
    server.join().unwrap();
}
#[test]
fn manual_duration_is_per_request_and_controls_share_the_save_permit() {
    let (r, rx) = runtime(Obs {
        seconds: 43,
        mode: 2,
        ..Default::default()
    });
    r.lock().obs.connected = true;
    for available in [false, true] {
        r.lock().obs.buffer_available = available;
        assert!(r.enqueue(Replay::stop_buffer()).is_err());
        assert!(r.enqueue(Replay::with_seconds(60)).is_err());
    }
    r.lock().obs.replay = true;
    r.lock().obs.buffer_changing = true;
    assert!(r.enqueue(Replay::stop_buffer()).is_err());
    assert!(r.enqueue(Replay::with_seconds(90)).is_err());
    assert_eq!(trigger_for(&r, None), Route::Local);
    r.lock().obs.buffer_changing = false;
    assert!(rx.try_recv().is_err());
    for seconds in [0, 1, 30, 60, 90, 120, 37, u32::MAX] {
        r.enqueue(Replay::with_seconds(seconds)).unwrap();
        let request = rx.try_recv().unwrap();
        assert!(matches!(request.command, Command::Save));
        assert_eq!(request.seconds, Some(seconds.clamp(1, 120)));
        assert!(request.signal.is_none() && request.answer.is_none());
        assert!(r.enqueue(Replay::stop_buffer()).is_err());
        assert_eq!(trigger_for(&r, None), Route::Local);
        assert!(!r.stop_if_idle());
        drop(request);
        assert!(!r.saving.load(Relaxed));
    }
    r.enqueue(Replay::new(None)).unwrap();
    assert_eq!(rx.try_recv().unwrap().seconds, None);
    assert_eq!(r.config.obs.seconds, 43);
    r.enqueue(Replay::stop_buffer()).unwrap();
    let request = rx.try_recv().unwrap();
    assert!(matches!(request.command, Command::StopBuffer));
    assert!(request.seconds.is_none());
    assert!(r.enqueue(Replay::stop_buffer()).is_err());
    assert!(r.enqueue(Replay::with_seconds(30)).is_err());
    assert!(!r.stop_if_idle());
    drop(request);
    assert!(r.stop_if_idle());
    assert!(rx.try_recv().is_err());
}

#[test]
fn explicit_stop_waits_for_confirmation_without_touching_recording_or_stream() {
    let (listener, config) = listener();
    let (finish, proceed) = mpsc::channel();
    let server = thread::spawn(move || {
        let mut ws = socket(&listener);
        snapshot(&mut ws, 100);
        send(
            &mut ws,
            event(
                "RecordStateChanged",
                json!({"outputState":"OBS_WEBSOCKET_OUTPUT_PAUSED"}),
            ),
        );
        send(
            &mut ws,
            event("StreamStateChanged", json!({"outputActive":true})),
        );
        let state = receive(&mut ws);
        assert_eq!(state["d"]["requestType"], "GetReplayBufferStatus");
        response(&mut ws, &state, 100, json!({"outputActive":true}));
        let stop = receive(&mut ws);
        assert_eq!(stop["d"]["requestType"], "StopReplayBuffer");
        assert_eq!(stop["d"]["requestData"], json!({}));
        send(&mut ws, buffer_event("STOPPING", true));
        send(&mut ws, event("ReplayBufferSaved", json!({})));
        response(&mut ws, &stop, 100, json!({}));
        proceed.recv_timeout(TIME).unwrap();
        send(&mut ws, buffer_event("STOPPED", false));
        let confirm = receive(&mut ws);
        assert_eq!(confirm["d"]["requestType"], "GetReplayBufferStatus");
        send(
            &mut ws,
            event("ReplayBufferSaved", json!({"savedReplayPath":"ghost.mkv"})),
        );
        response(&mut ws, &confirm, 100, json!({"outputActive":false}));
        assert!(!matches!(ws.read(), Ok(Message::Text(_))));
    });
    let (r, background) = worker(config);
    wait_for(|| r.lock().obs.streaming);
    assert!(r.lock().obs.paused);
    assert!(r.enqueue(Replay::with_seconds(30)).is_err());
    r.enqueue(Replay::stop_buffer()).unwrap();
    wait_for(|| r.lock().obs.buffer_changing);
    assert!(r.saving.load(Relaxed));
    assert!(r.enqueue(Replay::start_buffer()).is_err());
    assert!(r.enqueue(Replay::stop_buffer()).is_err());
    assert!(r.enqueue(Replay::with_seconds(60)).is_err());
    assert_eq!(trigger_for(&r, None), Route::Local);
    assert!(!r.stop_if_idle());
    finish.send(()).unwrap();
    wait_for(|| !r.saving.load(Relaxed));
    let state = r.lock().obs.clone();
    assert!(state.connected && state.buffer_available && !state.buffer_changing);
    assert!(state.paused && state.recording && state.streaming);
    assert!(!state.replay && !state.pending && state.blocks_shutdown());
    assert!(r.enqueue(Replay::stop_buffer()).is_err());
    assert!(r.stop_if_idle());
    background.join().unwrap();
    server.join().unwrap();
}

#[test]
fn stale_stop_never_stops_a_restarted_or_disabled_buffer() {
    for (code, restarted) in [(100, false), (604, false), (100, true)] {
        let (listener, config) = listener();
        let server = thread::spawn(move || {
            let mut ws = socket(&listener);
            snapshot(&mut ws, 100);
            let status = receive(&mut ws);
            assert_eq!(status["d"]["requestType"], "GetReplayBufferStatus");
            if restarted {
                send(&mut ws, buffer_event("STOPPED", false));
                send(&mut ws, buffer_event("STARTED", true));
            }
            response(&mut ws, &status, code, json!({"outputActive":restarted}));
            assert!(!matches!(ws.read(), Ok(Message::Text(_))));
        });
        let (r, background) = worker(config);
        wait_for(|| r.lock().obs.replay);
        r.enqueue(Replay::stop_buffer()).unwrap();
        wait_for(|| !r.saving.load(Relaxed));
        let state = r.lock().obs.clone();
        assert!(state.connected && !state.buffer_changing);
        assert_eq!(state.replay, restarted);
        assert_eq!(state.buffer_available, code == 100);
        assert!(r.stop_if_idle());
        background.join().unwrap();
        server.join().unwrap();
    }
}

#[test]
fn disconnect_during_stop_never_stops_the_next_connection() {
    let (listener, config) = listener();
    let server = thread::spawn(move || {
        let mut ws = socket(&listener);
        snapshot(&mut ws, 100);
        let status = receive(&mut ws);
        assert_eq!(status["d"]["requestType"], "GetReplayBufferStatus");
        response(&mut ws, &status, 100, json!({"outputActive":true}));
        let stop = receive(&mut ws);
        assert_eq!(stop["d"]["requestType"], "StopReplayBuffer");
        drop(ws);
        let mut next = socket(&listener);
        snapshot(&mut next, 100);
        send(
            &mut next,
            event("StreamStateChanged", json!({"outputActive":true})),
        );
        assert!(!matches!(next.read(), Ok(Message::Text(_))));
    });
    let (r, background) = worker(config);
    wait_for(|| r.lock().obs.replay);
    let first_generation = r.lock().obs.profile_generation;
    r.enqueue(Replay::stop_buffer()).unwrap();
    // Simulate a hidden window which never saw the offline state.
    wait_for(|| r.lock().obs.streaming);
    assert!(r.lock().obs.replay);
    assert_ne!(r.lock().obs.profile_generation, first_generation);
    assert!(r.stop_if_idle());
    background.join().unwrap();
    server.join().unwrap();
}

#[test]
fn moving_buffer_or_changed_profile_invalidates_stale_status() {
    let (listener, config) = listener();
    let server = thread::spawn(move || {
        let mut ws = socket(&listener);
        snapshot(&mut ws, 100);
        let status = receive(&mut ws);
        assert_eq!(status["d"]["requestType"], "GetReplayBufferStatus");
        send(&mut ws, buffer_event("STOPPING", true));
        response(&mut ws, &status, 100, json!({"outputActive":true}));
        let next = receive(&mut ws);
        assert_eq!(next["d"]["requestType"], "GetReplayBufferStatus");
        send(&mut ws, event("CurrentProfileChanged", json!({})));
        response(&mut ws, &next, 100, json!({"outputActive":true}));
        assert!(!matches!(ws.read(), Ok(Message::Text(_))));
    });
    let mut client = Session::connect(&config, None).unwrap();
    client.refresh().unwrap();
    client.buffer_status().unwrap();
    assert!(client.state.buffer_changing && !client.state.replay);
    assert_eq!(client.stop_buffer(), Err(PAUSE));
    assert_eq!(client.start_buffer(), Err(PAUSE));
    assert_eq!(client.save(), Err(OFF));
    assert_eq!(client.buffer_status(), Err(PAUSE));
    assert!(!client.state.replay && !client.state.buffer_available);
    assert!(client.state.blocks_shutdown());
    drop(client);
    server.join().unwrap();
}

#[test]
fn rejected_or_stale_stop_is_not_reported_as_success_or_retried() {
    for code in [100, 501, 604] {
        let (listener, config) = listener();
        let server = thread::spawn(move || {
            let mut ws = socket(&listener);
            snapshot(&mut ws, 100);
            let stop = receive(&mut ws);
            assert_eq!(stop["d"]["requestType"], "StopReplayBuffer");
            // A stale event preceding the acknowledgement cannot prove success.
            send(&mut ws, buffer_event("STOPPED", false));
            response(&mut ws, &stop, code, json!({}));
            let confirm = receive(&mut ws);
            assert_eq!(confirm["d"]["requestType"], "GetReplayBufferStatus");
            response(&mut ws, &confirm, 100, json!({"outputActive":true}));
            assert!(!matches!(ws.read(), Ok(Message::Text(_))));
        });
        let mut client = Session::connect(&config, None).unwrap();
        client.refresh().unwrap();
        assert_eq!(client.stop_buffer(), Err(DECLINED));
        assert!(client.state.connected && client.state.replay);
        assert!(client.last_save.is_none());
        drop(client);
        server.join().unwrap();
    }
}

#[test]
fn ghost_save_across_a_restart_or_refusal_is_uncertain() {
    for code in [100, 501] {
        let (listener, config) = listener();
        let server = thread::spawn(move || {
            let mut ws = socket(&listener);
            snapshot(&mut ws, 100);
            let save = receive(&mut ws);
            assert_eq!(save["d"]["requestType"], "SaveReplayBuffer");
            if code == 100 {
                send(&mut ws, buffer_event("STOPPING", true));
                send(&mut ws, buffer_event("STOPPED", false));
                send(&mut ws, buffer_event("STARTED", true));
            }
            send(
                &mut ws,
                event("ReplayBufferSaved", json!({"savedReplayPath":"ghost.mkv"})),
            );
            response(&mut ws, &save, code, json!({}));
            assert!(!matches!(ws.read(), Ok(Message::Text(_))));
        });
        let mut client = Session::connect(&config, None).unwrap();
        client.refresh().unwrap();
        assert_eq!(client.save(), Err(UNCERTAIN));
        assert!(!client.state.pending && client.last_save.is_none());
        drop(client);
        server.join().unwrap();
    }
}

#[test]
fn disabled_buffer_scene_changes_recording_and_collection_switch() {
    let (listener, config) = listener();
    let server = thread::spawn(move || {
        let mut ws = socket(&listener);
        snapshot(&mut ws, 604);
        // While changing collection the client must issue zero requests.
        assert!(!matches!(ws.read(), Ok(Message::Text(_))));
    });
    let mut client = Session::connect(&config, None).unwrap();
    client.refresh().unwrap();
    assert!(client.state.connected && !client.state.replay);
    assert_eq!(client.stop_buffer(), Err(OFF));
    assert_eq!(client.save(), Err(OFF));
    assert_eq!(client.history[0].2, Some([0.8, 0.6, 1., 1.]));
    for scene in ["B", "A"] {
        client
            .event(&event(
                "CurrentProgramSceneChanged",
                json!({"sceneName":scene}),
            ))
            .unwrap();
    }
    assert_eq!(client.history.len(), 3);
    assert_eq!(client.history[1].2, None);
    assert_eq!(client.history[2].2, Some([0.8, 0.6, 1., 1.]));
    client
        .event(&event(
            "SceneItemTransformChanged",
            json!({"sceneName":"group","sceneItemId":9,
        "sceneItemTransform":{"positionX":0,"positionY":0,"width":100,"height":100}}),
        ))
        .unwrap();
    assert_eq!(client.history[3].2, Some([0.7, 0.6, 0.8, 0.8]));
    client
        .event(&event(
            "SceneItemEnableStateChanged",
            json!({"sceneName":"group","sceneItemId":9,
        "sceneItemEnabled":false}),
        ))
        .unwrap();
    assert_eq!(client.history[4].2, None);
    for (state, on, paused) in [
        ("STARTED", true, false),
        ("PAUSED", true, true),
        ("RESUMED", true, false),
        ("STOPPED", false, false),
    ] {
        client
            .event(&event(
                "RecordStateChanged",
                json!({"outputActive":on,
            "outputState":format!("OBS_WEBSOCKET_OUTPUT_{state}")}),
            ))
            .unwrap();
        assert_eq!((client.state.recording, client.state.paused), (on, paused));
        assert!(client.state.message.contains(if on {
            "началась"
        } else {
            "завершена"
        }));
    }
    client
        .event(&event(
            "ReplayBufferStateChanged",
            json!({"outputActive":true}),
        ))
        .unwrap();
    assert!(client.state.replay);
    for k in [
        "CurrentSceneCollectionChanging",
        "CurrentProfileChanging",
        "CurrentSceneCollectionChanged",
    ] {
        client.event(&event(k, json!({}))).unwrap();
        assert!(client.state.changing && client.state.blocks_shutdown());
        assert_eq!(client.refresh(), Err(PAUSE));
        assert_eq!(client.stop_buffer(), Err(PAUSE));
        assert_eq!(client.save(), Err(PAUSE));
    }
    client
        .event(&event("CurrentProfileChanged", json!({})))
        .unwrap();
    assert!(!client.state.changing && client.dirty);
    drop(client);
    server.join().unwrap();
}
#[test]
fn lost_save_confirmation_never_selects_twitch_or_retries_on_reconnect() {
    let (listener, config) = listener();
    let server = thread::spawn(move || {
        let mut ws = socket(&listener);
        snapshot(&mut ws, 100);
        let save = expect_save(&mut ws);
        response(&mut ws, &save, 100, json!({}));
        send(
            &mut ws,
            event("ReplayBufferStateChanged", json!({"outputActive":false})),
        );
        drop(ws);
        let mut second = socket(&listener);
        snapshot(&mut second, 100);
        send(
            &mut second,
            event("StreamStateChanged", json!({"outputActive":true})),
        );
        assert!(!matches!(second.read(), Ok(Message::Text(_))));
    });
    let (r, background) = worker(config);
    wait_for(|| r.lock().obs.replay);
    assert_eq!(trigger_for(&r, None), Route::Local);
    wait_for(|| r.lock().obs.streaming);
    assert!(r.lock().obs.replay);
    assert!(!r.saving.load(Relaxed));
    r.stop.store(true, Relaxed);
    background.join().unwrap();
    server.join().unwrap();
}
#[test]
fn disconnect_cancels_pending_save_and_suppresses_duplicate_requests() {
    let (listener, config) = listener();
    let (sent, received) = mpsc::channel();
    let server = thread::spawn(move || {
        let mut ws = socket(&listener);
        snapshot(&mut ws, 100);
        let save = expect_save(&mut ws);
        response(&mut ws, &save, 100, json!({}));
        sent.send(()).unwrap();
        assert!(!matches!(ws.read(), Ok(Message::Text(_))));
    });
    let (r, background) = worker(config);
    wait_for(|| r.lock().obs.replay);
    r.enqueue(Replay::new(None)).unwrap();
    received.recv_timeout(TIME).unwrap();
    assert!(r.enqueue(Replay::new(None)).is_err());
    let start = Instant::now();
    r.stop.store(true, Relaxed);
    background.join().unwrap();
    assert!(start.elapsed() < TIME);
    assert!(!r.saving.load(Relaxed));
    server.join().unwrap();
}
#[test]
fn partial_history_does_not_invent_coordinates_before_connect() {
    let now = Instant::now();
    let history = VecDeque::from([(
        now - Duration::from_secs(5),
        "A".into(),
        Some([0.8, 0.6, 1., 1.]),
    )]);
    let cues = cues(&history, now, 60.);
    assert_eq!(cues[0].at, 55.);
    let mut clip = Clip {
        duration: 60.,
        ..Default::default()
    };
    clip.rest.insert("obs_scenes_v1".into(), json!(cues));
    let shots = layouts(&clip);
    assert!(matches!(shots[0], (0., crate::camfind::Layout::NoCam)));
    assert_eq!(shots[1].0, 55.);
}

#[test]
fn rejected_save_falls_back_only_with_explicit_permission() {
    for (mode, route) in [(1, Route::Local), (2, Route::Platform)] {
        let (listener, mut config) = listener();
        config.mode = mode;
        let server = thread::spawn(move || {
            let mut ws = socket(&listener);
            snapshot(&mut ws, 100);
            let save = expect_save(&mut ws);
            response(&mut ws, &save, 501, json!({}));
            assert!(!matches!(ws.read(), Ok(Message::Text(_))));
        });
        let (r, background) = worker(config);
        wait_for(|| r.lock().obs.replay);
        assert_eq!(trigger_for(&r, None), route);
        wait_for(|| !r.lock().obs.replay);
        assert!(r.lock().obs.connected);
        r.stop.store(true, Relaxed);
        background.join().unwrap();
        server.join().unwrap();
    }
}
#[test]
fn disconnect_during_handshake_never_sends_an_identify() {
    let (listener, mut config) = listener();
    config.password = "synthetic".into();
    let (r, _rx) = runtime(config);
    let control = r.clone();
    let server = thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        tcp.set_read_timeout(Some(TIME)).unwrap();
        let mut ws = tungstenite::accept(tcp).unwrap();
        control.stop.store(true, Relaxed);
        let _ = ws.send(Message::Text(
            json!({"op":0,"d":{"authentication":{"challenge":"x","salt":"y"}}})
                .to_string()
                .into(),
        ));
        assert!(!matches!(ws.read(), Ok(Message::Text(_))));
    });
    assert!(Session::connect(&r.config.obs, Some(Arc::downgrade(&r))).is_err());
    server.join().unwrap();
}

#[test]
fn optional_integration_does_not_require_a_listener() {
    let (listener, config) = listener();
    let server = thread::spawn(move || {
        let (tcp, _) = listener.accept().unwrap();
        drop(tcp);
    });
    let (r, worker) = worker(config);
    wait_for(|| !r.lock().obs.status.is_empty());
    assert!(!r.lock().obs.connected && !r.saving.load(Relaxed));
    assert_eq!(trigger_for(&r, None), Route::Platform);
    assert!(r.enqueue(Replay::new(None)).is_err());
    r.stop.store(true, Relaxed);
    worker.join().unwrap();
    server.join().unwrap();
}

fn isolated_profile() -> std::path::PathBuf {
    assert_eq!(std::env::var("FC_OBS_QA").as_deref(), Ok("isolated"));
    let profile = store::app_dir();
    assert!(std::env::var_os("FC_TEST").is_some() && std::env::var_os("FC_PROFILE_DIR").is_some());
    assert!(profile.starts_with(std::env::temp_dir()));
    assert!(
        profile
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("obs-")
    );
    assert!(profile.is_dir());
    profile
}
#[cfg(windows)]
#[test]
#[ignore = "Requires disposable FC_PROFILE_DIR under TEMP and FC_OBS_QA=isolated"]
fn vault_roundtrip_close_and_failure_leave_previous_credentials_intact() {
    let _root = isolated_profile();
    assert!(!vault_path().exists());
    let e = engine();
    let mut panel = Panel::new(&e);
    let tick = |p: &mut Panel| {
        let until = Instant::now() + Duration::from_secs(8);
        while p.tick(&e) {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(5))
        }
    };
    tick(&mut panel);
    assert!(!panel.locked && panel.runtime.is_none());
    panel.form.obs.seconds = 43;
    panel.apply(&e);
    tick(&mut panel);
    assert_eq!(Vault::load().unwrap().obs.seconds, 43);
    panel.form.obs.password = "synthetic-fc-test-password".into();
    panel.form.obs.enabled = true;
    panel.apply(&e);
    drop(panel);
    let data = std::fs::read(vault_path()).unwrap();
    let protected: Vec<u8> = serde_json::from_slice(&data).unwrap();
    assert!(!String::from_utf8_lossy(&protected).contains("synthetic-fc-test-password"));
    let mut saved = Vault::load().unwrap();
    assert_eq!(saved.obs.password, "synthetic-fc-test-password");
    saved.obs.password = "x".repeat(90_000);
    assert!(saved.save().is_err());
    assert_eq!(std::fs::read(vault_path()).unwrap(), data);
    std::fs::write(vault_path(), b"invalid test envelope").unwrap();
    let mut panel = Panel::new(&e);
    tick(&mut panel);
    assert!(panel.locked && panel.runtime.is_none());
    panel.apply(&e);
    assert_eq!(
        std::fs::read(vault_path()).unwrap(),
        b"invalid test envelope"
    );
    panel.form = Vault::default();
    panel.vault(true);
    tick(&mut panel);
    assert!(!panel.locked && !vault_path().exists());
}

#[test]
#[ignore = "Requires FFmpeg and disposable FC_PROFILE_DIR under TEMP with FC_OBS_QA=isolated"]
fn synthetic_replay_preserves_original_tail_preview_duration_and_editor_scenes() {
    let root = isolated_profile();
    assert!(!root.join("clips.json").exists());
    assert!(store::cache_dir().starts_with(&root));
    store::set_neural(false, false);
    let source = root.join("synthetic.mkv");
    assert!(!source.exists());
    let src = source.to_str().unwrap();
    let video = crate::ff::run(&[
        "-nostdin",
        "-f",
        "lavfi",
        "-i",
        "color=c=red:s=320x180:r=20:d=1",
        "-f",
        "lavfi",
        "-i",
        "color=c=blue:s=320x180:r=20:d=1",
        "-filter_complex_threads",
        "1",
        "-filter_complex",
        "[0:v][1:v]concat=n=2:v=1:a=0[v]",
        "-map",
        "[v]",
        "-c:v",
        "libx264",
        "-threads",
        "1",
        "-preset",
        "ultrafast",
        src,
    ]);
    assert!(
        video.status.success(),
        "{}",
        String::from_utf8_lossy(&video.stderr)
    );
    let bytes = std::fs::read(&source).unwrap();
    let e = engine();
    let mut cfg = Obs {
        seconds: 1,
        source: "cam".into(),
        ..Default::default()
    };
    let now = Instant::now();
    let history = VecDeque::from([
        (
            now - Duration::from_secs(3),
            "Webcam".into(),
            Some([0.75, 0.75, 1., 1.]),
        ),
        (now - Duration::from_millis(400), "Game".into(), None),
    ]);
    let signal = Signal {
        at: 240,
        viewers: 0,
        word: Some("клип".into()),
        trigger: "voice".into(),
        score: 83,
        why: "test".into(),
        start: Some(100),
    };
    let mut automatic = Replay::new(None);
    automatic.signal = Some(signal);
    let first = import(&e, &cfg, src, history.clone(), now, automatic).unwrap();
    assert!(first.contains("добавлен"));
    let clip = e.store.lock().unwrap().clips[0].clone();
    assert!((clip.duration - 1.).abs() < 0.1);
    assert_eq!(clip.source, "OBS");
    assert_eq!(clip.rest["voice_command"], "клип");
    assert_eq!(clip.rest["obs_webcam_source"], "cam");
    let shots = layouts(&clip);
    assert_eq!(shots.len(), 2);
    assert!((shots[1].0 - 0.6).abs() < 0.1);
    let mut edit = crate::edit::Edit::default();
    edit.apply_cam_scenes(&shots);
    assert_eq!(edit.scenes.len(), 2);
    let thumb = store::cache_dir()
        .join("thumbs")
        .join(format!("{}.jpg", store::safe_name(&clip.id)));
    let preview = image::open(thumb).unwrap().to_rgb8();
    assert_eq!(preview.dimensions(), (640, 360));
    let pixel = preview.get_pixel(320, 180);
    assert!(
        pixel[2] > 200 && pixel[0] < 30,
        "tail of replay must be blue"
    );
    cfg.seconds = 120;
    let second = import(&e, &cfg, src, history, now, Replay::new(None)).unwrap();
    assert!(second.contains("из 120 с"));
    let store = e.store.lock().unwrap();
    assert_eq!(store.clips.len(), 2);
    let full = store.clips.iter().find(|c| c.id != clip.id).unwrap();
    assert!((full.duration - 2.).abs() < 0.1);
    assert!(full.rest.get("voice_command").is_none());
    assert!(Path::new(&full.src).is_file() && Path::new(&clip.src).is_file());
    assert!(root.join("clips.json").is_file());
    assert_eq!(std::fs::read(&source).unwrap(), bytes);
}

#[test]
#[ignore = "Requires FFmpeg and disposable FC_PROFILE_DIR under TEMP with FC_OBS_QA=isolated"]
fn routed_event_through_socket_reaches_library_once() {
    let root = isolated_profile();
    assert!(!root.join("clips.json").exists());
    assert!(store::cache_dir().starts_with(&root));
    store::set_neural(false, false);
    let source = root.join("buffer.mkv");
    let destination = root.join("saved.mkv");
    let manual = root.join("manual.mkv");
    assert!(!source.exists() && !destination.exists() && !manual.exists());
    let video = crate::ff::run(&[
        "-nostdin",
        "-f",
        "lavfi",
        "-i",
        "color=c=purple:s=320x180:r=20:d=2",
        "-c:v",
        "libx264",
        "-threads",
        "1",
        "-preset",
        "ultrafast",
        source.to_str().unwrap(),
    ]);
    assert!(
        video.status.success(),
        "{}",
        String::from_utf8_lossy(&video.stderr)
    );
    let bytes = std::fs::read(source).unwrap();
    let (listener, mut config) = listener();
    config.seconds = 1;
    config.login = "demo".into();
    config.signals = [true; 4];
    let server = thread::spawn(move || {
        let mut ws = socket(&listener);
        snapshot(&mut ws, 100);
        for path in [manual, destination] {
            let save = expect_save(&mut ws);
            response(&mut ws, &save, 100, json!({}));
            std::fs::write(&path, &bytes).unwrap();
            let notification = event(
                "ReplayBufferSaved",
                json!({"savedReplayPath":path.to_str().unwrap()}),
            );
            send(&mut ws, notification.clone());
            // Duplicate notifications must not import a clip twice or
            // provide a stale path for the next save on this connection.
            send(&mut ws, notification);
        }
        assert!(!matches!(ws.read(), Ok(Message::Text(_))));
    });
    let mut e = engine();
    let (tx, events) = crossbeam_channel::unbounded();
    e.tx = tx;
    let (r, rx) = runtime(config);
    let (worker, eng) = (r.clone(), e.clone());
    let background = thread::spawn(move || run(&worker, &eng, rx));
    wait_for(|| r.lock().obs.replay);
    r.enqueue(Replay::with_seconds(2)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while e.is_busy() || r.saving.load(Relaxed) {
        assert!(Instant::now() < deadline, "manual replay import timed out");
        thread::sleep(Duration::from_millis(30));
    }
    assert_eq!(r.config.obs.seconds, 1);
    let manual = e.store.lock().unwrap().clips[0].clone();
    assert!((manual.duration - 2.).abs() <= 0.05);
    assert!(manual.rest.get("moment_trigger").is_none());
    assert!(manual.intact_outputs());
    let signal = Signal {
        at: 240,
        viewers: 0,
        word: None,
        trigger: "chat".into(),
        score: 85,
        why: "event".into(),
        start: Some(100),
    };
    assert_eq!(trigger_for(&r, Some(signal)), Route::Obs);
    // Disconnecting after confirmation should not discard an in-progress import.
    r.stop.store(true, Relaxed);
    background.join().unwrap();
    server.join().unwrap();
    let until = Instant::now() + Duration::from_secs(60);
    while e.is_busy() {
        assert!(Instant::now() < until);
        thread::sleep(Duration::from_millis(30));
    }
    assert!(!r.saving.load(Relaxed));
    let store = e.store.lock().unwrap();
    assert_eq!(store.clips.len(), 2);
    let clip = store.clips.iter().find(|c| c.id != manual.id).unwrap();
    assert!((clip.duration - 1.).abs() <= 0.05);
    let messages: Vec<_> = events.try_iter().collect();
    for saved in [&manual, clip] {
        let count = messages
            .iter()
            .filter(|m| matches!(m, Event::ObsImported { id, .. } if id == &saved.id))
            .count();
        assert_eq!(count, 1, "one actionable notification per clip");
    }
    assert!(
        !messages
            .iter()
            .any(|m| matches!(m, Event::Notice(Notice::Success(_))))
    );
    assert_eq!(clip.login, "demo");
    assert_eq!(clip.rest["moment_trigger"], "chat");
    assert_eq!(clip.score, 85);
    assert_eq!(clip.rest["obs_scenes_v1"][0]["scene"], "A");
    assert_eq!(
        clip.rest["obs_scenes_v1"][0]["cam"],
        json!([0.8, 0.6, 1., 1.])
    );
    assert!(root.join("clips.json").is_file() && root.join("saved.mkv").is_file());
    assert!(clip.intact_outputs());
    println!(
        "One socket, 2 s manual then 1 s automatic, two clips and two actionable notifications"
    );
}

/// Check the presentation timestamps as well as container and stream headers.
/// A VFR gap at the tail can otherwise make those disagree by several frames.
fn assert_replay_timeline(path: &Path, seconds: f64, fps: f64, audio_tracks: usize) {
    use std::process::{Command, Stdio};
    assert!(path.starts_with(isolated_profile()));
    let report = path.with_extension("probe.json");
    let output = std::fs::File::create_new(&report).unwrap();
    let mut child = crate::ff::hide(&mut Command::new(crate::ff::ffprobe().expect("FFprobe")))
        .args([
            "-v", "error", "-threads", "1", "-protocol_whitelist", "file",
            "-show_entries", "frame=stream_index,best_effort_timestamp_time,duration_time:stream=index,start_time,duration,codec_type,avg_frame_rate:format=duration",
            "-of", "json", "-i",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::from(output))
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                assert!(status.success());
                break;
            }
            Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(30)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("OBS timeline probe failed or timed out");
            }
        }
    }
    let data: Value = serde_json::from_slice(&std::fs::read(report).unwrap()).unwrap();
    let seconds_of = |v: &Value| v.as_str().unwrap().parse::<f64>().unwrap();
    let tolerance = 1. / fps + 0.00001;
    let streams = data["streams"].as_array().unwrap();
    assert_eq!(streams.len(), audio_tracks + 1);
    assert!((seconds_of(&data["format"]["duration"]) - seconds).abs() <= tolerance);
    let mut video_end = 0.;
    for (i, stream) in streams.iter().enumerate() {
        assert_eq!(stream["codec_type"], if i == 0 { "video" } else { "audio" });
        assert!(seconds_of(&stream["start_time"]).abs() <= tolerance);
        assert!((seconds_of(&stream["duration"]) - seconds).abs() <= tolerance);
        let frames: Vec<_> = data["frames"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["stream_index"] == stream["index"])
            .collect();
        assert!(!frames.is_empty());
        let pts = |frame: &Value| seconds_of(&frame["best_effort_timestamp_time"]);
        assert!(pts(frames[0]).abs() <= tolerance);
        let last = frames.last().unwrap();
        let end = pts(last) + seconds_of(&last["duration_time"]);
        assert!((end - seconds).abs() <= tolerance);
        if i == 0 {
            video_end = end;
            assert!((frames.len() as f64 - seconds * fps).abs() <= 1.);
            for pair in frames.windows(2) {
                assert!(((pts(pair[1]) - pts(pair[0])) - 1. / fps).abs() < 0.0001);
            }
        } else {
            assert!((end - video_end).abs() <= tolerance, "audio/video drift");
        }
    }
}

#[test]
#[ignore = "Requires FFmpeg, FFprobe and a disposable obs-* profile"]
fn obs_replay_cut_limits_vfr_and_preserves_optional_tracks() {
    let root = isolated_profile();
    assert_eq!(std::fs::read_dir(&root).unwrap().count(), 0);
    let stop = AtomicBool::new(false);
    let run = |name: &str, input: &[&str], seconds, fps, tracks| {
        let source = root.join(format!("{name}.mkv"));
        let output = root.join(format!("{name}.mp4"));
        let mut args = vec!["-nostdin", "-filter_threads", "1", "-f", "lavfi", "-i"];
        args.extend_from_slice(input);
        args.extend([
            "-c:v",
            "libx264",
            "-threads:v",
            "1",
            source.to_str().unwrap(),
        ]);
        let created = crate::ff::run_stoppable(&args, &stop, Duration::from_secs(30));
        assert!(
            created.status.success(),
            "{}",
            String::from_utf8_lossy(&created.stderr)
        );
        let cut = crate::ff::cut_obs_replay(source.to_str().unwrap(), 0., seconds, &output, &stop);
        assert!(
            cut.status.success(),
            "{}",
            String::from_utf8_lossy(&cut.stderr)
        );
        assert_replay_timeline(&output, seconds, fps, tracks);
    };
    run(
        "silent-vfr",
        &[
            "testsrc2=size=64x48:rate=1000:duration=0.25",
            "-vf",
            r"select=not(eq(n\,33))",
            "-fps_mode",
            "vfr",
            "-an",
        ],
        0.25,
        120.,
        0,
    );
    run(
        "two-tracks",
        &[
            "testsrc2=size=128x72:rate=24:duration=2",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=mono:d=1.6",
            "-itsoffset",
            "0.125",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=44100:cl=stereo:d=1.2",
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-map",
            "2:a",
            "-c:a",
            "pcm_s16le",
        ],
        2.,
        24.,
        2,
    );
    let cancelled = root.join("cancelled.mp4");
    stop.store(true, Relaxed);
    let result = crate::ff::cut_obs_replay(
        root.join("two-tracks.mkv").to_str().unwrap(),
        0.,
        2.,
        &cancelled,
        &stop,
    );
    assert!(!result.status.success() && !cancelled.exists());
}

/// Replay the post-identification frames captured from portable OBS 33.0.3
/// (obs-websocket 5.7.6) with its silent synthetic MKV. No OBS process needed.
/// Only request IDs, the extra pre-start poll and the fresh local path differ.
#[test]
#[ignore = "Requires FC_OBS_CAPTURE_DIR, FFmpeg, FFprobe and an empty disposable obs-* profile"]
fn captured_obs_33_start_reconnect_and_import() {
    use std::{fs, path::PathBuf};
    let root = isolated_profile();
    assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
    let dir = PathBuf::from(std::env::var_os("FC_OBS_CAPTURE_DIR").unwrap());
    let load = |name: &str, digest: &str| {
        let file = dir.join(name);
        assert!(file.is_file() && file.metadata().unwrap().len() < 1_000_000);
        let bytes = fs::read(file).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(&bytes)), digest);
        bytes
    };
    let trace: Vec<Value> = serde_json::from_slice(&load(
        "trace.json",
        "d08229c5818b73686c7ca678850c8fb36c2fe3af7d971c1adda8130fd89e7310",
    ))
    .unwrap();
    let media = load(
        "synthetic.mkv",
        "420a9ad05abd7278459cda64e0ec8c80b3da609d68db66852ca03fc53801c552",
    );
    assert_eq!(trace.len(), 39);
    let destination = root.join("replay.mkv");
    let (listener, mut config) = listener();
    config.mode = 1;
    config.source = "FCVideo".into();
    config.login = "sandbox".into();
    config.seconds = 60;
    let (disconnect, proceed) = mpsc::channel();
    let server = thread::spawn(move || {
        let frame = |i: usize| &trace[i]["frame"];
        let exchange = |ws: &mut Socket, i: usize| {
            let got = receive(ws);
            assert_eq!(got["op"], 6);
            assert_eq!(frame(i)["op"], 6);
            assert_eq!(got["d"]["requestType"], frame(i)["d"]["requestType"]);
            assert_eq!(got["d"]["requestData"], frame(i)["d"]["requestData"]);
            let mut answer = frame(i + 1).clone();
            assert_eq!(answer["op"], 7);
            assert_eq!(answer["d"]["requestId"], frame(i)["d"]["requestId"]);
            answer["d"]["requestId"] = got["d"]["requestId"].clone();
            send(ws, answer);
        };
        let mut ws = socket(&listener);
        for i in (2..14).step_by(2) {
            exchange(&mut ws, i);
        }
        // FastClipper rechecks the disabled buffer before acting on the click.
        exchange(&mut ws, 6);
        exchange(&mut ws, 14);
        for i in [17, 18] {
            assert_eq!(frame(i)["d"]["eventType"], "ReplayBufferStateChanged");
            send(&mut ws, frame(i).clone());
        }
        proceed.recv_timeout(Duration::from_secs(8)).unwrap();
        drop(ws);
        let mut ws = socket(&listener);
        for i in (20..36).step_by(2) {
            exchange(&mut ws, i);
        }
        let mut saved = frame(36).clone();
        assert_eq!(saved["d"]["eventType"], "ReplayBufferSaved");
        assert_eq!(
            saved["d"]["eventData"]["savedReplayPath"],
            frame(38)["d"]["responseData"]["savedReplayPath"]
        );
        let elapsed = |i: usize| trace[i]["ms"].as_u64().unwrap();
        thread::sleep(Duration::from_millis(elapsed(36) - elapsed(35)));
        fs::write(&destination, media).unwrap();
        saved["d"]["eventData"]["savedReplayPath"] = json!(destination);
        send(&mut ws, saved);
        assert!(!matches!(ws.read(), Ok(Message::Text(_))));
    });
    store::set_neural(false, false);
    let e = engine();
    let (r, rx) = runtime(config);
    let (worker, eng) = (r.clone(), e.clone());
    let background = thread::spawn(move || run(&worker, &eng, rx));
    wait_for(|| r.lock().obs.scene == "FCSynthetic");
    assert!(!r.lock().obs.replay);
    assert_eq!(trigger_for(&r, None), Route::Local);
    r.enqueue(Replay::start_buffer()).unwrap();
    wait_for(|| r.lock().obs.replay && !r.saving.load(Relaxed));
    assert!(r.enqueue(Replay::start_buffer()).is_err());
    disconnect.send(()).unwrap();
    wait_for(|| !r.lock().obs.connected);
    assert_eq!(trigger_for(&r, None), Route::Local);
    wait_for(|| r.lock().obs.replay);
    let (reply, result) = mpsc::channel();
    let mut request = Replay::with_seconds(2);
    request.answer = Some(reply);
    r.enqueue(request).unwrap();
    assert!(matches!(
        result.recv_timeout(Duration::from_secs(15)),
        Ok(Reply::Saved)
    ));
    assert_eq!(r.config.obs.seconds, 60);
    r.stop.store(true, Relaxed);
    background.join().unwrap();
    server.join().unwrap();
    let until = Instant::now() + Duration::from_secs(80);
    while e.is_busy() || r.saving.load(Relaxed) {
        assert!(Instant::now() < until, "replay import timed out");
        thread::sleep(Duration::from_millis(40));
    }
    let library = e.store.lock().unwrap();
    assert_eq!(library.clips.len(), 1);
    let clip = &library.clips[0];
    assert_eq!(clip.source, "OBS");
    assert_eq!(clip.rest["obs_scenes_v1"][0]["scene"], "FCSynthetic");
    assert_eq!(clip.rest["obs_webcam_source"], "FCVideo");
    assert!(clip.intact_outputs() && (clip.duration - 2.).abs() <= 0.05);
    assert_replay_timeline(Path::new(&clip.src), 2., 20., 1);
    assert!(root.join("clips.json").is_file() && root.join("replay.mkv").is_file());
    assert!(
        store::cache_dir()
            .join("thumbs")
            .join(format!("{}.jpg", clip.id))
            .is_file()
    );
    assert!(!vault_path().exists());
    println!("OBS 33.0.3 trace: start, reconnect, one 2s manual clip with the default still 60s");
}

/// Runs only under the offline Sandbox launcher. The second OBS connection
/// observes the server's own notification, independently of the app worker.
#[cfg(all(test, windows))]
#[test]
#[ignore = "Requires the disposable Windows Sandbox guest, verified synthetic OBS and local FFmpeg"]
fn disposable_windows_sandbox_obs_roundtrip() {
    use std::{fs, net::Shutdown};
    let profile = isolated_profile();
    assert_eq!(profile, Path::new(r"C:\FCQA\temp\obs-sandbox"));
    assert_eq!(std::env::temp_dir(), Path::new(r"C:\FCQA\temp"));
    assert!(
        std::env::var("USERNAME")
            .unwrap()
            .eq_ignore_ascii_case("WDAGUtilityAccount")
    );
    assert_eq!(
        std::env::current_exe().unwrap(),
        Path::new(r"C:\FCQA\bin\check.exe")
    );
    assert_eq!(
        crate::ff::ffmpeg().as_deref(),
        Some(Path::new(r"C:\FCQA\bin\ffmpeg.exe"))
    );
    let guard: Value =
        serde_json::from_slice(&fs::read(r"C:\FCQA\isolation.json").unwrap()).unwrap();
    let nonce = std::env::var("FC_WSB_NONCE").unwrap();
    assert!(nonce.len() == 32 && guard["nonce"] == nonce);
    assert!(guard["loopbackOnly"] == true && guard["syntheticOnly"] == true);
    let port = guard["port"].as_u64().unwrap();
    assert!((49152..=65535).contains(&port));
    let recordings = Path::new(r"C:\FCQA\recordings");
    assert_eq!(fs::read_dir(recordings).unwrap().count(), 0);
    assert!(!profile.join("clips.json").exists() && !vault_path().exists());
    store::set_neural(false, false);
    let mut config = Obs {
        enabled: true,
        port: port as u16,
        mode: 1,
        login: "sandbox".into(),
        seconds: 2,
        source: "FCPlate".into(),
        ..Default::default()
    };
    // Verify that the server requires authentication before providing it.
    assert!(matches!(
        Session::connect(&config, None),
        Err("Укажи пароль сервера OBS WebSocket")
    ));
    config.password = std::env::var("FC_WSB_AUTH").unwrap();
    assert!(config.password.len() >= 8);
    let mut observer = Session::connect(&config, None).expect("authenticated OBS connection");
    let version = observer.request("GetVersion", json!({})).unwrap();
    assert_eq!(version["obsVersion"], "33.0.3");
    let data = observer.request("GetInputList", json!({})).unwrap();
    let inputs = data["inputs"].as_array().unwrap();
    assert_eq!(inputs.len(), 2);
    assert!(inputs.iter().any(|i| {
        i["inputName"] == "FCPlate"
            && i["inputKind"]
                .as_str()
                .is_some_and(|s| s.starts_with("color_source"))
    }));
    assert!(
        inputs
            .iter()
            .any(|i| i["inputName"] == "FCVideo" && i["inputKind"] == "ffmpeg_source")
    );
    observer.refresh().unwrap();
    assert_eq!(observer.state.scene, "FCSynthetic");
    assert!(!observer.state.streaming && !observer.state.recording);
    let ready = Instant::now() + Duration::from_secs(30);
    while !observer.state.replay {
        assert!(Instant::now() < ready, "OBS replay buffer unavailable");
        thread::sleep(Duration::from_millis(250));
        observer.outputs().unwrap();
    }
    println!(
        "OBS 33.0.3 authenticated, two synthetic inputs, no stream or recording, buffer active"
    );

    // A byte-transparent loopback relay only interrupts this client's socket.
    // No access to other OBS clients or changes to OBS settings are necessary.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let forward = || {
        let deadline = Instant::now() + Duration::from_secs(15);
        let client = loop {
            match listener.accept() {
                Ok((client, peer)) => {
                    assert!(peer.ip().is_loopback());
                    break client;
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "OBS client did not connect");
                    thread::sleep(Duration::from_millis(15));
                }
                Err(e) => panic!("relay error: {e}"),
            }
        };
        client.set_nonblocking(false).unwrap();
        let server = TcpStream::connect(("127.0.0.1", port as u16)).unwrap();
        for (src, dst) in [(&client, &server), (&server, &client)] {
            src.set_nodelay(true).unwrap();
            let (mut src, mut dst) = (src.try_clone().unwrap(), dst.try_clone().unwrap());
            thread::spawn(move || {
                let _ = std::io::copy(&mut src, &mut dst);
                let _ = dst.shutdown(Shutdown::Both);
            });
        }
        (client, server)
    };
    let e = engine();
    config.port = listener.local_addr().unwrap().port();
    let (r, rx) = runtime(config);
    let (worker, eng) = (r.clone(), e.clone());
    let background = thread::spawn(move || run(&worker, &eng, rx));
    let connected = || {
        let state = r.lock();
        let obs = &state.obs;
        obs.connected
            && obs.replay
            && obs.scene == "FCSynthetic"
            && !obs.streaming
            && !obs.recording
    };
    let (client, server) = forward();
    wait_for(connected);
    let _ = client.shutdown(Shutdown::Both);
    let _ = server.shutdown(Shutdown::Both);
    wait_for(|| !r.lock().obs.connected);
    assert_eq!(trigger_for(&r, None), Route::Local);
    let _second = forward();
    wait_for(connected);
    thread::sleep(Duration::from_secs(4));
    assert!(connected() && !r.saving.load(Relaxed));
    assert_eq!(fs::read_dir(recordings).unwrap().count(), 0);
    println!(
        "FastClipper connected, disconnected, rejected offline save, reconnected without retry"
    );
    assert_eq!(trigger_for(&r, None), Route::Obs);
    let until = Instant::now() + Duration::from_secs(8);
    let file = loop {
        let event = observer.read(until).expect("OBS ReplayBufferSaved");
        if event["op"] == 5 && event["d"]["eventType"] == "ReplayBufferSaved" {
            break std::path::PathBuf::from(
                event["d"]["eventData"]["savedReplayPath"].as_str().unwrap(),
            );
        }
    };
    assert_eq!(file.parent(), Some(recordings));
    assert!(file.is_file() && file.metadata().unwrap().len() > 0);
    let last = observer
        .request("GetLastReplayBufferReplay", json!({}))
        .unwrap();
    assert_eq!(Path::new(last["savedReplayPath"].as_str().unwrap()), file);
    let until = Instant::now() + Duration::from_secs(70);
    while e.is_busy() || r.saving.load(Relaxed) {
        assert!(Instant::now() < until, "replay import timed out");
        thread::sleep(Duration::from_millis(50));
    }
    r.stop.store(true, Relaxed);
    background.join().unwrap();
    let _ = observer.ws.close(None);
    assert_eq!(fs::read_dir(recordings).unwrap().count(), 1);
    let library = e.store.lock().unwrap();
    assert_eq!(library.clips.len(), 1);
    let clip = &library.clips[0];
    assert!(clip.intact_outputs() && Path::new(&clip.src).starts_with(&profile));
    assert!((0.2..=2.3).contains(&clip.duration));
    assert_eq!(clip.source, "OBS");
    assert_eq!(clip.rest["obs_scenes_v1"][0]["scene"], "FCSynthetic");
    let thumb = store::cache_dir()
        .join("thumbs")
        .join(format!("{}.jpg", clip.id));
    assert!(thumb.is_file() && profile.join("clips.json").is_file());
    assert!(!vault_path().exists());
    println!(
        "SaveReplayBuffer -> ReplayBufferSaved confirmed independently, one file, one clip, preview, scene, duration {:.3}s",
        clip.duration
    );
}
