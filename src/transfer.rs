//! Download counters belong to the current media transfer. The progress of a
//! longer job (speech recognition, indexing, preparing a recording) is separate.
pub(crate) mod hls;
pub(crate) mod ui;
pub(crate) mod ytdlp;

#[derive(Clone, Debug, Default)]
pub(crate) struct Progress {
    pub label: String,
    pub overall: f32,
    pub download: Option<Download>,
}

impl Progress {
    pub fn stage(label: impl Into<String>, overall: f64) -> Self {
        Self {
            label: label.into(),
            overall: overall.clamp(0., 1.) as f32,
            download: None,
        }
    }

    pub fn downloading(label: impl Into<String>, data: Download, start: f64, span: f64) -> Self {
        Self {
            download: Some(data),
            ..Self::stage(label, start + span * data.fraction.unwrap_or(0.))
        }
    }

    pub fn line(&self) -> String {
        match self.download {
            Some(data) => format!("{} · {}", self.label, data.detail()),
            None => self.label.clone(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Amount {
    bytes: u64,
    estimated: bool,
}

impl Amount {
    fn exact(bytes: u64) -> Self {
        Self {
            bytes,
            estimated: false,
        }
    }

    fn estimate(bytes: f64) -> Option<Self> {
        (bytes.is_finite() && bytes > 0. && bytes < u64::MAX as f64).then(|| Self {
            bytes: bytes.ceil() as u64,
            estimated: true,
        })
    }

    fn display(self) -> String {
        let mark = if self.estimated && self.bytes >= 100_000 {
            "≈ "
        } else {
            ""
        };
        let point = if crate::i18n::english() { '.' } else { ',' };
        if self.bytes >= GB {
            let hundredths = self.bytes.div_euclid(10_000_000)
                + u64::from(self.bytes % 10_000_000 >= 5_000_000);
            let n = decimal(hundredths, point);
            crate::tf!("{mark}{n} ГБ")
        } else {
            let n = match self.bytes {
                0 => "0".into(),
                1..100_000 => format!("< 0{point}1"),
                100_000..100_000_000 => decimal((self.bytes + 50_000) / 100_000 * 10, point),
                // Do not announce a whole GB before crossing the threshold.
                _ => ((self.bytes + 500_000) / 1_000_000).min(999).to_string(),
            };
            crate::tf!("{mark}{n} МБ")
        }
    }
}

const GB: u64 = 1_000_000_000;

/// Decimal sizes throughout the download UI. Choose the unit independently
/// for each value so the last few MB of a long recording stay visible.
pub(crate) fn size(bytes: u64) -> String {
    Amount::exact(bytes).display()
}

/// Component downloads can start before the server provides a total.
pub(crate) fn file_progress(label: &str, received: u64, total: u64) -> String {
    let done = size(received);
    if total == 0 {
        return format!("{label} · {done}");
    }
    if received >= total {
        return format!("{label} · {done} · 100%");
    }
    let percent = 100 * u128::from(received) / u128::from(total);
    let whole = size(total);
    if done == whole {
        // The last few MB can round to the same value as the full archive.
        let left = crate::tf!("Осталось {}", size(total - received));
        return format!("{label} · {left} · {percent}%");
    }
    crate::tf!("{label} · {done} из {} · {percent}%", whole)
}

fn decimal(hundredths: u64, point: char) -> String {
    let whole = hundredths / 100;
    match hundredths % 100 {
        0 => whole.to_string(),
        f if f.is_multiple_of(10) => format!("{whole}{point}{}", f / 10),
        f => format!("{whole}{point}{f:02}"),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Download {
    received: Option<Amount>,
    remaining: Option<Amount>,
    pub fraction: Option<f64>,
    complete: bool,
}

impl Download {
    fn bytes(received: u64, total: Option<Amount>, fraction: Option<f64>, complete: bool) -> Self {
        let total =
            total.filter(|n| n.bytes > 0 && (n.bytes > received || (!n.estimated && n.bytes == received)));
        let fraction = if complete {
            Some(1.)
        } else {
            total
                .map(|n| {
                    let fraction = received as f64 / n.bytes as f64;
                    if n.estimated {
                        // Estimated totals round up to a whole byte. When the
                        // boundary lies in that one-byte interval, the rounded
                        // denominator must not turn e.g. 60% back into 59%.
                        let boundary = (fraction * 100.).ceil() / 100.;
                        if boundary * ((n.bytes - 1) as f64) < received as f64 {
                            return boundary;
                        }
                    }
                    fraction
                })
                .or(fraction)
                .filter(|n| n.is_finite())
                .map(|n| n.clamp(0., 0.9999))
        };
        Self {
            received: (received > 0 || total.is_some()).then_some(Amount::exact(received)),
            remaining: if complete {
                None
            } else {
                total.filter(|n| n.bytes > received).map(|n| Amount {
                    bytes: n.bytes - received,
                    estimated: n.estimated,
                })
            },
            fraction,
            complete,
        }
    }

    fn percent(self) -> Option<String> {
        self.fraction.map(|f| {
            let percent = if self.complete {
                100
            } else {
                ((f * 100. + 1e-8).floor() as u32).min(99)
            };
            format!("{percent}%")
        })
    }

    fn labels(self) -> (Option<String>, String) {
        let done = self.received.map(|n| crate::tf!("Скачано {}", n.display()));
        let left = if self.complete {
            crate::t("Загрузка завершена").to_owned()
        } else if let Some(size) = self.remaining {
            crate::tf!("Осталось {}", size.display())
        } else if self.fraction.is_some_and(|p| p >= 0.9999) {
            crate::t("Завершаю загрузку…").to_owned()
        } else if self.received.is_some() || self.fraction.is_some_and(|p| p > 0.) {
            crate::t("Общий размер неизвестен").to_owned()
        } else {
            crate::t("Уточняю размер…").to_owned()
        };
        (done, left)
    }

    fn detail(self) -> String {
        let (done, left) = self.labels();
        done.into_iter()
            .chain([left])
            .chain(self.percent())
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_remainders_keep_the_unit_and_never_look_finished() {
        assert_eq!(size(0), "0 МБ");
        assert_eq!(size(1), "< 0,1 МБ");
        assert_eq!(size(15_430_000), "15,4 МБ");
        assert_eq!(size(100_500_000), "101 МБ");
        crate::i18n::set(crate::i18n::Language::En);
        assert_eq!(size(99_999), "< 0.1 MB");
        assert_eq!(size(15_490_000), "15.5 MB");
        crate::i18n::set(crate::i18n::Language::Ru);
        let d = Download::bytes(999_999, Some(Amount::exact(1_000_000)), None, false);
        assert_eq!(d.percent().as_deref(), Some("99%"));
        assert_eq!(d.remaining, Some(Amount::exact(1)));
    }

    #[test]
    fn decimal_gigabytes_respect_the_threshold_and_locale() {
        for (n, ru, en) in [
            (GB - 1, "999 МБ", "999 MB"),
            (GB, "1 ГБ", "1 GB"),
            (GB + 5_000_000, "1,01 ГБ", "1.01 GB"),
            (1_500_000_000, "1,5 ГБ", "1.5 GB"),
            (5_334_000_000, "5,33 ГБ", "5.33 GB"),
            (12_998_000_000, "13 ГБ", "13 GB"),
        ] {
            assert_eq!(size(n), ru);
            crate::i18n::set(crate::i18n::Language::En);
            assert_eq!(size(n), en);
            crate::i18n::set(crate::i18n::Language::Ru);
        }
    }

    #[test]
    fn changing_units_keeps_the_fraction_estimate_and_last_byte() {
        let total = Some(Amount::exact(4_336_000_000));
        let early = Download::bytes(86_000_000, total, None, false);
        assert_eq!(early.detail(), "Скачано 86 МБ · Осталось 4,25 ГБ · 1%");
        let late = Download::bytes(4_250_000_000, total, None, false);
        assert_eq!(late.detail(), "Скачано 4,25 ГБ · Осталось 86 МБ · 98%");
        let last = Download::bytes(4_335_999_999, total, None, false);
        assert_eq!(last.labels().1, "Осталось < 0,1 МБ");
        assert_eq!(last.percent().as_deref(), Some("99%"));
        let approx = Download::bytes(GB, Amount::estimate(5_250_000_000.), None, false);
        assert_eq!(approx.detail(), "Скачано 1 ГБ · Осталось ≈ 4,25 ГБ · 19%");
        let unknown = Download::bytes(1_200_000_000, None, None, false);
        assert_eq!(unknown.detail(), "Скачано 1,2 ГБ · Общий размер неизвестен");
        crate::i18n::set(crate::i18n::Language::En);
        assert_eq!(late.detail(), "Downloaded 4.25 GB · 86 MB left · 98%");
        assert_eq!(approx.detail(), "Downloaded 1 GB · ≈ 4.25 GB left · 19%");
        crate::i18n::set(crate::i18n::Language::Ru);
    }

    #[test]
    fn component_progress_handles_gigabytes_and_unknown_lengths() {
        let progress = |n, total| file_progress(crate::t("Скачиваю"), n, total);
        assert_eq!(progress(775_000_000, 1_550_000_000), "Скачиваю · 775 МБ из 1,55 ГБ · 50%");
        assert_eq!(progress(1_750_000_000, 0), "Скачиваю · 1,75 ГБ");
        assert_eq!(progress(2 * GB - 1, 2 * GB), "Скачиваю · Осталось < 0,1 МБ · 99%");
        crate::i18n::set(crate::i18n::Language::En);
        assert_eq!(progress(GB, 2 * GB), "Downloading · 1 GB of 2 GB · 50%");
        crate::i18n::set(crate::i18n::Language::Ru);
    }

    #[test]
    fn transfer_uses_media_fraction_but_keeps_background_job_progress() {
        let d = Download::bytes(25_000_000, Some(Amount::exact(100_000_000)), None, false);
        let step = Progress::downloading("local", d, 0.05, 0.15);
        assert_eq!(step.overall, 0.0875);
        assert_eq!(step.download.unwrap().percent().as_deref(), Some("25%"));
        assert_eq!(d.remaining.unwrap().bytes, 75_000_000);
        assert_eq!(Progress::stage("other", 0.2).download, None);
    }

    #[test]
    fn unknown_and_overrun_are_not_zero_or_one_hundred_percent() {
        for size in [None, Amount::estimate(75.), Some(Amount::exact(85))] {
            let d = Download::bytes(100, size, None, false);
            assert_eq!(d.percent(), None);
            assert_eq!(d.remaining, None);
            assert_eq!(d.received, Some(Amount::exact(100)));
        }
        let last = Download::bytes(100, Some(Amount::exact(100)), None, false);
        assert_eq!(last.percent().as_deref(), Some("99%"));
        assert_eq!(last.remaining, None);
        assert_eq!(last.labels().1, crate::t("Завершаю загрузку…"));
        assert!(!Amount::estimate(513.).unwrap().display().contains("≈ <"));
        let done = Download::bytes(120, None, None, true);
        assert_eq!(done.percent().as_deref(), Some("100%"));
        assert_eq!(done.remaining, None);
    }
}
