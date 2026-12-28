//! GX-Befehlsprozessor: zerlegt den FIFO-Strom der Write-Gather-Pipe (0xCC008000).
//!
//! Aufbau wie im echten Command Processor (CP):
//!   0x00 NOP | 0x08 CP-Reg | 0x10 XF-Reg | 0x20..0x38 indizierte XF-Ladung
//!   0x40 Display-List | 0x48 Vertex-Cache | 0x61 BP-Reg | 0x80..0xB8 Draw
//! Der Zustand (Vertexformat, BP/XF/CP-Register) wird hier verfolgt; gerendert wird später.

use std::sync::Mutex;

mod raster;
mod vertex;
mod draw;
pub mod capture;
pub mod gpu;
pub use raster::{Efb, EFB_H, EFB_W};

#[derive(Default)]
pub struct Stats {
    pub commands: u64,
    pub draws: u64,
    pub vertices: u64,
    pub bp_writes: u64,
    pub cp_writes: u64,
    pub xf_words: u64,
    pub display_lists: u64,
    pub unknown: u64,
    pub efb_copies: u64,
}

pub struct Gx {
    gpu: Option<Box<gpu::Gpu>>,
    tex_by_hash: gpu::HashMap<u64, std::sync::Arc<raster::Tex>>,
    pending: Vec<raster::TriJob>,
    buf: Vec<u8>,
    pub cp: [u32; 256],
    pub bp: [u32; 256],
    pub xf: Vec<u32>,
    pub irq_finish: bool,
    pub irq_token: bool,
    pub token: u16,
    pub stats: Stats,
    ram: *const u8,
    ram_len: usize,
    depth: u32,
    hist: std::collections::VecDeque<(u8, usize, u64)>,
    wring: std::collections::VecDeque<(u32, u64)>,
    pub efb: Efb,
    tex_cache: gpu::HashMap<(u32, u32, u32, u32, u64), std::sync::Arc<raster::Tex>>,
    setup_cache: Option<(u64, u64, std::sync::Arc<raster::TevSetup>)>,   // tev_h, tex_gen, Setup
    setup_map: gpu::HashMap<u64, Vec<raster::SetupEntry>>,
    tev_h: u64,      // Prüfsumme aller BP-Register, von denen ein TevSetup abhängt (inkrementell)
    tex_gen: u64,    // zählt Invalidierungen des Textur-Caches
    vtx_gen: u64,    // zählt Änderungen an Registern, von denen vertex::DrawCtx abhängt
    ctx: [Option<Box<vertex::DrawCtx>>; 8],
    kreg: [[f32; 4]; 4],
    tluts: gpu::HashMap<u32, Vec<u8>>,
    tex_last: gpu::HashMap<u32, (u64, u64, u64)>,   // Hash, Frame der letzten Aenderung, Frame der vorletzten
    dyn_tex: gpu::HashMap<u32, (usize, std::cell::Cell<u32>)>,   // Groesse, Exakt-Pruefungen in diesem Frame
    creg: [[f32; 4]; 4],
    cap: capture::Capture,
    frame_draws0: u64,
    inside: Vec<bool>,   // Arbeitspuffer von draw_gpu: Ecke hinter der Near-Plane?
}

unsafe impl Send for Gx {}

impl Gx {
    fn new() -> Self {
        Gx {
            gpu: if crate::gx_flag("GC_SOFT") { None } else { gpu::Gpu::new().map(Box::new) },
            tex_by_hash: gpu::HashMap::default(),
            pending: Vec::new(),
            buf: Vec::with_capacity(1 << 16),
            cp: [0; 256],
            bp: [0; 256],
            xf: vec![0; 0x1100],
            irq_finish: false,
            irq_token: false,
            token: 0,
            stats: Stats::default(),
            ram: std::ptr::null(),
            ram_len: 0,
            depth: 0,
            hist: std::collections::VecDeque::new(),
            wring: std::collections::VecDeque::new(),
            efb: Efb::new(),
            tex_cache: gpu::HashMap::default(),
            setup_cache: None,
            setup_map: gpu::HashMap::default(),
            tev_h: 0, tex_gen: 1, vtx_gen: 1,
            ctx: Default::default(),
            kreg: [[0.0; 4]; 4],
            creg: [[0.0; 4]; 4],
            tluts: gpu::HashMap::default(),
            tex_last: gpu::HashMap::default(),
            dyn_tex: gpu::HashMap::default(),
            frame_draws0: 0, cap: capture::Capture::default(), inside: Vec::new(),
        }
    }

    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
        let mut data = std::mem::take(&mut self.buf);
        let used = self.parse(&data);
        data.drain(..used);
        self.buf = data;
    }

    /// EFB -> Host-Fenster (stellvertretend für die Kopie ins XFB).
    fn present_efb(&mut self) { let t0 = prof_start(); self.present_efb_inner(); prof_add(6, t0); }
    fn present_efb_inner(&mut self) {
        if crate::gx_flag("GC_FPS") {
            use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
            static LASTC: AtomicU32 = AtomicU32::new(0); static N: AtomicU32 = AtomicU32::new(0); static T: Mutex<Option<std::time::Instant>> = Mutex::new(None);
            let n = N.fetch_add(1, Relaxed) + 1;
            let mut t = T.lock().unwrap(); let now = std::time::Instant::now();
            let t0 = t.get_or_insert(now);
            if now.duration_since(*t0).as_secs_f32() >= 5.0 { eprintln!("[FPS] {:.1}  Dreiecke/Frame {}  Pixel/Frame {} Span/Frame {} Eval/Frame {} Copies/Frame {}", n as f32 / now.duration_since(*t0).as_secs_f32(), raster::STAT_TRI.swap(0, Relaxed) / n.max(1) as u64, raster::STAT_PIX.swap(0, Relaxed) / n.max(1) as u64, raster::STAT_COV.swap(0, Relaxed) / n.max(1) as u64, raster::STAT_EVAL.swap(0, Relaxed) / n.max(1) as u64, (self.stats.efb_copies - LASTC.swap(self.stats.efb_copies as u32, Relaxed) as u64) / n.max(1) as u64); N.store(0, Relaxed); *t = Some(now); }
        }
        // Kopierbereich aus bp 0x49/0x4A; das Ergebnis wird (wie das VI) auf 640x480 gestreckt.
        let src = self.bp[0x49]; let sz = self.bp[0x4A];
        if self.gpu.is_some() {
            let (sx, sy) = ((src & 0x3FF), ((src >> 10) & 0x3FF));
            let sw = ((sz & 0x3FF) + 1).min(EFB_W as u32 - sx.min(EFB_W as u32 - 1));
            let mut sh = (((sz >> 10) & 0x3FF) + 1).min(EFB_H as u32 - sy.min(EFB_H as u32 - 1));
            // Gerendert wird oft in einen höheren Bereich (Scissor/Viewport 512 Zeilen) als kopiert (464):
            // der gesamte gerenderte Bereich wird auf das Anzeigebild abgebildet.
            if !crate::gx_flag("GC_NOSCSRC") {
                let (s0, s1) = (self.bp[0x20], self.bp[0x21]);
                let (bx, by) = (342u32, 342u32);
                let (sy0, sy1) = ((s0 & 0x7FF).saturating_sub(by), (s1 & 0x7FF).saturating_sub(by));
                let sch = sy1 + 1 - sy0.min(sy1 + 1);
                let (sx0, sx1) = (((s0 >> 12) & 0x7FF).saturating_sub(bx), ((s1 >> 12) & 0x7FF).saturating_sub(bx));
                if sy0 == 0 && sx0 == 0 && sx1 + 1 == sw && sch > sh && sch <= EFB_H as u32 { sh = sch; }
            }
            let out = self.gpu.as_mut().unwrap().present([sx, sy, sw, sh]);
            if let Ok(ev) = std::env::var("GC_SHOTEVERY") {
                static SN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                let n = SN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let every: u32 = ev.parse().unwrap_or(120);
                let start: u32 = std::env::var("GC_SHOTSTART").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
                let stop: u32 = std::env::var("GC_SHOTSTOP").ok().and_then(|v| v.parse().ok()).unwrap_or(u32::MAX);
                if n >= start && n < stop && (n - start) % every.max(1) == 0 {
                    let dir = std::env::var("GC_SHOTDIR").unwrap_or_else(|_| "/tmp/gcshots".into());
                    let _ = std::fs::create_dir_all(&dir);
                    let mut o = format!("P6\n{} {}\n255\n", out.w, out.h).into_bytes();
                    for px in &out.px { o.push((px >> 16) as u8); o.push((px >> 8) as u8); o.push(*px as u8); }
                    let _ = std::fs::write(format!("{}/f{:06}.ppm", dir, n), o);
                }
            }
            crate::GAME_FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed); crate::pace_tick(0);
            { static UNTIL: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
              let u = *UNTIL.get_or_init(|| std::env::var("GC_TURBO_UNTIL").ok().and_then(|v| v.parse().ok()).unwrap_or(u64::MAX));
              let n = self.stats.draws - self.frame_draws0; self.frame_draws0 = self.stats.draws;
              if n >= u && !crate::TURBO_OFF.swap(true, std::sync::atomic::Ordering::Relaxed) { eprintln!("[TURBO] aus"); }
              if crate::gx_flag("GC_FRAMELOG") { static T: Mutex<Option<std::time::Instant>> = Mutex::new(None); let now = std::time::Instant::now(); if let Some(t) = T.lock().unwrap().replace(now) { let h = out.px.iter().fold(0u32, |h, &p| (h.rotate_left(5) ^ p).wrapping_mul(0x9E37_79B9)); eprintln!("[FRAME] {} {:.2} {} {:08x} {:x}", crate::GAME_FRAMES.load(std::sync::atomic::Ordering::Relaxed), now.duration_since(t).as_secs_f64() * 1e3, n, h, crate::PAD.load(std::sync::atomic::Ordering::Relaxed) & 0xFFFF); } } }
            crate::push_frame(out);
            { self.drop_setups(); for v in self.dyn_tex.values() { v.1.set(0); } raster::DYN_BYTES.store(0, std::sync::atomic::Ordering::Relaxed); }
            return;
        }
        let (sx, sy) = ((src & 0x3FF) as usize, ((src >> 10) & 0x3FF) as usize);
        let (sw, sh) = ((((sz & 0x3FF) + 1) as usize).clamp(1, EFB_W - sx.min(EFB_W - 1)), (((sz >> 10) & 0x3FF) + 1) as usize);
        let sh = sh.clamp(1, EFB_H - sy.min(EFB_H - 1));
        let mut out = vec![0u32; 640 * 480];
        let q = |f: f32| (f.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        for y in 0..480usize {
            let fy = ((y as f32 + 0.5) * sh as f32 / 480.0 - 0.5).max(0.0);
            let y0 = (fy.floor() as usize).min(sh - 1); let y1 = (y0 + 1).min(sh - 1); let ty = fy - y0 as f32;
            for x in 0..640usize {
                let fx = ((x as f32 + 0.5) * sw as f32 / 640.0 - 0.5).max(0.0);
                let x0 = (fx.floor() as usize).min(sw - 1); let x1 = (x0 + 1).min(sw - 1); let tx = fx - x0 as f32;
                let px = |xx: usize, yy: usize| self.efb.color[(sy + yy) * EFB_W + sx + xx];
                let (a, b, c, d) = (px(x0, y0), px(x1, y0), px(x0, y1), px(x1, y1));
                let mut o = 0u32;
                for k in 0..3 {
                    let v = (a[k] * (1.0 - tx) + b[k] * tx) * (1.0 - ty) + (c[k] * (1.0 - tx) + d[k] * tx) * ty;
                    o |= q(v) << (16 - 8 * k as u32);
                }
                out[y * 640 + x] = o;
            }
        }
        crate::push_frame(gpu::Frame { tex: None, px: out, w: 640, h: 480 });
        self.drop_setups();
    }

    /// EFB -> Textur im Hauptspeicher (GXCopyTex). Formate: I4,I8,IA4,IA8,RGB565,RGB5A3,RGBA8.
    fn copy_to_texture(&mut self, cmd: u32) { let t0 = prof_start(); self.copy_to_texture_inner(cmd); prof_add(5, t0); }
    fn copy_to_texture_inner(&mut self, cmd: u32) {
        let fmt = ((cmd >> 4) & 7) | (((cmd >> 3) & 1) << 3);
        if self.ram.is_null() || fmt > 6 { return; }
        if self.gpu.is_some() {
            let src = self.bp[0x49]; let sz = self.bp[0x4A];
            let (sx, sy) = ((src & 0x3FF), ((src >> 10) & 0x3FF));
            let (sw, sh) = ((sz & 0x3FF) + 1, ((sz >> 10) & 0x3FF) + 1);
            let half = cmd & 0x200 != 0;
            let (w, h) = if half { (sw / 2, sh / 2) } else { (sw, sh) };
            if w == 0 || h == 0 { return; }
            let dst = (self.bp[0x4B] & 0xFF_FFFF) << 5;
            if crate::gx_flag("GC_COPYLOG") { eprintln!("[COPY] f={} {sx},{sy} {sw}x{sh} -> {w}x{h} fmt {fmt} @{dst:X}", crate::GAME_FRAMES.load(std::sync::atomic::Ordering::Relaxed)); }
            let sig = self.ram_sig(dst, (((w + 7) & !7) * ((h + 7) & !7) * 4) as usize);
            // Neue GPU-Textur: gecachte Setups könnten noch auf den RAM-Inhalt zeigen
            if self.gpu.as_mut().unwrap().copy_to_texture([sx, sy, sw, sh], (w, h), fmt, dst, sig) { self.drop_setups(); }
            self.tex_gen += 1;
            return;
        }
        let src = self.bp[0x49]; let sz = self.bp[0x4A];
        let (sx, sy) = ((src & 0x3FF) as usize, ((src >> 10) & 0x3FF) as usize);
        let (sw, sh) = (((sz & 0x3FF) + 1) as usize, (((sz >> 10) & 0x3FF) + 1) as usize);
        let half = cmd & 0x200 != 0;
        let (w, h) = if half { (sw / 2, sh / 2) } else { (sw, sh) };
        let dst = (self.bp[0x4B] & 0xFF_FFFF) << 5;
        let stride = ((self.bp[0x4D] & 0x3FF) as usize) << 5;
        if w == 0 || h == 0 { return; }
        let px = |x: usize, y: usize| -> [f32; 4] {
            let get = |xx: usize, yy: usize| { let (xx, yy) = ((sx + xx).min(EFB_W - 1), (sy + yy).min(EFB_H - 1)); self.efb.color[yy * EFB_W + xx] };
            if half {
                let (a, b, c, d) = (get(2 * x, 2 * y), get(2 * x + 1, 2 * y), get(2 * x, 2 * y + 1), get(2 * x + 1, 2 * y + 1));
                [(a[0] + b[0] + c[0] + d[0]) / 4.0, (a[1] + b[1] + c[1] + d[1]) / 4.0, (a[2] + b[2] + c[2] + d[2]) / 4.0, (a[3] + b[3] + c[3] + d[3]) / 4.0]
            } else { get(x, y) }
        };
        let q = |f: f32| (f.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        let inten = |c: [f32; 4]| -> u32 { ((66 * q(c[0]) + 129 * q(c[1]) + 25 * q(c[2])) / 256 + 16).min(255) };
        let (tw, th, tb): (usize, usize, usize) = match fmt { 0 => (8, 8, 32), 1 | 2 => (8, 4, 32), 3 | 4 | 5 => (4, 4, 32), _ => (4, 4, 64) };
        let off = (dst & 0x01FF_FFFF) as usize;
        let total = ((h + th - 1) / th) * stride.max(((w + tw - 1) / tw) * tb);
        if off + total > self.ram_len { return; }
        let ramw = self.ram as *mut u8;
        let wr = |o: usize, v: u8| unsafe { *ramw.add(off + o) = v };
        for ty in 0..(h + th - 1) / th {
            for tx in 0..(w + tw - 1) / tw {
                let base = ty * stride.max(((w + tw - 1) / tw) * tb) + tx * tb;
                for y in 0..th { for x in 0..tw {
                    let (gx, gy) = (tx * tw + x, ty * th + y);
                    let c = if gx < w && gy < h { px(gx, gy) } else { [0.0; 4] };
                    match fmt {
                        0 => { let i = (inten(c) >> 4) as u8; let o = base + y * 4 + x / 2; let old = unsafe { *ramw.add(off + o) }; wr(o, if x & 1 == 0 { (old & 0x0F) | (i << 4) } else { (old & 0xF0) | i }); }
                        1 => wr(base + y * 8 + x, inten(c) as u8),
                        2 => wr(base + y * 8 + x, (((q(c[3]) >> 4) << 4) | (inten(c) >> 4)) as u8),
                        3 => { let o = base + (y * 4 + x) * 2; wr(o, q(c[3]) as u8); wr(o + 1, inten(c) as u8); }
                        4 => { let v = ((q(c[0]) >> 3) << 11) | ((q(c[1]) >> 2) << 5) | (q(c[2]) >> 3); let o = base + (y * 4 + x) * 2; wr(o, (v >> 8) as u8); wr(o + 1, v as u8); }
                        5 => { let a = q(c[3]);
                            let v = if a >= 0xE0 { 0x8000 | ((q(c[0]) >> 3) << 10) | ((q(c[1]) >> 3) << 5) | (q(c[2]) >> 3) }
                                    else { ((a >> 5) << 12) | ((q(c[0]) >> 4) << 8) | ((q(c[1]) >> 4) << 4) | (q(c[2]) >> 4) };
                            let o = base + (y * 4 + x) * 2; wr(o, (v >> 8) as u8); wr(o + 1, v as u8); }
                        _ => { let i = y * 4 + x; wr(base + i * 2, q(c[3]) as u8); wr(base + i * 2 + 1, q(c[0]) as u8); wr(base + 32 + i * 2, q(c[1]) as u8); wr(base + 32 + i * 2 + 1, q(c[2]) as u8); }
                    }
                } }
            }
        }
        self.drop_setups();
    }

    fn drop_setups(&mut self) { self.tex_cache.clear(); self.setup_cache = None; self.setup_map.clear(); self.tex_gen += 1; }

    /// BP-Register schreiben und die Setup-Prüfsumme nachführen.
    #[inline]
    fn set_bp(&mut self, reg: usize, v: u32) {
        let old = std::mem::replace(&mut self.bp[reg], v);
        match reg {
            0x00 => self.tev_h ^= mix(0, old >> 10 & 15) ^ mix(0, v >> 10 & 15),
            0x28..=0x3F | 0x80..=0xDF | 0xEE..=0xF3 | 0xF6..=0xFD if old != v => self.tev_h ^= mix(reg as u32, old) ^ mix(reg as u32, v),
            0x66 => self.tex_gen += 1,
            _ => {}
        }
    }

    /// TEV-Farbregister (k = false) bzw. Konstante (k = true) setzen
    fn set_tev_color(&mut self, k: bool, i: usize, c: [f32; 4]) {
        let r = if k { &mut self.kreg[i] } else { &mut self.creg[i] };
        let id = |n: usize| 0x100 + (k as u32) * 16 + (i * 4 + n) as u32;
        for n in 0..4 { self.tev_h ^= mix(id(n), r[n].to_bits()) ^ mix(id(n), c[n].to_bits()); }
        *r = c;
    }

    #[inline]
    fn set_cp(&mut self, reg: usize, v: u32) {
        if self.cp[reg] != v { self.cp[reg] = v; if reg >= 0x50 { self.vtx_gen += 1; } }   // 0x30/0x40 (Matrix-Indizes) liest jeder Draw direkt
    }

    #[inline]
    fn set_xf(&mut self, addr: usize, v: u32) {
        if let Some(r) = self.xf.get_mut(addr) { if *r != v { *r = v; if addr >= 0x600 { self.vtx_gen += 1; } } }   // darunter: Matrizen
    }

    fn ram_slice(&self, addr: u32, len: usize) -> Option<&[u8]> {
        let off = (addr & 0x01FF_FFFF) as usize;
        if self.ram.is_null() || off + len > self.ram_len {
            return None;
        }
        Some(unsafe { std::slice::from_raw_parts(self.ram.add(off), len) })
    }

    /// Größe eines Vertex in Byte für Vertex-Attributtabelle `vat`.
    fn vertex_size(&self, vat: usize) -> usize {
        let lo = self.cp[0x50];
        let hi = self.cp[0x60];
        let a = self.cp[0x70 + vat];
        let b = self.cp[0x80 + vat];
        let c = self.cp[0x90 + vat];
        let mut n = 0usize;

        if lo & 1 != 0 { n += 1; } // Position-Matrix-Index
        for i in 0..8 {
            if lo & (2 << i) != 0 { n += 1; } // Textur-Matrix-Indizes
        }
        let idx = |mode: u32| -> Option<usize> {
            match mode { 2 => Some(1), 3 => Some(2), _ => None }
        };
        let fsz = |f: u32| -> usize {
            match f { 0 | 1 => 1, 2 | 3 => 2, _ => 4 }
        };

        // Position
        let pos = (lo >> 9) & 3;
        if pos != 0 {
            n += match idx(pos) {
                Some(s) => s,
                None => {
                    let cnt = if a & 1 != 0 { 3 } else { 2 };
                    cnt * fsz((a >> 1) & 7)
                }
            };
        }
        // Normale
        let nrm = (lo >> 11) & 3;
        if nrm != 0 {
            let nbt = (a >> 9) & 1 != 0;
            let comps = if nbt { 9 } else { 3 };
            n += match idx(nrm) {
                Some(s) => if nbt && (a >> 31) & 1 != 0 { 3 * s } else { s },
                None => comps * match (a >> 10) & 7 { 1 => 1, 3 => 2, _ => 4 },
            };
        }
        // Farben
        for (shift, cnt_bit, fmt_shift) in [(13u32, 13u32, 14u32), (15, 17, 18)] {
            let m = (lo >> shift) & 3;
            if m != 0 {
                n += match idx(m) {
                    Some(s) => s,
                    None => {
                        let rgba = (a >> cnt_bit) & 1 != 0;
                        let _ = rgba;
                        match (a >> fmt_shift) & 7 { 0 | 3 => 2, 1 | 4 => 3, _ => 4 }
                    }
                };
            }
        }
        // Texturkoordinaten 0..7
        for t in 0..8u32 {
            let m = (hi >> (2 * t)) & 3;
            if m == 0 { continue; }
            n += match idx(m) {
                Some(s) => s,
                None => {
                    let (cnt, fmt) = match t {
                        0 => ((a >> 21) & 1, (a >> 22) & 7),
                        1 => (b & 1, (b >> 1) & 7),
                        2 => ((b >> 9) & 1, (b >> 10) & 7),
                        3 => ((b >> 18) & 1, (b >> 19) & 7),
                        4 => ((b >> 27) & 1, (b >> 28) & 7),
                        5 => ((c >> 5) & 1, (c >> 6) & 7),
                        6 => ((c >> 14) & 1, (c >> 15) & 7),
                        _ => ((c >> 23) & 1, (c >> 24) & 7),
                    };
                    (cnt as usize + 1) * fsz(fmt)
                }
            };
        }
        n
    }

    /// Verarbeitet vollständige Befehle in `d`; liefert die Anzahl verbrauchter Bytes.
    fn parse(&mut self, d: &[u8]) -> usize {
        let mut p = 0usize;
        while p < d.len() {
            let op = d[p];
            let need = match op {
                0x00 | 0x48 => 1,
                0x08 => 6,
                0x10 => {
                    if d.len() - p < 5 { return p; }
                    let h = u32::from_be_bytes([d[p + 1], d[p + 2], d[p + 3], d[p + 4]]);
                    5 + 4 * (((h >> 16) & 0xF) as usize + 1)
                }
                0x20 | 0x28 | 0x30 | 0x38 | 0x61 => 5,
                0x40 => 9,
                0x80..=0xBF => {
                    if d.len() - p < 3 { return p; }
                    let cnt = u16::from_be_bytes([d[p + 1], d[p + 2]]) as usize;
                    3 + cnt * self.vertex_size((op & 7) as usize)
                }
                _ => 1,
            };
            if d.len() - p < need { return p; }
            let c = &d[p..p + need];
            if self.depth == 0 && self.cap.active { self.cap.stream.extend_from_slice(c); }
            self.stats.commands += 1;
            self.hist.push_back((op, need, if op == 0x61 || op == 0x08 { u32::from_be_bytes([d[p + need - 4], d[p + need - 3], d[p + need - 2], d[p + need - 1]]) as u64 } else { 0 }));
            if self.hist.len() > 24 { self.hist.pop_front(); }
            match op {
                0x00 | 0x48 => {}
                0x08 => {
                    let v = u32::from_be_bytes([c[2], c[3], c[4], c[5]]);
                    self.set_cp(c[1] as usize, v);
                    self.stats.cp_writes += 1;
                }
                0x10 => {
                    let h = u32::from_be_bytes([c[1], c[2], c[3], c[4]]);
                    let addr = (h & 0xFFFF) as usize;
                    let len = ((h >> 16) & 0xF) as usize + 1;
                    if crate::gx_flag("GC_XFLOG") && addr <= 0x101F && addr + len > 0x101A { eprintln!("[XF] viewport write addr={:04X} len={} {:?}", addr, len, (0..len).map(|i| f32::from_bits(u32::from_be_bytes([c[5+4*i], c[6+4*i], c[7+4*i], c[8+4*i]]))).collect::<Vec<_>>()); }
                    for i in 0..len {
                        let o = 5 + 4 * i;
                        let v = u32::from_be_bytes([c[o], c[o + 1], c[o + 2], c[o + 3]]);
                        self.set_xf(addr + i, v);
                    }
                    self.stats.xf_words += len as u64;
                }
                0x20 | 0x28 | 0x30 | 0x38 => {
                    // Indizierter XF-Load: Array A..D (CP 0xAC..0xAF, Stride 0xBC..0xBF)
                    let n = ((op >> 3) & 3) as usize;
                    let v = u32::from_be_bytes([c[1], c[2], c[3], c[4]]);
                    let (idx, len, addr) = ((v >> 16) as usize, ((v >> 12) & 0xF) as usize + 1, (v & 0xFFF) as usize);
                    let base = self.cp[0xAC + n] & 0x03FF_FFFF; let stride = self.cp[0xBC + n] & 0xFF;
                    let a = base.wrapping_add((idx as u32).wrapping_mul(stride));
                    for i in 0..len {
                        if let Some(b) = self.ram_slice(a.wrapping_add(4 * i as u32), 4) {
                            let w = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
                            self.set_xf(addr + i, w);
                        }
                    }
                    self.stats.xf_words += len as u64;
                }
                0x40 => {
                    let addr = u32::from_be_bytes([c[1], c[2], c[3], c[4]]);
                    let size = u32::from_be_bytes([c[5], c[6], c[7], c[8]]) as usize;
                    self.stats.display_lists += 1;
                    if crate::gx_flag("GC_DLLOG") { eprintln!("[DL] addr={:08X} size={} depth={} ok={}", addr, size, self.depth, self.ram_slice(addr, size).is_some()); }
                    if size == 0 && crate::gx_flag("GC_DLLOG") { static ZN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0); if ZN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 12 { eprintln!("[DL0] addr={:08X} bytes={:02X?}", addr, self.ram_slice(addr, 48)); } }
                    if self.depth >= 4 { eprintln!("[DL] zu tief verschachtelt addr={:08X}", addr); }
                    if self.depth < 4 {
                        if let Some(s) = self.ram_slice(addr, size).map(|s| s.to_vec()) {
                            self.depth += 1;
                            self.parse(&s);
                            self.depth -= 1;
                        }
                    }
                }
                0x61 => {
                    let v = u32::from_be_bytes([c[1], c[2], c[3], c[4]]);
                    let reg = (v >> 24) as usize;
                    self.set_bp(reg, v & 0x00FF_FFFF);
                    self.stats.bp_writes += 1;
                    if reg == 0x65 {   // LOADTLUT1: Palette aus dem RAM in den TMEM-Ersatz
                        let src = self.bp[0x64] << 5; let off = v & 0x3FF; let cnt = ((v >> 10) & 0x3FF) as usize * 16 * 2;
                        let data = self.ram_slice(src, cnt.max(32)).map(|s| s.to_vec());
                        if let Some(d) = data { self.tluts.insert(off, d); }
                        self.drop_setups();
                    }
                    if (0xE0..=0xE7).contains(&reg) && reg & 1 == 1 {
                        let i = (reg - 0xE0) / 2;
                        let (ra, bg) = (self.bp[reg - 1], self.bp[reg]);
                        let sx = |v: u32| { let x = (v & 0x7FF) as i32; (if x & 0x400 != 0 { x - 0x800 } else { x }) as f32 / 255.0 };
                        let c = [sx(ra), sx(bg >> 12), sx(bg), sx(ra >> 12)];
                        self.set_tev_color((bg >> 23) & 1 != 0, i, c);
                    }
                    match reg {
                        0x45 => { if v & 0xFF == 0x02 { self.irq_finish = true; } }
                        0x47 => { self.token = (v & 0xFFFF) as u16; }
                        0x48 => { self.token = (v & 0xFFFF) as u16; self.irq_token = true; }
                        0x52 => {
                            self.flush_raster();
                            self.stats.efb_copies += 1;
                            let cmd = v & 0x00FF_FFFF;
                            if cmd & 0x4000 != 0 { if crate::gx_flag("GC_PRESLOG") { eprintln!("[PRES] src={:06X} size={:06X} dst={:06X} stride={:06X} scale={:06X} cmd={:06X} vp={:?}", self.bp[0x49], self.bp[0x4A], self.bp[0x4B], self.bp[0x4D], self.bp[0x4E], cmd, (0..6).map(|i| f32::from_bits(self.xf[0x101A+i])).collect::<Vec<_>>()); } self.present_efb(); if capture::enabled() { self.capture_frame_end(); } } else { self.copy_to_texture(cmd); }
                            if cmd & 0x800 != 0 {
                                let ar = self.bp[0x4F]; let gb = self.bp[0x50];
                                let c = [((ar & 0xFF) as f32) / 255.0, (((gb >> 8) & 0xFF) as f32) / 255.0, ((gb & 0xFF) as f32) / 255.0, (((ar >> 8) & 0xFF) as f32) / 255.0];
                                let z = (self.bp[0x51] & 0xFF_FFFF) as f32 / 16777215.0;
                                if let Some(gp) = self.gpu.as_mut() { gp.clear(c, z); } else { self.efb.clear(c, z); }
                            }
                        }
                        _ => {}
                    }
                }
                0x80..=0xBF => {
                    let cnt = u16::from_be_bytes([c[1], c[2]]) as u64;
                    self.stats.draws += 1;
                    self.stats.vertices += cnt;
                    self.draw_prim(op, cnt as usize, &c[3..]);
                }
                _ => { self.stats.unknown += 1; if self.stats.unknown <= 8 { { eprintln!("[GX] unbekannter Opcode {:#04x} (cmd #{}, draws={})", op, self.stats.commands, self.stats.draws); if self.stats.unknown == 1 { { let w: Vec<String> = self.wring.iter().map(|(a, b)| format!("{}:{:x}", a, b)).collect(); eprintln!("[GX]   writes: {}", w.join(" ")); } for h in &self.hist { eprintln!("[GX]   hist op={:#04x} len={} val={:#010x}", h.0, h.1, h.2); } } } } }
            }
            p += need;
        }
        p
    }
}

/// Profil-Zaehler (ns): 0 busy(parse) 1 idle 2 draw_prim 3 setup_cached 4 gpu_submit 5 copy_to_texture 6 present 7 tev_setup
pub static PROF: [std::sync::atomic::AtomicU64; 8] = [const { std::sync::atomic::AtomicU64::new(0) }; 8];
pub static PROF_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Zeitnahme nur bei eingeschaltetem Profil (pro Draw wäre sie sonst selbst ein messbarer Posten)
#[inline] pub fn prof_start() -> Option<std::time::Instant> { if PROF_ON.load(std::sync::atomic::Ordering::Relaxed) { Some(std::time::Instant::now()) } else { None } }
#[inline] pub fn prof_add(i: usize, t: Option<std::time::Instant>) { if let Some(t) = t { PROF[i].fetch_add(t.elapsed().as_nanos() as u64, std::sync::atomic::Ordering::Relaxed); } }

/// Beitrag eines Registers zur XOR-Prüfsumme
#[inline] fn mix(id: u32, v: u32) -> u64 {
    let x = ((id as u64 + 1) << 32 | v as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    (x ^ (x >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9)
}

static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static GX: Mutex<Option<Gx>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Gx) -> R) -> R {
    let mut g = GX.lock().unwrap();
    f(g.get_or_insert_with(Gx::new))
}

/// Host-Zeiger auf den Gast-RAM (Big-Endian, ab 0x80000000), für Display-Listen/Vertex-Arrays.
#[no_mangle]
pub extern "C" fn gcgx_set_ram(ptr: *const u8, len: usize) {
    with(|g| { g.ram = ptr; g.ram_len = len; });
}

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::{Relaxed, SeqCst}};
use std::sync::{Condvar, OnceLock};

/// Warteschlange zwischen Gast-Thread (schreibt) und GX-Worker (parst/zeichnet).
struct Queue { buf: Mutex<Vec<u8>>, cv_work: Condvar, cv_space: Condvar }
static QUEUE: Queue = Queue { buf: Mutex::new(Vec::new()), cv_work: Condvar::new(), cv_space: Condvar::new() };
static TOKEN: AtomicU32 = AtomicU32::new(0);
static BUSY: AtomicBool = AtomicBool::new(false);
const QUEUE_MAX: usize = 1 << 20;

fn threaded() -> bool { static T: OnceLock<bool> = OnceLock::new(); *T.get_or_init(|| std::env::var("GC_GXSYNC").is_err()) }

fn worker() {
    if crate::gx_flag("GC_GPUSTAT") { PROF_ON.store(true, Relaxed); }
    let mut local: Vec<u8> = Vec::with_capacity(1 << 16);
    loop {
        {
            let mut q = QUEUE.buf.lock().unwrap();
            let tw = prof_start();
            while q.is_empty() {
                BUSY.store(false, SeqCst);
                let (g, _) = QUEUE.cv_work.wait_timeout(q, std::time::Duration::from_millis(2)).unwrap();
                q = g;
            }
            prof_add(1, tw);
            BUSY.store(true, SeqCst);
            std::mem::swap(&mut *q, &mut local);
            QUEUE.cv_space.notify_all();
        }
        let tb = prof_start();
        with(|g| {
            g.push(&local);
            if g.irq_finish { g.irq_finish = false; crate::gcs_post_event(4); }
            if g.irq_token { g.irq_token = false; crate::gcs_post_event(5); }
            TOKEN.store(g.token as u32, SeqCst);
        });
        prof_add(0, tb);
        local.clear();
        if crate::gx_flag("GC_GPUSTAT") { static LP: Mutex<Option<std::time::Instant>> = Mutex::new(None); let mut l = LP.lock().unwrap(); let now = std::time::Instant::now(); let t0 = l.get_or_insert(now); if now.duration_since(*t0).as_secs_f32() >= 2.0 { let n: Vec<f64> = PROF.iter().map(|a| a.swap(0, Relaxed) as f64 / 2e7).collect(); eprintln!("[PROF] % der Zeit: busy {:.0} idle {:.0} | draw_prim {:.0} (setup_cached {:.0} tev_setup {:.0} gpu_submit {:.0}) copy_to_tex {:.0} present {:.0}", n[0], n[1], n[2], n[3], n[7], n[4], n[5], n[6]); *l = Some(now); } }
    }
}

/// Schreibt `size` (1,2,4,8) Byte Big-Endian in die FIFO.
#[no_mangle]
pub extern "C" fn gcgx_write(val: u64, size: u32) {
    WRITES.fetch_add(size as u64, Relaxed);
    let b = val.to_be_bytes();
    let s = &b[8 - size.min(8) as usize..];
    if !threaded() {
        with(|g| { g.push(s); g.wring.clear(); });
        return;
    }
    static START: std::sync::Once = std::sync::Once::new();
    START.call_once(|| { std::thread::Builder::new().name("gx".into()).stack_size(64 << 20).spawn(worker).unwrap(); });
    let mut q = QUEUE.buf.lock().unwrap();
    while q.len() > QUEUE_MAX { q = QUEUE.cv_space.wait(q).unwrap(); }
    let was_empty = q.is_empty();
    q.extend_from_slice(s);
    if was_empty || q.len() > 4096 { QUEUE.cv_work.notify_one(); }
}

/// Anstehende Interrupts: Bit0 = PE_FINISH, Bit1 = PE_TOKEN. Löscht sie.
#[no_mangle]
pub extern "C" fn gcgx_take_irqs() -> u32 {
    if !threaded() {
        return with(|g| { let r = g.irq_finish as u32 | ((g.irq_token as u32) << 1); g.irq_finish = false; g.irq_token = false; r });
    }
    0   // im Thread-Modus meldet der GX-Worker die Interrupts selbst
}

#[no_mangle]
pub extern "C" fn gcgx_token() -> u32 { if threaded() { TOKEN.load(SeqCst) } else { with(|g| g.token as u32) } }

#[no_mangle]
pub extern "C" fn gcgx_print_stats() {
    with(|g| {
        let s = &g.stats;
        eprintln!("[GX] FIFO-Bytes gesamt: {}", WRITES.load(std::sync::atomic::Ordering::Relaxed));
        if !g.buf.is_empty() {
            let op = g.buf[0];
            let cnt = if g.buf.len() >= 3 { u16::from_be_bytes([g.buf[1], g.buf[2]]) as usize } else { 0 };
            let vs = if (0x80..=0xBF).contains(&op) { g.vertex_size((op & 7) as usize) } else { 0 };
            eprintln!("[GX] wartet: {} Byte im Puffer, Opcode {:#04x}, count={}, vtxsize={}, vcd={:#x}/{:#x}, vat0={:#x} {:#x} {:#x}",
                g.buf.len(), op, cnt, vs, g.cp[0x50], g.cp[0x60], g.cp[0x70], g.cp[0x80], g.cp[0x90]);
        }
        eprintln!("[GX] dynamische Texturen: {} {:?}", g.dyn_tex.len(), g.dyn_tex.iter().take(12).map(|(a, n)| format!("{:X}:{}", a, n.0)).collect::<Vec<_>>());
        eprintln!(
            "[GX] cmds={} draws={} verts={} bp={} cp={} xf_words={} dl={} efb_copies={} unknown={}",
            s.commands, s.draws, s.vertices, s.bp_writes, s.cp_writes, s.xf_words, s.display_lists, s.efb_copies, s.unknown
        );
    });
}
