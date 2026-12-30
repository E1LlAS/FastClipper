//! A loopback HLS origin. Each issuance gets a distinct playlist directory.
//! The transport deliberately closes a response mid-segment, independently of
//! the PC's real connectivity. No provider, proxy or credentials are required.
use super::*;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;

struct Origin {
    address: String,
    stop: Arc<AtomicBool>,
    faults: Arc<AtomicUsize>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Origin {
    fn new(dir: &Path, duration: usize, step: usize) -> Self {
        let playlist = dir.join("index.m3u8");
        let output = ff::run(&[
            "-f",
            "lavfi",
            "-i",
            &format!("color=c=black:s=128x72:r=5:d={duration}"),
            "-f",
            "lavfi",
            "-i",
            &format!(
                "aevalsrc='if(between(t,300,310),0,0.2*sin(2*PI*440*t))':s=16000:d={duration}"
            ),
            "-c:v",
            "libx264",
            "-threads",
            "1",
            "-preset",
            "ultrafast",
            "-g",
            &(step * 5).to_string(),
            "-c:a",
            "aac",
            "-b:a",
            "32k",
            "-f",
            "hls",
            "-hls_time",
            &step.to_string(),
            "-hls_list_size",
            "0",
            "-hls_segment_filename",
            &dir.join("chunk-%d.ts").to_string_lossy(),
            &playlist.to_string_lossy(),
        ]);
        assert!(ff::ok(&output), "synthetic HLS creation failed");
        let files = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .filter(|f| {
                f.path()
                    .extension()
                    .is_some_and(|s| s == "m3u8" || s == "ts")
            })
            .map(|f| {
                (
                    f.file_name().to_string_lossy().to_string(),
                    fs::read(f.path()).unwrap(),
                )
            })
            .collect::<HashMap<_, _>>();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let stop = Arc::new(AtomicBool::new(false));
        let faults = Arc::new(AtomicUsize::new(0));
        let shutdown = stop.clone();
        let errors = faults.clone();
        let worker = thread::spawn(move || {
            while !shutdown.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((socket, _)) => {
                        let _ = serve(socket, &files, &errors);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(2))
                    }
                    Err(e) => panic!("loopback listener failed: {e}"),
                }
            }
        });
        Self {
            address,
            stop,
            faults,
            worker: Some(worker),
        }
    }

    fn stream(&self, modes: &'static [&'static str]) -> (VodStream, Arc<AtomicUsize>) {
        let address = self.address.clone();
        let count = Arc::new(AtomicUsize::new(0));
        let issuances = count.clone();
        let stream = VodStream::from_provider(move || {
            let i = issuances.fetch_add(1, Ordering::SeqCst);
            let mode = modes[i.min(modes.len() - 1)];
            let url = format!("{address}/{mode}/{i}/index.m3u8?signature=secret-fixture");
            Ok(twitch::VodStreams { video: Some(url.clone()), audio: Some(url), ..Default::default() })
        })
        .unwrap();
        (stream, count)
    }
}

impl Drop for Origin {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn serve(
    mut socket: TcpStream,
    files: &HashMap<String, Vec<u8>>,
    faults: &AtomicUsize,
) -> std::io::Result<()> {
    socket.set_nonblocking(false)?;
    socket.set_read_timeout(Some(Duration::from_secs(3)))?;
    socket.set_write_timeout(Some(Duration::from_secs(3)))?;
    let mut reader = BufReader::new(&socket);
    let mut request = String::new();
    reader.read_line(&mut request)?;
    let mut line = String::new();
    while reader.read_line(&mut line)? > 0 && line != "\r\n" {
        line.clear();
    }
    let path = request
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .split('?')
        .next()
        .unwrap();
    let mut parts = path.trim_start_matches('/').split('/');
    let mode = parts.next().unwrap_or_default();
    let file = parts.nth(1).unwrap_or_default();
    let Some(body) = files.get(file) else {
        return Ok(());
    };
    if mode == "paced" && file.ends_with(".ts") {
        thread::sleep(Duration::from_millis(175));
    }
    let fail = mode
        .split_once('-')
        .filter(|(_, idx)| file == format!("chunk-{idx}.ts"));
    let problem = if mode == "auth-playlist" && file == "index.m3u8" {
        Some("auth")
    } else {
        fail.map(|(kind, _)| kind)
    };
    if problem.is_some() {
        faults.fetch_add(1, Ordering::Relaxed);
    }
    if let Some("deny" | "auth") = problem {
        let status = if problem == Some("auth") {
            "401 Unauthorized"
        } else {
            "403 Forbidden"
        };
        return write!(
            socket,
            "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
    }
    let kind = if file.ends_with(".ts") {
        "video/mp2t"
    } else {
        "application/vnd.apple.mpegurl"
    };
    write!(
        socket,
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    let length = if problem == Some("drop") {
        body.len() / 3
    } else {
        body.len()
    };
    socket.write_all(&body[..length])
}

fn candidate(start: u64, len: u64) -> Candidate {
    serde_json::from_value(serde_json::json!({
        "score":90,"event":start+1,"why":"fixture","start":start,"len":len,
        "check":null,"checked_words":true,"attempted":false
    }))
    .unwrap()
}

fn messages(rx: &crossbeam_channel::Receiver<Event>) -> Vec<String> {
    let lines = rx
        .try_iter()
        .filter_map(|event| match event {
            Event::Log(line) => Some(line),
            Event::Progress(stage) => Some(stage.line()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(
        lines
            .iter()
            .all(|s| !s.contains("secret-fixture") && !s.contains("127.0.0.1"))
    );
    lines
}

#[test]
#[ignore = "Isolated FC_PROFILE_DIR, paced loopback HLS and local FFmpeg only"]
fn recording_hls_shows_live_megabytes_for_audio_and_the_whole_recording() {
    let dir = sandbox().join("transfer-ui");
    fs::create_dir(&dir).unwrap();
    let server = Origin::new(&dir, 48, 3);
    let (e,rx) = test_engine(&store::Config::default(),vec![]);
    let (mut stream, issued) = server.stream(&["paced"]);
    let actual:u64 = fs::read_dir(&dir).unwrap().flatten()
        .filter(|f| f.path().extension().is_some_and(|s|s=="ts"))
        .map(|f| f.metadata().unwrap().len()).sum();
    stream.video_bps = actual * 8 / 48;
    let audio = dir.join("test.mka");
    let meter = crate::transfer::hls::Meter::new(Some(48.),stream.video_bps,None,false);
    let updates = std::cell::RefCell::new(Vec::new());
    crate::transcript::copy_audio(&e, stream.audio(), &audio, meter,
        &|s| updates.borrow_mut().push(s)).unwrap();
    let full = dir.join("test.mkv");
    stream.download(&e,&full,48.,true).unwrap();
    assert_eq!(issued.load(Ordering::Acquire),1);
    let screen = rx.try_iter().filter_map(|ev| match ev {
        Event::Progress(p) => p.download,
        _ => None,
    }).collect::<Vec<_>>();
    for (name, data, file) in [("audio",updates.into_inner(),audio),("full",screen,full)] {
        assert!(file.is_file());
        assert!((47.8..=48.3).contains(&ff::probe(&file.to_string_lossy()).0));
        let moving = data.iter().filter_map(|d| d.fraction).filter(|p| *p>0. && *p<0.99).collect::<Vec<_>>();
        assert!(moving.len()>=2,"{name}: {moving:?}");
        assert!(moving.windows(2).all(|p|p[1]>=p[0]),"{moving:?}");
        for update in &data {
            let line = crate::transfer::Progress::downloading(name,*update,0.05,0.15).line();
            assert!(line.contains("МБ") && line.contains('≈'));
            assert!(line.contains("Осталось") ||
                (update.fraction.is_some_and(|p| p >= 0.9999) && line.contains("Завершаю загрузку…")));
            assert!(!line.contains("secret-fixture") && !line.contains("127.0.0.1"));
            eprintln!("{line}");
        }
    }
}

#[test]
#[ignore = "Isolated FC_PROFILE_DIR, synthetic loopback HLS and local FFmpeg only"]
fn recording_hls_recovers_truncated_segments_and_stops_on_denial() {
    let dir = sandbox().join("hls-retry");
    fs::create_dir(&dir).unwrap();
    let server = Origin::new(&dir, 24, 4);
    let (e, rx) = test_engine(&store::Config::default(), vec![]);
    let out = dir.join("clip.mp4");
    let part = candidate(4, 12);
    for (modes, expected, requests) in [
        (&["drop-2", "ok"][..], None, 2),
        (&["deny-2", "ok"][..], None, 2),
        (&["deny-2"][..], Some(FORBIDDEN), 2),
        (&["auth-playlist"][..], Some(UNAUTHORIZED), 1),
        (&["auth-2"][..], Some(ff::VOD_DENIED_SEGMENT), 1),
    ] {
        let (mut stream, issued) = server.stream(modes);
        let before = server.faults.load(Ordering::Acquire);
        let result = stream.fetch(&e, &part, &out);
        assert!(server.faults.load(Ordering::Acquire) > before);
        assert_eq!(issued.load(Ordering::SeqCst), requests, "{modes:?}");
        if let Some(reason) = expected {
            let actual = result.unwrap_err();
            // Some FFmpeg versions expose the explicit 401 here, others only
            // report a refused segment. Neither permits another issuance.
            assert!(
                actual == reason || (reason == ff::VOD_DENIED_SEGMENT && actual == UNAUTHORIZED)
            );
            assert!(should_pause(reason) && !out.exists());
        } else {
            let path = result.unwrap();
            let length = ff::probe(&path.to_string_lossy()).0;
            assert!((11.8..=12.3).contains(&length), "{length}");
            fs::remove_file(path).unwrap();
        }
        let lines = messages(&rx);
        if expected.is_none() {
            assert!(lines.iter().any(|s| s.contains("связь восстановлена")));
        }
        eprintln!(
            "clip {modes:?}, issuances={requests}, success={}",
            expected.is_none()
        );
    }
    let (mut stream, issued) = server.stream(&["drop-2", "ok"]);
    let full = dir.join("full.mkv");
    stream.download(&e, &full, 24., false).unwrap();
    assert_eq!(issued.load(Ordering::SeqCst), 2);
    assert!((23.8..=24.3).contains(&ff::probe(&full.to_string_lossy()).0));
    let (mut stream, issued) = server.stream(&["deny-2"]);
    let result = stream.read(&e, "Читаю звук", |v| {
        one_sound(&e, &Audio::Stream(v), &mut None, 0, 24, 24)
    });
    assert_eq!(result.err().as_deref(), Some(FORBIDDEN));
    assert_eq!(issued.load(Ordering::SeqCst), 2);
    messages(&rx);
    eprintln!(
        "full duration verified after connection loss; persistent segment 403 stopped audio after one refresh"
    );
}

#[test]
#[ignore = "Isolated FC_PROFILE_DIR, synthetic 330s loopback HLS and local FFmpeg only"]
fn recording_hls_persists_only_complete_audio_after_an_outage() {
    let dir = sandbox().join("hls-resume");
    fs::create_dir(&dir).unwrap();
    let server = Origin::new(&dir, 330, 10);
    let src = RecordingSource::Twitch("fixture-audio".into());
    let cfg = store::Config {
        neural_enabled: false,
        ..Default::default()
    };
    let weights = Weights {
        neural: false,
        ..Default::default()
    };
    let (e, rx) = test_engine(&cfg, vec![]);
    let mut cp = Checkpoint::begin(&src, &cfg, None, None).unwrap();
    let (mut stream, issued) = server.stream(&["drop-31"]);
    let error = sound(&e, &mut cp, Audio::Stream(&mut stream), &weights, 330)
        .err()
        .unwrap();
    assert_eq!(error, INTERRUPTED);
    assert_eq!(issued.load(Ordering::SeqCst), RETRIES);
    assert!(server.faults.load(Ordering::Acquire) >= RETRIES);
    let committed = cp.get::<Sound>("audio", 0, 256 * 1024).unwrap();
    assert!(committed.valid(0, 300, false));
    assert!(cp.get::<Sound>("audio", 300, 256 * 1024).is_none());
    drop(cp);
    messages(&rx);

    let prior = pending_recording(&src).unwrap();
    assert!(prior.label().contains("300 из 330"));
    let mut cp = Checkpoint::begin(&src, &cfg, None, Some(prior)).unwrap();
    let (e, rx) = test_engine(&cfg, vec![]);
    let (mut fresh, issued) = server.stream(&["ok"]);
    let (levels, events) = sound(&e, &mut cp, Audio::Stream(&mut fresh), &weights, 330).unwrap();
    assert_eq!(issued.load(Ordering::Acquire), 1);
    assert_eq!(levels.len(), 330);
    assert!(events.is_empty());
    assert_eq!(&levels[..300], committed.levels.as_slice());
    assert!(
        levels[305] < -50. && levels[315] > -30.,
        "timestamp mismatch"
    );
    assert!(
        messages(&rx)
            .iter()
            .any(|line| line.contains("300 с звука"))
    );
    cp.complete().unwrap();
    assert!(pending_recording(&src).is_none());
    eprintln!(
        "3 truncated transfers; resumed 300/330 seconds, checked silence at 305s and tone at 315s"
    );

    // A long download for the editor must not start again from byte zero.
    let (mut full, issued) = server.stream(&["drop-31", "ok"]);
    let path = dir.join("long.mkv");
    let reason = full.download(&e, &path, 330., true).unwrap_err();
    assert_eq!(reason, DOWNLOAD_FAILED);
    assert_eq!(issued.load(Ordering::Acquire), 1);
    assert!(!path.exists());
    messages(&rx);
    eprintln!("late failure did not restart a full download or publish a partial file");
}
