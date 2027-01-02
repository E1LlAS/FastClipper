//! Fast, non-destructive selection. Decisions belong to this filtered snapshot.
//! Only an explicit finish changes the selection in the underlying library.
use super::*;
use crate::clip_player::{Preview as Viewer, key};
use egui::Context;

#[derive(Default)]
struct Decisions {
    keep: Vec<bool>,
    count: usize,
}
impl Decisions {
    fn decide(&mut self, keep: bool) {
        self.keep.push(keep);
        self.count += usize::from(keep);
    }
    fn undo(&mut self) {
        if self.keep.pop() == Some(true) {
            self.count -= 1;
        }
    }
}

pub(super) struct Review {
    mode: usize,
    clips: Vec<Clip>,
    decisions: Decisions,
    viewer: Viewer,
    resume: Option<(String, crate::clip_player::Bookmark)>,
    reader: crate::chat_lines::view::Reader,
    messages: Vec<crate::chat_lines::ChatLine>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Skip,
    Keep,
    Undo,
    Edit,
    Pause,
    Cancel,
    Select,
    Template,
    Open,
}

impl Review {
    fn new(mode: usize, clips: &[Clip]) -> Self {
        Self {
            mode,
            clips: clips.to_vec(),
            decisions: Decisions::default(),
            viewer: Viewer::default(),
            resume: None,
            reader: Default::default(),
            messages: Vec::new(),
        }
    }
    fn current(&self) -> Option<&Clip> {
        self.clips.get(self.decisions.keep.len())
    }
    fn matches(&self, mode: usize, clips: &[Clip]) -> bool {
        self.mode == mode
            && self.clips.len() == clips.len()
            && self.clips.iter().zip(clips).all(|(a, b)| a.id == b.id)
    }
    pub(super) fn position(&self) -> (usize, usize) {
        let total = self.clips.len();
        ((self.decisions.keep.len() + 1).min(total), total)
    }
    pub(super) fn finished(&self) -> bool {
        self.current().is_none()
    }

    /// The snapshot owns ordering and choices. Library metadata may have
    /// changed while editing and a saved draft may no longer pass the filter.
    fn refresh<'a>(&mut self, all: impl Iterator<Item = &'a Clip>) {
        let fresh: std::collections::HashMap<_, _> =
            all.map(|clip| (clip.id.as_str(), clip)).collect();
        let old = std::mem::take(&mut self.decisions);
        let mut i = 0;
        self.clips.retain_mut(|clip| {
            let choice = old.keep.get(i).copied();
            i += 1;
            let Some(replacement) = fresh.get(clip.id.as_str()) else {
                return false;
            };
            clip.clone_from(replacement);
            if let Some(keep) = choice {
                self.decisions.decide(keep);
            }
            true
        });
    }

    fn selected(&self, visible: &[Clip]) -> Vec<Clip> {
        let ids = self
            .clips
            .iter()
            .zip(&self.decisions.keep)
            .filter_map(|(clip, yes)| yes.then_some(clip.id.as_str()))
            .collect::<HashSet<_>>();
        visible
            .iter()
            .filter(|c| ids.contains(c.id.as_str()))
            .cloned()
            .collect()
    }
    fn suspend(&mut self) {
        if let Some(mark) = self.viewer.suspend() {
            self.resume = self.current().map(|clip| (clip.id.clone(), mark));
        }
    }

    fn load(&mut self, ctx: &Context) {
        let resume = self.resume.take();
        // Keep the user's view preference, never keep another clip's conversation.
        self.reader.reset();
        self.messages.clear();
        if let Some(clip) = self.clips.get(self.decisions.keep.len()) {
            if !clip.edited() {
                self.messages = crate::chat_lines::local(clip);
            }
            let expected = if self.messages.is_empty() { None } else { clip.chat_revisions() };
            self.viewer.load_checked(ctx, clip_thumb::candidates(clip), expected);
            if let Some((id, mark)) = resume && id == clip.id {
                self.viewer.restore(mark);
            }
        } else {
            self.viewer.stop();
        }
        ctx.request_repaint();
    }

    fn pause_button(ui: &mut Ui, p: &Pal, action: &mut Option<Action>) {
        if w::button(ui, p, "Отложить", Kind::Soft)
            .on_hover_text(crate::t("Сохранить выбор и место в отборе до закрытия программы"))
            .clicked()
        {
            *action = Some(Action::Pause);
        }
    }

    fn result(&self, ui: &mut Ui, p: &Pal, action: &mut Option<Action>) {
        let count = self.decisions.count;
        ui.horizontal(|ui| {
            w::title(ui, p, crate::t("Отбор завершён"), w::T_TITLE);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                Self::pause_button(ui, p, action);
            });
        });
        let info = if count == 0 {
            crate::t("Все клипы пропущены. Они остались в библиотеке.").into()
        } else {
            crate::tf!("Выбрано · {count} из {}", self.clips.len())
        };
        w::wrap(ui, p, info, w::T_TEXT, true);
        ui.add_space(w::GAP_S);
        ui.horizontal_wrapped(|ui| {
            if w::button(ui, p, "Шаг назад", Kind::Soft)
                .on_hover_text(crate::t("Вернуться к предыдущему клипу · Backspace"))
                .clicked()
            {
                *action = Some(Action::Undo);
            }
            if count > 0 {
                if w::button(ui, p, "Выделить в списке", Kind::Soft).clicked() {
                    *action = Some(Action::Select);
                }
                if w::button(
                    ui,
                    p,
                    if count > 1 {
                        "Открыть во вкладках"
                    } else {
                        "Открыть"
                    },
                    Kind::Soft,
                )
                .clicked()
                {
                    *action = Some(Action::Open);
                }
                if w::button(ui, p, "Шаблон и экспорт", Kind::Accent)
                    .on_hover_text(crate::t("Применить шаблон, проверить каждый клип и сохранить черновики или отправить в очередь экспорта"))
                    .clicked()
                {
                    *action = Some(Action::Template);
                }
            } else if w::button(ui, p, "Закрыть", Kind::Soft).clicked() {
                *action = Some(Action::Cancel);
            }
        });
    }

    fn show(&mut self, ctx: &Context, p: &Pal, draft: bool) -> Option<Action> {
        let total = self.clips.len();
        let at = self.decisions.keep.len();
        let count = self.decisions.count;
        let mut action = None;
        let modal=egui::Modal::new(Id::unique("quick_clip_review")).backdrop_color(w::backdrop(p))
            .frame(w::card(p).inner_margin(16)).show(ctx,|ui|{
            let bounds=ctx.content_rect().size();
            let available=(bounds.x-60.).clamp(280.,900.);
            if key(ui, Key::Backspace) && at>0 { action=Some(Action::Undo); }
            let Some(clip)=self.clips.get(at) else {
                let actions=if count==0 {
                    vec!["Шаг назад","Закрыть"]
                } else {
                    vec!["Шаг назад","Выделить в списке",if count==1 {"Открыть"} else {"Открыть во вкладках"},"Шаблон и экспорт"]
                };
                let width=actions.iter().map(|name| w::button_width(ui,name)).sum::<f32>()
                    + (actions.len()-1) as f32 * ui.spacing().item_spacing.x;
                ui.set_width(available.min((width+2.).max(354.)));
                self.result(ui,p,&mut action);
                return;
            };
            let can_read = !self.messages.is_empty() && !self.viewer.changed_source() && available >= 560.;
            let reading = can_read && self.reader.open;
            let chat_width = ((bounds.x-60.)*0.28).round().clamp(222.,304.);
            let width = if reading { (available+chat_width+10.).min(bounds.x-60.) } else { available };
            ui.set_width(width);
            if key(ui,Key::Space) { self.viewer.toggle(); }
            if key(ui,Key::ArrowLeft) { action=Some(Action::Skip); }
            if key(ui,Key::ArrowRight) { action=Some(Action::Keep); }
            if key(ui,Key::Enter) { action=Some(Action::Edit); }

            ui.horizontal(|ui|{
                // Keep both the title and the exit fixed as decisions change.
                let label = if draft { super::catalog::draft_preview_title(clip, &clip.library_title()) }
                    else {clip.library_title().to_string()};
                let pos=format!("{} / {total}",at+1);
                let choices=crate::tf!("Выбрано · {count}");
                let gap=ui.spacing().item_spacing.x;
                let done=w::button_width(ui,"Отложить")+gap+w::button_width(ui,"Готово")+
                    if can_read {w::button_width(ui,"Чат")+gap} else {0.};
                let title_width=ui.available_width();
                let painter=ui.painter().clone();
                let measure=|s:String,font|painter.layout_no_wrap(s,font,p.text).size().x.ceil();
                let needed=measure(format!("{total} / {total}"),w::fb(w::T_TEXT))
                    +gap+measure(crate::tf!("Выбрано · {total}"),w::f(w::T_HINT))+8.;
                // In a narrow window let the title move left before clipping any controls.
                let side=needed.max(done).min((title_width-2.*gap-48.)*0.5)
                    .min(title_width-done-2.*gap-48.).max(0.);
                let (r,_)=ui.allocate_exact_size(vec2(side,w::CTL_H),egui::Sense::hover());
                let index=w::icon_label(ui.painter(),r.left_center(),egui::Align2::LEFT_CENTER,pos,w::fb(w::T_TEXT),p.text);
                let hint=if needed<=side { choices } else { format!("✓ {count}") };
                if index.right()+gap+measure(hint.clone(),w::f(w::T_HINT)) <= r.right() {
                    w::icon_label(ui.painter(),index.right_center()+vec2(gap,0.),egui::Align2::LEFT_CENTER,hint,w::f(w::T_HINT),p.muted);
                }
                let width=(title_width-side-side.max(done)-2.*gap).max(16.);
                let title = ui.add_sized([width,w::CTL_H],egui::Label::new(egui::RichText::new(&label)
                    .font(w::f(w::T_TEXT)).color(p.text)).truncate());
                Viewer::title_tip(title, p, &label);
                if side>done {ui.add_space(side-done);}
                if can_read { self.reader.button(ui, p); }
                Self::pause_button(ui, p, &mut action);
                let finish=crate::t("Завершить отбор и выделить выбранные клипы");
                if w::button_dim(ui,p,"Готово",Kind::Soft,count>0,false)
                    .on_hover_text(finish).on_disabled_hover_text(finish).clicked() {
                    action=Some(Action::Select);
                }
            });
            let nav_width = w::button_width(ui, "Шаг назад") + w::button_width(ui, "В редактор");
            let action_width = w::button_width(ui, "←  Пропустить").max(w::button_width(ui, "Выбрать  →"));
            let narrow = ui.available_width() < nav_width + 2. * action_width + 3. * ui.spacing().item_spacing.x;
            let h = (bounds.y-if narrow {193.} else {151.}).clamp(126.,700.);
            if reading {
                let (mut video,mut pane)=crate::chat_lines::view::columns(ui,h,chat_width);
                self.viewer.ui(&mut video,p,h);
                // The worker can finish inspecting the actual file this frame.
                // Do not show a single row from the previous source on top of it.
                if self.viewer.changed_source() {
                    self.reader.reset();
                    self.messages.clear();
                    ui.ctx().request_repaint();
                }
                let clock=self.viewer.reading_position();
                let lines=&self.messages;
                let go=self.reader.show(&mut pane,p,clock,0.,|at|{
                    let end=lines.partition_point(|line|line.at<=at);
                    let start=end.saturating_sub(crate::chat_lines::view::Reader::LIMIT);
                    lines[start..end].to_vec()
                },crate::clip_player::stamp);
                if let Some(time)=go {self.viewer.jump_to_message(time);}
            } else {
                self.viewer.ui(ui,p,h);
            }
            let mut choice=|ui:&mut Ui|{
                let gap=ui.spacing().item_spacing.x;
                let width = (ui.available_width()-gap)*0.5;
                if w::button_exact(ui,p,"←  Пропустить",Kind::Soft,width)
                    .on_hover_text(crate::t("Оставить в библиотеке без выделения")).clicked() {action=Some(Action::Skip);}
                if w::button_exact(ui,p,"Выбрать  →",Kind::Accent,width).clicked() {action=Some(Action::Keep);}
            };
            let mut other=None;
            let mut nav=|ui:&mut Ui|{
                if w::button_dim(ui,p,"Шаг назад",Kind::Soft,at>0,false)
                    .on_hover_text(crate::t("Вернуться к предыдущему клипу · Backspace")).clicked(){other=Some(Action::Undo);}
                let edit=w::button(ui,p,"В редактор",Kind::Soft);
                #[cfg(debug_assertions)]
                crate::selftest::usability::track(ui.ctx(),"ux-chat-review-edit",edit.rect);
                if edit.on_hover_text(crate::t("Открыть этот клип · Enter. К отбору можно вернуться прямо из редактора.")).clicked(){other=Some(Action::Edit);}
            };
            if narrow {
                ui.horizontal(|ui|choice(ui));
                ui.horizontal(|ui|nav(ui));
            } else {
                ui.horizontal(|ui|{
                    nav(ui);
                    choice(ui);
                });
            }
            if other.is_some() {action=other;}
        });
        if modal.should_close() {
            // Esc and a backdrop click should never throw away prior decisions,
            // even if all the clips have been skipped or the summary is open.
            Some(if at == 0 { Action::Cancel } else { Action::Pause })
        } else {
            action
        }
    }
}

impl App {
    pub(super) fn suspend_review(&mut self) {
        if let Some(review) = self.quick_review.as_mut() { review.suspend(); }
    }

    pub(super) fn resume_review(&mut self, ctx: &Context) {
        if let Some(review) = self.quick_review.as_mut() { review.load(ctx); }
    }

    pub(super) fn quick_review_active(&self) -> bool {
        self.quick_review.is_some()
    }
    #[cfg(debug_assertions)]
    pub(crate) fn test_saved_chat_review(&mut self, ctx: &Context) {
        self.go_tab(0, self.now());
        self.lists[0].kind = ALL;
        let mut clips = self.visible(0);
        let pos = clips.iter().position(|clip| !crate::chat_lines::local(clip).is_empty())
            .expect("saved local chat in all clips");
        clips.swap(0, pos);
        self.begin_quick_review(ctx, 0, &clips);
    }

    #[cfg(debug_assertions)]
    pub(crate) fn test_review_frame(&self) -> bool {
        self.quick_review.as_ref().is_some_and(|r| r.viewer.reading_position().is_some())
    }

    #[cfg(debug_assertions)]
    pub(crate) fn test_read_saved_messages(&mut self, seek: bool) -> String {
        if let Some(review) = self.quick_review.as_mut() {
            if seek {
                review.viewer.test_pause();
                review.viewer.jump_to_message(16.1);
            }
            return format!("review {} · {:?}", review.reader.test_summary(), review.viewer.reading_position());
        }
        "review closed".into()
    }

    pub(super) fn begin_quick_review(&mut self, ctx: &Context, mode: usize, clips: &[Clip]) {
        if !matches!(mode, 0 | VIDEO_LIST) || self.quick_review_active() {
            return;
        }
        let mut review = if let Some(saved) = self.lists[mode].paused_review.take() {
            let mut r = *saved;
            if r.matches(mode, clips) {
                r.clips.clone_from_slice(clips);
            } else {
                self.refresh_review(&mut r);
            }
            if r.clips.is_empty() {
                self.say_hint(crate::t("В этом отборе не осталось клипов."));
                return;
            }
            r
        } else if clips.len() >= 2 {
            Review::new(mode, clips)
        } else {
            return;
        };
        self.clip_hover = None;
        review.load(ctx);
        self.quick_review = Some(review);
    }
    fn refresh_review(&self, review: &mut Review) {
        let store = self.store.lock().unwrap();
        let mode = review.mode;
        let all = library_clips(&store.clips, self.editor.recording_drafts()).filter(|c| {
            if mode == VIDEO_LIST {
                video::Filter::origin(c).is_some()
            } else {
                c.home() == "Клипы"
            }
        });
        review.refresh(all);
    }

    pub(super) fn review_for_editor(&self) -> Option<(usize, usize, usize)> {
        let id = self.editor.current_clip_id()?;
        let review = self
            .lists
            .iter()
            .filter_map(|l| l.paused_review.as_deref())
            .find(|review| review.current().is_some_and(|clip| clip.id == id))?;
        let (at, total) = review.position();
        Some((review.mode, at, total))
    }

    pub(super) fn return_to_review(&mut self, ctx: &Context, now: f64) {
        let Some((mode, _, _)) = self.review_for_editor() else {
            return;
        };
        let tab = if mode == VIDEO_LIST { VIDEO_TAB } else { 0 };
        self.go_tab(tab, now);
        if self.tab == tab {
            if mode == VIDEO_LIST {
                self.cinema.visible = false;
                self.video.results = false;
            }
            self.begin_quick_review(ctx, mode, &[]);
        }
    }

    pub(super) fn quick_review_dialog(&mut self, ctx: &Context, p: &Pal, now: f64) {
        if !self.quick_review_active() {
            return;
        }
        let mut review = self.quick_review.take().unwrap();
        let draft = review
            .current()
            .is_some_and(|c| self.editor.has_draft(&c.id));
        let action = review.show(ctx, p, draft);
        match action {
            Some(Action::Cancel) => return,
            Some(Action::Pause | Action::Edit) => {
                let mut current = review.current().cloned();
                if action == Some(Action::Edit) && review.reader.open && !review.viewer.changed_source()
                    && !review.messages.is_empty() && let Some(clip) = current.as_mut() {
                    crate::chat_lines::open_with_chat(clip, review.viewer.editor_position());
                }
                review.suspend();
                let mode = review.mode;
                self.lists[mode].paused_review = Some(Box::new(review));
                if action == Some(Action::Edit) {
                    self.open_editor(current, now);
                }
                ctx.request_repaint();
                return;
            }
            Some(Action::Select | Action::Template | Action::Open) => {
                self.refresh_review(&mut review);
                let selected = review.selected(&review.clips);
                if selected.is_empty() {
                    self.say_hint(crate::t("Выбранных клипов больше нет в этом списке."));
                    return;
                }
                // Respect the user's filters unless they'd hide a chosen clip.
                let mode = review.mode;
                if review.selected(&self.visible(mode)).len() < selected.len() {
                    self.lists[mode].kind = ALL;
                    if review.selected(&self.visible(mode)).len() < selected.len() {
                        self.lists[mode].search.clear();
                        if mode == VIDEO_LIST {
                            self.show_video_clips(ALL);
                        }
                        self.lists[mode].moments.reveal_all();
                    }
                }
                let list = &mut self.lists[mode];
                list.sel = selected.iter().map(|c| c.id.clone()).collect();
                list.anchor = selected.first().map(|c| c.id.clone());
                list.reveal = None;
                match action {
                    Some(Action::Template) => self.editor.begin_batch(&selected),
                    Some(Action::Open) => self.open_editor_group(selected, now),
                    _ => {}
                }
                ctx.request_repaint();
                return;
            }
            Some(Action::Undo | Action::Keep | Action::Skip) => {
                if action == Some(Action::Undo) {
                    review.decisions.undo();
                } else {
                    review.decisions.decide(action == Some(Action::Keep));
                }
                review.load(ctx);
            }
            None => (),
        }
        self.quick_review = Some(review);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn clips() -> Vec<Clip> {
        (0..5)
            .map(|i| Clip {
                id: i.to_string(),
                ..Default::default()
            })
            .collect()
    }
    #[test]
    fn gate31_return_from_editor_keeps_decisions_even_when_filter_changes() {
        let all = clips();
        let mut review = Review::new(0, &all[..3]);
        review.decisions.decide(true);
        // Clip 1 is in Drafts now. The remaining originals may have been
        // re-sorted or extended by background work in the meantime.
        let originals = vec![all[3].clone(), all[2].clone(), all[0].clone()];
        assert!(!review.matches(0, &originals));
        review.refresh(originals.iter().chain(&all[1..2]));
        assert!(review.matches(0, &all[..3]));
        assert!(!review.matches(VIDEO_LIST, &originals));
        assert_eq!(review.current().unwrap().id, "1");
        assert_eq!(review.decisions.count, 1);
        review.decisions.decide(true);
        assert_eq!(review.selected(&review.clips).len(), 2);

        // A genuine removal prunes only that decision. A new clip never joins.
        review.refresh(all[1..].iter().rev());
        assert_eq!(review.position(), (2, 2));
        assert_eq!(review.current().unwrap().id, "2");
        assert_eq!(review.decisions.count, 1);
        assert_eq!(review.selected(&review.clips)[0].id, "1");
        review.refresh(all[1..2].iter());
        assert!(review.current().is_none());
        assert_eq!(review.decisions.count, 1);
        review.decisions.undo();
        assert_eq!(review.current().unwrap().id, "1");
    }

    #[test]
    fn gate31_dismissal_preserves_review_on_escape_and_backdrop() {
        const CHILD: &str = "FC_REVIEW_DISMISS_TEST";
        if std::env::var_os(CHILD).is_none() {
            let dir = crate::export_queue::testkit::temporary();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", std::thread::current().name().unwrap(), "--nocapture"])
                .env(CHILD, &dir.0)
                .env("FC_PROFILE_DIR", dir.0.join("profile"))
                .env("FC_TEST", &dir.0)
                .output()
                .unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            return;
        }
        let profile = std::path::PathBuf::from(std::env::var_os(CHILD).unwrap()).join("profile");
        assert_eq!(store::app_dir(), profile);
        let all = clips();
        let ctx = Context::default();
        let mut app = App::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
        let frame = |app: &mut App, events| {
            let p = app.pal;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(920.,610.))),
                focused: true, events, ..Default::default()
            };
            ctx.run_ui(input, |_| app.quick_review_dialog(&ctx, &p, 1.)).textures_delta.clear();
        };
        let escape = || egui::Event::Key {
            key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Default::default(),
        };
        for choices in [vec![true], vec![false], vec![true, false, true]] {
            let mut r = Review::new(0, &all[..3]);
            for &keep in &choices { r.decisions.decide(keep); }
            app.quick_review = Some(r);
            for _ in 0..4 { frame(&mut app, vec![]); }
            if choices.len() == 3 {
                let pos = egui::pos2(5., 5.);
                for pressed in [true, false] {
                    frame(&mut app, vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                        pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default(),
                    }]);
                }
            } else {
                frame(&mut app, vec![escape()]);
                frame(&mut app, vec![egui::Event::Key {
                    key: Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: Default::default(),
                }]);
            }
            assert!(!app.quick_review_active());
            assert!(app.lists[0].sel.is_empty());
            let saved = app.lists[0].paused_review.as_ref().expect("dismissal lost review");
            assert_eq!(saved.position(), ((choices.len()+1).min(3), 3));
            app.begin_quick_review(&ctx, 0, &all[..3]);
            let resumed = app.quick_review.take().unwrap();
            assert_eq!(resumed.decisions.keep, choices);
            assert!(app.lists[0].paused_review.is_none());
        }
        app.quick_review = Some(Review::new(0, &all[..3]));
        for _ in 0..4 { frame(&mut app, vec![]); }
        frame(&mut app, vec![escape()]);
        assert!(!app.quick_review_active() && app.lists[0].paused_review.is_none());
    }

    #[test]
    fn visible_review_pause_preserves_skips_and_results_without_blocking_finish() {
        let all = clips();
        let ctx = Context::default();
        w::setup_fonts(&ctx);
        let p = w::palette("dark");
        w::apply_style(&ctx, &p);
        for (choices, label, expected) in [
            (vec![], "Отложить", Some(Action::Pause)),
            (vec![false, false], "Готово", None),
            (vec![false, false], "Отложить", Some(Action::Pause)),
            (vec![true], "Готово", Some(Action::Select)),
            (vec![true, false, true], "Отложить", Some(Action::Pause)),
            (vec![true, false, true], "Выделить в списке", Some(Action::Select)),
            (vec![false; 3], "Отложить", Some(Action::Pause)),
            (vec![false; 3], "Закрыть", Some(Action::Cancel)),
        ] {
            let mut review = Review::new(0, &all[..3]);
            for &keep in &choices { review.decisions.decide(keep); }
            review.messages.push(crate::chat_lines::ChatLine::new(1., "Test", "Chat", None).unwrap());
            let mut frame = |events| {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(620., 450.))),
                    focused: true, events, ..Default::default()
                };
                let mut action = None;
                ctx.run_ui(input, |_| {
                    action = review.show(&ctx, &p, false).or(action);
                }).textures_delta.clear();
                action
            };
            for _ in 0..4 { frame(vec![]); }
            let button = |label: &str| w::test_button_rect(&ctx, label).expect(label);
            let pause = button("Отложить");
            if choices.len() < 3 {
                assert!(button("Чат").right() < pause.left());
                assert!(pause.right() < button("Готово").left());
                assert!(button("Готово").right() <= 620.);
            }
            let pos = button(label).center();
            let mut result = None;
            for pressed in [true, false] {
                result = frame(vec![egui::Event::PointerMoved(pos), egui::Event::PointerButton {
                    pos, pressed, button: egui::PointerButton::Primary, modifiers: Default::default(),
                }]).or(result);
            }
            assert!(result == expected, "{choices:?} · {label}");
            assert_eq!(review.decisions.keep, choices);
        }
    }

    #[test]
    fn skipping_keeps_every_file_and_back_undoes_only_the_last_choice() {
        let clips = clips();
        let mut review = Review::new(0, &clips);
        review.decisions.undo();
        for keep in [false, true, true, false, true] {
            review.decisions.decide(keep);
        }
        assert!(review.current().is_none());
        assert_eq!(review.decisions.count, 3);
        review.decisions.undo();
        assert_eq!(review.current().unwrap().id, "4");
        review.decisions.decide(false);
        assert_eq!(review.decisions.count, 2);
        let ids = review
            .selected(&clips)
            .into_iter()
            .map(|c| c.id)
            .collect::<Vec<_>>();
        assert_eq!(ids, ["1", "2"]);
        assert_eq!(review.selected(&clips[2..]).len(), 1);
        assert_eq!(review.clips.len(), 5);
        assert!(review.matches(0, &clips));
        assert!(!review.matches(VIDEO_LIST, &clips));
        assert!(!review.matches(0, &clips[1..]));
    }
}
