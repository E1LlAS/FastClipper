//! Offline screenshot fixtures only. No credentials, uploads or queued items.
use super::*;
use super::{accounts::Label, form::Creator, schedule::When};
impl EditorUi {
    pub(crate) fn test_publishing(&mut self, ctx: &egui::Context, step: u8) {
        if std::env::var_os("FC_TEST").is_none() {
            return;
        }
        if step == 0 {
            let path = std::env::var("FC_TEST_PUBLISH").unwrap();
            let c = Clip {
                title: "Финал матча".into(),
                source: "Редактор".into(),
                id: "qa-publish".into(),
                url: "https://www.twitch.tv/fastclipper".into(),
                files: vec![path],
                ..Default::default()
            };
            self.preview_for_share(c, Platform::TikTok);
            if let Some(d) = self.share.dialog.as_mut() {
                for s in &mut d.sections {
                    s.direct = false;
                }
            }
            return;
        }
        if step == 5 {
            if let Some(dialog) = self.share.dialog.take()
                && let Some(media) = dialog.media.as_ref()
            {
                let forms = dialog
                    .sections
                    .iter()
                    .flat_map(|s| &s.targets)
                    .filter(|t| t.checked)
                    .map(|t| t.form.clone())
                    .collect::<Vec<_>>();
                self.share.outbox.demo_only(media, forms);
            }
            return;
        }
        let Some(d) = self.share.dialog.as_mut() else {
            return;
        };
        if step == 6 {
            d.sections[0].focus = Some(1);
            d.sections[0].targets[1].toggle_time(&d.common);
            if let Some(time) = d.sections[0].targets[1].editing_time.as_mut() {
                time.clock = "18:45".into();
            }
            return;
        }
        if step == 7 {
            d.sections[0].targets[1].discard_time();
            return;
        }
        if step == 8 {
            d.sections[Platform::YouTube.index()].targets[1]
                .form
                .controls
                .accepted = false;
            return;
        }
        if step == 4 {
            d.sections[Platform::YouTube.index()].targets[1]
                .form
                .controls
                .accepted = true;
        }
        d.confirming = step == 3;
        d.common = When::from_due(0);
        for s in &mut d.sections {
            s.direct = true;
            s.expanded = if step == 2 {
                s.site == Platform::TikTok
            } else {
                s.site == Platform::YouTube
            };
            if !s.targets.is_empty() {
                continue;
            }
            for (i, name) in [
                "FastClipper",
                "FastClipper · Highlights",
                "Короткие моменты с очень длинным названием",
            ]
            .into_iter()
            .enumerate()
            {
                let id = format!("offline-{i}");
                let index = s.add(Label {
                    site: s.site,
                    id: id.clone(),
                    name: name.into(),
                });
                let t = &mut s.targets[index];
                let yt = s.site == Platform::YouTube;
                let choices = if yt {
                    vec!["public".into(), "unlisted".into(), "private".into()]
                } else {
                    vec!["SELF_ONLY".into()]
                };
                t.form.select(Some(Creator {
                    id,
                    name: name.into(),
                    privacy: choices,
                    max_seconds: 180,
                    allowed: [true, false, true],
                }));
                t.checked = i == 0 || (i == 1 && yt);
                if i == 1 {
                    t.form.title = crate::t("Лучший момент финала").to_owned();
                    t.form.text = "#highlights".to_owned();
                    t.own_time = Some(When::default())
                }
                t.form.controls.accepted = true;
                t.form.controls.privacy = if yt { "unlisted" } else { "SELF_ONLY" }.into();
                t.form.controls.for_kids = yt.then_some(false);
            }
            s.focus = Some(0);
        }
        ctx.request_repaint();
    }
}
