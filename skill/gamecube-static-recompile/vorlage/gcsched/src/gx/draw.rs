//! Primitive zeichnen: Vertices direkt in die GPU-Puffer schreiben (oder an den Software-Rasterizer geben).

use super::raster::TevSetup;
use super::vertex::PV;
use super::{Gx, EFB_H, EFB_W};
use std::sync::atomic::Ordering::Relaxed;
use std::sync::Arc;

const EPS_W: f32 = 1e-3;

/// Dreiecke des Primitivs `op` mit `cnt` Ecken (Linien und Punkte nutzt das Spiel nicht).
#[inline(always)]
fn for_tris(op: u8, cnt: usize, mut f: impl FnMut(usize, usize, usize)) {
    match op & 0xF8 {
        0x80 => for q in (0..cnt.saturating_sub(3)).step_by(4) { f(q, q + 1, q + 2); f(q, q + 2, q + 3); },
        0x90 => for t in (0..cnt.saturating_sub(2)).step_by(3) { f(t, t + 1, t + 2); },
        0x98 => for i in 0..cnt.saturating_sub(2) { if i % 2 == 0 { f(i, i + 1, i + 2); } else { f(i + 1, i, i + 2); } },
        0xA0 => for i in 1..cnt.saturating_sub(1) { f(0, i, i + 1); },
        _ => {}
    }
}

/// Clipping gegen die Near-Plane (z >= -w) und w > eps; liefert ein Polygon mit höchstens 4 Ecken.
pub(super) fn clip_near(tri: &[PV; 3], ortho: bool) -> ([PV; 5], usize) {
    let mut poly = [PV::default(); 5]; let mut np = 0usize;
    if ortho { poly[..3].copy_from_slice(tri); return (poly, 3); }
    let eps = EPS_W;
    for i in 0..3 {
        let (p, q) = (tri[i], tri[(i + 1) % 3]);
        let (dp, dq) = (p.clip[2] + p.clip[3], q.clip[2] + q.clip[3]);
        let (pin, qin) = (dp >= 0.0 && p.clip[3] > eps, dq >= 0.0 && q.clip[3] > eps);
        if pin { poly[np] = p; np += 1; }
        if pin != qin {
            let f = if p.clip[3] > eps && q.clip[3] > eps { dp / (dp - dq) } else {
                let (a, b) = if pin { (p, q) } else { (q, p) };
                let fa = if b.clip[3] <= eps { (eps - a.clip[3]) / (b.clip[3] - a.clip[3]) } else { (a.clip[2] + a.clip[3]) / ((a.clip[2] + a.clip[3]) - (b.clip[2] + b.clip[3])) };
                if pin { fa } else { 1.0 - fa }
            };
            let mut n = p;
            for k in 0..4 { n.clip[k] = p.clip[k] + f * (q.clip[k] - p.clip[k]); n.c[k] = p.c[k] + f * (q.c[k] - p.c[k]); }
            for t in 0..8 { for k in 0..2 { n.tc[t][k] = p.tc[t][k] + f * (q.tc[t][k] - p.tc[t][k]); } }
            poly[np] = n; np += 1;
        }
    }
    (poly, np)
}

/// Viewport-Abbildung direkt nach Clip-Koordinaten des 640x528-EFB.
struct View { sx: f32, ox: f32, sy: f32, oy: f32, sz: f32, oz: f32 }

impl View {
    #[inline(always)]
    fn put(&self, v: &PV, ntc: usize, out: &mut Vec<u32>) {
        let w = v.clip[3].max(1e-6);
        let mut o = [0u32; 21];
        o[0] = (self.sx * v.clip[0] + self.ox * w).to_bits();
        o[1] = (self.sy * v.clip[1] + self.oy * w).to_bits();
        o[2] = (self.sz * v.clip[2] + self.oz * w).clamp(0.0, w).to_bits();
        o[3] = w.to_bits();
        let q = |f: f32| (f * 255.0 + 0.5) as u8;   // `as` sättigt auf 0..255
        o[4] = u32::from_le_bytes([q(v.c[0]), q(v.c[1]), q(v.c[2]), q(v.c[3])]);
        for t in 0..ntc { o[5 + 2 * t] = v.tc[t][0].to_bits(); o[6 + 2 * t] = v.tc[t][1].to_bits(); }
        // Immer den ganzen Block kopieren (feste Länge, kein memcpy-Aufruf), aber nur den benutzten Teil zählen
        out.reserve(o.len());
        unsafe {
            std::ptr::copy_nonoverlapping(o.as_ptr(), out.as_mut_ptr().add(out.len()), o.len());
            out.set_len(out.len() + 5 + 2 * ntc);
        }
    }
}

impl Gx {
    /// Dekodiert `cnt` Vertices und zeichnet das Primitiv `op` (0x80..0xBF).
    pub(super) fn draw_prim(&mut self, op: u8, cnt: usize, data: &[u8]) {
        let t0 = super::prof_start();
        self.draw_prim_inner(op, cnt, data);
        super::prof_add(2, t0);
    }

    fn draw_prim_inner(&mut self, op: u8, cnt: usize, data: &[u8]) {
        if step_skip() { return; }
        let mut cull = (self.bp[0x00] >> 14) & 3;
        if crate::gx_flag("GC_CULLFLIP") && (cull == 1 || cull == 2) { cull = 3 - cull; }
        if cull == 3 || cnt < 3 { return; }
        let ts = super::prof_start();
        let su = self.setup_cached();
        super::prof_add(3, ts);
        let vat = (op & 7) as usize;
        let ctx = self.take_ctx(vat);
        if self.gpu.is_some() { self.draw_gpu(op, cnt, data, &ctx, &su, cull); } else { self.draw_soft(op, cnt, data, &ctx, &su, cull); }
        self.put_ctx(vat, ctx);
    }

    fn draw_gpu(&mut self, op: u8, cnt: usize, data: &[u8], ctx: &super::vertex::DrawCtx, su: &Arc<TevSetup>, cull: u32) {
        let ntc = su.ntc; let stride = 5 + 2 * ntc;
        let mut gpu = self.gpu.take().unwrap();
        gpu.reserve(cnt * 3 * stride, cnt * 6);
        self.gpu_state(&mut gpu, su, cull);

        let (bx, by) = self.scissor_origin();
        let vp = &ctx.vp;
        const K: f32 = 1.0 / 16777215.0;
        let view = View { sx: vp[0] / 320.0, ox: (vp[3] - bx) / 320.0 - 1.0, sy: -vp[1] / 264.0, oy: 1.0 - (vp[4] - by) / 264.0, sz: vp[2] * K, oz: vp[5] * K };
        let ram: &[u8] = if self.ram.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(self.ram, self.ram_len) } };
        let mi = (self.cp[0x30], self.cp[0x40]);
        let inside = |v: &PV| ctx.ortho || (v.clip[2] + v.clip[3] >= 0.0 && v.clip[3] > EPS_W);

        let base = gpu.align_verts(stride);
        let (i0, mut all) = (gpu.idx.len(), true);
        let mut ins = std::mem::take(&mut self.inside); ins.clear();
        for v in data.chunks_exact(ctx.size.max(1)).take(cnt) {
            let v = ctx.vertex(&self.xf, ram, v, mi, ntc);
            let i = inside(&v); all &= i; ins.push(i);
            view.put(&v, ntc, &mut gpu.verts);
        }
        if all {
            for_tris(op, cnt, |a, b, c| gpu.idx.extend_from_slice(&[base + a as u32, base + b as u32, base + c as u32]));
        } else {
            // Mindestens eine Ecke liegt vor der Near-Plane: betroffene Dreiecke auf der CPU beschneiden
            let at = |i: usize| ctx.vertex(&self.xf, ram, &data[i * ctx.size..(i + 1) * ctx.size], mi, ntc);
            for_tris(op, cnt, |a, b, c| {
                match (ins[a], ins[b], ins[c]) {
                    (true, true, true) => gpu.idx.extend_from_slice(&[base + a as u32, base + b as u32, base + c as u32]),
                    (false, false, false) => {}
                    _ => {
                        let (poly, np) = clip_near(&[at(a), at(b), at(c)], false);
                        if np < 3 { return; }
                        let n0 = (gpu.verts.len() / stride) as u32;
                        for p in &poly[..np] { view.put(p, ntc, &mut gpu.verts); }
                        for i in 1..np as u32 - 1 { gpu.idx.extend_from_slice(&[n0, n0 + i, n0 + i + 1]); }
                    }
                }
            });
        }
        self.inside = ins;
        let n = gpu.idx.len() - i0;
        gpu.extend_cmd(n as u32, cnt as u64);
        if n > 0 && draw_log_on() { self.draw_log(&gpu.verts[base as usize * stride..], stride, n / 3, su, cull); }
        self.gpu = Some(gpu);
    }

    fn draw_soft(&mut self, op: u8, cnt: usize, data: &[u8], ctx: &super::vertex::DrawCtx, su: &Arc<TevSetup>, cull: u32) {
        let ram: &[u8] = if self.ram.is_null() { &[] } else { unsafe { std::slice::from_raw_parts(self.ram, self.ram_len) } };
        let mi = (self.cp[0x30], self.cp[0x40]);
        let pv: Vec<PV> = data.chunks_exact(ctx.size.max(1)).take(cnt).map(|v| ctx.vertex(&self.xf, ram, v, mi, 8)).collect();
        for_tris(op, cnt, |a, b, c| {
            let (poly, np) = clip_near(&[pv[a], pv[b], pv[c]], ctx.ortho);
            for i in 1..np.max(1) - 1 { self.soft_tri(&[&poly[0], &poly[i], &poly[i + 1]], &ctx.vp, cull, su); }
        });
    }

    /// Ursprung der Bildschirmkoordinaten (Scissor-Box-Offset, bp 0x59; Standard 342)
    pub(super) fn scissor_origin(&self) -> (f32, f32) {
        let v = self.bp[0x59];
        if v == 0 { return (342.0, 342.0); }
        (((v & 0x3FF) * 2) as f32, (((v >> 10) & 0x3FF) * 2) as f32)
    }

    /// Stellt den aktuellen Befehl der GPU auf diesen Zustand; bei gleichem Zustand wird er nur verlängert.
    fn gpu_state(&mut self, gpu: &mut super::gpu::Gpu, su: &Arc<TevSetup>, cull: u32) {
        let key = [self.bp[0x41], self.bp[0x40], cull, self.bp[0x20], self.bp[0x21], self.bp[0x59]];
        if gpu.same_state(su, &key) { return; }
        let tg = super::prof_start();
        let mut tex = [0u32; 8]; let mut samp = [0u8; 8];
        for m in 0..8usize {
            if su.used_maps & (1 << m) == 0 { continue; }
            let map = &su.maps[m];
            tex[m] = if map.gpu_id != 0 { map.gpu_id } else if let Some(t) = &map.tex { gpu.texture_for(t) } else { 0 };
            samp[m] = super::gpu::Gpu::sampler_index(map.wrap_s, map.wrap_t, map.linear);
        }
        let (s0, s1) = (self.bp[0x20], self.bp[0x21]);
        let (bx, by) = self.scissor_origin();
        let (sx0, sy0) = (((s0 >> 12) & 0x7FF) as i32 - bx as i32, (s0 & 0x7FF) as i32 - by as i32);
        let (sx1, sy1) = (((s1 >> 12) & 0x7FF) as i32 - bx as i32, (s1 & 0x7FF) as i32 - by as i32);
        let sc = if sx1 >= sx0 && sy1 >= sy0 && sx1 < 4096 {
            let (x0, y0) = (sx0.max(0), sy0.max(0)); let (x1, y1) = (sx1.min(EFB_W as i32 - 1), sy1.min(EFB_H as i32 - 1));
            [x0 as u32, y0 as u32, (x1 - x0 + 1).max(1) as u32, (y1 - y0 + 1).max(1) as u32]
        } else { [0, 0, EFB_W as u32, EFB_H as u32] };
        gpu.begin_cmd(su, key, tex, samp, sc);
        super::prof_add(4, tg);
    }

    /// GC_DRAWLOG=<Frame>|<von>-<bis>|auto: Umriss, Texturen und Zustand jedes Draws
    fn draw_log(&self, verts: &[u32], stride: usize, tris: usize, su: &TevSetup, cull: u32) {
        let (mut lo, mut hi) = ([1e9f32; 3], [-1e9f32; 3]);
        for v in verts.chunks_exact(stride) {
            let f = |i: usize| f32::from_bits(v[i]); let w = f(3);
            for (k, x) in [(f(0) / w + 1.0) * 320.0, (1.0 - f(1) / w) * 264.0, f(2) / w].into_iter().enumerate() { lo[k] = lo[k].min(x); hi[k] = hi[k].max(x); }
        }
        let dims: Vec<String> = su.maps.iter().enumerate().filter(|(i, _)| su.used_maps & (1 << i) != 0).map(|(_, m)| format!("{}x{}{}@{:X}f{}", m.dims[0], m.dims[1], if m.gpu_id != 0 { "(efb)" } else { "" }, m.addr, m.fmt)).collect();
        eprintln!("[DRAW] f={} tris={} bbox=({:.0},{:.0})-({:.0},{:.0}) tex={:?} stages={} blend={:#x} zmode={:#x} cull={} acomp={:#x} fog={} z=[{:.3}..{:.3}]",
            crate::GAME_FRAMES.load(Relaxed), tris, lo[0], lo[1], hi[0], hi[1], dims, su.stage_count(), self.bp[0x41], self.bp[0x40], cull, su.acomp, su.fog_on, lo[2], hi[2]);
    }
}


fn draw_log_on() -> bool {
    static R: std::sync::OnceLock<Option<(u64, u64)>> = std::sync::OnceLock::new();
    let Some((a, b)) = *R.get_or_init(|| {
        let v = std::env::var("GC_DRAWLOG").ok()?;
        let (a, b) = v.split_once('-').unwrap_or((&v, &v));
        Some((a.parse().ok()?, b.parse().ok()?))
    }) else { return false };
    (a..=b).contains(&crate::GAME_FRAMES.load(Relaxed))
}

/// GC_STEPF=<Frame>: zeichnet ab diesem Frame 80 Frames lang nur die ersten n*GC_STEPN Draws
/// (mit GC_STEPSKIP: alle außer dem n-ten Block), um einen fehlerhaften Draw einzukreisen.
fn step_skip() -> bool {
    use std::sync::atomic::AtomicU64;
    static CFG: std::sync::OnceLock<Option<(u64, u64, bool)>> = std::sync::OnceLock::new();
    let Some((f0, step, skip)) = *CFG.get_or_init(|| Some((std::env::var("GC_STEPF").ok()?.parse().ok()?, std::env::var("GC_STEPN").ok().and_then(|x| x.parse().ok()).unwrap_or(30), std::env::var("GC_STEPSKIP").is_ok()))) else { return false };
    static IDX: AtomicU64 = AtomicU64::new(0); static LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let fr = crate::GAME_FRAMES.load(Relaxed);
    if LAST.swap(fr, Relaxed) != fr { IDX.store(0, Relaxed); }
    let n = IDX.fetch_add(1, Relaxed);
    if fr < f0 || fr >= f0 + 80 { return false; }
    let a = (fr - f0) * step;
    if skip { n >= a && n < a + step } else { n >= a }
}
