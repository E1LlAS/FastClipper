//! Public cover images only. No stream playback or account credentials.
use super::{App, cards, task::Job};
use crate::{twitch, w::Pal};
use egui::{Id, Ui};
use std::collections::HashMap;
use std::time::Duration;

fn loading_recordings(message: &str) -> bool {
    // Language can change while the channel request is in flight.
    message.ends_with("загружаю список записей…") || message.ends_with("loading recordings…")
}

#[derive(Default)]
pub(super) struct Covers {
    // At most the current channel's 15 entries; dropping the receiver cancels
    // pending processing. A late reply cannot mutate a new channel's cards.
    entries: HashMap<String, Entry>,
}
enum Entry {
    Pending(crossbeam_channel::Receiver<Option<egui::ColorImage>>),
    Ready(egui::TextureHandle),
    Missing,
}

fn public_url(url: &str) -> bool {
    let Ok(u) = url::Url::parse(url) else {
        return false;
    };
    u.scheme() == "https"
        && u.username().is_empty()
        && u.password().is_none()
        && u.port().is_none()
        && u.host_str().is_some_and(|host| {
            [
                "jtvnw.net",
                "twitchcdn.net",
                "ttvnw.net",
                "kick.com",
                "kickcdn.com",
                "kickcdn.net",
                "cloudfront.net",
            ]
            .iter()
            .any(|base| {
                host == *base
                    || host
                        .strip_suffix(base)
                        .is_some_and(|prefix| prefix.ends_with('.'))
            })
        })
}

fn decode(bytes: &[u8]) -> Option<egui::ColorImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    let im = reader.decode().ok()?;
    if im.width() < 32 || im.height() < 18 {
        return None;
    }
    let rgb = im
        .resize_to_fill(480, 270, image::imageops::FilterType::Triangle)
        .into_rgb8();
    Some(egui::ColorImage::from_rgb([480, 270], rgb.as_raw()))
}

fn download(url: &str) -> Option<egui::ColorImage> {
    if !public_url(url) {
        return None;
    }
    // Use the same HTTPS transport as Kick's recording index. Only the
    // URL built from a validated, public VOD identifier takes this path.
    if url.starts_with("https://web.kick.com/api/v1/videos/") {
        let mut command = std::process::Command::new(crate::kick::curl_exe());
        crate::ff::hide(&mut command);
        let output = command
            .args([
                "--disable",
                "--globoff",
                "--silent",
                "--fail",
                "--max-time",
                "8",
                "--max-filesize",
                "4194304",
                "--proto",
                "=https",
                "--url",
                url,
            ])
            .stdin(std::process::Stdio::null())
            .output()
            .ok()?;
        if !output.status.success() || output.stdout.len() > 4 * 1024 * 1024 {
            return None;
        }
        return decode(&output.stdout);
    }
    let mut response = twitch::agent()
        .get(url)
        .config()
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(8)))
        .build()
        .call()
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let bytes = response
        .body_mut()
        .with_config()
        .limit(4 * 1024 * 1024)
        .read_to_vec()
        .ok()?;
    decode(&bytes)
}

impl Covers {
    fn poll(&mut self, ctx: &egui::Context) {
        for (id, entry) in &mut self.entries {
            if let Entry::Pending(rx) = entry {
                match rx.try_recv() {
                    Ok(Some(pic)) => {
                        *entry = Entry::Ready(ctx.load_texture(
                            format!("recording-{id}"),
                            pic,
                            egui::TextureOptions::LINEAR,
                        ))
                    }
                    Err(crossbeam_channel::TryRecvError::Empty) => continue,
                    _ => *entry = Entry::Missing,
                }
            }
        }
    }
    fn get(&mut self, ctx: &egui::Context, v: &twitch::Vod) -> Option<&egui::TextureHandle> {
        if !self.entries.contains_key(&v.id)
            && !v.cover.is_empty()
            && self
                .entries
                .values()
                .filter(|e| matches!(e, Entry::Pending(_)))
                .count()
                < 4
        {
            let (tx, rx) = crossbeam_channel::bounded(1);
            let ctx = ctx.clone();
            let url = v.cover.clone();
            self.entries.insert(v.id.clone(), Entry::Pending(rx));
            std::thread::spawn(move || {
                let _ = tx.send(download(&url));
                ctx.request_repaint();
            });
        }
        match self.entries.get(&v.id) {
            Some(Entry::Ready(tex)) => Some(tex),
            _ => None,
        }
    }
}
impl App {
    pub(super) fn load_vods(&mut self) {
        let login = self.vod_login.clone();
        if crate::channel_filter::blocked(&login) {
            self.say_err(crate::channel_filter::message());
            return;
        }
        if login.is_empty() {
            self.say_hint(crate::t("Сначала добавь канал в панели «Стримеры»."));
            return;
        }
        self.vods_for = login.clone();
        self.vod_covers = Default::default();
        self.vods_failed = false;
        self.vods.clear();
        self.vod_sel = None;
        self.say(crate::tf!("{login}: загружаю список записей…"));
        // A → B → A may leave two requests for A in flight. Only the
        // receiver for the current selection may change cards or status.
        self.vod_job = Some(Job::run(self.editor.ctx(), move |_| {
            twitch::list_vods(&login, 15)
        }));
    }

    pub(super) fn poll_vods(&mut self) {
        if self.vod_job.is_none() {
            return;
        }
        if self.vods_for != self.vod_login {
            self.vod_job = None;
            self.vods_for.clear();
            if loading_recordings(&self.status) {
                self.status.clear();
            }
            return;
        }
        let Some(result) = Job::take(&mut self.vod_job) else {
            return;
        };
        self.vods_failed = result.is_err();
        match result {
            Ok(vods) => {
                if loading_recordings(&self.status) {
                    self.status = if vods.is_empty() {
                        crate::tf!(
                            "{}: сохранённых записей нет. Поищи ролик в разделе «Видео».",
                            self.vod_login
                        )
                    } else {
                        String::new()
                    };
                }
                self.vods = vods;
            }
            Err(error) => self.say_err(crate::tf!("Записи не загрузились: {error}")),
        }
    }

    // Reuse thumbnail textures from the isolated FC_TEST profile. Do not query
    // a real channel or load a remote cover for the designer screenshot tour.
    #[cfg(debug_assertions)]
    pub(crate) fn test_local_recordings(&mut self, rows: bool) {
        self.vod_login = self.cfg(|c| {
            c.streamers
                .iter()
                .find(|s| crate::twitch::has_catalog(&s.login))
                .map(|s| s.login.clone())
                .unwrap_or_default()
        });
        self.vods_for = self.vod_login.clone();
        self.vod_job = None;
        self.vods_failed = false;
        self.vod_rows = rows;
        self.vod_sel = None;
        self.vod_covers = Covers::default();
        self.vods.clear();
        self.go_tab(2, self.now());
        if self.vod_login.is_empty() {
            return;
        }
        for (i, c) in self.visible(0).into_iter().take(7).enumerate() {
            let id = (200_000_000 + i).to_string();
            if let Some(super::Thumb::Ready(texture, _)) = self.thumbs.get(&c.id) {
                self.vod_covers
                    .entries
                    .insert(id.clone(), Entry::Ready(texture.clone()));
            }
            self.vods.push(twitch::Vod {
                id,
                title: c.title,
                length: 4600 + 891 * i as u64,
                date: format!("2026-12-{}T20:20:00Z", 24 - i),
                views: 1729 + 256 * i as u64,
                game: ["Just Chatting", "Minecraft", "Counter-Strike 2"][i % 3].into(),
                login: self.vod_login.clone(),
                ..Default::default()
            });
        }
        if rows {
            self.vod_sel = self.vods.first().map(|v| v.id.clone());
        }
    }

    pub(super) fn recordings_grid(&mut self, ui: &mut Ui, p: &Pal, h: f32) -> bool {
        self.vod_covers.poll(ui.ctx());
        let mut open = false;
        cards::grid(
            ui,
            Id::unique(("vods-grid", &self.vod_login)),
            self.vods.len(),
            h,
            None,
            |ui, i, rect| {
                let v = &self.vods[i];
                let date = super::catalog_ui::date_label(&v.date);
                let meta = if v.game.is_empty() {
                    date
                } else {
                    format!("{date}  ·  {}", v.game)
                };
                let title = super::catalog_ui::recording_title(&v.title);
                let (resp, _) = cards::Card {
                    id: ui.scope_id().with(("recording", &v.id)),
                    title,
                    meta: &meta,
                    score: None,
                    viewer_mark: false,
                    multi_select: false,
                    duration: v.length as f64,
                    selected: self.vod_sel.as_ref() == Some(&v.id),
                    cover_failed: v.cover.is_empty() || matches!(self.vod_covers.entries.get(&v.id), Some(Entry::Missing)),
                    cover: self.vod_covers.get(ui.ctx(), v),
                }
                .draw(ui, p, rect);
                if resp.clicked() || resp.double_clicked() {
                    self.vod_sel = Some(v.id.clone());
                    open = resp.double_clicked();
                }
                let views = if v.views > 0 {
                    crate::tf!("  ·  Просмотры {}", super::human(v.views))
                } else {
                    String::new()
                };
                resp.on_hover_text(crate::tf!(
                    "{title}\n{meta}{views}\nДвойной клик открывает разбор записи"
                ));
            },
        );
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn supported_cover_hosts_and_sizes() {
        assert!(public_url("https://static-cdn.jtvnw.net/cf_vods/v/test.jpg"));
        assert!(public_url("https://images.kick.com/video_thumbnails/123.webp"));
        assert!(!public_url("http://images.kick.com/test.png"));
        assert!(!public_url("https://example.com/image.jpg"));
        let mut buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(256, 144)
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        assert_eq!(decode(buf.get_ref()).unwrap().size, [480, 270]);
    }
    #[test]
    #[ignore = "Uses public Twitch and Kick metadata and a public cover"]
    fn public_channel_covers() {
        let channel = std::env::var("FC_SAMPLE_CHANNEL").unwrap();
        let vods = twitch::list_vods(&channel, 3).unwrap();
        assert!(!vods.is_empty());
        for v in &vods {
            println!(
                "cover host {:?}",
                url::Url::parse(&v.cover)
                    .ok()
                    .and_then(|u| u.host_str().map(String::from))
            );
        }
        let mut images = 0;
        for v in &vods {
            if let Some(im) = download(&v.cover) {
                assert_eq!(im.size, [480, 270]);
                images += 1;
            }
        }
        println!("{} of {} individual covers decoded", images, vods.len());
        assert!(images > 0);
    }
}
