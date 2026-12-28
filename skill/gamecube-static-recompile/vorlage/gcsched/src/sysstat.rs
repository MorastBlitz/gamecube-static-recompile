//! Auslastung für die Leistungsanzeige: CPU (Spiel und einzelne Kerne), GPU, Arbeitsspeicher.
//! Gemessen wird zweimal pro Sekunde auf einem eigenen Thread, damit das Fenster nie darauf wartet.

use std::ffi::{c_char, c_void, CStr};
use std::sync::{atomic::{AtomicBool, Ordering::Relaxed}, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Default, PartialEq)]
pub struct Sample {
    /// Vom Spiel belegte Kerne (1,0 = ein Kern voll)
    pub cpu: f32,
    /// Auslastung jedes Kerns in Prozent (alle Programme); zuerst die Effizienz-, dann die Performance-Kerne
    pub cores: Vec<u8>,
    pub e_cores: usize,
    /// GPU-Auslastung in Prozent (alle Programme)
    pub gpu: Option<u8>,
    /// Speicher des Spiels und des Macs in Bytes
    pub ram: u64, pub ram_total: u64,
}

static LATEST: Mutex<Option<Sample>> = Mutex::new(None);
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// Letzte Messung; `None` in der ersten halben Sekunde
pub fn latest() -> Option<Sample> { LATEST.lock().unwrap().clone() }

/// Messung ein- oder ausschalten
pub fn set_active(on: bool) {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if ACTIVE.swap(on, Relaxed) != on && !on { *LATEST.lock().unwrap() = None; }
    if on && !STARTED.swap(true, Relaxed) { let _ = std::thread::Builder::new().name("sysstat".into()).spawn(run); }
}

fn run() {
    let e_cores = sysctl(c"hw.perflevel1.logicalcpu") as usize; let ram_total = sysctl(c"hw.memsize");
    let mut last: Option<(Instant, f64, Vec<[u32; 4]>)> = None;
    loop {
        if ACTIVE.load(Relaxed) {
            let now = (Instant::now(), cpu_seconds(), core_ticks());
            if let Some((t0, c0, k0)) = &last {
                let s = Sample {
                    cpu: ((now.1 - c0) / (now.0 - *t0).as_secs_f64()) as f32,
                    cores: now.2.iter().zip(k0).map(|(a, b)| busy(a, b)).collect(),
                    e_cores, gpu: gpu_percent(), ram: footprint(), ram_total,
                };
                if ACTIVE.load(Relaxed) { *LATEST.lock().unwrap() = Some(s); }
            }
            last = Some(now);
        } else { last = None; }
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// Anteil der nicht untätigen Zeit; Ticks in der Reihenfolge user, system, idle, nice
fn busy(a: &[u32; 4], b: &[u32; 4]) -> u8 {
    let d: [u64; 4] = std::array::from_fn(|i| a[i].wrapping_sub(b[i]) as u64);
    let sum: u64 = d.iter().sum();
    if sum == 0 { 0 } else { ((sum - d[2]) * 100 / sum) as u8 }
}

fn sysctl(name: &CStr) -> u64 {
    let (mut v, mut n) = (0u64, 8usize);
    unsafe { libc::sysctlbyname(name.as_ptr(), &mut v as *mut u64 as *mut c_void, &mut n, std::ptr::null_mut(), 0) };
    v   // kleinere Werte (32 Bit) stehen in den unteren Bytes
}

fn cpu_seconds() -> f64 {
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    let s = |t: libc::timeval| t.tv_sec as f64 + t.tv_usec as f64 * 1e-6;
    s(ru.ru_utime) + s(ru.ru_stime)
}

fn footprint() -> u64 {
    unsafe {
        let mut r: libc::rusage_info_v4 = std::mem::zeroed();
        if libc::proc_pid_rusage(libc::getpid(), libc::RUSAGE_INFO_V4, &mut r as *mut _ as *mut libc::rusage_info_t) == 0 { r.ri_phys_footprint } else { 0 }
    }
}

extern "C" {
    fn mach_host_self() -> u32;
    static mach_task_self_: u32;
    fn host_processor_info(host: u32, flavor: i32, count: *mut u32, info: *mut *mut i32, n: *mut u32) -> i32;
    fn vm_deallocate(task: u32, addr: usize, size: usize) -> i32;
}
fn core_ticks() -> Vec<[u32; 4]> {
    static HOST: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    unsafe {
        let host = *HOST.get_or_init(|| mach_host_self());
        let (mut count, mut n, mut info) = (0u32, 0u32, std::ptr::null_mut::<i32>());
        if host_processor_info(host, 2, &mut count, &mut info, &mut n) != 0 || info.is_null() { return vec![]; }   // 2 = PROCESSOR_CPU_LOAD_INFO
        let v = std::slice::from_raw_parts(info as *const u32, n as usize).chunks_exact(4).map(|c| [c[0], c[1], c[2], c[3]]).collect();
        vm_deallocate(mach_task_self_, info as usize, n as usize * 4);
        v
    }
}

#[link(name = "IOKit", kind = "framework")]
extern "C" {
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingService(port: u32, dict: *mut c_void) -> u32;
    fn IORegistryEntryCreateCFProperty(entry: u32, key: *const c_void, alloc: *const c_void, options: u32) -> *const c_void;
}
#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    fn CFStringCreateWithCString(alloc: *const c_void, s: *const c_char, enc: u32) -> *const c_void;
    fn CFDictionaryGetValue(d: *const c_void, k: *const c_void) -> *const c_void;
    fn CFNumberGetValue(n: *const c_void, ty: isize, out: *mut c_void) -> u8;
    fn CFRelease(p: *const c_void);
}
fn gpu_percent() -> Option<u8> {
    unsafe {
        static SERVICE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        let s = *SERVICE.get_or_init(|| IOServiceGetMatchingService(0, IOServiceMatching(c"IOAccelerator".as_ptr())));
        if s == 0 { return None; }
        let key = |k: &CStr| CFStringCreateWithCString(std::ptr::null(), k.as_ptr(), 0x0800_0100);   // UTF-8
        let (k1, k2) = (key(c"PerformanceStatistics"), key(c"Device Utilization %"));
        let d = IORegistryEntryCreateCFProperty(s, k1, std::ptr::null(), 0);
        let mut v = -1i64;
        if !d.is_null() { let n = CFDictionaryGetValue(d, k2); if !n.is_null() { CFNumberGetValue(n, 4, &mut v as *mut i64 as *mut c_void); } CFRelease(d); }   // 4 = SInt64
        CFRelease(k1); CFRelease(k2);
        (0..=100).contains(&v).then_some(v as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn busy_share_ignores_idle_and_wraps() {
        assert_eq!(busy(&[30, 10, 60, 0], &[0, 0, 0, 0]), 40);
        assert_eq!(busy(&[5, 0, 5, 0], &[u32::MAX - 4, 0, 5, 0]), 100);
        assert_eq!(busy(&[1, 2, 3, 4], &[1, 2, 3, 4]), 0);
    }
    #[test]
    fn system_values_are_plausible() {
        assert!(!core_ticks().is_empty()); assert!(footprint() > 1 << 20); assert!(sysctl(c"hw.memsize") > 1 << 30);
    }
}
