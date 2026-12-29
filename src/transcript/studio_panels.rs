use super::*;

fn pick_files() -> Vec<Info> {
    rfd::FileDialog::new()
        .set_title(crate::t("Записи для локального анализа"))
        .add_filter(
            crate::t("Видео"),
            &[
                "mp4", "mkv", "mov", "webm", "avi", "m4v", "ts", "flv", "mts", "m2ts",
            ],
        )
        .pick_files()
        .unwrap_or_default()
        .into_iter()
        .map(Info::file)
        .collect()
}
fn line(ui: &mut Ui, p: &Pal, info: &Info) {
    let who = if info.streamer.is_empty() {
        crate::t("Канал не указан")
    } else {
        &info.streamer
    };
    let date = if info.date.is_empty() {
        crate::t("Дата неизвестна")
    } else {
        &info.date
    };
    let title = if info.title.is_empty() {
        crate::t("Без названия")
    } else {
        &info.title
    };
    let label = format!("{who}  ·  {title}  ·  {date}  ·  {}", crate::t(info.site()));
    ui.add(egui::Label::new(RichText::new(&label).font(w::fb(w::T_TEXT)).color(p.text)).truncate())
        .on_hover_text(label);
}

impl Studio {
    pub(super) fn heat_panel(&mut self, ui: &mut Ui, p: &Pal, eng: &Engine, enabled: bool) {
        let Some(map) = self.map.as_mut() else {
            if enabled {
                w::wrap(
                    ui,
                    p,
                    crate::t("Открой файл или выбери тепловую карту в окне разбора записи. Для онлайн-записи понадобится звуковая дорожка."),
                    w::T_TEXT,
                    true,
                );
                if w::button(ui, p, "Выбрать видео", Kind::Accent).clicked()
                    && let Some(info) = pick_files().into_iter().next() {
                    self.analyze(eng, info, false, 0.);
                    }
            }
            return;
        };
        let pad = {
            let s = eng.store.lock().unwrap();
            (s.cfg.pre, s.cfg.post)
        };
        match map.ui(ui, p, pad, enabled) {
            Some(heat::Action::Seek(at, play)) => self.seek(eng, at, play),
            Some(heat::Action::Export(edit)) => {
                let cut = Cut::from_map(map);
                self.export(eng, cut, edit);
            }
            Some(heat::Action::Analyze) => {
                let (info, pos) = (map.info.clone(), map.pos);
                self.analyze(eng, info, true, pos);
            }
            None => (),
        }
    }
    pub(super) fn search_panel(&mut self, ui: &mut Ui, p: &Pal, eng: &Engine, enabled: bool) {
        let mut submit = false;
        let mut play = None;
        let mut save = None;
        let mut go = None;
        let mut index = false;
        let settings = self.fields.get_or_insert_with(|| {
            let s = eng.store.lock().unwrap();
            (s.cfg.pre, s.cfg.post)
        });
        ui.add_enabled_ui(enabled,|ui|{
            let response=w::input_row(ui,p,&mut self.query.text,"Фраза во всех записях",|ui|{
                submit=w::button(ui,p,"Найти",Kind::Accent).clicked();
            });
            submit|=response.lost_focus()&&ui.input(|i|i.key_pressed(egui::Key::Enter));
            ui.horizontal_wrapped(|ui|{
                let modes = ["Точно", "Частично", "По смыслу"];
                let width = ui.available_width();
                if w::seg_width(ui, &modes) <= width {
                    w::seg(ui, p, "phrase-mode", &modes, &mut self.query.mode);
                } else {
                    choice(ui, "phrase-mode-list", &modes, &mut self.query.mode, width);
                }
                let gap = ui.spacing().item_spacing.x;
                if ui.available_rect_before_wrap().width() < 2. * 132. + gap {
                    ui.end_row();
                }
                let slot = ((ui.available_rect_before_wrap().width() - gap) * 0.5).floor();
                choice(ui,"phrase-source",&catalog::SOURCES,&mut self.query.site,slot);
                choice(ui,"phrase-lang",&["Все языки","Русский","English","Не определён"],&mut self.query.language,slot);
            });
            ui.horizontal_wrapped(|ui|{
                let gap = ui.spacing().item_spacing.x;
                let label_w = |s: &str| ui.painter().layout_no_wrap(
                    crate::t(s).into(), w::f(w::T_HINT), p.muted
                ).size().x.ceil();
                let from = label_w("С");
                let until = label_w("по");
                let date = 128.;
                let fixed = from + until + date * 2. + w::button_width(ui, "Сбросить фильтры") + gap * 5.;
                let channel = (ui.available_width() - fixed).max(152.);
                w::input(ui,p,&mut self.query.streamer,"Стример",channel);
                for (title, label, value) in [
                    ("С", from, &mut self.query.since),
                    ("по", until, &mut self.query.until),
                ] {
                    if ui.available_rect_before_wrap().width() < label + gap + date {
                        ui.end_row();
                    }
                    w::label(ui,p,crate::t(title),w::T_HINT,true);
                    w::input(ui,p,value,"ГГГГ-ММ-ДД",date);
                }
                if w::button(ui,p,"Сбросить фильтры",Kind::Soft).clicked(){
                    self.query=Query{text:self.query.text.clone(),..Default::default()};
                    self.error.clear();
                    self.results=Default::default();
                    submit = !self.query.text.trim().is_empty();
                }
            });
            if self.query.mode==2 {
                w::wrap(ui,p,crate::t("BGE-M3 для поиска по смыслу можно скачать в «Нейросетях». Первое сравнение займёт больше времени. В результатах до 40 фрагментов из каждой записи."),w::T_HINT,true);
            }
            ui.horizontal_wrapped(|ui|{
                for (title, seconds) in [("В клип до фразы", &mut settings.0), ("после", &mut settings.1)] {
                    let label = crate::t(title);
                    let label_w = ui.painter().layout_no_wrap(label.into(), w::f(w::T_HINT), p.muted).size().x.ceil();
                    if ui.available_rect_before_wrap().width() < label_w + ui.spacing().item_spacing.x + 60. {
                        ui.end_row();
                    }
                    w::label(ui, p, label, w::T_HINT, true);
                    w::number(ui, egui::DragValue::new(seconds).range(0..=180)
                        .min_size(egui::vec2(60., w::CTL_H)).suffix(crate::t(" с")));
                }
                if w::button(ui,p,"Добавить записи",Kind::Soft).clicked(){index=true;}
            });
            if self.results.stale>0{
                w::wrap(ui,p,crate::tf!("Изменены или недоступны {} записей. Обнови их в разделе «Расшифровки».",self.results.stale),w::T_HINT,true);
            }
            if self.results.total==0 && self.error.is_empty() && enabled{
                let empty=if self.query.text.trim().is_empty(){crate::t("Поиск работает по сохранённым расшифровкам. Добавить файлы и проверить состояние можно в разделе «Расшифровки».")}
                    else{crate::t("Совпадений нет. Проверь фильтры или добавь новые записи в индекс.")};
                w::wrap(ui,p,empty,w::T_TEXT,true);
            }else if self.results.total>0{
                let pages=self.results.total.div_ceil(catalog::PAGE);
                ui.horizontal_wrapped(|ui|{
                    w::label(ui,p,crate::tf!("Найдено {} · страница {} из {pages}",self.results.total,self.query.page+1),w::T_HINT,true);
                    if self.query.page>0 && w::button(ui,p,"Назад",Kind::Soft).clicked(){go=Some(self.query.page-1);}
                    if self.query.page+1<pages && w::button(ui,p,"Дальше",Kind::Soft).clicked(){go=Some(self.query.page+1);}
                });
            }
            for (i,found) in self.results.rows.iter().enumerate(){
                ui.push_id(i,|ui|{
                    ui.separator();
                    line(ui,p,&found.info);
                    let mut job=egui::text::LayoutJob::default();
                    for (piece,strong) in [(&found.left,false),(&found.matched,true),(&found.right,false)]{
                        if piece.is_empty(){continue;}
                        job.append(piece,4.,egui::TextFormat{
                            color:if strong{p.text}else{p.muted},
                            font_id:if strong{w::fb(w::T_TEXT)}else{w::f(w::T_TEXT)},
                            background:if strong{p.sel}else{egui::Color32::TRANSPARENT},
                            ..Default::default()
                        });
                    }
                    ui.add(egui::Label::new(job).wrap());
                    ui.horizontal_wrapped(|ui|{
                        w::label(ui,p,super::heat::timestamp(found.t0),w::T_TEXT,false);
                        if let Some(sim)=found.similarity{w::label(ui,p,crate::tf!("Сходство {sim:.2}"),w::T_HINT,true);}
                        let cut=||Cut::from_hit(found,settings.0,settings.1);
                        if w::button(ui,p,"Смотреть",Kind::Soft).on_hover_text(crate::t("Воспроизвести найденную фразу с контекстом")).clicked(){play=Some(cut());}
                        if w::button(ui,p,"Создать клип",Kind::Soft).clicked(){save=Some((cut(),false));}
                        if w::button(ui,p,"В редактор",Kind::Soft).on_hover_text(crate::t("Сохранить отрезок и открыть его в редакторе")).clicked(){save=Some((cut(),true));}
                    });
                });
            }
        });
        if index {
            self.switch(eng, INDEX);
        } else if submit {
            self.find(eng, 0);
        } else if let Some(page) = go {
            self.find(eng, page);
        } else if let Some(cut) = play {
            self.play(eng, cut);
        } else if let Some((cut, edit)) = save {
            self.export(eng, cut, edit);
        }
    }
    pub(super) fn index_panel(&mut self, ui: &mut Ui, p: &Pal, eng: &Engine, enabled: bool) {
        let mut run = None;
        let mut map = None;
        let mut edit = None;
        let mut reload = false;
        let mut add = Vec::new();
        ui.add_enabled_ui(enabled,|ui|{
            ui.horizontal_wrapped(|ui|{
                if w::button(ui,p,"Добавить файлы",Kind::Soft).clicked(){add=pick_files();}
                if !self.known.is_empty() && w::button(ui,p,"Добавить из списка",Kind::Soft)
                    .on_hover_text(crate::t("Добавить показанные записи канала в очередь. Загрузка начнётся только после запуска индексации.")).clicked(){add=self.known.clone();}
                if w::button(ui,p,"Проверить индекс",Kind::Soft).clicked(){reload=true;}
            });
            ui.horizontal_wrapped(|ui|{
                w::label(ui,p,crate::t("Речь"),w::T_TEXT,false);
                w::speech_picker(ui,p,"archive-model",&mut self.model);
                let languages:Vec<_>=LANGS.iter().map(|l|l.0).collect();
                choice(ui,"archive-lang",&languages,&mut self.language,135.);
                let (model,_,mb,_)=MODELS[self.model];
                if !crate::subs::have_model(model){w::label(ui,p,crate::tf!("Модель ≈ {mb} МБ"),w::T_HINT,true);}
            });
            w::wrap(ui,p,crate::t("Распознавание выполняется на ПК. Готовые расшифровки используются повторно. Для онлайн-записей понадобится звук. Язык автоматической расшифровки оценивается по тексту."),w::T_HINT,true);
            if !self.pending.is_empty(){
                ui.horizontal_wrapped(|ui|{
                    if w::button(ui,p,&crate::tf!("Индексировать · {}",self.pending.len()),Kind::Accent).clicked(){run=Some(self.pending.clone());}
                    if w::button(ui,p,"Очистить список",Kind::Ghost).clicked(){self.pending.clear();}
                });
                let mut remove=None;
                for (i,info) in self.pending.iter().enumerate(){
                    ui.horizontal(|ui|{
                        if w::button(ui,p,"Убрать",Kind::Ghost).clicked(){remove=Some(i);}
                        line(ui,p,info);
                    });
                }
                if let Some(i)=remove{self.pending.remove(i);}
            }
            let ready=self.entries.iter().filter(|e|e.enabled && e.state==State::Ready).count();
            w::title(ui,p,crate::tf!("В поиске {ready} из {}",self.entries.len()),w::T_HEAD);
            let changed=self.entries.iter().filter(|e|e.enabled&&matches!(e.state,State::Changed|State::Damaged)).map(|e|e.info.clone()).collect::<Vec<_>>();
            if !changed.is_empty() && w::button(ui,p,&crate::tf!("Обновить изменённые · {}",changed.len()),Kind::Soft).clicked(){run=Some(changed);}
            for (i,entry) in self.entries.iter_mut().enumerate(){
                ui.push_id(i,|ui|{
                    ui.separator();
                    line(ui,p,&entry.info);
                    ui.horizontal_wrapped(|ui|{
                        let state=match entry.state{State::Ready=>crate::t("Готово"),State::Changed=>crate::t("Исходник изменился"),State::Missing=>crate::t("Файл недоступен"),State::Damaged=>crate::t("Проверь индекс или расшифровку")};
                        w::label(ui,p,crate::tf!("{} · {} слов · {} · {}",state,entry.words,entry.language,crate::app::media_duration(entry.duration)),w::T_HINT,true);
                        if w::check(ui,p,&mut entry.enabled,"В поиске").changed(){edit=Some(entry.clone());}
                        if entry.state==State::Ready && w::button(ui,p,"Карта",Kind::Soft).clicked(){map=Some(entry.info.clone());}
                        if matches!(entry.state,State::Changed|State::Damaged) && w::button(ui,p,"Обновить",Kind::Soft).clicked(){run=Some(vec![entry.info.clone()]);}
                        if w::button(ui,p,"Данные",Kind::Soft).clicked(){self.index_meta=if self.index_meta==Some(i){None}else{Some(i)};}
                    });
                    if self.index_meta==Some(i){
                        ui.horizontal_wrapped(|ui|{
                            w::input(ui,p,&mut entry.info.streamer,"Стример",150.);
                            w::input(ui,p,&mut entry.info.title,"Название",210.);
                            w::input(ui,p,&mut entry.info.date,"ГГГГ-ММ-ДД",132.);
                            if w::button(ui,p,"Сохранить",Kind::Soft).clicked(){edit=Some(entry.clone());}
                        });
                    }
                });
            }
        });
        for info in add {
            self.add(info);
        }
        if let Some(entries) = run {
            self.index(eng, entries);
        } else if let Some(e) = edit {
            self.change(eng, e);
        } else if let Some(info) = map {
            self.analyze(eng, info, false, 0.);
        } else if reload {
            self.inspect(eng);
        }
    }
    pub(super) fn marks_panel(&mut self, ui: &mut Ui, p: &Pal, eng: &Engine, enabled: bool) {
        if self.marks.is_empty() && enabled {
            w::wrap(
                ui,
                p,
                crate::t("Пока нет зрительских отметок. В настройках эфира включи «Отмечать моменты по командам зрителей»."),
                w::T_TEXT,
                true,
            );
        }
        let mut select = None;
        if w::button_dim(ui, p, "Обновить", Kind::Soft, enabled, false).clicked() && enabled
        {
            self.load_marks(eng);
        }
        for (i, mark) in self.marks.iter().enumerate() {
            ui.push_id(i,|ui|{
                ui.separator();
                let when=chrono::DateTime::from_timestamp(mark.at as i64,0).map(|t|t.with_timezone(&chrono::Local).format("%d.%m.%Y %H:%M:%S").to_string()).unwrap_or_default();
                let kind=if mark.marker_only{crate::t("Метка")}else{crate::t("Запрос клипа")};
                let text=crate::tf!("{when} · {} · {kind} · голосов {}",crate::kick::show(&mark.login),mark.viewers);
                w::wrap(ui,p,text,w::T_TEXT,false);
                ui.horizontal(|ui|{
                    if let Some(t)=mark.offset(){
                        if w::button_dim(ui,p,&crate::tf!("{} · К записи",heat::timestamp(t as f64)),Kind::Soft,enabled,false)
                            .on_hover_text(crate::t("Найти доступную запись эфира, загрузить звук при необходимости и перейти к отметке")).clicked()&&enabled{
                            select=Some(mark.clone());
                        }
                    }else{w::label(ui,p,crate::t("Начало эфира неизвестно"),w::T_HINT,true);}
                    ui.add(egui::Label::new(RichText::new(&mark.title).color(p.muted)).truncate());
                });
            });
        }
        if let Some(m) = select {
            self.locate_mark(eng, m);
        }
    }
}
