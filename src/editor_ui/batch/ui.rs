use super::*;
use egui::{Context,RichText,Ui};
use crate::w::{GlassCombo as _,GlassUi as _};

fn field(ui:&mut Ui,p:&Pal,value:&mut bool,label:&str){
    w::check(ui,p,value,label);
}

fn settings_ui(ui:&mut Ui,p:&Pal,settings:&mut Settings) {
    let f=&mut settings.fields;
    w::title(ui,p,crate::t("Кадр и композиция"),w::T_TEXT);
    ui.horizontal_wrapped(|ui|{
        field(ui,p,&mut f.aspect,crate::t("Соотношение сторон"));
        field(ui,p,&mut f.layout,crate::t("Вебка и игра"));
        field(ui,p,&mut f.center,crate::t("Центрирование"));
        field(ui,p,&mut f.crop,crate::t("Кадрирование"));
        field(ui,p,&mut f.auto_camera,crate::t("Автопоиск вебки"));
        field(ui,p,&mut f.scenes,crate::t("Смена сцен по кадрам"));
    });
    if f.scenes {w::wrap(ui,p,crate::t("Для каждого клипа заново определю сцены и расположение вебки."),w::T_HINT,true);}
    w::title(ui,p,crate::t("Оформление"),w::T_TEXT);
    ui.horizontal_wrapped(|ui|{
        field(ui,p,&mut f.style,crate::t("Стиль субтитров"));
        field(ui,p,&mut f.texts,crate::t("Надписи"));
        field(ui,p,&mut f.banners,crate::t("Баннеры"));
        field(ui,p,&mut f.watermark,crate::t("Водяной знак"));
        field(ui,p,&mut f.background,crate::t("Фоновое видео"));
        field(ui,p,&mut f.backdrop,crate::t("Размытие фона"));
        field(ui,p,&mut f.masks,crate::t("Ручные маски"));
        field(ui,p,&mut f.color,crate::t("Цветокоррекция"));
    });
    if f.watermark {
        ui.horizontal_wrapped(|ui|{
            if w::button(ui,p,"Выбрать логотип…",Kind::Soft).clicked()
                && let Some(file)=rfd::FileDialog::new().add_filter(crate::t("Изображение"),&["png","jpg","jpeg","webp"]).pick_file(){
                settings.logo=Some(file.to_string_lossy().into_owned());
            }
            if let Some(path)=settings.logo.as_deref() {
                let name=Path::new(path).file_name().unwrap_or_default().to_string_lossy();
                w::label(ui,p,name.to_string(),w::T_HINT,true);
            } else if let Some(b)=settings.template.banners.iter().find(|b|!b.video)
                && w::button(ui,p,"Из шаблона",Kind::Soft).clicked(){settings.logo=Some(b.path.clone());}
        });
        w::seg_fit(ui,p,"batch_logo_corner",&["Слева вверху","Справа вверху","Слева внизу","Справа внизу"],&mut settings.corner);
    }
    w::title(ui,p,crate::t("Звук и локальный анализ"),w::T_TEXT);
    ui.horizontal_wrapped(|ui|{
        field(ui,p,&mut f.audio,crate::t("Настройки звука"));
        field(ui,p,&mut f.transcribe,crate::t("Создать субтитры"));
        field(ui,p,&mut f.censor,crate::t("Автоцензура речи"));
        field(ui,p,&mut f.visual,crate::t("Авторазмытие 18+"));
    });
    if f.transcribe || f.censor {
        let (name,_,mb,_)=subs::MODELS[settings.model];
        w::wrap(ui,p,crate::tf!("Речь · {name} ({mb} МБ) · {}. Используются установленные модели.",crate::t(subs::LANGS[settings.language].0)),w::T_HINT,true);
    }
    if f.visual {w::wrap(ui,p,crate::tf!("Проверка 18+ · {}. Перед экспортом проверь готовые области в черновике.",settings.depth.label()),w::T_HINT,true);}
    w::title(ui,p,crate::t("Параметры экспорта"),w::T_TEXT);
    ui.horizontal_wrapped(|ui|{
        field(ui,p,&mut f.resolution,crate::t("Разрешение"));
        field(ui,p,&mut f.format,crate::t("Формат файла"));
        field(ui,p,&mut f.quality,crate::t("Качество"));
    });
    if f.resolution || f.format || f.quality {
        egui::CollapsingHeader::new(crate::t("Настроить параметры перед применением")).id_salt("batch_render_options").show(ui,|ui|{
            crate::export_queue::option_fields(ui,p,&mut settings.template.output);
            w::wrap(ui,p,crate::t("Перенесутся только отмеченные параметры."),w::T_HINT,true);
        });
    }
}

const PREVIEW_HEIGHT:f32=210.;
const PREVIEW_SEPARATOR:f32=6.;

impl Batch {
    fn clips_ui(&mut self,ui:&mut Ui,p:&Pal) {
        let busy=self.busy();
        let count=self.list.iter().filter(|row|row.include).count();
        ui.horizontal_wrapped(|ui|{
            w::title(ui,p,crate::tf!("Выбрано {count} из {}",self.list.len()),w::T_TEXT);
            if !busy && self.configured &&
                w::button(ui,p,if count==self.list.len(){"Снять выделение"}else{"Выбрать все"},Kind::Soft).clicked() {
                let include=count!=self.list.len();
                for row in &mut self.list {row.include=include;}
            }
        });
        let mut play=None;
        let list_height=if self.configured {128.}
            else if self.inspected.and_then(|i|self.list.get(i)).is_some_and(|row|row.output.is_some()) {
                // The header, report and wrapped footer have already taken their share.
                // Keep whole rows and leave space for the tallest portrait preview.
                let gap=ui.spacing().item_spacing.y;
                let free=ui.available_height()-PREVIEW_HEIGHT-PREVIEW_SEPARATOR-2.*gap;
                let step=w::CTL_H+gap;
                ((free+gap)/step).floor().clamp(2.,5.)*step-gap
            } else {200.};
        w::modal_scroll(list_height).id_salt("batch_clip_list")
            .auto_shrink([false,true]).show(ui,|ui|{
                for (i,row) in self.list.iter_mut().enumerate() {
                    ui.push_id(i,|ui|{
                        let narrow=ui.available_width()<480.;
                        let state=row.output.as_ref().and_then(|r| match (r.ticket.is_some(),r.saved,r.sent) {
                            (true,_,_)=>Some(crate::t("Передаю…")),
                            (_,true,true)=>Some(crate::t("Черновик + очередь")),
                            (_,true,false)=>Some(crate::t("Черновик сохранён")),
                            (_,false,true)=>Some(crate::t("В очереди")),
                            _=>None,
                        });
                        ui.horizontal(|ui|{
                            let title=if row.input.clip.title.is_empty(){crate::tf!("Клип {}",i+1)}else{row.input.clip.title.clone()};
                            let enabled=!busy && (self.configured || row.output.is_some());
                            ui.add_enabled_ui(enabled,|ui|{
                                let response=w::check(ui,p,&mut row.include,"").on_hover_text(crate::t("Включить в обработку"));
                                response.widget_info(||egui::WidgetInfo::selected(egui::Role::CheckBox,response.enabled(),row.include,&title));
                            });
                            let selected=self.inspected==Some(i);
                            let name=RichText::new(&title).color(p.text).font(if selected{w::fb(w::T_TEXT)}else{w::f(w::T_TEXT)});
                            let label=egui::Label::new(name).truncate().sense(egui::Sense::click());
                            let watch_width=w::button_width(ui,"Смотреть");
                            let state_width=if state.is_some() && !narrow {158.} else {0.};
                            let width=(ui.available_width()-if row.output.is_some() {watch_width+state_width+ui.spacing().item_spacing.x*2.} else {8.}).max(44.);
                            let name_response=ui.allocate_ui_with_layout(egui::vec2(width,w::CTL_H),
                                egui::Layout::left_to_right(egui::Align::Center),|ui|{
                                    ui.set_width(width);
                                    ui.add(label.halign(egui::Align::Min))
                                }).inner;
                            if name_response.on_hover_text(title).clicked(){
                                if row.output.is_some() {self.inspected=Some(i);}
                                else if enabled {row.include = !row.include;}
                            }
                            if row.output.is_some() {
                                if !narrow && let Some(label)=state {
                                    ui.add_sized([state_width,w::CTL_H],egui::Label::new(RichText::new(label).color(p.muted).font(w::f(w::T_HINT))).truncate()).on_hover_text(label);
                                }
                                if w::button_dim(ui,p,"Смотреть",Kind::Soft,!busy,false)
                                    .on_hover_text(crate::t("Проверить монтаж до экспорта. Звук можно включить под видео.")).clicked() {
                                    play=Some(i);
                                }
                            }
                        });
                        if narrow && let Some(label)=state { w::label(ui,p,label,w::T_HINT,true); }
                        if row.output.as_ref().is_some_and(|item| item.privacy_review && !item.sent) {
                            ui.add(egui::Label::new(RichText::new(crate::t("Проверь маски личных данных в редакторе.")).font(w::f(w::T_HINT)).color(p.danger)).wrap());
                        }
                        if !row.stage.is_empty(){w::wrap(ui,p,row.stage.clone(),w::T_HINT,true);}
                        if !row.error.is_empty(){
                            ui.add(egui::Label::new(RichText::new(&row.error).font(w::f(w::T_HINT)).color(p.danger)).wrap());
                        }
                        if let Some(err)=row.output.as_ref().map(|o|&o.queue_error).filter(|e|!e.is_empty()) {
                            ui.add(egui::Label::new(RichText::new(err).font(w::f(w::T_HINT)).color(p.danger)).wrap());
                        }
                    });
                }
            });
        if let Some(i)=play {self.play_clip(ui.ctx(),i);}
    }

    fn preview_ui(&mut self,ui:&mut Ui,p:&Pal) {
        let Some(index)=self.inspected else {return;};
        let Some(output)=self.list.get_mut(index).and_then(|row|row.output.as_mut()) else {return;};
        if let Some(image)=output.image.take() {
            output.texture=Some(ui.ctx().load_texture(format!("batch_{index}"),image,egui::TextureOptions::LINEAR));
        }
        let e=&output.request.edit;
        let size=e.output.size(e.out_size());
        ui.add(egui::Separator::default().spacing(PREVIEW_SEPARATOR));
        let draw=|ui:&mut Ui|{
            w::wrap(ui,p,&output.request.clip.title,w::T_TEXT,false);
            w::wrap(ui,p,crate::tf!("{} × {} · 30 кадр/с · {:.1} с · {}",size.0,size.1,e.out_dur(),e.output.format.extension().to_uppercase()),w::T_HINT,true);
            if !output.note.is_empty(){w::wrap(ui,p,&output.note,w::T_HINT,true);}
            if e.look.sharp {w::wrap(ui,p,crate::t("Предпросмотр без нейросетевого увеличения."),w::T_HINT,true);}
        };
        if let Some(tex)=output.texture.as_ref() {
            let width=(ui.available_width()*0.48).min(310.);
            let height=ui.available_height().clamp(72.,PREVIEW_HEIGHT);
            let scale=(width/tex.size_vec2().x).min(height/tex.size_vec2().y).min(1.);
            ui.horizontal_top(|ui|{
                ui.image((tex.id(),tex.size_vec2()*scale));
                ui.vertical(|ui|{
                    w::modal_scroll(height).id_salt(("batch_details",index,&output.request.clip.id))
                        .auto_shrink([false,true]).show(ui,draw);
                });
            });
        } else {draw(ui);}
    }

    pub(super) fn show(&mut self,ctx:&Context,p:&Pal,editor:&mut EditorUi)->bool {
        if self.playback.is_some() {
            self.show_playback(ctx,p);
            return false;
        }
        let mut close=false;
        let busy=self.busy();
        let response=egui::Modal::new(egui::Id::unique("batch_templates")).backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(18)).show(ctx,|ui|{
                let bounds=ctx.content_rect().size();
                ui.set_width((bounds.x-60.).clamp(250.,760.));
                let footer=if self.job.is_some() {
                    w::CTL_H + 5. + ui.spacing().item_spacing.y*2.
                } else if self.sending() {
                    0.
                } else if self.configured {
                    w::modal_footer_space(ui,&[crate::t("Подготовить и проверить"),crate::t("Отмена")])
                } else {
                    w::modal_footer_space(ui,&[crate::t("Сохранить черновики"),crate::t("Повторить экспорт"),crate::t("Изменить параметры"),crate::t("Закрыть")])
                };
                w::modal_scroll((bounds.y-70.-footer).max(90.)).id_salt(("batch_body",self.configured))
                    .auto_shrink([false,true]).show(ui,|ui|{
                    let heading = if self.configured { crate::t("Шаблон и экспорт") }
                        else if self.job.as_ref().is_some_and(|job| !job.saving) { crate::t("Обрабатываю клипы") }
                        else { crate::t("Проверка монтажа") };
                    w::title(ui, p, heading, w::T_TITLE);
                    if self.configured {
                        w::wrap(ui,p,crate::t("Оригиналы и прежние черновики сохранятся. Время и рамки пересчитаются для каждого клипа."),w::T_HINT,true);
                        let before=self.selected;
                        egui::ComboBox::from_id_salt("batch_preset").selected_text(&self.templates[self.selected].name)
                            .width(ui.available_width()-20.).show_combo(ui,|ui|{
                                for (i,template) in self.templates.iter().enumerate() {
                                    if ui.fc_value(&mut self.selected,i,template.name.clone()).clicked() {ui.close();}
                                }
                            });
                        if before!=self.selected {self.settings.template=self.templates[self.selected].clone();}
                        settings_ui(ui,p,&mut self.settings);
                    }
                    if !self.report.is_empty(){w::wrap(ui,p,&self.report,w::T_TEXT,false);}
                    if !self.configured && self.pending_mask_review() {
                        w::wrap(ui,p,crate::t("После смены кадра маски могут сместиться. Сохрани черновики и проверь их в разделе «Размытие». Остальные клипы можно отправить в очередь отдельно."),w::T_TEXT,false);
                    }
                    self.clips_ui(ui,p);
                    if !self.configured {self.preview_ui(ui,p);}
                });
                if let Some(job)=self.job.as_ref() {
                    ctx.request_repaint_after(Duration::from_millis(250));
                    let n=self.list.iter().filter(|r|r.include).count();
                    let done=self.list.iter().filter(|r|r.include && ((!job.saving && r.output.is_some()) ||
                        (job.saving && r.output.as_ref().is_some_and(|o|o.saved)) || !r.error.is_empty())).count();
                    if n>0 {ui.add(egui::ProgressBar::new(done as f32/n as f32).desired_width(ui.available_width()).desired_height(5.).fill(w::mark(p)));}
                    ui.horizontal_wrapped(|ui|{
                        let text=if job.stop.load(Ordering::Acquire) {crate::t("Останавливаю…")} else if job.saving {crate::t("Сохраняю черновики")} else {crate::t("Обрабатываю клипы")};
                        w::label(ui,p,crate::tf!("{text} · {done} из {n}"),w::T_TEXT,false);
                        if w::button(ui,p,"Остановить пакет",Kind::Danger).clicked(){job.cancel();}
                    });
                } else if self.sending() {
                    ctx.request_repaint_after(Duration::from_millis(100));
                } else {
                    ui.add_space(w::GAP_S);
                    ui.horizontal_wrapped(|ui|{
                        if self.configured {
                            let ready=self.list.iter().any(|r|r.include) && (!self.settings.fields.watermark || self.settings.logo.is_some());
                            if ui.add_enabled_ui(ready,|ui|w::button(ui,p,"Подготовить и проверить",Kind::Accent)).inner.clicked(){self.start(ctx);}
                        } else {
                            let save=self.list.iter().any(|r|r.include && r.output.as_ref().is_some_and(|x|!x.saved));
                            let send=!self.pending_mask_review() && self.list.iter().any(|r|r.include && r.output.as_ref().is_some_and(|x|!x.sent));
                            if ui.add_enabled_ui(save,|ui|w::button(ui,p,"Сохранить черновики",Kind::Soft)).inner.clicked(){self.save(ctx);}
                            let retry=self.list.iter().any(|r|r.include && r.output.as_ref().is_some_and(|x|!x.queue_error.is_empty()));
                            let label=if retry {crate::t("Повторить экспорт")} else {crate::t("В очередь экспорта")};
                            if ui.add_enabled_ui(send,|ui|w::button(ui,p,label,Kind::Accent)).inner.clicked(){self.submit(editor);}
                            if w::button(ui,p,"Изменить параметры",Kind::Soft).clicked(){self.clear();self.configured=true;}
                        }
                        if w::button(ui,p,if self.configured {"Отмена"}else{"Закрыть"},Kind::Soft).clicked(){close=true;}
                    });
                }
            });
        if response.should_close() && let Some(job)=&self.job {job.cancel();}
        !busy && !self.busy() && (close || response.should_close())
    }
}
