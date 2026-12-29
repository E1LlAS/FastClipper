//! Opt-in viewer votes. Raw messages and author identities never leave this process.
use super::{Pending, Settings};
use crate::{
    score, store,
    w::{self, Pal},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};

pub const BY: &str = "команда чата";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rules {
    pub enabled: bool,
    pub commands: String,
    pub minimum: u32,
    pub window: u32,
    pub moderators: bool,
    pub before: u32,
    pub after: u32,
    pub cooldown: u32,
    pub marker_only: bool,
}
impl Default for Rules {
    fn default() -> Self {
        Self {
            enabled: false,
            commands: "!clip !клип !момент".into(),
            minimum: 3,
            window: 12,
            moderators: false,
            before: 30,
            after: 10,
            cooldown: 45,
            marker_only: true,
        }
    }
}
impl Rules {
    pub fn normalize(&mut self) {
        self.minimum = self.minimum.clamp(1, 1000);
        self.window = self.window.clamp(2, 120);
        self.cooldown = self.cooldown.clamp(5, 1800);
        self.before = self.before.clamp(1, 120);
        self.after = self.after.min(60);
        self.commands = self.commands.chars().take(512).collect();
    }
    fn tokens(&self) -> HashSet<String> {
        self.commands
            .split(|c: char| c.is_whitespace() || matches!(c, ',' | ';'))
            .filter(|s| {
                s.starts_with('!')
                    && s.len() > 1
                    && s.len() <= 65
                    && s[1..]
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-'))
            })
            .map(str::to_lowercase)
            .take(32)
            .collect()
    }
    pub fn controls(&mut self, ui: &mut egui::Ui, p: &Pal) {
        w::check(
            ui,
            p,
            &mut self.enabled,
            "Отмечать моменты по командам зрителей",
        );
        if !self.enabled {
            return;
        }
        w::wrap(
            ui,
            p,
            crate::t("Читаем чат без отправки сообщений. Один автор даёт один голос. После порога новые голоса дополняют ту же метку в течение окна подсчёта. Команды через пробел, до 32 вариантов."),
            w::T_HINT,
            true,
        );
        w::input(
            ui,
            p,
            &mut self.commands,
            "!clip !клип !момент",
            ui.available_width(),
        );
        if self.tokens().is_empty() {
            w::wrap(
                ui,
                p,
                crate::t("Нет активных команд. Начни с ! и добавь буквы или цифры."),
                w::T_HINT,
                false,
            );
        }
        let mut mode = usize::from(!self.marker_only);
        w::seg(
            ui,
            p,
            "viewer_actions",
            &["Метка на шкале", "Создать клип"],
            &mut mode,
        );
        self.marker_only = mode == 0;
        w::check(
            ui,
            p,
            &mut self.moderators,
            "Только модераторы и владелец канала",
        );
        if self.moderators {
            w::wrap(
                ui,
                p,
                crate::t("Без подтверждённой роли голос не учитывается."),
                w::T_HINT,
                true,
            );
        }
        ui.horizontal_wrapped(|ui| {
            w::label(ui, p, crate::t("Зрителей"), w::T_TEXT, false);
            w::number(ui, egui::DragValue::new(&mut self.minimum).range(1..=1000));
            w::label(ui, p, crate::t("за"), w::T_TEXT, false);
            w::number(
                ui,
                egui::DragValue::new(&mut self.window)
                    .range(2..=120)
                    .suffix(crate::t(" с")),
            );
            w::label(ui, p, crate::t("Пауза"), w::T_TEXT, false);
            w::number(
                ui,
                egui::DragValue::new(&mut self.cooldown)
                    .range(5..=1800)
                    .suffix(crate::t(" с")),
            );
        });
        ui.horizontal_wrapped(|ui| {
            w::label(ui, p, crate::t("До команды"), w::T_TEXT, false);
            w::number(
                ui,
                egui::DragValue::new(&mut self.before)
                    .range(1..=120)
                    .suffix(crate::t(" с")),
            );
            w::label(ui, p, crate::t("После"), w::T_TEXT, false);
            w::number(
                ui,
                egui::DragValue::new(&mut self.after)
                    .range(0..=60)
                    .suffix(crate::t(" с")),
            );
        });
        w::wrap(
            ui,
            p,
            if self.marker_only {
                crate::t("Метки появятся в «Записи → Метки чата». Команда сама по себе не создаёт видео.")
            } else {
                crate::t("При достижении порога клип сохраняется независимо от оценки. Учитываются настройки источника и Twitch.")
            },
            w::T_HINT,
            true,
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vote {
    pub at: f64,
    pub viewers: u32,
    pub first: bool,
}

#[derive(Default)]
pub struct Inbox {
    rules: Rules,
    tokens: HashSet<String>,
    votes: HashMap<String, f64>,
    last: Option<f64>,
    ready: VecDeque<Vote>,
    filter: score::ChatFilter,
    pub activity: VecDeque<(f64, bool)>,
}
impl Inbox {
    pub fn configure(&mut self, rules: &Rules) {
        if self.rules != *rules {
            let mut next = rules.clone();
            next.normalize();
            if self.rules == next {
                return;
            }
            self.rules = next;
            self.tokens = self.rules.tokens();
            self.votes.clear();
            self.ready.clear();
            self.last = None;
        }
    }

    pub fn push(
        &mut self,
        at: f64,
        author: &str,
        message: &str,
        moderator: bool,
        reaction: bool,
        activity: bool,
    ) {
        if !at.is_finite()
            || at < 0.
            || author.len() > 256
            || message.len() > 16_384
            || score::contains_link(message)
        {
            return;
        }
        let command = self.rules.enabled
            && message.split_whitespace().next().is_some_and(|s| {
                s.len() <= 65 && s.starts_with('!') && self.tokens.contains(&s.to_lowercase())
            });
        if !command {
            if activity && self.filter.accept(at, author) {
                if self.activity.len() >= 100_000 {
                    self.activity.pop_front();
                }
                self.activity.push_back((at, reaction));
            }
            return;
        }
        // A command never counts as a separate automatic chat burst, even in marker-only mode.
        let author = author.trim();
        if author.is_empty()
            || author.chars().any(char::is_control)
            || (self.rules.moderators && !moderator)
        {
            return;
        }
        let window = self.rules.window as f64;
        let author = author.to_lowercase();
        if let Some(last) = self.last {
            let age = at - last;
            if age < 0. {
                return;
            }
            if age <= window {
                // Keep the entire threshold cohort until this mark closes. Repeated
                // votes cannot extend the window or cause a second export.
                if self.votes.len() < 100_000 && self.votes.insert(author, at).is_none() {
                    self.notify(last, false);
                }
                return;
            }
            self.votes.clear();
            if age < self.rules.cooldown as f64 {
                return;
            }
            self.last = None;
        }
        self.votes.retain(|_, t| at - *t <= window && *t <= at);
        self.votes.insert(author, at);
        if self.votes.len() >= self.rules.minimum as usize {
            self.last = Some(at);
            self.notify(at, true);
        }
    }
    fn notify(&mut self, at: f64, first: bool) {
        let viewers = self.votes.len() as u32;
        if let Some(last) = self.ready.back_mut().filter(|v| v.at == at) {
            last.viewers = viewers;
        } else if self.ready.len() < 32 {
            self.ready.push_back(Vote { at, viewers, first });
        }
    }
    pub fn take(&mut self, now: f64) -> (Vec<(f64, bool)>, Vec<Vote>) {
        if self
            .last
            .is_some_and(|t| now - t > self.rules.window as f64)
        {
            self.votes.clear();
        }
        while self.activity.front().is_some_and(|e| now - e.0 > 400.) {
            self.activity.pop_front();
        }
        (
            self.activity.iter().copied().collect(),
            self.ready.drain(..).collect(),
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Mark {
    pub login: String,
    pub title: String,
    pub at: u64,
    pub start: Option<u64>,
    pub youtube_id: Option<String>,
    pub viewers: u32,
    pub before: u32,
    pub after: u32,
    pub marker_only: bool,
}
impl Mark {
    pub fn offset(&self) -> Option<u64> {
        self.at.checked_sub(self.start?)
    }
    pub fn key(login: &str, at: u64) -> String {
        let digest = Sha256::digest(login.as_bytes());
        format!("{at}-{digest:x}")
    }
    pub fn save(&self) -> Result<(), String> {
        let dir = store::app_dir().join("viewer-marks");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join(format!("{}.json", Self::key(&self.login, self.at)));
        store::write_json(&path, self).map_err(|e| e.to_string())
    }
    pub fn latest(login: &str, at: u64) -> Option<Self> {
        let path = store::app_dir()
            .join("viewer-marks")
            .join(format!("{}.json", Self::key(login, at)));
        store::read_json::<Self>(&path).filter(|m| m.login == login && m.at == at)
    }
}
pub fn update_clip(e: &crate::engine::Engine, mark: &Mark) {
    let mut store = e.store.lock().unwrap();
    if apply_votes(&mut store.clips, mark) {
        store.save();
        drop(store);
        e.emit(crate::engine::Event::Clips);
    }
}
fn apply_votes(clips: &mut [store::Clip], mark: &Mark) -> bool {
    let key = Mark::key(&mark.login, mark.at);
    let Some(c) = clips.iter_mut().find(|c| {
        (c.source == "OBS" || c.source == "Эфир" && c.login == mark.login)
            && c.rest.get("viewer_mark_id").and_then(|v| v.as_str()) == Some(&key)
    }) else {
        return false;
    };
    let votes = c
        .rest
        .get("viewer_votes")
        .and_then(|v| v.as_u64())
        .unwrap_or_default();
    if votes < mark.viewers as u64 {
        c.rest.insert("viewer_votes".into(), mark.viewers.into());
        return true;
    }
    false
}
pub fn all() -> Vec<Mark> {
    let mut marks = std::fs::read_dir(store::app_dir().join("viewer-marks"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            e.path().extension().is_some_and(|s| s == "json")
                && e.metadata().is_ok_and(|m| m.len() <= 64 * 1024)
        })
        .filter_map(|e| store::read_json::<Mark>(&e.path()))
        .collect::<Vec<_>>();
    marks.sort_by_key(|m| std::cmp::Reverse(m.at));
    marks
}

pub fn enqueue(pending: &mut Vec<Pending>, opts: &Settings, vote: Vote) {
    if !opts.viewer.enabled || opts.viewer.marker_only {
        return;
    }
    let Vote { at, viewers, first } = vote;
    if let Some(m) = pending.iter_mut().find(|m| m.by == BY && m.event == at) {
        m.viewers = m.viewers.max(viewers);
        return;
    }
    if !first {
        return;
    }
    let rule = &opts.viewer;
    pending.retain(|m| !matches!(m.by, "чат" | "звук" | "эмоция") || (m.event - at).abs() > 12.);
    let mut m = Pending::new(at, BY, None, opts);
    m.viewers = viewers;
    m.pre = rule.before;
    m.post = rule.after;
    m.due = at + m.post as f64;
    pending.push(m);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn late_votes_update_only_an_obs_clip_with_the_right_id() {
        let mark = Mark {
            login: "channel".into(),
            at: 123,
            start: None,
            youtube_id: None,
            title: "test".into(),
            viewers: 14,
            before: 15,
            after: 5,
            marker_only: false,
        };
        let mut clips = vec![
            store::Clip {
                source: "OBS".into(),
                ..Default::default()
            };
            3
        ];
        clips[1]
            .rest
            .insert("viewer_mark_id".into(), Mark::key("other", 123).into());
        clips[2]
            .rest
            .insert("viewer_mark_id".into(), Mark::key("channel", 123).into());
        clips[2].rest.insert("viewer_votes".into(), 2.into());
        assert!(apply_votes(&mut clips, &mark));
        assert!(!apply_votes(&mut clips, &mark));
        assert_eq!(clips[2].rest["viewer_votes"], 14);
        assert!(
            clips[..2]
                .iter()
                .all(|c| !c.rest.contains_key("viewer_votes"))
        );
    }
    #[test]
    fn only_distinct_current_authorized_votes_trigger_once() {
        let mut inbox = Inbox::default();
        let mut rules = Rules {
            moderators: true,
            minimum: 2,
            commands: "!мои, !clip".into(),
            ..Default::default()
        };
        inbox.configure(&rules);
        let vote = |box_: &mut Inbox, t: f64, id: &str, text: &str, role: bool| {
            box_.push(t, id, text, role, false, true)
        };
        vote(&mut inbox, 1., "a", "!clip", true);
        rules.enabled = true;
        inbox.configure(&rules);
        vote(&mut inbox, 2., "b", "!МОИ", true);
        vote(&mut inbox, 3., "B", "!clip", true);
        vote(&mut inbox, 4., "c", "!clip", false);
        vote(&mut inbox, 4., "", "!clip", true);
        vote(&mut inbox, 4., "c", "!clipper", true);
        vote(&mut inbox, 4., "d", "!clip https://t.tv/x", true);
        vote(&mut inbox, 16., "c", "!clip", true);
        assert!(inbox.take(16.).1.is_empty());
        vote(&mut inbox, 17., "a", "!мои этот момент", true);
        vote(&mut inbox, 18., "c", "!clip", true);
        vote(&mut inbox, 19., "d", "!clip", true);
        assert_eq!(
            inbox.take(20.).1,
            vec![Vote {
                at: 17.,
                viewers: 3,
                first: true
            }]
        );
        vote(&mut inbox, 63., "a", "!clip", true);
        vote(&mut inbox, 63., "b", "!clip", true);
        assert_eq!(
            inbox.take(63.).1,
            vec![Vote {
                at: 63.,
                viewers: 2,
                first: true
            }]
        );
    }
    #[test]
    fn markers_never_create_clips_or_count_as_bursts() {
        let mut s = Settings::default();
        s.viewer.enabled = true;
        let mut inbox = Inbox::default();
        inbox.configure(&s.viewer);
        for id in ["a", "b", "c"] {
            inbox.push(30., id, "!Клип", false, false, true);
        }
        let (activity, marks) = inbox.take(30.);
        assert!(activity.is_empty());
        assert_eq!(
            marks,
            vec![Vote {
                at: 30.,
                viewers: 3,
                first: true
            }]
        );
        let mut jobs = vec![];
        enqueue(&mut jobs, &s, marks[0]);
        assert!(jobs.is_empty());
        s.viewer.marker_only = false;
        jobs.push(Pending::new(28., "чат", None, &s));
        enqueue(&mut jobs, &s, marks[0]);
        assert_eq!(jobs.len(), 1);
        assert_eq!((jobs[0].by, jobs[0].viewers, jobs[0].due), (BY, 3, 40.));
        assert!(s.accepts(&jobs[0]));
        s.viewer.enabled = false;
        assert!(!s.accepts(&jobs[0]));
    }
    #[test]
    fn sliding_window_and_late_votes_update_the_same_mark_without_exporting_twice() {
        let mut s = Settings::default();
        s.viewer = Rules {
            enabled: true,
            minimum: 2,
            window: 10,
            marker_only: false,
            ..Default::default()
        };
        let mut inbox = Inbox::default();
        inbox.configure(&s.viewer);
        let vote = |b: &mut Inbox, t, id: &str| b.push(t, id, "!clip", false, true, true);
        vote(&mut inbox, 0., "A");
        vote(&mut inbox, 9., "a");
        vote(&mut inbox, 11., "B");
        let mut jobs = vec![];
        let first = inbox.take(11.).1;
        assert_eq!(
            first,
            [Vote {
                at: 11.,
                viewers: 2,
                first: true
            }]
        );
        enqueue(&mut jobs, &s, first[0]);
        for i in 0..12 {
            vote(&mut inbox, 12., &format!("viewer{i}"));
        }
        vote(&mut inbox, 13., "B");
        let late = inbox.take(13.).1;
        assert_eq!(
            late,
            [Vote {
                at: 11.,
                viewers: 14,
                first: false
            }]
        );
        enqueue(&mut jobs, &s, late[0]);
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].viewers, 14);
        jobs.clear();
        enqueue(&mut jobs, &s, late[0]);
        assert!(jobs.is_empty());
        for id in ["A", "B"] {
            vote(&mut inbox, 22., id);
        }
        assert!(inbox.take(22.).1.is_empty());
        assert_ne!(Mark::key("foo", 11), Mark::key("bar", 11));
    }
}
