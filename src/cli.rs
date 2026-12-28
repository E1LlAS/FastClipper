//! Диагностика из командной строки до открытия основного окна.
//! Неизвестные параметры и маркер обновления обрабатывает обычный запуск.
mod editor;
mod media;
mod online;
mod recordings;

pub(super) fn dispatch(args: &[String], has_proxy: bool) -> bool {
    let [_, command, params @ ..] = args else {
        return false;
    };
    match (command.as_str(), params) {
        ("--edittest", [video, dir, ..]) => editor::edit_test(video, std::path::Path::new(dir)),
        ("--selftest", [out, rest @ ..]) => online::selftest(out, rest.first().map(String::as_str)),
        ("--camrender", [dir, _, ..]) => media::render_frames(dir, &params[1..]),
        ("--camtest", [out, _, ..]) => media::find_camera(out, &params[1..]),
        ("--grabclips", [dir, _, ..]) => online::grab_clips(dir, &params[1..]),
        ("--titleflow", [out, file, ..]) => media::trace_title(out, file),
        ("--titletest", [out, _, ..]) => media::test_titles(out, &params[1..]),
        ("--subtest", [video, quality, out, ..]) => media::transcribe(video, quality, out),
        ("--movietest", [src, out, ..]) => recordings::analyze(src, out),
        ("--movierun" | "--ytrun" | "--slicerun", [src, out, rest @ ..]) => {
            recordings::cut(command, src, out, rest.first().map(String::as_str))
        }
        ("--kicktest", [name, dir, ..]) => online::test_kick(name, dir),
        ("--nettest", [out, ..]) => {
            let _ = std::fs::write(out, crate::diagnostics::network_report());
        }
        ("--dltest", [url, out, ..]) => online::test_download(url, out, has_proxy),
        ("--ffmpegtest", [out, ..]) => media::test_ffmpeg(out),
        ("--stocktest", [query, dir, out, ..]) => online::test_stock(query, dir, out),
        _ => return false,
    }
    true
}

#[test]
fn normal_startup_and_incomplete_commands_use_the_window() {
    for argv in [
        vec![],
        vec!["fc"],
        vec!["fc", "--updated", "marker"],
        vec!["fc", "--selftest"],
        vec!["fc", "--camrender", "dir"],
        vec!["fc", "--movierun", "movie"],
        vec!["fc", "--subtest", "file", "quality"],
        vec!["fc", "--stocktest", "topic", "dir"],
    ] {
        let args = argv.into_iter().map(str::to_owned).collect::<Vec<_>>();
        assert!(!dispatch(&args, false), "{args:?}");
    }
}
