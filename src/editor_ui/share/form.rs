//! The editable metadata is local. No source path, link with a token, account
//! or platform-specific consent is copied across publication targets.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, Hash)]
#[serde(rename_all = "lowercase")]
pub(in crate::editor_ui) enum Platform {
    YouTube,
    TikTok,
}
impl Platform {
    // Keep storage and account lookup order independent of the order on screen.
    pub(super) const ALL: [Self; 2] = [Self::YouTube, Self::TikTok];
    pub(super) const DISPLAY_ORDER: [Self; 2] = [Self::TikTok, Self::YouTube];
    pub(super) fn index(self) -> usize {
        match self {
            Self::YouTube => 0,
            Self::TikTok => 1,
        }
    }
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::YouTube => "YouTube",
            Self::TikTok => "TikTok",
        }
    }
    pub(super) fn target(self) -> &'static str {
        match self {
            Self::YouTube => "YouTube Shorts",
            Self::TikTok => "TikTok",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Creator {
    pub id: String,
    pub name: String,
    pub privacy: Vec<String>,
    pub max_seconds: u64,
    pub allowed: [bool; 3],
}
impl Creator {
    pub fn choices(&self, branded: bool) -> impl Iterator<Item = &str> {
        self.privacy.iter().map(String::as_str).filter(move |s| {
            !branded || matches!(*s, "PUBLIC_TO_EVERYONE" | "MUTUAL_FOLLOW_FRIENDS")
        })
    }
}
pub(super) fn visibility(code: &str) -> &'static str {
    match code {
        "public" if crate::i18n::english() => "Public",
        "private" if crate::i18n::english() => "Private",
        "PUBLIC_TO_EVERYONE" if crate::i18n::english() => "Everyone",
        "public" | "PUBLIC_TO_EVERYONE" => "Все",
        "unlisted" => crate::t("По ссылке"),
        "private" | "SELF_ONLY" => crate::t("Только я"),
        "MUTUAL_FOLLOW_FRIENDS" => crate::t("Друзья"),
        "FOLLOWER_OF_CREATOR" => crate::t("Подписчики"),
        _ => crate::t("Выбери доступ"),
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Controls {
    pub privacy: String,
    pub for_kids: Option<bool>,
    pub interactive: [bool; 3],
    pub promo: bool,
    pub own: bool,
    pub paid: bool,
    pub artificial: bool,
    pub accepted: bool,
}
impl Controls {
    pub fn legal(&self, site: Platform, user: &Creator) -> Result<(), String> {
        if self.privacy.is_empty()
            || !user
                .choices(self.promo && self.paid)
                .any(|s| s == self.privacy)
        {
            return Err(crate::t("Выбери, кто сможет посмотреть клип.").into());
        }
        match site {
            Platform::YouTube if self.for_kids.is_none() => {
                return Err(crate::t("Укажи, предназначено ли видео для детей.").into());
            }
            Platform::TikTok if self.promo && !(self.own || self.paid) => {
                return Err(crate::t("Укажи, чей бренд продвигаешь.").into());
            }
            Platform::TikTok
                if self
                    .interactive
                    .iter()
                    .zip(user.allowed)
                    .any(|(on, allowed)| *on && !allowed) =>
            {
                return Err(
                    crate::t("В профиле изменились разрешения. Выбери аккаунт заново.").into(),
                );
            }
            _ => {}
        }
        if !self.accepted {
            return Err(crate::t("Подтверди согласие перед публикацией.").into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct PostForm {
    pub site: Platform,
    pub title: String,
    pub text: String,
    pub controls: Controls,
    pub account: Option<Creator>,
}
fn source_link(c: &Clip) -> String {
    let source = store::publication_link(c.url.trim());
    if let Ok(url) = url::Url::parse(&source)
        && url.scheme() == "https"
        && url.port().is_none()
        && url.host_str().is_some_and(|host| {
            ["twitch.tv", "kick.com", "youtube.com", "youtu.be"]
                .iter()
                .any(|d| host == *d || host.ends_with(&format!(".{d}")))
        })
    {
        return source;
    }
    String::new()
}

fn is_local(s: &str) -> bool {
    s.contains('\\')
        || s.to_ascii_lowercase().contains("file:")
        || s.split_whitespace()
            .any(|w| w.starts_with('/') || w.as_bytes().get(1..3) == Some(b":/"))
}

fn safe_text(s: &str) -> String {
    s.lines()
        .filter(|l| !is_local(l))
        .map(|l| {
            l.split_whitespace()
                .map(|word| {
                    if word.contains("://") {
                        if word.starts_with("https://") {
                            store::publication_link(word)
                        } else {
                            String::new()
                        }
                    } else {
                        word.to_owned()
                    }
                })
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

impl PostForm {
    pub fn new(site: Platform, c: &Clip) -> Self {
        let title = safe_text(Clip::original_title(c.title.trim())).replace(['\n', '<', '>'], " ");
        let mut text = safe_text(&c.desc);
        let mut t = title.chars().take(100).collect::<String>();
        if [".mp4", ".mkv", ".mov", ".webm"]
            .iter()
            .any(|suffix| t.to_lowercase().ends_with(suffix))
        {
            t.clear();
        }
        // Generated descriptions may already begin with the clip title.
        // Remove one identical heading only when prefilling the fields.
        if !t.is_empty() && text.lines().next().is_some_and(|line| line.trim() == t.trim()) {
            text = text.split_once('\n').map_or("", |(_, rest)| rest).trim_start().to_owned();
        }
        if site == Platform::YouTube {
            let url = source_link(c);
            if !text
                .to_ascii_lowercase()
                .split_whitespace()
                .any(|s| s == "#shorts")
            {
                text = if text.is_empty() {
                    "#shorts".into()
                } else {
                    format!("{text}\n\n#shorts")
                };
            }
            if !url.is_empty() && !text.contains(&url) {
                text.push_str("\n\n");
                text.push_str(&url);
            }
        }
        Self {
            site,
            title: t,
            text,
            controls: Controls::default(),
            account: None,
        }
    }

    pub fn select(&mut self, user: Option<Creator>) {
        self.account = user;
        self.controls = Controls::default();
    }
    /// TikTok accepts one caption. Preview, validation and upload must all
    /// see the exact same text, including the separator between the fields.
    pub fn tiktok_caption(&self) -> String {
        match (self.title.trim(), self.text.trim()) {
            ("", body) => body.to_owned(),
            (title, "") => title.to_owned(),
            (title, body) => format!("{title}\n{body}"),
        }
    }

    pub fn check_text(&self) -> Result<(), String> {
        match self.site {
            Platform::YouTube => {
                if self.title.trim().is_empty() {
                    return Err(crate::t("Добавь название ролика.").into());
                }
                if self.title.chars().count() > 100 {
                    return Err(crate::t("В названии YouTube допускается до 100 символов.").into());
                }
                if self.text.len() > 5000 {
                    return Err(crate::t("Описание YouTube длиннее 5 000 байт.").into());
                }
                if self.title.contains(['<', '>']) || self.text.contains(['<', '>']) {
                    return Err(crate::t("Убери угловые скобки из названия или описания.").into());
                }
            }
            Platform::TikTok if self.tiktok_caption().encode_utf16().count() > 2200 => {
                return Err(crate::t(
                    "Название и описание TikTok вместе могут занимать до 2 200 символов.",
                )
                .into());
            }
            _ => {}
        }
        Ok(())
    }
    pub fn validate(&self, media: &Media) -> Result<&Creator, String> {
        let user = self
            .account
            .as_ref()
            .ok_or(crate::t("Выбери аккаунт для публикации."))?;
        media.supports(self.site, user.max_seconds)?;
        self.check_text()?;
        self.controls.legal(self.site, user)?;
        Ok(user)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn new_identity_retains_copy_but_never_consent_or_privacy() {
        let mut f = PostForm::new(Platform::TikTok, &Clip::default());
        f.text = "Заголовок".into();
        f.controls = Controls {
            privacy: "SELF_ONLY".into(),
            accepted: true,
            interactive: [true; 3],
            ..Default::default()
        };
        f.select(Some(Creator {
            id: "2".into(),
            ..Default::default()
        }));
        assert_eq!(f.controls, Controls::default());
        assert_eq!(f.text, "Заголовок");
    }
    #[test]
    fn metadata_does_not_disclose_a_local_name_or_private_query() {
        let c = Clip {
            title: r"C:\clips\secret.mp4".into(),
            desc: "Мой клип\nD:/Downloads/private.mov".into(),
            url: "https://www.twitch.tv/streamer?oauth=secret".into(),
            ..Default::default()
        };
        let f = PostForm::new(Platform::YouTube, &c);
        assert!(f.title.is_empty());
        assert_eq!(
            f.text,
            "Мой клип\n\n#shorts\n\nhttps://www.twitch.tv/streamer"
        );
    }
    #[test]
    fn branded_private_or_disallowed_actions_are_never_submitted() {
        let u = Creator {
            privacy: vec!["SELF_ONLY".into(), "PUBLIC_TO_EVERYONE".into()],
            allowed: [true, false, true],
            ..Default::default()
        };
        let mut c = Controls {
            privacy: "SELF_ONLY".into(),
            accepted: true,
            promo: true,
            paid: true,
            ..Default::default()
        };
        assert!(c.legal(Platform::TikTok, &u).is_err());
        c.privacy = "PUBLIC_TO_EVERYONE".into();
        assert!(c.legal(Platform::TikTok, &u).is_ok());
        c.interactive[1] = true;
        assert!(c.legal(Platform::TikTok, &u).is_err());
    }
    #[test]
    fn caption_joins_only_present_fields_and_counts_the_separator() {
        let c = Clip {
            title: "One".into(),
            desc: "One".into(),
            ..Clip::default()
        };
        let mut f = PostForm::new(Platform::TikTok, &c);
        assert_eq!(f.tiktok_caption(), "One");
        f.text = "Two\n#tag".into();
        assert_eq!(f.tiktok_caption(), "One\nTwo\n#tag");
        f.title = " ".into();
        assert_eq!(f.tiktok_caption(), "Two\n#tag");
        f.title = "x".into();
        f.text = "🪩".repeat(1099);
        assert!(f.check_text().is_ok());
        f.text.push('a');
        assert!(f.check_text().is_err());
    }

    #[test]
    fn respects_platform_specific_unicode_and_byte_limits() {
        let mut t = PostForm::new(Platform::TikTok, &Clip::default());
        t.text = "🪩".repeat(1100);
        assert!(t.check_text().is_ok());
        t.text.push('a');
        assert!(t.check_text().is_err());
        let mut y = PostForm::new(Platform::YouTube, &Clip::default());
        y.title = "а".repeat(100);
        y.text = "я".repeat(2500);
        assert!(y.check_text().is_ok());
        y.text.push('a');
        assert!(y.check_text().is_err());
    }
}
