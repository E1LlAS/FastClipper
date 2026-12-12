//! Из звука уже записанных сегментов. Одна задача на канал, без очереди файлов.
use super::{Segments, SessionDir, Window, commands};
use crate::{ff, subs};
use std::sync::{
    Arc,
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
    started: Instant,
    until: f64,
    handle: JoinHandle<Result<Hits, String>>,
}

#[derive(Default)]
pub struct Scanner {
    // Координаты файла. Не привязываем распознавание к часам окончания работы модели.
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

fn recognize(
    dir: &SessionDir,
    win: Window,
    start: f64,
    stop: &AtomicBool,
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
    let words = subs::stream_words(&wav, start, stop, report)?;
    #[cfg(test)]
    if std::env::var_os("FC_TRACE_WORDS").is_some() {
        println!("heard {:.2} {}", start, words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "));
    }
    Ok(commands::detect(&words))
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
        drain: bool,
        stop: &AtomicBool,
        report: impl Fn(String) + Clone + Send + 'static,
    ) -> Hits {
        let mut found = Vec::new();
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
                    if job.started.elapsed() > Duration::from_secs(if drain { 40 } else { 120 }) {
                        job.cancel.store(true, Ordering::Release);
                        self.job = None;
                        self.retry = Some(Instant::now() + Duration::from_secs(10));
                        report(
                            "Распознавание голоса не успевает за эфиром. Повторю через 10 секунд."
                                .into(),
                        );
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
            let handle = std::thread::spawn(move || {
                let result = recognize(&pinned, win, start, &flag, log);
                drop(pinned);
                drop(keep);
                result
            });
            self.job = Some(Task {
                cancel,
                handle,
                started: Instant::now(),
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
    #[ignore = "Uses a local speech fixture, FFmpeg and installed Parakeet"]
    fn real_segmented_voice() {
        let path = std::env::var("FC_VOICE_SAMPLE").expect("FC_VOICE_SAMPLE");
        let expected = std::env::var("FC_VOICE_WORD").unwrap_or("клип".to_owned());
        let target = std::env::var("FC_VOICE_TIME")
            .unwrap()
            .parse::<f64>()
            .unwrap();
        assert!(subs::ready("Быстро"));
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
        let mut hits = scanner.tick(&closed, &dir, true, false, &flag, |s| println!("{s}"));
        std::fs::write(dir.0.join("segments.csv"), full).unwrap();
        closed.update(&dir.0, 114., true);
        hits.extend(scanner.tick(&closed, &dir, true, true, &flag, |s| println!("{s}")));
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
                .tick(&closed, &dir, false, true, &flag, |_| {})
                .is_empty()
        );
        assert!(disabled.job.is_none());
    }
}
