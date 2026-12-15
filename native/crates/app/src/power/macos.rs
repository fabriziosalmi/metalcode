//! IPowerService on macOS: CoreGraphics idle time and session lock, IOKit power sources and assertions, and the
//! NSWorkspace and NSProcessInfo notifications.

use std::ptr::NonNull;
use std::sync::{Mutex, Once};

use block2::RcBlock;
use core_foundation::base::{CFType, TCFType};
use core_foundation::boolean::CFBoolean;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::number::CFNumber;
use core_foundation::string::{CFString, CFStringRef};
use futures::channel::mpsc::UnboundedSender;
use objc2_app_kit::{NSView, NSWindowDidChangeOcclusionStateNotification, NSWindowOcclusionState, NSWorkspace, NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification, NSWorkspaceDidWakeNotification, NSWorkspaceWillPowerOffNotification, NSWorkspaceWillSleepNotification};
use objc2_foundation::{NSDistributedNotificationCenter, NSNotification, NSNotificationCenter, NSOperationQueue, NSProcessInfo, NSProcessInfoThermalStateDidChangeNotification, NSString};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::json;

use super::{PowerEvent, thermal_state_name};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceSecondsSinceLastEventType(source: i32, event_type: u32) -> f64;
    fn CGSessionCopyCurrentDictionary() -> CFDictionaryRef;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSCopyPowerSourcesInfo() -> *const std::ffi::c_void;
    fn IOPSGetProvidingPowerSourceType(snapshot: *const std::ffi::c_void) -> CFStringRef;
    fn IOPSNotificationCreateRunLoopSource(callback: extern "C" fn(*mut std::ffi::c_void), context: *mut std::ffi::c_void) -> *const std::ffi::c_void;
    fn IOPMAssertionCreateWithName(assertion_type: CFStringRef, level: u32, name: CFStringRef, id: *mut u32) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
    fn IOPMCopyCPUPowerStatus(status: *mut CFDictionaryRef) -> i32;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRunLoopGetMain() -> *const std::ffi::c_void;
    fn CFRunLoopAddSource(run_loop: *const std::ffi::c_void, source: *const std::ffi::c_void, mode: CFStringRef);
    static kCFRunLoopDefaultMode: CFStringRef;
}

unsafe extern "C" {
    fn notify_register_dispatch(name: *const std::ffi::c_char, token: *mut i32, queue: *const std::ffi::c_void, handler: &block2::DynBlock<dyn Fn(i32)>) -> u32;
    static _dispatch_main_q: std::ffi::c_void;
    static _dispatch_source_type_memorypressure: std::ffi::c_void;
    static _dispatch_source_type_timer: std::ffi::c_void;
    fn dispatch_source_create(kind: *const std::ffi::c_void, handle: usize, mask: usize, queue: *const std::ffi::c_void) -> *mut std::ffi::c_void;
    fn dispatch_source_set_event_handler(source: *mut std::ffi::c_void, handler: &block2::DynBlock<dyn Fn()>);
    fn dispatch_source_set_timer(source: *mut std::ffi::c_void, start: u64, interval: u64, leeway: u64);
    fn dispatch_source_get_data(source: *mut std::ffi::c_void) -> usize;
    fn dispatch_resume(object: *mut std::ffi::c_void);
    fn dispatch_time(when: u64, delta: i64) -> u64;
    fn malloc_zone_pressure_relief(zone: *mut std::ffi::c_void, goal: usize) -> usize;
    fn pthread_set_qos_class_self_np(qos_class: u32, relative_priority: i32) -> i32;
    fn clonefile(src: *const std::ffi::c_char, dst: *const std::ffi::c_char, flags: u32) -> i32;
}

const DISPATCH_MEMORYPRESSURE_WARN: usize = 0x2;
const DISPATCH_MEMORYPRESSURE_CRITICAL: usize = 0x4;
const QOS_CLASS_USER_INTERACTIVE: u32 = 0x21;
const QOS_CLASS_USER_INITIATED: u32 = 0x19;
const QOS_CLASS_UTILITY: u32 = 0x11;
const QOS_CLASS_BACKGROUND: u32 = 0x09;

/// kCGEventSourceStateCombinedSessionState and kCGAnyInputEventType.
const COMBINED_SESSION_STATE: i32 = 0;
const ANY_INPUT_EVENT: u32 = u32::MAX;
const ASSERTION_LEVEL_ON: u32 = 255;

/// powerMonitor.getSystemIdleTime: whole seconds since the last input event.
pub fn system_idle_time() -> u64 {
    // SAFETY: takes two constants and returns seconds; no pointers pass.
    unsafe { CGEventSourceSecondsSinceLastEventType(COMBINED_SESSION_STATE, ANY_INPUT_EVENT) as u64 }
}

pub(super) fn screen_locked() -> bool {
    // SAFETY: returns an owned dictionary or null, checked below.
    let dictionary = unsafe { CGSessionCopyCurrentDictionary() };
    if dictionary.is_null() {
        return false;
    }
    // SAFETY: non-null and owned (Copy rule), so the wrapper releases it once.
    let dictionary: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_create_rule(dictionary) };
    dictionary.find(CFString::new("CGSSessionScreenIsLocked")).and_then(|value| value.downcast::<CFBoolean>()).is_some_and(bool::from)
}

/// powerMonitor.getCurrentThermalState: NSProcessInfo's state by Electron's names.
pub fn thermal_state() -> &'static str {
    thermal_state_name(NSProcessInfo::processInfo().thermalState().0)
}

/// powerMonitor.isOnBatteryPower: the providing power source is the battery (kIOPMBatteryPowerKey).
pub fn on_battery_power() -> bool {
    // SAFETY: `snapshot` is non-null and owned, released by its wrapper at the end; `source` follows the Get rule, and its wrapper retains it.
    unsafe {
        let snapshot = IOPSCopyPowerSourcesInfo();
        if snapshot.is_null() {
            return false;
        }
        let source = IOPSGetProvidingPowerSourceType(snapshot);
        let on_battery = !source.is_null() && CFString::wrap_under_get_rule(source).to_string() == "Battery Power";
        CFType::wrap_under_create_rule(snapshot as _);
        on_battery
    }
}

/// The macOS CPU speed limit in percent (Electron's `speed-limit-change`), 100 when the system reports none.
fn speed_limit() -> i64 {
    let mut status: CFDictionaryRef = std::ptr::null();
    // SAFETY: `status` is a local the call fills with an owned dictionary.
    if unsafe { IOPMCopyCPUPowerStatus(&mut status) } != 0 || status.is_null() {
        return 100;
    }
    // SAFETY: non-null and owned (Copy rule), so the wrapper releases it once.
    let status: CFDictionary<CFString, CFType> = unsafe { CFDictionary::wrap_under_create_rule(status) };
    status.find(CFString::new("CPU_Speed_Limit")).and_then(|value| value.downcast::<CFNumber>()).and_then(|number| number.to_i64()).unwrap_or(100)
}

pub(super) type Assertion = u32;

/// An IOPM assertion for a powerSaveBlocker type; `None` when IOKit refuses it.
pub(super) fn create_assertion(blocker_type: &str) -> Option<Assertion> {
    let assertion_type = match blocker_type {
        "prevent-display-sleep" => "NoDisplaySleepAssertion",
        _ => "NoIdleSleepAssertion",
    };
    let mut assertion = 0;
    let name = CFString::new("Electron");
    // SAFETY: both CFStrings live to the end of the statement; `assertion` is a local the call fills.
    let created = unsafe { IOPMAssertionCreateWithName(CFString::new(assertion_type).as_concrete_TypeRef(), ASSERTION_LEVEL_ON, name.as_concrete_TypeRef(), &mut assertion) };
    (created == 0).then_some(assertion)
}

pub(super) fn release_assertion(assertion: u32) {
    // SAFETY: takes the assertion id IOPMAssertionCreateWithName returned; no pointers pass.
    unsafe { IOPMAssertionRelease(assertion) };
}

static EVENTS: Mutex<Vec<UnboundedSender<PowerEvent>>> = Mutex::new(Vec::new());
static OBSERVING: Once = Once::new();
static ON_BATTERY: Mutex<Option<bool>> = Mutex::new(None);

fn send(event: PowerEvent) {
    EVENTS.lock().unwrap().retain(|events| events.unbounded_send(event.clone()).is_ok());
}

/// powerMonitor's events as ExtHostPower methods, delivered on the main thread to every receiver: suspend and resume,
/// shutdown, screen lock, thermal state, battery and speed limit changes. The observers live as long as the app.
pub fn watch(events: UnboundedSender<PowerEvent>) {
    EVENTS.lock().unwrap().push(events);
    OBSERVING.call_once(observe_power_events);
}

fn observe_power_events() {
    let queue = NSOperationQueue::mainQueue();
    let observe = |center: &NSNotificationCenter, name: &NSString, event: fn() -> PowerEvent| {
        let block = RcBlock::new(move |_: NonNull<NSNotification>| send(event()));
        // SAFETY: the center copies the block; `name` and `queue` are alive for the call.
        let observer = unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), None, Some(&queue), &block) };
        // The center keeps the block; the token is never removed, the app observes until it quits.
        std::mem::forget(observer);
    };
    let workspace = NSWorkspace::sharedWorkspace().notificationCenter();
    // SAFETY: an AppKit constant, set before any app code runs.
    observe(&workspace, unsafe { NSWorkspaceWillSleepNotification }, || ("$onDidSuspend", Vec::new()));
    // SAFETY: an AppKit constant, set before any app code runs.
    observe(&workspace, unsafe { NSWorkspaceDidWakeNotification }, || ("$onDidResume", Vec::new()));
    // SAFETY: an AppKit constant, set before any app code runs.
    observe(&workspace, unsafe { NSWorkspaceWillPowerOffNotification }, || ("$onWillShutdown", Vec::new()));
    let distributed = NSDistributedNotificationCenter::defaultCenter();
    observe(&distributed, &NSString::from_str("com.apple.screenIsLocked"), || ("$onDidLockScreen", Vec::new()));
    observe(&distributed, &NSString::from_str("com.apple.screenIsUnlocked"), || ("$onDidUnlockScreen", Vec::new()));
    // SAFETY: a Foundation constant, set before any app code runs.
    observe(&NSNotificationCenter::defaultCenter(), unsafe { NSProcessInfoThermalStateDidChangeNotification }, || ("$onDidChangeThermalState", vec![json!(thermal_state())]));

    *ON_BATTERY.lock().unwrap() = Some(on_battery_power());
    // SAFETY: the callback is a static fn that reads no context; the source is added to the main run loop and never removed.
    unsafe {
        let source = IOPSNotificationCreateRunLoopSource(power_sources_changed, std::ptr::null_mut());
        CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopDefaultMode);
    }
    let mut token = 0;
    let handler = RcBlock::new(move |_: i32| send(("$onDidChangeSpeedLimit", vec![json!(speed_limit())])));
    // SAFETY: the name is a C literal, `token` a local and the main queue a static; libnotify copies the block.
    unsafe { notify_register_dispatch(c"com.apple.system.power.CPU".as_ptr(), &mut token, &_dispatch_main_q as *const _, &handler) };
}

/// Electron's `nativeTheme` `updated` for `prefersReducedMotion` (accessibilityService.ts): the macOS accessibility
/// display options changed. Call once; the observer lives as long as the app.
pub fn watch_accessibility_display(changed: UnboundedSender<()>) {
    let block = RcBlock::new(move |_: NonNull<NSNotification>| drop(changed.unbounded_send(())));
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    // SAFETY: the center copies the block; the name is an AppKit constant, and the queue is alive for the call.
    let observer = unsafe { center.addObserverForName_object_queue_usingBlock(Some(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification), None, Some(&NSOperationQueue::mainQueue()), &block) };
    std::mem::forget(observer);
}

/// powerMonitor `on-ac` and `on-battery`: sent when the providing source changes, not on every battery update.
extern "C" fn power_sources_changed(_: *mut std::ffi::c_void) {
    let on_battery = on_battery_power();
    let mut last = ON_BATTERY.lock().unwrap();
    if *last == Some(on_battery) {
        return;
    }
    *last = Some(on_battery);
    send(("$onDidChangeOnBatteryPower", vec![json!(on_battery)]));
}

/// Sets the Darwin QoS class of the calling thread (`pthread_set_qos_class_self_np`) so XNU routes UI work to
/// P-cores (`UserInteractive`) and background indexing/watching/IPC work to E-cores (`Utility`/`Background`).
pub fn set_thread_qos(qos: super::ThreadQos) {
    let class = match qos {
        super::ThreadQos::UserInteractive => QOS_CLASS_USER_INTERACTIVE,
        super::ThreadQos::UserInitiated => QOS_CLASS_USER_INITIATED,
        super::ThreadQos::Utility => QOS_CLASS_UTILITY,
        super::ThreadQos::Background => QOS_CLASS_BACKGROUND,
    };
    // SAFETY: `pthread_set_qos_class_self_np` only adjusts the calling thread's QoS class; no pointers pass.
    unsafe {
        pthread_set_qos_class_self_np(class, 0);
    }
}

/// Schedules a coalesced GCD repeating timer on the main queue with explicit hardware wakeup leeway (ms) so macOS
/// batches wakeups across sessions.
pub fn schedule_coalesced_timer(interval_ms: u64, leeway_ms: u64, on_tick: impl Fn() + 'static) {
    // SAFETY: `_dispatch_source_type_timer` and `_dispatch_main_q` are libSystem statics; the source lives for the
    // app lifetime and libdispatch copies the handler block.
    unsafe {
        let source = dispatch_source_create(&_dispatch_source_type_timer as *const _, 0, 0, &_dispatch_main_q as *const _);
        if source.is_null() {
            return;
        }
        let interval_ns = interval_ms.saturating_mul(1_000_000);
        let leeway_ns = leeway_ms.saturating_mul(1_000_000);
        let start = dispatch_time(0, interval_ns as i64);
        dispatch_source_set_timer(source, start, interval_ns, leeway_ns);
        let handler = RcBlock::new(on_tick);
        dispatch_source_set_event_handler(source, &handler);
        dispatch_resume(source);
    }
}

/// Instant Copy-on-Write file duplication on APFS via `clonefile(2)`, falling back to `std::fs::copy` on
/// cross-volume or non-APFS destinations.
pub fn clonefile_cow(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    if let (Ok(c_src), Ok(c_dst)) = (CString::new(src.as_os_str().as_bytes()), CString::new(dst.as_os_str().as_bytes())) {
        // SAFETY: both paths are valid NUL-terminated C strings alive for the duration of the syscall.
        if unsafe { clonefile(c_src.as_ptr(), c_dst.as_ptr(), 0) } == 0 {
            return Ok(());
        }
    }
    std::fs::copy(src, dst)?;
    Ok(())
}

/// Asks Darwin `libmalloc` to return free pages across all malloc zones to the kernel via `MADV_FREE_REUSABLE`,
/// immediately lowering the process's physical footprint seen by Jetsam without immediate zero-fill cost.
pub fn release_free_pages() {
    // SAFETY: passing NULL relieves all default/registered malloc zones; goal 0 relieves all free pages. Thread-safe.
    unsafe {
        malloc_zone_pressure_relief(std::ptr::null_mut(), 0);
    }
}

/// Registers a GCD `DISPATCH_SOURCE_TYPE_MEMORYPRESSURE` listener on the main queue for WARN and CRITICAL events.
/// Releases free libmalloc pages immediately and forwards the pressure level to the workbench.
pub fn watch_memory_pressure(events: UnboundedSender<super::MemoryPressure>) {
    // SAFETY: `_dispatch_source_type_memorypressure` and `_dispatch_main_q` are libSystem statics; the source lives
    // for the lifetime of the app and libdispatch copies the handler block.
    unsafe {
        let source = dispatch_source_create(
            &_dispatch_source_type_memorypressure as *const _,
            0,
            DISPATCH_MEMORYPRESSURE_WARN | DISPATCH_MEMORYPRESSURE_CRITICAL,
            &_dispatch_main_q as *const _,
        );
        if source.is_null() {
            return;
        }
        let source_addr = source as usize;
        let handler = RcBlock::new(move || {
            release_free_pages();
            // SAFETY: `source_addr` is the live dispatch source created above; called on the main queue.
            let flags = dispatch_source_get_data(source_addr as *mut std::ffi::c_void);
            let level = if flags & DISPATCH_MEMORYPRESSURE_CRITICAL != 0 {
                super::MemoryPressure::Critical
            } else {
                super::MemoryPressure::Warning
            };
            let _ = events.unbounded_send(level);
        });
        dispatch_source_set_event_handler(source, &handler);
        dispatch_resume(source);
    }
}

/// Sets or clears macOS kernel background throttling (`PRIO_DARWIN_BG`) on `pid` and all descendant child
/// processes (e.g. Bun extension host + spawned Language Servers) so occluded sessions consume minimal CPU/I/O
/// while staying alive and 100% VS Code compatible.
pub fn set_process_background_throttle(pid: u32, background: bool) {
    if pid == 0 {
        return;
    }
    let prio = if background { libc::PRIO_DARWIN_BG } else { 0 };
    let mut pids = vec![pid];
    if let Ok(tree) = crate::ps::list_processes(pid, 0.0) {
        fn collect(node: &crate::ps::ProcessItem, out: &mut Vec<u32>) {
            for child in &node.children {
                if child.pid > 0 {
                    out.push(child.pid);
                }
                collect(child, out);
            }
        }
        collect(&tree, &mut pids);
    }
    for target in pids {
        // SAFETY: `PRIO_DARWIN_PROCESS` with a non-zero live child PID only adjusts that process's Darwin scheduling/I/O tier.
        unsafe {
            libc::setpriority(libc::PRIO_DARWIN_PROCESS, target, prio);
        }
    }
}

/// Subscribes to `NSWindowDidChangeOcclusionStateNotification` for `window` and reports `true` whenever the window is
/// completely occluded (covered, minimized, or on another macOS Space).
pub fn watch_window_occlusion(window: &gpui::Window, events: UnboundedSender<bool>) {
    let Ok(handle) = HasWindowHandle::window_handle(window) else { return };
    let RawWindowHandle::AppKit(appkit) = handle.as_raw() else { return };
    // SAFETY: `appkit.ns_view` is the live NSView backing this GPUI window on the main thread.
    let ns_view: &NSView = unsafe { appkit.ns_view.cast::<NSView>().as_ref() };
    let Some(ns_window) = ns_view.window() else { return };
    let block = RcBlock::new(move |notification: NonNull<NSNotification>| {
        // SAFETY: AppKit delivers the NSNotification with the observed NSWindow as `object` on the main queue.
        let occluded = unsafe {
            notification
                .as_ref()
                .object()
                .and_then(|obj| obj.downcast::<objc2_app_kit::NSWindow>().ok())
                .is_some_and(|win| !win.occlusionState().contains(NSWindowOcclusionState::Visible))
        };
        if occluded {
            release_free_pages();
        }
        let _ = events.unbounded_send(occluded);
    });
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: `NSWindowDidChangeOcclusionStateNotification` is an AppKit constant; `ns_window` is alive; the center copies the block.
    let observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(NSWindowDidChangeOcclusionStateNotification),
            Some(&*ns_window),
            Some(&NSOperationQueue::mainQueue()),
            &block,
        )
    };
    std::mem::forget(observer);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn darwin_qos_and_apfs_clonefile_work() {
        set_thread_qos(crate::power::ThreadQos::Utility);
        let dir = std::env::temp_dir().join(format!("rscode-apfs-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("src.txt");
        let dst = dir.join("dst.txt");
        std::fs::write(&src, b"apfs cow test payload").unwrap();
        clonefile_cow(&src, &dst).unwrap();
        assert_eq!(std::fs::read(&dst).unwrap(), b"apfs cow test payload");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
