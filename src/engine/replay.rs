//! Local output shared with automatic clips. Manual replays deliberately
//! skip scoring thresholds, OBS routing and platform clip creation.
use super::*;
use crate::chat_lines::ChatLine;
use live::replay::Selection;

/// Local replay keeps public messages independently of the detector. A
/// disabled detector has no vote, deduplication or activity state to replay.
#[derive(Default)]
pub(super) struct ChatFeed {
    inbox: Option<live::marks::Inbox>,
    pub emotes: HashSet<String>,
}

impl ChatFeed {
    pub fn configure(&mut self, enabled: bool, rules: &live::marks::Rules) {
        if enabled {
            self.inbox.get_or_insert_with(Default::default).configure(rules);
        } else {
            self.inbox = None;
        }
    }

    pub fn observe(&mut self, at: f64, msg: &twitch::LiveChatEvent) {
        if let Some(inbox) = &mut self.inbox {
            let reaction = score::is_reaction(&msg.text, &self.emotes);
            inbox.push(at, &msg.author, &msg.text, msg.moderator, reaction, true);
        }
    }

    pub fn take(&mut self, at: f64) -> (Vec<(f64, bool)>, Vec<live::marks::Vote>) {
        self.inbox.as_mut().map(|inbox| inbox.take(at)).unwrap_or_default()
    }
}

fn add_chat(
    rest: &mut serde_json::Map<String, serde_json::Value>,
    info: &UserInfo,
    start: f64,
    duration: f64,
    mut lines: Vec<ChatLine>,
) {
    let ms = (start * 1000.).round();
    if ms > 0. && ms < i64::MAX as f64 {
        rest.insert("chat_start_ms".into(), (ms as i64).into());
    }
    // UserInfo.id is the video ID on YouTube and the 7TV user key on Kick.
    if !info.login.is_empty()
        && !crate::youtube_live::is(&info.login)
        && !crate::kick::is(&info.login)
        && info.id.bytes().all(|b| b.is_ascii_digit())
        && info.id.parse::<u64>().is_ok_and(|id| id > 0)
    {
        rest.insert("chat_channel_id".into(), info.id.clone().into());
    }
    // The encoder can finish a fraction of a second before the requested end.
    lines.retain(|line| line.at >= 0. && line.at < duration);
    if !lines.is_empty() && let Ok(value) = serde_json::to_value(lines) {
        rest.insert("chat_lines".into(), value);
    }
}

pub(super) struct LocalMoment {
    pub event: f64,
    pub viewers: u32,
    pub word: Option<String>,
    pub sc: i32,
    pub why: String,
    pub signal: String,
    pub speech: Option<String>,
}

impl LocalMoment {
    pub fn write(
        self,
        e: &Engine,
        cfg: &store::Config,
        info: &UserInfo,
        tmp: &Path,
        window: live::Window,
        broadcast_start: Option<u64>,
    ) -> Result<(String, f64), String> {
        let Self {
            event,
            viewers,
            word,
            sc,
            why,
            signal,
            speech,
        } = self;
        let manual = signal == "manual_replay";
        let login = &info.login;
        let yt = crate::youtube_live::is(login);
        let when = chrono::DateTime::from_timestamp(event as i64, 0)
            .map(|d| d.with_timezone(&chrono::Local))
            .unwrap_or_else(chrono::Local::now);
        let tag = format!(
            "{}_{sc}_{:08x}",
            when.format("%Y%m%d_%H%M%S"),
            rand::random::<u32>()
        );
        let base = Engine::output_base(cfg, "Записи", login, &tag);
        let mut horiz = PathBuf::from(format!("{}.mp4", base.display()));
        if cfg.format == "vertical" {
            let keep = base.parent().unwrap_or(Path::new(".")).join("исходники");
            std::fs::create_dir_all(&keep).map_err(|e| e.to_string())?;
            horiz = keep.join(horiz.file_name().unwrap_or_default());
        }
        let vert = PathBuf::from(format!("{}_9x16.mp4", base.display()));
        let vertical = matches!(cfg.format.as_str(), "vertical" | "both");
        let mut gpu = cfg.gpu_encode;
        ff::slice_exact(
            &tmp.to_string_lossy(),
            (window.seek, window.len),
            &horiz,
            vertical.then_some((&vert, cfg.vertical_mode.as_str())),
            &mut gpu,
            &e.shutdown,
            |_| {},
        )?;
        let src = horiz.to_string_lossy().into_owned();
        let dur = ff::video_duration_stoppable(&src, &e.shutdown);
        let invalid = |len: f64| len <= 0. || (manual && (len - window.len).abs() > 0.25);
        if invalid(dur)
            || (vertical
                && invalid(ff::video_duration_stoppable(
                    &vert.to_string_lossy(),
                    &e.shutdown,
                )))
        {
            let _ = std::fs::remove_file(horiz);
            let _ = std::fs::remove_file(vert);
            if manual && dur > 0. {
                return Err(crate::t(
                    "Видео записалось не полностью. Выбери другой отрезок эфира.",
                )
                .into());
            }
            return Err(crate::t("нет кадров в сохранённом фрагменте").into());
        }
        let mut files = Vec::new();
        if vertical {
            files.push(vert.to_string_lossy().into_owned());
        }
        if cfg.format != "vertical" {
            files.push(src.clone());
        }
        let desc = extra::describe(
            login,
            &info.name,
            &info.game,
            speech.as_deref().unwrap_or(""),
            &tag,
        );
        let mut rest = serde_json::Map::new();
        add_chat(&mut rest, info, window.start, dur.min(window.len), window.chat_lines);
        rest.insert(
            "moment_clock".into(),
            when.format("%H:%M:%S").to_string().into(),
        );
        if manual {
            rest.insert("manual_replay".into(), true.into());
        }
        rest.insert("moment_trigger".into(), signal.into());
        if viewers > 0 {
            rest.insert("viewer_mark".into(), true.into());
            rest.insert(
                "viewer_mark_id".into(),
                live::marks::Mark::key(login, event as u64).into(),
            );
            rest.insert("viewer_votes".into(), viewers.into());
        }
        if let Some(word) = word {
            rest.insert("voice_command".into(), word.into());
        }
        if speech.is_some() {
            rest.insert("speech_fast".into(), true.into());
        }
        let mut url = String::new();
        if yt {
            url = crate::youtube_live::channel_url(&format!("yt:{}", info.id));
        }
        if let Some(zero) =
            broadcast_start.filter(|&s| s > 0 && (s as f64) <= window.start && (s as f64) <= event)
        {
            rest.insert("broadcast_start".into(), zero.into());
            rest.insert("source_offset".into(), (window.start - zero as f64).into());
            rest.insert("source_length".into(), dur.into());
            rest.insert("moment_offset".into(), (event as u64 - zero).into());
        }
        let title = speech.unwrap_or_else(|| {
            let topic = info.title.trim();
            let title = if manual && topic.is_empty() {
                &info.name
            } else {
                topic
            };
            format!(
                "{} · {}",
                title.chars().take(60).collect::<String>(),
                when.format(if manual { "%H:%M:%S" } else { "%H:%M" })
            )
        });
        let id = format!("{:016x}", rand::random::<u64>());
        e.add_owned_clip(Clip {
            id: id.clone(),
            files,
            src,
            desc,
            login: login.clone(),
            source: "Эфир".into(),
            title,
            rest,
            duration: dur,
            score: sc,
            why,
            url,
            ..Default::default()
        })?;
        // Votes can arrive while this clip is being rendered.
        if viewers > 0
            && let Some(mark) = live::marks::Mark::latest(login, event as u64)
        {
            live::marks::update_clip(e, &mark);
        }
        if !manual {
            e.log(crate::tf!(
                "{login}: момент сохранён, {dur:.1} с · {sc} баллов"
            ));
        }
        Ok((id, dur))
    }
}

impl Engine {
    pub(crate) fn view_channel(&self, login: Option<&str>) {
        if login.is_some_and(crate::channel_filter::blocked) { return; }
        if self.replay.select(login) && !self.shutdown.load(Ordering::Acquire) {
            #[cfg(debug_assertions)]
            if std::env::var_os("FC_TEST").is_some() {
                return;
            }
            self.sync_watchers();
        }
    }

    pub(crate) fn save_replay(&self, selection: Selection, player: bool) -> Result<(), String> {
        let cfg = self.cfg();
        let files = self
            .files
            .processing()
            .ok_or_else(|| crate::t("Хранилище занято. Попробуй ещё раз.").to_owned())?;
        let mut jobs = self.finishing.lock().unwrap();
        if self.shutdown.load(Ordering::Acquire) {
            return Err(crate::t("Программа закрывается.").into());
        }
        let guard = self
            .replay
            .begin_save(&selection.buffer.info.login, player)
            .ok_or_else(|| crate::t("Предыдущий клип ещё сохраняется.").to_owned())?;
        let e = self.clone();
        jobs.retain(|job| !job.is_finished());
        let job = std::thread::Builder::new()
            .name("live-replay-save".to_owned())
            .spawn(move || {
                let _guard = guard;
                let _files = files;
                let login = selection.buffer.info.login.clone();
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let work = selection.pin()?;
                    let tmp = selection.window.materialize(&work, &e.shutdown)?;
                    let moment = LocalMoment {
                        event: selection.window.start + selection.window.len,
                        viewers: 0,
                        word: None,
                        sc: 0,
                        why: String::new(),
                        signal: "manual_replay".into(),
                        speech: None,
                    };
                    moment.write(
                        &e,
                        &cfg,
                        &selection.buffer.info,
                        &tmp,
                        selection.window,
                        selection.buffer.start,
                    )
                }))
                .unwrap_or_else(|_| Err(crate::t("Не удалось подготовить повтор.").into()));
                match result {
                    Ok((id, duration)) => {
                        let time = format!("{duration:.1}");
                        let seconds = time.strip_suffix(".0").unwrap_or(&time);
                        let message = crate::tf!("{login} · Клип сохранён · {seconds} с");
                        e.log(&message);
                        e.emit(Event::ReplaySaved { id, message });
                    }
                    Err(reason) => {
                        let message = crate::tf!("{login} · Не удалось сохранить клип. {reason}");
                        e.log(&message);
                        e.emit(Event::Notice(Notice::Error(message)));
                    }
                }
            })
            .map_err(|why| crate::tf!("Не удалось начать сохранение. {why}"))?;
        jobs.push(job);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn replay_chat_never_replays_votes_when_starting_detection() {
        let mut feed = ChatFeed::default();
        let rules = live::marks::Rules { enabled: true, minimum: 2, ..Default::default() };
        let mut msg = twitch::LiveChatEvent {
            author: "41".into(), name: "Guest".into(), text: "!clip".into(), ..Default::default()
        };
        feed.configure(false, &rules);
        feed.observe(100., &msg);
        feed.configure(true, &rules);
        msg.author = "42".into();
        feed.observe(101., &msg);
        assert_eq!(feed.take(101.), (vec![], vec![]));
        msg.author = "41".into();
        feed.observe(102., &msg);
        assert_eq!(feed.take(102.).1[0].viewers, 2);
        msg.text = "hello".into();
        feed.observe(103., &msg);
        feed.configure(false, &rules);
        assert_eq!(feed.take(104.), (vec![], vec![]));
    }

    #[test]
    fn saved_chat_uses_measured_duration_and_only_a_twitch_channel_id() {
        let mut info = UserInfo { login: "studio".into(), id: "12345".into(), ..Default::default() };
        let mut rest = serde_json::Map::new();
        let lines = [0., 1.5, 1.75, 2.].into_iter()
            .map(|at| ChatLine::new(at, "Alex", "hello", Some([12, 34, 56])).unwrap()).collect();
        add_chat(&mut rest, &info, 1_700_000_000.123, 1.75, lines);
        assert_eq!(rest["chat_channel_id"], "12345");
        assert_eq!(rest["chat_start_ms"].as_i64(), Some(1_700_000_000_123));
        let saved = crate::chat_lines::local(&Clip { duration: 1.75, rest, ..Default::default() });
        assert_eq!(saved.len(), 2);
        assert_eq!((saved[1].at, saved[1].color), (1.5, Some([12, 34, 56])));
        for (login, id) in [("yt:video", "123"), ("studio@kick", "123"), ("studio", "0"), ("studio", "bad")] {
            info.login = login.into();
            info.id = id.into();
            let mut rest = serde_json::Map::new();
            add_chat(&mut rest, &info, 1000., 2., vec![]);
            assert!(!rest.contains_key("chat_channel_id") && !rest.contains_key("chat_lines"));
            assert_eq!(rest["chat_start_ms"].as_i64(), Some(1_000_000));
        }
    }

    fn isolated() -> PathBuf {
        let path = PathBuf::from(
            std::env::var_os("FC_PROFILE_DIR").expect("isolated temporary FC_PROFILE_DIR"),
        );
        assert_eq!(store::app_dir(), path);
        assert!(!path.join("obs-connection.dat").exists());
        path
    }

    fn media(dir: &Path) -> Vec<live::Segment> {
        // The entire picture is a clock: add three luma units every second.
        let mut args = [
            "-f",
            "lavfi",
            "-i",
            "nullsrc=s=160x90:r=30:duration=72,geq=lum='16+3*floor(T)':cb=128:cr=128",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=stereo",
            "-t",
            "72",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-g",
            "120",
            "-bf",
            "0",
            "-c:a",
            "aac",
        ]
        .map(String::from)
        .to_vec();
        args.extend_from_slice(&segment_args(dir)[2..]);
        let result = ff::run(&args);
        assert!(ff::ok(&result), "{}", ff::err_text(&result));
        let mut segs = live::Segments::default();
        let parts = segs.update(dir, 10072., true);
        assert_eq!(parts.len(), 18);
        parts
    }

    fn assert_clock(file: &str, position: f64, expected: f64) {
        let out = ff::run(&[
            "-ss",
            &format!("{position:.6}"),
            "-i",
            file,
            "-an",
            "-frames:v",
            "1",
            "-vf",
            "scale=2:2",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "gray",
            "-",
        ]);
        assert!(
            ff::ok(&out) && out.stdout.len() == 4,
            "{}",
            ff::err_text(&out)
        );
        let at = out.stdout[0] as f64 * 219. / 255. / 3.;
        assert!(
            (at - expected.floor()).abs() < 0.65,
            "frame time {at:.2}, expected {expected:.2}"
        );
    }

    #[test]
    #[ignore = "Isolated FFmpeg: real TS segments, retained cut, manual library save and timecode"]
    fn manual_replay_exact_local_mp4() {
        let profile = isolated();
        assert!(!profile.join("clips.json").exists());
        let dir = live::SessionDir::new("manual").unwrap();
        let parts = media(&dir.0);
        let info = UserInfo {
            login: "fixture".into(),
            id: "000".into(),
            name: "Replay".into(),
            title: "Local clock".into(),
            ..Default::default()
        };
        let cfg = store::Config {
            out_dir: profile.join("out").to_string_lossy().into(),
            format: "horizontal".into(),
            speech_title: false,
            gpu_encode: false,
            twitch_clips: true,
            streamers: vec![Streamer {
                login: info.login.clone(),
                watch: false,
                ..Default::default()
            }],
            ..Default::default()
        };
        let shared = Arc::new(Mutex::new(store::Store { cfg, clips: vec![] }));
        let (tx, rx) = crossbeam_channel::unbounded();
        let e = Engine::new(shared.clone(), tx);
        assert!(!e.auto_clips_enabled(&info.login));
        let session = e.replay.attach(&info, Some(9900), dir.clone());
        let b = session.0.clone();
        b.update(&parts, 10000.);
        b.push_chat(10009.5, &twitch::LiveChatEvent {
            name: "Guest".into(), text: "hello".into(), ..Default::default()
        });
        let shown = b.span().unwrap();
        let cut = b.select(67.5, 60, shown).unwrap();
        let older = b.select(12.5, 30, shown).unwrap();
        let edge = b.select(shown.to, 30, shown).unwrap();
        let portrait = b.select(2.5, 30, shown).unwrap();
        let both = b.select(3.5, 30, shown).unwrap();
        drop(session);
        for p in &parts {
            b.retire(p.index);
        }
        drop(b);
        for (i, (selection, start, len, format)) in [
            (cut, 7.5, 60., "horizontal"),
            (older, 0., 12.5, "horizontal"),
            (edge, shown.to - 30., 30., "horizontal"),
            (portrait, 0., 2.5, "vertical"),
            (both, 0., 3.5, "both"),
        ]
        .into_iter()
        .enumerate()
        {
            shared.lock().unwrap().cfg.format = format.into();
            e.save_replay(selection, i < 2).unwrap();
            let jobs = std::mem::take(&mut *e.finishing.lock().unwrap());
            assert_eq!(jobs.len(), 1);
            for job in jobs {
                job.join().unwrap();
            }
            assert!(!e.replay.saving());
            let saved = rx
                .try_iter()
                .find_map(|event| match event {
                    Event::ReplaySaved { id, message } => {
                        let time = format!("{len:.1}");
                        assert!(message.contains(time.strip_suffix(".0").unwrap_or(&time)), "{message}");
                        Some(id)
                    },
                    Event::Notice(Notice::Error(err)) => panic!("{err}"),
                    _ => None,
                })
                .expect("visible save confirmation");
            let all = shared.lock().unwrap().clips.clone();
            assert_eq!(all.len(), i + 1);
            let clip = all.iter().find(|c| c.id == saved).unwrap();
            assert!(clip.intact_outputs() && clip.url.is_empty());
            assert_eq!(clip.login, info.login);
            assert_eq!(clip.rest["manual_replay"], true);
            let messages = crate::chat_lines::local(clip);
            if i < 2 {
                assert_eq!(messages.len(), 1);
                assert_eq!(messages[0].at, 9.5 - start);
            } else {
                assert!(messages.is_empty());
            }
            assert!(
                clip.title
                    .ends_with(clip.rest["moment_clock"].as_str().unwrap())
            );
            assert!((clip.rest["source_offset"].as_f64().unwrap() - (100. + start)).abs() < 0.001);
            assert_eq!(clip.files.len(), if format == "both" { 2 } else { 1 });
            assert_eq!(clip.files.contains(&clip.src), format != "vertical");
            if format != "horizontal" {
                let (duration, (w, h), sound) = ff::probe(&clip.files[0]);
                assert!(w < h && sound && (duration - len).abs() < 0.15);
            }
            assert_eq!(clip.moment_trigger(), Some(crate::t("Сохранено вручную")));
            let mut older = clip.clone();
            older.rest.insert("moment_trigger".into(), "Custom".into());
            assert_eq!(older.moment_trigger(), clip.moment_trigger());
            let (_, size, audio) = ff::probe(&clip.src);
            assert_eq!(size, (160, 90));
            assert!(
                audio && (clip.duration - len).abs() < 0.12,
                "actual {}s expected {len}s",
                clip.duration
            );
            assert_clock(&clip.src, 0.3, start + 0.3);
            assert_clock(&clip.src, len - 0.3, start + len - 0.3);
            let saved = store::read_json::<Vec<Clip>>(&profile.join("clips.json")).unwrap();
            assert_eq!(all, saved);
        }
        assert!(!e.live_work());
    }

    #[test]
    #[ignore = "Isolated FFmpeg: delayed AAC and a missing second, no playback device"]
    fn audio_starts_on_video_time_and_keeps_gaps() {
        let _profile = isolated();
        let dir = live::SessionDir::new("live-audio").unwrap();
        let clip = live::segment(&dir.0, 0);
        let output = ff::run(&[
            "-f",
            "lavfi",
            "-i",
            "color=blue:s=320x180:r=30:duration=8",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=250:sample_rate=48000:duration=8",
            "-af",
            "aselect='between(t,1,3)+gte(t,4)'",
            "-t",
            "8",
            "-c:v",
            "libx264",
            "-g",
            "120",
            "-bf",
            "0",
            "-preset",
            "ultrafast",
            "-c:a",
            "aac",
            "-f",
            "mpegts",
            &clip.to_string_lossy(),
        ]);
        assert!(ff::ok(&output), "{}", ff::err_text(&output));
        let hub = live::replay::Hub::default();
        let session = hub.attach(&UserInfo::default(), None, dir);
        session.0.update(
            &[live::Segment {
                index: 0,
                start: 0.,
                end: 8.,
            }],
            0.,
        );
        session.finish();
        const RATE: u32 = 16000;
        for at in [0., 1.5, 2.7] {
            let child = session.0.feed(at).unwrap().spawn_audio(RATE).unwrap();
            let pcm = child.wait_with_output().unwrap();
            assert!(pcm.status.success());
            let count = pcm.stdout.len() / 8;
            assert!((count as f64 / f64::from(RATE) + at - 8.).abs() < 0.05);
            for (second, loud) in [
                (0.5, false),
                (1.6, true),
                (2.8, true),
                (3.5, false),
                (4.2, true),
                (7.7, true),
            ] {
                if second < at {
                    continue;
                }
                let i = ((second - at) * f64::from(RATE)) as usize;
                let peak = pcm.stdout[i * 8..(i + 400) * 8]
                    .chunks_exact(4)
                    .map(|p| f32::from_le_bytes(p.try_into().unwrap()).abs())
                    .fold(0., f32::max);
                assert_eq!(peak > 0.01, loud, "seek={at} t={second} peak={peak}");
            }
        }
    }

    #[test]
    #[ignore = "Isolated FFmpeg: real-time recorder, viewer without auto clips, local save"]
    fn viewing_only_captures_once_and_stops_cleanly() {
        let profile = isolated();
        assert!(!profile.join("clips.json").exists());
        let info = UserInfo {
            login: "local_replay".into(),
            name: "Local replay".into(),
            live: true,
            ..Default::default()
        };
        let cfg = store::Config {
            out_dir: profile.join("out").to_string_lossy().into(),
            format: "horizontal".into(),
            speech_title: false,
            gpu_encode: false,
            twitch_clips: true,
            streamers: vec![Streamer {
                login: info.login.clone(),
                watch: false,
                ..Default::default()
            }],
            ..Default::default()
        };
        let shared = Arc::new(Mutex::new(store::Store { cfg, clips: vec![] }));
        let (tx, _rx) = crossbeam_channel::unbounded();
        let e = Engine::new(shared.clone(), tx);
        assert!(e.replay.select(Some(&info.login)));
        let dir = live::SessionDir::new("realtime").unwrap();
        let path = dir.0.clone();
        let mut args = [
            "-re",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=320x180:r=30:duration=15",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=48000:cl=stereo",
            "-t",
            "15",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-tune",
            "zerolatency",
            "-g",
            "120",
            "-bf",
            "0",
            "-c:a",
            "aac",
        ]
        .map(String::from)
        .to_vec();
        args.extend_from_slice(&segment_args(&path)[2..]);
        let input = RecordingInput {
            dir,
            stream: None,
            broadcast_start: None,
            args,
        };
        let stopped = Arc::new(AtomicBool::new(false));
        let flag = stopped.clone();
        let eng = e.clone();
        let who = info.clone();
        let recorder = std::thread::spawn(move || {
            record_stream(&eng, &who, &flag, false, input, |_| {
                let (tx, rx) = crossbeam_channel::bounded(1);
                tx.send(Ok(None)).unwrap();
                rx
            })
            .unwrap()
        });
        let start = Instant::now();
        let (b, s) = loop {
            if let Some(buffer) = e.replay.get(&info.login)
                && let Some(s) = buffer.span()
            {
                break (buffer, s);
            }
            assert!(
                start.elapsed() < Duration::from_secs(12) && !recorder.is_finished(),
                "no closed segment"
            );
            std::thread::sleep(Duration::from_millis(40));
        };
        assert_eq!(e.recs.lock().unwrap().len(), 1);
        assert!(e.live_work());
        let mut p = crate::player::Player::default();
        p.play_live(b.feed(s.to - 1.2).unwrap(), (320, 180), false, false);
        let mut first = None;
        while start.elapsed() < Duration::from_secs(14) {
            if let Some(frame) = p.poll() {
                first.get_or_insert(frame.pos);
                if frame.pos > s.to + 0.2 {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(12));
        }
        let edge = b.span().unwrap();
        assert!(
            first.is_some_and(|at| at < s.to) && p.pos > s.to + 0.2 && !edge.finished,
            "playhead={} span={edge:?}",
            p.pos
        );
        assert!(shared.lock().unwrap().clips.is_empty());
        let selection = b.select(edge.to, 30, edge).unwrap();
        p.stop();
        assert!(e.replay.select(None));
        stopped.store(true, Ordering::Release);
        assert!(matches!(recorder.join().unwrap(), End::Stopped));
        assert!(b.span().unwrap().finished);
        assert!(e.recs.lock().unwrap().is_empty());
        drop(b);
        e.save_replay(selection, false).unwrap();
        for job in std::mem::take(&mut *e.finishing.lock().unwrap()) {
            job.join().unwrap();
        }
        let state = shared.lock().unwrap();
        assert_eq!(state.clips.len(), 1);
        assert!(
            state.clips[0].intact_outputs()
                && (state.clips[0].duration - edge.length()).abs() < 0.12
        );
        assert!(!state.cfg.streamers[0].watch);
        assert!(!e.live_work() && e.replay.selected().is_none());
        drop(state);
        let end = Instant::now();
        while path.exists() && end.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(40));
        }
        assert!(
            !path.exists(),
            "recorder kept temporary files after closing"
        );
    }

    #[test]
    #[ignore = "Isolated FFmpeg: play across segment change, paused seek and stop"]
    fn playback_reads_the_requested_clock() {
        let _profile = isolated();
        let dir = live::SessionDir::new("read").unwrap();
        let parts = media(&dir.0);
        let hub = live::replay::Hub::default();
        let session = hub.attach(&UserInfo::default(), None, dir);
        let b = &session.0;
        b.update(&parts[..5], 10000.);
        let mut player = crate::player::Player::default();
        for (at, still) in [
            (7.6, true),
            (12.7, true),
            (parts[2].end - 0.001, true),
            (b.span().unwrap().last_frame(), true),
            (19.8, false),
        ] {
            player.play_live(b.feed(at).unwrap(), (160, 90), still, false);
            if !still {
                b.update(&parts[5..7], 10000.);
            }
            let start = Instant::now();
            let mut first = true;
            loop {
                if let Some(frame) = player.poll() {
                    let clock = frame.rgb[0] as f64 * 219. / 255. / 3.;
                    if first {
                        assert!((frame.pos - at).abs() < 0.05);
                        assert!(
                            (clock - (at - 0.04).floor()).abs() < 0.7,
                            "at {at}, decoded {clock}"
                        );
                        first = false;
                    }
                    if still || frame.pos > 20.3 {
                        assert!((clock - (frame.pos - 0.04).floor()).abs() < 0.7);
                        break;
                    }
                }
                assert!(
                    start.elapsed() < Duration::from_secs(8) && !player.ended,
                    "stalled at {at}, {:?}",
                    player.play_error
                );
                std::thread::sleep(Duration::from_millis(6));
            }
        }
        player.stop();
        assert!(!player.playing && !player.pending_frame());
    }
}
