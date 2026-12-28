//! Vertex-Dekodierung, Transformation, Beleuchtung und Texgen.
//!
//! Alles, was nur von CP-/XF-Registern abhängt, steht in `DrawCtx` und wird erst neu berechnet, wenn sich
//! eines davon ändert (`Gx::vtx_gen`). Matrizen und Matrix-Indizes werden pro Vertex direkt gelesen.

use super::Gx;

/// Vertex im Clip-Raum (nach Beleuchtung und Texgen)
#[derive(Clone, Copy, Default)]
pub struct PV { pub clip: [f32; 4], pub c: [f32; 4], pub tc: [[f32; 2]; 8] }

/// Ein Vertex-Attribut: direkt im Strom (`off`) oder über einen Index ins RAM.
#[derive(Clone, Copy, Default)]
struct Attr { mode: u8, fmt: u8, n: u8, bytes: u8, off: usize, scale: f32, base: u32, stride: u32 }

#[derive(Clone, Copy, Default)]
struct Light { col: [f32; 4], cos: [f32; 3], dist: [f32; 3], pos: [f32; 3], dir: [f32; 3] }

/// Beleuchtung von Farbe (rgb) bzw. Alpha des Kanals 0
#[derive(Clone, Default)]
struct Chan { mat_vtx: bool, amb_vtx: bool, lit: bool, diffuse: u8, atten: bool, lights: Vec<Light> }

#[derive(Clone, Copy, Default)]
struct TexGen { skip: bool, row: u32, projective: bool, normalize: bool, post: usize }

#[derive(Clone, Default)]
pub struct DrawCtx {
    pub gen: u64,
    pub size: usize,
    has_pmi: bool,
    tmi_off: [u8; 8],          // Byte-Offset + 1, 0 = aus Register
    pos: Attr, nrm: Attr, col0: Attr, tex: [Attr; 8],
    pub ortho: bool,
    proj: [f32; 6],
    pub vp: [f32; 6],
    pub nchans: u32,
    mat: [f32; 4], amb: [f32; 4],
    chan: [Chan; 2],
    pub ntg: usize,
    dual: bool,
    tg: [TexGen; 8],
}

#[inline(always)] fn fw(v: u32) -> f32 { f32::from_bits(v) }
fn unpack(v: u32) -> [f32; 4] { [((v >> 24) & 255) as f32 / 255.0, ((v >> 16) & 255) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0] }
#[inline(always)] fn be16(s: &[u8], o: usize) -> u16 { u16::from_be_bytes([s[o], s[o + 1]]) }
#[inline(always)] fn be32(s: &[u8], o: usize) -> u32 { u32::from_be_bytes([s[o], s[o + 1], s[o + 2], s[o + 3]]) }

fn comp_bytes(fmt: u32) -> usize { match fmt { 0 | 1 => 1, 2 | 3 => 2, _ => 4 } }

impl Attr {
    #[inline(always)]
    fn src<'a>(&self, v: &'a [u8], ram: &'a [u8]) -> &'a [u8] {
        static ZEROS: [u8; 64] = [0; 64];
        let n = self.bytes as usize;
        let idx = match self.mode { 1 => return &v[self.off..self.off + n], 2 => v[self.off] as u32, _ => be16(v, self.off) as u32 };
        let o = (self.base.wrapping_add(idx * self.stride) & 0x01FF_FFFF) as usize;
        ram.get(o..o + n).unwrap_or(&ZEROS[..n])
    }
    #[inline(always)]
    fn read<const N: usize>(&self, v: &[u8], ram: &[u8]) -> [f32; N] {
        let mut o = [0f32; N];
        if self.mode == 0 { return o; }
        let s = self.src(v, ram); let n = (self.n as usize).min(N); let k = self.scale;
        match self.fmt {
            0 => for i in 0..n { o[i] = s[i] as f32 * k; },
            1 => for i in 0..n { o[i] = s[i] as i8 as f32 * k; },
            2 => for i in 0..n { o[i] = be16(s, 2 * i) as f32 * k; },
            3 => for i in 0..n { o[i] = be16(s, 2 * i) as i16 as f32 * k; },
            _ => for i in 0..n { o[i] = fw(be32(s, 4 * i)); },
        }
        o
    }
    #[inline(always)]
    fn color(&self, v: &[u8], ram: &[u8]) -> [f32; 4] {
        let s = self.src(v, ram);
        const K: f32 = 1.0 / 255.0;
        match self.fmt {
            0 => { let v = be16(s, 0) as u32; [((v >> 11) & 31) as f32 / 31.0, ((v >> 5) & 63) as f32 / 63.0, (v & 31) as f32 / 31.0, 1.0] }
            1 | 2 => [s[0] as f32 * K, s[1] as f32 * K, s[2] as f32 * K, 1.0],
            3 => { let v = be16(s, 0) as u32; [((v >> 12) & 15) as f32 / 15.0, ((v >> 8) & 15) as f32 / 15.0, ((v >> 4) & 15) as f32 / 15.0, (v & 15) as f32 / 15.0] }
            4 => { let v = ((s[0] as u32) << 16) | ((s[1] as u32) << 8) | s[2] as u32; [((v >> 18) & 63) as f32 / 63.0, ((v >> 12) & 63) as f32 / 63.0, ((v >> 6) & 63) as f32 / 63.0, (v & 63) as f32 / 63.0] }
            _ => [s[0] as f32 * K, s[1] as f32 * K, s[2] as f32 * K, s[3] as f32 * K],
        }
    }
}

impl DrawCtx {
    fn build(g: &Gx, vat: usize) -> DrawCtx {
        let (lo, hi) = (g.cp[0x50], g.cp[0x60]);
        let (a, b, c) = (g.cp[0x70 + vat], g.cp[0x80 + vat], g.cp[0x90 + vat]);
        let x = |i: usize| g.xf[i];
        let mut d = DrawCtx { gen: g.vtx_gen, size: g.vertex_size(vat), ..Default::default() };
        let mut off = 0usize;
        if lo & 1 != 0 { d.has_pmi = true; off += 1; }
        for t in 0..8 { if lo & (2 << t) != 0 { d.tmi_off[t] = off as u8 + 1; off += 1; } }
        // Belegung im Strom: Index (1/2 Byte, bei NBT mit drei Indizes dreifach) oder Daten
        let mut attr = |mode: u32, fmt: u32, n: usize, bytes: usize, direct: usize, shift: u32, arr: usize, idxn: usize| -> Attr {
            if mode == 0 { return Attr::default(); }
            let at = Attr { mode: mode as u8, fmt: fmt as u8, n: n as u8, bytes: bytes as u8, off, scale: 1.0 / (1u32 << shift) as f32, base: g.cp[0xA0 + arr], stride: g.cp[0xB0 + arr] };
            off += match mode { 1 => direct, 2 => idxn, _ => 2 * idxn };
            at
        };
        let pf = (a >> 1) & 7; let pn = if a & 1 != 0 { 3 } else { 2 };
        d.pos = attr((lo >> 9) & 3, pf, pn, pn * comp_bytes(pf), pn * comp_bytes(pf), (a >> 4) & 31, 0, 1);
        let nbt = (a >> 9) & 1 != 0;
        let (nf, nsh, nsz) = match (a >> 10) & 7 { 1 => (1, 6, 1usize), 3 => (3, 14, 2), _ => (4, 0, 4) };
        d.nrm = attr((lo >> 11) & 3, nf, 3, 3 * nsz, if nbt { 9 } else { 3 } * nsz, nsh, 1, if nbt && (a >> 31) != 0 { 3 } else { 1 });
        for ch in 0..2usize {
            let f = (a >> (14 + 4 * ch)) & 7; let n = match f { 0 | 3 => 2, 1 | 4 => 3, _ => 4 };
            let at = attr((lo >> (13 + 2 * ch)) & 3, f, 4, n, n, 0, 2 + ch, 1);
            if ch == 0 { d.col0 = at; }
        }
        for t in 0..8usize {
            let (cn, f, sh) = match t {
                0 => ((a >> 21) & 1, (a >> 22) & 7, (a >> 25) & 31),
                1 => (b & 1, (b >> 1) & 7, (b >> 4) & 31),
                2 => ((b >> 9) & 1, (b >> 10) & 7, (b >> 13) & 31),
                3 => ((b >> 18) & 1, (b >> 19) & 7, (b >> 22) & 31),
                4 => ((b >> 27) & 1, (b >> 28) & 7, (b >> 31) | ((c & 15) << 1)),
                5 => ((c >> 5) & 1, (c >> 6) & 7, (c >> 9) & 31),
                6 => ((c >> 14) & 1, (c >> 15) & 7, (c >> 18) & 31),
                _ => ((c >> 23) & 1, (c >> 24) & 7, (c >> 27) & 31),
            };
            let n = cn as usize + 1;
            d.tex[t] = attr((hi >> (2 * t)) & 3, f, n, n * comp_bytes(f), n * comp_bytes(f), sh, 4 + t, 1);
        }
        debug_assert_eq!(off, d.size);

        d.proj = std::array::from_fn(|i| fw(x(0x1020 + i)));
        d.ortho = x(0x1026) != 0;
        d.vp = std::array::from_fn(|i| fw(x(0x101A + i)));
        d.nchans = x(0x1009) & 3;
        d.amb = unpack(x(0x100A)); d.mat = unpack(x(0x100C));
        for part in 0..2 {
            let ctrl = x(if part == 0 { 0x100E } else { 0x1010 });
            let mask = ((ctrl >> 2) & 15) | (((ctrl >> 11) & 15) << 4);
            let lights = (0..8usize).filter(|n| mask & (1 << n) != 0).map(|n| {
                let l = |i: usize| fw(x(0x600 + n * 16 + i));
                Light { col: unpack(x(0x603 + n * 16)), cos: [l(4), l(5), l(6)], dist: [l(7), l(8), l(9)], pos: [l(10), l(11), l(12)], dir: [l(13), l(14), l(15)] }
            }).collect();
            d.chan[part] = Chan { mat_vtx: ctrl & 1 != 0, amb_vtx: ctrl & 0x40 != 0, lit: ctrl & 2 != 0, diffuse: ((ctrl >> 7) & 3) as u8, atten: ctrl & 0x600 == 0x600, lights };
        }
        d.ntg = ((x(0x103F) & 15) as usize).min(8);
        d.dual = x(0x1012) & 1 != 0;
        for t in 0..d.ntg {
            let info = x(0x1040 + t); let post = x(0x1050 + t);
            d.tg[t] = TexGen { skip: (info >> 4) & 7 != 0, row: (info >> 7) & 31, projective: (info >> 1) & 1 != 0, normalize: (post >> 8) & 1 != 0, post: 0x500 + (post & 0x3F) as usize * 4 };
        }
        d
    }

    #[inline(always)]
    fn light(&self, ch: &Chan, vc: &[f32; 4], ep: &[f32; 3], en: &[f32; 3]) -> [f32; 4] {
        let m = if ch.mat_vtx { *vc } else { self.mat };
        if !ch.lit { return m; }
        let mut acc = if ch.amb_vtx { *vc } else { self.amb };
        for li in &ch.lights {
            let lv = [li.pos[0] - ep[0], li.pos[1] - ep[1], li.pos[2] - ep[2]];
            let d2 = lv[0] * lv[0] + lv[1] * lv[1] + lv[2] * lv[2];
            let d = d2.sqrt().max(1e-12); let r = 1.0 / d;
            let l = [lv[0] * r, lv[1] * r, lv[2] * r];
            let dot = en[0] * l[0] + en[1] * l[1] + en[2] * l[2];
            let mut f = match ch.diffuse { 0 => 1.0, 1 => dot, _ => dot.max(0.0) };
            if ch.atten {
                let cosv = l[0] * li.dir[0] + l[1] * li.dir[1] + l[2] * li.dir[2];
                if cosv <= 0.0 { continue; }
                let num = (li.cos[0] + li.cos[1] * cosv + li.cos[2] * cosv * cosv).max(0.0);
                let den = li.dist[0] + li.dist[1] * d + li.dist[2] * d2;
                f *= if den.abs() > 1e-12 { num / den } else { 0.0 };
            }
            for k in 0..4 { acc[k] += li.col[k] * f; }
        }
        std::array::from_fn(|k| m[k] * acc[k].clamp(0.0, 1.0))
    }

    /// Ein Vertex. `mi` = Matrix-Indizes aus CP 0x30/0x40, `ntc` = Anzahl der vom TEV benutzten Texturkoordinaten.
    #[inline(always)]
    pub fn vertex(&self, xf: &[u32], ram: &[u8], v: &[u8], mi: (u32, u32), ntc: usize) -> PV {
        let pmi = if self.has_pmi { v[0] as usize & 0x3F } else { (mi.0 & 0x3F) as usize };
        let p: [f32; 3] = self.pos.read(v, ram);
        let m: &[u32; 12] = xf[pmi * 4..pmi * 4 + 12].try_into().unwrap();
        let ep: [f32; 3] = std::array::from_fn(|r| fw(m[r * 4]) * p[0] + fw(m[r * 4 + 1]) * p[1] + fw(m[r * 4 + 2]) * p[2] + fw(m[r * 4 + 3]));
        let q = &self.proj;
        let clip = if self.ortho { [q[0] * ep[0] + q[1], q[2] * ep[1] + q[3], q[4] * ep[2] + q[5], 1.0] }
            else { [q[0] * ep[0] + q[1] * ep[2], q[2] * ep[1] + q[3] * ep[2], q[4] * ep[2] + q[5], -ep[2]] };

        let nrm: [f32; 3] = self.nrm.read(v, ram);
        let mut col = [1.0f32; 4];
        if self.nchans > 0 {
            let vc = if self.col0.mode != 0 { self.col0.color(v, ram) } else { self.mat };
            let mut en = [0f32; 3];
            if self.nrm.mode != 0 && (self.chan[0].lit || self.chan[1].lit) {
                let h: &[u32; 9] = xf[0x400 + pmi * 3..0x400 + pmi * 3 + 9].try_into().unwrap();
                en = std::array::from_fn(|r| fw(h[r * 3]) * nrm[0] + fw(h[r * 3 + 1]) * nrm[1] + fw(h[r * 3 + 2]) * nrm[2]);
                let l = (en[0] * en[0] + en[1] * en[1] + en[2] * en[2]).sqrt();
                if l > 1e-12 { let r = 1.0 / l; en = [en[0] * r, en[1] * r, en[2] * r]; }
            }
            let c = self.light(&self.chan[0], &vc, &ep, &en);
            let a = self.light(&self.chan[1], &vc, &ep, &en);
            col = [c[0], c[1], c[2], a[3]];
        }

        let mut tc = [[0f32; 2]; 8];
        if self.ntg == 0 { for t in 0..ntc { tc[t] = self.tex[t].read(v, ram); } }
        for t in 0..self.ntg.min(ntc) {
            let g = &self.tg[t];
            if g.skip { continue; }
            let i: [f32; 3] = match g.row {
                0 => p, 1 => nrm, 2 => [col[0], col[1], 1.0],
                5..=12 => { let r: [f32; 2] = self.tex[(g.row - 5) as usize].read(v, ram); [r[0], r[1], 1.0] }
                _ => [0.0, 0.0, 1.0] };
            let tmi = if self.tmi_off[t] != 0 { v[self.tmi_off[t] as usize - 1] as u32 } else if t < 4 { mi.0 >> (6 + 6 * t) } else { mi.1 >> (6 * (t - 4)) } as usize & 0x3F;
            let m: &[u32; 12] = xf[tmi * 4..tmi * 4 + 12].try_into().unwrap();
            let dot = |r: usize| fw(m[r * 4]) * i[0] + fw(m[r * 4 + 1]) * i[1] + fw(m[r * 4 + 2]) * i[2] + fw(m[r * 4 + 3]);
            let mut o = [dot(0), dot(1), if g.projective { dot(2) } else { 1.0 }];
            if self.dual {
                if g.normalize { let l = (o[0] * o[0] + o[1] * o[1] + o[2] * o[2]).sqrt(); if l > 1e-12 { o = [o[0] / l, o[1] / l, o[2] / l]; } }
                let pr = |r: usize| { let f = |k: usize| fw(xf[g.post + r * 4 + k]); f(0) * o[0] + f(1) * o[1] + f(2) * o[2] + f(3) };
                o = [pr(0), pr(1), pr(2)];
            }
            tc[t] = if g.projective || self.dual { let q = if o[2].abs() > 1e-12 { o[2] } else { 1e-12 }; [o[0] / q, o[1] / q] } else { [o[0], o[1]] };
        }
        PV { clip, c: col, tc }
    }
}

impl Gx {
    /// Aktueller Vertex-Kontext für die Attributtabelle `vat` (nach Benutzung mit `put_ctx` zurückgeben).
    pub(super) fn take_ctx(&mut self, vat: usize) -> Box<DrawCtx> {
        match self.ctx[vat].take() {
            Some(c) if c.gen == self.vtx_gen => c,
            _ => Box::new(DrawCtx::build(self, vat)),
        }
    }
    pub(super) fn put_ctx(&mut self, vat: usize, c: Box<DrawCtx>) { self.ctx[vat] = Some(c); }
}
