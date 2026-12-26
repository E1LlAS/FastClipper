use crate::subs::Phrase;
use std::io::Read;
use std::path::Path;

const LIMIT: u64 = 8*1024*1024;
const MAX_CUES:usize = 25_000;

fn timestamp(text: &str)->Option<f64> {
    let (main,fraction)=text.split_once([',','.'])?;
    if fraction.is_empty() || fraction.len()>3 || !fraction.bytes().all(|b|b.is_ascii_digit()){return None}
    let mut parts = main.rsplit(':');
    let seconds=parts.next()?.parse::<u32>().ok()?;
    let minutes=parts.next()?.parse::<u32>().ok()?;
    let hours=parts.next().unwrap_or("0").parse::<u32>().ok()?;
    if parts.next().is_some() || hours>9999 || seconds>59 || minutes>59{return None}
    Some(f64::from(hours*3600+minutes*60+seconds)+fraction.parse::<f64>().ok()?/10f64.powi(fraction.len() as i32))
}

fn decode(bytes:&[u8])->Result<String,String>{
    if bytes.starts_with(&[255,254]) || bytes.starts_with(&[254,255]) {
        if bytes.len()%2==1{return Err("Файл субтитров повреждён.".into())}
        let little=bytes[0]==255;
        let words=bytes[2..].chunks_exact(2).map(|p|if little{u16::from_le_bytes([p[0],p[1]])}else{u16::from_be_bytes([p[0],p[1]])});
        return std::char::decode_utf16(words).collect::<Result<_,_>>().map_err(|_|"Не удалось прочитать субтитры в UTF-16.".into());
    }
    std::str::from_utf8(bytes).map(|s|s.trim_start_matches('\u{feff}').to_owned())
        .map_err(|_|"Сохрани субтитры в кодировке UTF-8 или UTF-16.".to_string())
}

fn parse(data:&[u8], duration:f64)->Result<Vec<Phrase>,String>{
    let s=decode(data)?.replace("\r\n","\n").replace('\r',"\n");
    if s.contains('\0')||!duration.is_finite()||duration<=0.{return Err("Проверь файл субтитров и длительность видео.".into())}
    let markup=regex::Regex::new(r"(?i)</?(?:b|u|i|v|c|lang|ruby|rt|font)(?:[. \t][^<>]*)?>|<[\d:.]+>").unwrap();
    let mut cues=Vec::new();
    let mut iter=s.lines().map(str::trim).peekable();
    while let Some(mut time)=iter.next(){
        if time.is_empty() {continue}
        if time.starts_with("WEBVTT") {continue}
        if matches!(time.split_whitespace().next(), Some("STYLE"|"REGION"|"NOTE")){
            for line in iter.by_ref(){if line.is_empty(){break}}
            continue
        }
        // An optional cue number or label precedes the interval.
        if !time.contains("-->") && let Some(&next)=iter.peek() && next.contains("-->"){
            time=iter.next().unwrap();
        }
        let Some((a,b))=time.split_once("-->") else{continue};
        let malformed=||format!("Некорректное время в блоке субтитров №{}.",cues.len()+1);
        let t0=timestamp(a.trim()).ok_or_else(malformed)?;
        let t1=b.split_whitespace().next().and_then(timestamp).ok_or_else(malformed)?;
        if t0>=t1{return Err(malformed())}
        let mut lines=Vec::new();
        while let Some(&line)=iter.peek() {
            if line.contains("-->") {break}
            iter.next();
            if line.is_empty(){break}
            lines.push(line);
        }
        if t0>=duration || lines.is_empty(){continue}
        let text=markup.replace_all(&lines.join("\n"),"").trim().replace("&lt;","<")
            .replace("&gt;",">").replace("&nbsp;"," ").replace("&amp;","&");
        if text.is_empty(){continue}
        if text.len()>32_768 || cues.len()>=MAX_CUES {return Err("Слишком большой файл субтитров. Раздели его на части.".into())}
        cues.push(Phrase{t0,t1:t1.min(duration),text});
    }
    if cues.is_empty(){return Err("В пределах ролика нет фраз. Проверь время и формат SRT или WebVTT.".into())}
    cues.sort_by(|a,b|a.t0.total_cmp(&b.t0));
    cues.dedup();
    Ok(cues)
}

pub(super) fn read(file:&Path,duration:f64)->Result<Vec<Phrase>,String>{
    let mut data=Vec::new();
    std::fs::File::open(file).and_then(|f| f.take(LIMIT+1).read_to_end(&mut data)).map_err(|_|"Нет доступа к файлу субтитров.".to_owned())?;
    if data.len() as u64>LIMIT{return Err("Выбери файл субтитров до 8 МБ.".into())}
    parse(&data,duration)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn srt_clamps_sorts_and_preserves_cyrillic(){
        let text="\u{feff}2\r\n00:00:02,430 --> 00:01:00,000\r\nВторая\r\nстрока\r\n\r\n1\r\n00:00:00,250 --> 00:00:01,550\r\n<i>Начало</i>\r\n";
        let cues=parse(text.as_bytes(),5.).unwrap();
        assert_eq!(cues.len(),2);
        assert_eq!(cues[0].text,"Начало");assert_eq!(cues[0].t0,0.25);
        assert_eq!(cues[1].text,"Вторая\nстрока");assert_eq!(cues[1].t1,5.);
    }
    #[test]fn vtt_ignores_styles_notes_and_honors_settings(){
        let text="WEBVTT\n\nNOTE comment\n00:01.100 --> 00:02.500\nне текст\n\nМетка\n00:01.500 --> 00:03.750 align:start\n<v Иван>да &amp; нет</v>\n\n";
        let mut raw=vec![255,254];
        raw.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        let cues=parse(&raw,9.).unwrap();
        assert_eq!(cues, vec![Phrase{t0:1.5,t1:3.75,text:"да & нет".into()}]);
    }
    #[test]fn malformed_or_empty_subtitles_do_not_erase_text(){
        for data in ["", "WEBVTT\n", "03:00.0 --> 03:10.0\nfar", "00:70.250 --> 00:03.000\nbad", "00:00.200 --> 00:00.100\nbad", "unrelated text"]{
            assert!(parse(data.as_bytes(),10.).is_err(),"{data}");
        }
    }
}
