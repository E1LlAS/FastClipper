use super::*;
use crate::{
    edit::Edit,
    editor_ui::PreparedMedia,
    engine::Event,
    export_queue::{Queue, Request},
};
use std::{
    io::Write,
    os::windows::io::AsRawHandle,
    path::{Path, PathBuf},
    process::{Child, Stdio},
    time::Instant,
};

// Keep an independent stream open across the pause. The process also
// supplies a real, owned PID for testing Windows executable lookup.
fn stream(analysis: bool) -> Child {
    let mut cmd = ff::base_cmd();
    if analysis {
        ff::ai_priority(&mut cmd);
    }
    cmd.args([
        "-f",
        "rawvideo",
        "-pixel_format",
        "rgb24",
        "-video_size",
        "16x16",
        "-framerate",
        "30",
        "-i",
        "pipe:0",
        "-c:v",
        "copy",
        "-f",
        "framemd5",
        "pipe:1",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    ff::spawn_owned(&mut cmd).unwrap()
}

fn priority(child: &Child) -> u32 {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetPriorityClass(handle: *mut std::ffi::c_void) -> u32;
    }
    // The test owns this live handle and never changes its priority.
    let class = unsafe { GetPriorityClass(child.as_raw_handle()) };
    assert_ne!(class, 0);
    class
}

fn feed(child: &mut Child, start: u8) {
    assert!(child.try_wait().unwrap().is_none());
    for frame in start..start + 8 {
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(&[frame; 16 * 16 * 3])
            .unwrap();
    }
}

fn finish(child: Child, frames: usize) {
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let log = String::from_utf8(output.stdout).unwrap();
    let count = log.lines().filter(|line| line.starts_with("0,")).count();
    assert_eq!(count, frames, "{log}");
}

const SECONDS: u64 = 30;

fn jobs(root: &Path) -> Vec<Request> {
    let source = root.join("synthetic.mp4");
    let file = source.to_str().unwrap();
    let video = format!("testsrc2=s=384x216:r=30:d={SECONDS}");
    let audio = format!("sine=frequency=430:sample_rate=48000:d={SECONDS}");
    let generated = ff::run(&[
        "-f",
        "lavfi",
        "-i",
        &video,
        "-f",
        "lavfi",
        "-i",
        &audio,
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-threads:v",
        "2",
        "-c:a",
        "aac",
        file,
    ]);
    assert!(
        ff::ok(&generated),
        "{}",
        String::from_utf8_lossy(&generated.stderr)
    );
    let media = PreparedMedia::read(file, false, &AtomicBool::new(false)).unwrap();
    let mut edit = Edit::open(file);
    edit.mode = "frame".into();
    edit.b = SECONDS as f64;
    ["game-a", "game-b"]
        .into_iter()
        .map(|id| {
            let mut job = crate::export_queue::testkit::request(root, id);
            job.source = media.source().clone();
            job.edit = edit.clone();
            job.clip.login = "qa".into();
            job.clip.duration = edit.b;
            job
        })
        .collect()
}

fn wait(queue: &Queue, mut ready: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(90);
    while !ready() {
        assert!(Instant::now() < until, "{}", queue.summary());
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn decoded_frames(path: &str) -> u64 {
    let output = ff::run(&[
        "-xerror",
        "-progress",
        "pipe:1",
        "-nostats",
        "-threads:v",
        "1",
        "-i",
        path,
        "-map",
        "0:v:0",
        "-fps_mode",
        "passthrough",
        "-f",
        "null",
        "-",
    ]);
    assert!(
        ff::ok(&output),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.strip_prefix("frame="))
        .next_back()
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

#[test]
#[ignore = "isolated, empty FC_PROFILE_DIR below FC_TEST, local FFmpeg, serial"]
fn foreground_transitions_drive_real_queue_and_resume_both_exports() {
    let root = PathBuf::from(std::env::var_os("FC_TEST").unwrap());
    let profile = PathBuf::from(std::env::var_os("FC_PROFILE_DIR").unwrap());
    assert!(root.is_absolute() && profile.parent() == Some(root.as_path()));
    assert_eq!(store::app_dir(), profile);
    assert!(!profile.join("export-queue").exists() && !profile.join("clips.json").exists());
    let media = profile.join("game57-media");
    std::fs::create_dir(&media).unwrap();
    let (_restore, mut s) = automatic();
    let requests = jobs(&media);
    let mut live = stream(false);
    let initial_priority = priority(&live);
    feed(&mut live, 0);
    let pid = live.id();
    let tick = |state| {
        sample_game(|except| foreground_game(except, Some(state), || pid, process_image));
    };
    tick(5);
    assert_normal();
    s.game_export = 1;
    s.exceptions = "other.exe".into();
    apply(&s);
    tick(3);
    assert!(gaming());
    assert_eq!(export_limit(), 0);
    let mut analysis = stream(true);
    let analysis_priority = priority(&analysis);
    assert_eq!(analysis_priority, 0x4000); // BELOW_NORMAL_PRIORITY_CLASS
    feed(&mut analysis, 0);
    finish(analysis, 8);

    // Use Queue::start and its normal capacity function, never a fake limit.
    let catalog: store::Shared = Arc::new(Mutex::new(store::Store {
        cfg: Default::default(),
        clips: vec![],
    }));
    let (events, received) = crossbeam_channel::unbounded();
    let queue = Queue::default();
    queue.start(events, &catalog);
    let tickets = queue.submit(requests).unwrap();
    for ticket in &tickets {
        wait(&queue, || {
            ticket.poll().is_some_and(|result| {
                result.unwrap();
                true
            })
        });
    }
    let waiting = || {
        !queue.is_busy()
            && tickets.iter().all(|t| queue.accepted_job_active(t.id))
            && queue.progress_for("game-a").is_none()
            && queue.progress_for("game-b").is_none()
    };
    wait(&queue, waiting);
    eprintln!("game57 initial limit=0 queued=2 running=0 ai_priority={analysis_priority:#x}");

    s.game_export = 0;
    apply(&s);
    assert_eq!((export_limit(), threads(), batch()), (1, 2, 1));
    wait(&queue, || {
        queue
            .progress_for("game-a")
            .is_some_and(|p| p.saved_frames() >= 300)
    });
    let first = queue.progress_for("game-a").unwrap();
    assert!(queue.progress_for("game-b").is_none());
    let saved = first.saved_frames();
    eprintln!("game57 limit=1 running=1 saved_frames={saved}");

    s.game_export = 1;
    apply(&s);
    wait(&queue, waiting);
    assert!(first.cancelled());
    assert!(catalog.lock().unwrap().clips.is_empty());
    feed(&mut live, 8);
    assert_eq!(priority(&live), initial_priority);
    eprintln!(
        "game57 paused limit=0 queued=2 running=0 saved_frames={}",
        first.saved_frames()
    );

    // An exclusion must clear the game policy, but never override a user pause.
    queue.pause_all(true);
    crate::export_queue::testkit::settle(&queue);
    s.exceptions = "other.exe, FFMPEG.EXE".into();
    apply(&s);
    tick(3);
    assert_normal();
    std::thread::sleep(Duration::from_millis(600));
    assert!(waiting());
    queue.pause_all(false);
    wait(&queue, || {
        queue.progress_for("game-a").is_some() && queue.progress_for("game-b").is_some()
    });
    let resumed = queue.progress_for("game-a").unwrap();
    assert!(!Arc::ptr_eq(&first, &resumed));
    assert_eq!(export_limit(), 2);
    eprintln!("game57 excluded limit=2 running=2");

    s.exceptions.clear();
    s.game_export = 2;
    apply(&s);
    tick(3);
    assert!(gaming() && ai_background() && !background());
    assert_eq!(export_limit(), 2);
    tick(5);
    assert_normal();
    feed(&mut live, 16);
    assert_eq!(priority(&live), initial_priority);
    finish(live, 24);
    let mut ended = vec![];
    loop {
        match received
            .recv_timeout(Duration::from_secs(180))
            .expect("queue event timeout")
        {
            Event::Edited {
                source_id,
                result,
                catalog_error,
                ..
            } => {
                assert!(catalog_error.is_none(), "{catalog_error:?}");
                let clip = result.unwrap().clip;
                let frames = decoded_frames(&clip.files[0]);
                assert_eq!(frames, SECONDS * 30);
                eprintln!("game57 output={source_id} decoded_frames={frames}");
                ended.push(source_id);
            }
            Event::ExportsDone { succeeded, failed } => {
                assert_eq!((succeeded, failed), (2, 0));
                break;
            }
            Event::Notice(notice) => panic!("queue error: {notice:?}"),
            _ => {}
        }
    }
    ended.sort();
    assert_eq!(ended, ["game-a", "game-b"]);
    assert_eq!(catalog.lock().unwrap().clips.len(), 2);
    assert!(!queue.is_busy() && !resumed.cancelled());
    assert_normal();
    eprintln!("game57 inactive limit=2 independent_frames=24 priority={initial_priority:#x}");
}
