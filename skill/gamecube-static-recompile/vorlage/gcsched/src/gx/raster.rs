//! Software-Rasterizer (erste Stufe): Vertex-Dekodierung, XF-Transformation, Dreiecksfüllung mit
//! Vertexfarbe/Z-Test/Blending in einen 640x528-EFB. Texturen/TEV/Beleuchtung folgen später.

use super::Gx;
use super::vertex::PV;
use std::sync::Arc;

pub const EFB_W: usize = 640;
pub const EFB_H: usize = 528;

pub struct Efb {
    pub color: Vec<[f32; 4]>,
    pub depth: Vec<f32>,
}

impl Efb {
    pub fn new() -> Self {
        Efb { color: vec![[0.0, 0.0, 0.0, 1.0]; EFB_W * EFB_H], depth: vec![1.0; EFB_W * EFB_H] }
    }
    pub fn clear(&mut self, c: [f32; 4], z: f32) {
        for p in self.color.iter_mut() { *p = c; }
        for d in self.depth.iter_mut() { *d = z; }
    }
}

#[derive(Clone, Copy, Default)]
struct Vtx { x: f32, y: f32, z: f32, w: f32, c: [f32; 4], tc: [[f32; 2]; 8], z24: f32 }

pub static DYN_BYTES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

impl Gx {
    fn ram_u8(&self, addr: u32, n: usize) -> Vec<u8> {
        let off = (addr & 0x01FF_FFFF) as usize;
        if self.ram.is_null() || off + n > self.ram_len { return vec![0; n]; }
        unsafe { std::slice::from_raw_parts(self.ram.add(off), n).to_vec() }
    }

    /// Prüfsumme einiger Stichproben des RAMs (erkennt Überschreiben einer per GPU kopierten Textur).
    pub(super) fn ram_sig(&self, addr: u32, len: usize) -> u64 {
        if let Some((n, c)) = self.dyn_tex.get(&addr) {
            // Exakt pruefen, solange das Frame-Budget (Bytes) reicht: Textoverlay ja, riesige Videotexturen/Vegetation nicht
            let used = DYN_BYTES.load(std::sync::atomic::Ordering::Relaxed);
            if *n <= 160_000 && used < 3_000_000 { DYN_BYTES.fetch_add(*n as u64, std::sync::atomic::Ordering::Relaxed); c.set(c.get() + 1); return self.ram_slice(addr, *n).map(|d| hash_bytes(d)).unwrap_or(0); }
        }
        let mut h = 0x9E37_79B9_7F4A_7C15u64;
        for off in [0usize, 512, 4096, 16384, 65536] {
            if off + 32 > len.max(32) { break; }
            if let Some(d) = self.ram_slice(addr.wrapping_add(off as u32), 32) { h = (h ^ hash_bytes(d)).wrapping_mul(0x1000_0000_01b3).rotate_left(11); }
        }
        h
    }

    /// Ein bereits beschnittenes Dreieck für den Software-Rasterizer.
    pub(super) fn soft_tri(&mut self, t: &[&PV; 3], vp: &[f32; 6], cull: u32, su: &Arc<TevSetup>) {
        let (bx, by) = self.scissor_origin();
        let [a, b, c] = t.map(|v| {
            let w = if v.clip[3].abs() < 1e-8 { 1e-8 } else { v.clip[3] };
            let (nx, ny, nz) = (v.clip[0] / w, v.clip[1] / w, v.clip[2] / w);
            Vtx { x: vp[0] * nx + (vp[3] - bx), y: vp[1] * ny + (vp[4] - by), z: nz, w: v.clip[3], c: v.c, tc: v.tc, z24: (vp[5] + vp[2] * nz).clamp(0.0, 16777215.0) }
        });
        self.fill(a, b, c, self.bp[0x40], cull, self.bp[0x41], su);
    }

    fn fill(&mut self, v0: Vtx, v1: Vtx, v2: Vtx, zmode: u32, cull: u32, blend: u32, su: &Arc<TevSetup>) {
        if v0.w <= 0.0 && v1.w <= 0.0 && v2.w <= 0.0 && self.xf.get(0x1026).copied().unwrap_or(0) == 0 { return; }
        let area = (v1.x - v0.x) * (v2.y - v0.y) - (v2.x - v0.x) * (v1.y - v0.y);
        if area == 0.0 { return; }
        // GX: Vorderseite = gegen den Uhrzeigersinn (im Bildschirmraum mit y nach unten: area < 0)
        let front = area < 0.0;
        match cull { 1 if front => return, 2 if !front => return, 3 => return, _ => {} }
        // Scissor-Rechteck (bp 0x20 = links/oben, 0x21 = rechts/unten, jeweils +342)
        let (s0, s1) = (self.bp[0x20], self.bp[0x21]);
        let (bx, by) = self.scissor_origin();
        let (sx0, sy0) = (((s0 >> 12) & 0x7FF) as f32 - bx, (s0 & 0x7FF) as f32 - by);
        let (sx1, sy1) = (((s1 >> 12) & 0x7FF) as f32 - bx, (s1 & 0x7FF) as f32 - by);
        let (lx, hx, ly, hy) = if sx1 >= sx0 && sy1 >= sy0 && sx1 < 4096.0 { (sx0.max(0.0), sx1.min(EFB_W as f32 - 1.0), sy0.max(0.0), sy1.min(EFB_H as f32 - 1.0)) } else { (0.0, EFB_W as f32 - 1.0, 0.0, EFB_H as f32 - 1.0) };
        let minx = v0.x.min(v1.x).min(v2.x).floor().max(lx) as i32;
        let maxx = v0.x.max(v1.x).max(v2.x).ceil().min(hx) as i32;
        let miny = v0.y.min(v1.y).min(v2.y).floor().max(ly) as i32;
        let maxy = v0.y.max(v1.y).max(v2.y).ceil().min(hy) as i32;
        if maxx < minx || maxy < miny { return; }
        STAT_TRI.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.pending.push(TriJob { v: [v0, v1, v2], zmode, blend, su: su.clone(), area, minx, maxx, miny, maxy });
        if self.pending.len() >= 30000 { self.flush_raster(); }
    }

    /// Verarbeitet die gesammelten Dreiecke bandweise parallel (Reihenfolge pro Pixel bleibt erhalten).
    pub(super) fn flush_raster(&mut self) {
        if self.pending.is_empty() { return; }
        let jobs = std::mem::take(&mut self.pending);
        const BAND: usize = 8;
        let nb = (EFB_H + BAND - 1) / BAND;
        let mut lists: Vec<Vec<u32>> = vec![Vec::new(); nb];
        for (n, j) in jobs.iter().enumerate() {
            for b in (j.miny.max(0) as usize / BAND)..=((j.maxy.max(0) as usize / BAND).min(nb - 1)) { lists[b].push(n as u32); }
        }
        let cptr = SP(self.efb.color.as_mut_ptr()); let dptr = SP(self.efb.depth.as_mut_ptr());
        use rayon::prelude::*;
        lists.par_iter().enumerate().for_each(|(b, l)| {
            let (y0, y1) = ((b * BAND) as i32, ((b + 1) * BAND - 1) as i32);
            for &n in l { raster_job(&jobs[n as usize], y0, y1, &cptr, &dptr); }
        });
    }
}

struct SP<T>(*mut T); unsafe impl<T> Send for SP<T> {} unsafe impl<T> Sync for SP<T> {}
impl<T> SP<T> { fn get(&self) -> *mut T { self.0 } }

pub(super) struct TriJob { v: [Vtx; 3], zmode: u32, blend: u32, su: Arc<TevSetup>, area: f32, minx: i32, maxx: i32, miny: i32, maxy: i32 }

fn raster_job(j: &TriJob, ylo: i32, yhi: i32, cptr: &SP<[f32; 4]>, dptr: &SP<f32>) {
    let (v0, v1, v2) = (j.v[0], j.v[1], j.v[2]);
    let (zmode, blend, area, minx, maxx) = (j.zmode, j.blend, j.area, j.minx, j.maxx);
    let su: &TevSetup = &j.su;
        let zen = zmode & 1 != 0; let zfunc = (zmode >> 1) & 7; let zupd = (zmode >> 4) & 1 != 0;
        let blend_en = blend & 1 != 0;
        let (sf, df) = ((blend >> 8) & 7, (blend >> 5) & 7);
        let inv_area = 1.0 / area;
        let (iw0, iw1, iw2) = (1.0 / v0.w.max(1e-8), 1.0 / v1.w.max(1e-8), 1.0 / v2.w.max(1e-8));
        let ntc = su.max_coord() + 1;
        let row = |y: i32| {
            // Spannweite der Zeile analytisch bestimmen (Kantenfunktionen sind linear in x)
            let py = y as f32 + 0.5;
            let (a0, b0) = (v1.y - v2.y, v1.x * (v2.y - py) - v2.x * (v1.y - py));
            let (a1, b1) = (v2.y - v0.y, v2.x * (v0.y - py) - v0.x * (v2.y - py));
            let (a2, b2) = (-(a0 + a1), area - b0 - b1);
            let (mut lo, mut hi) = (minx as f32 - 1.0, maxx as f32 + 1.0);
            for &(a, b) in &[(a0, b0), (a1, b1), (a2, b2)] {
                let k = a / area;
                if k.abs() < 1e-12 { if b / area < 0.0 { return; } continue; }
                let edge = -(b / area) / k - 0.5;     // x-Wert, an dem die Gewichtsfunktion null wird
                if k > 0.0 { if edge > lo { lo = edge; } } else if edge < hi { hi = edge; }
            }
            let (x0, x1) = (((lo - 1.0).floor() as i32).max(minx), ((hi + 1.0).ceil() as i32).min(maxx));
            if x1 >= x0 { STAT_COV.fetch_add((x1 - x0 + 1) as u64, std::sync::atomic::Ordering::Relaxed); }
            let mut nev = 0u64;
            for x in x0..=x1 {
                let px = x as f32 + 0.5;
                let w0 = (a0 * px + b0) * inv_area;
                let w1 = (a1 * px + b1) * inv_area;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 { continue; }
                let z = w0 * v0.z + w1 * v1.z + w2 * v2.z;
                let i = y as usize * EFB_W + x as usize;
                if zen {
                    let d = unsafe { *dptr.get().add(i) };
                    let pass = match zfunc { 0 => false, 1 => z < d, 2 => z == d, 3 => z <= d, 4 => z > d, 5 => z != d, 6 => z >= d, _ => true };
                    if !pass { continue; }
                }
                // perspektivisch korrekte Gewichte
                let (p0, p1, p2) = (w0 * iw0, w1 * iw1, w2 * iw2);
                let ps = p0 + p1 + p2;
                let (q0, q1, q2) = if ps.abs() > 1e-20 { (p0 / ps, p1 / ps, p2 / ps) } else { (w0, w1, w2) };
                let mut ras = [0f32; 4];
                for k in 0..4 { ras[k] = q0 * v0.c[k] + q1 * v1.c[k] + q2 * v2.c[k]; }
                let mut tcs = [[0f32; 2]; 8];
                for t in 0..ntc { for k in 0..2 { tcs[t][k] = q0 * v0.tc[t][k] + q1 * v1.tc[t][k] + q2 * v2.tc[t][k]; } }
                nev += 1;
                let mut c = match su.eval(&ras, &tcs) { Some(c) => c, None => continue };
                if su.fog_on {
                    let z24 = q0 * v0.z24 + q1 * v1.z24 + q2 * v2.z24;
                    let f = su.fog_factor(z24);
                    for k in 0..3 { c[k] = c[k] * (1.0 - f) + su.fog_color[k] * f; }
                }
                if zupd { unsafe { *dptr.get().add(i) = z; } }
                let d = unsafe { *cptr.get().add(i) };
                let (cm, am) = ((blend >> 3) & 1 != 0, (blend >> 4) & 1 != 0);
                let mut o = [c[0], c[1], c[2], c[3]];
                if blend_en {
                    let fac = |f: u32, src: [f32; 4], dst: [f32; 4], k: usize| -> f32 {
                        match f { 0 => 0.0, 1 => 1.0, 2 => src[k], 3 => 1.0 - src[k], 4 => src[3], 5 => 1.0 - src[3], 6 => dst[3], _ => 1.0 - dst[3] }
                    };
                    for k in 0..3 {
                        let (sv, dv) = (c[k] * fac(sf, c, d, k), d[k] * fac(df, d, c, k));
                        o[k] = if blend & 0x800 != 0 { (dv - sv).clamp(0.0, 1.0) } else { (sv + dv).min(1.0) };
                    }
                } else if blend & 2 != 0 {
                    let q = |f: f32| (f.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
                    for k in 0..4 {
                        let (sv, dv) = (q(c[k]), q(d[k]));
                        let r = match (blend >> 12) & 15 { 0 => 0, 1 => sv & dv, 2 => sv & !dv, 3 => sv, 4 => !sv & dv, 5 => dv, 6 => sv ^ dv, 7 => sv | dv, 8 => !(sv | dv), 9 => !(sv ^ dv), 10 => !dv, 11 => sv | !dv, 12 => !sv, 13 => !sv | dv, 14 => !(sv & dv), _ => 255 } & 255;
                        o[k] = r as f32 / 255.0;
                    }
                }
                unsafe { *cptr.get().add(i) = [if cm { o[0] } else { d[0] }, if cm { o[1] } else { d[1] }, if cm { o[2] } else { d[2] }, if am { o[3] } else { d[3] }] }; 
            }
            STAT_EVAL.fetch_add(nev, std::sync::atomic::Ordering::Relaxed);
        };
    for y in j.miny.max(ylo)..=j.maxy.min(yhi) { row(y); }
}

// ============================== Texturen & TEV ==============================

pub struct Tex { pub w: usize, pub h: usize, pub px: Vec<[u8; 4]> }

#[derive(Clone)]
pub(super) struct Map { pub tex: Option<Arc<Tex>>, pub wrap_s: u32, pub wrap_t: u32, pub linear: bool, pub dims: [f32; 2], pub gpu_id: u32, pub addr: u32, pub fmt: u32 }

#[derive(Clone, Copy, Default)]
struct Stage { c: u32, a: u32, map: usize, coord: usize, tex_en: bool, ras_chan: u32, ksel_c: u32, ksel_a: u32 }

pub struct TevSetup {
    stages: Vec<Stage>,
    pub(super) maps: Vec<Map>,
    pub(super) used_maps: u8,   // Bit m: Textur m wird von einer Stufe gelesen
    pub(super) ntc: usize,      // Anzahl benötigter Texturkoordinaten (höchste benutzte + 1)
    regs: [[f32; 4]; 4],   // PREV, R0, R1, R2
    konst: [[f32; 4]; 4],
    pub(super) acomp: u32,
    su: [[f32; 2]; 8],     // Texturkoordinaten-Skalierung (SU_SSIZE/TSIZE + 1)
    fog: [u32; 5],         // bp 0xEE..0xF2
    swaps: [[usize; 4]; 4],// Swap-Tabellen (R,G,B,A -> Quellkanal)
    pub(super) fog_on: bool,
    fog_color: [f32; 3],
    gcache: std::sync::OnceLock<(u64, [f32; 72])>,   // gpu_key + gpu_uniforms, einmal pro Setup berechnet
}

fn konst_frac(sel: u32) -> f32 { match sel { 0 => 1.0, 1 => 0.875, 2 => 0.75, 3 => 0.625, 4 => 0.5, 5 => 0.375, 6 => 0.25, _ => 0.125 } }


fn cmp(f: u32, a: u32, r: u32) -> bool { match f { 0 => false, 1 => a < r, 2 => a == r, 3 => a <= r, 4 => a > r, 5 => a != r, 6 => a >= r, _ => true } }

pub static STAT_TRI: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static STAT_COV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static STAT_EVAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub static STAT_PIX: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
mod tevgpu;

impl TevSetup {
    /// Fog-Faktor 0..1 aus 24-Bit-Tiefe (Formeln nach GX-Dokumentation/Dolphin)
    fn fog_factor(&self, z24: f32) -> f32 {
        let fl = |v: u32| f32::from_bits(((v >> 19) & 1) << 31 | ((v >> 11) & 0xFF) << 23 | (v & 0x7FF) << 12);
        let a = fl(self.fog[0]); let c = fl(self.fog[3]);
        let bmag = (self.fog[1] & 0xFF_FFFF) as f32; let bshift = self.fog[2] & 31;
        let proj = (self.fog[3] >> 20) & 1 != 0; let fsel = (self.fog[3] >> 21) & 7;
        let ze = if !proj { let den = bmag - ((z24 as u32) >> bshift) as f32; if den.abs() < 1e-6 { 0.0 } else { a / den } } else { a * (z24 / 16777215.0) };
        let mut f = (ze - c).clamp(0.0, 1.0);
        match fsel {
            4 => f = 1.0 - (-8.0 * f).exp2(),
            5 => f = 1.0 - (-8.0 * f * f).exp2(),
            6 => { f = 1.0 - f; f = 1.0 - (-8.0 * f).exp2(); }
            7 => { f = 1.0 - f; f = 1.0 - (-8.0 * f * f).exp2(); }
            _ => {}
        }
        f.clamp(0.0, 1.0)
    }
    pub(super) fn stage_count(&self) -> usize { self.stages.len() }
    fn max_coord(&self) -> usize { self.stages.iter().map(|s| s.coord).max().unwrap_or(0).min(7) }
    pub fn eval(&self, ras: &[f32; 4], tcs: &[[f32; 2]; 8]) -> Option<[f32; 4]> {
        let mut r = self.regs; // [prev, r0, r1, r2] je RGBA
        for st in &self.stages {
            // Texturfarbe
            let mut texc = [0f32; 3]; let mut texa = 0f32;
            if st.tex_en {
                if let Some(m) = self.maps.get(st.map) {
                    if let Some(t) = &m.tex {
                        let tc = tcs[st.coord.min(7)];
                        let sc = self.su[st.coord.min(7)];
                        let px = sample(t, tc[0] * sc[0] / t.w as f32, tc[1] * sc[1] / t.h as f32, m.wrap_s, m.wrap_t, m.linear);
                        let sw = &self.swaps[((st.a >> 2) & 3) as usize];
                        texc = [px[sw[0]], px[sw[1]], px[sw[2]]]; texa = px[sw[3]];
                    }
                }
            }
            let rsw = &self.swaps[(st.a & 3) as usize];
            let ras_c = [ras[rsw[0]], ras[rsw[1]], ras[rsw[2]]]; let ras_a = ras[rsw[3]];
            let kc = konst_color(self, st.ksel_c); let ka = konst_alpha(self, st.ksel_a);
            let inp_c = |i: u32| -> [f32; 3] {
                match i {
                    0 => [r[0][0], r[0][1], r[0][2]], 1 => [r[0][3]; 3],
                    2 => [r[1][0], r[1][1], r[1][2]], 3 => [r[1][3]; 3],
                    4 => [r[2][0], r[2][1], r[2][2]], 5 => [r[2][3]; 3],
                    6 => [r[3][0], r[3][1], r[3][2]], 7 => [r[3][3]; 3],
                    8 => texc, 9 => [texa; 3], 10 => ras_c, 11 => [ras_a; 3],
                    12 => [1.0; 3], 13 => [0.5; 3], 14 => kc, _ => [0.0; 3],
                }
            };
            let inp_a = |i: u32| -> f32 {
                match i { 0 => r[0][3], 1 => r[1][3], 2 => r[2][3], 3 => r[3][3], 4 => texa, 5 => ras_a, 6 => ka, _ => 0.0 }
            };
            let c = st.c; let al = st.a;
            let (d, cc, b, a) = (c & 15, (c >> 4) & 15, (c >> 8) & 15, (c >> 12) & 15);
            let bias = match (c >> 16) & 3 { 1 => 0.5, 2 => -0.5, _ => 0.0 };
            let sub = (c >> 18) & 1 != 0; let clamp = (c >> 19) & 1 != 0;
            let scale = match (c >> 20) & 3 { 1 => 2.0, 2 => 4.0, 3 => 0.5, _ => 1.0 };
            let dest = ((c >> 22) & 3) as usize;
            let (ia, ib, ic, id) = (inp_c(a), inp_c(b), inp_c(cc), inp_c(d));
            let mut out = [0f32; 4];
            if (c >> 16) & 3 == 3 {
                // Vergleichsmodus: d + (a ? b : 0) mit a>b bzw. a==b auf 8-Bit-Werten
                let q8 = |f: f32| (f.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
                let (xa, xb) = ([q8(ia[0]), q8(ia[1]), q8(ia[2])], [q8(ib[0]), q8(ib[1]), q8(ib[2])]);
                let sel = (c >> 20) & 3; let eq = (c >> 18) & 1 != 0;
                let t = |x: u32, y: u32| if eq { x == y } else { x > y };
                let conds: [bool; 3] = match sel {
                    0 => { let r = t(xa[0], xb[0]); [r, r, r] }
                    1 => { let r = t((xa[1] << 8) | xa[0], (xb[1] << 8) | xb[0]); [r, r, r] }
                    2 => { let r = t((xa[2] << 16) | (xa[1] << 8) | xa[0], (xb[2] << 16) | (xb[1] << 8) | xb[0]); [r, r, r] }
                    _ => [t(xa[0], xb[0]), t(xa[1], xb[1]), t(xa[2], xb[2])],
                };
                for k in 0..3 { let mut v = id[k] + if conds[k] { ic[k] } else { 0.0 }; if clamp { v = v.clamp(0.0, 1.0); } out[k] = v; }
            } else {
            for k in 0..3 {
                let mix = (1.0 - ic[k]) * ia[k] + ic[k] * ib[k];
                let mut v = (id[k] + if sub { -mix } else { mix } + bias) * scale;
                if clamp { v = v.clamp(0.0, 1.0); }
                out[k] = v;
            }
            }
            let (ad, ac, ab, aa) = ((al >> 4) & 7, (al >> 7) & 7, (al >> 10) & 7, (al >> 13) & 7);
            let abias = match (al >> 16) & 3 { 1 => 0.5, 2 => -0.5, _ => 0.0 };
            let asub = (al >> 18) & 1 != 0; let aclamp = (al >> 19) & 1 != 0;
            let ascale = match (al >> 20) & 3 { 1 => 2.0, 2 => 4.0, 3 => 0.5, _ => 1.0 };
            let adest = ((al >> 22) & 3) as usize;
            let amix = (1.0 - inp_a(ac)) * inp_a(aa) + inp_a(ac) * inp_a(ab);
            let mut av = if (al >> 16) & 3 == 3 {
                let q8 = |f: f32| (f.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
                let (x, y) = (q8(inp_a(aa)), q8(inp_a(ab)));
                inp_a(ad) + if if asub { x == y } else { x > y } { inp_a(ac) } else { 0.0 }
            } else { (inp_a(ad) + if asub { -amix } else { amix } + abias) * ascale };
            if aclamp { av = av.clamp(0.0, 1.0); }
            // Ziel schreiben (Farbe und Alpha können in verschiedene Register gehen)
            r[dest][0] = out[0]; r[dest][1] = out[1]; r[dest][2] = out[2];
            r[adest][3] = av;
        }
        let o = [r[0][0].clamp(0.0, 1.0), r[0][1].clamp(0.0, 1.0), r[0][2].clamp(0.0, 1.0), r[0][3].clamp(0.0, 1.0)];
        // Alpha-Test
        let ar = self.acomp;
        let (ref0, ref1) = (ar & 0xFF, (ar >> 8) & 0xFF);
        let (c0, c1, lg) = ((ar >> 16) & 7, (ar >> 19) & 7, (ar >> 22) & 3);
        let av = (o[3] * 255.0 + 0.5) as u32;
        let (t0, t1) = (cmp(c0, av, ref0), cmp(c1, av, ref1));
        let pass = match lg { 0 => t0 && t1, 1 => t0 || t1, 2 => t0 != t1, _ => t0 == t1 };
        if !pass { return None; }
        Some(o)
    }
}

fn konst_color(su: &TevSetup, sel: u32) -> [f32; 3] {
    match sel {
        0..=7 => [konst_frac(sel); 3],
        12..=15 => { let k = su.konst[(sel - 12) as usize]; [k[0], k[1], k[2]] }
        16..=19 => [su.konst[(sel - 16) as usize][0]; 3],
        20..=23 => [su.konst[(sel - 20) as usize][1]; 3],
        24..=27 => [su.konst[(sel - 24) as usize][2]; 3],
        28..=31 => [su.konst[(sel - 28) as usize][3]; 3],
        _ => [1.0; 3],
    }
}
fn konst_alpha(su: &TevSetup, sel: u32) -> f32 {
    match sel {
        0..=7 => konst_frac(sel),
        16..=19 => su.konst[(sel - 16) as usize][0],
        20..=23 => su.konst[(sel - 20) as usize][1],
        24..=27 => su.konst[(sel - 24) as usize][2],
        28..=31 => su.konst[(sel - 28) as usize][3],
        _ => 1.0,
    }
}

#[inline(always)]
fn wrap(v: i64, n: i64, mode: u32) -> usize {
    if v >= 0 && v < n { return v as usize; }
    match mode {
        1 => v.rem_euclid(n) as usize,
        2 => { let m = v.rem_euclid(2 * n); (if m >= n { 2 * n - 1 - m } else { m }) as usize }
        _ => v.clamp(0, n - 1) as usize,
    }
}

#[inline(always)]
fn tof(p: [u8; 4]) -> [f32; 4] { const K: f32 = 1.0 / 255.0; [p[0] as f32 * K, p[1] as f32 * K, p[2] as f32 * K, p[3] as f32 * K] }

fn sample(t: &Tex, s: f32, tt: f32, ws: u32, wt: u32, linear: bool) -> [f32; 4] {
    if !linear {
        let x = (s * t.w as f32).floor() as i64;
        let y = (tt * t.h as f32).floor() as i64;
        return tof(t.px[wrap(y, t.h as i64, wt) * t.w + wrap(x, t.w as i64, ws)]);
    }
    let fx = s * t.w as f32 - 0.5; let fy = tt * t.h as f32 - 0.5;
    let (x0, y0) = (fx.floor() as i64, fy.floor() as i64);
    let (ax, ay) = (fx - x0 as f32, fy - y0 as f32);
    let g = |x: i64, y: i64| tof(t.px[wrap(y, t.h as i64, wt) * t.w + wrap(x, t.w as i64, ws)]);
    let (p00, p10, p01, p11) = (g(x0, y0), g(x0 + 1, y0), g(x0, y0 + 1), g(x0 + 1, y0 + 1));
    let mut o = [0f32; 4];
    for k in 0..4 { o[k] = (p00[k] * (1.0 - ax) + p10[k] * ax) * (1.0 - ay) + (p01[k] * (1.0 - ax) + p11[k] * ax) * ay; }
    o
}

fn rgb565(v: u16) -> [f32; 4] { [((v >> 11) & 31) as f32 / 31.0, ((v >> 5) & 63) as f32 / 63.0, (v & 31) as f32 / 31.0, 1.0] }
fn rgb5a3(v: u16) -> [f32; 4] {
    if v & 0x8000 != 0 { [((v >> 10) & 31) as f32 / 31.0, ((v >> 5) & 31) as f32 / 31.0, (v & 31) as f32 / 31.0, 1.0] }
    else { [((v >> 8) & 15) as f32 / 15.0, ((v >> 4) & 15) as f32 / 15.0, (v & 15) as f32 / 15.0, ((v >> 12) & 7) as f32 / 7.0] }
}

fn decode_tex(d: &[u8], w: usize, h: usize, fmt: u32, pal: Option<(&[u8], u32)>) -> Tex {
    let mut px = vec![[1.0, 0.0, 1.0, 1.0]; w * h];
    let be16 = |o: usize| -> u16 { ((*d.get(o).unwrap_or(&0) as u16) << 8) | *d.get(o + 1).unwrap_or(&0) as u16 };
    let by = |o: usize| -> u8 { *d.get(o).unwrap_or(&0) };
    let mut put = |x: usize, y: usize, c: [f32; 4]| { if x < w && y < h { px[y * w + x] = c; } };
    match fmt {
        0 => { // I4 8x8
            let mut o = 0; for ty in (0..h).step_by(8) { for tx in (0..w).step_by(8) {
                for y in 0..8 { for x in 0..8 { let b = by(o + y * 4 + x / 2); let v = if x & 1 == 0 { b >> 4 } else { b & 15 } as f32 / 15.0; put(tx + x, ty + y, [v, v, v, v]); } }
                o += 32; } }
        }
        1 => { // I8 8x4
            let mut o = 0; for ty in (0..h).step_by(4) { for tx in (0..w).step_by(8) {
                for y in 0..4 { for x in 0..8 { let v = by(o + y * 8 + x) as f32 / 255.0; put(tx + x, ty + y, [v, v, v, v]); } }
                o += 32; } }
        }
        2 => { // IA4 8x4
            let mut o = 0; for ty in (0..h).step_by(4) { for tx in (0..w).step_by(8) {
                for y in 0..4 { for x in 0..8 { let b = by(o + y * 8 + x); let a = (b >> 4) as f32 / 15.0; let i = (b & 15) as f32 / 15.0; put(tx + x, ty + y, [i, i, i, a]); } }
                o += 32; } }
        }
        3 => { // IA8 4x4
            let mut o = 0; for ty in (0..h).step_by(4) { for tx in (0..w).step_by(4) {
                for y in 0..4 { for x in 0..4 { let a = by(o + (y * 4 + x) * 2) as f32 / 255.0; let i = by(o + (y * 4 + x) * 2 + 1) as f32 / 255.0; put(tx + x, ty + y, [i, i, i, a]); } }
                o += 32; } }
        }
        4 | 5 => {
            let mut o = 0; for ty in (0..h).step_by(4) { for tx in (0..w).step_by(4) {
                for y in 0..4 { for x in 0..4 { let v = be16(o + (y * 4 + x) * 2); put(tx + x, ty + y, if fmt == 4 { rgb565(v) } else { rgb5a3(v) }); } }
                o += 32; } }
        }
        6 => { // RGBA8: 4x4, 32 Byte AR, 32 Byte GB
            let mut o = 0; for ty in (0..h).step_by(4) { for tx in (0..w).step_by(4) {
                for y in 0..4 { for x in 0..4 {
                    let i = y * 4 + x;
                    let (a, r) = (by(o + i * 2), by(o + i * 2 + 1));
                    let (g, b) = (by(o + 32 + i * 2), by(o + 32 + i * 2 + 1));
                    put(tx + x, ty + y, [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a as f32 / 255.0]);
                } }
                o += 64; } }
        }
        8 | 9 | 10 => { // C4 / C8 / C14X2 mit Palette
            let (pb, pf) = pal.unwrap_or((&[], 2));
            let look = |i: usize| -> [f32; 4] {
                let o = i * 2;
                if o + 1 >= pb.len() { return [1.0, 0.0, 1.0, 1.0]; }
                let v = ((pb[o] as u16) << 8) | pb[o + 1] as u16;
                match pf { 0 => { let a = (v >> 8) as f32 / 255.0; let l = (v & 255) as f32 / 255.0; [l, l, l, a] } 1 => rgb565(v), _ => rgb5a3(v) }
            };
            match fmt {
                8 => { let mut o = 0; for ty in (0..h).step_by(8) { for tx in (0..w).step_by(8) {
                    for y in 0..8 { for x in 0..8 { let b = by(o + y * 4 + x / 2); let i = if x & 1 == 0 { b >> 4 } else { b & 15 } as usize; put(tx + x, ty + y, look(i)); } }
                    o += 32; } } }
                9 => { let mut o = 0; for ty in (0..h).step_by(4) { for tx in (0..w).step_by(8) {
                    for y in 0..4 { for x in 0..8 { put(tx + x, ty + y, look(by(o + y * 8 + x) as usize)); } }
                    o += 32; } } }
                _ => { let mut o = 0; for ty in (0..h).step_by(4) { for tx in (0..w).step_by(4) {
                    for y in 0..4 { for x in 0..4 { put(tx + x, ty + y, look((be16(o + (y * 4 + x) * 2) & 0x3FFF) as usize)); } }
                    o += 32; } } }
            }
        }
        14 => { // CMPR (DXT1), 8x8-Kacheln aus vier 4x4-Blöcken
            let mut o = 0; for ty in (0..h).step_by(8) { for tx in (0..w).step_by(8) {
                for sb in 0..4 {
                    let (bx, by_) = ((sb & 1) * 4, (sb >> 1) * 4);
                    let c0 = be16(o); let c1 = be16(o + 2);
                    let p0 = rgb565(c0); let p1 = rgb565(c1);
                    let mut pal = [p0, p1, [0.0; 4], [0.0; 4]];
                    if c0 > c1 {
                        for k in 0..3 { pal[2][k] = (2.0 * p0[k] + p1[k]) / 3.0; pal[3][k] = (p0[k] + 2.0 * p1[k]) / 3.0; }
                        pal[2][3] = 1.0; pal[3][3] = 1.0;
                    } else {
                        for k in 0..3 { pal[2][k] = (p0[k] + p1[k]) / 2.0; }
                        pal[2][3] = 1.0; pal[3] = [0.0, 0.0, 0.0, 0.0];
                    }
                    for y in 0..4 { let row = by(o + 4 + y); for x in 0..4 { let idx = (row >> (6 - 2 * x)) & 3; put(tx + bx + x, ty + by_ + y, pal[idx as usize]); } }
                    o += 8;
                } } }
        }
        _ => { for p in px.iter_mut() { *p = [0.5, 0.5, 0.5, 1.0]; } }
    }
    let q = |f: f32| (f.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
    Tex { w, h, px: px.iter().map(|p| [q(p[0]), q(p[1]), q(p[2]), q(p[3])]).collect() }
}

/// Gecachtes Setup mit Signaturen (Adresse, Länge, Prüfsumme) der benutzten Texturen
pub(super) struct SetupEntry { sigs: Vec<(u32, usize, u64)>, checked: u64, su: Arc<TevSetup> }

impl Gx {
    /// TevSetup zum aktuellen BP-Zustand. Die Textur-Inhalte werden wie auf der Hardware nur nach einer
    /// Cache-Invalidierung (`tex_gen`: BP 0x66, neuer Frame, EFB-Kopie) erneut mit dem RAM verglichen.
    pub(super) fn setup_cached(&mut self) -> Arc<TevSetup> {
        let (h, gen) = (self.tev_h, self.tex_gen);
        if let Some((k, g, su)) = &self.setup_cache { if *k == h && *g == gen { return su.clone(); } }
        let mut hit = None;
        if let Some(list) = self.setup_map.get(&h) {
            hit = list.iter().position(|e| e.checked == gen).or_else(|| list.iter().position(|e| e.sigs.iter().all(|&(a, n, sg)| self.ram_sig(a, n) == sg)));
        }
        let su = if let Some(i) = hit {
            let e = &mut self.setup_map.get_mut(&h).unwrap()[i];
            e.checked = gen; e.su.clone()
        } else {
            let su = Arc::new(self.tev_setup());
            let sigs = (0..8usize).filter(|m| su.used_maps & (1 << m) != 0).map(|m| {
                let (img0, img3) = if m < 4 { (0x88 + m, 0x94 + m) } else { (0xA8 + m - 4, 0xB4 + m - 4) };
                let i0 = self.bp[img0]; let addr = self.bp[img3] << 5;
                let n = ((((i0 & 0x3FF) + 8) & !7) * ((((i0 >> 10) & 0x3FF) + 8) & !7) * 4) as usize;
                (addr, n, self.ram_sig(addr, n))
            }).collect();
            let e = self.setup_map.entry(h).or_default(); if e.len() > 16 { e.clear(); }
            e.push(SetupEntry { sigs, checked: gen, su: su.clone() });
            su
        };
        self.setup_cache = Some((h, gen, su.clone()));
        su
    }

    pub(super) fn tev_setup(&mut self) -> TevSetup { let t0 = super::prof_start(); let r = self.tev_setup_inner(); super::prof_add(7, t0); r }
    fn tev_setup_inner(&mut self) -> TevSetup {
        let ntev = (((self.bp[0x00] >> 10) & 15) + 1) as usize;
        let mut stages = Vec::with_capacity(ntev);
        for i in 0..ntev.min(16) {
            let order = self.bp[0x28 + i / 2];
            let sh = if i % 2 == 0 { 0 } else { 12 };
            let map = ((order >> sh) & 7) as usize; let coord = ((order >> (sh + 3)) & 7) as usize;
            let en = (order >> (sh + 6)) & 1 != 0; let chan = (order >> (sh + 7)) & 7;
            let ks = self.bp[0xF6 + i / 2];
            let (kc, ka) = if i % 2 == 0 { ((ks >> 4) & 31, (ks >> 9) & 31) } else { ((ks >> 14) & 31, (ks >> 19) & 31) };
            stages.push(Stage { c: self.bp[0xC0 + 2 * i], a: self.bp[0xC1 + 2 * i], map, coord, tex_en: en, ras_chan: chan, ksel_c: kc, ksel_a: ka });
        }
        let mut maps = Vec::new();
        for m in 0..8usize {
            let (mode_r, img0, img3) = if m < 4 { (0x80 + m, 0x88 + m, 0x94 + m) } else { (0xA0 + m - 4, 0xA8 + m - 4, 0xB4 + m - 4) };
            let used = stages.iter().any(|s| s.tex_en && s.map == m);
            let mode = self.bp[mode_r]; let i0 = self.bp[img0]; let addr = self.bp[img3] << 5;
            let (w, h, fmt) = (((i0 & 0x3FF) + 1) as usize, (((i0 >> 10) & 0x3FF) + 1) as usize, (i0 >> 20) & 15);
            // Großes I4-Feld = Schriftfeld, in das die CPU Zeile für Zeile Text schreibt: von Anfang an vollständig prüfen
            let text = fmt == 0 && (65_536..=131_072).contains(&(w * h / 2));
            if used && text { self.dyn_tex.entry(addr).or_insert_with(|| (w * h / 2, std::cell::Cell::new(0))); }
            let mut gpu_id = 0u32;
            if used && addr != 0 && self.gpu.is_some() {
                let sig = self.ram_sig(addr, ((w + 7) & !7) * ((h + 7) & !7) * 4);
                if let Some(g) = self.gpu.as_mut() { if let Some(id) = g.find_copy(addr, w as u32, h as u32, fmt, sig) { gpu_id = id; } }
            }
            let tex = if used && addr != 0 && gpu_id == 0 {
                let tlk = self.bp[if m < 4 { 0x98 + m } else { 0xB8 + m - 4 }];
                let key = (addr, w as u32, h as u32, fmt | ((tlk & 0xFFFFF) << 8), self.ram_sig(addr, ((w + 7) & !7) * ((h + 7) & !7) * 4));
                if let Some(t) = self.tex_cache.get(&key) { Some(t.clone()) } else {
                    let size = (((w + 7) & !7) * ((h + 7) & !7) * 4 + 64).min(0x200000);
                    let tl = tlk;
                    let pal = self.tluts.get(&(tl & 0x3FF)).cloned();
                    // Persistenter Cache über den Inhalt (Texturen ändern sich selten, Videoframes schon)
                    let bits = match fmt { 0 | 8 | 14 => 4, 1 | 2 | 9 => 8, 3 | 4 | 5 | 10 => 16, _ => 32 };
                    let real = (((w + 7) & !7) * ((h + 7) & !7) * bits / 8 + 32).min(0x200000);
                    let hash = self.ram_slice(addr, real).map(|d| hash_bytes(d)).unwrap_or(0)
                        ^ pal.as_ref().map(|p| hash_bytes(p)).unwrap_or(0).rotate_left(17)
                        ^ ((w as u64) << 40 | (h as u64) << 20 | fmt as u64 | ((tl as u64 >> 10 & 3) << 56));
                    // Aendert sich der Inhalt an derselben Adresse, ist es eine dynamische Textur (Textoverlay, Video): kuenftig exakt pruefen
                    { let now = crate::GAME_FRAMES.load(std::sync::atomic::Ordering::Relaxed);
                      let e = self.tex_last.entry(addr).or_insert((hash, 0, 0));
                      if e.0 != hash { e.2 = e.1; e.1 = now; e.0 = hash; if e.1 - e.2.min(e.1) < 60 && e.2 != 0 { self.dyn_tex.insert(addr, (real, std::cell::Cell::new(0))); } }
                      else if !text && now.saturating_sub(e.1) > 180 { self.dyn_tex.remove(&addr); } }
                    if let Some(t) = self.tex_by_hash.get(&hash) { let t = t.clone(); self.tex_cache.insert(key, t.clone()); Some(t) } else {
                    let data = self.ram_u8(addr, size);
                    if crate::gx_flag("GC_TEXLOG") { eprintln!("[TEX] map{} addr={:08X} {}x{} fmt={}", m, addr, w, h, fmt); }
                    let t = Arc::new(decode_tex(&data, w, h, fmt, pal.as_ref().map(|p| (&p[..], (tl >> 10) & 3))));
                    if let Some(d) = if crate::gx_flag("GC_TEXDUMP") { std::env::var("GC_TEXDUMP").ok() } else { None } {
                        static CNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                        if (w == 288 || w == 576 || (w == 512 && std::env::var("GC_TEXW").is_ok())) && d.split(',').any(|x| x == format!("{}", fmt)) && { let c = CNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed); let sk: u32 = std::env::var("GC_TEXSKIP").ok().and_then(|v| v.parse().ok()).unwrap_or(0); c >= sk && c < sk + 6 } {
                            let mut o = format!("P6\n{} {}\n255\n", t.w, t.h).into_bytes();
                            for p in &t.px { for k in 0..3 { o.push(p[k]); } }
                            let _ = std::fs::write(format!("/tmp/tex_{:08X}_{}x{}_f{}.ppm", addr, w, h, fmt), o);
                        }
                    }
                    if self.tex_by_hash.len() > 5000 { self.tex_by_hash.clear(); }
                    self.tex_by_hash.insert(hash, t.clone());
                    self.tex_cache.insert(key, t.clone()); Some(t)
                    }
                }
            } else { None };
            maps.push(Map { tex, wrap_s: mode & 3, wrap_t: (mode >> 2) & 3, linear: (mode >> 4) & 1 != 0 || ((mode >> 5) & 7) >= 4, dims: [w as f32, h as f32], gpu_id, addr, fmt });
        }
        let regs = self.creg; let konst = self.kreg;
        let mut su = [[1.0f32; 2]; 8];
        for i in 0..8 { su[i] = [((self.bp[0x30 + 2 * i] & 0xFFFF) + 1) as f32, ((self.bp[0x31 + 2 * i] & 0xFFFF) + 1) as f32]; }
        let mut swaps = [[0usize, 1, 2, 3]; 4];
        for t in 0..4 { let (x, y) = (self.bp[0xF6 + 2 * t], self.bp[0xF7 + 2 * t]); swaps[t] = [(x & 3) as usize, ((x >> 2) & 3) as usize, (y & 3) as usize, ((y >> 2) & 3) as usize]; }
        let used_maps = stages.iter().filter(|s| s.tex_en).fold(0u8, |m, s| m | 1 << s.map);
        let ntc = stages.iter().filter(|s| s.tex_en).map(|s| s.coord + 1).max().unwrap_or(0);
        TevSetup { stages, maps, used_maps, ntc, regs, konst, acomp: self.bp[0xF3], su, fog: [self.bp[0xEE], self.bp[0xEF], self.bp[0xF0], self.bp[0xF1], self.bp[0xF2]], swaps,
            fog_on: ((self.bp[0xF1] >> 21) & 7) != 0 && !crate::gx_flag("GC_NOFOG"),
            fog_color: [((self.bp[0xF2] >> 16) & 255) as f32 / 255.0, ((self.bp[0xF2] >> 8) & 255) as f32 / 255.0, (self.bp[0xF2] & 255) as f32 / 255.0], gcache: std::sync::OnceLock::new() }
    }
}

/// Inhalts-Prüfsumme: vier unabhängige Bahnen, damit der Prozessor sie parallel rechnen kann.
fn hash_bytes(b: &[u8]) -> u64 {
    const M: u64 = 0x9E37_79B9_7F4A_7C15;
    let rd = |c: &[u8]| u64::from_le_bytes(c[..8].try_into().unwrap());
    let mut l = [0xcbf2_9ce4_8422_2325u64, 0x8422_2325_cbf2_9ce4, 0x9ce4_8422_2325_cbf2, 0x2325_cbf2_9ce4_8422];
    let mut it = b.chunks_exact(32);
    for c in &mut it { for k in 0..4 { l[k] = (l[k] ^ rd(&c[k * 8..])).wrapping_mul(M).rotate_left(29); } }
    let mut h = l.iter().fold(b.len() as u64, |h, x| (h ^ x).wrapping_mul(M).rotate_left(31));
    for c in it.remainder().chunks_exact(8) { h = (h ^ rd(c)).wrapping_mul(M).rotate_left(29); }
    h ^ (h >> 32)
}
