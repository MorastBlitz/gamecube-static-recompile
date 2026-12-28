//! Takt des Bildschirms (CVDisplayLink). Läuft er mit rund 60 Hz, richtet sich der VBlank des Spiels nach ihm;
//! sonst driften beide Uhren gegeneinander und das Fenster lässt immer wieder ein Bild aus.

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::Instant;

#[repr(C)] struct CVTimeStamp { version: u32, video_time_scale: i32, video_time: i64, host_time: u64, rate_scalar: f64, video_refresh_period: i64 }
type Callback = extern "C" fn(*mut c_void, *const CVTimeStamp, *const CVTimeStamp, u64, *mut u64, *mut c_void) -> i32;
#[link(name = "CoreVideo", kind = "framework")]
extern "C" {
    fn CVDisplayLinkCreateWithActiveCGDisplays(out: *mut *mut c_void) -> i32;
    fn CVDisplayLinkSetOutputCallback(link: *mut c_void, cb: Callback, user: *mut c_void) -> i32;
    fn CVDisplayLinkStart(link: *mut c_void) -> i32;
}

static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
/// Letzter Bildwechsel (ns seit T0) und geglättete Periode (ns); 0 = unbekannt
static LAST: AtomicU64 = AtomicU64::new(0);
static PERIOD: AtomicU64 = AtomicU64::new(0);

extern "C" fn tick(_: *mut c_void, _: *const CVTimeStamp, out: *const CVTimeStamp, _: u64, _: *mut u64, _: *mut c_void) -> i32 {
    // Aus der Bildschirmuhr, nicht aus dem Aufrufzeitpunkt: der schwankt
    let o = unsafe { &*out };
    if o.video_time_scale > 0 && o.video_refresh_period > 0 {
        let p = o.video_refresh_period as f64 / o.video_time_scale as f64 * 1e9 / if o.rate_scalar > 0.5 { o.rate_scalar } else { 1.0 };
        let old = PERIOD.load(Relaxed) as f64;
        PERIOD.store(if (old - p).abs() > p * 0.02 { p } else { old + (p - old) * 0.02 } as u64, Relaxed);
        LAST.store(T0.get().unwrap().elapsed().as_nanos() as u64, Relaxed);
    }
    0
}

/// Mitlesen starten (nur im Fensterbetrieb)
pub fn start() {
    T0.get_or_init(Instant::now);
    unsafe {
        let mut l = std::ptr::null_mut();
        if CVDisplayLinkCreateWithActiveCGDisplays(&mut l) == 0 { CVDisplayLinkSetOutputCallback(l, tick, std::ptr::null_mut()); CVDisplayLinkStart(l); }
    }
}

/// Periode in ns, wenn der Bildschirm gerade mit 59 bis 61 Hz läuft
pub fn period_60hz() -> Option<u64> {
    let p = PERIOD.load(Relaxed);
    let fresh = T0.get()?.elapsed().as_nanos() as u64 - LAST.load(Relaxed).min(T0.get()?.elapsed().as_nanos() as u64) < 500_000_000;
    (fresh && (16_393_000..=16_950_000).contains(&p)).then_some(p)
}
