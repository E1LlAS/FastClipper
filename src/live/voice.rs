//! Из звука уже записанных сегментов. Одна задача на канал, без очереди файлов.
use super::{Segments, SessionDir, Window, commands};
use crate::{ff, subs};
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

type Hits = Vec<(f64, String)>;
const STEP: f64 = 7.5;
const OVERLAP: f64 = 3.0;
const MAX_BATCH: f64 = 24.0;

struct Task {
    cancel: Arc<AtomicBool>,
    started: Arc<OnceLock<Instant>>,
    until: f64,
    handle: JoinHandle<Result<Hits, String>>,
}

#[derive(Default)]
pub struct Scanner {
    // Координаты файла. Не привязываем распознавание к часам окончания работы модели.
    accurate: bool,
    cursor: f64,
    from: f64,
    retry: Option<Instant>,
    job: Option<Task>,
}
impl Drop for Scanner {
    fn drop(&mut self) {
        if let Some(task) = self.job.take() {
            task.cancel.store(true, Ordering::Release)
        }
    }
}

// В конце окна Whisper иногда дописывает отдельное «клип» во время тишины.
// Два интервала по 20 мс отсекают одиночный щелчок. Допуск по времени
// оставляет место для неточной разметки начала короткой команды.
fn audible(levels: &[f64]) -> bool {
    levels.windows(2).any(|pair| pair[0] > -72.0 && pair[1] > -72.0)
}

fn audible_near(levels: &[f64], offset: f64) -> bool {
    let lo = ((offset - 0.30) * 50.0).floor() as usize;
    let hi = (((offset + 0.55) * 50.0).ceil() as usize).min(levels.len());
    levels.get(lo..hi).is_some_and(audible)
}

fn recognize(
    dir: &SessionDir,
    win: Window,
    start: f64,
    accurate: bool,
    stop: &AtomicBool,
    started: &OnceLock<Instant>,
    report: impl Fn(String),
) -> Result<Hits, String> {
    let list = dir.0.join("parts.ffconcat");
    let wav = dir.0.join("stream.wav");
    let args = [
        "-f",
        "concat",
        "-safe",
        "1",
        "-i",
        &list.to_string_lossy(),
        "-map",
        "0:a:0",
        "-ss",
        &format!("{:.4}", win.seek),
        "-t",
        &format!("{:.4}", win.len),
        "-vn",
        "-ac",
        "1",
        "-ar",
        "16000",
        "-c:a",
        "pcm_s16le",
        &wav.to_string_lossy(),
    ];
    let r = ff::run_stoppable(&args, stop, Duration::from_secs(22));
    if !ff::ok(&r) {
        return Err(format!(
            "не удалось извлечь звук эфира ({})",
            ff::err_text(&r)
        ));
    }
    let levels = subs::envelope(&wav);
    if levels.is_empty() {
        return Err("в отрезке отсутствуют звуковые данные".into());
    }
    if !audible(&levels) {
        return Ok(Vec::new());
    }
    let words = subs::stream_words(&wav, &levels, start, start + win.len, accurate, stop, || {
        let _ = started.set(Instant::now());
    }, report)?;
    #[cfg(test)]
    if std::env::var_os("FC_TRACE_WORDS").is_some() {
        println!("heard {:.2} {}", start, words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "));
    }
    // Сначала проверяем всю фразу, чтобы не потерять отрицание или «дайте».
    let mut hits = commands::detect(&words);
    hits.retain(|(at, _)| audible_near(&levels, at - start));
    Ok(hits)
}
// На эфире ограничиваем только время самой модели, без очереди и скачивания.
// При завершении у всех оставшихся отрезков один общий бюджет ожидания.
fn timed_out(running: Option<Duration>, draining: Option<Duration>) -> bool {
    if let Some(t) = draining {
        t >= Duration::from_secs(40)
    } else {
        running.is_some_and(|t| t >= Duration::from_secs(120))
    }
}

impl Scanner {
    #[cfg(test)]
    pub(crate) fn drained_through(&self, end: f64) -> bool {
        self.retry.is_none() && self.job.is_none() && self.cursor >= end - 0.04
    }

    pub fn tick(
        &mut self,
        segs: &Segments,
        dir: &Arc<SessionDir>,
        enabled: bool,
        accurate: bool,
        drain: bool,
        stop: &AtomicBool,
        report: impl Fn(String) + Clone + Send + 'static,
    ) -> Hits {
        if self.accurate != accurate {
            self.accurate = accurate;
            self.retry = None;
            if let Some(task) = self.job.take() {
                task.cancel.store(true, Ordering::Release);
            }
        }
        let mut found = Vec::new();
        let drain_started = drain.then(Instant::now);
        let Some((_, last)) = segs.closed.last_key_value() else {
            return found;
        };
        loop {
            if !enabled || stop.load(Ordering::Acquire) {
                if let Some(job) = self.job.take() {
                    job.cancel.store(true, Ordering::Release)
                }
                self.cursor = last.end;
                self.from = last.end;
                self.retry = None;
                return found;
            }
            if let Some(job) = &self.job {
                if !job.handle.is_finished() {
                    if timed_out(job.started.get().map(Instant::elapsed), drain_started.map(|t| t.elapsed())) {
                        job.cancel.store(true, Ordering::Release);
                        self.job = None;
                        self.retry = Some(Instant::now() + Duration::from_secs(10));
                        report(if drain {
                            "Эфир завершён. Не успел распознать последние команды.".into()
                        } else {
                            "Распознавание голоса не успевает за эфиром. Повторю через 10 секунд.".into()
                        });
                        return found;
                    }
                    if !drain {
                        return found;
                    }
                    std::thread::sleep(Duration::from_millis(70));
                    continue;
                }
                let task = self.job.take().unwrap();
                let result = task
                    .handle
                    .join()
                    .unwrap_or_else(|_| Err("сбой распознавания".into()));
                match result {
                    Ok(hits) => {
                        // Повторно разрешаем последнюю секунду на случай оборванного слова.
                        // Первые две секунды перекрытия сохраняют контекст «не клипайте».
                        let first = (self.cursor - 1.).max(self.from);
                        let origin = segs.origin.unwrap_or_default();
                        found.extend(
                            hits.into_iter()
                                .filter(|(at, _)| *at >= first && *at < task.until)
                                .map(|(at, w)| (origin + at, w)),
                        );
                    }
                    Err(why) => {
                        report(format!("Голосовые команды временно недоступны: {why}"));
                        self.retry = Some(Instant::now() + Duration::from_secs(30));
                        return found;
                    }
                }
                self.cursor = task.until;
            }
            if self.retry.is_some_and(|t| Instant::now() < t) {
                return found;
            }
            if last.end - self.cursor < (if drain { 0.04 } else { STEP }) {
                return found;
            }
            let oldest = segs.closed.first_key_value().unwrap().1.start;
            // Запас на максимальное окно до команды и на время обработки.
            let min_cursor = oldest.max(last.end - 86.);
            if self.cursor < min_cursor - 0.1 {
                report("Распознавание отстало. Продолжаю с доступной части эфира.".into());
                self.cursor = min_cursor;
            }
            let start = (self.cursor - OVERLAP).max(self.from).max(oldest);
            let until = (self.cursor + MAX_BATCH).min(last.end);
            let Some(win) = segs.span(start, until) else {
                return found;
            };
            let pinned = match win.pin(&dir.0) {
                Ok(work) => work,
                Err(why) => {
                    self.retry = Some(Instant::now() + Duration::from_secs(10));
                    report(format!("Не удалось подготовить звук: {why}"));
                    return found;
                }
            };
            let cancel = Arc::new(AtomicBool::new(false));
            let (flag, log, keep) = (cancel.clone(), report.clone(), dir.clone());
            let started = Arc::new(OnceLock::new());
            let timer = started.clone();
            let handle = std::thread::spawn(move || {
                let result = recognize(&pinned, win, start, accurate, &flag, &timer, log);
                drop(pinned);
                drop(keep);
                result
            });
            self.job = Some(Task {
                cancel,
                handle,
                started,
                until,
            });
            if !drain {
                return found;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn rejects_silent_repetitions_but_accepts_short_quiet_commands() {
        let mut levels = vec![-100.0; 350];
        assert!(!audible(&levels));
        levels[80..86].fill(-63.0);
        levels[280] = -12.0;
        assert!(audible_near(&levels, 1.55));
        assert!(audible_near(&levels, 1.85));
        assert!(!audible_near(&levels, 5.60));
        assert!(!audible_near(&levels, 12.0));
        levels[0..4].fill(-38.0);
        levels[348..].fill(-50.0);
        assert!(audible_near(&levels, 0.0));
        assert!(audible_near(&levels, 6.99));
    }

    #[test]
    fn download_has_no_live_timeout_but_drain_is_bounded() {
        let old = Duration::from_secs(125);
        assert!(!timed_out(None, None));
        assert!(!timed_out(Some(Duration::ZERO), None));
        assert!(timed_out(Some(old), None));
        assert!(timed_out(None, Some(Duration::from_secs(41))));
        assert!(!timed_out(Some(old), Some(Duration::ZERO)));
    }

    #[test]
    #[ignore = "Uses a local speech fixture, FFmpeg and installed TinyASR"]
    fn real_segmented_voice() {
        let path = std::env::var("FC_VOICE_SAMPLE").expect("FC_VOICE_SAMPLE");
        let expected = std::env::var("FC_VOICE_WORD").unwrap_or("клип".to_owned());
        let target = std::env::var("FC_VOICE_TIME")
            .unwrap()
            .parse::<f64>()
            .unwrap();
        assert!(subs::ready(subs::tiny::NAME));
        let dir = SessionDir::new("voice_test").unwrap();
        let out = ff::run(&[
            "-f",
            "lavfi",
            "-i",
            "testsrc2=s=320x180:r=30:d=14",
            "-i",
            &path,
            "-map",
            "0:v",
            "-map",
            "1:a",
            "-af",
            "adelay=6800:all=1,apad",
            "-t",
            "14",
            "-c:v",
            "libx264",
            "-g",
            "60",
            "-bf",
            "0",
            "-c:a",
            "aac",
            "-f",
            "segment",
            "-segment_time",
            "4",
            "-segment_format",
            "mpegts",
            "-segment_list_type",
            "csv",
            "-segment_list",
            &dir.0.join("segments.csv").to_string_lossy(),
            &dir.0.join("seg_%06d.ts").to_string_lossy(),
        ]);
        assert!(ff::ok(&out), "{}", ff::err_text(&out));
        let full = std::fs::read_to_string(dir.0.join("segments.csv")).unwrap();
        std::fs::write(
            dir.0.join("segments.csv"),
            full.lines().take(2).collect::<Vec<_>>().join("\n"),
        )
        .unwrap();
        let mut closed = Segments::default();
        closed.update(&dir.0, 108., false);
        let mut scanner = Scanner::default();
        let flag = AtomicBool::new(false);
        let mut hits = scanner.tick(&closed, &dir, true, false, false, &flag, |s| println!("{s}"));
        std::fs::write(dir.0.join("segments.csv"), full).unwrap();
        closed.update(&dir.0, 114., true);
        hits.extend(scanner.tick(&closed, &dir, true, false, true, &flag, |s| println!("{s}")));
        println!("Speech: {hits:?}");
        if expected == "<none>" {
            assert!(hits.is_empty());
            assert!(
                scanner.retry.is_none(),
                "speech recognition did not complete"
            );
            assert!(scanner.cursor > 13.9);
            return;
        }
        assert!(
            hits.iter()
                .any(|(t, w)| w == &expected && (*t - 106.8 - target).abs() < 0.65)
        );
        let mut pending = Vec::new();
        let mut last = -99.;
        for (t, w) in hits {
            super::super::enqueue_command(
                &mut pending,
                &mut last,
                t,
                w,
                &super::super::Settings::default(),
            );
        }
        assert_eq!(pending.len(), 1);
        let win = closed.window(&pending[0]).unwrap();
        assert!((win.len - 14.).abs() < 0.2);
        let mut disabled = Scanner::default();
        assert!(
            disabled
                .tick(&closed, &dir, false, false, true, &flag, |_| {})
                .is_empty()
        );
        assert!(disabled.job.is_none());
    }
}
