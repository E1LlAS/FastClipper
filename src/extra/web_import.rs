//! Creator builds publish through the official API. Only site-specific video
//! importers may run here, including when a job resumes from an old profile.
use std::process::Command;

fn domain(host: &str, root: &str) -> bool {
    host == root || host.strip_suffix(root).is_some_and(|p| p.ends_with('.'))
}

pub(crate) fn unsupported() -> &'static str {
    crate::t("Вставь прямую ссылку с поддерживаемой площадки или выбери файл с компьютера.")
}

pub(super) fn tool_required() -> &'static str {
    crate::t("Для видео по ссылке подключи yt-dlp 2026.12.12 для Windows x64 в разделе «Инструменты и модели».")
}

/// Check the exact input passed to the subprocess. Helpers must never see a
/// search expression, an unparsed option, or an arbitrary embedding page.
pub(crate) fn extractor(input: &str) -> Result<&'static str, &'static str> {
    let url = url::Url::parse(input).map_err(|_| unsupported())?;
    let host = url.domain().ok_or_else(unsupported)?.trim_end_matches('.');
    if !matches!(url.scheme(), "https" | "http") || url.port().is_some()
        || !url.username().is_empty() || url.password().is_some()
        || input.contains('\\') || input.chars().any(|c| c.is_control())
    {
        return Err(unsupported());
    }
    let site = |name| domain(host, name);
    if site("youtube.com") || site("youtu.be") || site("youtube-nocookie.com")
        || site("ytimg.com") || site("googlevideo.com")
    {
        return Err(crate::youtube_live::import_disabled());
    }
    // The extractor restriction also applies to nested video references.
    // In particular, VK and OK pages can contain a YouTube player instead.
    match () {
        _ if site("vk.com") || site("vk.ru") || site("vkvideo.ru") => Ok("vk,vk:.*"),
        _ if site("rutube.ru") => Ok("rutube,rutube:.*"),
        _ if site("vimeo.com") => Ok("vimeo,vimeo:.*"),
        _ if site("ok.ru") || site("odnoklassniki.ru") => Ok("odnoklassniki"),
        _ if site("twitch.tv") => Ok("twitch:.*"),
        _ if site("kick.com") => Ok("kick:.*"),
        _ if site("dailymotion.com") || site("dai.ly") => Ok("dailymotion"),
        _ if site("tiktok.com") => Ok("tiktok,vm.tiktok,tiktok:.*"),
        _ if site("instagram.com") => Ok("instagram,instagram:.*"),
        _ if site("twitter.com") || site("x.com") => Ok("twitter"),
        _ if site("bilibili.com") || site("b23.tv") => Ok("bilibili,bilibili:.*"),
        _ => Err(unsupported()),
    }
}

pub(super) fn configure(command: &mut Command, args: &[String]) -> Result<(), &'static str> {
    let [.., separator, source] = args else { return Err(unsupported()) };
    if separator != "--" { return Err(unsupported()); }
    let allowed = extractor(source)?;
    command.env("YTDLP_NO_PLUGINS", "1").args([
        "--ignore-config", "--no-plugin-dirs", "--no-remote-components",
        "--use-extractors", allowed,
    ]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creator_import_denies_search_direct_urls_and_generic_fallbacks() {
        for value in [
            "ytsearch12:hello", "gvsearch:cats", "yt:Example", "https://youtu.be/DemoTest_01",
            "https://music.YOUTUBE.com./watch?v=DemoTest_01", "https://youtube-nocookie.com/embed/DemoTest_01",
            "https://i.ytimg.com/vi/DemoTest_01/mqdefault.jpg", "https://r1.googlevideo.com/videoplayback",
            "https://youtube.googleapis.com/youtube/v3/videos", "https://drive.google.com/file/d/example",
            "https://vk.com@youtube.com/", "https://vk.com.example.org/video-123_1",
            "https://example.org/embedded-player", "https://vk.com:8080/a", "file:///C:/test.mp4",
        ] {
            assert!(extractor(value).is_err(), "{value}");
        }
        let mut cmd = Command::new("not-started");
        assert!(configure(&mut cmd, &["-J".into(), "ytsearch12:query".into()]).is_err());
        assert_eq!(cmd.get_args().count(), 0);
    }

    #[test]
    fn creator_import_limits_nested_extraction_to_the_selected_site() {
        for (host, allowed) in [
            ("m.vk.com", "vk,vk:.*"), ("vkvideo.ru", "vk,vk:.*"),
            ("rutube.ru", "rutube,rutube:.*"), ("player.vimeo.com", "vimeo,vimeo:.*"),
            ("ok.ru", "odnoklassniki"), ("www.twitch.tv", "twitch:.*"), ("kick.com", "kick:.*"),
        ] {
            let mut cmd = Command::new("not-started");
            configure(&mut cmd, &["-J".into(), "--".into(), format!("https://{host}/video")]).unwrap();
            let flags: Vec<_> = cmd.get_args().map(|arg| arg.to_str().unwrap()).collect();
            assert_eq!(flags, ["--ignore-config", "--no-plugin-dirs", "--no-remote-components", "--use-extractors", allowed]);
        }
    }
}
