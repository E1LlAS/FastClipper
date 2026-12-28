//! A negative Vulkan-loader result is sufficient to explain why NCNN cannot
//! start. A positive enumeration alone does not establish NCNN compatibility.
use std::ffi::{c_char, c_void};
use std::ptr::null;
use std::time::{Duration, Instant};

type Instance = *mut c_void;
type VkResult = i32;
const VK_SUCCESS: VkResult = 0;
const VK_ERROR_INCOMPATIBLE_DRIVER: VkResult = -9;

#[repr(C)]
struct InstanceCreateInfo {
    s_type: u32,
    next: *const c_void,
    flags: u32,
    app_info: *const c_void,
    enabled_layer_count: u32,
    layer_names: *const *const c_char,
    enabled_ext_count: u32,
    extension_names: *const *const c_char,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(path: *const u16, reserved: *mut c_void, flags: u32) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    fn FreeLibrary(module: *mut c_void) -> i32;
}
struct Module(*mut c_void);
impl Drop for Module {
    fn drop(&mut self) { unsafe { FreeLibrary(self.0); } }
}

pub(super) const ARG: &str = "--fastclipper-vulkan-probe";
const REPORTED_NO_DEVICE: i32 = 41;
const PROBE_RETURNED: i32 = 42;

pub(super) fn worker() -> ! {
    std::process::exit(if no_system_device() { REPORTED_NO_DEVICE } else { PROBE_RETURNED });
}

/// Isolate the native driver query. The loader/driver may block inside FFI;
/// it must not leave uninterruptible Vulkan calls in the app process.
pub(super) fn checked(deadline: Duration) -> super::Availability {
    use std::os::windows::process::CommandExt as _;
    use std::process::{Command, Stdio};
    use super::Availability;
    let Ok(exe) = std::env::current_exe() else { return Availability::Unknown };
    let Ok(mut child) = crate::ff::spawn_owned(Command::new(exe).arg(ARG).creation_flags(0x0800_0000)
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())) else {
        return Availability::Unknown;
    };
    let until = Instant::now() + deadline;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return match status.code() {
                Some(REPORTED_NO_DEVICE) => Availability::NoDevice,
                // As before, a responsive probe that cannot rule out the
                // app-supplied Vulkan loader does not block processing.
                Some(PROBE_RETURNED) => Availability::Ready,
                _ => Availability::Unknown,
            },
            Ok(None) if Instant::now() < until => std::thread::sleep(Duration::from_millis(30)),
            _ => {
                // TerminateProcess is asynchronous. Avoid an unbounded wait
                // on a driver fault; dropping Child closes the Windows handles.
                let _ = child.kill();
                return Availability::Unknown;
            }
        }
    }
}

fn no_system_device() -> bool {
    unsafe {
        // Only use the installed system-loader, never one found in the working directory.
        let name: Vec<_> = "vulkan-1.dll".encode_utf16().chain([0]).collect();
        let lib = LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), 0x800);
        if lib.is_null() { return false; } // A package-specific loader might exist. Unknown.
        let lib = Module(lib);
        let create = GetProcAddress(lib.0, c"vkCreateInstance".as_ptr());
        let enumerate = GetProcAddress(lib.0, c"vkEnumeratePhysicalDevices".as_ptr());
        let destroy = GetProcAddress(lib.0, c"vkDestroyInstance".as_ptr());
        if create.is_null() || enumerate.is_null() || destroy.is_null() { return false; }
        let create: unsafe extern "system" fn(*const InstanceCreateInfo, *const c_void, *mut Instance) -> VkResult = std::mem::transmute(create);
        let enumerate: unsafe extern "system" fn(Instance, *mut u32, *mut c_void) -> VkResult = std::mem::transmute(enumerate);
        let destroy: unsafe extern "system" fn(Instance, *const c_void) = std::mem::transmute(destroy);
        let ci = InstanceCreateInfo {
            s_type: 1, next: null(), flags: 0, app_info: null(), enabled_layer_count: 0,
            layer_names: null(), enabled_ext_count: 0, extension_names: null(),
        };
        let mut instance = std::ptr::null_mut();
        match create(&ci, null(), &mut instance) {
            VK_ERROR_INCOMPATIBLE_DRIVER => true,
            VK_SUCCESS if !instance.is_null() => {
                let mut count = 0;
                let result = enumerate(instance, &mut count, std::ptr::null_mut());
                destroy(instance, null());
                result == VK_SUCCESS && count == 0
            }
            _ => false,
        }
    }
}
