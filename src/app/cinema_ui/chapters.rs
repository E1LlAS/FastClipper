use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Cue {
    pub start: f64,
    pub end: f64,
}

pub(super) fn detect(path: &std::path::Path, stop: &AtomicBool) -> Vec<Cue> {
    use std::process::{Command, Stdio};
    const LIMIT: u64 = 1024 * 1024;
    if !path.is_file() || stop.load(Ordering::Acquire) { return Vec::new(); }
    let Some(exe)=crate::ff::ffprobe() else { return Vec::new(); };
    let mut cmd=Command::new(exe);
    crate::ff::hide(&mut cmd);
    let Ok(mut child)=crate::ff::spawn_owned(cmd.args(["-v","error","-protocol_whitelist","file",
        "-show_entries","format=duration,start_time:chapter=start_time,end_time:chapter_tags=title",
        "-of","json","-i"]).arg(path).stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::piped()))
        else { return Vec::new(); };
    let Some(stdout)=child.stdout.take() else {
        let _=child.kill();
        let _=child.wait();
        return Vec::new();
    };
    let reader=std::thread::spawn(move || {
        let mut bytes=Vec::new();
        stdout.take(LIMIT+1).read_to_end(&mut bytes).ok()?;
        (bytes.len() as u64<=LIMIT).then_some(bytes)
    });
    let started=Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() && !stop.load(Ordering::Acquire) => {
                return reader.join().ok().flatten().map_or_else(Vec::new,|bytes|parse(&bytes));
            }
            Ok(None) if started.elapsed()<Duration::from_secs(8) && !stop.load(Ordering::Acquire) => {
                std::thread::sleep(Duration::from_millis(30));
            }
            _ => {
                let _=child.kill();
                let _=child.wait();
                let _=reader.join();
                return Vec::new();
            }
        }
    }
}

fn parse(data: &[u8]) -> Vec<Cue> {
    #[derive(serde::Deserialize)]
    struct Probe { format: Format, chapters: Vec<Chapter> }
    #[derive(serde::Deserialize)]
    struct Format { duration: String, start_time: String }
    #[derive(serde::Deserialize)]
    struct Chapter { start_time: String, end_time: String, tags: Option<Tags> }
    #[derive(serde::Deserialize)]
    struct Tags { title: Option<String> }

    let Ok(data)=serde_json::from_slice::<Probe>(data) else { return Vec::new(); };
    let Ok(duration)=data.format.duration.parse::<f64>() else { return Vec::new(); };
    let Ok(offset)=data.format.start_time.parse::<f64>() else { return Vec::new(); };
    if !duration.is_finite() || duration<=0.0 || !offset.is_finite() || offset.abs()>0.010
        || data.chapters.len()>512 {
        return Vec::new();
    }
    let parsed=data.chapters.into_iter().map(|c| {
        let start=c.start_time.parse::<f64>().ok()?;
        let end=c.end_time.parse::<f64>().ok()?;
        if !start.is_finite() || !end.is_finite() || start<0. || end<=start || end>duration+0.010 { return None; }
        Some((Cue { start, end: end.min(duration) },c.tags.and_then(|t|t.title).unwrap_or_default()))
    }).collect::<Option<Vec<_>>>();
    let Some(parsed)=parsed else { return Vec::new(); };
    let mut out=parsed.iter().enumerate().filter_map(|(i,(cue,title))| {
        if cue.end-cue.start>180. || parsed.iter().enumerate()
            .any(|(j,(other,_))| j!=i && cue.start<other.end && other.start<cue.end) {
            return None;
        }
        let name=title.trim().to_lowercase();
        let intro=matches!(name.as_str(),
            "intro" | "opening credits" | "заставка" | "опенинг" | "начальные титры" | "вступительные титры");
        let outro=matches!(name.as_str(),
            "outro" | "end credits" | "ending credits" | "closing credits" | "финальные титры" | "конечные титры" | "эндинг");
        let early=cue.start<=(duration*0.20).min(180.) && cue.end<=(duration*0.45).min(360.);
        let late=cue.start>=duration-(duration*0.40).min(360.) && cue.end>=duration-(duration*0.20).min(240.);
        ((intro && early) || (outro && late)).then_some(*cue)
    }).collect::<Vec<_>>();
    out.sort_by(|a,b|a.start.total_cmp(&b.start));
    out
}

pub(super) fn jump(cues: &[Cue], pos: f64, start: f64, end: f64) -> Option<f64> {
    if !pos.is_finite() || pos < start || pos >= end {
        return None;
    }
    let mut next = pos;
    for cue in cues {
        if next >= cue.start && next < cue.end {
            next = cue.end.min(end);
        }
    }
    (next > pos).then_some(next)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_explicit_safe_intro_and_outro_are_used() {
        let fixture=br#"{"format":{"duration":"640","start_time":"0"},
        "chapters":[
          {"start_time":"32","end_time":"72","tags":{"title":"Intro"}},
          {"start_time":"72","end_time":"210","tags":{"title":"Film intro conversation"}},
          {"start_time":"210","end_time":"250","tags":{"title":"Ending"}},
          {"start_time":"250","end_time":"537","tags":{"title":"Intro"}},
          {"start_time":"537","end_time":"560","tags":{"title":"Intro"}},
          {"start_time":"560","end_time":"607","tags":{"title":"Ending credits"}},
          {"start_time":"607","end_time":"640","tags":{"title":"After credits scene"}}
        ]}"#;
        let cues=parse(fixture);
        assert_eq!(cues,[Cue { start:32.,end:72. },Cue { start:560.,end:607. }]);
        assert_eq!(jump(&cues,35.,0.,640.), Some(72.));
        assert_eq!(jump(&cues,585.,0.,640.), Some(607.));
        assert_eq!(jump(&cues,607.,0.,640.), None);
        assert_eq!(jump(&cues,585.,0.,600.), Some(600.));
        assert!(parse(&String::from_utf8_lossy(fixture).replace(r#""72","end_time":"210""#, r#""63","end_time":"210""#).into_bytes())
            .iter().all(|c| c.start>72.));
        assert!(parse(&String::from_utf8_lossy(fixture).replace(r#""start_time":"0""#, r#""start_time":"40""#).into_bytes()).is_empty());
        assert!(parse(br#"{"format":{"duration":"120","start_time":"0"},"chapters":[{"start_time":"0","end_time":"120","tags":{"title":"Intro"}}]}"#).is_empty());
    }
    #[test]
    fn reads_named_chapters_from_actual_local_mp4() {
        let Some(probe)=crate::ff::ffprobe() else { return; };
        assert!(probe.is_file());
        let d=crate::live::SessionDir::new("safe-chapters").unwrap();
        let source=d.0.join("chapters.txt");
        let output=d.0.join("film.mp4");
        std::fs::write(&source,b";FFMETADATA1
[CHAPTER]
TIMEBASE=1/1
START=0
END=8
title=Intro
[CHAPTER]
TIMEBASE=1/1
START=8
END=40
title=Story
[CHAPTER]
TIMEBASE=1/1
START=40
END=50
title=Ending
[CHAPTER]
TIMEBASE=1/1
START=50
END=98
title=More story
[CHAPTER]
TIMEBASE=1/1
START=98
END=110
title=Ending credits
[CHAPTER]
TIMEBASE=1/1
START=110
END=120
title=After credits scene
").unwrap();
        let r=crate::ff::run(&["-f","lavfi","-i","color=s=80x80:r=1:d=120","-f","ffmetadata","-i",
            &source.to_string_lossy(),"-map","0:v:0","-map_chapters","1","-c:v","libx264","-preset","ultrafast",&output.to_string_lossy()]);
        assert!(crate::ff::ok(&r),"{}",crate::ff::err_text(&r));
        let stop=AtomicBool::new(false);
        let cues=detect(&output,&stop);
        assert_eq!(cues,[Cue{start:0.,end:8.},Cue{start:98.,end:110.}]);
        assert!(jump(&cues,110.,0.,120.).is_none());
        stop.store(true,Ordering::Release);
        assert!(detect(&output,&stop).is_empty());
    }
}

const WINDOW: usize = 180;
const MIN_MATCH: usize = 24;
const SAMPLE_BYTES: usize = 9 * 8;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Fingerprint(u64, u8);

fn fingerprint(frame: &[u8; SAMPLE_BYTES]) -> Fingerprint {
    let mut bits = 0u64;
    let mut sum = 0u16;
    for row in frame.as_chunks::<9>().0 {
        for p in row.windows(2) {
            bits = bits << 1 | u64::from(p[0] > p[1]);
        }
        sum += row.iter().map(|&px| u16::from(px)).sum::<u16>();
    }
    Fingerprint(bits, (sum / SAMPLE_BYTES as u16) as u8)
}

fn sample(path: &std::path::Path, tail: bool, out: &std::path::Path, stop: &AtomicBool)
    -> Option<(f64, Vec<Fingerprint>)>
{
    if !path.is_file() || stop.load(std::sync::atomic::Ordering::Acquire) {
        return None;
    }
    let input = path.to_str()?;
    // Use the ordinary local metadata probe to obtain the exact tail offset.
    let log = crate::ff::run_stoppable(
        &["-loglevel", "info", "-protocol_whitelist", "file", "-i", input],
        stop, Duration::from_secs(8),
    );
    let log = String::from_utf8_lossy(&log.stderr);
    let stamp = log.lines()
        .find_map(|line| line.trim().strip_prefix("Duration: "))?
        .split(',').next()?;
    let times = stamp.split(':').map(str::parse::<f64>).collect::<Result<Vec<_>, _>>().ok()?;
    let [h, m, s] = times.as_slice() else { return None };
    let duration = h * 3600. + m * 60. + s;
    if !duration.is_finite() || duration < 600. { return None; }
    let start = if tail { (duration - WINDOW as f64).floor() } else { 0. };
    let result = crate::ff::run_stoppable(
        &["-loglevel", "error", "-protocol_whitelist", "file", "-ss", &start.to_string(),
          "-threads", "1", "-i", input, "-an", "-sn", "-t", &WINDOW.to_string(),
          "-vf", "fps=1,scale=9:8:flags=area,format=gray", "-threads", "1", "-f", "rawvideo",
          out.to_str()?], stop, Duration::from_secs(22),
    );
    if !crate::ff::ok(&result) || std::fs::metadata(out).ok()?.len() > (WINDOW * SAMPLE_BYTES) as u64 {
        return None;
    }
    let data = std::fs::read(out).ok()?;
    if data.len() < MIN_MATCH * SAMPLE_BYTES || data.len() % SAMPLE_BYTES != 0 { return None; }
    Some((start, data.as_chunks::<SAMPLE_BYTES>().0.iter().map(fingerprint).collect()))
}

fn repeated(a: &[Fingerprint], b: &[Fingerprint]) -> Option<(usize, usize)> {
    let mut candidates: Vec<(usize, usize)> = Vec::new();
    for shift in -(b.len() as isize)..a.len() as isize {
        let start = shift.max(0) as usize;
        let other = (-shift).max(0) as usize;
        let mut run = 0;
        for i in 0..(a.len()-start).min(b.len()-other) {
            let (x, y) = (a[start+i], b[other+i]);
            if (x.0 ^ y.0).count_ones() <= 5 && x.1.abs_diff(y.1) <= 10 {
                run += 1;
            } else {
                if run >= MIN_MATCH { candidates.push((start+i-run, start+i)); }
                run = 0;
            }
        }
        let end = start + (a.len()-start).min(b.len()-other);
        if run >= MIN_MATCH { candidates.push((end-run, end)); }
    }
    candidates.retain(|&(s,e)| {
        e-s <= 145 && a[s..e].iter().map(|f| f.0).collect::<std::collections::HashSet<_>>().len() >= 12
    });
    let best = *candidates.iter().max_by_key(|&&(s,e)| e-s)?;
    // Reject more than one credible, separate recurring sequence.
    if candidates.iter().any(|&(s,e)| s >= best.1 || e <= best.0) { return None; }
    Some(best)
}

pub(super) fn find_repeats(
    path: &std::path::Path, references: &[std::path::PathBuf], stop: &AtomicBool,
) -> Result<Vec<Cue>, String> {
    let current = path.canonicalize().map_err(|_| crate::t("Локальный файл недоступен."))?;
    let mut peers = Vec::new();
    for reference in references {
        if let Ok(p) = reference.canonicalize()
            && p != current && p.is_file() && !peers.contains(&p)
        {
            peers.push(p);
            if peers.len() == 2 { break; }
        }
    }
    if peers.len() < 2 { return Err(crate::t("Нужны ещё две разные локальные серии этого сезона.").into()); }
    let dir = std::env::temp_dir().join(format!("fc_cinema_{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&dir).map_err(|_| crate::t("Не удалось создать временную папку."))?;
    let raw = dir.join("frames.gray");
    let mut found = Vec::new();
    for tail in [false, true] {
        let Some((start, samples)) = sample(&current, tail, &raw, stop) else { continue; };
        let mut interval = (0, samples.len());
        for peer in &peers {
            let Some((_, other)) = sample(peer, tail, &raw, stop) else { interval = (0,0); break; };
            let Some((begin,end)) = repeated(&samples, &other) else { interval = (0,0); break; };
            interval.0 = interval.0.max(begin);
            interval.1 = interval.1.min(end);
        }
        if interval.1 >= interval.0 + MIN_MATCH {
            // The one-second sample grid estimates boundaries. Keep a second
            // of material at both ends, and require explicit user approval.
            found.push(Cue { start: start + interval.0 as f64 + 1., end: start + interval.1 as f64 - 1. });
        }
    }
    let _ = std::fs::remove_file(raw);
    let _ = std::fs::remove_dir(dir);
    if found.is_empty() { Err(crate::t("Уверенных повторов не найдено. Просмотр не изменён.").into()) } else { Ok(found) }
}

#[test]
fn matching_needs_variety_and_rejects_multiple_intervals() {
    let block = |base: u64| (0..35).map(move |i: u64| Fingerprint((base+i).wrapping_mul(0x9e3779b97f4a7c15), 100)).collect::<Vec<_>>();
    let a = block(0);
    let mut b = block(90).into_iter().take(7).collect::<Vec<_>>();
    b.extend_from_slice(&a);
    assert_eq!(repeated(&a, &b), Some((0,35)));
    assert_eq!(repeated(&[Fingerprint(0,0); 80], &[Fingerprint(0,0); 80]), None);
    let mut a2 = a.clone();
    a2.extend(block(400));
    a2.extend(block(60));
    b.extend(block(800));
    b.extend(block(60));
    assert_eq!(repeated(&a2,&b), None);
}
