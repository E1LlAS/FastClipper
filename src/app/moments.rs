//! A library projection only. Clips, files and projects remain independent.
use super::*;
use crate::store::twitch_recording_id as twitch_id;
use std::collections::HashMap;

#[derive(Default, Clone, PartialEq, Eq)]
enum Scope {
    #[default]
    All,
    Grouped,
    Only(String),
}

#[derive(Default)]
pub(super) struct View {
    scope: Scope,
    all: bool,
    exceptions: HashSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Recording {
    Twitch(String),
    Kick(String),
    YouTube(String),
    Live(String, i64),
}

fn recording(c: &Clip) -> Option<Recording> {
    if c.edited() || c.is_compilation() || c.is_full_recording() {
        return None;
    }
    if let Some(id) = c
        .rest
        .get("recording_id")
        .and_then(|v| v.as_str())
        .and_then(twitch_id)
        && !crate::kick::is(&c.login)
        && !crate::youtube_live::is(&c.login)
        && !c.slug.starts_with(crate::kick::CLIP_PREFIX)
    {
        return Some(Recording::Twitch(id.into()));
    }
    for url in c
        .rest
        .get("recording_url")
        .and_then(|v| v.as_str())
        .into_iter()
        .chain([c.url.as_str()])
    {
        if url.is_empty() {
            continue;
        }
        if let Some(id) = crate::yt_preview::video_id(url) {
            return Some(Recording::YouTube(id.into()));
        }
        if let Some(id) = crate::kick::parse_vod_id(url) {
            return Some(Recording::Kick(id));
        }
        if let Ok(parsed) = url::Url::parse(url)
            && matches!(parsed.scheme(), "http" | "https")
            && parsed.username().is_empty()
            && parsed.password().is_none()
            && matches!(
                parsed.host_str(),
                Some("twitch.tv" | "www.twitch.tv" | "m.twitch.tv")
            )
            && let Some(id) = parsed
                .path()
                .trim_end_matches('/')
                .strip_prefix("/videos/")
                .and_then(twitch_id)
        {
            return Some(Recording::Twitch(id.into()));
        }
    }
    let started = c.broadcast_start()?;
    let login = c.login.trim();
    if login.is_empty() {
        return None;
    }
    // The persisted login includes the provider marker for Kick / YouTube.
    let key = if crate::youtube_live::is(login) {
        login.to_owned()
    } else {
        login.to_lowercase()
    };
    Some(Recording::Live(key, started))
}

fn offset(c: &Clip) -> Option<f64> {
    let time = c.rest.get("source_offset")?.as_f64()?;
    (time.is_finite() && (0.0..=u32::MAX as f64).contains(&time)).then_some(time)
}

fn display_time(sec: u64) -> String {
    format!("{:02}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60)
}

impl Recording {
    fn describe(&self, c: &Clip) -> (String, String) {
        let (key, source) = match self {
            Self::Twitch(id) => (format!("tw:{id}"), format!("Twitch · {id}")),
            Self::YouTube(id) => (format!("yt:{id}"), format!("YouTube · {id}")),
            Self::Kick(id) => (
                id.clone(),
                format!(
                    "Kick · {}",
                    id.rsplit(':')
                        .next()
                        .unwrap_or(id)
                        .chars()
                        .take(8)
                        .collect::<String>()
                ),
            ),
            Self::Live(login, at) => {
                let when = chrono::DateTime::from_timestamp(*at, 0)
                    .unwrap()
                    .with_timezone(&chrono::Local);
                (
                    format!("live:{login}:{at}"),
                    when.format("%d.%m.%Y %H:%M").to_string(),
                )
            }
        };
        let login = crate::kick::show(&c.login);
        (
            key,
            if login.is_empty() {
                source
            } else {
                format!("{login} · {source}")
            },
        )
    }
}

#[derive(Debug, PartialEq)]
pub(super) enum Original {
    Web(String),
    File(String),
}

pub(super) fn original(c: &Clip) -> Option<(Original, f64)> {
    if c.is_full_recording() || c.edited() || c.is_compilation() {
        return None;
    }
    // A clip start and the reaction that triggered it can be seconds apart.
    // Never use the wall clock or a creation date as a seek position.
    let at = offset(c)?;
    let seconds = at.floor() as u64;
    let target = match recording(c) {
        Some(Recording::Twitch(id)) => Original::Web(format!(
            "{}?t={}h{}m{}s",
            twitch::vod_page(&id),
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )),
        Some(Recording::YouTube(id)) => {
            Original::Web(format!("https://www.youtube.com/watch?v={id}&t={seconds}s"))
        }
        Some(Recording::Kick(id)) => {
            Original::Web(format!("{}?t={seconds}", crate::kick::vod_web_url(&id)?))
        }
        _ => {
            let file = c.rest.get("source_path")?.as_str()?;
            let path = Path::new(file);
            if !path.is_absolute()
                || file.starts_with(['\\', '/'])
                || file.contains('\0')
                || !crate::edit::VID_EXT.iter().any(|ext| {
                    path.extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|s| s.eq_ignore_ascii_case(ext))
                })
            {
                return None;
            }
            Original::File(file.into())
        }
    };
    Some((target, at))
}

struct Episode {
    key: String,
    name: String,
    count: usize,
}

#[derive(Clone)]
pub(super) struct Variant {
    key: String,
    count: usize,
    open: bool,
}

#[derive(Default)]
pub(super) struct Decorations {
    variants: HashMap<String, Variant>,
    broadcasts: HashMap<String, String>,
}

impl Decorations {
    pub(super) fn episode(&self, c: &Clip) -> Option<&str> {
        self.broadcasts.get(&c.id).map(String::as_str)
    }
}

pub(super) struct Projection {
    pub(super) clips: Vec<Clip>,
    pub(super) decoration: Decorations,
    episodes: Vec<Episode>,
    other: usize,
    groups: usize,
}

#[derive(Clone, Copy)]
struct Span {
    episode: usize,
    index: usize,
    start: f64,
    len: f64,
}

fn same_moment(a: Span, b: Span) -> bool {
    let shorter = a.len.min(b.len);
    let common = (a.start + a.len).min(b.start + b.len) - a.start.max(b.start);
    a.episode == b.episode
        && (a.start - b.start).abs() <= 5.
        && (a.len - b.len).abs() <= shorter * 0.5
        && common >= 0.8 * shorter
        && ((a.start + a.len * 0.5) - (b.start + b.len * 0.5)).abs() <= 5.
}

fn views(clip: &Clip) -> u64 {
    clip.rest
        .get("views")
        .and_then(|v| v.as_u64())
        .unwrap_or_default()
}

impl View {
    fn toggle(&mut self, key: &str) {
        if !self.exceptions.remove(key) {
            self.exceptions.insert(key.into());
        }
    }

    pub(super) fn project(&self, clips: Vec<Clip>) -> Projection {
        let mut episodes = Vec::<Episode>::new();
        let mut lookup = HashMap::<Recording, usize>::new();
        let mut spans = Vec::new();
        let mut other = 0;
        let mut indices = Vec::with_capacity(clips.len());
        for (i, c) in clips.iter().enumerate() {
            let Some(record) = recording(c) else {
                indices.push(None);
                other += 1;
                continue;
            };
            let episode = *lookup.entry(record.clone()).or_insert_with(|| {
                let (key, name) = record.describe(c);
                episodes.push(Episode {
                    key,
                    name,
                    count: 0,
                });
                episodes.len() - 1
            });
            episodes[episode].count += 1;
            indices.push(Some(episode));
            if c.source == "Клип зрителей"
                && !c.id.is_empty()
                && let Some(start) = offset(c)
            {
                let len = c
                    .rest
                    .get("source_length")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(c.duration);
                if len.is_finite() && len > 0. {
                    spans.push(Span {
                        episode,
                        index: i,
                        start,
                        len,
                    });
                }
            }
        }
        let filter = if let Scope::Only(wanted) = &self.scope {
            episodes.iter().position(|g| g.key == *wanted)
        } else {
            None
        };
        let mut order: Vec<_> = (0..clips.len())
            .filter(|&i| filter.is_none() || indices[i] == filter)
            .collect();
        if self.scope == Scope::Grouped {
            order.sort_by_key(|&i| indices[i].unwrap_or(usize::MAX));
        }
        // Compare with the first interval, never the previous one. A chain of
        // small overlaps cannot swallow an entire stream of different events.
        spans.sort_by(|a, b| {
            a.episode
                .cmp(&b.episode)
                .then(a.start.total_cmp(&b.start))
                .then(a.index.cmp(&b.index))
        });
        let mut clusters = Vec::<Vec<usize>>::new();
        let mut anchor = None;
        for span in spans {
            if anchor.is_none_or(|first| !same_moment(first, span)) {
                anchor = Some(span);
                clusters.push(Vec::new());
            }
            clusters.last_mut().unwrap().push(span.index);
        }
        let mut owners = vec![None; clips.len()];
        for (g, members) in clusters.iter_mut().enumerate().filter(|(_, v)| v.len() > 1) {
            members.sort_by(|&i, &j| {
                let a = &clips[i];
                let b = &clips[j];
                b.displayed_rating()
                    .cmp(&a.displayed_rating())
                    .then_with(|| views(b).cmp(&views(a)))
                    .then_with(|| a.id.cmp(&b.id))
            });
            for &i in members.iter() {
                owners[i] = Some(g);
            }
        }
        let mut decoration = Decorations::default();
        let mut groups = 0;
        let mut take = Vec::with_capacity(order.len());
        for i in order {
            let Some(g) = owners[i] else {
                take.push(i);
                continue;
            };
            let members = std::mem::take(&mut clusters[g]);
            let Some(&leader) = members.first() else {
                continue;
            };
            let key = members
                .iter()
                .map(|&ix| clips[ix].id.as_str())
                .min()
                .unwrap()
                .to_owned();
            let open = self.all ^ self.exceptions.contains(&key);
            decoration.variants.insert(
                clips[leader].id.clone(),
                Variant {
                    key,
                    count: members.len(),
                    open,
                },
            );
            groups += 1;
            if open {
                take.extend(members);
            } else {
                take.push(leader);
            }
        }
        let mut source: Vec<_> = clips.into_iter().map(Some).collect();
        let mut clips = Vec::with_capacity(take.len());
        for i in take {
            let c = source[i].take().unwrap();
            if self.scope == Scope::Grouped {
                let label = indices[i]
                    .map(|idx| episodes[idx].name.as_str())
                    .unwrap_or(crate::t("Эфир неизвестен"));
                decoration.broadcasts.insert(c.id.clone(), label.to_owned());
            }
            clips.push(c);
        }
        Projection {
            clips,
            decoration,
            episodes,
            other,
            groups,
        }
    }

    pub(super) fn toolbar(
        &mut self,
        ui: &mut Ui,
        p: &Pal,
        mode: usize,
        projection: &Projection,
    ) -> bool {
        let episodes = &projection.episodes;
        if let Scope::Only(key) = &self.scope
            && !episodes.iter().any(|g| &g.key == key)
        {
            self.scope = Scope::All;
        }
        let selector = episodes.len() > 1 || !episodes.is_empty() && projection.other > 0;
        if !selector && projection.groups == 0 {
            return false;
        }
        let before = (self.scope.clone(), self.all);
        ui.horizontal_wrapped(|ui|{
            if selector {
                let caption=match &self.scope {
                    Scope::All=>crate::t("Все эфиры").into(),Scope::Grouped=>crate::t("По эфирам").into(),
                    Scope::Only(key)=>episodes.iter().find(|g|g.key==*key).map(|g|g.name.clone()).unwrap_or_default(),
                };
                let width=(ui.available_width()-if projection.groups>0 {208.} else {0.}).clamp(155.,340.);
                let combo=egui::ComboBox::from_id_salt(("broadcast_filter",mode)).width(width).truncate().selected_text(&caption);
                w::GlassCombo::show_combo(combo,ui,|ui|{
                    ui.fc_value(&mut self.scope,Scope::All,crate::t("Все эфиры"));
                    ui.fc_value(&mut self.scope,Scope::Grouped,crate::t("По эфирам"));
                    ui.separator();
                    for entry in episodes {
                        let name=format!("{} · {}",entry.name,entry.count);
                        ui.fc_value(&mut self.scope,Scope::Only(entry.key.clone()),&name).on_hover_text(&name);
                    }
                }).response.on_hover_text(crate::t("Сгруппировать клипы или оставить один конкретный эфир"));
            }
            if projection.groups>0 {
                let label=if self.all {crate::t("Свернуть дубли")} else {crate::t("Все варианты")};
                if w::button(ui,p,label,Kind::Soft).on_hover_text(crate::t("Варианты одного момента отсортированы по оценке и просмотрам. Все файлы остаются на диске.")).clicked() {
                    self.all = !self.all;
                    self.exceptions.clear();
                }
            }
        });
        before != (self.scope.clone(), self.all)
    }
}

enum Activation {
    Variants(String),
    Source(Original, f64),
}

impl App {
    fn open_original(&mut self, ui: &Ui, original: Original, at: f64) {
        match original {
            Original::Web(url) => ui.ctx().open_url(egui::OpenUrl::new_tab(url)),
            Original::File(path) => {
                if !Path::new(&path).is_file() {
                    self.say_hint(crate::t("Файл исходной записи не найден."));
                } else {
                    self.open_local_moment(path, at);
                }
            }
        }
    }

    /// The small controls use their own ids. Their clicks must not select,
    /// double-click or open the clip behind them.
    pub(super) fn moment_buttons(
        &mut self,
        ui: &Ui,
        p: &Pal,
        c: &Clip,
        li: usize,
        base: Rect,
        card: bool,
        decoration: &Decorations,
    ) -> (f32, bool) {
        let (share_width, handled) = self.editor.library_share_button(ui, p, c, li, base, card);
        let mut available = base;
        available.max.x -= share_width;
        let (width, action) = buttons(ui, p, c, li, available, card, decoration);
        let width = width + share_width;
        match action {
            Some(Activation::Variants(key)) => {
                self.lists[li].moments.toggle(&key);
                ui.ctx().request_repaint();
            }
            Some(Activation::Source(target, at)) => self.open_original(ui, target, at),
            None => return (width, handled),
        }
        (width, true)
    }
}

fn buttons(
    ui: &Ui,
    p: &Pal,
    c: &Clip,
    li: usize,
    base: Rect,
    card: bool,
    decoration: &Decorations,
) -> (f32, Option<Activation>) {
    let variant = decoration.variants.get(&c.id);
    let source = original(c);
    if variant.is_none() && source.is_none() {
        return (0., None);
    }
    let id = ui
        .scope_id()
        .with(("original-and-variants", li, card, &c.id));
    let compact = !card && base.width() < 210.;
    let height = if card { 26. } else { 28. };
    let count = variant.map(|v| {
        if compact {
            if v.open {
                "−".into()
            } else {
                format!("+{}", v.count - 1)
            }
        } else if v.open {
            crate::t("Свернуть").into()
        } else {
            crate::tf!("Ещё {}", v.count - 1)
        }
    });
    let count_width = count.as_ref().map_or(0., |s| {
        ui.painter()
            .layout_no_wrap(s.to_owned(), w::fb(12.), p.text)
            .size()
            .x
            .ceil()
            + 15.
    });
    let jump_width = if source.is_some() { height } else { 0. };
    let gap = if count_width > 0. && jump_width > 0. {
        4.
    } else {
        0.
    };
    let width = count_width + jump_width + gap;
    let x = if card {
        base.left() + 10.
    } else {
        base.right() - width
    };
    let y = if card {
        base.bottom() - 76.
    } else {
        base.center().y
    };
    let mut action = None;
    let control = |r: Rect, name: &str, which: &str| {
        let response = ui
            .interact(r, id.with(which), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), name)
        });
        let hover = response.hovered() || response.has_focus();
        let paint = ui.painter_at(r);
        let bg = if card {
            Color32::from_black_alpha(if hover { 240 } else { 186 })
        } else if hover {
            p.soft_hover
        } else {
            p.soft
        };
        let ink = if card { Color32::WHITE } else { p.text };
        paint.rect_filled(r, 6, bg);
        if response.has_focus() {
            paint.rect_stroke(r, 6, Stroke::new(1.35, ink), StrokeKind::Inside);
        }
        (response.on_hover_text(name), paint, ink, hover)
    };
    if let (Some(v), Some(text)) = (variant, count) {
        let hint = if v.open {
            crate::t("Свернуть варианты этого момента").into()
        } else {
            crate::tf!(
                "Показать все варианты этого момента · {}. Сначала клип с лучшей оценкой, затем с большим числом просмотров.",
                v.count
            )
        };
        let r = Rect::from_min_size(pos2(x, y - height * 0.5), vec2(count_width, height));
        let (response, paint, ink, _) = control(r, &hint, "variants");
        paint.text(r.center(), Align2::CENTER_CENTER, text, w::fb(12.), ink);
        if response.clicked() {
            action = Some(Activation::Variants(v.key.clone()));
        }
    }
    if let Some((origin, at)) = source {
        let hint = crate::tf!(
            "Открыть исходную запись с {}",
            display_time(at.floor() as u64)
        );
        let r = Rect::from_min_size(
            pos2(x + count_width + gap, y - height * 0.5),
            vec2(height, height),
        );
        let (response, _, ink, hover) = control(r, &hint, "jump");
        w::icon_hover_for(ui, r.center(), '\u{e5de}', 16., ink, response.id, hover);
        if response.clicked() {
            action = Some(Activation::Source(origin, at));
        }
    }
    (width + 5., action)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn viewer(id: &str, record: &str, at: f64, score: i32, views: u64) -> Clip {
        let mut c = Clip {
            id: id.into(),
            login: "streamer".into(),
            source: "Клип зрителей".into(),
            title: "Одинаковое название".into(),
            created: "2026-12-27 22:30".into(),
            slug: format!("slug_{id}"),
            score,
            duration: 30.,
            ..Default::default()
        };
        c.rest.insert("recording_id".into(), record.into());
        c.rest.insert("source_offset".into(), at.into());
        c.rest.insert("views".into(), views.into());
        c
    }
    fn ids(projection: &Projection) -> Vec<&str> {
        projection.clips.iter().map(|c| c.id.as_str()).collect()
    }
    #[test]
    fn variants_are_reversible_score_first_then_viewers_without_transitive_merges() {
        let records = vec![
            viewer("a", "11", 0., 63, 9999),
            viewer("b", "11", 2., 83, 50),
            viewer("c", "11", 4., 83, 100),
            viewer("d", "11", 8., 55, 5),
            viewer("e", "22", 2., 100, 500),
        ];
        let unchanged = serde_json::to_value(&records).unwrap();
        let mut view = View::default();
        let p = view.project(records.clone());
        assert_eq!(ids(&p), ["c", "d", "e"]);
        let group = &p.decoration.variants["c"];
        assert_eq!(group.count, 3);
        assert!(!group.open);
        view.toggle(&group.key);
        let all = view.project(records.clone());
        assert_eq!(ids(&all), ["c", "b", "a", "d", "e"]);
        assert!(all.decoration.variants["c"].open);
        view.toggle(&group.key);
        assert_eq!(ids(&view.project(records.clone())), ids(&p));
        assert_eq!(serde_json::to_value(&records).unwrap(), unchanged);
    }

    #[test]
    fn unknown_record_time_or_duration_is_never_guessed_from_title_or_date() {
        let mut clips: Vec<_> = (0..7)
            .map(|i| viewer(&i.to_string(), "11", 2., 70, 0))
            .collect();
        clips[1].rest.remove("recording_id");
        clips[2].rest.remove("source_offset");
        clips[3].source = "Запись стрима".into();
        clips[4].duration = 0.;
        clips[5].rest.insert("source_offset".into(), (-1.).into());
        clips[6].rest.insert("compilation".into(), true.into());
        let view = View::default().project(clips);
        assert_eq!(view.clips.len(), 7);
        assert_eq!(view.groups, 0);
    }

    #[test]
    fn grouped_broadcasts_keep_platform_and_session_identity() {
        let mut clips = vec![
            viewer("a", "11", 20., 30, 0),
            viewer("b", "22", 20., 30, 0),
            viewer("c", "11", 120., 30, 0),
        ];
        for (id, login, at) in [
            ("d", "name", 1000),
            ("e", "name@kick", 1000),
            ("f", "name", 1010),
            ("g", "name", 1000),
        ] {
            let mut c = Clip {
                id: id.into(),
                source: "Эфир".into(),
                login: login.into(),
                ..Default::default()
            };
            c.rest.insert("broadcast_start".into(), at.into());
            clips.push(c);
        }
        let mut view = View {
            scope: Scope::Grouped,
            ..Default::default()
        };
        let grouped = view.project(clips.clone());
        assert_eq!(ids(&grouped), ["a", "c", "b", "d", "g", "e", "f"]);
        assert_eq!(grouped.episodes.len(), 5);
        assert_ne!(
            grouped.decoration.episode(&clips[3]),
            grouped.decoration.episode(&clips[4])
        );
        view.scope = Scope::Only("tw:11".into());
        assert_eq!(ids(&view.project(clips)), ["a", "c"]);
    }

    #[test]
    fn deep_links_use_clip_start_and_remove_query_secrets() {
        let mut c = viewer("a", "12345", 3723.8, 90, 0);
        c.rest.insert("moment_offset".into(), 3741.into());
        c.url = "https://clips.twitch.tv/Slug".into();
        assert_eq!(
            original(&c),
            Some((
                Original::Web("https://www.twitch.tv/videos/12345?t=1h2m3s".into()),
                3723.8
            ))
        );
        c.rest.remove("recording_id");
        assert!(original(&c).is_none());
        c.url = "https://youtu.be/abc-123_XYZ?si=dummy".into();
        assert_eq!(
            original(&c),
            Some((
                Original::Web("https://www.youtube.com/watch?v=abc-123_XYZ&t=3723s".into()),
                3723.8
            ))
        );
        c.url = "https://twitch.tv/videos/12345?t=1s&x=dummy".into();
        assert_eq!(
            original(&c),
            Some((
                Original::Web("https://www.twitch.tv/videos/12345?t=1h2m3s".into()),
                3723.8
            ))
        );
        c.url = "https://kick.com/streamer/videos/12345678-1234-1234-1234-123456789012".into();
        assert_eq!(
            original(&c),
            Some((Original::Web(format!("{}?t=3723", c.url)), 3723.8))
        );
        for link in [
            "file:///C:/test.mp4",
            "https://twitch.tv.invalid/videos/12345",
            "https://twitch.tv@invalid.test/videos/12345",
            "javascript:dummy",
        ] {
            c.url = link.into();
            assert!(original(&c).is_none());
        }
        c.url.clear();
        c.rest
            .insert("source_path".into(), r"\\server\share\dummy.mp4".into());
        assert!(original(&c).is_none());
        #[cfg(windows)]
        {
            let path = "D:/test-only/original.MP4";
            c.rest.insert("source_path".into(), path.into());
            assert_eq!(original(&c), Some((Original::File(path.into()), 3723.8)));
            c.rest
                .insert("source_path".into(), "D:/test-only/program.exe".into());
            assert!(original(&c).is_none());
        }
    }

    #[test]
    fn card_and_row_controls_receive_only_their_own_clicks() {
        use egui::{Event, Modifiers, PointerButton, RawInput};
        let view = View::default().project(vec![
            viewer("a", "12345", 15., 73, 0),
            viewer("b", "12345", 15., 54, 0),
        ]);
        for card in [true, false] {
            for theme in ["dark", "light", "glass_dark", "glass_light"] {
                let p = w::palette(theme);
                let ctx = egui::Context::default();
                w::setup_fonts(&ctx);
                let size = if card {
                    vec2(260., 200.)
                } else {
                    vec2(176., 42.)
                };
                let base = Rect::from_min_size(pos2(20., 20.), size);
                let draw = |events: Vec<Event>| {
                    let mut out = None;
                    let mut consumed = false;
                    let mut used = 0.;
                    let input = RawInput {
                        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(340., 260.))),
                        events,
                        ..Default::default()
                    };
                    let mut result = ctx.run_ui(input, |ui| {
                        let parent =
                            ui.interact(base, Id::unique("underlying-clip"), Sense::click());
                        let (width, activated) =
                            buttons(ui, &p, &view.clips[0], 0, base, card, &view.decoration);
                        consumed = parent.clicked();
                        used = width;
                        out = activated;
                    });
                    result.textures_delta.clear();
                    assert!(!consumed, "parent clicked in {theme}");
                    (used, out)
                };
                let (width, _) = draw(vec![]);
                let x = if card {
                    base.left() + 10.
                } else {
                    base.right() - (width - 5.)
                };
                let y = if card {
                    base.bottom() - 76.
                } else {
                    base.center().y
                };
                let click = |at: egui::Pos2| {
                    let button = |pressed| Event::PointerButton {
                        pos: at,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    };
                    draw(vec![Event::PointerMoved(at), button(true)]);
                    draw(vec![Event::PointerMoved(at), button(false)]).1
                };
                assert!(matches!(
                    click(pos2(x + 10., y)),
                    Some(Activation::Variants(_))
                ));
                assert!(matches!(
                    click(pos2(x + width - 17., y)),
                    Some(Activation::Source(Original::Web(_), 15.))
                ));
            }
        }
    }
}
