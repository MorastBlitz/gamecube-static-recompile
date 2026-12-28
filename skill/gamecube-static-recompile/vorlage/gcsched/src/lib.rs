//! gcsched: Baton-Scheduler für Gast-Threads.
//!
//! Jeder GameCube-Thread (identifiziert über die Gast-Adresse seines OSThread/OSContext)
//! läuft auf einem eigenen Host-Thread. Genau ein Thread besitzt das "Baton" und führt
//! Gast-Code aus; alle anderen warten. Umschalten geschieht nur explizit (gcs_switch_to).
//! Zusätzlich: Ereigniswarteschlange (z. B. VBlank) mit 60-Hz-Ticker für Idle/Interrupts.

pub mod ax;
pub mod audio;
mod boot;
pub mod canvas;
mod card;
pub mod discs;
pub mod present;
pub mod save;
pub mod spiel;
pub mod sysstat;
mod gcpad;
pub mod gx;
pub mod ui;
pub mod vsync;

use std::cell::Cell;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

struct State {
    baton: u32,
    known: HashSet<u32>,
}

static STATE: Mutex<Option<State>> = Mutex::new(None);
static CV: Condvar = Condvar::new();

static EV_MASK: AtomicU32 = AtomicU32::new(0);
static EV_LOCK: Mutex<()> = Mutex::new(());
static EV_CV: Condvar = Condvar::new();
static VBLANKS: AtomicU64 = AtomicU64::new(0);

thread_local! {
    static MY_ID: Cell<u32> = const { Cell::new(0) };
}

static IRQ_FLAG: AtomicU64 = AtomicU64::new(0);

/// Der Aufrufer übergibt die Adresse eines u32, das bei jedem Ereignis auf 1 gesetzt wird.
#[no_mangle]
pub extern "C" fn gcs_bind_irq_flag(p: *mut u32) {
    IRQ_FLAG.store(p as u64, Ordering::SeqCst);
}

pub type SpawnCb = extern "C" fn(u32);

/// Registriert den aufrufenden Host-Thread als Gast-Thread `id` und gibt ihm das Baton.
#[no_mangle]
pub extern "C" fn gcs_init(id: u32) {
    MY_ID.with(|c| c.set(id));
    let mut g = STATE.lock().unwrap();
    match g.as_mut() {
        Some(st) => {
            st.known.insert(id);
        }
        None => {
            let mut known = HashSet::new();
            known.insert(id);
            *g = Some(State { baton: id, known });
        }
    }
}

#[no_mangle]
pub extern "C" fn gcs_current() -> u32 {
    MY_ID.with(|c| c.get())
}

fn handoff(next: u32, cb: SpawnCb) {
    let mut g = STATE.lock().unwrap();
    let st = g.as_mut().expect("gcs_init fehlt");
    if st.known.insert(next) {
        std::thread::Builder::new()
            .name(format!("guest-{next:08x}"))
            .stack_size(128 << 20)
            .spawn(move || {
                MY_ID.with(|c| c.set(next));
                {
                    let mut g = STATE.lock().unwrap();
                    while g.as_ref().unwrap().baton != next {
                        g = CV.wait(g).unwrap();
                    }
                }
                cb(next);
                // Thread-Funktion zurückgekehrt (nach OSExitThread): austragen.
                let mut g = STATE.lock().unwrap();
                g.as_mut().unwrap().known.remove(&next);
            })
            .expect("Thread-Start fehlgeschlagen");
    }
    st.baton = next;
    CV.notify_all();
}

/// Gibt das Baton an `next` ab und blockiert, bis der aufrufende Thread es zurückerhält.
#[no_mangle]
pub extern "C" fn gcs_switch_to(next: u32, cb: SpawnCb) {
    let me = gcs_current();
    if me == next {
        return;
    }
    handoff(next, cb);
    let mut g = STATE.lock().unwrap();
    while g.as_ref().unwrap().baton != me {
        g = CV.wait(g).unwrap();
    }
}

/// Wie gcs_switch_to, aber ohne Rückkehr-Warten: der Thread endet (Aufrufer entrollt den Stack).
#[no_mangle]
pub extern "C" fn gcs_handoff_exit(next: u32, cb: SpawnCb) {
    handoff(next, cb);
}

// ---- Ereignisse --------------------------------------------------------------------------

pub const EV_VBLANK: u32 = 1;

#[no_mangle]
pub extern "C" fn gcs_post_event(kind: u32) {
    EV_MASK.fetch_or(1 << kind, Ordering::SeqCst);
    let p = IRQ_FLAG.load(Ordering::SeqCst) as *mut u32;
    if !p.is_null() {
        unsafe { std::ptr::write_volatile(p, 1) };
    }
    let _g = EV_LOCK.lock().unwrap();
    EV_CV.notify_all();
}

/// Bitmaske anstehender Ereignisse (löscht sie).
#[no_mangle]
pub extern "C" fn gcs_take_events() -> u32 {
    EV_MASK.swap(0, Ordering::SeqCst)
}

#[no_mangle]
pub extern "C" fn gcs_has_events() -> u32 {
    EV_MASK.load(Ordering::Relaxed)
}

/// Wartet bis ein Ereignis ansteht oder `timeout_us` verstrichen sind.
#[no_mangle]
pub extern "C" fn gcs_wait_event(timeout_us: u64) {
    let g = EV_LOCK.lock().unwrap();
    if EV_MASK.load(Ordering::SeqCst) != 0 {
        return;
    }
    let _ = EV_CV.wait_timeout(g, Duration::from_micros(timeout_us)).unwrap();
}

/// Startet den VBlank-Ticker (hz Ereignisse pro Sekunde).
#[no_mangle]
pub extern "C" fn gcs_start_vblank(hz: u32) {
    std::thread::Builder::new()
        .name("vblank".into())
        .spawn(move || {
            // GC_TURBO=n: n-facher Takt, um in Testläufen schneller zu einer Szene zu kommen
            let turbo: u64 = std::env::var("GC_TURBO").ok().and_then(|v| v.parse().ok()).unwrap_or(1).max(1);
            let hz = hz.max(1) as u64;
            let mut period = Duration::from_micros(1_000_000 / (hz * turbo));
            let mut next = std::time::Instant::now() + period;
            loop {
                let now = std::time::Instant::now();
                if next > now + Duration::from_micros(1500) {
                    std::thread::sleep(next - now - Duration::from_micros(1500));
                }
                while std::time::Instant::now() < next { std::hint::spin_loop(); }
                if turbo > 1 && TURBO_OFF.load(Ordering::Relaxed) { period = Duration::from_micros(1_000_000 / hz); }
                if turbo == 1 { if let Some(p) = vsync::period_60hz() { period = Duration::from_nanos(p); } }
                next = (next + period).max(std::time::Instant::now() - period);
                VBLANKS.fetch_add(1, Ordering::Relaxed);
                gcs_post_event(EV_VBLANK);
            }
        })
        .unwrap();
}

/// Zeitbasis des Gasts in Ticks zu 40,5 MHz (81 Ticks je 2000 ns). Mit GC_TURBO läuft sie entsprechend schneller.
#[no_mangle]
pub extern "C" fn gcs_timebase() -> u64 {
    use std::sync::OnceLock;
    static T0: OnceLock<(std::time::Instant, u64)> = OnceLock::new();
    static OFF: OnceLock<u64> = OnceLock::new();   // Zeitpunkt, zu dem der Turbo endete
    let (t0, turbo) = T0.get_or_init(|| (std::time::Instant::now(), std::env::var("GC_TURBO").ok().and_then(|v| v.parse().ok()).unwrap_or(1).max(1)));
    let mut ns = t0.elapsed().as_nanos() as u64;
    if *turbo > 1 {
        ns = if TURBO_OFF.load(Ordering::Relaxed) { let off = *OFF.get_or_init(|| ns); off * turbo + ns.saturating_sub(off) } else { ns * turbo };
    }
    (ns + 1_000_000_000) * 81 / 2000
}

#[no_mangle]
pub extern "C" fn gcs_vblank_count() -> u64 {
    VBLANKS.load(Ordering::Relaxed)
}

/// Beim Beenden sofort aufhören: exit() würde sonst die C++-Daten (Funktionstabelle, Speicher) freigeben, während der Gast-Thread noch darauf
/// rechnet, und das Programm stürzte dabei ab. Als zuletzt angemeldete exit-Funktion läuft diese vor allen Destruktoren, auch bei Cmd+Q.
extern "C" fn stop_now() { unsafe { libc::fflush(std::ptr::null_mut()); libc::_exit(0) } }

/// Führt `f` auf einem Thread mit großem Stack aus und wartet darauf (Gast-Hauptthread).
#[no_mangle]
pub extern "C" fn gcs_run_main(f: extern "C" fn()) {
    unsafe { libc::atexit(stop_now) };
    let h = std::thread::Builder::new()
        .name("guest-main".into())
        .stack_size(256 << 20)
        .spawn(move || { if std::env::var("GC_HEADLESS").is_err() { boot::wait(); } f() })
        .unwrap();
    // Hauptthread = Fenster (macOS verlangt das). Ohne Fenster (GC_HEADLESS) einfach warten.
    if std::env::var("GC_HEADLESS").is_ok() {
        let res: Option<u32> = std::env::var("GC_SCALE").ok().and_then(|v| v.parse().ok());   // mit GC_TURBO_FRAME erst nach dem Zeitraffer
        // Skript-Eingaben (GC_SCRIPT/GC_AUTOA) laufen hier in Echtzeit (60 Schritte/s); das Intro wird immer übersprungen.
        let t0 = std::time::Instant::now();
        let tend: Option<u64> = std::env::var("GC_TURBO_FRAME").ok().and_then(|v| v.parse().ok());   // Turbo ab diesem Bild beenden
        let by_frame = std::env::var("GC_SCRIPT_BYFRAME").is_ok();   // Skript zählt Bilder statt Zeit (wiederholbar, auch mit Turbo)
        while !h.is_finished() {
            let gf = GAME_FRAMES.load(Ordering::Relaxed);
            if tend.is_some_and(|e| gf >= e) && !TURBO_OFF.swap(true, Ordering::Relaxed) { eprintln!("[TURBO] aus"); }
            if let Some(r) = res { if tend.is_none_or(|e| gf >= e) { RES.store(r, Ordering::Relaxed); } }
            let step = if by_frame { gf } else { (t0.elapsed().as_secs_f64() * 60.0) as u64 };
            PAD.store(ui::script_pad(step) ^ 0x0000_8080_8080_0000, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(2));
        }
        return;
    }
    ui::window_loop(&|| h.is_finished());
    std::process::exit(0);
}

pub(crate) static PAD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0x0000_0000_8080_8080_0000);
#[no_mangle]
pub extern "C" fn gcpad_state() -> u64 { PAD.load(std::sync::atomic::Ordering::Relaxed) }

/// Beendet GC_TURBO, sobald ein Frame mit mindestens GC_TURBO_UNTIL Draws gezeichnet wurde.
pub(crate) static TURBO_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) static GAME_FRAMES: AtomicU64 = AtomicU64::new(0);
/// Fertige Bilder für das Fenster. Zwei Plätze gleichen Schwankungen aus; bei Rückstand fällt das älteste weg.
static FRAMES: std::sync::Mutex<std::collections::VecDeque<gx::gpu::Frame>> = std::sync::Mutex::new(std::collections::VecDeque::new());
pub(crate) static DROPPED: AtomicU32 = AtomicU32::new(0);
pub(crate) fn push_frame(f: gx::gpu::Frame) {
    let mut q = FRAMES.lock().unwrap();
    if q.len() >= 2 { q.pop_front(); DROPPED.fetch_add(1, Ordering::Relaxed); }
    q.push_back(f);
}
pub(crate) fn pop_frame() -> Option<gx::gpu::Frame> { FRAMES.lock().unwrap().pop_front() }
pub(crate) fn newest_frame() -> Option<gx::gpu::Frame> { FRAMES.lock().unwrap().back().cloned() }
/// Gewünschte interne Auflösung (1..4 mal 640x480); der Renderer übernimmt sie nach dem laufenden Frame.
pub static RES: AtomicU32 = AtomicU32::new(1);
/// Das Fenster übernimmt die Bilder direkt als GPU-Textur.
pub(crate) static WINDOWED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Diagnose-Schalter aus der Umgebung (einmal eingelesen, danach billig abfragbar).
pub fn gx_flag(name: &str) -> bool {
    use std::sync::OnceLock;
    static SET: OnceLock<std::collections::HashSet<String, gx::gpu::FxBuild>> = OnceLock::new();
    let s = SET.get_or_init(|| std::env::vars().map(|(k, _)| k).filter(|k| k.starts_with("GC_")).collect());
    !s.is_empty() && s.contains(name)
}

/// Diagnose: Abstands-Histogramm (ms) fuer GC_PACELOG. kind 0 = Spiel-Frame, 1 = Fenster-Update.
pub(crate) fn pace_tick(kind: usize) {
    if !gx_flag("GC_PACELOG") { return; }
    use std::sync::Mutex;
    static ST: Mutex<[(Option<std::time::Instant>, [u32; 12], std::time::Instant); 2]> = Mutex::new([(None, [0; 12], unsafe { std::mem::zeroed() }); 2]);
    let mut g = ST.lock().unwrap();
    let now = std::time::Instant::now();
    if let Some(t) = g[kind].0 { let ms = now.duration_since(t).as_secs_f32() * 1000.0; let b = ((ms / 4.0) as usize).min(11); g[kind].1[b] += 1; }
    g[kind].0 = Some(now);
    let tot: u32 = g[kind].1.iter().sum();
    if tot >= 300 { eprintln!("[PACE{}] Abstand in 4-ms-Klassen (0-4,4-8,..,44+): {:?} verworfen {} Bildschirm {:?}", kind, g[kind].1, DROPPED.load(Ordering::Relaxed), vsync::period_60hz()); g[kind].1 = [0; 12]; }
}
