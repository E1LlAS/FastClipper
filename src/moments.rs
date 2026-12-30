//! Local activity signals shared by live capture, VOD ranking and the recording timeline.
use crate::{
    engine::{Engine, Event},
    w::{self, Kind, Pal},
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
pub mod realtime;
pub mod track;
pub(crate) mod yamnet;
#[cfg(test)] mod reaction_fixture;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Weights {
    pub chat: u32,
    pub volume: u32,
    pub vocal: u32,
    pub audience: u32,
    pub background: u32,
    pub neural: bool,
}
impl Default for Weights {
    fn default() -> Self {
        Self {
            chat: 100,
            volume: 100,
            vocal: 100,
            audience: 100,
            background: 100,
            neural: false,
        }
    }
}
impl Weights {
    pub fn normalize(&mut self) {
        for v in [
            &mut self.chat,
            &mut self.volume,
            &mut self.vocal,
            &mut self.audience,
            &mut self.background,
        ] {
            *v = (*v).min(200);
        }
    }
    pub fn controls(&mut self, ui: &mut egui::Ui, p: &Pal) {
        egui::CollapsingHeader::new(crate::t("Сигналы и оценка моментов")).show(ui,|ui|{
            w::check(ui,p,&mut self.neural,"Анализировать аудиособытия с YAMNet");
            if self.neural {
                w::wrap(ui,p,if !crate::store::neural(){crate::t("Включи нейросети в настройках.")}
                    else if !yamnet::installed() {crate::t("Установи YAMNet в настройках нейросетей.")}
                    else {crate::t("Звуки распознаются локально. Голос персонажа и голос стримера могут звучать похоже.")},w::T_HINT,true);
            }
            egui::Grid::new(ui.scope_id().with("weight_controls")).num_columns(2).show(ui,|ui|{
                for (title,v) in [(crate::t("Чат и реакции"),&mut self.chat),(crate::t("Громкость"),&mut self.volume),
                    (crate::t("Голос и смех"),&mut self.vocal),(crate::t("Метки и клипы зрителей"),&mut self.audience),
                    (crate::t("Подавление фона"),&mut self.background)]{
                    w::label(ui,p,title,w::T_TEXT,false);
                    w::slider_u32(ui,v,0,200," %");
                    ui.end_row();
                }
            });
            if w::button(ui,p,"Вернуть 100 %",Kind::Soft).clicked(){
                *self=Self{neural:self.neural,..Default::default()};
            }
        });
    }
}
pub fn model_controls(ui: &mut egui::Ui, p: &Pal, eng: &Engine, active:bool) {
    static RUNNING: AtomicBool = AtomicBool::new(false);
    let installed = yamnet::installed();
    let running = RUNNING.load(Ordering::Acquire);
    let detail = if installed { crate::t("На диске · 7,5 МБ") } else { crate::t("7,5 МБ") };
    let actions: &[&str] = if installed { &["Проверить", "Да, удалить модель", "Отмена"] } else { &["Остановить"] };
    let line = ui.scope(|ui| {
        w::model_heading(ui, p, crate::t("Распознавание звуков"), "YAMNet");
        w::model_details(ui, p, detail, false, actions, |ui| {
            if running {
                if w::button(ui, p, "Остановить", Kind::Soft).clicked() {
                    eng.cancel();
                }
            } else {
                let ready = !active && !eng.is_busy() && crate::store::neural();
                if w::button_dim(
                    ui,
                    p,
                    if installed {
                        "Проверить"
                    } else {
                        "Скачать"
                    },
                    Kind::Soft,
                    ready,
                    false,
                )
                .clicked()
                    && ready
                    && !RUNNING.swap(true, Ordering::AcqRel)
                    && !eng.edit_model(move |e| {
                        struct Reset;
                        impl Drop for Reset {
                            fn drop(&mut self) {
                                RUNNING.store(false, Ordering::Release);
                            }
                        }
                        let _reset = Reset;
                        let result = yamnet::install(&e);
                        if !e.stopped() {
                            e.emit(Event::Say(match result {
                                Ok(backend) => crate::tf!(
                                    "YAMNet готова · {backend}. Включи анализ в настройках сигналов."
                                ),
                                Err(err) => format!("YAMNet · {err}"),
                            }));
                        }
                    }) { RUNNING.store(false,Ordering::Release); }
                if installed {
                    let path=yamnet::path();
                    let key = ui.scope_id().with(("remove_yamnet",&path));
                    let confirm = ui.data(|d| d.get_temp::<bool>(key).unwrap_or_default());
                    if w::button_dim(
                        ui,
                        p,
                        if confirm {
                            "Да, удалить модель"
                        } else {
                            "Удалить"
                        },
                        Kind::Soft,
                        !active && !eng.is_busy(),
                        false,
                    )
                    .clicked()
                        && !active && !eng.is_busy()
                    {
                        if confirm {
                            eng.edit_model(move |e| {
                                if let Err(msg) = yamnet::remove(&path) {
                                    e.emit(Event::Say(msg));
                                }
                            });
                        }
                        ui.data_mut(|d| d.insert_temp(key, !confirm));
                    }
                    if confirm && w::button(ui, p, "Отмена", Kind::Soft).clicked() {
                        ui.data_mut(|d| d.insert_temp(key, false));
                    }
                }
            }
        });
    });
    line.response.on_hover_text(crate::t("Смех, крики, речь, музыка и эффекты. Анализ выполняется на ПК. Испуг, удивление и другие конкретные эмоции не определяются."));
}

// Quantized model activations, not calibrated class probabilities.
#[derive(Clone, Copy, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Events {
    pub speech: u8,
    pub laugh: u8,
    pub shout: u8,
    pub gasp: u8,
    pub applause: u8,
    #[serde(default)]
    pub cheer: u8,
    pub music: u8,
    pub effects: u8,
    #[serde(default)]
    pub noise: u8,
}
impl Events {
    fn from_classes(s: &[f32]) -> Self {
        let strongest = |indices: &[usize]| -> u8 {
            (indices
                .iter()
                .map(|&i| s[i])
                .fold(0., f32::max)
                .clamp(0., 1.)
                * 100.)
                .round() as u8
        };
        // The same <1 s patch can look like both an inhalation and a
        // sneeze/cough. Do not interpret the weaker hypothesis as surprise.
        // Resolve this per patch, before a whole second's maxima are merged.
        let gasp = strongest(&[39]);
        let airway = strongest(&[42, 43, 44]);
        Self {
            speech: strongest(&[0, 1, 2, 3, 12]),
            laugh: strongest(&[13, 14, 15, 16, 17, 18]),
            shout: strongest(&[6, 7, 8, 9, 10, 11]),
            gasp: if airway > gasp { 0 } else { gasp },
            applause: strongest(&[58, 62]),
            cheer: strongest(&[61]),
            music: strongest(&[24, 25, 132, 133, 261, 262, 263, 264, 265, 267, 276]),
            // AudioSet often names a siren, alarm or metallic cue more
            // specifically than "Sound effect". They can dominate game audio.
            effects: strongest(&[
                // Growls and roars are common in creature sound effects.
                74, 104, 105, 281, 317, 318, 319, 349, 350, 382, 389, 390, 391, 392, 393, 394, 420, 421, 422,
                423, 424, 425, 426, 427, 428, 429, 430, 437, 453, 454, 455, 460, 463, 464, 475,
                477, 478, 487, 498,
            ]),
            noise: strongest(&[279, 507, 508, 509, 511, 514, 515]),
        }
    }
    pub fn merge(&mut self, e: Self) {
        self.speech = self.speech.max(e.speech);
        self.laugh = self.laugh.max(e.laugh);
        self.shout = self.shout.max(e.shout);
        self.gasp = self.gasp.max(e.gasp);
        self.applause = self.applause.max(e.applause);
        self.cheer = self.cheer.max(e.cheer);
        self.music = self.music.max(e.music);
        self.effects = self.effects.max(e.effects);
        self.noise = self.noise.max(e.noise);
    }
    pub fn vocal(self) -> u8 {
        self.laugh.max(self.shout).max(self.gasp)
    }
    fn background(self) -> u8 {
        self.effects.max(self.music).max(self.noise)
    }
    // Conservative trigger for a mixed soundtrack. Class activations are not
    // speaker identities or evidence of any particular psychological state.
    pub fn clear_reaction(self) -> bool {
        let vocal = self.vocal();
        let background = self.background();
        vocal >= 25
            && (background < 25
                || vocal >= background
                || self.speech >= 35 && vocal.saturating_add(15) >= background)
    }
    /// A moderate laugh in speech can be submerged by unrelated noise in
    /// adjacent seconds. Only the same-second signal can provide support.
    pub(crate) fn isolated_laugh(self) -> bool {
        self.laugh >= 20
            && self.laugh == self.vocal()
            && self.background() < 25
            && (self.laugh >= 25 || self.speech >= 35)
    }
    pub fn labels(self) -> Vec<&'static str> {
        [
            (self.speech, "речь"),
            (self.laugh, "смех"),
            (self.shout, "крик"),
            (self.gasp, "резкий вдох"),
            (self.applause, "аплодисменты"),
            (self.cheer, "возгласы зрителей"),
            (self.music, "музыка"),
            (self.effects, "громкие эффекты"),
            (self.noise, "фоновый шум"),
        ]
        .into_iter()
        .filter_map(|(v, s)| (v >= 20).then_some(s))
        .collect()
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Signals {
    pub db: f64,
    pub ratio: f64,
    pub reactions: f64,
    pub users: u32,
    pub marks: u32,
    pub clips: u32,
    pub events: Events,
    pub density: u8,
    pub repeats: u8,
    pub command: bool,
}
impl Signals {
    // Keep signal names with the three contributions actually used. This is
    // also the hot path for finding peaks, so only format text when saving.
    fn contributions(self, w: &Weights) -> [(&'static str, f64); 3] {
        let ev = self.events;
        let scale = |x: u32| x.min(200) as f64 / 100.;
        let unit = |x: f64| x.clamp(0., 1.);
        let level = unit((self.db - 4.) / 15.) * scale(w.volume);
        let rise = unit((self.ratio.max(1.) / 1.5).ln() / 4f64.ln());
        let reaction = unit((self.reactions - 0.1) / 0.6);
        let chat = if self.users >= 2 {
            ((49. * rise + 28. * reaction * unit(rise * 2.) + 8. * unit(self.users as f64 / 10.))
                * scale(w.chat))
            .min(88.)
        } else {
            0.
        };
        let vocal = unit((ev.vocal() as f64 - 10.) / 43.) * scale(w.vocal);
        let speech = unit((ev.speech as f64 - 12.) / 48.) * scale(w.vocal);
        let applause = unit((ev.applause.max(ev.cheer) as f64 - 18.) / 50.) * scale(w.vocal);
        let density = unit((self.density as f64 - 1.) / 4.);
        let repeats = unit(self.repeats as f64 / 4.);
        let noise = unit(ev.background() as f64 / 70.);
        // Voice signals survive a quiet chat. A loud sample on its own cannot max the scale.
        let attenuation = unit((0.82 * noise + 0.52 * repeats) * scale(w.background));
        let volume = (level * (38. + 23. * density)).min(63.) * (1. - attenuation);
        let mixed = if ev.clear_reaction() { 0.3 } else { 0.8 };
        let human = (vocal * 72. + speech * level * 24. + applause * 27. + density * vocal * 8.)
            .min(88.)
            * (1. - mixed * attenuation);
        let audience = if self.marks > 0 || self.clips > 0 {
            ((54. + 24. * unit(self.marks as f64 / 5.) + 15. * unit(self.clips as f64 / 3.))
                * scale(w.audience))
            .min(90.)
        } else {
            0.
        };
        let direct = if self.command { 80. } else { 0. };
        let voice_label = match (vocal > 0. || speech * level > 0., applause > 0.) {
            (_, false) => "Голос",
            (false, true) if ev.cheer > ev.applause => "возгласы зрителей",
            (false, true) => "аплодисменты",
            (true, true) if ev.cheer > ev.applause => "Голос и возгласы",
            (true, true) => "Голос и аплодисменты",
        };
        let audience_label = match (self.marks, self.clips) {
            (0, _) => "Клипы зрителей",
            (_, 0) => "Метки чата",
            _ => "Метки и клипы зрителей",
        };
        let mut parts = [
            (if reaction * rise > 0. { "Чат и реакции" } else { "Чат" }, chat),
            (voice_label, human),
            ("Громкость", volume),
            (audience_label, audience),
            ("Голосовая команда", direct),
        ];
        parts.sort_by(|a, b| b.1.total_cmp(&a.1));
        parts[1].1 = parts[1].1.min(65.) * 0.26;
        parts[2].1 *= 0.1;
        [parts[0], parts[1], parts[2]]
    }

    fn total(parts: &[(&str, f64); 3]) -> i32 {
        (parts[0].1 + parts[1].1 + parts[2].1).round().clamp(0., 100.) as i32
    }

    pub fn rate(self, w: &Weights) -> i32 {
        Self::total(&self.contributions(w))
    }

    /// Save the original weights' result alongside the raw observations.
    /// Re-evaluating old clips with today's settings would give a different answer.
    pub(crate) fn rated(self, w: &Weights) -> (i32, String) {
        let parts = self.contributions(w);
        let score = Self::total(&parts);
        let mut lines = parts.iter()
            .filter(|(_, points)| *points > 0.)
            .map(|&(name, points)| format!("{} {points:.1}", crate::t(name)))
            .collect::<Vec<_>>().join(" + ");
        if lines.is_empty() {
            lines.push_str(crate::t("Сигналы не добавили баллов.").trim_end_matches('.'));
        } else if parts.iter().map(|p| p.1).sum::<f64>() > 100. {
            lines.push_str(crate::t(" · максимум 100"));
        } else {
            lines.push_str(&format!(" ≈ {score}"));
        }
        (score, format!("{lines}; {}", self.reason()))
    }
    pub fn reason(self) -> String {
        let mut details = vec![];
        if self.command {
            details.push(crate::t("голосовая команда").into());
        }
        if self.users > 0 {
            details.push(crate::tf!(
                "участников чата {} · активность ×{:.1} · реакции {:.0} %",
                self.users,
                self.ratio,
                100. * self.reactions
            ));
        }
        if self.marks > 0 {
            details.push(crate::tf!("голосов зрителей {}", self.marks));
        }
        if self.clips > 0 {
            details.push(crate::tf!("клипов зрителей {}", self.clips));
        }
        if self.db >= 1. {
            details.push(crate::tf!(
                "громкость +{:.0} дБ · активных секунд {}",
                self.db, self.density
            ));
        }
        let labels = self.events.labels();
        if !labels.is_empty() {
            let labels = labels.into_iter().map(crate::t).collect::<Vec<_>>();
            details.push(format!("YAMNet · {}", labels.join(", ")));
        }
        if self.repeats > 0 {
            details.push(crate::tf!("повторов звука рядом {}", self.repeats));
        }
        if self.events.background() >= 20 {
            details.push(crate::t("возможен фоновый звук").into());
        }
        if details.is_empty() {
            details.push(crate::t("выраженных сигналов нет").into());
        }
        details.join(" · ")
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn small_channels_and_sound_effects_are_ranked_by_evidence() {
        let w = Weights::default();
        let music = Signals {
            events: Events {
                music: 90,
                ..Default::default()
            },
            db: 34.,
            density: 5,
            ..Default::default()
        };
        let shooter = Signals {
            events: Events {
                effects: 85,
                ..Default::default()
            },
            repeats: 4,
            ..music
        };
        let horror = Signals {
            events: Events {
                effects: 80,
                ..Default::default()
            },
            db: 48.,
            density: 1,
            ..Default::default()
        };
        let laugh = Signals {
            events: Events {
                laugh: 63,
                ..Default::default()
            },
            ..Default::default()
        };
        let talk = Signals {
            users: 3,
            reactions: 1.,
            ratio: 3.1,
            ..Default::default()
        };
        let joint = Signals {
            users: 52,
            ratio: 6.4,
            reactions: 0.9,
            ..laugh
        };
        for weak in [music, shooter, horror] {
            assert!(weak.rate(&w) < 35);
        }
        assert!(laugh.rate(&w) >= 65);
        assert!(talk.rate(&w) >= 45);
        assert!(joint.rate(&w) > laugh.rate(&w));
        assert!(
            Signals {
                db: 60.,
                density: 7,
                ..Default::default()
            }
            .rate(&w)
                < 70
        );
        assert_eq!(
            Signals {
                db: 60.,
                density: 7,
                ..Default::default()
            }
            .rate(&Weights { volume: 0, ..w }),
            0
        );
        assert!(
            Signals {
                command: true,
                ..Default::default()
            }
            .rate(&w)
                >= 70
        );
        assert!(
            Signals {
                marks: 2,
                ..Default::default()
            }
            .rate(&w)
                > 50
        );
    }
    #[test]
    fn audio_set_labels_are_mapped_without_inferring_specific_emotions() {
        let mut scores = [0f32; 521];
        scores[16] = 0.7;
        scores[9] = 0.8;
        scores[420] = 0.6;
        let events = Events::from_classes(&scores);
        assert_eq!(events.labels(), ["смех", "крик", "громкие эффекты"]);
    }
    #[test]
    fn conflicting_gasp_and_airway_cues_are_resolved_in_one_patch_only() {
        for other in [42, 43, 44] {
            let mut s = [0f32; 521];
            s[39] = 0.41;
            s[other] = 0.64;
            let mut e = Events::from_classes(&s);
            assert!(!e.clear_reaction());
            assert_eq!(e.gasp, 0);
            s[39] = 0.81;
            e.merge(Events::from_classes(&s));
            assert_eq!(e.gasp, 81);
            assert!(e.clear_reaction());
            s[39] = 0.41;
            s[13] = 0.78;
            assert_eq!(Events::from_classes(&s).laugh, 78);
        }
    }

    #[test]
    fn creature_roars_are_effects_even_when_the_generic_tag_is_missing() {
        for class in [74, 104, 105] {
            let mut scores = [0f32; 521];
            scores[class] = 0.90;
            scores[11] = 0.32;
            let e = Events::from_classes(&scores);
            assert_eq!(e.effects, 90);
            assert!(!e.clear_reaction());
            let hit = Signals { events:e, db:24., density:5, ..Default::default() };
            assert!(hit.rate(&Weights::default()) < 35);
            assert!(Signals { marks: 3, ..hit }.rate(&Weights::default()) >= 60);
        }
    }

    #[test]
    fn a_siren_or_metallic_game_cue_is_background_even_without_a_generic_effect_tag() {
        let w = Weights::default();
        let mut classes = [0f32; 521];
        classes[382] = 0.987;
        classes[390] = 0.966;
        classes[498] = 0.053;
        let alarm = Signals {
            events: Events::from_classes(&classes),
            db: 19.52,
            density: 4,
            ..Default::default()
        };
        assert_eq!(alarm.events.effects, 99);
        assert!(!alarm.events.clear_reaction());
        assert!(alarm.rate(&w) < 15);
        // A confirmed audience reaction still matters during a loud scene.
        let marked = Signals { marks: 5, ..alarm };
        assert!(marked.rate(&w) > 70);
        for class in [317, 318, 319, 349, 350, 389, 391, 392, 393, 394, 475, 477, 478] {
            let mut cue = [0f32; 521];
            cue[class] = 0.8;
            let events = Events::from_classes(&cue);
            assert_eq!(events.effects, 80);
            assert!(!events.clear_reaction());
        }
    }

    #[test]
    fn noisy_horror_sting_and_cheering_are_not_spoken_reactions() {
        let mut scores = [0f32; 521];
        scores[61] = 0.60;
        scores[498] = 0.93;
        scores[11] = 0.49;
        let ambiguous = Events::from_classes(&scores);
        assert_eq!(ambiguous.applause, 0);
        assert_eq!(ambiguous.cheer, 60);
        assert!(!ambiguous.clear_reaction());
        let sting = Signals {
            events: ambiguous,
            db: 55.,
            density: 6,
            ..Default::default()
        };
        assert!(sting.rate(&Weights::default()) < 40);
        let reaction = Events {
            laugh: 80,
            speech: 60,
            music: 36,
            ..Default::default()
        };
        assert!(reaction.clear_reaction());
        assert!(
            Signals {
                events: reaction,
                ..Default::default()
            }
            .rate(&Weights::default())
                >= 60
        );
        assert!(
            !Events {
                gasp: 36,
                noise: 90,
                ..Default::default()
            }
            .clear_reaction()
        );
    }
}
