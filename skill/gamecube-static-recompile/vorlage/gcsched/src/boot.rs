//! Startanimation: spielt vor dem Spiel ein Video ab, falls eines beiliegt. macOS (AVFoundation) dekodiert es, Bild und Ton laufen über dieselbe
//! Ausgabe wie das Spiel, also mit Bildfilter, Gehäuse und Lautstärke. Der Gast-Thread wartet so lange (`wait`).

use std::path::{Path, PathBuf};
use std::sync::{atomic::{AtomicBool, Ordering::Relaxed}, mpsc, Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Dekodiertes Bild, BGRA ohne Zeilenabstand
pub struct Frame { pub px: Vec<u8>, pub w: usize, pub h: usize }
pub enum Step { Same, Show(Frame), End }

/// Welches Video gespielt wird: in der App beigelegt oder `startup/*.mp4` im Datenordner
pub fn file() -> Option<&'static Path> {
    static F: OnceLock<Option<PathBuf>> = OnceLock::new();
    F.get_or_init(|| {
        let res = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join("../Resources/startup.mp4")));
        find(&res.into_iter().collect::<Vec<_>>(), Path::new("startup"))
    }).as_deref()
}
fn find(files: &[PathBuf], dir: &Path) -> Option<PathBuf> {
    if let Some(f) = files.iter().find(|f| f.is_file()) { return Some(f.clone()); }
    let mp4 = |p: &PathBuf| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")) && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'));
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(mp4).min()
}

// ---------------------------------------------------------------- Der Gast-Thread wartet, bis die Animation vorbei ist
static DONE: (Mutex<bool>, Condvar) = (Mutex::new(false), Condvar::new());
pub fn release() { *DONE.0.lock().unwrap() = true; DONE.1.notify_all(); }
pub fn wait() { let mut g = DONE.0.lock().unwrap(); while !*g { g = DONE.1.wait(g).unwrap(); } }

// ---------------------------------------------------------------- Abspielen
pub struct Movie { rx: mpsc::Receiver<(f64, Frame)>, next: Option<(f64, Frame)>, opened: Option<Instant>, t0: Option<Instant>, sound: Arc<OnceLock<Vec<(i16, i16)>>>, stop: Arc<AtomicBool> }

impl Movie {
    pub fn new(rx: mpsc::Receiver<(f64, Frame)>) -> Movie { Movie { rx, next: None, opened: None, t0: None, sound: Default::default(), stop: Default::default() } }
    pub fn open(p: &Path) -> Movie {
        let (tx, rx) = mpsc::sync_channel(8); let m = Movie::new(rx); let (p, sound) = (p.to_path_buf(), m.sound.clone());
        std::thread::Builder::new().name("boot-video".into()).spawn(move || {
            let _ = sound.set(decode_audio(&p));   // vor dem ersten Bild, damit beides zugleich beginnt
            decode_video(&p, &mut |t, f| tx.send((t, f)).is_ok());
        }).unwrap();
        m
    }
    /// Was jetzt zu zeigen ist. Die Zeit läuft ab dem ersten Bild, sobald auch das Fenster bereit ist.
    pub fn step(&mut self, now: Instant, ready: bool) -> Step {
        let opened = *self.opened.get_or_insert(now); let mut show = None;
        loop {
            if self.next.is_none() {
                match self.rx.try_recv() {
                    Ok(f) => self.next = Some(f),
                    Err(mpsc::TryRecvError::Empty) => { if self.t0.is_none() && now > opened + Duration::from_secs(3) { return Step::End; } break; }
                    Err(mpsc::TryRecvError::Disconnected) => { if show.is_none() { return Step::End; } break; }
                }
            }
            if !ready && self.t0.is_none() { break; }
            let first = self.next.as_ref().unwrap().0;
            let t0 = match self.t0 { Some(t) => t, None => { self.start_sound(); let t = now.checked_sub(Duration::from_secs_f64(first.max(0.0))).unwrap_or(now); self.t0 = Some(t); t } };
            if first > now.saturating_duration_since(t0).as_secs_f64() + 0.001 { break; }
            show = self.next.take().map(|f| f.1);
        }
        show.map_or(Step::Same, Step::Show)
    }
    fn start_sound(&self) {
        let (sound, stop) = (self.sound.clone(), self.stop.clone());
        if sound.get().is_some_and(|s| !s.is_empty()) { std::thread::Builder::new().name("boot-ton".into()).spawn(move || crate::audio::play(sound.get().unwrap(), &stop)).unwrap(); }
    }
}
impl Drop for Movie { fn drop(&mut self) { self.stop.store(true, Relaxed); } }

/// Mittleren Ausschnitt mit dem Seitenverhältnis `a` als RGBA; so wird im 4:3-Bild nichts gestaucht
pub fn cut(f: &Frame, a: f32) -> (Vec<u8>, u32, u32) {
    use rayon::prelude::*;
    let (w, h) = (((f.h as f32 * a).round() as usize).clamp(1, f.w), ((f.w as f32 / a).round() as usize).clamp(1, f.h));
    let (x, y) = ((f.w - w) / 2, (f.h - h) / 2); let mut out = vec![255u8; w * h * 4];
    out.par_chunks_exact_mut(w * 4).enumerate().for_each(|(i, line)| {
        let src = &f.px[((y + i) * f.w + x) * 4..][..w * 4];
        for (o, s) in line.chunks_exact_mut(4).zip(src.chunks_exact(4)) { o[..3].copy_from_slice(&[s[2], s[1], s[0]]); }
    });
    (out, w as u32, h as u32)
}

// ---------------------------------------------------------------- AVFoundation
use av::{decode_audio, decode_video};
#[allow(unexpected_cfgs)]   // Makros von objc 0.2
mod av {
    use super::Frame;
    use objc::{class, msg_send, rc::autoreleasepool, runtime::Object, sel, sel_impl};
    use std::{ffi::{c_void, CString}, os::unix::ffi::OsStrExt, path::Path};
    type Id = *mut Object;
    #[repr(C)] #[derive(Clone, Copy)] struct Time { value: i64, scale: i32, flags: u32, epoch: i64 }
    #[link(name = "AVFoundation", kind = "framework")]
    extern "C" {
        static AVMediaTypeVideo: Id; static AVMediaTypeAudio: Id;
        static AVFormatIDKey: Id; static AVSampleRateKey: Id; static AVNumberOfChannelsKey: Id; static AVLinearPCMBitDepthKey: Id;
        static AVLinearPCMIsFloatKey: Id; static AVLinearPCMIsBigEndianKey: Id; static AVLinearPCMIsNonInterleaved: Id;
    }
    #[link(name = "CoreMedia", kind = "framework")]
    extern "C" {
        fn CMSampleBufferGetPresentationTimeStamp(s: *mut c_void) -> Time;
        fn CMSampleBufferGetImageBuffer(s: *mut c_void) -> *mut c_void;
        fn CMSampleBufferGetDataBuffer(s: *mut c_void) -> *mut c_void;
        fn CMBlockBufferGetDataLength(b: *mut c_void) -> usize;
        fn CMBlockBufferCopyDataBytes(b: *mut c_void, off: usize, n: usize, to: *mut c_void) -> i32;
    }
    #[link(name = "CoreVideo", kind = "framework")]
    extern "C" {
        static kCVPixelBufferPixelFormatTypeKey: Id;
        fn CVPixelBufferLockBaseAddress(b: *mut c_void, f: u64) -> i32;
        fn CVPixelBufferUnlockBaseAddress(b: *mut c_void, f: u64) -> i32;
        fn CVPixelBufferGetBaseAddress(b: *mut c_void) -> *const u8;
        fn CVPixelBufferGetBytesPerRow(b: *mut c_void) -> usize;
        fn CVPixelBufferGetWidth(b: *mut c_void) -> usize;
        fn CVPixelBufferGetHeight(b: *mut c_void) -> usize;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" { fn CFRelease(p: *const c_void); }

    /// Erste Spur dieser Art lesen und jeden dekodierten Abschnitt an `f` geben, bis es `false` liefert
    unsafe fn read(p: &Path, kind: Id, opts: &[(Id, i32)], f: &mut dyn FnMut(*mut c_void) -> bool) {
        let Ok(path) = CString::new(p.as_os_str().as_bytes()) else { return };
        autoreleasepool(|| {
            let s: Id = msg_send![class!(NSString), stringWithUTF8String: path.as_ptr()];
            let url: Id = msg_send![class!(NSURL), fileURLWithPath: s];
            let asset: Id = msg_send![class!(AVURLAsset), URLAssetWithURL: url options: std::ptr::null_mut::<Object>()];
            let tracks: Id = msg_send![asset, tracksWithMediaType: kind];
            let track: Id = msg_send![tracks, firstObject]; if track.is_null() { return; }
            let set: Id = msg_send![class!(NSMutableDictionary), dictionary];
            for (k, v) in opts { let n: Id = msg_send![class!(NSNumber), numberWithInt: *v]; let _: () = msg_send![set, setObject: n forKey: *k]; }
            let reader: Id = msg_send![class!(AVAssetReader), assetReaderWithAsset: asset error: std::ptr::null_mut::<Id>()]; if reader.is_null() { return; }
            let out: Id = msg_send![class!(AVAssetReaderTrackOutput), assetReaderTrackOutputWithTrack: track outputSettings: set];
            let _: () = msg_send![reader, addOutput: out];
            let ok: i8 = msg_send![reader, startReading]; if ok == 0 { return; }
            loop {
                let more = autoreleasepool(|| {
                    let b: *mut c_void = msg_send![out, copyNextSampleBuffer]; if b.is_null() { return false; }
                    let go = f(b); CFRelease(b); go
                });
                if !more { let _: () = msg_send![reader, cancelReading]; break; }
            }
        });
    }

    /// Ganzer Ton als 32 kHz Stereo, die Rate der Tonausgabe des Spiels
    pub fn decode_audio(p: &Path) -> Vec<(i16, i16)> {
        let mut v = Vec::new();
        unsafe {
            let opts = [(AVFormatIDKey, i32::from_be_bytes(*b"lpcm")), (AVSampleRateKey, crate::audio::GAME_RATE as i32), (AVNumberOfChannelsKey, 2), (AVLinearPCMBitDepthKey, 16),
                (AVLinearPCMIsFloatKey, 0), (AVLinearPCMIsBigEndianKey, 0), (AVLinearPCMIsNonInterleaved, 0)];
            read(p, AVMediaTypeAudio, &opts, &mut |s| {
                let b = CMSampleBufferGetDataBuffer(s); if b.is_null() { return true; }
                let mut d = vec![0u8; CMBlockBufferGetDataLength(b)];
                if CMBlockBufferCopyDataBytes(b, 0, d.len(), d.as_mut_ptr() as *mut c_void) == 0 { v.extend(d.chunks_exact(4).map(|c| (i16::from_le_bytes([c[0], c[1]]), i16::from_le_bytes([c[2], c[3]])))); }
                true
            });
        }
        v
    }

    /// Bilder mit ihrem Zeitpunkt in Sekunden
    pub fn decode_video(p: &Path, out: &mut dyn FnMut(f64, Frame) -> bool) {
        unsafe {
            read(p, AVMediaTypeVideo, &[(kCVPixelBufferPixelFormatTypeKey, i32::from_be_bytes(*b"BGRA"))], &mut |s| {
                let b = CMSampleBufferGetImageBuffer(s); if b.is_null() { return true; }
                let t = CMSampleBufferGetPresentationTimeStamp(s);
                if CVPixelBufferLockBaseAddress(b, 1) != 0 { return true; }
                let (w, h, row, at) = (CVPixelBufferGetWidth(b), CVPixelBufferGetHeight(b), CVPixelBufferGetBytesPerRow(b), CVPixelBufferGetBaseAddress(b));
                let mut px = Vec::with_capacity(w * h * 4);
                for y in 0..h { px.extend_from_slice(std::slice::from_raw_parts(at.add(y * row), w * 4)); }
                CVPixelBufferUnlockBaseAddress(b, 1);
                out(t.value as f64 / t.scale.max(1) as f64, Frame { px, w, h })
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/boot.mp4") }
    fn movie(n: usize) -> (mpsc::SyncSender<(f64, Frame)>, Movie) {
        let (tx, rx) = mpsc::sync_channel(16); for i in 0..n { tx.send((i as f64 / 10.0, Frame { px: vec![i as u8; 4], w: 1, h: 1 })).unwrap(); }
        (tx, Movie::new(rx))
    }
    fn shown(s: Step) -> Option<u8> { match s { Step::Show(f) => Some(f.px[0]), _ => None } }

    #[test]
    fn macos_decodes_picture_and_sound() {
        let snd = decode_audio(&sample()); assert!((31000..34000).contains(&snd.len()), "{}", snd.len());
        let mid = &snd[8000..24000]; let cross = mid.windows(2).filter(|w| w[0].0 < 0 && w[1].0 >= 0).count(); assert!((215..=225).contains(&cross), "440 Hz erwartet: {cross}");
        let mut v = vec![]; decode_video(&sample(), &mut |t, f| { v.push((t, f)); true });
        assert_eq!(v.len(), 30); assert!(v.windows(2).all(|p| p[1].0 > p[0].0)); assert!((v[29].0 - v[0].0 - 29.0 / 30.0).abs() < 0.001);
        let f = &v[10].1; assert_eq!((f.w, f.h, f.px.len()), (64, 36, 64 * 36 * 4));
        let at = |x: usize| { let i = (18 * 64 + x) * 4; [f.px[i], f.px[i + 1], f.px[i + 2]] };
        let (l, r) = (at(8), at(56)); assert!(l[2] > 200 && l[0] < 60, "links rot (BGRA): {l:?}"); assert!(r[0] > 200 && r[2] < 60, "rechts blau: {r:?}");
    }
    #[test]
    fn unreadable_file_ends_at_once() {
        let p = std::env::temp_dir().join(format!("gcs_kaputt_{}.mp4", std::process::id())); std::fs::write(&p, b"kein Video").unwrap();
        let mut m = Movie::open(&p); let t = Instant::now();
        while !matches!(m.step(Instant::now(), true), Step::End) { assert!(t.elapsed() < Duration::from_secs(5)); std::thread::sleep(Duration::from_millis(2)); }
        let _ = std::fs::remove_file(p);
    }
    #[test]
    fn frames_follow_the_clock() {
        let (tx, mut m) = movie(5); let t = Instant::now(); let at = |ms: u64| t + Duration::from_millis(ms);
        assert_eq!(shown(m.step(t, false)), None);                        // Fenster noch nicht so weit: die Zeit steht
        assert_eq!(shown(m.step(at(1000), true)), Some(0));
        assert_eq!(shown(m.step(at(1050), true)), None);
        assert_eq!(shown(m.step(at(1110), true)), Some(1));
        assert_eq!(shown(m.step(at(1350), true)), Some(3));               // Verspätetes wird übersprungen
        drop(tx); assert_eq!(shown(m.step(at(1400), true)), Some(4));
        assert!(matches!(m.step(at(1450), true), Step::End));
    }
    #[test]
    fn stalled_decoder_does_not_block_the_game() {
        let (_tx, mut m) = movie(0); let t = Instant::now();
        assert!(matches!(m.step(t, true), Step::Same)); assert!(matches!(m.step(t + Duration::from_secs(4), true), Step::End));
    }
    #[test]
    fn picture_is_cut_to_the_screen_shape() {
        let f = Frame { px: (0..16 * 9).flat_map(|i| [(i % 16) as u8, (i / 16) as u8, 7, 0]).collect(), w: 16, h: 9 };
        let (px, w, h) = cut(&f, 4.0 / 3.0); assert_eq!((w, h, px.len()), (12, 9, 12 * 9 * 4)); assert_eq!(px[..4], [7, 0, 2, 255]);   // je 2 Spalten seitlich weg, RGBA
        let (_, w, h) = cut(&f, 16.0 / 9.0); assert_eq!((w, h), (16, 9));
        let (px, w, h) = cut(&f, 4.0); assert_eq!((w, h), (16, 4)); assert_eq!(px[..4], [7, 2, 0, 255]);
    }
    #[test]
    fn first_video_in_the_folder_is_used() {
        let d = std::env::temp_dir().join(format!("gcs_boot_{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(d.join("startup")).unwrap();
        assert_eq!(find(&[d.join("startup.mp4")], &d.join("startup")), None);
        for n in ["b.MP4", "a.mp4", "._a.mp4", "0.txt"] { std::fs::write(d.join("startup").join(n), b"").unwrap(); }
        assert_eq!(find(&[d.join("startup.mp4")], &d.join("startup")), Some(d.join("startup/a.mp4")));
        std::fs::write(d.join("startup.mp4"), b"").unwrap(); assert_eq!(find(&[d.join("startup.mp4")], &d.join("startup")), Some(d.join("startup.mp4")));
        let _ = std::fs::remove_dir_all(d);
    }
}
