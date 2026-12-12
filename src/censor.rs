//! Единственная шкала для замены речи в предпросмотре и при экспорте.
use crate::{edit::Range, subs::Word};
use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::sync::LazyLock;

pub const DEFAULT: f32 = 0.45;
fn explicit(word: &str) -> bool {
    static RE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(concat!(
        r"(?i)^(?:бля(?:д(?:ь|и|ей|ям|ями|ина|ство|ский|ская|ский)|ть|ха|дища)?|",
        r"(?:до|за|на|от|раз|по|про|вы|пере|у|под|съ|объ|въ|при|изъ|не|подъ)?(?:[её]б(?:[аоуыеёиянлшцт][а-яё]*)?|[её]пт[а-яё]*|пизд[а-яё]*|ху(?:й|[еяёюи][а-яё]*))|",
        r"оху[еёия][а-яё]*|аху[еёия][а-яё]*|нахер|муд(?:ак|ил[аы]|аки)|сука|суки|суч(?:ка|ара)|гандон(?:ы)?|",
        r"долбо[её]б[а-яё]*|мудацк[а-яё]*|[её]бан[а-яё]*|fuck(?:ing|ed|er|ers)?|motherfuck[a-z]*|bullshit|shit|bitch(?:es)?)$"
    )).unwrap());
    RE.is_match(word.trim_matches(|c: char| !c.is_alphabetic()))
}

/// Метки слов абсолютные, участки в проекте отсчитываются от начала обрезки.
pub fn suggested(words: &[Word], start: f64, end: f64, existing: &[Range]) -> Vec<Range> {
    const MIN: f64 = 0.05;
    const EPS: f64 = 1e-9;
    let span = end - start;
    if !span.is_finite() || span + EPS < MIN { return vec![]; }
    let mut speech: Vec<_> = words.iter()
        .filter(|w| w.t1 > start && w.t0 < end && w.t1 > w.t0 && explicit(&w.text))
        .map(|w| ((w.t0 - start).max(0.0), (w.t1 - start).min(span)))
        .collect();
    if speech.is_empty() { return vec![]; }
    speech.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));

    // Вырезки, ручная тишина и уже поставленные сигналы одинаково закрывают речь.
    // Объединяем только для поиска свободных промежутков. Исходные правки не меняем.
    let mut covered: Vec<_> = existing.iter()
        .map(|r| (r.t0.max(0.0), r.t1.min(span)))
        .filter(|&(a, b)| b > a)
        .collect();
    covered.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<Range> = vec![];
    let mut left = 0.0_f64;
    let mut first = 0;
    for (right, next) in covered.into_iter().chain([(span, span)]) {
        if right - left + EPS >= MIN {
            while first < speech.len() && speech[first].1 <= left + EPS { first += 1; }
            let base = out.len();
            for &(a, b) in &speech[first..] {
                if a >= right - EPS { break; }
                if b <= left + EPS { continue; }
                // Запас применяем только к слышимой части слова, иначе у уже
                // заглушённого слова появятся два лишних сигнала на краях.
                let mut t0 = (a - 0.055).max(left);
                let mut t1 = (b + 0.075).min(right);
                if t1 - t0 < MIN {
                    t1 = (t0 + MIN).min(right);
                    t0 = (t1 - MIN).max(left);
                }
                if let Some(r) = out[base..].last_mut().filter(|r| r.t1 + 0.04 >= t0) {
                    r.t1 = r.t1.max(t1);
                } else {
                    out.push(Range { t0, t1, cut: false, beep: DEFAULT });
                }
            }
        }
        left = left.max(next);
    }
    out
}

// Дерево условий вместо проверки всех слов для каждого отсчёта длинного видео.
fn level(points: &[(f64, f64)], before: f64) -> String {
    if points.is_empty() { return format!("{before:.4}"); }
    let i = points.len() / 2;
    let (t, value) = points[i];
    format!("if(lt(t,{t:.5}),{},{})",level(&points[..i], before),level(&points[i+1..],value))
}

pub fn filter(ranges: &[Range], from: f64, duration: f64) -> Option<String> {
    let mut intervals: Vec<_> = ranges.iter().filter(|r| !r.cut).filter_map(|r| {
        let start = (r.t0 - from).max(0.0);
        let end = (r.t1 - from).min(duration);
        (end > start).then_some((start, end, r.beep.clamp(0.0,1.0) as f64 * 0.26))
    }).collect();
    if intervals.is_empty() { return None; }
    intervals.sort_by(|a,b| a.0.total_cmp(&b.0));
    // При ручном наложении участков не суммируем громкость.
    let mut points = Vec::with_capacity(intervals.len()*2);
    let mut active = Vec::new();
    let mut edges = intervals.iter().flat_map(|&(a,b,_)| [a,b]).collect::<Vec<_>>();
    edges.sort_by(f64::total_cmp);
    edges.dedup();
    let mut idx = 0;
    let mut last = -1.0;
    for t in edges {
        active.retain(|&(_,end): &(f64,f64)| end > t);
        while idx < intervals.len() && intervals[idx].0 <= t {
            let (_,end,gain) = intervals[idx];
            active.push((gain,end));
            idx += 1;
        }
        let next = active.iter().map(|&(gain,_)| gain).fold(-1.0, f64::max);
        if next != last { points.push((t,next)); last = next; }
    }
    Some(format!("aeval=exprs='if(lt(st(0,{}),0),val(ch),ld(0)*sin(2*PI*950*t))':c=same", level(&points,-1.0)))
}

/// У длинного предпросмотра граф может не поместиться в командную строку Windows.
pub(crate) struct PreviewFilter {
    value: OsString,
    file: bool,
}

impl PreviewFilter {
    pub(crate) fn new(graph: String) -> io::Result<Self> {
        // С запасом учитываем экранирование кавычек, путь к фильму и остальные параметры.
        if graph.len() <= 24_000 {
            return Ok(Self { value: graph.into(), file: false });
        }
        let path = std::env::temp_dir().join(format!("fastclipper-audio-{:032x}.txt", rand::random::<u128>()));
        let mut output = std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
        let filter = Self { value: path.into_os_string(), file: true };
        let result = output.write_all(graph.as_bytes());
        drop(output);
        result.map(|_| filter)
    }

    pub(crate) fn args(&self) -> [&OsStr; 2] {
        [OsStr::new(if self.file { "-/af" } else { "-af" }), self.value.as_os_str()]
    }
}

impl Drop for PreviewFilter {
    fn drop(&mut self) {
        if self.file {
            let _ = std::fs::remove_file(&self.value);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{edit::Edit, ff};
    #[test]
    fn preview_filter_uses_a_short_argument_and_owns_only_its_temp_file() {
        let short = PreviewFilter::new("anull".into()).unwrap();
        assert_eq!(short.args(), [OsStr::new("-af"), OsStr::new("anull")]);
        let graph = "anull,".repeat(6_000) + "anull";
        let long = PreviewFilter::new(graph.clone()).unwrap();
        let other = PreviewFilter::new(graph.clone()).unwrap();
        let [arg, name] = long.args();
        assert_eq!(arg, OsStr::new("-/af"));
        let path = std::path::PathBuf::from(name);
        let other_path = std::path::PathBuf::from(other.args()[1]);
        assert_eq!(path.parent(), Some(std::env::temp_dir().as_path()));
        assert_ne!(path, other_path);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), graph);
        drop(long);
        assert!(!path.exists());
        assert!(other_path.is_file());
    }
    #[test]
    fn word_intervals_are_relative_and_repeat_safe() {
        for s in ["учёба","команда","страхуй","проект","рубля","прибор","песня","зебра"] { assert!(!explicit(s),"{s}"); }
        for s in ["БЛЯТЬ!","нахуя","охуеть","пиздец","ёбаный","заебал","shit..."] { assert!(explicit(s),"{s}"); }
        let words = vec![Word {text:"блять".into(), t0:12.0, t1:12.4}, Word {text:"сука".into(), t0:12.5, t1:12.8}];
        let r = suggested(&words,10.0,12.7,&[]);
        assert_eq!(r.len(),1);
        assert!(r[0].t0 < 2.0 && (r[0].t1-2.7).abs() < 0.0001);
        assert!(suggested(&words,10.0,12.7,&r).is_empty());
        let old: Range = serde_json::from_str(r#"{"cut":false,"t0":0.0,"t1":1.0}"#).unwrap();
        assert_eq!(old.beep,0.0);
        assert!(filter(&r,3.0,5.0).is_none());
    }

    #[test]
    fn suggestions_cover_only_audible_parts_of_partially_edited_words() {
        let words = [Word { text: "shit".into(), t0: 12.0, t1: 13.0 }];
        // Ручные правки даны вперемешку. Две из них пересекаются.
        let edits = [
            Range { t0: 2.8, t1: 3.2, cut: false, beep: 0.17 },
            Range { t0: 2.4, t1: 2.55, cut: true, beep: 0.0 },
            Range { t0: 1.9, t1: 2.1, cut: false, beep: 0.0 },
            Range { t0: 2.45, t1: 2.6, cut: false, beep: 0.0 },
        ];
        let add = suggested(&words, 10.0, 14.0, &edits);
        assert_eq!(add, vec![
            Range { t0: 2.1, t1: 2.4, cut: false, beep: DEFAULT },
            Range { t0: 2.6, t1: 2.8, cut: false, beep: DEFAULT },
        ]);
        let mut applied = edits.to_vec();
        applied.extend(add);
        assert!(suggested(&words, 10.0, 14.0, &applied).is_empty());
        // Полностью закрытое слово не требует звука на запасных полях.
        let muted = [Range { t0: 2.0, t1: 3.0, cut: false, beep: 0.0 }];
        assert!(suggested(&words, 10.0, 14.0, &muted).is_empty());
    }

    #[test]
    fn suggestions_keep_manual_gaps_and_trim_boundaries() {
        let words = [
            Word { text: "shit".into(), t0: 10.45, t1: 11.2 },
            Word { text: "fuck".into(), t0: 9.8, t1: 10.7 },
            Word { text: "shit".into(), t0: 10.45, t1: 11.2 },
        ];
        let edits = [
            Range { t0: -0.5, t1: 0.1, cut: true, beep: 0.0 },
            Range { t0: 0.49, t1: 0.51, cut: false, beep: 0.0 },
            Range { t0: 0.81, t1: 1.4, cut: false, beep: 0.12 },
        ];
        let add = suggested(&words, 10.0, 11.0, &edits);
        assert_eq!(add, vec![
            Range { t0: 0.1, t1: 0.49, cut: false, beep: DEFAULT },
            Range { t0: 0.51, t1: 0.81, cut: false, beep: DEFAULT },
        ]);
        let clipped = suggested(&words, 10.0, 11.0, &[]);
        assert_eq!(clipped, vec![Range { t0: 0.0, t1: 1.0, cut: false, beep: DEFAULT }]);
    }

    #[test]
    fn suggestions_keep_minimum_duration_without_overwriting_manual_audio() {
        let word = [Word {text: "shit".into(), t0: 0.15, t1: 0.96}];
        let edits = [
            Range {t0: 0.0, t1: 0.4, cut: true, beep: 0.0},
            Range {t0: 0.45, t1: 0.8, cut: false, beep: 0.0},
        ];
        let add = suggested(&word, 0.0, 1.0, &edits);
        assert_eq!(add.len(), 2);
        assert!((add[0].t0 - 0.4).abs() < 1e-9 && (add[0].t1 - 0.45).abs() < 1e-9);
        assert_eq!((add[1].t0, add[1].t1), (0.8, 1.0));
        assert!(suggested(&word, 0.94, 0.98, &[]).is_empty());
    }

    #[test]
    #[ignore="Локальный прогон с ffmpeg"]
    fn censor_export_and_preview_match() {
        let dir = crate::live::SessionDir::new("bleep").unwrap();
        let file = dir.0.join("original.mp4");
        let o = ff::run(&["-f","lavfi","-i","testsrc2=s=320x180:r=30:d=5","-f","lavfi","-i",
            "sine=frequency=440:sample_rate=48000:duration=5","-ac","2","-c:v","libx264","-c:a","aac",&file.to_string_lossy()]);
        assert!(ff::ok(&o));
        let mut e = Edit::open(&file.to_string_lossy());
        e.mode="frame".into();
        e.a=0.5; e.b=4.5;
        e.ranges=vec![Range { t0:1.0,t1:1.7,cut:false,beep:DEFAULT },Range {t0:2.0,t1:2.5,cut:false,beep:0.0}];
        let word = [Word { text: "shit".into(), t0: 2.35, t1: 2.85 }];
        let add = suggested(&word, e.a, e.b, &e.ranges);
        assert_eq!(add.len(), 1);
        assert_eq!(add[0].t1, 2.0);
        e.ranges.extend(add);
        let preview = filter(&e.ranges,0.5,3.5).unwrap();
        let raw = |p:&std::path::Path, filter:&str, start:&str| {
            let o=ff::run(&["-ss",start,"-i",&p.to_string_lossy(),"-vn","-af",filter,"-ac","1","-ar","16000","-f","f32le","-"]);
            assert!(ff::ok(&o),"{}",ff::err_text(&o));
            o.stdout.chunks_exact(4).map(|b|f32::from_le_bytes(b.try_into().unwrap()) as f64).collect::<Vec<_>>()
        };
        let check=|audio:Vec<f64>,offset:f64, speed:f64| {
            for (at,hz) in [(0.65,440.0),(1.2,950.0),(1.84,950.0),(2.15,0.0),(2.85,440.0)] {
                let i = ((at-offset)*16000.0/speed) as usize;
                let s=&audio[i..i+1600];
                let peak = s.iter().fold(0.0_f64,|m,v|m.max(v.abs()));
                if hz==0.0 {assert!(peak<0.01,"silent {peak}");continue;}
                let pitch=s.windows(2).filter(|p|p[0]<0. && p[1]>=0.).count() as f64*10.0;
                assert!((pitch-hz).abs()<=25.0 && peak>0.03,"{at}s pitch {pitch} expected {hz}, peak {peak}");
            }
        };
        check(raw(&file,&preview,"1.0"),0.5,1.0);
        let out=dir.0.join("export.mp4");
        e.speed=1.25;
        e.export(&out).unwrap();
        check(raw(&out,"anull","0"),0.0,1.25);
    }
}
