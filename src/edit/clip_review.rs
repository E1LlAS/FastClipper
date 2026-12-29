use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

/// An explicitly limited local thesaurus. It does not infer events absent from the transcript.
const RELATED: &[&[&str]] = &[
    &["испуг", "страх", "страш", "жут", "ужас", "вздрог"],
    &["смея", "смеет", "смеш", "смех", "ржа", "угар", "забав", "хохот"],
    &["побед", "выигр", "одол", "выигрыш", "вин"],
    &["проигр", "пораж", "слив", "луз"],
    &["удив", "неожидан", "шок", "обалд"],
    &["ошиб", "промах", "факап", "оплош"],
];

fn tokens(s: &str) -> Vec<String> {
    s.to_lowercase().replace('ё', "е")
        .split(|c: char| !c.is_alphanumeric()).filter(|t| !t.is_empty()).map(str::to_owned).collect()
}

const QUERY_FILLERS: &[&str] = &["момент", "моменты", "сцена", "сцены", "где", "когда",
    "стример", "по", "имени", "наконец", "найди", "покажи", "пожалуйста", "он", "она", "они", "мы", "это", "было", "была"];
const NEGATION: &[&str] = &["не", "нет", "без", "ни"];
const SENTENCE_BREAK: &str = ".";

fn sentence_tokens(s: &str) -> Vec<String> {
    let mut scoped = Vec::new();
    for sentence in s.split(['.', '!', '?', '…', ';', '\n']) {
        let words = tokens(sentence);
        if !words.is_empty() {
            if !scoped.is_empty() { scoped.push(SENTENCE_BREAK.to_owned()); }
            scoped.extend(words);
        }
    }
    scoped
}

fn negated(words: &[String], i: usize) -> bool {
    words[..i].iter().rev().take(2).take_while(|w| !matches!(w.as_str(), SENTENCE_BREAK | "но" | "зато" | "а"))
        .any(|w| NEGATION.contains(&w.as_str()))
}

fn same_word(a: &str, b: &str) -> bool {
    if a == b { return true; }
    const END: &[&str] = &["а", "я", "у", "ю", "е", "ы", "и", "ом", "ем", "ов", "ев", "ам", "ям", "ах", "ях"];
    let ends = |long: &str, short: &str| short.chars().count() >= 4
        && long.strip_prefix(short).is_some_and(|x| END.contains(&x));
    ends(a,b) || ends(b,a) || END.iter().any(|e1| a.strip_suffix(e1).is_some_and(|stem|
        END.iter().any(|e2| b.strip_suffix(e2).is_some_and(|x| x == stem && x.chars().count() >= 4))))
}

fn term_matches(term: &str, word: &str) -> bool {
    same_word(term,word) || RELATED.iter().find(|topic|topic.iter().any(|k|term.starts_with(k)))
        .is_some_and(|group|group.iter().any(|key|word.starts_with(key)))
}

fn actor_reaction_query(query:&[String]) -> bool {
    query.iter().any(|w| w.starts_with("стример") || w.starts_with("реакци"))
        && query.iter().any(|term| [RELATED[0],RELATED[1],RELATED[4]]
            .iter().any(|g|g.iter().any(|p|term.starts_with(p))))
}

fn asserted_reaction_sentences(phrase:&str) -> impl Iterator<Item = &str> {
    phrase.split_inclusive(['.', '!', '?', '…', ';', '\n']).filter(|sentence| {
        let s=sentence.trim();
        !s.ends_with('?') && !matches!(tokens(s).first().map(String::as_str), Some("если" | "коли"))
    })
}

/// In a query explicitly about the person, quoted dialogue is not evidence
/// of the streamer's own reaction. Leave ordinary quote searches unchanged.
fn unquoted_reaction_phrase<'a>(query: &[String], phrase: &'a str) -> std::borrow::Cow<'a,str> {
    if !actor_reaction_query(query) { return phrase.into(); }
    let mut remaining=String::new();
    let mut copied=0;
    let mut open=None;
    for (pos,c) in phrase.char_indices() {
        if let Some((from,end))=open {
            if c==end {
                remaining.push_str(&phrase[copied..from]);
                remaining.push(' ');
                copied=pos+c.len_utf8();
                open=None;
            }
        } else if let Some(end)=match c { '"' => Some('"'), '«'=>Some('»'), '“'=>Some('”'), '„'=>Some('“'), _=>None } {
            open=Some((pos,end));
        }
    }
    if copied==0 { return phrase.into(); }
    remaining.push_str(&phrase[copied..]);
    remaining.into()
}

fn meaningful(term:&str) -> bool {
    term!=SENTENCE_BREAK && !QUERY_FILLERS.contains(&term) && !NEGATION.contains(&term)
}

fn all_terms_match(q:&[String], p:&[String]) -> bool {
    q.iter().enumerate().filter(|(_,term)|meaningful(term)).all(|(qi,term)| {
        let polarity=negated(q, qi);
        p.iter().enumerate().any(|(pi,word)| negated(p,pi)==polarity && term_matches(term,word))
    })
}

/// Deliberately a local, conservative clause check, not speaker diarization or
/// a general Russian parser. Only explicit contradictory cues block results.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Actor { Streamer, Other }

fn explicit_actor(word: &str) -> Option<Actor> {
    match word {
        "я" | "мне" | "мы" | "нам" | "стример" | "стримерша" => Some(Actor::Streamer),
        // Nominative roles only: e.g. «испугался комментатора» names the cause,
        // not an alternate subject. Third-person pronouns alone are unknown.
        "комментатор" | "комментаторша" | "комментаторы" | "ведущий" | "ведущая" | "ведущие"
        | "зритель" | "зрительница" | "зрители" | "персонаж" | "персонажи"
        | "напарник" | "напарница" | "напарники" | "соперник" | "соперница" | "соперники"
        | "ты" | "вы" => Some(Actor::Other),
        _ => None,
    }
}

fn contrast(word: &str) -> bool {
    matches!(word, "а" | "но" | "зато" | "однако")
}

fn complement(word: &str) -> bool {
    matches!(word, "что" | "будто")
}

fn reaction_clauses(sentence: &str) -> Vec<Vec<String>> {
    let mut clauses = Vec::new();
    for piece in sentence.split([',', ':', '—']) {
        let mut words = tokens(piece).into_iter().peekable();
        let mut clause = Vec::new();
        while let Some(word) = words.next() {
            // Keep conjunctions attached to the following clause, including
            // transcript lines where punctuation was omitted.
            let boundary = contrast(&word) || complement(&word)
                || (word == "и" && words.peek().is_some_and(|w| explicit_actor(w).is_some()));
            if boundary && !clause.is_empty() {
                clauses.push(std::mem::take(&mut clause));
            }
            clause.push(word);
        }
        if !clause.is_empty() { clauses.push(clause); }
    }
    clauses
}

fn reaction_cue(q: &[String], word: &str) -> bool {
    [RELATED[0], RELATED[1], RELATED[4]].iter().any(|group|
        group.iter().any(|prefix| word.starts_with(prefix))
            && q.iter().any(|term| group.iter().any(|prefix| term.starts_with(prefix))))
}

fn explicit_clause_actor(clause: &[String], predicate: Option<usize>) -> Option<Actor> {
    // Look next to the relevant predicate first to handle common inversion.
    // If the local thesaurus has no predicate here, retain explicit roles
    // so the model cannot reintroduce a wrong-speaker-only suggestion.
    if let Some(i) = predicate {
        clause[..i].iter().rev().chain(clause[i + 1..].iter().take(2))
            .find_map(|word| explicit_actor(word))
    } else {
        clause.iter().find_map(|word| explicit_actor(word))
    }
}

fn marks_uncertainty(clause: &[String]) -> bool {
    clause.windows(2).any(|p| matches!((p[0].as_str(), p[1].as_str()),
        ("вряд", "ли") | ("нет", "уверенности") | ("нет", "доказательств")))
        || clause.iter().enumerate().any(|(i, word)| {
            let denied = clause[..i].iter().rev().take(3).take_while(|w|
                matches!(w.as_str(), "не" | "совсем" | "очень" | "полностью"))
                .any(|w| w == "не");
            (word.starts_with("сомнева") && !denied)
                || (denied && matches!(word.as_str(),
                    "думаю" | "думает" | "думаем" | "думают" | "верю" | "верит" | "верят"
                    | "считаю" | "считает" | "считают" | "уверен" | "уверена" | "уверены"
                    | "похоже" | "кажется" | "факт" | "знаю" | "знает" | "знаем"))
        })
}

#[derive(Default)]
struct ReactionEvidence {
    matched: bool,
    admitted_cue: bool,
    contradicted: bool,
    admitted_streamer: bool,
}

fn scoped_reaction_evidence(q: &[String], phrase: &str) -> ReactionEvidence {
    let target_streamer = q.iter().any(|word| word.starts_with("стример"));
    let mut evidence = ReactionEvidence::default();
    for sentence in asserted_reaction_sentences(phrase) {
        let mut actor = None;
        let mut uncertain = false;
        let mut context = Vec::new();
        for clause in reaction_clauses(sentence) {
            let first = &clause[0];
            // Contrast starts a new assertion, but the prior speaker remains
            // the subject until a different one is named. A complement
            // (e.g. «что …») retains the preceding claim's uncertainty.
            if contrast(first) { uncertain = false; }
            let predicate = clause.iter().position(|word| reaction_cue(q, word));
            let subject = target_streamer.then(|| explicit_clause_actor(&clause, predicate)).flatten();
            actor = subject.or(actor);
            uncertain |= marks_uncertainty(&clause);
            if uncertain || actor == Some(Actor::Other) {
                evidence.contradicted = true;
                evidence.matched |= !context.is_empty() && all_terms_match(q, &context);
                context.clear();
            } else {
                evidence.admitted_cue |= predicate.is_some();
                evidence.admitted_streamer |= subject == Some(Actor::Streamer);
                context.extend(clause);
            }
        }
        evidence.matched |= !context.is_empty() && all_terms_match(q, &context);
    }
    evidence
}

pub(crate) fn subtitle_matches(query: &str, phrase: &str) -> bool {
    let q = sentence_tokens(query);
    if q.is_empty() { return true; }
    let scoped=unquoted_reaction_phrase(&q,phrase);
    if actor_reaction_query(&q) {
        scoped_reaction_evidence(&q, &scoped).matched
    } else {
        all_terms_match(&q,&sentence_tokens(&scoped))
    }
}

/// A vector candidate can rescue a synonym the dictionary doesn't know. It
/// should not reintroduce a literal contradiction or a quote we excluded.
fn conflicts_with_query(q:&[String], phrase:&str) -> bool {
    let scoped=unquoted_reaction_phrase(q,phrase);
    let p=sentence_tokens(&scoped);
    if actor_reaction_query(q) {
        let evidence = scoped_reaction_evidence(q, &scoped);
        if !evidence.matched && (all_terms_match(q, &p)
            || (evidence.contradicted && !evidence.admitted_cue && !evidence.admitted_streamer)) {
            return true;
        }
    }
    let raw=matches!(scoped,std::borrow::Cow::Owned(_)).then(||sentence_tokens(phrase));
    q.iter().enumerate().filter(|(_,term)|meaningful(term)).any(|(qi,term)| {
        let polarity=negated(q,qi);
        let same=p.iter().enumerate().any(|(pi,w)|term_matches(term,w) && negated(&p,pi)==polarity);
        !same && (p.iter().any(|w|term_matches(term,w))
            || raw.as_ref().is_some_and(|tokens|tokens.iter().any(|w|term_matches(term,w))))
    })
}

#[test]
fn actor_reaction_search_distinguishes_question_conditional_and_disjoint_evidence() {
    let q = "где стример испугался паука";
    for bad in ["Ты испугался паука?", "Если он испугался паука, поставь паузу.",
        "Вон паук. Я испугался грома."] {
        assert!(!subtitle_matches(q,bad),"{bad}");
        assert!(conflicts_with_query(&sentence_tokens(q),bad),"{bad}");
    }
    assert!(subtitle_matches(q,"Ты испугался паука? Я испугался паука!"));
    assert!(subtitle_matches("испугался паука","Ты испугался паука?"));
}

const SAMPLE_FRAMES: usize = 7;
const PIXELS: usize = 9 * 8;

const FRAME_BYTES: usize = PIXELS * 3;

#[derive(Clone, Copy)]
struct FrameDigest {
    shape: u64,
    color: [u8; 3],
    contrast: u8,
}

fn digest(frame: &[u8]) -> FrameDigest {
    let mut gray = [0u8; PIXELS];
    let mut channel = [0u32;3];
    for (i,pixel) in frame.chunks_exact(3).enumerate() {
        let [r,g,b] = [pixel[0] as u32,pixel[1] as u32,pixel[2] as u32];
        gray[i] = ((77*r + 150*g + 29*b) >> 8) as u8;
        channel[0] += r; channel[1] += g; channel[2] += b;
    }
    let mut shape = 0u64;
    let mut contrast = 0u32;
    for row in gray.chunks_exact(9) {
        for pair in row.windows(2) {
            shape = (shape << 1) | u64::from(pair[0] > pair[1]);
            contrast += u32::from(pair[0].abs_diff(pair[1]));
        }
    }
    FrameDigest { shape, color: channel.map(|v| (v/PIXELS as u32) as u8), contrast: (contrast/64) as u8 }
}

fn similar(a: &[FrameDigest], b: &[FrameDigest]) -> bool {
    if a.len() != SAMPLE_FRAMES || b.len() != SAMPLE_FRAMES { return false; }
    let (mut matched,mut textured) = (0,0);
    for (a,b) in a.iter().zip(b) {
        if (a.shape ^ b.shape).count_ones() <= 7 && (0..3).all(|i| a.color[i].abs_diff(b.color[i]) <= 18) {
            matched += 1;
            if a.contrast >= 7 && b.contrast >= 7 { textured += 1; }
        }
    }
    // A letterbox, uniform title card or black transition alone is not reliable evidence.
    matched >= SAMPLE_FRAMES - 1 && textured >= 3
}

fn thumbnail_hashes(file: &str, duration: f64, output: &Path, stop: &AtomicBool) -> Option<Vec<FrameDigest>> {
    if stop.load(Ordering::Relaxed) || !Path::new(file).is_file() || !(1.0..=180.).contains(&duration) { return None; }
    let out = output.to_str()?;
    let rate = (SAMPLE_FRAMES as f64 + 0.1) / duration;
    let r = crate::ff::run_video_analysis(
        &["-protocol_whitelist", "file", "-threads", "1", "-i", file, "-an", "-sn",
          "-vf", &format!("fps={rate:.8},scale=9:8:flags=area,format=rgb24"),
          "-frames:v", &SAMPLE_FRAMES.to_string(), "-c:v", "rawvideo", "-threads", "1", "-f", "rawvideo", out],
        stop, Duration::from_secs(8),
    );
    if !crate::ff::ok(&r) { return None; }
    let bytes = std::fs::read(output).ok()?;
    (bytes.len() == SAMPLE_FRAMES * FRAME_BYTES).then(|| bytes.chunks_exact(FRAME_BYTES).map(digest).collect())
}

#[derive(Debug, Default)]
pub(crate) struct DuplicateResult {
    pub(crate) matches: Vec<String>,
    pub(crate) unreadable: usize,
}

pub(crate) fn comparable_length(base: f64, candidate: f64) -> bool {
    (1.0..=180.).contains(&base) && (1.0..=180.).contains(&candidate)
        && (candidate-base).abs() <= 1.5_f64.max(base*0.05)
}

/// Compare all nearby-length, aligned local clips; cancellable and non-destructive.
pub(crate) fn find_visual_duplicates(
    source: &(String, f64), candidates: &[(String, String, f64)], stop: &AtomicBool,
    checked: &AtomicUsize,
) -> Result<DuplicateResult, String> {
    let dir = std::env::temp_dir().join(format!("fc_dup_{:016x}", rand::random::<u64>()));
    std::fs::create_dir(&dir).map_err(|_| crate::t("Не удалось создать временную папку."))?;
    let file = dir.join("sample.rgb");
    let result = (|| {
        let baseline = thumbnail_hashes(&source.0, source.1, &file, stop)
            .ok_or(crate::t("Не удалось прочитать кадры текущего клипа."))?;
        let mut result = DuplicateResult::default();
        for (id, path, duration) in candidates.iter().filter(|(_, _, d)| comparable_length(source.1,*d)) {
            if stop.load(Ordering::Relaxed) { return Err(crate::t("Проверка остановлена.")); }
            match thumbnail_hashes(path, *duration, &file, stop) {
                Some(other) if similar(&baseline,&other) => result.matches.push(id.clone()),
                Some(_) => (),
                None => result.unreadable += 1,
            }
            checked.fetch_add(1,Ordering::Relaxed);
        }
        Ok(result)
    })();
    let _ = std::fs::remove_file(file);
    let _ = std::fs::remove_dir(dir);
    result.map_err(str::to_owned)
}

#[test]
#[ignore = "requires FFmpeg"]
fn duplicate_search_checks_candidates_past_the_tenth() {
    let dir=std::env::temp_dir().join(format!("fc_dup_test_{:016x}",rand::random::<u64>()));
    std::fs::create_dir(&dir).unwrap();
    let source=dir.join("source.mp4");
    let other=dir.join("other.mp4");
    for (path,filter) in [(&source,"testsrc2=s=160x90:r=25:d=3"),(&other,"color=green:s=160x90:r=25:d=3")] {
        assert!(crate::ff::ok(&crate::ff::run(&["-f","lavfi","-i",filter,"-c:v","libx264","-preset","ultrafast",path.to_str().unwrap()])));
    }
    let source=source.to_str().unwrap().to_string();
    let other=other.to_str().unwrap().to_string();
    let candidates=(0..11).map(|i|(i.to_string(),if i<10 {other.clone()} else {source.clone()},3.)).collect::<Vec<_>>();
    let checked=AtomicUsize::new(0);
    let found=find_visual_duplicates(&(source,3.),&candidates,&AtomicBool::new(false),&checked).unwrap();
    assert_eq!(found.matches,["10"]);
    assert_eq!(checked.load(Ordering::Relaxed),11);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn subtitle_search_maps_synonyms_but_not_unrelated_phrases() {
    assert!(subtitle_matches("момент, где стример испугался", "Это было страшно!"));
    assert!(!subtitle_matches("момент, где стример испугался", "Победа в матче."));
    assert!(subtitle_matches("западный мост", "Смотрим на западный мост."));
}

#[test]
fn similar_frames_require_structure_color_and_nonflat_evidence() {
    let f = FrameDigest {shape: 0, color: [90,100,110], contrast: 18};
    assert!(similar(&[f;7], &[FrameDigest {shape: 7,color: [95,105,115],..f};7]));
    assert!(!similar(&[f;7], &[FrameDigest {color:[65,120,75],..f};7]));
    assert!(!similar(&[f;7], &[FrameDigest {shape:u64::MAX,..f};7]));
    let flat = FrameDigest {contrast: 0,..f};
    assert!(!similar(&[flat;7], &[flat;7]));
}

#[test]
fn visual_fingerprint_reencodes_rgb_frame_properties() {
    let mut frame = vec![0;FRAME_BYTES];
    for (i,px) in frame.chunks_exact_mut(3).enumerate() {
        if i%2==0 { px.copy_from_slice(&[200,30,120]); }
        else { px.copy_from_slice(&[30,200,120]); }
    }
    let fp = digest(&frame);
    assert_eq!(fp.color,[115,115,120]);
    assert!(fp.contrast > 30);
    assert_ne!(fp.shape, 0);
}

pub(crate) const MAX_SEMANTIC_PHRASES: usize = 240;
// BGE-M3 may score antonyms/negated phrases highly. Keep model suggestions
// conservative and union them with contextual text matches for recall.
pub(crate) const SEMANTIC_MIN_SCORE: f64 = 0.70;

fn cosine(a: &[f64], b: &[f64]) -> Option<f64> {
    if a.len() != b.len() || a.is_empty() || a.len() > 4096 { return None; }
    let (mut aa, mut bb, mut dot) = (0., 0., 0.);
    for (&x,&y) in a.iter().zip(b) {
        aa += x*x; bb += y*y; dot += x*y;
    }
    let d = (aa*bb).sqrt();
    (d > 0. && d.is_finite() && dot.is_finite()).then(|| dot/d)
}

fn rank(query: &[f64], vectors: &[Vec<f64>]) -> Vec<usize> {
    let mut scores: Vec<_> = vectors.iter().enumerate()
        .filter_map(|(i, v)| cosine(query, v).filter(|s| *s >= SEMANTIC_MIN_SCORE).map(|s| (i,s))).collect();
    scores.sort_by(|(ai,a),(bi,b)| b.total_cmp(a).then(ai.cmp(bi)));
    scores.into_iter().take(12).map(|(i,_)| i).collect()
}

pub(crate) const BGE_SETUP: &str = "https://ollama.com/library/bge-m3";

mod ollama_store;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SemanticAvailability { Ready, Offline, OfflineInstalled, Missing, Unregistered }

impl SemanticAvailability {
    pub(crate) fn reason(self) -> Option<&'static str> {
        match self {
            Self::Ready => None,
            Self::Offline => Some(crate::t("Скачай BGE-M3 в разделе «Настройки → Нейросети» или запусти свою Ollama.")),
            Self::OfflineInstalled => Some(crate::t("bge-m3 найдена на диске. Запусти Ollama и проверь снова.")),
            Self::Missing => Some(crate::t("Для поиска по смыслу скачай BGE-M3 в разделе «Настройки → Нейросети».")),
            Self::Unregistered => Some(crate::t("bge-m3 найдена на диске, но запущенный Ollama её не видит. Проверь папку моделей Ollama.")),
        }
    }
    pub(crate) fn offers_install(self) -> bool { self == Self::Missing }
}

#[derive(Default)]
pub(crate) struct SemanticProbe {
    available: Option<(std::time::Instant, SemanticAvailability)>,
    pending:Option<std::sync::mpsc::Receiver<(std::time::Instant,SemanticAvailability)>>,
}
impl SemanticProbe {
    pub(crate) fn poll(&mut self, ctx: &egui::Context, enabled: bool) -> Option<SemanticAvailability> {
        if !crate::store::neural() {return None;}
        if let Some(rx) = &self.pending {
            use std::sync::mpsc::TryRecvError;
            let done = match rx.try_recv() {
                Ok(status) => Some(status),
                Err(TryRecvError::Disconnected)=>Some((std::time::Instant::now(),SemanticAvailability::Offline)),
                Err(TryRecvError::Empty) => None,
            };
            if let Some(status) = done {
                self.pending = None;
                self.available=Some(status);
            }
        }
        let status = self.available.filter(|(at,_)| at.elapsed().as_secs()<20).map(|(_,status)|status);
        if enabled && status.is_none() && self.pending.is_none() {
            let (tx,rx)=std::sync::mpsc::channel();
            let ctx=ctx.clone();
            self.pending=Some(rx);
            if std::thread::Builder::new().name("fc-check-ollama".into()).spawn(move || {
                let status=semantic_availability();
                let _=tx.send((std::time::Instant::now(),status));
                ctx.request_repaint();
            }).is_err() {
                self.pending=None;
                self.available=Some((std::time::Instant::now(),SemanticAvailability::Offline));
            }
        }
        if enabled { ctx.request_repaint_after(Duration::from_secs(20)); }
        status
    }
    pub(crate) fn retry(&mut self) { self.pending=None; self.available=None; }
}

fn bge_available(tags: &str) -> Option<bool> {
    let data: serde_json::Value = serde_json::from_str(tags).ok()?;
    let models = data.get("models")?.as_array()?;
    Some(models.iter().any(|entry| {
        ["remote_host", "remote_model"].iter().all(|key| entry[*key].is_null() || entry[*key].as_str() == Some(""))
            && ["name", "model"].iter().any(|key| matches!(entry.get(key).and_then(|x| x.as_str()), Some("bge-m3" | "bge-m3:latest")))
    }))
}

fn semantic_state(catalog: Option<bool>, installed: bool) -> SemanticAvailability {
    use SemanticAvailability::*;
    match (catalog,installed) {
        (Some(true),_) => Ready,
        (Some(false),true) => Unregistered,
        (Some(false),false) => Missing,
        (None,true) => OfflineInstalled,
        (None,false) => Offline,
    }
}

pub(crate) fn bge_at(port:u16)->Option<bool> {
    let http: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None).max_redirects(0).timeout_global(Some(Duration::from_secs(2))).build().into();
    http.get(format!("http://127.0.0.1:{port}/api/tags")).call().ok().and_then(|mut response| {
        let tags=response.body_mut().with_config().limit(512 * 1024).read_to_string().ok()?;
        bge_available(&tags)
    })
}
pub(crate) fn semantic_availability() -> SemanticAvailability {
    if crate::review::EmbeddingSession::installed() {return SemanticAvailability::Ready}
    let catalog=bge_at(11434);
    let installed = catalog != Some(true) && ollama_store::bge_installed();
    semantic_state(catalog,installed)
}

#[test]
fn ollama_tags_require_exact_local_model() {
    assert_eq!(bge_available(r#"{"models":[{"model":"bge-m3:latest"}]}"#),Some(true));
    assert_eq!(bge_available(r#"{"models":[{"name":"bge-m3"}]}"#),Some(true));
    assert_eq!(bge_available(r#"{"models":[{"name":"bge-m3-other:latest"},{"name":"bge-m3:custom"}]}"#),Some(false));
    assert_eq!(bge_available(r#"{"models":[{"name":"bge-m3:latest","remote_host":"cloud"}]}"#),Some(false));
    assert_eq!(bge_available("malformed"),None);
    assert_eq!(bge_available(r#"{"unrelated":[]}"#),None);
}

#[test]
fn only_a_confirmed_missing_model_shows_the_install_action() {
    use SemanticAvailability::*;
    for (catalog, installed, expected) in [(Some(true),false,Ready), (Some(false),true,Unregistered),
        (Some(false),false,Missing), (None,true,OfflineInstalled),(None,false,Offline)] {
        let state=semantic_state(catalog,installed);
        assert_eq!(state,expected);
        assert_eq!(state.offers_install(),state==Missing);
    }
}

/// This optional provider never enables itself, downloads a model, follows redirects or uses a proxy.
pub(crate) fn semantic_subtitles(query: &str, phrases: &[String]) -> Result<Vec<usize>, String> {
    crate::store::require_neural()?;
    if query.trim().is_empty() || phrases.is_empty() || phrases.len() > MAX_SEMANTIC_PHRASES {
        return Err(crate::t("Для поиска по смыслу выбери клип с 1–240 фразами.").into());
    }
    let http: ureq::Agent = ureq::Agent::config_builder()
        .proxy(None).max_redirects(0).timeout_global(Some(Duration::from_secs(60))).build().into();
    let runtime=crate::review::EmbeddingSession::open(&std::sync::atomic::AtomicBool::new(false))?;
    let mut input: Vec<String> = vec![query.chars().take(400).collect()];
    input.extend(phrases.iter().map(|p| p.chars().take(500).collect::<String>()));
    let mut vectors = Vec::with_capacity(input.len());
    let began = std::time::Instant::now();
    for batch in input.chunks(32) {
        if began.elapsed() >= Duration::from_secs(120) {
            return Err(crate::t("Локальная модель не успела проверить все фразы.").into());
        }
        let _ai = crate::performance::acquire_ai_while(&||began.elapsed()<Duration::from_secs(120))?;
        let mut response = http.post(runtime.url("embed"))
            .send_json(serde_json::json!({"model":"bge-m3:latest", "input":batch, "keep_alive":0, "options":crate::performance::ollama_options()}))
            .map_err(|_| crate::t("Локальный поиск не ответил. Проверь Ollama и bge-m3. Поиск по словам доступен."))?;
        let text = response.body_mut().with_config().limit(2 * 1024 * 1024).read_to_string()
            .map_err(|_| crate::t("Не удалось прочитать ответ локальной модели."))?;
        let decoded: LocalVectors = serde_json::from_str(&text).map_err(|_|crate::t("Неверный ответ локальной модели."))?;
        if decoded.embeddings.len() != batch.len() { return Err(crate::t("Модель вернула неполный результат.").into()); }
        vectors.extend(decoded.embeddings);
    }
    let nearest = rank(&vectors[0], &vectors[1..]);
    Ok(combine_search(query, phrases, nearest))
}

pub(crate) fn combine_search(query: &str, phrases: &[String], nearest: Vec<usize>) -> Vec<usize> {
    let mut result: Vec<usize> = phrases.iter().enumerate()
        .filter_map(|(i, phrase)| subtitle_matches(query, phrase).then_some(i)).collect();
    let q=sentence_tokens(query);
    for i in nearest.into_iter().filter(|&i| i < phrases.len()) {
        if result.len() >= 12 { break; }
        if !result.contains(&i) && !conflicts_with_query(&q,&phrases[i]) { result.push(i); }
    }
    result
}

#[test]
fn semantic_search_never_drops_contextual_matches() {
    let phrases = ["Паук на стене, он вздрогнул!".into(), "Я отскочил и закричал.".into(), "Обычный вечер.".into()];
    assert_eq!(combine_search("момент где стример испугался паука",&phrases,vec![1,1]), [0,1]);
}

#[test]
fn reaction_search_does_not_promote_quotes_or_negation_as_own_response() {
    let phrases: [String;5] = [
        "Персонаж крикнул: «Мне страшно!»".into(),
        "Я не испугался.".into(),
        "Я испугался!".into(),
        "Я отскочил и закричал.".into(),
        "Он сказал: «Это страшно», и я действительно испугался.".into(),
    ];
    let q="момент где стример испугался";
    assert!(!subtitle_matches(q,&phrases[0]));
    assert!(!subtitle_matches(q,&phrases[1]));
    assert!(subtitle_matches("страшно",&phrases[0])); // Literal transcript search is unchanged.
    assert_eq!(combine_search(q,&phrases,vec![0,1,2,3,4]), [2,4,3]);
}

#[test]
fn explicit_streamer_search_keeps_only_the_correct_subject_and_affirmed_claim() {
    let q = "момент где стример испугался паука";
    let phrases = [
        "Стример испугался паука.",
        "Я испугался паука!",
        "Комментатор испугался паука.",
        "Стример рассказывал правила, а комментатор испугался паука.",
        "Не думаю, что стример испугался паука.",
        "Если стример испугался паука, поставь паузу.",
        "Ты испугался паука?",
        "Стример сказал: «Комментатор испугался паука».",
        "Я не испугался паука.",
        "Паук на стене. Я испугался грома.",
    ].map(str::to_owned);
    assert_eq!(combine_search(q, &phrases, vec![]), [0, 1], "local search");
    assert_eq!(combine_search(q, &phrases, (0..phrases.len()).collect()), [0, 1],
        "nearest-neighbor supplementation must not revive contradicted phrases");
}

#[test]
fn streamer_subject_and_uncertainty_are_scoped_to_the_clause() {
    let q = "момент где стример испугался паука";
    for yes in [
        "Я увидел паука и испугался!",
        "Паук на стене, он вздрогнул!",
        "Комментатор ошибся, а я испугался паука.",
        "Комментатор заметил, что стример испугался паука.",
        "Я испугался паука, а комментатор рассмеялся.",
        "Не знаю, о чём говорил комментатор, но я испугался паука.",
        "Я не сразу понял, что стример испугался паука.",
        "Я не сомневаюсь, что стример испугался паука.",
        "Вчера паука испугался стример.",
    ] {
        assert!(subtitle_matches(q, yes), "{yes}");
        assert!(!conflicts_with_query(&sentence_tokens(q), yes), "{yes}");
    }
    for no in [
        "Вчера паука испугался комментатор.",
        "Комментатор увидел паука, он испугался.",
        "Комментатор увидел паука, но всё-таки испугался паука.",
        "Комментатор сказал, что он испугался паука.",
        "Комментатор увидел паука, а я испугался грома.",
        "Стример рассказывал правила и комментатор испугался паука.",
        "Не думаю что стример испугался паука",
        "Не уверен, что стример действительно испугался паука.",
        "Я сомневаюсь, что стример испугался паука.",
        "Мне не кажется, что стример испугался паука.",
        "Вряд ли он испугался паука.",
    ] {
        assert!(!subtitle_matches(q, no), "{no}");
        assert!(conflicts_with_query(&sentence_tokens(q), no), "{no}");
    }
    assert!(subtitle_matches("испугался паука", "Комментатор испугался паука."));
}

#[test]
fn model_suggestions_can_still_add_synonyms_without_explicit_contradiction() {
    let q = "момент где стример испугался";
    let phrases = [
        "Я подскочил и закричал.",
        "Комментатор подскочил и закричал.",
        "Не думаю, что он подскочил и закричал.",
        "Стример испугался комментатора.",
        "Комментатор продолжил эфир. Я подскочил и закричал.",
    ].map(str::to_owned);
    assert_eq!(combine_search(q, &phrases, (0..phrases.len()).collect()), [3, 0, 4]);
}

#[derive(serde::Deserialize)]
struct LocalVectors { embeddings: Vec<Vec<f64>> }

#[test]
fn semantic_ranking_uses_angle_not_vector_magnitude() {
    assert_eq!(rank(&[1.,0.], &[vec![1.,0.5],vec![8.,0.5],vec![0.,6.],vec![-1.,0.],vec![0.,0.],vec![1.]]), [1,0]);
}

#[test]
fn lexical_search_keeps_entities_and_respects_negation() {
    // Each query is evaluated against the same positive and negative examples for both methods.
    let examples = [
        ("момент где стример испугался паука", "Паук на стене, он вздрогнул!", true),
        ("момент где стример испугался паука", "В темноте было жутко", false),
        ("момент где стример испугался паука", "Паук рядом. Не страшно.", false),
        ("западный мост", "У западного завода", false),
        ("западный мост", "Западный мост впереди", true),
        ("матч выиграли", "Мы не выиграли матч", false),
        ("матч выиграли", "Мы победили в матче", true),
        ("не выиграли матч", "Мы не выиграли матч", true),
        ("не выиграли матч", "Мы выиграли матч", false),
        ("босс по имени Маления", "Маления была боссом", true),
        ("босс по имени Маления", "Радан был боссом", false),
        ("наконец он смеялся", "На смене в диспетчерской", false),
        ("стример испугался", "Не знаю. Испугался, конечно.", true),
        ("матч выиграли", "Нет! Мы выиграли матч.", true),
    ];
    let old_matches = |query: &str, phrase: &str| {
        let q = tokens(query);
        let p = tokens(phrase);
        if p.windows(q.len()).any(|w| w == q.as_slice()) { return true; }
        let stock: Vec<_> = RELATED.iter().copied().chain(std::iter::once(&["сме"][..])).collect();
        let topics: Vec<_> = stock.iter().filter(|set| q.iter().any(|w| set.iter().any(|k| w.starts_with(k)))).collect();
        if !topics.is_empty() {
            return topics.iter().all(|set| p.iter().any(|w| set.iter().any(|k| w.starts_with(k))));
        }
        q.iter().all(|w| p.contains(w))
    };
    let mut before = 0;
    let mut after = 0;
    for (query, text, label) in examples {
        before += usize::from(old_matches(query,text) == label);
        let got = subtitle_matches(query,text);
        after += usize::from(got == label);
        eprintln!("{label} | stock={} | contextual={got} | {query} | {text}",old_matches(query,text));
    }
    eprintln!("stock={before}/{} contextual={after}/{}",examples.len(),examples.len());
    assert_eq!(after,examples.len());
}
