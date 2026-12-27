//! Проверяем целое слово. Поиск подстрок здесь заглушил бы «страхуй», «рубля» и «команда».
use crate::subs::Word;
use std::sync::LazyLock;

// Ветви с продуктивным корнем разрешают и женские формы, и глаголы с приставками.
// У неоднозначных корней перечисляем окончания: «хулиган», «бляшка», «сучок» и т.п.
static TERM: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?ix)\A(?:
    (?:а|о|на|ни|не|по|до|за|вы|про|от|раз|об|при|под|пере|без|в|с)?
        ху(?:[йеяёюи][а-яё]*|ли|ле|ль|ля)
  | (?:на|по|до|за|от|ни|не|о|а|про|при|вы)?хер(?:[ауе]|ом|ь|н[а-яё]+|ов[а-яё]*|е[тлвюшмй][а-яё]*)?
  | (?:бля(?:д[а-яё]*|т(?:ь|ск[а-яё]*|ин[а-яё]*|ств[а-яё]*|ься)?)?|блеать|бл[еэ]ть|бляхамуха|(?:про|вы|за)бляд[а-яё]*)
  | (?:до|за|на|от|ото|раз|рас|по|про|вы|пере|у|под|подо|с[ъь]|об|в[ъь]|при|из|о|вз|вне|невы|недо|долбо|долба|трахо|зло|мозго|сказко|звездо|ху[ея]|пиздо|муда|суко|со|не|ни)?[ъь]?[её]б[а-яё]*
  | [вс][её]б(?:ал[а-яё]*|ан[ауоы]|ись|уч[а-яё]+|ат[а-яё]+|нут[а-яё]*)
  | [её]пт[а-яё]*|[её]прст|[её]б?твоюмать
  | (?:до|за|на|от|раз|по|про|вы|пере|у|под|с|об|в|при|из|ис|рас|о|три|одно|звездо|жопо|долбо)?
        (?:п[иеё][зс]д[а-яё]*|пизец|пипец)
  | (?:за|про|вы|от|на|пере|об|под|по|до)?манд(?:а|ы|у|е|ой|ою|ищ[а-яё]*|авош[а-яё]*|юк[а-яё]*)
  | (?:члено|писько)сос[а-яё]*
  | муд(?:ак[а-яё]*|ач[а-яё]*|ацк[а-яё]*|ил[а-яё]*|озвон[а-яё]*|ищ[а-яё]*|ень|н(?:я|ю|[её]м|е|и|ей|ям|ями|ях))
  | сук(?:а|и|у|е|ой|ою|ами|ам|ах|ин[а-яё]*)
  | суч(?:к[а-яё]+|ар[а-яё]+|[оёе]н[а-яё]+|ий|ья|ье|ьи|ьих|ьим|атин[а-яё]*)
  | г[ао]ндон[а-яё]*|п[ие]д(?:[оа]р[а-яё]*|ераст[а-яё]*|рил[а-яё]*|ик(?:а|и|у|ом|ов|ам|ами|ах)?)
  | (?:вы|у|за|при)блюд(?:ок|к[а-яё]*|оч[а-яё]*|ин[а-яё]*)
  | шлюх[а-яё]*|шлюш[а-яё]*|шалав[а-яё]*|залуп[а-яё]*|мраз(?:ь|и|ью|ей|ям|ями|ях|от[а-яё]+|ин[а-яё]+)
  | чмо(?:ш[а-яё]+|р[а-яё]+)?|сволоч(?:ь|и|ей|ью|ам|ами|ах|уг[а-яё]*|н[а-яё]*)
  | (?:за|на|вы|по|об|про|до)?(?:г[оа]вн[а-яё]+|дерьм[а-яё]+|дроч[а-яё]*)
  | (?:за|на|вы|по|обо|про|до|у|под|пере|о|при)?сра(?:[тнлчш][а-яё]*|к[а-яё]*)
  | (?:руко|криво|толсто|голо|хитро|тупо)?жоп[а-яё]*
  | (?:mother|bull)?fuck(?:s|ing|in|ed|er|ers|head|inghell)?|(?:bull|dip|horse)?shit(?:s|ty|ting|head)?
  | bitch(?:es|y)?|assholes?|bastards?|cunts?|blya(?:d|t|th|tь)?|suka|cyka|pizd(?:a|ec|ets)
  | (?:na|po|ni|za)?(?:h|x|kh)u(?:y|i|j)(?:nya|nia|na|ni|nu|nyu)?|(?:za|na)?ebat
)\z").unwrap());

// Маска должна оставлять узнаваемый корень или окончание. Пара звёздочек
// сама по себе и короткие шаблоны вроде «*ать» слишком неоднозначны.
static MASKED: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?x)\A(?:
    (?:по|до|о|а|за|на|ни|не)?
        (?:х\*[йеяёюи][а-яё]*|х\*н(?:я|е|и|й|ю|ей|ёй|ями|ям|ях)|ху\*(?:н[а-яё]+|л[а-яё]+)?|\*уй[а-яё]*)
  | (?:за|на|от|раз|про|вы|по|при|до|съ|объ|подъ|долбо)?
        (?:п\*зд[а-яё]*|пи\*д[а-яё]*|п(?:и|из)?\*(?:дец|да|ец|ца|еть|ат[а-яё]+|ц)|\*изд[а-яё]*
        |[её]\*(?:ать|ть|ан[а-яё]+|ал[а-яё]*|уч[а-яё]+|ись|ёт)|\*б(?:ать|ан[а-яё]+|ал[а-яё]*|уч[а-яё]+))
  | б\*я(?:дь|ть)?|б(?:л|ля)?\*(?:дь|ть|дский|тский)|бл\*ь|\*ля(?:дь|ть)
  | с\*к[аеиу]|су\*а|\*ука|м\*дак[а-яё]*|п\*дор[а-яё]*|г\*вн[а-яё]*
  | f\*ck[а-яa-z]*|sh\*t|b\*tch
)\z").unwrap());

fn separator(c: char) -> bool {
    !c.is_alphanumeric() && !matches!(c, '*' | '＊' | '•' | '@' | '\u{301}' | '\u{308}' | '\u{200b}' | '\u{ad}')
}

fn normalized(s: &str) -> String {
    let cyrillic = s.chars().any(|c| matches!(c, 'А'..='я'|'Ё'|'ё'));
    let mut out = String::with_capacity(s.len());
    let mut prev = None;
    for mut c in s.chars().flat_map(char::to_lowercase) {
        if matches!(c, '\u{301}' | '\u{308}' | '\u{200b}' | '\u{ad}') { continue; }
        if matches!(c, '＊' | '•') { c = '*'; }
        if cyrillic {
            c = match c {
                'a' | '@' => 'а', 'e' => 'е', 'x' => 'х', 'y' => 'у', 'k' => 'к',
                'o' | '0' => 'о', 'c' => 'с', 'p' => 'р', 't' => 'т', 'm' => 'м',
                'h' => 'н', 'u' | 'і' | 'i' => 'и', '3' => 'з', '6' => 'б', '9' => 'я', _ => c
            };
        }
        if prev != Some(c) { out.push(c); }
        prev = Some(c);
    }
    out
}

fn atom(raw: &str) -> bool {
    if TERM.is_match(raw) { return true; }
    if raw.chars().all(|c| matches!(c,'а'..='я'|'ё')) {
        let repeated = raw.chars().zip(raw.chars().skip(1)).any(|(a,b)| a==b);
        if !repeated { return false; }
    }
    let text = normalized(raw);
    TERM.is_match(text.trim_matches('*')) || (text.contains('*') && MASKED.is_match(&text))
}

static ORDINARY: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?ix)\A(?:
    (?:за|под|пере|подза)?страхуй(?:те|ся|тесь)?
  | (?:ру|кора|гра|ду|са)бля|бляш(?:ка|ки|ку|ке|кой|ек)
  | (?:оскор|потре|употре|злоупотре|рассла|осла|углу|истре)блять
)\z").unwrap());

/// Модель иногда отдельно выдаёт окончание «рубля» или «страхуй».
pub(super) fn neutral_split(words: &[Word], i: usize) -> bool {
    let word = &words[i];
    let raw = word.text.trim_matches(separator);
    if !matches!(raw.to_lowercase().as_str(), "бля" | "блять" | "хуй" | "хуйся" | "хуйте" | "хуйтесь") { return false; }
    let near = |a: &Word, b: &Word| {
        b.t0 >= a.t0 && b.t0-a.t1 <= 0.12 + 1e-9 && !a.text.ends_with(['.', ',', '!', '?', ':', ';'])
            && ORDINARY.is_match(&format!("{}{}", a.text.trim_matches(separator), b.text.trim_matches(separator)))
    };
    (i > 0 && near(&words[i-1], word)) || words.get(i+1).is_some_and(|next| near(word,next))
}

pub(crate) fn explicit(raw: &str) -> bool {
    let raw = raw.trim_matches(separator);
    if raw.is_empty() { return false; }
    if !raw.contains(separator) { return atom(raw); }
    // У одного Word могут быть части через дефис и несколько слов после пунктуации.
    // Соединяем только буквы внутри токена, не ищем совпадения внутри обычных слов.
    let merged: String = raw.chars().filter(|&c| !separator(c)).collect();
    let first = raw.split(separator).next().unwrap_or("");
    if (!raw.contains(char::is_whitespace) || START.is_match(first) || first.chars().count()==1)
        && atom(&merged) { return true; }
    if ORDINARY.is_match(&merged) { return false; }
    raw.split(separator).filter(|s| !s.is_empty()).any(|s| atom(s) || crate::user_words::matches(s))
}

// Присоединяем только ожидаемые обрывки. Иначе после «бля» целиком
// заглушались бы ещё несколько совершенно самостоятельных слов.
static START: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?ix)\A(?:
    (?:до|за|на|от|раз|по|про|вы|пере|у|под|съ|объ|въ|при|изъ|не|ни|о|а|подъ)?
        (?:ху|хуй|хуйн|пи|пиз|пизд|пизде|[её]б|[её]ба|[её]бан)
  | (?:за|объ|въ|разъ|съ|подъ|пере|вы|на)?[её]
  | х|п|б|бл|бля|блят|бляд|су|суч|муд|муда|долбо|пид|пидо|ганд|гонд|гов|дерь|fu|fuc|shi
)\z").unwrap());

pub(super) fn joined_words(words: &[Word]) -> Option<&[Word]> {
    let first = &words[0];
    let raw = first.text.trim_matches(separator);
    if raw.is_empty() || (!first.text.ends_with('-') && !START.is_match(raw)) { return None; }
    let mut text = normalized(raw);
    let mut prev = first;
    let mut found = None;
    for (i,next) in words.iter().enumerate().skip(1).take(4) {
        if !(next.t1 > next.t0 && next.t0 >= prev.t0 && next.t1 >= prev.t1
            && next.t0 - prev.t1 <= 0.12 + 1e-9 && next.t1 - first.t0 <= 1.5)
            || prev.text.trim_end().ends_with(['.', ',', '!', '?', ':', ';']) { break; }
        let piece = next.text.trim_matches(separator);
        if matches!(next.text.trim(), "-"|"–"|"—"|"‑") {
            prev = next;
            continue;
        }
        if piece.is_empty() || piece.contains(separator) { break; }
        let part = normalized(piece);
        if text.ends_with("хуй") && !matches!(part.as_str(),
            "н"|"ня"|"ни"|"ню"|"не"|"ней"|"нёй"|"ням"|"нями"|"нях"|"ло") { break; }
        if text.ends_with(['е','ё']) && part.starts_with('б') && part != "б" &&
            !["ба","бе","бё","би","бл","бн","бу","быва","бя"].iter().any(|&p|part.starts_with(p)) { break; }
        if atom(&text) && !matches!(part.as_str(),
            "н"|"ня"|"ни"|"ню"|"не"|"ней"|"нёй"|"ням"|"нями"|"нях"|"я"|"ю"|"и"|"ей"|"ёй"|
            "ло"|"ла"|"ть"|"дь"|"ь"|"ец"|"ц"|"ать"|"аный"|"аная"|"аное"|"ный"|"ная"|"ное"|"ый"|"ая"|"ое") {
            break;
        }
        text.push_str(&part);
        if atom(&text) || crate::user_words::matches(&text) { found = Some(&words[..=i]); }
        if !START.is_match(&text) { break; }
        prev = next;
    }
    found
}
