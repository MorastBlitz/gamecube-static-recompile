//! Tonausgabe: Ringpuffer zwischen Gast (AI-DMA) und CoreAudio, dazu der Taktgeber der AI-DMA.
//!
//! Die AI-DMA wird nicht nach der Uhr, sondern nach dem Füllstand des Ringpuffers ausgelöst: Das Audiogerät gibt den Takt
//! vor, und nach einem Hänger des Spiels wird automatisch aufgeholt. Ohne Gerät (GC_HEADLESS/GC_NOAUDIO) leert eine Uhr den Puffer.

use std::ffi::c_void;
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::{Acquire, Relaxed, Release}};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub const GAME_RATE: u32 = 32000;           // Rate der Startanimation; das Spiel stellt seine danach selbst ein
const CAP: usize = 1 << 14;                 // Stereo-Samples (0,5 s)
const TARGET: usize = 1280;                 // Ziel-Füllstand: 40 ms
static RING: [AtomicU32; CAP] = [const { AtomicU32::new(0) }; CAP];
static HEAD: AtomicUsize = AtomicUsize::new(0);   // geschrieben
static TAIL: AtomicUsize = AtomicUsize::new(0);   // gelesen
static RATE: AtomicU32 = AtomicU32::new(0);       // 0 = DMA aus
static DEVICE: AtomicBool = AtomicBool::new(false);
static TICK_OPEN: AtomicBool = AtomicBool::new(false);
static CALLS: AtomicU64 = AtomicU64::new(0);       // Aufrufe durch das Gerät
static UNDERRUNS: AtomicU64 = AtomicU64::new(0);
pub static VOLUME: AtomicU32 = AtomicU32::new(100);   // Prozent

fn fill() -> usize { HEAD.load(Acquire).wrapping_sub(TAIL.load(Acquire)) }

/// Ein Stereo-Sample (Links, Rechts) entnehmen
fn pop() -> Option<(i16, i16)> {
    let t = TAIL.load(Relaxed);
    if HEAD.load(Acquire) == t { return None; }
    let v = RING[t % CAP].load(Relaxed); TAIL.store(t.wrapping_add(1), Release);
    Some(((v >> 16) as i16, v as i16))
}

/// Ein fertiger AI-DMA-Puffer (Big Endian, Rechts zuerst).
#[no_mangle]
pub unsafe extern "C" fn gcau_push(p: *const u8, bytes: usize) {
    TICK_OPEN.store(false, Release);
    let d = std::slice::from_raw_parts(p, bytes);
    let mut h = HEAD.load(Relaxed);
    for s in d.chunks_exact(4) {
        if fill() >= CAP - 1 { break; }
        RING[h % CAP].store((s[2] as u32) << 24 | (s[3] as u32) << 16 | (s[0] as u32) << 8 | s[1] as u32, Relaxed);
        h = h.wrapping_add(1); HEAD.store(h, Release);
    }
    // GC_WAVOUT=<Datei>: alles Ausgegebene als rohes s16le/Stereo mitschreiben
    static OUT: Mutex<Option<std::fs::File>> = Mutex::new(None);
    if crate::gx_flag("GC_WAVOUT") {
        let mut o = OUT.lock().unwrap();
        if o.is_none() { *o = std::env::var("GC_WAVOUT").ok().and_then(|f| std::fs::File::create(f).ok()); }
        if let Some(f) = o.as_mut() { let _ = f.write_all(&d.chunks_exact(4).flat_map(|s| [s[3], s[2], s[1], s[0]]).collect::<Vec<u8>>()); }
    }
}

/// AI-DMA ein- (Abtastrate, Bytes pro Puffer) oder ausschalten (Rate 0).
#[no_mangle]
pub extern "C" fn gcau_dma(rate: u32) {
    if RATE.swap(rate, Relaxed) == rate || rate == 0 { return; }
    eprintln!("[AI] DMA an, {rate} Hz");
    open(rate);
}

/// Tonausgabe beim ersten Mal öffnen und den Taktgeber starten, später nur die Rate anpassen
fn open(rate: u32) {
    static OPENED: AtomicU32 = AtomicU32::new(0); let before = OPENED.swap(rate, Relaxed);
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| {
        let quiet = ["GC_HEADLESS", "GC_NOAUDIO", "GC_TURBO"].iter().any(|v| std::env::var(v).is_ok());
        if !quiet { match unsafe { ca::start(rate) } { Ok(()) => DEVICE.store(true, Relaxed), Err(e) => eprintln!("[AI] keine Tonausgabe: {e}") } }
        std::thread::Builder::new().name("ai".into()).spawn(ticker).unwrap();
    });
    if before != 0 && before != rate && DEVICE.load(Relaxed) { if let Err(e) = unsafe { ca::set_rate(rate) } { eprintln!("[AI] Rate {rate} Hz nicht einstellbar: {e}"); } }
}

/// Fertigen Ton (32 kHz) vor dem Spiel ausgeben. Kehrt zurück, wenn alles im Puffer steht oder `stop` gesetzt ist; mehr als 0,1 s liegt nie darin.
pub fn play(s: &[(i16, i16)], stop: &AtomicBool) { open(GAME_RATE); feed(s, stop) }
fn feed(s: &[(i16, i16)], stop: &AtomicBool) {
    for &(a, b) in s {
        while fill() >= GAME_RATE as usize / 10 { if stop.load(Relaxed) { return; } std::thread::sleep(Duration::from_millis(2)); }
        let h = HEAD.load(Relaxed); RING[h % CAP].store((a as u16 as u32) << 16 | b as u16 as u32, Relaxed); HEAD.store(h.wrapping_add(1), Release);
    }
}

fn ticker() {
    let turbo = std::env::var("GC_TURBO").ok().and_then(|v| v.parse::<f64>().ok()).unwrap_or(1.0).max(1.0);
    let (mut last, mut owed) = (Instant::now(), 0.0f64);
    let mut opened = Instant::now();
    let mut alive = (0u64, Instant::now());   // Lebenszeichen des Geräts
    loop {
        let rate = RATE.load(Relaxed); let now = Instant::now(); let c = CALLS.load(Relaxed);
        if c != alive.0 { alive = (c, now); }
        // Uhr statt Gerät; auch wenn das Gerät nichts mehr abholt (abgezogen, Ruhezustand), sonst bliebe das Spiel stehen
        if DEVICE.load(Relaxed) && now.duration_since(alive.1) < Duration::from_millis(500) { owed = 0.0; } else {
            let f = if crate::TURBO_OFF.load(Relaxed) { 1.0 } else { turbo };
            owed += now.duration_since(last).as_secs_f64() * rate as f64 * f;
            while owed >= 1.0 { owed -= 1.0; if pop().is_none() { owed = 0.0; } }
        }
        last = now;
        // Erst wenn das Spiel den vorigen Puffer geliefert hat, den nächsten anfordern (sonst nach 20 ms erneut)
        if rate != 0 && fill() < TARGET && (!TICK_OPEN.load(Acquire) || opened.elapsed() > Duration::from_millis(20)) {
            TICK_OPEN.store(true, Release); opened = Instant::now();
            crate::gcs_post_event(9);
        }
        std::thread::sleep(Duration::from_micros(if rate == 0 { 2000 } else { 500 }));
    }
}

/// Unterläufe seit dem letzten Aufruf (Anzahl fehlender Samples)
pub fn take_underruns() -> u64 { UNDERRUNS.swap(0, Relaxed) }

/// Minimale Anbindung des Standard-Ausgabegeräts (folgt automatisch dem in macOS gewählten Gerät, rechnet die Rate um).
mod ca {
    use super::*;
    #[repr(C)] struct Desc { ty: u32, sub: u32, man: u32, flags: u32, mask: u32 }
    #[repr(C)] struct Asbd { rate: f64, id: u32, flags: u32, bpp: u32, fpp: u32, bpf: u32, ch: u32, bits: u32, res: u32 }
    #[repr(C)] struct Buf { ch: u32, size: u32, data: *mut c_void }
    #[repr(C)] struct BufList { n: u32, b: [Buf; 1] }
    type Cb = unsafe extern "C" fn(*mut c_void, *mut u32, *const c_void, u32, u32, *mut BufList) -> i32;
    #[repr(C)] struct CbStruct { f: Cb, ctx: *mut c_void }
    #[link(name = "AudioToolbox", kind = "framework")]
    extern "C" {
        fn AudioComponentFindNext(c: *mut c_void, d: *const Desc) -> *mut c_void;
        fn AudioComponentInstanceNew(c: *mut c_void, o: *mut *mut c_void) -> i32;
        fn AudioUnitSetProperty(u: *mut c_void, id: u32, scope: u32, el: u32, d: *const c_void, n: u32) -> i32;
        fn AudioUnitInitialize(u: *mut c_void) -> i32;
        fn AudioOutputUnitStart(u: *mut c_void) -> i32;
        fn AudioOutputUnitStop(u: *mut c_void) -> i32;
        fn AudioUnitUninitialize(u: *mut c_void) -> i32;
        #[cfg(test)] fn AudioUnitGetProperty(u: *mut c_void, id: u32, scope: u32, el: u32, d: *mut c_void, n: *mut u32) -> i32;
    }

    unsafe extern "C" fn render(_: *mut c_void, _: *mut u32, _: *const c_void, _: u32, n: u32, l: *mut BufList) -> i32 {
        CALLS.fetch_add(1, Relaxed);
        // Nur dieser Callback benutzt den Zustand: letzter Wert (für Unterläufe) und ob gerade vorgefüllt wird
        static LAST: [AtomicU32; 2] = [const { AtomicU32::new(0) }; 2];
        static WAIT: AtomicBool = AtomicBool::new(true);
        let out = std::slice::from_raw_parts_mut((*l).b[0].data as *mut f32, n as usize * 2);
        let k = VOLUME.load(Relaxed) as f32 / 100.0 / 32768.0;
        let mut v = [f32::from_bits(LAST[0].load(Relaxed)), f32::from_bits(LAST[1].load(Relaxed))];
        if WAIT.load(Relaxed) && fill() >= TARGET / 2 { WAIT.store(false, Relaxed); }
        for o in out.chunks_exact_mut(2) {
            match if WAIT.load(Relaxed) { None } else { pop() } {
                Some((a, b)) => v = [a as f32 * k, b as f32 * k],
                None => {   // Unterlauf: ausklingen lassen statt knacken, dann neu vorfüllen
                    if !WAIT.swap(true, Relaxed) && RATE.load(Relaxed) != 0 { UNDERRUNS.fetch_add(1, Relaxed); }
                    v = [v[0] * 0.99, v[1] * 0.99];
                }
            }
            o.copy_from_slice(&v);
        }
        LAST[0].store(v[0].to_bits(), Relaxed); LAST[1].store(v[1].to_bits(), Relaxed);
        0
    }

    pub unsafe fn start(rate: u32) -> Result<(), String> {
        let c = AudioComponentFindNext(std::ptr::null_mut(), &Desc { ty: cc(b"auou"), sub: cc(b"def "), man: cc(b"appl"), flags: 0, mask: 0 });
        if c.is_null() { return Err("kein Ausgabegerät".into()); }
        let mut u = std::ptr::null_mut();
        ck("InstanceNew", AudioComponentInstanceNew(c, &mut u))?;
        format(u, rate)?;
        let cb = CbStruct { f: render, ctx: std::ptr::null_mut() };
        ck("RenderCallback", AudioUnitSetProperty(u, 23, 1, 0, &cb as *const _ as *const c_void, std::mem::size_of::<CbStruct>() as u32))?;
        ck("Initialize", AudioUnitInitialize(u))?;
        ck("Start", AudioOutputUnitStart(u))?; UNIT.store(u, Relaxed); Ok(())
    }
    static UNIT: std::sync::atomic::AtomicPtr<c_void> = std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
    fn ck(what: &str, r: i32) -> Result<(), String> { if r == 0 { Ok(()) } else { Err(format!("{what}: {r}")) } }
    fn cc(s: &[u8; 4]) -> u32 { u32::from_be_bytes(*s) }
    unsafe fn format(u: *mut c_void, rate: u32) -> Result<(), String> {
        let f = Asbd { rate: rate as f64, id: cc(b"lpcm"), flags: 1 | 8, bpp: 8, fpp: 1, bpf: 8, ch: 2, bits: 32, res: 0 };   // f32, verschachtelt
        ck("StreamFormat", AudioUnitSetProperty(u, 8, 1, 0, &f as *const _ as *const c_void, std::mem::size_of::<Asbd>() as u32))
    }
    /// Neue Abtastrate; die Umrechnung auf das Gerät macht CoreAudio
    pub unsafe fn set_rate(rate: u32) -> Result<(), String> {
        let u = UNIT.load(Relaxed); ck("Stop", AudioOutputUnitStop(u))?; ck("Uninitialize", AudioUnitUninitialize(u))?;
        format(u, rate)?; ck("Initialize", AudioUnitInitialize(u))?; ck("Start", AudioOutputUnitStart(u))
    }
    #[cfg(test)]
    pub fn stop() { unsafe { AudioOutputUnitStop(UNIT.load(Relaxed)); } }
    #[cfg(test)]
    pub fn rate_now() -> f64 {
        let mut f = Asbd { rate: 0.0, id: 0, flags: 0, bpp: 0, fpp: 0, bpf: 0, ch: 0, bits: 0, res: 0 }; let mut n = std::mem::size_of::<Asbd>() as u32;
        unsafe { AudioUnitGetProperty(UNIT.load(Relaxed), 8, 1, 0, &mut f as *mut _ as *mut c_void, &mut n) }; f.rate
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    static RING_USE: Mutex<()> = Mutex::new(());   // beide Tests benutzen denselben Ringpuffer
    #[test]
    fn game_may_use_another_rate_than_the_boot_animation() {
        let _g = RING_USE.lock().unwrap(); open(GAME_RATE); if !DEVICE.load(Relaxed) { return; }   // Rechner ohne Tonausgabe
        assert_eq!(ca::rate_now(), 32000.0); open(48000); assert_eq!(ca::rate_now(), 48000.0); open(GAME_RATE); assert_eq!(ca::rate_now(), 32000.0);
        ca::stop();
    }
    #[test]
    fn played_sound_arrives_complete_and_stops_when_told() {
        let _g = RING_USE.lock().unwrap();
        let s: Vec<(i16, i16)> = (0..9000).map(|i| (i as i16, -(i as i16))).collect(); let stop = AtomicBool::new(false); let mut got = vec![];
        std::thread::scope(|t| {
            t.spawn(|| feed(&s, &stop)); let t0 = Instant::now();
            while got.len() < s.len() && t0.elapsed() < Duration::from_secs(3) { match pop() { Some(v) => got.push(v), None => std::thread::sleep(Duration::from_millis(1)) } }
        });
        assert!(got == s, "{} von {}", got.len(), s.len());
        std::thread::scope(|t| { t.spawn(|| feed(&s, &stop)); std::thread::sleep(Duration::from_millis(50)); stop.store(true, Relaxed); });
        let n = std::iter::from_fn(pop).count(); assert!(n > 0 && n <= 4000, "nach dem Überspringen höchstens 1/8 s Rest: {n}");
    }
}
