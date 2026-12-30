//! Parse only fields needed for transfer progress. No URLs, filenames,
//! credentials or video titles are requested by the progress protocol.
use super::{Amount, Download};
use serde_json::Value;

pub(crate) const PLAN: &str = "before_dl:FC_PLAN %(.{filesize,filesize_approx,tbr,format_id,duration})j %(requested_formats.:.{filesize,filesize_approx,tbr,format_id})j";
pub(crate) const BYTES: &str = "download:FC_BYTES %(progress.status)s %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s %(progress.fragment_index)s %(progress.fragment_count)s %(info.format_id)j";

#[derive(Default)]
struct Track {
    id: Option<String>,
    hint: Option<Amount>,
    rate: Option<f64>,
    transferred: u64,
    finished: bool,
    partial: Option<f64>,
    fragments: Fragments,
}

/// A DASH initialization fragment may be hundreds of bytes long while
/// subsequent media fragments are hundreds of KB. Update at boundaries,
/// not on each network packet. An oversized part cannot claim the progress
/// of the following parts in advance.
#[derive(Default)]
struct Fragments {
    boundary: Option<(u64, u64)>,
    header: u64,
    forecast: Option<Amount>,
}

impl Fragments {
    fn project(&mut self, n: u64, index: u64, count: u64, hint: Option<Amount>) -> Option<Amount> {
        if index >= count {
            return Some(Amount::exact(n));
        }
        if self.boundary.is_some_and(|(i, k)| index < i || count != k) {
            *self = Self::default();
        }
        let first = self.boundary.is_none();
        if self.boundary != Some((index, count)) {
            self.boundary = Some((index, count));
            if index == 1 && count > 1 && n < 8192 {
                self.header = n;
                self.forecast = None;
            }
            let skip = u64::from(self.header > 0);
            if index > skip {
                // Match the within-fragment calculation at the exact boundary.
                // Dividing the mean first can round a whole projected total up.
                let media = n.saturating_sub(self.header) as f64 * (count - skip) as f64;
                self.forecast = Amount::estimate(self.header as f64 + media / (index - skip) as f64);
            }
            if first && let Some(hint) = hint.filter(|x| x.bytes > n && x.bytes >= 64_000) {
                self.forecast = Some(hint);
            }
        }
        let skip = u64::from(self.header > 0);
        if self.forecast.is_none()
            && let Some(hint) = hint.filter(|x| x.bytes > n && x.bytes >= 64_000)
        {
            self.forecast = Some(hint);
        }
        let expected = self.forecast?.bytes as f64;
        let min = self.header as f64
            + n.saturating_sub(self.header) as f64 * (count - skip) as f64 / (index + 1 - skip) as f64;
        Amount::estimate(expected.max(min))
    }
}

fn positive(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite() && *n > 0.)
}

impl Track {
    fn new(info: &Value, duration: Option<f64>) -> Self {
        let rate = positive(&info["tbr"]);
        let hint = info["filesize"]
            .as_u64()
            .filter(|n| *n > 0)
            .map(Amount::exact)
            .or_else(|| Amount::estimate(positive(&info["filesize_approx"])?))
            .or_else(|| Amount::estimate(rate? * 125. * duration?));
        Self {
            id: info["format_id"].as_str().map(str::to_owned),
            hint,
            rate,
            ..Self::default()
        }
    }

    fn amount(&self) -> Option<Amount> {
        self.hint.filter(|hint| {
            hint.bytes >= self.transferred
                && (!hint.estimated || hint.bytes > self.transferred || self.partial == Some(1.))
        })
    }
}

#[derive(Default)]
pub(crate) struct Meter {
    tracks: Vec<Track>,
}

impl Meter {
    pub fn plan(&mut self, text: &str) -> Option<Download> {
        let mut values = serde_json::Deserializer::from_str(text).into_iter::<Value>();
        let info = values.next()?.ok()?;
        let duration = positive(&info["duration"]);
        let formats = values.next().and_then(Result::ok);
        self.tracks = match formats
            .as_ref()
            .and_then(Value::as_array)
            .filter(|v| !v.is_empty())
        {
            Some(parts) => parts.iter().map(|p| Track::new(p, duration)).collect(),
            None => vec![Track::new(&info, duration)],
        };
        Some(self.snapshot())
    }

    pub fn bytes(&mut self, text: &str) -> Option<Download> {
        let mut parts = text.splitn(7, ' ');
        let finished = match parts.next()? {
            "finished" => true,
            "downloading" => false,
            _ => return None,
        };
        let downloaded = parts.next()?.parse::<u64>().ok();
        let exact = parts.next()?.parse::<u64>().ok().filter(|n| *n > 0);
        let estimate = parts.next()?.parse::<f64>().ok().and_then(Amount::estimate);
        let index = parts.next()?.parse::<u64>().ok();
        let count = parts.next()?.parse::<u64>().ok().filter(|n| *n > 0);
        let id = serde_json::from_str::<String>(parts.next()?).ok();
        if self.tracks.is_empty() {
            self.tracks.push(Track::default());
        }
        let current = self
            .tracks
            .iter()
            .position(|t| t.id.is_some() && t.id == id)
            .or_else(|| self.tracks.iter().position(|t| !t.finished))?;
        let t = &mut self.tracks[current];
        if t.finished {
            return None;
        }
        let n = downloaded.or_else(|| finished.then_some(exact).flatten())?;
        // These are cumulative snapshots of one track, never increments.
        t.transferred = n;
        t.finished = finished;
        t.partial = index.zip(count).map(|(i, k)| i as f64 / k as f64);
        if finished {
            t.hint = Some(Amount::exact(n));
        } else if let Some(size) = exact {
            t.hint = Some(Amount::exact(size));
        } else if t.amount().is_none_or(|s| s.estimated) {
            if let Some((i, k)) = index.zip(count) {
                // A tiny initialization segment carries no media. Do not
                // extrapolate its length over the remaining VOD.
                let basis = t
                    .hint
                    .filter(|size| size.bytes > n)
                    .or(estimate.filter(|_| k == 1 || i > 1 || n >= 8192));
                t.hint = t.fragments.project(n, i, k, basis);
                if t.fragments.header > 0 && k > 1 {
                    t.partial = Some(i.saturating_sub(1) as f64 / (k - 1) as f64);
                }
                // A large last fragment can exhaust the forecast before the final
                // notification. Keep the transferred bytes as the lower bound for
                // this track, including when estimating pending audio. Only the
                // 'finished' event can mark a transfer as complete.
                if i == k - 1 && t.hint.is_some_and(|s| s.estimated && s.bytes == n) {
                    t.partial = Some(1.);
                }
            } else if t.amount().is_none() {
                t.hint = estimate.filter(|size| size.bytes > n);
            }
        }
        Some(self.snapshot())
    }

    fn snapshot(&self) -> Download {
        let complete = !self.tracks.is_empty() && self.tracks.iter().all(|t| t.finished);
        let received = self
            .tracks
            .iter()
            .fold(0_u64, |sum, t| sum.saturating_add(t.transferred));
        // Some DASH manifests omit the duration but give per-track rates.
        // Infer the pending track only from another track of the same media.
        let basis = self
            .tracks
            .iter()
            .enumerate()
            .find_map(|(i, t)| Some((i, t.amount()?.bytes, t.rate?)));
        let total = self
            .tracks
            .iter()
            .enumerate()
            .try_fold(Amount::exact(0), |sum, (i, t)| {
                let based_on_rate = || {
                    let (_, bytes, rate) = basis.filter(|(source, _, _)| *source != i)?;
                    Amount::estimate(bytes as f64 * t.rate? / rate).filter(|s| s.bytes > t.transferred)
                };
                let size = t
                    .amount()
                    .filter(|s| !s.estimated)
                    .or_else(based_on_rate)
                    .or_else(|| t.amount())?;
                Some(Amount {
                    bytes: sum.bytes.checked_add(size.bytes)?,
                    estimated: sum.estimated || size.estimated,
                })
            });
        let partial = if self.tracks.len() == 1 {
            self.tracks[0].partial
        } else {
            None
        };
        Download::bytes(received, total, partial, complete)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_video_and_audio_are_one_transfer_and_repeated_lines_do_not_add_bytes() {
        let mut m = Meter::default();
        let start = m.plan(r#"{"format_id":"137+140"} [{"format_id":"137","filesize":90000000},{"format_id":"140","filesize":10000000}]"#).unwrap();
        assert_eq!(start.remaining, Some(Amount::exact(100_000_000)));
        let sample = r#"downloading 25000000 90000000 NA NA NA "137""#;
        let a = m.bytes(sample).unwrap();
        assert_eq!(a.remaining, Some(Amount::exact(75_000_000)));
        assert_eq!(a.fraction, Some(0.25));
        assert_eq!(m.bytes(sample), Some(a));
        let b = m.bytes(r#"finished 90000000 90000000 NA NA NA "137""#).unwrap();
        assert_eq!(b.fraction, Some(0.9));
        assert!(!b.complete);
        let c = m.bytes(r#"downloading 1000000 10000000 NA NA NA "140""#).unwrap();
        assert_eq!(c.remaining, Some(Amount::exact(9_000_000)));
        assert_eq!(c.percent().as_deref(), Some("91%"));
        let end = m.bytes(r#"finished 10000000 10000000 NA NA NA "140""#).unwrap();
        assert!(end.complete);
        assert_eq!(end.received, Some(Amount::exact(100_000_000)));
        assert_eq!(end.remaining, None);
        assert_eq!(m.bytes(r#"finished 10000000 10000000 NA NA NA "140""#), None);
    }

    #[test]
    fn fragmented_estimate_is_marked_and_can_be_replaced_by_an_exact_total() {
        let mut m = Meter::default();
        let d = m.bytes(r#"downloading 1000000 NA 5000000.5 2 10 "a b""#).unwrap();
        assert_eq!(d.remaining, Amount::estimate(4_000_001.));
        assert_eq!(d.received, Some(Amount::exact(1_000_000)));
        let d = m.bytes(r#"downloading 2000000 4250000 NA 4 10 "a b""#).unwrap();
        assert_eq!(d.remaining, Some(Amount::exact(2_250_000)));
    }

    #[test]
    fn missing_metadata_and_malformed_lines_do_not_invent_totals() {
        let mut m = Meter::default();
        assert_eq!(m.bytes("downloading NaN 12 nan NA NA NA"), None);
        assert_eq!(m.bytes("error 654 0 NA NA NA NA"), None);
        assert_eq!(m.bytes(""), None);
        let p = m.bytes("downloading 250000 NA inf NA NA NA").unwrap();
        assert_eq!(p.received, Some(Amount::exact(250_000)));
        assert_eq!(p.remaining, None);
        assert_eq!(p.percent(), None);
        let p = m.bytes("downloading 750000 NA NA 3 10 NA").unwrap();
        assert_eq!(p.remaining, Amount::estimate(1_750_000.));
    }

    #[test]
    fn a_single_track_header_is_not_a_third_of_the_video() {
        let mut m = Meter::default();
        for sample in [
            r#"downloading 878 NA 2634.0 0 3 "0""#,
            r#"downloading 878 NA 5268.0 1 3 "0""#,
            r#"downloading 1902 NA 1618378.5 1 3 "0""#,
        ] {
            assert_eq!(m.bytes(sample).unwrap().percent().as_deref(), Some("0%"));
        }
    }

    #[test]
    fn one_more_byte_in_a_bulk_fragment_cannot_spend_a_percent() {
        let mut m = Meter::default();
        m.bytes(r#"downloading 8800000 NA 16000000 11 20 "0""#);
        for n in [9_994_311, 9_994_312] {
            let d = m
                .bytes(&format!(r#"downloading {n} NA 16657186.667 11 20 "0""#))
                .unwrap();
            assert_eq!(d.percent().as_deref(), Some("60%"));
        }
        let exact = Download::bytes(9_994_312, Some(Amount::exact(16_657_187)), None, false);
        assert_eq!(exact.percent().as_deref(), Some("59%"));
        let mut m = Meter::default();
        m.bytes(r#"downloading 4010000 NA 100250000 4 100 "0""#);
        for i in [4, 5] {
            let d = m
                .bytes(&format!(r#"downloading 5331698 NA 106633960 {i} 100 "0""#))
                .unwrap();
            assert_eq!(d.percent().as_deref(), Some("5%"));
        }
    }

    #[test]
    fn last_fragment_overruns_the_estimate_without_losing_progress_or_claiming_completion() {
        let mut m = Meter::default();
        let before = m.bytes(r#"downloading 3500000 NA 3830000 11 12 "0""#).unwrap();
        let almost = m.bytes(r#"downloading 3772208 NA 3975776 11 12 "0""#).unwrap();
        let end = m.bytes(r#"downloading 3845728 NA 4106848 11 12 "0""#).unwrap();
        assert!(before.fraction < almost.fraction && almost.fraction < end.fraction);
        assert_eq!(end.percent().as_deref(), Some("99%"));
        assert_eq!(end.remaining, None);
        assert_eq!(end.labels().1, crate::t("Завершаю загрузку…"));
        assert!(!end.complete);
        assert!(
            m.bytes(r#"finished 3845728 3845728 NA NA NA "0""#)
                .unwrap()
                .complete
        );
    }

    #[test]
    fn tiny_dash_header_and_last_video_fragment_do_not_erase_the_audio_estimate() {
        let mut m = Meter::default();
        m.plan(r#"{} [{"tbr":1000,"format_id":"0"},{"tbr":100,"format_id":"1"}]"#)
            .unwrap();
        m.bytes(r#"downloading 833 NA 10829 0 13 "0""#);
        m.bytes(r#"downloading 833 NA 21658 1 13 "0""#);
        let first = m.bytes(r#"downloading 1857 NA 1372514 1 13 "0""#).unwrap();
        let within = m.bytes(r#"downloading 220000 NA 1500000 1 13 "0""#).unwrap();
        let boundary = m.bytes(r#"downloading 220000 NA 2000000 2 13 "0""#).unwrap();
        assert!(first.fraction < within.fraction && within.fraction <= boundary.fraction);
        assert!(within.fraction.unwrap() < 0.08);
        m.bytes(r#"downloading 3000000 NA 3320000 12 13 "0""#);
        let last = m.bytes(r#"downloading 3343506 NA 3604626 12 13 "0""#).unwrap();
        assert_eq!(last.percent().as_deref(), Some("90%"));
        assert_eq!(last.remaining, Amount::estimate(334350.6));
        let done = m.bytes(r#"finished 3343506 3343506 NA NA NA "0""#).unwrap();
        assert_eq!(last, done);
    }

    #[test]
    fn split_metadata_without_duration_estimates_the_pending_track() {
        let mut m = Meter::default();
        m.plan(r#"{"format_id":"0+1"} [{"tbr":1000,"format_id":"0"},{"tbr":100,"format_id":"1"}]"#)
            .unwrap();
        let d = m.bytes(r#"finished 10000000 10000000 NA NA NA "0""#).unwrap();
        assert_eq!(d.remaining, Amount::estimate(1_000_000.));
        assert!(!d.complete);
        let d = m.bytes(r#"downloading 500000 1100000 NA NA NA "1""#).unwrap();
        assert_eq!(d.remaining, Some(Amount::exact(600_000)));
    }

    #[test]
    fn resets_between_recordings_and_tracks_without_ids_remain_distinct() {
        let mut m = Meter::default();
        m.plan(r#"{"duration":10} [{"tbr":800},{"tbr":80}]"#).unwrap();
        assert_eq!(
            m.bytes("finished 1000000 1000000 NA NA NA NA").unwrap().remaining,
            Amount::estimate(100_000.)
        );
        assert!(m.bytes("finished 100000 100000 NA NA NA NA").unwrap().complete);
        let d = m.plan(r#"{"filesize":200000} []"#).unwrap();
        assert_eq!(d.received, Some(Amount::exact(0)));
        assert_eq!(d.remaining, Some(Amount::exact(200_000)));
    }
}
