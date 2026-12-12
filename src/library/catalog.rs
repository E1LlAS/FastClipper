//! Поисковые строки передаются каталогам только после явного нажатия «Найти».
//! Для Telegram достаточно публичного короткого имени. Ссылки на файлы строим сами.
use super::{digest,download};
use serde_json::Value;
use url::Url;

const TG: &str = "https://stickerapi.sbs/api/telegram";
const GIF_API: &str = "https://api.openverse.org/v1/images/";
const PAGE: usize = 16;
const REACTION_PAGE: usize = 20;

#[derive(Clone, Debug)]
pub(super) struct Entry {
    pub id:String,
    pub title:String,
    pub preview:String,
    pub url:String,
    pub source:String,
    pub info:String,
    pub credit:String,
}
impl Entry {
    pub fn from_item(item:super::Item,tab:usize)->Self {
        let url=item.url(tab,false);
        Self { id:digest(url.as_bytes()),title:item.name.to_owned(),preview:item.url(tab,true),
            url,source:item.source(tab),info:item.name.to_owned(),credit:String::new() }
    }
}

pub(super) struct Page {
    pub entries:Vec<Entry>,
    pub title:String,
    pub next:bool,
    pub source:String,
}

pub(super) fn pack_name(input:&str)->Option<&str> {
    let input=input.trim();
    let name=if input.contains('/') {
        let value=input.strip_prefix("https://").or_else(||input.strip_prefix("http://")).unwrap_or(input);
        let value=value.strip_prefix("t.me/").or_else(||value.strip_prefix("telegram.me/"))
            .or_else(||value.strip_prefix("www.t.me/"))?;
        let path=value.split(['?','#']).next()?.trim_end_matches('/');
        path.strip_prefix("addstickers/").or_else(||path.strip_prefix("addemoji/"))?
    } else {input};
    (name.len()<=64 && name.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && name.bytes().all(|c|c.is_ascii_alphanumeric() || c==b'_')).then_some(name)
}

fn clean(s:&str,n:usize)->String {
    s.chars().filter(|c|!c.is_control() && !matches!(*c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(n).collect::<String>().trim().to_owned()
}

fn file_id(s:&Value)->Option<&str> {
    let id=s.as_str()?;
    (id.len()<=512 && !id.is_empty() && id.bytes().all(|b|b.is_ascii_alphanumeric() || b==b'_' || b==b'-')).then_some(id)
}

fn telegram(data:&Value,name:&str)->Result<Page,String> {
    let emojis=data["stickerType"].as_str()==Some("custom_emoji");
    let kind=if emojis {"Эмодзи"} else {"Стикеры"};
    let path=if emojis {"addemoji"} else {"addstickers"};
    let collection=clean(data["title"].as_str().unwrap_or(name),60);
    let source=format!("https://t.me/{path}/{name}");
    let mut entries=Vec::new();
    if let Some(stickers)=data["stickers"].as_array() {
        for (i,s) in stickers.iter().take(1000).enumerate() {
            let Some(file)=file_id(&s["fileId"]) else {continue};
            let unique=file_id(&s["fileUniqueId"]).unwrap_or(file);
            let preview=file_id(&s["thumbnailFileId"]).unwrap_or(file);
            let emoji=clean(s["emoji"].as_str().unwrap_or(""),12);
            let fmt=if s["isAnimated"]==true {"TGS"} else if s["isVideo"]==true {"WebM"} else {"WebP"};
            let title=format!("{emoji}  #{}",i+1).trim().to_owned();
            entries.push(Entry { id:digest(format!("tg-{unique}").as_bytes()),
                preview:format!("{TG}/file/{preview}/preview"),url:format!("{TG}/file/{file}/download"),
                title,source:source.clone(),info:format!("{collection} · {fmt} · №{}",i+1),credit:String::new() });
        }
    }
    if entries.is_empty() {return Err("Нет доступных файлов. Проверь публичную ссылку на набор Telegram.".into());}
    Ok(Page {title:format!("{kind} · {collection} · {}",entries.len()), entries,next:false,source})
}

pub(super) fn giphy(query:&str)->String {
    let mut url=Url::parse("https://giphy.com/search/").unwrap();
    let query=query.split_whitespace().collect::<Vec<_>>().join("-");
    if !query.is_empty() { url.path_segments_mut().unwrap().pop_if_empty().push(&query); }
    url.to_string()
}

// В Wikimedia большинство популярных тегов на английском. Для частых реакций
// используем короткий словарь, остальные запросы передаются как введены.
fn keyword(query:&str)->String {
    let lower=query.trim().to_lowercase();
    let word=match lower.as_str() {
        "кот"|"котик"|"котики"|"котёнок"|"котенок"|"котята"|"кошка"|"кошки"|"коты"=>"cat",
        "собака"|"собаки"|"пёс"|"пес"|"собачка"|"пёсик"|"песик"=>"dog",
        "огонь"|"пламя"=>"fire",
        "танец"|"танцы"|"танцует"|"танцуют"=>"dance",
        "смех"|"ржёт"|"ржет"|"смешно"|"смеётся"|"смеется"|"смеются"|"хаха"=>"laugh",
        "сердце"|"сердечко"=>"heart",
        "деньги"|"бабки"=>"money",
        "взрыв"=>"explosion",
        "любовь"=>"love",
        "радость"|"счастье"=>"happy",
        "грусть"|"грустно"=>"sad",
        "глаза"=>"eyes",
        "плачет"|"слезы"|"слёзы"=>"cry",
        "аплодисменты"|"хлопает"=>"clapping",
        "удивление"|"шок"=>"surprise",
        "праздник"|"конфетти"=>"confetti",
        "мем"|"мемы"=>"meme",
        "снег"=>"snow",
        "стрелка"=>"arrow",
        _=>query.trim(),
    };
    word.to_owned()
}

fn web(value:&Value,host:&str)->Option<String> {
    let url=Url::parse(value.as_str()?).ok()?;
    (url.scheme()=="https" && url.host_str()==Some(host) && url.username().is_empty()
        && url.password().is_none() && url.port().is_none()).then(||url.to_string())
}

fn gif_set(data:&Value,page:usize,size:usize)->Result<Page,String> {
    let mut entries=Vec::new();
    for row in data["results"].as_array().ok_or("Каталог GIF временно недоступен.")?.iter().take(size) {
        if row["mature"]==true || row["filetype"]!="gif" || row["filesize"].as_u64().unwrap_or(0)>super::MAX_BYTES { continue; }
        let Some(url)=web(&row["url"],"upload.wikimedia.org") else {continue};
        if !url.starts_with("https://upload.wikimedia.org/wikipedia/commons/") {continue;}
        let Some(source)=web(&row["foreign_landing_url"],"commons.wikimedia.org") else {continue};
        // Для небольших GIF доступ к оригиналу быстрее двойного запроса при HTTP 424 у Openverse.
        let preview=if row["filesize"].as_u64().is_some_and(|size|size<=2_800_000) {
            url.clone()
        } else {
            web(&row["thumbnail"],"api.openverse.org")
                .filter(|s|s.starts_with(GIF_API) && s.ends_with("/thumb/")).unwrap_or_else(||url.clone())
        };
        let title=clean(row["title"].as_str().unwrap_or("GIF"),80);
        let creator=clean(row["creator"].as_str().unwrap_or(""),70);
        let license=clean(row["license"].as_str().unwrap_or_default(),12).to_uppercase();
        if !matches!(license.as_str(),"BY"|"BY-SA"|"CC0"|"PDM"|"BY-NC"|"BY-NC-SA") {continue;}
        let version=clean(row["license_version"].as_str().unwrap_or(""),6);
        let prefix=if license.starts_with("BY") {"CC "} else {""};
        let license_link=web(&row["license_url"],"creativecommons.org").unwrap_or_default();
        let info=format!("{title} · {creator} · {prefix}{license} {version}");
        let credit=format!("{info}\n{source}\n{license_link}");
        entries.push(Entry{id:digest(url.as_bytes()),url,preview,title,source,info,credit});
    }
    Ok(Page {title:format!("Openverse · стр. {page}"),entries,
        next:page<(data["page_count"].as_u64().unwrap_or(0) as usize).min(10),source:"https://openverse.org/".into()})
}

// В названиях Wikimedia CAT бывает частью названия томографии, команды или карты.
// Строгий отбор только для коротких запросов реакций. «Cat scan» ищем как введено.
fn reaction_words(term:&str)->Option<&'static [&'static str]> {
    Some(match term {
        "cat"=>&["cat","cats","kitty","kitten","kittens","кот","кошка","коты"],
        "dog"=>&["dog","dogs","puppy","puppies","doggo","пёс","пес","собака"],
        "dance"=>&["dance","dances","dancing","dancer","dancers","танец","танцы"],
        "laugh"=>&["laugh","laughs","laughing","laughter","смех"],
        _=>return None,
    })
}

fn reaction_rank(title:&str,terms:&[&str])->Option<u8> {
    let lower=title.to_lowercase();
    let words:Vec<_>=lower.split(|c:char|!c.is_alphanumeric()).filter(|s|!s.is_empty()).collect();
    if !words.iter().any(|w|terms.contains(w)) {return None;}
    if words.iter().any(|&w|matches!(w,
        "scan"|"scans"|"ct"|"mri"|"ultrasound"|"echocardiography"|"doppler"|"tomography"|
        "cardiomyopathy"|"xray"|"узи"|"мрт"|"томография"|"диаграмма"|"схема"|
        "schrödinger"|"schrodinger"|"quantum"|"state"|"gravitational"|"curve"|"physics"|
        "map"|"diagram"|"schema"|"research"|"mechanism"|"retroreflector"|"architecture"|
        "wikidata"|"query"|"command"|"googleocr"|"menu"|"logo"|"wordmark"|"ports"|
        "portrait"|"programme"|"panography"|"print"|"thong"|"porn"|"sex"|"abuse"
    )) {return None;}
    if words.windows(3).any(|w|w==["wikimedia","giphy","stickers"]) {return Some(0);}
    let reaction=words.iter().any(|&w|matches!(w,
        "animated"|"sticker"|"cartoon"|"reaction"|"meme"|"smiley"|"funny"|"emoji"|
        "kneading"|"sleeping"|"wiggling"|"petting"|"spinning"|"walking"|"running"|
        "jumping"|"playing"|"fall"|"laughing"|"dancing"|"crying"|"smiling"|"drink"
    ));
    if reaction {Some(1)} else if words.len()<=6 {Some(2)} else {Some(3)}
}

fn gif_search(term:&str,page:usize,mut fetch:impl FnMut(usize,usize)->Result<Page,String>)->Result<Page,String> {
    let lower=term.to_lowercase();
    let Some(terms)=reaction_words(&lower) else {
        let mut results=fetch(page,PAGE)?;
        results.entries.sort_by_key(|e|{
            let name=e.title.to_lowercase().replace(['-','_']," ");
            if name.contains("wikimedia giphy stickers") {0}
            else if name.starts_with(&lower) || name.ends_with(&lower) || name.split_whitespace().count()<=3 {1}
            else {2}
        });
        return Ok(results);
    };
    // У анонимного запроса до 20 элементов. Страницы интерфейса 1, 2, … читают пары 1–2, 3–4, …
    let first=page.saturating_mul(2).saturating_sub(1);
    let mut results=fetch(first,REACTION_PAGE)?;
    results.title=format!("Openverse · стр. {page}");
    if results.next {
        match fetch(first+1,REACTION_PAGE) {
            Ok(second)=>{
                results.entries.extend(second.entries);
                results.next=second.next;
            }
            Err(_)=>{
                results.title.push_str(" · загружена часть результатов");
                results.next=false;
            }
        }
    }
    let mut seen=std::collections::HashSet::new();
    let mut ranked:Vec<_>=results.entries.into_iter().filter_map(|entry|{
        let rank=reaction_rank(&entry.title,terms)?;
        seen.insert(entry.id.clone()).then_some((rank,entry))
    }).collect();
    ranked.sort_by_key(|(rank,_)|*rank);
    results.entries=ranked.into_iter().map(|(_,entry)|entry).collect();
    Ok(results)
}

pub(super) fn lookup(tab:usize,query:&str,page:usize)->Result<Page,String> {
    if tab==2 {
        let name=pack_name(query).ok_or("Вставь ссылку t.me/addstickers/… или t.me/addemoji/…")?;
        let raw=download(&format!("{TG}/stickers/{name}")).map_err(|why|format!("Не удалось открыть набор. {why}"))?;
        let data=serde_json::from_slice(&raw).map_err(|_|"Каталог Telegram вернул неожиданный ответ.")?;
        telegram(&data,name)
    } else if tab==0 && !query.trim().is_empty() {
        let term=keyword(query);
        gif_search(&term,page,|number,size|{
            let mut url=Url::parse(GIF_API).unwrap();
            url.query_pairs_mut().append_pair("q",&term).append_pair("extension","gif")
                .append_pair("source","wikimedia").append_pair("mature","false").append_pair("license_type","modification")
                .append_pair("page_size",&size.to_string()).append_pair("page",&number.to_string());
            let data=download(url.as_str())?;
            let data:Value=serde_json::from_slice(&data).map_err(|_|"Не получилось прочитать ответ Openverse.")?;
            gif_set(&data,number,size)
        })
    } else {Err("Введи запрос для поиска.".into())}
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn public_links_only() {
        for s in ["https://t.me/addstickers/Animals","t.me/addemoji/Animals?ref=test","Animals","https://telegram.me/addstickers/Animals/"] {
            assert_eq!(pack_name(s),Some("Animals"));
        }
        for s in ["","t.me/addemoji/","t.me/bot","t.me/addstickers/a/b","https://not-t.me/addstickers/a","../a","a%2fb"] {
            assert!(pack_name(s).is_none());
        }
        assert_eq!(giphy("funny cat"),"https://giphy.com/search/funny-cat");
        assert_eq!(keyword("Кот"),"cat");
        let data=serde_json::json!({"stickerType":"custom_emoji","stickers":[
            {"fileId":"valid_id-1","isAnimated":true,"download":"https://wrong.test/"},
            {"fileId":"../../../bad"}]});
        let p=telegram(&data,"Demo").unwrap();
        assert_eq!(p.entries.len(),1);
        assert!(p.source.ends_with("/addemoji/Demo"));
        assert_eq!(p.entries[0].url,"https://stickerapi.sbs/api/telegram/file/valid_id-1/download");
    }
    #[test]
    fn gif_results_exclude_non_gifs_foreign_hosts_and_mature_media() {
        let row=serde_json::json!({"url":"https://upload.wikimedia.org/wikipedia/commons/a/a.gif",
            "foreign_landing_url":"https://commons.wikimedia.org/wiki/File:a.gif","filetype":"gif","license":"by"});
        let mut mature=row.clone(); mature["mature"]=true.into();
        let mut other=row.clone(); other["url"]="https://example.org/a.gif".into();
        let mut jpg=row.clone(); jpg["filetype"]="jpg".into();
        let data=serde_json::json!({"results":[mature,other,jpg,row],"page_count":2});
        let hits=gif_set(&data,1,PAGE).unwrap();
        assert_eq!(hits.entries.len(),1);
        assert!(hits.next);
        assert!(hits.entries[0].credit.contains("CC BY"));
    }

    fn fixture(number:usize,page_count:usize,titles:&[&str])->Page {
        let rows:Vec<_>=titles.iter().map(|title|{
            let id=digest(title.as_bytes());
            serde_json::json!({"title":title,"filetype":"gif","license":"by-sa","creator":"Author",
                "url":format!("https://upload.wikimedia.org/wikipedia/commons/a/{id}.gif"),
                "foreign_landing_url":format!("https://commons.wikimedia.org/wiki/File:{id}.gif")})
        }).collect();
        gif_set(&serde_json::json!({"results":rows,"page_count":page_count}),number,REACTION_PAGE).unwrap()
    }

    #[test]
    fn reaction_search_ranks_whole_words_and_keeps_credits() {
        let mut calls=Vec::new();
        let hits=gif_search(&keyword("кот"),1,|page,size|{
            calls.push((page,size));
            Ok(if page==1 {
                fixture(page,5,&["Cat scan GIF","Cat-example-command","Arnold's Cat Map animation",
                    "Echocardiography in a domestic cat","Wigner function of a Schrödinger cat state",
                    "Cathedral","Thai cat","Sleeping-cat"])
            } else {
                fixture(page,5,&["Sleeping-cat","Cat Laptop - Idil Keysan - Wikimedia Giphy stickers 2019",
                    "Cartoon Cat Running","Wikidata Query - Edit cats","File:GoogleOCR cat 1.gif"])
            })
        }).unwrap();
        assert_eq!(calls,[(1,20),(2,20)]);
        assert!(hits.next);
        assert_eq!(hits.entries.iter().map(|e|e.title.as_str()).collect::<Vec<_>>(),[
            "Cat Laptop - Idil Keysan - Wikimedia Giphy stickers 2019","Sleeping-cat","Cartoon Cat Running","Thai cat"]);
        assert!(hits.entries[0].credit.contains("Author · CC BY-SA"));
        assert!(hits.entries[0].credit.contains("https://commons.wikimedia.org/"));
    }

    #[test]
    fn reaction_pages_do_not_overlap_or_skip_last_page() {
        for (term,valid,irrelevant) in [("пёс","Dog wiggling tail","Feed dog mechanism"),
            ("танцы","Dancing men 2","Dancing gravitational field"),
            ("смех","A man laughing","Laughpoint")] {
            let mut calls=Vec::new();
            let hits=gif_search(&keyword(term),2,|page,size|{
                calls.push((page,size));
                Ok(fixture(page,3,&[irrelevant,valid]))
            }).unwrap();
            assert_eq!(calls,[(3,20)]);
            assert_eq!(hits.title,"Openverse · стр. 2");
            assert!(!hits.next);
            assert_eq!(hits.entries.len(),1);
            assert_eq!(hits.entries[0].title,valid);
        }
        let partial=gif_search("cat",1,|page,_|if page==1 {Ok(fixture(1,2,&["Cat paws kneading"]))}
            else {Err("HTTP 429".into())}).unwrap();
        assert_eq!(partial.entries.len(),1);
        assert!(!partial.next);
        assert!(partial.title.contains("часть"));
    }

    #[test]
    fn custom_queries_keep_original_search_and_paging() {
        for term in ["cat scan","УЗИ","Giphy stickers","space"] {
            let hits=gif_search(term,2,|page,size|{
                assert_eq!((page,size),(2,16));
                Ok(fixture(page,3,&["Cat scan GIF","Wikimedia Giphy stickers 2019"]))
            }).unwrap();
            assert!(hits.next);
            assert_eq!(hits.entries.len(),2);
            assert_eq!(hits.entries[0].title,"Wikimedia Giphy stickers 2019");
        }
    }
}
