//! HLS does not normally advertise a file size. Use the actual rendition
//! (including audio-only or the combined fallback) and its media timeline.
//! Never equate a demuxed .mka with the incoming size of a video stream.
use super::{Amount, Download};

#[derive(Default)]
pub(crate) struct Meter {
    duration: Option<f64>,
    expected: Option<f64>,
    segments: Option<Segments>,
    all_streams: bool,
    elapsed: f64,
    output: u64,
    sampled_total: Option<f64>,
}

fn valid(n: f64) -> bool {
    n.is_finite() && n > 0.
}

impl Meter {
    pub fn new(duration: Option<f64>, bps: u64, playlist: Option<&str>, all_streams: bool) -> Self {
        let duration = duration.filter(|n| valid(*n));
        let segments = playlist
            .and_then(segments)
            .filter(|map| duration.is_some_and(|s| (map.seconds() - s).abs() <= 0.1_f64.max(s * 0.0001)));
        let expected = segments
            .as_ref()
            .map(Segments::bytes)
            .or_else(|| duration.map(|s| bps as f64 * s / 8.))
            .filter(|n| valid(*n));
        Self {
            duration,
            expected,
            segments,
            all_streams,
            ..Self::default()
        }
    }

    pub fn sample(&mut self, time: f64, output: Option<u64>) -> Download {
        if time.is_finite() {
            self.elapsed = self.elapsed.max(time);
        }
        let time_fraction = self.duration.map(|s| (self.elapsed / s).clamp(0., 1.));
        if let Some(size) = output.filter(|n| self.all_streams && *n > self.output) {
            self.output = size;
            // Last resort for unlabelled renditions. Ignore headers and
            // incomplete initial muxer buffers. This is still an estimate.
            if self.expected.is_none()
                && size >= 32_768
                && self.elapsed >= 1.
                && let Some(part) = time_fraction.filter(|p| *p > 0.)
            {
                self.sampled_total = Some(size as f64 / part);
            }
        }
        let total = self.expected.or(self.sampled_total);
        let (received, remaining, fraction) = match (time_fraction, total) {
            (Some(p), Some(n)) => {
                let done = self.segments.as_ref().map_or(n * p, |map| map.at(p));
                (Amount::estimate(done), Amount::estimate(n - done), Some(done / n))
            }
            _ => (
                Amount::estimate(self.output as f64).filter(|_| self.output >= 32_768),
                None,
                time_fraction,
            ),
        };
        Download {
            received,
            remaining,
            fraction: fraction.map(|p| p.clamp(0., 0.9999)),
            complete: false,
        }
    }
}

/// Cumulative end times and byte counts. Never retain signed segment URLs.
/// Within a segment only a time-based interpolation is available.
struct Segments(Vec<(f64, f64)>);
impl Segments {
    fn seconds(&self) -> f64 {
        self.0.last().unwrap().0
    }
    fn bytes(&self) -> f64 {
        self.0.last().unwrap().1
    }
    fn at(&self, fraction: f64) -> f64 {
        let elapsed = fraction * self.seconds();
        let i = self.0.partition_point(|&(end, _)| end <= elapsed);
        let Some(&(end, bytes)) = self.0.get(i) else {
            return self.bytes();
        };
        let (start, before) = if i == 0 { (0., 0.) } else { self.0[i - 1] };
        before + (bytes - before) * ((elapsed - start) / (end - start))
    }
}

/// Prefer ranges or segment bitrates over a single advertised peak. Require
/// a complete list including a valid duration and a size for every segment.
fn segments(text: &str) -> Option<Segments> {
    if !text.contains("#EXT-X-BYTERANGE:") && !text.contains("#EXT-X-BITRATE:") {
        return None;
    }
    let mut ends = vec![];
    let (mut total, mut elapsed, mut duration, mut rate, mut range) = (0., 0., None, None, None);
    for line in text.lines().map(str::trim) {
        if let Some(s) = line.strip_prefix("#EXTINF:") {
            if duration.is_some() {
                return None;
            }
            duration = s.split(',').next()?.parse::<f64>().ok().filter(|n| valid(*n));
        } else if let Some(s) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            range = s.split('@').next()?.parse::<u64>().ok().filter(|n| *n > 0);
        } else if let Some(s) = line.strip_prefix("#EXT-X-BITRATE:") {
            rate = s.parse::<u64>().ok().filter(|n| *n > 0);
        } else if !line.is_empty() && !line.starts_with('#') {
            let seconds = duration.take()?;
            total += match range.take() {
                Some(bytes) => bytes as f64,
                None => seconds * rate? as f64 * 125.,
            };
            elapsed += seconds;
            ends.push((elapsed, total));
        }
    }
    (duration.is_none() && range.is_none() && valid(total) && valid(elapsed)).then_some(Segments(ends))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn audio_download_uses_the_selected_audio_bitrate_and_elapsed_media() {
        let mut m = Meter::new(Some(3600.), 160_000, None, true);
        let start = m.sample(0., None);
        assert_eq!(start.remaining, Amount::estimate(72_000_000.));
        assert_eq!(start.received, None);
        let midway = m.sample(900., Some(17_000_000));
        assert_eq!(midway.received, Amount::estimate(18_000_000.));
        assert_eq!(midway.remaining, Amount::estimate(54_000_000.));
        assert_eq!(midway.fraction, Some(0.25));
        assert_eq!(m.sample(0., None), midway);
        let last = m.sample(3602., None);
        assert_eq!(last.percent().as_deref(), Some("99%"));
        assert_eq!(last.remaining, None);
        assert_eq!(last.labels().1, crate::t("Завершаю загрузку…"));
    }

    #[test]
    fn audio_extracted_from_a_combined_stream_does_not_count_only_audio() {
        let mut m = Meter::new(Some(120.), 4_000_000, None, false);
        assert_eq!(
            m.sample(30., Some(360_000)).remaining,
            Amount::estimate(45_000_000.)
        );
        let mut unknown = Meter::new(Some(120.), 0, None, false);
        let d = unknown.sample(30., Some(360_000));
        assert_eq!(d.received, None);
        assert_eq!(d.remaining, None);
        assert_eq!(d.fraction, Some(0.25));
    }

    #[test]
    fn complete_ranges_or_bitrate_override_the_peak_not_partial_playlists() {
        let text = "#EXTM3U\n#EXTINF:2.0,\n#EXT-X-BYTERANGE:200000@0\np.ts\n#EXTINF:8,\n#EXT-X-BYTERANGE:3200000@200000\np.ts\n";
        let mut m = Meter::new(Some(10.), 8_000_000, Some(text), true);
        let boundary = m.sample(2., None);
        assert_eq!(boundary.received, Amount::estimate(200_000.));
        assert_eq!(boundary.remaining, Amount::estimate(3_200_000.));
        let halfway = m.sample(5., None);
        assert_eq!(halfway.received, Amount::estimate(1_400_000.));
        assert_eq!(halfway.remaining, Amount::estimate(2_000_000.));
        assert_eq!(halfway.percent().as_deref(), Some("41%"));
        let end = m.sample(10., None);
        assert_eq!(end.remaining, None);
        assert_eq!(end.percent().as_deref(), Some("99%"));
        let mut incomplete = Meter::new(Some(15.), 8_000_000, Some(text), true);
        assert_eq!(
            incomplete.sample(5., None).remaining,
            Amount::estimate(10_000_000.)
        );
        let partial = format!("{text}#EXTINF:2,\np.ts\n");
        assert!(segments(&partial).is_none());
        assert_eq!(
            segments("#EXTM3U\n#EXT-X-BITRATE:2000\n#EXTINF:10,\np.ts\n#EXTINF:5,\np.ts\n")
                .map(|map| map.bytes()),
            Some(3_750_000.)
        );
    }

    #[test]
    fn unknown_rate_needs_a_real_sample_and_a_duration() {
        let mut m = Meter::new(Some(60.), 0, None, true);
        assert_eq!(m.sample(1., Some(512)).remaining, None);
        assert_eq!(
            m.sample(15., Some(1_000_000)).remaining,
            Amount::estimate(3_000_000.)
        );
        assert_eq!(
            m.sample(30., Some(1_000_000)).remaining,
            Amount::estimate(2_000_000.)
        );
        let mut m = Meter::new(None, 128_000, None, true);
        let d = m.sample(50., Some(5_000_000));
        assert_eq!(d.fraction, None);
        assert_eq!(d.remaining, None);
        assert_eq!(d.received, Amount::estimate(5_000_000.));
    }
}
