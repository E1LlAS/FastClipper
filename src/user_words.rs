//! Личные дополнения к словарю. Только слова и явные окончания со звёздочкой.
//! Новые правила применяются к подсказкам, уже сделанные правки не меняются.
use crate::{store, w::{self, Kind, Pal}};
use std::{collections::HashSet, io, path::Path, sync::{LazyLock, RwLock}};

#[derive(Default)]
struct List {
    exact: HashSet<String>,
    stems: HashSet<String>,
    lines: Vec<String>,
}

fn norm(s: &str) -> String {
    s.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase().replace('ё', "е")
}

impl List {
    fn parse(text: &str) -> Result<Self, &'static str> {
        let mut list=List::default();
        for token in text.split(|c: char| c.is_whitespace() || c==',' || c==';').filter(|v|!v.is_empty()) {
            let raw=token.strip_suffix('*').unwrap_or(token);
            let stem=raw!=token;
            if raw.is_empty() || !raw.chars().all(|c| c.is_alphanumeric() || c=='-' || c=='\'' || c=='_') {
                return Err("Напиши слова через запятую. Звёздочку можно ставить только в конце.");
            }
            let word=norm(raw);
            if word.is_empty() || word.chars().count()>80 {return Err("Проверь слова. В одном слове может быть до 80 букв.");}
            if stem && word.chars().filter(|c| c.is_alphanumeric()).count()<3 {
                return Err("Перед * нужно хотя бы три буквы, иначе совпадений будет слишком много.");
            }
            let added=if stem {list.stems.insert(word)} else {list.exact.insert(word)};
            if added {list.lines.push(token.to_lowercase());}
        }
        Ok(list)
    }

    fn has(&self, raw: &str) -> bool {
        if self.lines.is_empty() {return false;}
        let word=norm(raw);
        if self.exact.contains(&word) {return true;}
        if self.stems.is_empty() {return false;}
        word.char_indices().skip(3).map(|(i,_)|i).chain([word.len()]).any(|len|self.stems.contains(&word[..len]))
    }

    fn read(path: &Path) -> Result<Self, String> {
        match std::fs::read(path) {
            Ok(raw) => {
                let v: Vec<String>=serde_json::from_slice(&raw).map_err(|_| "Не удалось прочитать список. Проверь файл словаря.")?;
                Self::parse(&v.join("\n")).map_err(str::to_owned)
            }
            Err(e) if e.kind()==io::ErrorKind::NotFound=>Ok(Self::default()),
            Err(e)=>Err(store::disk_hint(&e))
        }
    }
}

fn file() -> std::path::PathBuf {store::app_dir().join("censor-words.json")}

static CURRENT: LazyLock<RwLock<Result<List,String>>>=LazyLock::new(||RwLock::new(List::read(&file())));

use std::sync::atomic::{AtomicU64, Ordering};
static REVISION: AtomicU64 = AtomicU64::new(0);
pub fn revision() -> u64 { REVISION.load(Ordering::Acquire) }

pub fn matches(token:&str) -> bool {
    CURRENT.read().unwrap_or_else(|e|e.into_inner()).as_ref().is_ok_and(|list|list.has(token))
}

#[derive(Clone,Default)]
struct Form { draft:String, saved:String, error:String }

pub fn controls(ui:&mut egui::Ui,p:&Pal) {
    let count=CURRENT.read().unwrap_or_else(|e|e.into_inner()).as_ref().map(|list|list.lines.len()).unwrap_or_default();
    let label=if count==0 {crate::t("Свои слова для сигнала").into()} else {crate::tf!("Свои слова для сигнала · {count}")};
    egui::CollapsingHeader::new(egui::RichText::new(label).font(w::fb(w::T_TEXT)).color(p.text))
        .id_salt("personal-word-list").show(ui,|ui|{
            let id=ui.make_persistent_id("personal-word-list-edit");
            let mut form=ui.data_mut(|d|d.get_temp::<Form>(id)).unwrap_or_else(||{
                match &*CURRENT.read().unwrap_or_else(|e|e.into_inner()) {
                    Ok(list)=>{let saved=list.lines.join(", ");Form{draft:saved.clone(),saved,..Default::default()}},
                    Err(error)=>Form{error:error.clone(),..Default::default()}
                }
            });
            w::wrap(ui,p,crate::t("Через запятую или с новой строки. Например, спойлер* скроет «спойлер» и «спойлеры»."),w::T_HINT,true);
            if crate::w::edit_field(ui,p,true,egui::TextEdit::multiline(&mut form.draft).desired_rows(3).desired_width(ui.available_width())
                .hint_text(crate::t("Слово или начало слова со *"))).changed() {form.error.clear();}
            let dirty=form.saved!=form.draft;
            ui.horizontal_wrapped(|ui|{
                if w::button_dim(ui,p,"Сохранить слова",Kind::Accent,dirty,false).clicked() && dirty {
                    let result=List::parse(&form.draft).map_err(str::to_owned).and_then(|list|{
                        std::fs::create_dir_all(store::app_dir()).and_then(|_|store::write_json(&file(),&list.lines)).map_err(|e|store::disk_hint(&e))?;
                        form.saved=list.lines.join(", ");form.draft=form.saved.clone();
                        *CURRENT.write().unwrap_or_else(|e|e.into_inner())=Ok(list);
                        REVISION.fetch_add(1,Ordering::Release);
                        Ok(())
                    });
                    form.error=result.err().unwrap_or_default();
                }
                if dirty && w::button(ui,p,"Отменить",Kind::Soft).clicked(){form.draft=form.saved.clone();form.error.clear();}
            });
            if !form.error.is_empty(){ui.label(egui::RichText::new(crate::t(&form.error)).color(p.danger));}
            else if !dirty {w::wrap(ui,p,crate::t("Список действует для всех клипов. Нажми «Запикать мат», чтобы добавить найденные сигналы."),w::T_HINT,true);}
            ui.data_mut(|d|d.insert_temp(id,form));
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_words_and_explicit_prefixes(){
        let d=List::parse("Ёлка, ЁЛКА\nспойлер* ; сюрприз").unwrap();
        assert_eq!(d.lines.len(),3);
        for s in ["ёлка!","ЕЛКА", "«Спойлеры»", "спойлер", "спойлером","Сюрприз"] {assert!(d.has(s),"{s}");}
        for s in ["ёлками", "приспойлерить", "неожиданность", "сюрприза",""] {assert!(!d.has(s),"{s}");}
        for s in ["*", "а*", "на*", "*фраза", "мы*ло", "??"] {assert!(List::parse(s).is_err());}
        assert!(!List::parse("").unwrap().has("слово"));
    }

    #[test]
    fn dictionary_survives_reload_and_can_be_cleared(){
        let path=std::env::temp_dir().join(format!("fc-words-{:016x}.json",rand::random::<u64>()));
        assert!(List::read(&path).unwrap().lines.is_empty());
        store::write_json(&path,&List::parse("авторск*, ночь").unwrap().lines).unwrap();
        assert!(List::read(&path).unwrap().has("Авторские"));
        store::write_json(&path,&Vec::<String>::new()).unwrap();
        assert!(!List::read(&path).unwrap().has("ночь"));
        std::fs::remove_file(path).unwrap();
    }
}
