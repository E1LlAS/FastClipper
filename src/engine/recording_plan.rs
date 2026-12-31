//! Narrow per-recording snapshot. Account credentials, environment and the
//! destination currently configured by the user stay in the profile.
use super::*;
use checkpoint::Settings;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecordingPlan {
    source: RecordingSource,
    key: String,
    title: String,
    options: Settings,
    seconds: Option<u32>,
    // Pin both a resume and an explicit "start over" to what the user saw.
    observed: Option<u64>,
    continuing: bool,
}

impl RecordingPlan {
    pub(crate) fn new(
        source: RecordingSource,
        title: &str,
        cfg: &store::Config,
        seconds: Option<u32>,
        track: Option<usize>,
        pending: Option<&Resume>,
        continuing: bool,
    ) -> Result<Self, String> {
        let key = checkpoint::source_key(&source)?;
        let title = title.trim();
        let name = if title.is_empty() || title.contains("://") {
            match &source {
                RecordingSource::Twitch(id) if crate::kick::is_vod(id) => crate::t("Запись Kick"),
                RecordingSource::Twitch(_) => crate::t("Запись Twitch"),
                RecordingSource::YouTube(_) => "YouTube",
                RecordingSource::FileOrUrl(path) if Path::new(path).is_absolute() => {
                    Path::new(path)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(crate::t("Файл"))
                }
                RecordingSource::FileOrUrl(_) => crate::t("Ролик по ссылке"),
            }
        } else {
            title
        };
        let name = name.chars().filter(|c| !c.is_control()).take(200).collect();
        let options = Settings::new(cfg, track);
        let plan = Self {
            source,
            key,
            title: name,
            options,
            seconds,
            observed: pending.map(Resume::run_id),
            continuing: seconds.is_none() && continuing && pending.is_some(),
        };
        if !plan.valid() {
            return Err(crate::t("Проверь источник и параметры записи.").into());
        }
        Ok(plan)
    }

    pub(crate) fn valid(&self) -> bool {
        let value = match &self.source {
            RecordingSource::Twitch(s)
            | RecordingSource::YouTube(s)
            | RecordingSource::FileOrUrl(s) => s,
        };
        self.options.valid()
            && self.seconds.is_none_or(|v| (1..=3600).contains(&v))
            && (!self.continuing || self.observed.is_some() && self.seconds.is_none())
            && self.key.len() == 64
            && self.key.bytes().all(|c| c.is_ascii_hexdigit())
            && self.title.len() <= 800
            && (1..=32768).contains(&value.len())
            && !value.chars().any(|c| c.is_control())
    }

    pub(crate) fn same_source(&self, other: &Self) -> bool {
        self.key == other.key
    }
    pub(crate) fn identifies(&self, source: &RecordingSource) -> bool {
        self.source == *source
    }
    pub(crate) fn title(&self) -> &str {
        &self.title
    }
    pub(crate) fn local_file(&self) -> Option<&str> {
        match &self.source {
            RecordingSource::FileOrUrl(s) if Path::new(s).is_absolute() => Some(s.as_str()),
            _ => None,
        }
    }
    pub(crate) fn split(&self) -> bool {
        self.seconds.is_some()
    }
    pub(crate) fn details(&self) -> String {
        if let Some(seconds) = self.seconds {
            return crate::tf!("Нарезка · по {seconds} с");
        }
        self.options.summary()
    }
    pub(crate) fn empty_report(&self, error: String) -> ClipReport {
        let mut receipt = ClipReport::new(Destination::for_source(&self.source));
        receipt.problem(error);
        receipt
    }
    pub(crate) fn retry_checkpoint(&self) -> Result<Option<u64>, String> {
        if self.seconds.is_some() {
            return Ok(None);
        }
        let pending = checkpoint::find(&self.source);
        if pending
            .as_ref()
            .is_some_and(|r| !r.compatible(&self.options))
        {
            return Err(crate::t(
                "Источник или сохранённый разбор изменился. Открой запись заново.",
            )
            .into());
        }
        Ok(pending.as_ref().map(Resume::run_id))
    }
    pub(crate) fn retry(&mut self) -> Result<Option<u64>, String> {
        self.observed = self.retry_checkpoint()?;
        self.continuing = self.observed.is_some();
        Ok(self.observed)
    }
    fn check(&self) -> Result<Option<Resume>, String> {
        if checkpoint::source_key(&self.source)? != self.key {
            return Err(crate::t(
                "Исходная запись изменилась. Верни прежний файл или добавь новую запись отдельно.",
            )
            .into());
        }
        if self.seconds.is_some() {
            return Ok(None);
        }
        let saved = checkpoint::find(&self.source);
        if saved.as_ref().map(Resume::run_id) != self.observed {
            return Err(crate::t(
                "Источник или сохранённый разбор изменился. Открой запись заново.",
            )
            .into());
        }
        Ok(if self.continuing { saved } else { None })
    }

    /// Each run owns a single receipt channel. Other jobs can issue progress,
    /// finish or panic without advancing the wrong recording.
    pub(crate) fn launch(
        &self,
        engine: &Engine,
    ) -> Option<crossbeam_channel::Receiver<ClipReport>> {
        if engine.is_busy() || engine.shutdown.load(Ordering::Acquire) {
            return None;
        }
        let files = engine.files.processing()?;
        let plan = self.clone();
        let (send, result) = crossbeam_channel::bounded(1);
        engine.launch(files, move |e| {
            let mut cfg = e.cfg();
            let track = plan.options.apply(&mut cfg);
            let report = match plan.check() {
                Ok(resume) => e.run_recording(plan.source, cfg, plan.seconds, track, resume),
                Err(reason) => plan.empty_report(reason),
            };
            let _ = send.send(report);
        });
        Some(result)
    }
}
