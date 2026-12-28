//! Mitschnitt einzelner GX-Frames (FIFO-Strom + Zustand + RAM) und Abspielen ohne Spiel.
//!
//! `GC_FIFOCAP=<Ordner>` schneidet ab Frame `GC_FIFOSTART` (2400) alle `GC_FIFOEVERY` (150) Frames einen Frame mit,
//! höchstens `GC_FIFOMAX` (24), nur wenn der Vorframe mindestens `GC_FIFOMIN` Draws hatte. Das RAM wird am Frame-Ende gesichert, damit im Frame gebaute Display-Listen enthalten sind.
//! `examples/gxbench.rs` spielt die Dateien ab: reproduzierbare Zeitmessung und Bildvergleich.

use super::Gx;
use std::io::{Read, Write};

#[derive(Default)]
pub struct Capture { pub active: bool, pub stream: Vec<u8>, state: Vec<u8>, taken: u32, frames: u64, draws0: u64, last: u64 }

const MAGIC: u32 = 0x4758_4331;

pub fn enabled() -> bool { crate::gx_flag("GC_FIFOCAP") }

fn env(name: &str, d: u64) -> u64 { std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(d) }

fn put(o: &mut Vec<u8>, v: u32) { o.extend_from_slice(&v.to_le_bytes()); }
fn get(d: &[u8], p: &mut usize) -> u32 { let v = u32::from_le_bytes(d[*p..*p + 4].try_into().unwrap()); *p += 4; v }

impl Gx {
    fn save_state(&self) -> Vec<u8> {
        let mut o = Vec::new();
        put(&mut o, MAGIC);
        for v in self.cp.iter().chain(self.bp.iter()) { put(&mut o, *v); }
        put(&mut o, self.xf.len() as u32);
        for v in &self.xf { put(&mut o, *v); }
        for r in self.creg.iter().chain(self.kreg.iter()) { for c in r { put(&mut o, c.to_bits()); } }
        put(&mut o, self.tluts.len() as u32);
        for (k, v) in &self.tluts { put(&mut o, *k); put(&mut o, v.len() as u32); o.extend_from_slice(v); }
        o
    }

    fn load_state(&mut self, d: &[u8], p: &mut usize) {
        assert_eq!(get(d, p), MAGIC, "keine Mitschnitt-Datei");
        for i in 0..256 { let v = get(d, p); self.set_cp(i, v); }
        for i in 0..256 { let v = get(d, p); self.set_bp(i, v); }
        let n = get(d, p) as usize;
        for i in 0..n { let v = get(d, p); self.set_xf(i, v); }
        for k in [false, true] { for i in 0..4 { let c = std::array::from_fn(|_| f32::from_bits(get(d, p))); self.set_tev_color(k, i, c); } }
        self.tluts.clear();
        for _ in 0..get(d, p) { let k = get(d, p); let l = get(d, p) as usize; self.tluts.insert(k, d[*p..*p + l].to_vec()); *p += l; }
    }

    /// Nach jeder Präsentation: laufenden Mitschnitt schreiben bzw. den nächsten beginnen.
    pub(super) fn capture_frame_end(&mut self) {
        self.cap.frames += 1;
        let f = self.cap.frames;
        let last = self.stats.draws - self.cap.last; self.cap.last = self.stats.draws;
        if self.cap.active {
            self.cap.active = false;
            let dir = std::env::var("GC_FIFOCAP").unwrap_or_default();
            let _ = std::fs::create_dir_all(&dir);
            let draws = self.stats.draws - self.cap.draws0;
            let path = format!("{}/f{:06}_d{}.gxf", dir, f, draws);
            let mut o = std::mem::take(&mut self.cap.state);
            put(&mut o, self.cap.stream.len() as u32); o.extend_from_slice(&self.cap.stream);
            put(&mut o, self.ram_len as u32);
            let ram = unsafe { std::slice::from_raw_parts(self.ram, self.ram_len) };
            let r = std::fs::File::create(&path).and_then(|mut fh| { fh.write_all(&o)?; fh.write_all(ram) });
            eprintln!("[CAP] {} draws={} {:?}", path, draws, r.err());
            self.cap.stream.clear(); self.cap.taken += 1;
        } else if f >= env("GC_FIFOSTART", 2400) && f % env("GC_FIFOEVERY", 150).max(1) == 0 && (self.cap.taken as u64) < env("GC_FIFOMAX", 24) && last >= env("GC_FIFOMIN", 0) {
            self.cap.state = self.save_state(); self.cap.stream.clear(); self.cap.draws0 = self.stats.draws; self.cap.active = true;
        }
    }
}

/// Ein geladener Mitschnitt mit eigenem Renderer.
pub struct Replay { gx: Gx, file: Vec<u8>, stream: std::ops::Range<usize>, _ram: Vec<u8> }

impl Replay {
    pub fn open(path: &str) -> std::io::Result<Replay> {
        let mut file = Vec::new(); std::fs::File::open(path)?.read_to_end(&mut file)?;
        let mut gx = Gx::new(); let mut p = 0;
        gx.load_state(&file, &mut p);
        let n = get(&file, &mut p) as usize; let stream = p..p + n; p += n;
        let rl = get(&file, &mut p) as usize; let ram = file[p..p + rl].to_vec();
        gx.ram = ram.as_ptr(); gx.ram_len = ram.len();
        file.truncate(stream.end);
        Ok(Replay { gx, file, stream, _ram: ram })
    }

    /// Spielt den Frame einmal ab. Das angezeigte Bild ist das des vorigen Durchlaufs (doppelter Auslesepuffer).
    pub fn run(&mut self) {
        let mut p = 0; let file = std::mem::take(&mut self.file);
        self.gx.load_state(&file, &mut p);
        self.gx.push(&file[self.stream.clone()]);
        self.file = file;
    }

    pub fn wait_gpu(&self) { if let Some(g) = &self.gx.gpu { g.wait_idle(); } }

    /// Pixel (0x00RRGGBB), Breite und Höhe
    pub fn image(&self) -> (Vec<u32>, u32, u32) { let f = crate::newest_frame().unwrap(); (f.px, f.w, f.h) }
}
