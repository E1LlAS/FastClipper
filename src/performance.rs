//! One admission policy for renderers and ML tasks. Live capture is never
//! admitted through the export queue and never paused by the game switch.
use std::sync::{Arc,Condvar,LazyLock,Mutex,RwLock,atomic::{AtomicBool,Ordering::Relaxed}};
use std::time::Duration;
use crate::{ff,store,w};
use serde::{Serialize,Deserialize};

#[derive(Serialize,Deserialize,Clone,Debug,PartialEq,Eq)]
#[serde(default)]
pub(crate) struct Settings {
    mode:usize, jobs:u32, threads:u32, low:bool,
    device:Option<u32>, decode:bool, filters:bool, batch:u32, ai_jobs:u32,
    game:usize, game_export:usize, exceptions:String, ram_reserve:u32,
}
impl Default for Settings {
    fn default()->Self {Self{mode:0,jobs:1,threads:4,low:false,device:None,decode:true,
        filters:true,batch:2,ai_jobs:1,game:0,game_export:0,exceptions:String::new(),ram_reserve:2}}
}
#[derive(Clone,Default)]
struct Gpu { index:u32,name:String,vendor:u32, dedicated:u64, budget:u64, usage:u64 }
impl Gpu {
    fn encoder(&self)->Option<&'static str>{
        match self.vendor {0x10de=>Some("h264_nvenc"),0x1002=>Some("h264_amf"),0x8086=>Some("h264_qsv"),_=>None}
    }
}
#[derive(Default,Clone)]
struct Machine { cpus:u32,cpu:String,total:u64,free:u64,gpus:Vec<Gpu> }
static MACHINE:LazyLock<RwLock<Machine>>=LazyLock::new(||RwLock::new(Machine{cpus:logical(),..Default::default()}));
static PREFS:LazyLock<RwLock<Settings>>=LazyLock::new(Default::default);
static GAME:AtomicBool=AtomicBool::new(false);
static STARTED:AtomicBool=AtomicBool::new(false);
fn logical()->u32 {std::thread::available_parallelism().map_or(4,|c|c.get() as u32)}
fn prefs()->std::sync::RwLockReadGuard<'static,Settings>{PREFS.read().unwrap_or_else(|e|e.into_inner())}
fn machine()->std::sync::RwLockReadGuard<'static,Machine>{MACHINE.read().unwrap_or_else(|e|e.into_inner())}
pub(crate) fn apply(s:&Settings){
    let changed = {
        let mut current = PREFS.write().unwrap_or_else(|e|e.into_inner());
        let changed = current.device != s.device;
        *current = s.clone();
        changed
    };
    if s.game!=1 {GAME.store(s.game==2,Relaxed);}
    if changed {ff::reset_gpu();}
    WAKE.notify_all();
}
fn sample_game(read: impl FnOnce(&str) -> bool) {
    let conf = prefs().clone();
    let game = match conf.game {
        1 => read(&conf.exceptions),
        2 => true,
        _ => false,
    };
    // A shell query can finish after the user changes mode or exclusions.
    let latest = prefs();
    if latest.game == conf.game && latest.exceptions == conf.exceptions {
        GAME.store(game, Relaxed);
    }
}
pub(crate) fn start(s:&Settings) {
    apply(s);
    if STARTED.swap(true,Relaxed){return}
    std::thread::spawn(||{
        let mut m=Machine{cpus:logical(),..Default::default()};
        #[cfg(windows)] {
            if let Ok(k)=winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0"){
                m.cpu=k.get_value::<String,_>("ProcessorNameString").unwrap_or_default().trim().to_owned();
            }
        }
        let mut interval=0;
        loop {
            sample_game(detect);
            if interval%3==0 {
                inspect(&mut m);
                let changed = {
                    let mut old = MACHINE.write().unwrap_or_else(|e|e.into_inner());
                    let changed = old.gpus.iter().map(|g|(g.index,g.vendor,&g.name))
                        .ne(m.gpus.iter().map(|g|(g.index,g.vendor,&g.name)));
                    *old = m.clone();
                    changed
                };
                if changed {ff::reset_gpu();}
            }
            if ff::GPU_ON.load(Relaxed) && ff::gpu_known().is_none() {
                ff::probe_in_background();
            }
            interval=(interval+1)%3;
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}
#[cfg(windows)]
fn inspect(m:&mut Machine){
    use windows::Win32::{Graphics::Dxgi::*,System::SystemInformation::*};
    use windows::core::Interface;
    // Keep DXGI objects on the sampler thread; publish only plain numbers.
    unsafe{
        let mut ram=MEMORYSTATUSEX{dwLength:std::mem::size_of::<MEMORYSTATUSEX>() as u32,..Default::default()};
        if GlobalMemoryStatusEx(&mut ram).is_ok(){m.total=ram.ullTotalPhys;m.free=ram.ullAvailPhys;}
        let Ok(factory)=CreateDXGIFactory1::<IDXGIFactory1>() else{return};
        let mut gpus=Vec::new();
        for index in 0..16 {
            let Ok(a)=factory.EnumAdapters1(index) else{break};
            let mut d=DXGI_ADAPTER_DESC1::default();
            if a.GetDesc1(&mut d).is_err() || d.Flags & 2 !=0 {continue}
            let mut memory=DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            if let Ok(adapter)=a.cast::<IDXGIAdapter3>() {
                let _=adapter.QueryVideoMemoryInfo(0,DXGI_MEMORY_SEGMENT_GROUP_LOCAL,&mut memory);
            }
            let end=d.Description.iter().position(|v|*v==0).unwrap_or(d.Description.len());
            gpus.push(Gpu{index,vendor:d.VendorId,name:String::from_utf16_lossy(&d.Description[..end]),
                dedicated:d.DedicatedVideoMemory as u64,budget:memory.Budget,usage:memory.CurrentUsage});
        }
        m.gpus=gpus;
    }
}
#[cfg(not(windows))] fn inspect(_: &mut Machine){}
#[cfg(not(windows))] fn detect(_: &str)->bool{false}
#[cfg(any(windows, test))]
fn foreground_game(
    exceptions: &str,
    shell_state: Option<i32>,
    foreground_pid: impl FnOnce() -> u32,
    image: impl FnOnce(u32) -> Option<String>,
) -> bool {
    const RUNNING_D3D_FULL_SCREEN: i32 = 3;
    if shell_state != Some(RUNNING_D3D_FULL_SCREEN) {
        return false;
    }
    let pid = foreground_pid();
    // Focus can disappear between the shell query and GetForegroundWindow.
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    if exceptions.trim().is_empty() {
        return true;
    }
    let Some(path) = image(pid) else { return false };
    let name = path.rsplit('\\').next().unwrap_or("");
    !exceptions.split([',', ';', '\n']).any(|x| name.eq_ignore_ascii_case(x.trim()))
}

#[cfg(windows)]
fn detect(exceptions:&str)->bool{
    // Windows shell status, no process memory or input hooks.
    #[link(name="shell32")]
    unsafe extern "system" {fn SHQueryUserNotificationState(state:*mut i32)->i32;}
    use windows::Win32::UI::WindowsAndMessaging::*;
    let mut state = 0;
    let ok = unsafe { SHQueryUserNotificationState(&mut state) } >= 0;
    foreground_game(exceptions, ok.then_some(state), || {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut pid)); }
        pid
    }, process_image)
}

#[cfg(windows)]
fn process_image(pid: u32) -> Option<String> {
    use windows::Win32::{System::Threading::*, Foundation::CloseHandle};
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut exe=[0u16;1024];
        let mut n=exe.len() as u32;
        let result=QueryFullProcessImageNameW(handle,PROCESS_NAME_WIN32,windows::core::PWSTR(exe.as_mut_ptr()),&mut n);
        let _=CloseHandle(handle);
        result.ok()?;
        Some(String::from_utf16_lossy(&exe[..n as usize]))
    }
}
pub(crate) fn gaming()->bool{GAME.load(Relaxed)}
fn pressure(m:&Machine,s:&Settings)->bool {
    (m.free!=0 && m.free<(s.ram_reserve.clamp(1,16) as u64)<<30)
        || m.gpus.iter().filter(|g|s.device.is_none_or(|i|i==g.index))
          .any(|g|g.budget!=0 && g.usage>g.budget/10*9)
}
fn limit(s:&Settings,m:&Machine,game:bool)->usize {
    if game && s.game_export==1 {return 0}
    if (game && s.game_export==0) || pressure(m,s) || s.mode==1 {return 1}
    let max=if m.total>=24<<30 && m.cpus>=12 {4} else if m.total>=10<<30 && m.cpus>=6 {2}else{1};
    (s.jobs as usize).clamp(1,max)
}
pub(crate) fn export_limit()->usize{limit(&prefs(),&machine(),gaming())}
pub(crate) fn export_hardware_key()->String {
    let count=threads();
    let selected=prefs().device;
    let m=machine();
    let gpu=m.gpus.iter().filter(|g|selected.is_none_or(|idx|g.index==idx))
        .map(|g|g.name.as_str()).collect::<Vec<_>>().join(",");
    let cpu=if m.cpu.is_empty(){std::env::var("PROCESSOR_IDENTIFIER").unwrap_or_default()}else{m.cpu.clone()};
    format!("{cpu}|{count}|{gpu}")
}
pub(crate) fn threads()->u32{
    let s=prefs();let m=machine();
    let n=m.cpus.max(1);
    if (gaming()&&s.game_export==0) || pressure(&m,&s) {return n.min(2).min(if s.mode==4 {s.threads.max(1)} else {2})}
    let normal=match s.mode {
        1=>2,2=>(n/2).min(6),3=>n,4=>s.threads,
        _=>if m.total<8<<30 {2}else{(n*2/3).clamp(2,8)}
    };
    (normal/limit(&s,&m,gaming()).max(1) as u32).clamp(1,n)
}
pub(crate) fn background()->bool{let s=prefs();s.low||s.mode==1||(gaming()&&s.game_export==0)}
pub(crate) fn decode()->bool{prefs().decode}
pub(crate) fn filters()->bool{let s=prefs();s.filters && !(gaming() && s.game_export==0)}
pub(crate) fn batch()->usize {
    let s=prefs();
    if gaming()||s.mode==1||pressure(&machine(),&s){1}else{s.batch.clamp(1,2) as usize}
}
pub(crate) fn allow_gpu()->bool{store::neural_gpu()}
pub(crate) fn gpu_index()->Option<u32>{let idx=prefs().device?;machine().gpus.iter().any(|g|g.index==idx).then_some(idx)}
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct EncoderTarget {
    pub index: Option<u32>,
    pub codec: Option<&'static str>,
    pub nvenc: Option<usize>,
}
fn target(selected:Option<u32>,m:&Machine)->EncoderTarget {
    let Some(gpu) = m.gpus.iter().find(|g|Some(g.index)==selected) else {
        return EncoderTarget::default();
    };
    EncoderTarget {
        index:selected, codec:gpu.encoder(),
        nvenc:m.gpus.iter().filter(|g|g.vendor==0x10de).position(|g|g.index==gpu.index),
    }
}
pub(crate) fn encoder_target()->EncoderTarget {
    let s = prefs();
    target(s.device,&machine())
}
// Admission is per task. A call to another model on the same thread shares
// its permit. An outstanding Ollama request can finish on a different thread
// after cancellation, so it retains the slot, but never the thread-local key.
#[derive(Default)]
struct Slots {
    active: usize,
    next: u64,
    queue: std::collections::VecDeque<u64>,
}
impl Slots {
    fn enqueue(&mut self) -> u64 {
        let id = self.next;
        self.next = id.wrapping_add(1);
        self.queue.push_back(id);
        id
    }
    fn enter(&mut self, id:u64, limit:usize) -> bool {
        if self.active >= limit || self.queue.front() != Some(&id) { return false; }
        self.queue.pop_front();
        self.active += 1;
        true
    }
}
static AI: LazyLock<Mutex<Slots>> = LazyLock::new(Default::default);
static WAKE: Condvar = Condvar::new();
thread_local! {
    static CURRENT: std::cell::RefCell<std::rc::Weak<Permit>> = const { std::cell::RefCell::new(std::rc::Weak::new()) };
}
pub(crate) struct Slot(());
impl Drop for Slot {
    fn drop(&mut self) {
        AI.lock().unwrap_or_else(|e|e.into_inner()).active -= 1;
        WAKE.notify_all();
    }
}
pub(crate) struct Permit(pub(crate) Arc<Slot>);
type Guard = std::rc::Rc<Permit>;
struct Waiting(u64);
impl Drop for Waiting {
    fn drop(&mut self) {
        // Also remove a cancelled ticket if a caller unwinds while waiting.
        AI.lock().unwrap_or_else(|e|e.into_inner()).queue.retain(|id|*id != self.0);
        WAKE.notify_all();
    }
}
fn ai_limit(s:&Settings,m:&Machine,game:bool)->usize {
    if game || pressure(m,s) || s.mode==1 || m.total < 12<<30 {1}
    else {s.ai_jobs.clamp(1,3) as usize}
}
fn admit(current:&dyn Fn()->bool, wait:bool)->Result<Guard,String> {
    let check = || {
        if !current() {return Err(crate::t("Обработка отменена").to_owned());}
        store::require_neural()
    };
    check()?;
    if let Some(guard) = CURRENT.with(|slot|slot.borrow().upgrade()) {return Ok(guard);}
    let ticket = Waiting(AI.lock().unwrap_or_else(|e|e.into_inner()).enqueue());
    loop {
        check()?;
        let limit = ai_limit(&prefs(), &machine(), gaming());
        let mut slots = AI.lock().unwrap_or_else(|e|e.into_inner());
        if slots.enter(ticket.0,limit) {
            drop(slots);
            let guard = std::rc::Rc::new(Permit(Arc::new(Slot(()))));
            CURRENT.with(|slot|*slot.borrow_mut() = std::rc::Rc::downgrade(&guard));
            return Ok(guard);
        }
        if !wait {return Err(crate::t("Распознавание занято.").into());}
        // Stop flags and resource pressure can change without a notification.
        drop(WAKE.wait_timeout(slots,Duration::from_millis(80)).unwrap_or_else(|e|e.into_inner()));
    }
}
pub(crate) fn acquire_ai(stop:&AtomicBool)->Result<Guard,String> {
    acquire_ai_while(&||!stop.load(Relaxed))
}
pub(crate) fn acquire_ai_while(current:&dyn Fn()->bool)->Result<Guard,String> {
    admit(current,true)
}
pub(crate) fn try_ai(stop:&AtomicBool)->Result<Guard,String> {
    admit(&||!stop.load(Relaxed),false)
}
pub(crate) fn ai_threads()->u32 {
    let count = threads().clamp(1,12);
    if gaming() {count.min(2)} else {count}
}
pub(crate) fn ollama_options()->serde_json::Value {
    let mut options = serde_json::json!({"num_thread":ai_threads()});
    if !store::neural_gpu() {options["num_gpu"] = 0.into();}
    options
}
pub(crate) fn ai_background()->bool {gaming() || background()}
pub(crate) fn ai_contended()->bool {!AI.lock().unwrap_or_else(|e|e.into_inner()).queue.is_empty()}
fn gb(n:u64)->String{crate::tf!("{:.1} ГБ",n as f64/1073741824.)}
pub(crate) fn panel(ui:&mut egui::Ui,p:&w::Pal,cfg:&mut store::Config) {
    let s=&mut cfg.performance;
    let m=machine().clone();
    w::seg_fit(ui,p,"perf_mode",&["Авто","Экономия","Баланс","Максимум","Вручную"],&mut s.mode);
    ui.add_space(6.);
    w::wrap(ui,p,crate::tf!("{}  ·  {} потоков  ·  {} свободно из {}",m.cpu,m.cpus,gb(m.free),gb(m.total)),w::T_TEXT,false);
    for gpu in &m.gpus{
        let video=if gpu.dedicated>0 {crate::tf!("  ·  {} видеопамяти",gb(gpu.dedicated))}else{String::new()};
        w::wrap(ui,p,crate::tf!("{}{video}  ·  занято приложением {} из {} доступных",gpu.name,gb(gpu.usage),gb(gpu.budget)),w::T_HINT,true);
    }
    if m.gpus.len()>1{
        let mut names=vec![crate::t("Автовыбор")];
        names.extend(m.gpus.iter().map(|g|g.name.as_str()));
        let mut idx=m.gpus.iter().position(|g|Some(g.index)==s.device).map_or(0,|i|i+1);
        if w::seg_fit(ui,p,"fc_gpu",&names,&mut idx){s.device=idx.checked_sub(1).map(|i|m.gpus[i].index);}
        w::wrap(ui,p,crate::t("Windows ML использует выбранную карту. Для NVENC передаём номер карты NVIDIA, для AMD и Intel выбираем тип кодировщика. Драйверы и сторонние программы могут выбрать другую карту."),w::T_HINT,true);
    }
    let encoder=match ff::gpu_known() {Some(Some(enc)) if cfg.gpu_encode=>enc, None if cfg.gpu_encode=>crate::t("идёт проверка"),_=>"CPU · libx264"};
    w::label(ui,p,crate::tf!("Кодировщик: {encoder}   ·   Потоков на задачу: {}   ·   Задач одновременно: {}",threads(),export_limit()),w::T_TEXT,false);
    ui.add_space(6.);
    ui.horizontal_wrapped(|ui|{
        w::check(ui,p,&mut cfg.gpu_encode,"Кодирование на GPU");
        w::check(ui,p,&mut s.decode,"Декодирование на GPU при анализе");
        if cfg.gpu_encode {w::check(ui,p,&mut s.filters,"Размытие фона OpenCL при экспорте");}
    });
    ui.horizontal(|ui|{
        w::label(ui,p,crate::t("Нейросети"),w::T_TEXT,false);
        let mut idx=usize::from(cfg.neural_cpu);
        if w::seg(ui,p,"perf-neural",&["GPU","CPU"],&mut idx){cfg.neural_cpu=idx==1;}
        if !cfg.neural_enabled {w::label(ui,p,crate::t("Нейросети выключены"),w::T_HINT,true);}
    });
    w::wrap(ui,p,crate::t("Декодирование ускоряет анализ видео. Выбор устройства нейросетей действует отдельно для Windows ML, Ollama и совместимых программ распознавания речи. Real-ESRGAN требует Vulkan."),w::T_HINT,true);
    if s.mode==4 {
        ui.horizontal_wrapped(|ui|{w::label(ui,p,crate::t("Потоки кодировщика CPU"),w::T_TEXT,false);w::slider_u32(ui,&mut s.threads,1,m.cpus.max(2),"");});
    }
    ui.horizontal_wrapped(|ui|{w::label(ui,p,crate::t("Параллельные экспорты"),w::T_TEXT,false);w::slider_u32(ui,&mut s.jobs,1,4,"");});
    w::check(ui,p,&mut s.low,"Низкий приоритет фоновой обработки");
    ui.collapsing(crate::t("Память и нейросети"),|ui|{
        ui.horizontal_wrapped(|ui|{w::label(ui,p,crate::t("Резерв ОЗУ"),w::T_TEXT,false);w::slider_u32(ui,&mut s.ram_reserve,1,16,crate::t(" ГБ"));});
        ui.horizontal_wrapped(|ui|{w::label(ui,p,crate::t("Задачи нейросетей"),w::T_TEXT,false);w::slider_u32(ui,&mut s.ai_jobs,1,3,"");});
        ui.horizontal_wrapped(|ui|{w::label(ui,p,crate::t("Кадров за раз при авторазмытии"),w::T_TEXT,false);w::slider_u32(ui,&mut s.batch,1,2,"");});
        let (active,waiting) = {
            let slots = AI.lock().unwrap_or_else(|e|e.into_inner());
            (slots.active,slots.queue.len())
        };
        w::wrap(ui,p,crate::tf!("Задач в работе {} · в ожидании {} · текущий предел {}",active,waiting,ai_limit(s,&m,gaming())),w::T_HINT,true);
        w::wrap(ui,p,crate::t("Лимит общий для эфиров, распознавания речи, оценки, поиска и видеоанализа. В игре, при экономии или нехватке памяти новые задачи идут по одной. Размер пакета зависит от скорости модели."),w::T_HINT,true);
    });
}
pub(crate) fn game_panel(ui:&mut egui::Ui,p:&w::Pal,s:&mut Settings){
    w::seg_fit(ui,p,"game_mode",&["Выключен","Автоматически","Включён"],&mut s.game);
    if s.game==0{return}
    w::wrap(ui,p,if gaming(){crate::t("Игровой режим активен. Слежение за эфирами работает.")}else{crate::t("Ожидание полноэкранной Direct3D-игры. Для оконных игр включи режим вручную.")},w::T_HINT,true);
    w::seg_fit(ui,p,"game_export",&["Снизить нагрузку","Приостановить очередь","Оставить экспорт"],&mut s.game_export);
    if s.game==1{
        w::label(ui,p,crate::t("Исключения"),w::T_TEXT,false);
        w::input(ui,p,&mut s.exceptions,"Имена .exe через запятую",ui.available_width().min(500.));
    }
    w::wrap(ui,p,crate::t("Во время игры нейросети обрабатывают одну задачу и один кадр за раз. Ограничения потоков и приоритета применяются при запуске новых процессов. Выбор выше относится к экспорту."),w::T_HINT,true);
}
#[cfg(test)]
mod game_qa;
#[cfg(test)] mod tests{
    use super::*;
    #[test]
    fn nested_cancel_and_detached_response_share_exactly_one_slot() {
        let stop = AtomicBool::new(false);
        let first = acquire_ai(&stop).unwrap();
        let other = try_ai(&stop).unwrap();
        assert!(std::rc::Rc::ptr_eq(&first,&other));
        assert!(try_ai(&AtomicBool::new(true)).is_err());
        let unfinished = first.0.clone();
        let weak = Arc::downgrade(&unfinished);
        drop(first);
        assert!(std::rc::Rc::ptr_eq(&other,&try_ai(&stop).unwrap()));
        drop(other);
        assert!(CURRENT.with(|slot|slot.borrow().upgrade().is_none()));
        assert!(weak.upgrade().is_some());
        std::thread::spawn(move ||drop(unfinished)).join().unwrap();
        assert!(weak.upgrade().is_none());
    }
    #[test]
    fn task_admission_respects_queue_order_and_reduced_limits() {
        let mut slots = Slots::default();
        let first = slots.enqueue();
        let second = slots.enqueue();
        let last = slots.enqueue();
        assert!(!slots.enter(second,2));
        assert!(slots.enter(first,2));
        assert!(slots.enter(second,2));
        assert!(!slots.enter(last,1));
        slots.active -= 1;
        assert!(!slots.enter(last,1));
        slots.active -= 1;
        assert!(slots.enter(last,1));
        assert!(slots.queue.is_empty());
    }
    #[test]
    fn game_and_memory_reduce_ai_even_when_export_is_unrestricted() {
        let mut s = Settings{ai_jobs:9,game_export:2,..Default::default()};
        let mut m = Machine{total:32<<30,free:16<<30,cpus:16,..Default::default()};
        assert_eq!(ai_limit(&s,&m,false),3);
        assert_eq!(ai_limit(&s,&m,true),1);
        m.gpus.push(Gpu{budget:1000,usage:950,..Default::default()});
        assert_eq!(ai_limit(&s,&m,false),1);
        m.gpus.clear();
        s.mode = 1;
        assert_eq!(ai_limit(&s,&m,false),1);
        s.mode = 4;
        m.total = 8<<30;
        assert_eq!(ai_limit(&s,&m,false),1);
    }
    #[test]
    fn dxgi_and_nvenc_ordinals_are_not_interchangeable() {
        let mut m = Machine::default();
        for (index,vendor) in [0x8086,0x10de,0x1002,0x10de].into_iter().enumerate() {
            m.gpus.push(Gpu{index:index as u32,vendor,..Default::default()});
        }
        assert_eq!(target(Some(3),&m).nvenc,Some(1));
        assert_eq!(target(Some(2),&m).codec,Some("h264_amf"));
        assert_eq!(target(Some(0),&m).codec,Some("h264_qsv"));
        assert_eq!(target(Some(2),&m).nvenc,None);
        assert_eq!(target(Some(12),&m),EncoderTarget::default());
    }
    #[test]
    #[ignore = "process-local performance settings; run this test alone with --exact"]
    fn manual_game_mode_and_running_admissions_are_reversible() {
        // No sampler, desktop inspection, live connections or persistent settings.
        assert!(!STARTED.load(Relaxed));
        assert!(store::neural());
        assert_eq!(AI.lock().unwrap().active, 0);
        struct Restore(Settings, Machine, bool, bool, bool);
        impl Drop for Restore {
            fn drop(&mut self) {
                *MACHINE.write().unwrap_or_else(|e|e.into_inner()) = self.1.clone();
                apply(&self.0);
                GAME.store(self.2, Relaxed);
                ff::GPU_ON.store(self.3, Relaxed);
                store::set_neural(true, self.4);
            }
        }
        let _restore = Restore(prefs().clone(), machine().clone(), gaming(),
            ff::GPU_ON.load(Relaxed), !store::neural_gpu());
        *MACHINE.write().unwrap() = Machine {
            cpus: 16, total: 32 << 30, free: 16 << 30, ..Default::default()
        };
        let mut s = Settings {
            mode: 4, threads: 10, jobs: 2, ai_jobs: 2, batch: 2, ..Default::default()
        };
        for encode in [true, false] {
            for cpu in [true, false] {
                for decode_enabled in [true, false] {
                    ff::GPU_ON.store(encode, Relaxed);
                    store::set_neural(true, cpu);
                    s.decode = decode_enabled;
                    apply(&s);
                    assert_eq!((allow_gpu(), decode()), (!cpu, decode_enabled));
                    assert_eq!(ff::GPU_ON.load(Relaxed), encode);
                }
            }
        }
        let another = || std::thread::spawn(|| try_ai(&AtomicBool::new(false)).is_ok())
            .join().unwrap();
        let held = acquire_ai(&AtomicBool::new(false)).unwrap();
        assert_eq!((export_limit(), threads(), batch()), (2, 5, 2));
        assert!(another());
        s.game = 2;
        for (policy, exports) in [(0, 1), (1, 0), (2, 2)] {
            s.game_export = policy;
            apply(&s);
            assert!(gaming() && ai_background());
            assert_eq!((export_limit(), ai_threads(), batch()), (exports, 2, 1));
            assert_eq!(background(), policy == 0);
            assert_eq!(filters(), policy != 0);
            assert!(!another());
            assert_eq!(AI.lock().unwrap().active, 1);
            // Lowering a limit does not block the rest of the same operation.
            assert!(std::rc::Rc::ptr_eq(&held, &try_ai(&AtomicBool::new(false)).unwrap()));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let waiting = std::thread::spawn(move || {
            let since = std::time::Instant::now();
            acquire_ai_while(&|| !flag.load(Relaxed) && since.elapsed() < Duration::from_secs(5)).is_err()
        });
        let since = std::time::Instant::now();
        while !ai_contended() && since.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(ai_contended());
        stop.store(true, Relaxed);
        assert!(waiting.join().unwrap());
        assert!(!ai_contended());
        s.game = 0;
        apply(&s);
        assert!(!gaming() && !ai_background());
        assert_eq!((export_limit(), threads(), batch()), (2, 5, 2));
        assert!(another());
        drop(held);
        assert_eq!(AI.lock().unwrap().active, 0);
    }
    #[test]fn resource_pressure_and_play_limit_only_new_work(){
        let mut s=Settings{jobs:4,..Default::default()};
        let mut m=Machine{total:32<<30,free:16<<30,cpus:16,..Default::default()};
        assert_eq!(limit(&s,&m,false),4);
        assert_eq!(limit(&s,&m,true),1);
        s.game_export=1;
        assert_eq!(limit(&s,&m,true),0);
        m.free=1<<30;
        assert_eq!(limit(&s,&m,false),1);
    }
}
