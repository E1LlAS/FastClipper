use super::*;
use crate::{
    engine::Engine,
    live::SessionDir,
    store::{Clip, Store},
};
use image::{Rgba, RgbaImage};
use std::{fs, sync::Mutex};

fn editor() -> EditorUi {
    let shared = Arc::new(Mutex::new(Store {
        cfg: Default::default(),
        clips: vec![],
    }));
    let mut ed = EditorUi::new(
        shared.clone(),
        Engine::new(shared, crossbeam_channel::unbounded().0),
        egui::Context::default(),
    );
    ed.e.path = "asset-preview-fixture.mp4".into();
    ed.e.dur = 8.;
    ed.e.b = 8.;
    ed.clip = Some(Clip::default());
    ed.active_source =
        serde_json::from_value(serde_json::json!({"sha256":vec![0u8;32],"bytes":1})).ok();
    ed
}

fn png(path: &Path, color: [u8; 4]) {
    let image = RgbaImage::from_pixel(32, 16, Rgba(color));
    image.save(path).unwrap();
}

fn until(mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !ready() {
        assert!(
            Instant::now() < deadline,
            "Не дождались кадра или окончания фоновой работы"
        );
        std::thread::sleep(Duration::from_millis(12));
    }
}

fn cached(ed: &mut EditorUi, path: &Path) -> Cached {
    let path = path.to_str().unwrap();
    let mut found = None;
    until(|| {
        ed.poll_asset_previews();
        found = ed.previews.banner(&ed.ctx, path);
        found.is_some() && ed.previews.jobs.is_empty()
    });
    found.unwrap()
}

#[test]
fn background_refresh_replaces_same_name_same_length_even_with_restored_mtime() {
    let folder = SessionDir::new("asset-change").unwrap();
    let path = folder.0.join("Баннер.png");
    let second = folder.0.join("new.png");
    png(&path, [254, 0, 0, 101]);
    png(&second, [0, 0, 254, 214]);
    let mut a = fs::read(&path).unwrap();
    let mut b = fs::read(&second).unwrap();
    let size = a.len().max(b.len());
    a.resize(size, 0);
    b.resize(size, 0);
    fs::write(&path, &a).unwrap();
    let mut ed = editor();
    let first = cached(&mut ed, &path);
    assert_eq!(first.frame.pixels.get_pixel(4, 4).0, [254, 0, 0, 101]);
    let original = fs::metadata(&path).unwrap().modified().unwrap();
    fs::write(&path, &b).unwrap();
    File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(original)
        .unwrap();
    let key = (Kind::Banner, path.to_string_lossy().into_owned());
    ed.previews.slots.get_mut(&key).unwrap().next = Instant::now();
    let new = cached(&mut ed, &path);
    assert_ne!(first.token, new.token);
    assert_eq!(new.frame.pixels.get_pixel(4, 4).0, [0, 0, 254, 214]);
    ed.previews.slots.get_mut(&key).unwrap().next = Instant::now();
    assert_eq!(
        cached(&mut ed, &path).token,
        new.token,
        "an unchanged file should not be decoded again"
    );
    fs::remove_file(&path).unwrap();
    ed.previews.slots.get_mut(&key).unwrap().next = Instant::now();
    ed.previews.watch(&ed.ctx, key.clone());
    until(|| {
        ed.collect_asset_results();
        ed.previews.jobs.is_empty()
    });
    assert!(ed.previews.watch(&ed.ctx, key).is_none());
    assert!(
        ed.previews.jobs.is_empty(),
        "failed file was immediately resubmitted"
    );
}

#[test]
fn new_overlays_fit_preview_and_even_export_pixels_for_every_canvas() {
    let mut ed = editor();
    for (mode, size) in [
        ("wide", (1920, 1080)),
        ("fit", (1080, 1920)),
        ("frame", (1080, 1080)),
        ("frame", (1266, 712)),
    ] {
        ed.e.mode = mode.into();
        ed.e.size = size;
        ed.e.crop = None;
        assert_eq!(ed.e.out_size(), size);
        let (ow, oh) = (f64::from(size.0), f64::from(size.1));
        for aspect in [16. / 9., 9. / 16., 1., 4., 1. / 3.] {
            let placement = ed.banner_settings();
            ed.place_banner("sample.png".into(), aspect, None, false, &placement);
            let layer = ed.e.banners.pop().unwrap();
            let w = layer.w * ow;
            let even_w = f64::from(crate::edit::even(w));
            let even_h = f64::from(crate::edit::even(even_w / aspect));
            for (width, height) in [(w, w / aspect), (even_w, even_h)] {
                let top = layer.y * oh - height / 2.;
                let left = layer.x * ow - width / 2.;
                assert!(left >= -1e-8 && left + width <= ow + 1e-8);
                assert!(
                    top >= -1e-8 && top + height <= oh + 1e-8,
                    "{mode} {aspect} {layer:?}"
                );
            }
            if mode == "wide" && aspect == 16. / 9. {
                assert_eq!(layer.w, 0.7);
                assert!((layer.y - 0.65).abs() < 1e-8);
            }
            if mode == "fit" && aspect == 16. / 9. {
                assert_eq!((layer.w, layer.y), (0.7, 0.78));
            }
        }
    }
}

#[test]
fn fitting_new_layers_never_repositions_existing_or_resizes_manual_media() {
    let mut ed = editor();
    ed.e.mode = "wide".into();
    ed.bn_prepare = true;
    ed.bn_next.w = 0.92;
    let manual = ed.banner_settings();
    ed.bn_prepare = false;
    ed.place_banner("manual.png".into(), 9. / 16., None, false, &manual);
    assert_eq!(ed.e.banners[0].w, 0.92);
    ed.e.banners[0].x = 0.02;
    ed.e.banners[0].y = 0.96;
    let automatic = ed.banner_settings();
    ed.place_banner("next.mp4".into(), 9. / 16., Some(1.5), false, &automatic);
    assert!(ed.e.banners[1].w < 0.32);
    let previous = &ed.e.banners[0];
    assert_eq!((previous.x, previous.y, previous.w), (0.02, 0.96, 0.92));
}

#[test]
fn import_anchors_at_eight_when_playhead_moves_to_eleven_and_respects_manual_time() {
    let folder = SessionDir::new("asset-playhead").unwrap();
    let path = folder.0.join("overlay.png");
    png(&path, [100, 145, 6, 255]);
    let mut ed = editor();
    ed.e.dur = 32.;
    ed.e.b = 32.;
    ed.player.pos = 8.;
    ed.request_banner(path.clone(), false);
    ed.player.pos = 11.;
    until(|| {
        ed.collect_asset_results();
        !ed.previews.adding()
    });
    assert_eq!(ed.e.banners[0].t, 8.);
    assert_eq!(ed.player.pos, 11.);

    ed.e.banners.clear();
    ed.bn_prepare = true;
    ed.bn_next.t = 2.5;
    ed.request_banner(path, false);
    ed.bn_next.t = 4.;
    ed.player.pos = 15.;
    until(|| {
        ed.collect_asset_results();
        !ed.previews.adding()
    });
    assert_eq!(ed.e.banners[0].t, 2.5);
    assert_eq!(ed.bn_next.t, 4.);
    ed.e.a = 3.;
    assert_eq!(ed.banner_settings().settings.t, 12.);
}

#[test]
#[ignore = "Требуется изолированный профиль медиатеки"]
fn library_gif_uses_initial_playhead_while_import_runs() {
    let profile = std::env::var_os("FC_PROFILE_DIR").expect("isolated library profile");
    assert_eq!(crate::store::app_dir(), PathBuf::from(profile));
    let folder = SessionDir::new("asset-gif-playhead").unwrap();
    let path = folder.0.join("example.gif");
    RgbaImage::from_pixel(32, 16, Rgba([17, 67, 254, 255]))
        .save(&path)
        .unwrap();
    let mut ed = editor();
    ed.e.dur = 20.;
    ed.e.b = 20.;
    ed.player.pos = 8.;
    ed.import_banner_animation(path);
    ed.player.pos = 11.;
    until(|| {
        ed.collect_asset_results();
        !ed.library.busy()
    });
    assert_eq!(ed.e.banners[0].t, 8.);
    assert_eq!(ed.player.pos, 11.);
    assert!(ed.bn_library.is_none());
}

#[test]
fn dropped_overlays_use_one_relative_start_even_after_seeking() {
    use crate::editor_ui::file_drop::{Overlay, Payload};
    let mut ed = editor();
    ed.e.a = 3.;
    ed.e.b = 23.;
    ed.e.dur = 23.;
    ed.player.pos = ed.e.a + 8.;
    let snapshot = ed.drop_stamp();
    ed.set_drop_pending(true);
    assert!(ed.export_request().is_none());
    ed.begin_batch(&[Clip::default()]);
    assert!(ed.batch.is_none() && !ed.prepare_close());
    ed.player.pos = ed.e.a + 11.;
    assert!(ed.drop_stamp() == snapshot);
    let overlays = ["a.png", "b.gif"]
        .into_iter()
        .map(Overlay::test_image)
        .collect();
    ed.set_drop_pending(false);
    ed.apply_drop(Payload::Overlays(overlays, vec![], 0), Some(snapshot));
    assert_eq!(ed.e.banners.len(), 2);
    assert!(ed.e.banners.iter().all(|b| b.t == 8.));
    assert_eq!(ed.export_request().unwrap().edit.banners.len(), 2);
}

#[test]
fn banner_add_runs_once_off_thread_and_preserves_new_control_values() {
    let folder = SessionDir::new("asset-order").unwrap();
    let path = folder.0.join("test.png");
    png(&path, [2, 3, 4, 255]);
    let mut ed = editor();
    ed.bn_next.pause = true;
    ed.bn_next.d = 1.5;
    ed.request_banner(path.clone(), false);
    assert!(ed.previews.adding());
    assert!(ed.e.banners.is_empty());
    ed.bn_next.pause = false;
    ed.bn_next.d = 3.;
    until(|| {
        ed.collect_asset_results();
        !ed.previews.adding()
    });
    assert_eq!(ed.e.banners.len(), 1);
    assert_eq!(ed.e.banners[0].d, 1.5);
    assert!(ed.e.banners[0].pause);
    assert_eq!(ed.e.banners[0].aspect, 2.);
    assert!(!ed.bn_next.pause);
    assert_eq!(ed.bn_next.d, 3.);
    ed.request_banner(path, false);
    ed.previews.cancel_additions();
    ed.collect_asset_results();
    assert_eq!(
        ed.e.banners.len(),
        1,
        "a cancelled import leaked into the clip"
    );
}

fn hold(ed: &mut EditorUi, key: Key, action: Action) -> Sender<ResultMsg> {
    ed.previews.serial = 6;
    let (replies, results) = bounded(4);
    ed.previews.workers = Some(Workers {
        send: bounded(1).0,
        results,
    });
    ed.previews.jobs.insert(
        6,
        Task {
            key,
            action,
            stop: Arc::new(AtomicBool::new(false)),
        },
    );
    replies
}

fn prepared(path: &Path) -> Prepared {
    read(
        path,
        Kind::Banner,
        None,
        Version::read(path).unwrap(),
        &|| false,
    )
    .unwrap()
}

#[test]
fn queued_additions_gate_export_batch_and_close_but_watchers_never_do() {
    let folder = SessionDir::new("asset-guard").unwrap();
    let path = folder.0.join("pending.png");
    png(&path, [1, 2, 3, 254]);
    let mut ed = editor();
    let key = (Kind::Banner, path.to_string_lossy().into_owned());
    let action = Action::Add(ed.banner_settings());
    let done = hold(&mut ed, key.clone(), action);
    assert!(ed.export_request().is_none());
    ed.begin_batch(&[Clip::default()]);
    assert!(ed.batch.is_none());
    assert!(!ed.prepare_close());
    ed.leave();
    assert!(ed.previews.adding());
    done.send(ResultMsg::Done(6, Ok(Some(prepared(&path)))))
        .unwrap();
    let request = ed
        .export_request()
        .expect("ready completion should be applied before snapshot");
    assert_eq!(request.edit.banners.len(), 1);
    assert!(ed.prepare_close());
    let _hold = hold(&mut ed, key, Action::Watch);
    assert!(ed.export_request().is_some() && ed.prepare_close());
    assert!(!ed.previews.adding());
}

#[test]
fn undo_first_background_drop_removes_autosave_and_redo_restores_video() {
    use crate::editor_ui::{draft_path, draft_stamp, file_drop::{Payload, Target}, stamp};

    let Some(dir) = crate::editor_ui::isolated_draft_test() else { return };
    let mut ed = editor();
    ed.store.lock().unwrap().cfg.out_dir = dir.join("media").to_string_lossy().into_owned();
    ed.refresh_assets();
    assert!(ed.stock_files.is_empty() && ed.e.stock.is_none() && !ed.e.sdvg);
    let id = "ordinary-background-drop";
    ed.clip.as_mut().unwrap().id = id.into();
    ed.draft_baseline = draft_stamp(&ed.e, &ed.desc);
    ed.draft_last = ed.draft_baseline.clone();
    ed.hist_base = ed.e.clone();
    ed.hist_stamp = stamp(&ed.e);

    // Supply the already decoded drop payload without launching a decoder.
    let path = folder(&ed.store, "стоки").join("first.mp4");
    fs::write(&path, b"prepared video fixture").unwrap();
    let media = Prepared {
        path: path.to_string_lossy().into_owned(),
        frame: Frame {
            pixels: Arc::new(RgbaImage::from_pixel(32, 16, Rgba([9, 8, 7, 255]))),
            aspect: 2., duration: Some(0.5), sound: false, decoder: None,
        },
        version: Arc::new(Version::read(&path).unwrap()),
    };
    let video = media.path.clone();
    ed.apply_drop(Payload::Background(media, vec!["first.mp4".into()]), None);
    assert!(ed.e.sdvg && ed.e.stock.as_ref() == Some(&video));
    ed.remember_draft(true);
    assert!(draft_path(id).is_file());

    ed.undo_step();
    assert!(!ed.e.sdvg && ed.e.stock.is_none());
    assert!(ed.confirm_drop(Target::Editor).is_none());
    ed.remember_draft(true);
    assert!(!ed.has_draft(id) && !draft_path(id).exists());

    ed.redo_step();
    assert!(ed.e.sdvg && ed.e.stock.as_ref() == Some(&video));
    assert_eq!(ed.e.stock_size, (32, 16));
    ed.undo_step();
    ed.refresh_assets();
    assert!(!ed.e.sdvg && ed.confirm_drop(Target::Editor).is_none());
    ed.redo_step();
    assert!(ed.e.sdvg && ed.e.stock.as_ref() == Some(&video));
    ed.undo_step();
    ed.leave();
    assert!(!ed.has_draft(id) && !draft_path(id).exists());
}

#[test]
fn prepared_stock_is_committed_before_close_and_late_results_are_discarded() {
    let folder = SessionDir::new("asset-stock-guard").unwrap();
    let path = folder.0.join("stock.png");
    png(&path, [9, 8, 7, 255]);
    let mut ed = editor();
    let key = (Kind::Stock, path.to_string_lossy().into_owned());
    let done = hold(&mut ed, key.clone(), Action::SelectStock(0));
    assert!(ed.export_request().is_none());
    assert!(!ed.prepare_close());
    let mut media = prepared(&path);
    media.frame.duration = Some(0.5);
    done.send(ResultMsg::Done(6, Ok(Some(media)))).unwrap();
    assert!(ed.prepare_close());
    assert_eq!(ed.e.stock.as_ref(), Some(&key.1));
    assert_eq!(ed.e.stock_size, (32, 16));
    let stale = hold(&mut ed, key, Action::SelectStock(0));
    ed.pick_stock(folder.0.join("latest.mp4").to_str().unwrap());
    stale
        .send(ResultMsg::Done(6, Ok(Some(prepared(&path)))))
        .unwrap();
    ed.collect_asset_results();
    assert!(ed.e.stock.as_deref().unwrap().ends_with("latest.mp4"));
    assert!(ed.stock_tex.is_none() && ed.stock_img.is_none());
}

#[test]
fn invalid_or_cancelled_assets_cannot_enter_the_library() {
    let folder = SessionDir::new("asset-broken").unwrap();
    let path = folder.0.join("bad.png");
    let dest = folder.0.join("managed");
    fs::write(&path, b"broken PNG").unwrap();
    assert!(import(&path, Kind::Banner, &dest, &|| false).is_err());
    png(&path, [225, 0, 0, 255]);
    assert!(import(&path, Kind::Banner, &dest, &|| true).is_err());
    assert!(!dest.exists());
    let stale = Version::read(&path).unwrap();
    png(&path, [0, 225, 0, 255]);
    assert!(read(&path, Kind::Banner, None, stale, &|| false).is_err());
}

#[test]
fn cancelling_copy_or_duplicate_verification_only_removes_private_staging() {
    use std::{cell::Cell, io::ErrorKind};
    let folder = SessionDir::new("asset-cancel-write").unwrap();
    let source = folder.0.join("shared.mp4");
    let managed = folder.0.join("managed");
    let bytes = vec![73; 512 * 1024 + 8];
    fs::write(&source, &bytes).unwrap();
    let interrupted = store::import_asset_stoppable(&source, &managed, &|| {
        fs::read_dir(&managed).ok().is_some_and(|files| {
            files
                .flatten()
                .any(|file| file.metadata().is_ok_and(|m| m.len() > 0))
        })
    });
    assert_eq!(interrupted.unwrap_err().kind(), ErrorKind::Interrupted);
    assert_eq!(fs::read_dir(&managed).unwrap().count(), 0);
    let steps = Cell::new(0);
    let shared = store::import_asset_stoppable(&source, &managed, &|| {
        steps.set(steps.get() + 1);
        false
    })
    .unwrap();
    let remaining = Cell::new(steps.get() + 2);
    let interrupted = store::import_asset_stoppable(&source, &managed, &|| {
        remaining.set(remaining.get() - 1);
        remaining.get() == 0
    });
    assert_eq!(interrupted.unwrap_err().kind(), ErrorKind::Interrupted);
    assert_eq!(fs::read_dir(&managed).unwrap().count(), 1);
    assert_eq!(fs::read(&shared).unwrap(), bytes);
    assert_eq!(fs::read(&source).unwrap(), bytes);
    assert_eq!(store::import_asset(&source, &managed).unwrap(), shared);
}

#[test]
fn cancelled_writer_still_delays_cache_cleanup_and_exit_until_staging_is_safe() {
    let mut ed = editor();
    let count = ed.previews.writing.clone();
    count.fetch_add(1, Ordering::SeqCst);
    let guard = Writing(&count);
    ed.previews.cancel_additions();
    assert!(!ed.previews.adding());
    assert!(ed.background_jobs_active());
    assert!(!ed.prepare_close());
    drop(guard);
    assert!(!ed.background_jobs_active());
    assert!(ed.prepare_close());
}

#[test]
fn failed_completion_cannot_export_an_older_snapshot_in_the_same_frame() {
    let mut ed = editor();
    let action = Action::Add(ed.banner_settings());
    let done = hold(&mut ed, (Kind::Banner, "invalid.png".into()), action);
    done.send(ResultMsg::Done(6, Err("Нечитаемый баннер".into())))
        .unwrap();
    ed.collect_asset_results();
    assert!(ed.export_request().is_none());
    assert!(!ed.previews.adding() && ed.e.banners.is_empty());
}

fn fixture(path: &Path, graph: &str, options: &[&str]) {
    let mut args = vec![
        "-nostdin",
        "-threads",
        "1",
        "-filter_threads",
        "1",
        "-f",
        "lavfi",
        "-i",
        graph,
    ];
    args.extend_from_slice(options);
    args.extend(["-threads", "1", path.to_str().unwrap()]);
    let out = crate::ff::run_stoppable(&args, &AtomicBool::new(false), Duration::from_secs(30));
    assert!(crate::ff::ok(&out), "{}", crate::ff::err_text(&out));
}

#[test]
#[ignore = "Требуется локальный FFmpeg"]
fn short_and_long_stock_choose_the_right_frame_and_never_share_a_temp_file() {
    let folder = SessionDir::new("asset-video").unwrap();
    let path = folder.0.join("короткий.mp4");
    fixture(&path, "color=red:s=90x160:r=10:d=0.4", &["-c:v", "libx264"]);
    let short = decoder::decode(path.to_str().unwrap(), Kind::Stock, &|| false).unwrap();
    assert_eq!(short.pixels.width(), crate::player::STOCK_W);
    assert!(short.pixels.height() > 800 && short.pixels.get_pixel(1, 1)[0] > 230);
    assert!((short.duration.unwrap() - 0.4).abs() < 0.02);
    assert!(!short.sound);
    let mut ed = editor();
    ed.request_stock_file(path.clone(), false);
    until(|| {
        ed.collect_asset_results();
        !ed.previews.adding()
    });
    assert_eq!(ed.e.stock_size, short.pixels.dimensions());
    let mut looped = crate::player::StockLoop::default();
    let mut still = None;
    until(|| {
        still = looped.update(
            path.to_str().unwrap(),
            ed.e.stock_size,
            0.4,
            1.28,
            5.,
            false,
            1.,
        );
        still.is_some()
    });
    let still = still.unwrap();
    assert_eq!((still.w as u32, still.h as u32), ed.e.stock_size);
    assert!(still.rgb[0] > 220);
    looped.reset();
    let long = folder.0.join("long.mp4");
    fixture(
        &long,
        "color=red:s=160x90:r=10:d=2[a];color=blue:s=160x90:r=10:d=2[b];[a][b]concat=n=2:v=1:a=0",
        &[
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=16000:cl=mono",
            "-t",
            "4",
            "-c:v",
            "libx264",
            "-c:a",
            "aac",
        ],
    );
    let mut ui = editor();
    ui.pick_stock(long.to_str().unwrap());
    until(|| {
        ui.poll_asset_previews();
        ui.stock_img.is_some()
    });
    let (w, h, pixels) = ui.stock_img.as_ref().unwrap();
    assert_eq!((*w, *h), (480, 270));
    assert!(
        pixels[2] > 230 && pixels[0] < 20,
        "stock should select t=3s"
    );
    let banner = cached(&mut ui, &long);
    assert!(banner.frame.pixels.get_pixel(0, 0)[0] > 230 && banner.frame.sound);
    let original = banner.token;
    fixture(
        &long,
        "color=green:s=160x90:r=10:d=0.4",
        &["-c:v", "libx264"],
    );
    ui.previews
        .slots
        .get_mut(&(Kind::Banner, long.to_string_lossy().into_owned()))
        .unwrap()
        .next = Instant::now();
    let changed = cached(&mut ui, &long);
    assert_ne!(original, changed.token);
    assert!(!changed.frame.sound);
    assert!(changed.frame.pixels.get_pixel(1, 1)[1] > 100);
    assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 2);
}

#[test]
#[ignore = "Требуется локальный FFmpeg с libvpx"]
fn transparent_webm_keeps_alpha_in_the_poster_and_in_playback() {
    let folder = SessionDir::new("asset-webm").unwrap();
    let file = folder.0.join("alpha.WEBM");
    fixture(
        &file,
        "color=red@0.25:s=96x64:r=10:d=0.5,format=yuva420p",
        &[
            "-c:v",
            "libvpx-vp9",
            "-auto-alt-ref",
            "0",
            "-pix_fmt",
            "yuva420p",
        ],
    );
    let path = file.to_str().unwrap();
    let poster = decoder::decode(path, Kind::Banner, &|| false).unwrap();
    assert_eq!(poster.decoder, Some("libvpx-vp9"));
    assert!((52..=74).contains(&poster.pixels.get_pixel(8, 8)[3]));
    let mut player = crate::player::MediaPlayback::default();
    player.prepared(path, poster.decoder);
    let mut frame = None;
    until(|| {
        frame = player.update(path, poster.aspect, 0.1, false, 1.).1;
        frame.is_some()
    });
    assert!((52..=74).contains(&frame.unwrap().rgba[3]));
}

#[test]
#[ignore = "Требуется локальный FFmpeg"]
fn first_frame_state_recovers_from_a_failed_decode_after_retry() {
    let folder = SessionDir::new("asset-first-frame").unwrap();
    let file = folder.0.join("repair.mp4");
    fs::write(&file, b"broken").unwrap();
    let mut ed = editor();
    ed.e.path = file.to_string_lossy().into_owned();
    ed.e.size = (160, 90);
    ed.player.open(&ed.e.path, ed.e.size);
    assert_eq!(ed.preview_test_state(), (false, true));
    until(|| {
        ed.pull_frame();
        !ed.preview_test_state().1
    });
    assert_eq!(ed.preview_test_state(), (false, false));
    fixture(&file, "color=blue:s=160x90:r=10:d=1", &["-c:v", "libx264"]);
    ed.player.seek(0.);
    assert_eq!(ed.preview_test_state(), (false, true));
    until(|| {
        ed.pull_frame();
        !ed.preview_test_state().1
    });
    assert_eq!(ed.preview_test_state(), (true, false));
    assert!(ed.frame_img.as_ref().unwrap().2[2] > 230);
}

#[test]
#[ignore = "Требуется локальный FFmpeg"]
fn visible_source_frame_survives_simultaneous_stock_and_overlay_imports() {
    let folder = SessionDir::new("asset-visible-frame").unwrap();
    let source = folder.0.join("blue.mp4");
    let stock = folder.0.join("red.mp4");
    let overlay = folder.0.join("green.png");
    let broken = folder.0.join("bad.png");
    fixture(
        &source,
        "color=blue:s=160x90:r=10:d=1",
        &["-c:v", "libx264"],
    );
    fixture(&stock, "color=red:s=160x90:r=10:d=1", &["-c:v", "libx264"]);
    png(&overlay, [0, 255, 0, 255]);
    fs::write(&broken, b"broken").unwrap();
    let mut ed = editor();
    ed.e.path = source.to_string_lossy().into_owned();
    ed.e.size = (160, 90);
    ed.player.open(&ed.e.path, ed.e.size);
    until(|| {
        ed.pull_frame();
        ed.preview_test_state().0
    });
    let input_id = ed.frame_tex.as_ref().unwrap().id();
    let assert_blue = |ed: &EditorUi| {
        let rgb = &ed.frame_img.as_ref().unwrap().2;
        assert!(rgb[2] > 230 && rgb[0] < 15);
        assert_eq!(ed.frame_tex.as_ref().unwrap().id(), input_id);
    };
    ed.request_stock_file(stock, false);
    ed.request_banner(overlay, false);
    assert_eq!(ed.preview_test_state(), (false, true));
    until(|| {
        ed.poll_asset_previews();
        ed.pull_frame();
        assert_blue(&ed);
        ed.preview_test_state().0
    });
    assert_eq!(ed.e.banners.len(), 1);
    assert!(ed.stock_img.as_ref().unwrap().2[0] > 230);
    let path = ed.e.banners[0].path.clone();
    let layer = ed.previews.banner(&ed.ctx, &path).unwrap();
    assert_eq!(layer.frame.pixels.get_pixel(0, 0).0, [0, 255, 0, 255]);
    ed.request_banner(broken, false);
    until(|| {
        ed.poll_asset_previews();
        ed.pull_frame();
        assert_blue(&ed);
        ed.preview_test_state().0
    });
    assert_eq!(ed.e.banners.len(), 1);
}

#[test]
#[ignore = "Requires copies of the synthetic media_output_qa fixtures in an isolated FC_PREVIEW_CINEMA directory"]
fn isolated_cinema_sources_decode_in_background_and_seek_on_both_players() {
    let root =
        PathBuf::from(std::env::var_os("FC_PREVIEW_CINEMA").expect("isolated cinema fixtures"))
            .canonicalize()
            .unwrap();
    assert_eq!(std::env::temp_dir().canonicalize().unwrap(), root);
    assert_eq!(
        Path::new(&std::env::var_os("FC_TEST").unwrap())
            .canonicalize()
            .unwrap(),
        root
    );
    assert!(store::app_dir().canonicalize().unwrap().starts_with(&root));
    for (name, bytes, duration, tracks) in [
        ("film.mkv", 61_009_833, 5400., 1),
        ("two.mp4", 11_003_873, 126., 2),
        ("wide.mov", 982_836, 0., 1),
    ] {
        let file = root.join(name);
        assert_eq!(file.canonicalize().unwrap().parent(), Some(root.as_path()));
        assert_eq!(file.metadata().unwrap().len(), bytes);
        let path = file.to_str().unwrap();
        let before = Version::read(&file).unwrap();
        let mut ed = editor();
        let start = Instant::now();
        ed.request_stock_file(file.clone(), false);
        ed.request_banner(file.clone(), false);
        assert!(ed.e.banners.is_empty() && ed.e.stock.is_none());
        let submit = start.elapsed();
        until(|| {
            ed.collect_asset_results();
            !ed.previews.adding()
        });
        assert_eq!(ed.e.banners.len(), 1, "{name}");
        assert!(ed.e.banners[0].video && ed.e.banners[0].sound);
        let poster = ed.previews.banner(&ed.ctx, path).unwrap();
        let length = poster.frame.duration.unwrap();
        assert!(length > 0. && (duration == 0. || (duration - length).abs() < 0.15));
        assert_eq!(ed.previews.duration(path), Some(length));
        let (_, _, voices) = crate::ff::editor_info_tracked(path, &AtomicBool::new(false));
        assert_eq!(voices.len(), tracks, "{name}");
        let at = (length - 1.6).max(0.);
        let mut overlay = crate::player::MediaPlayback::default();
        overlay.prepared(path, poster.frame.decoder);
        let mut stock = crate::player::StockLoop::default();
        let mut rgba = None;
        let mut rgb = None;
        until(|| {
            if rgb.is_none() {
                rgb = stock.update(path, ed.e.stock_size, length, at, length - at, false, 1.);
            }
            if rgba.is_none() {
                rgba = overlay.update(path, poster.frame.aspect, at, false, 1.).1;
            }
            rgba.is_some() && rgb.is_some()
        });
        let rgba = rgba.unwrap();
        let rgb = rgb.unwrap();
        let sample_a = rgba.rgba[4 * (rgba.size[0] * 4 + rgba.size[0] / 2)];
        let sample_b = rgb.rgb[3 * (rgb.w * 4 + rgb.w / 2)];
        if duration > 0. {
            // Both synthetic sources flash a white strip at .4 s each second.
            assert!(
                sample_a > 215 && sample_b > 215,
                "{name} @ {at} -> {sample_a} {sample_b}"
            );
        }
        println!(
            "{name} duration={length} tracks={tracks} at={at} poster={:?} overlay={:?} stock={:?} submitted={submit:?} elapsed={:?} samples={sample_a}/{sample_b}",
            poster.frame.pixels.dimensions(),
            rgba.size,
            ed.e.stock_size,
            start.elapsed()
        );
        assert_eq!(Version::read(&file).unwrap(), before);
    }
}
