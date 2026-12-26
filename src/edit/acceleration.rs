//! Choose paths independently. Include transfers in the benchmark.
use super::{Progress, ff};
use std::collections::HashMap;
use std::sync::{Mutex, atomic::Ordering};
use std::time::{Duration, Instant};
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Plan {
    pub opencl: bool,
    pub encoder: bool,
}
pub(super) const DEVICE: [&str; 4] = ["-init_hw_device", "opencl=fc", "-filter_hw_device", "fc"];
fn soft(size: (u32, u32), gpu: bool) -> String {
    let r = (size.0.min(size.1) / 18).max(1);
    if gpu {
        format!(
            "format=yuv420p,hwupload,boxblur_opencl={r}:2:{}:2,hwdownload,format=yuv420p",
            r / 2
        )
    } else {
        format!("boxblur={r}:2:{}:2", r / 2)
    }
}
pub(super) fn accelerate(graph: &str, size: (u32, u32)) -> String {
    graph.replace(
        &format!("]{}[soft", soft(size, false)),
        &format!("]{}[soft", soft(size, true)),
    )
}
pub(super) fn plan(size: (u32, u32), duration: f64, graph: &str, progress: &Progress) -> Plan {
    if !ff::GPU_ON.load(Ordering::Relaxed) || progress.cancelled() {
        return Plan::default();
    }
    if !crate::performance::filters() || duration < 30. || !graph.contains("[soft") {
        return Plan {
            opencl: false,
            encoder: true,
        };
    }
    static PLANS: std::sync::LazyLock<Mutex<HashMap<(u32, u32), (u64, u32, Plan)>>> =
        std::sync::LazyLock::new(Default::default);
    let epoch = ff::gpu_epoch();
    let threads = crate::performance::threads();
    if let Some((last, count, plan)) = PLANS.lock().unwrap().get(&size)
        && *last == epoch && *count == threads {
        return *plan;
    }
    // Give hardware enough work to amortize device creation. Limit
    // pixel count on large exports to keep the probe bounded.
    let frames = (1920u64 * 1080 * 120 / (size.0.max(1) as u64 * size.1.max(1) as u64))
        .clamp(30, 120)
        .to_string();
    let source = format!("testsrc2=size={}x{}:rate=30", size.0, size.1);
    let test = |blur: bool, gpu: bool| -> Option<Duration> {
        if progress.cancelled() {
            return None;
        }
        let mut args = Vec::<String>::new();
        if blur && gpu {
            args.extend(DEVICE.map(String::from))
        }
        args.extend(["-f", "lavfi", "-i", &source, "-frames:v", &frames].map(String::from));
        if blur {
            args.extend(["-vf".to_owned(), soft(size, gpu)])
        } else {
            let (codec, hardware) = ff::video_args(18, false, gpu);
            if hardware != gpu {
                return None;
            }
            args.extend(codec);
        }
        args.extend(["-f", "null", "-"].map(String::from));
        crate::diagnostics::record(format_args!("Проверка скорости | размытие={blur} GPU={gpu}"));
        let start = Instant::now();
        let r = ff::run_stoppable(&args, &progress.stop, Duration::from_secs(8));
        ff::ok(&r).then(|| start.elapsed())
    };
    let faster = |blur| {
        let Some(gpu) = test(blur, true) else {
            return false;
        };
        let cpu = test(blur, false);
        #[cfg(test)]
        eprintln!("export blur={blur} gpu={gpu:?} cpu={cpu:?}");
        cpu.is_none_or(|t| gpu.as_secs_f64() < t.as_secs_f64() * 0.95)
    };
    let plan = Plan {
        opencl: faster(true),
        encoder: faster(false),
    };
    if !progress.cancelled() && ff::gpu_epoch() == epoch {
        PLANS.lock().unwrap().insert(size, (epoch, threads, plan));
    }
    plan
}
#[test]
fn patch_only_mask_sequence() {
    let s = "[a]boxblur=60:2:30:2[soft2];[b]boxblur=60:2:30:2[other]";
    let graph = accelerate(s, (1920, 1080));
    assert_eq!(graph.matches("boxblur_opencl").count(), 1);
    assert!(graph.ends_with("[b]boxblur=60:2:30:2[other]"));
}
#[test]
#[ignore]
fn profile_export() {
    eprintln!(
        "export selected {:?}",
        plan((1920, 1080), 120., "[soft0]", &Progress::default())
    );
}
