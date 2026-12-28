//! Übersetzung einer TEV-Konfiguration in einen WGSL-Fragment-Shader samt Uniform-Daten und Cache-Schlüssel.

use super::*;
use std::hash::{Hash, Hasher};

fn f(v: f32) -> String { format!("{:?}", v) }

impl TevSetup {
    /// Schlüssel aller shaderrelevanten Einstellungen (ohne Konstanten/Register, die als Uniform kommen).
    pub fn gpu_key(&self) -> u64 { self.gc().0 }
    pub fn gpu_uniforms(&self) -> [f32; 72] { self.gc().1 }
    fn gc(&self) -> &(u64, [f32; 72]) { self.gcache.get_or_init(|| (self.gpu_key_calc(), self.gpu_uniforms_calc())) }

    fn gpu_key_calc(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for s in &self.stages { (s.c, s.a, s.map, s.coord, s.tex_en, s.ras_chan, s.ksel_c, s.ksel_a).hash(&mut h); }
        (self.stages.len(), self.acomp, self.fog_on, (self.fog[3] >> 20) & 15, self.swaps).hash(&mut h);
        h.finish()
    }

    /// Uniform-Block (72 Floats): regs, konst, su, texsz, fogp, fogc
    fn gpu_uniforms_calc(&self) -> [f32; 72] {
        let mut u = [0f32; 72];
        for i in 0..4 { for k in 0..4 { u[i * 4 + k] = self.regs[i][k]; u[16 + i * 4 + k] = self.konst[i][k]; } }
        for i in 0..8 { u[32 + (i / 2) * 4 + (i % 2) * 2] = self.su[i][0]; u[32 + (i / 2) * 4 + (i % 2) * 2 + 1] = self.su[i][1]; }
        for i in 0..8 {
            let d = self.maps.get(i).map(|m| m.dims).unwrap_or([1.0, 1.0]);
            u[48 + (i / 2) * 4 + (i % 2) * 2] = d[0]; u[48 + (i / 2) * 4 + (i % 2) * 2 + 1] = d[1];
        }
        let fl = |v: u32| f32::from_bits(((v >> 19) & 1) << 31 | ((v >> 11) & 0xFF) << 23 | (v & 0x7FF) << 12);
        u[64] = fl(self.fog[0]); u[65] = (self.fog[1] & 0xFF_FFFF) as f32; u[66] = (self.fog[2] & 31) as f32; u[67] = fl(self.fog[3]);
        u[68] = self.fog_color[0]; u[69] = self.fog_color[1]; u[70] = self.fog_color[2];
        u
    }

    pub fn gen_wgsl(&self) -> String {
        let mut w = String::with_capacity(8192);
        w.push_str(r#"
struct U { regs: array<vec4<f32>,4>, konst: array<vec4<f32>,4>, su: array<vec4<f32>,4>, tsz: array<vec4<f32>,4>, fogp: vec4<f32>, fogc: vec4<f32> };
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var t0: texture_2d<f32>;
@group(0) @binding(2) var t1: texture_2d<f32>;
@group(0) @binding(3) var t2: texture_2d<f32>;
@group(0) @binding(4) var t3: texture_2d<f32>;
@group(0) @binding(5) var t4: texture_2d<f32>;
@group(0) @binding(6) var t5: texture_2d<f32>;
@group(0) @binding(7) var t6: texture_2d<f32>;
@group(0) @binding(8) var t7: texture_2d<f32>;
@group(0) @binding(9) var s0: sampler;
@group(0) @binding(10) var s1: sampler;
@group(0) @binding(11) var s2: sampler;
@group(0) @binding(12) var s3: sampler;
@group(0) @binding(13) var s4: sampler;
@group(0) @binding(14) var s5: sampler;
@group(0) @binding(15) var s6: sampler;
@group(0) @binding(16) var s7: sampler;
"#);
        let list = |f: &dyn Fn(usize) -> String| -> String { (0..self.ntc).map(|i| f(i)).collect() };
        w.push_str(&format!("struct VIn {{ @location(0) pos: vec4<f32>, @location(1) col: vec4<f32>{} }};\n", list(&|i| format!(", @location({}) tc{}: vec2<f32>", i + 2, i))));
        w.push_str(&format!("struct VOut {{ @builtin(position) p: vec4<f32>, @location(0) col: vec4<f32>{} }};\n", list(&|i| format!(", @location({}) tc{}: vec2<f32>", i + 1, i))));
        w.push_str(&format!("@vertex fn vs(i: VIn) -> VOut {{ var o: VOut; o.p = i.pos; o.col = i.col;{} return o; }}\n", list(&|i| format!(" o.tc{0} = i.tc{0};", i))));
        w.push_str(r#"fn q8(x: f32) -> u32 { return u32(clamp(x, 0.0, 1.0) * 255.0 + 0.5); }
@fragment fn fs(in: VOut) -> @location(0) vec4<f32> {
  var prev = u.regs[0]; var r0 = u.regs[1]; var r1 = u.regs[2]; var r2 = u.regs[3];
"#);
        let sw = |t: usize| -> String { let l = ['x', 'y', 'z', 'w']; (0..4).map(|k| l[self.swaps[t][k] & 3]).collect() };
        let regn = ["prev", "r0", "r1", "r2"];
        for (i, st) in self.stages.iter().enumerate() {
            w.push_str(&format!("  {{ // Stufe {}\n", i));
            // Textur
            if st.tex_en && st.map < 8 {
                let c = st.coord.min(7);
                let tcv = format!("in.tc{}", c);
                let su = format!("u.su[{}].{}", c / 2, if c % 2 == 0 { "xy" } else { "zw" });
                let ts = format!("u.tsz[{}].{}", st.map / 2, if st.map % 2 == 0 { "xy" } else { "zw" });
                w.push_str(&format!("    let tx = textureSampleLevel(t{m}, s{m}, {tc} * {su} / {ts}, 0.0).{sw};\n", m = st.map, tc = tcv, su = su, ts = ts, sw = sw(((st.a >> 2) & 3) as usize)));
            } else { w.push_str("    let tx = vec4<f32>(0.0);\n"); }
            let texc = "tx.xyz"; let texa = "tx.w";
            if st.ras_chan <= 1 { w.push_str(&format!("    let rs = in.col.{};\n", sw((st.a & 3) as usize))); } else { w.push_str("    let rs = vec4<f32>(0.0);\n"); }
            // Konstanten
            let kc = |sel: u32| -> String { match sel {
                0..=7 => format!("vec3<f32>({})", f(konst_frac(sel))),
                12..=15 => format!("u.konst[{}].xyz", sel - 12),
                16..=19 => format!("vec3<f32>(u.konst[{}].x)", sel - 16),
                20..=23 => format!("vec3<f32>(u.konst[{}].y)", sel - 20),
                24..=27 => format!("vec3<f32>(u.konst[{}].z)", sel - 24),
                28..=31 => format!("vec3<f32>(u.konst[{}].w)", sel - 28),
                _ => "vec3<f32>(1.0)".into() } };
            let ka = |sel: u32| -> String { match sel {
                0..=7 => f(konst_frac(sel)),
                16..=19 => format!("u.konst[{}].x", sel - 16),
                20..=23 => format!("u.konst[{}].y", sel - 20),
                24..=27 => format!("u.konst[{}].z", sel - 24),
                28..=31 => format!("u.konst[{}].w", sel - 28),
                _ => "1.0".into() } };
            let carg = |i: u32| -> String { match i {
                0 => "prev.xyz".into(), 1 => "vec3<f32>(prev.w)".into(), 2 => "r0.xyz".into(), 3 => "vec3<f32>(r0.w)".into(),
                4 => "r1.xyz".into(), 5 => "vec3<f32>(r1.w)".into(), 6 => "r2.xyz".into(), 7 => "vec3<f32>(r2.w)".into(),
                8 => texc.into(), 9 => format!("vec3<f32>({})", texa), 10 => "rs.xyz".into(), 11 => "vec3<f32>(rs.w)".into(),
                12 => "vec3<f32>(1.0)".into(), 13 => "vec3<f32>(0.5)".into(), 14 => kc(st.ksel_c), _ => "vec3<f32>(0.0)".into() } };
            let aarg = |i: u32| -> String { match i { 0 => "prev.w".into(), 1 => "r0.w".into(), 2 => "r1.w".into(), 3 => "r2.w".into(), 4 => texa.into(), 5 => "rs.w".into(), 6 => ka(st.ksel_a), _ => "0.0".into() } };
            let c = st.c; let al = st.a;
            let (d, cc, b, a) = (c & 15, (c >> 4) & 15, (c >> 8) & 15, (c >> 12) & 15);
            let clampc = (c >> 19) & 1 != 0;
            let dest = ((c >> 22) & 3) as usize;
            w.push_str(&format!("    let ca = {}; let cb = {}; let cc = {}; let cd = {};\n", carg(a), carg(b), carg(cc), carg(d)));
            if (c >> 16) & 3 == 3 {
                let sel = (c >> 20) & 3; let eq = (c >> 18) & 1 != 0;
                let op = if eq { "==" } else { ">" };
                w.push_str("    let xa = vec3<u32>(q8(ca.x), q8(ca.y), q8(ca.z)); let xb = vec3<u32>(q8(cb.x), q8(cb.y), q8(cb.z));\n");
                let cond = match sel {
                    0 => format!("vec3<bool>(xa.x {op} xb.x)", op = op),
                    1 => format!("vec3<bool>(((xa.y << 8u) | xa.x) {op} ((xb.y << 8u) | xb.x))", op = op),
                    2 => format!("vec3<bool>(((xa.z << 16u) | (xa.y << 8u) | xa.x) {op} ((xb.z << 16u) | (xb.y << 8u) | xb.x))", op = op),
                    _ => format!("vec3<bool>(xa.x {op} xb.x, xa.y {op} xb.y, xa.z {op} xb.z)", op = op) };
                w.push_str(&format!("    var co = cd + select(vec3<f32>(0.0), cc, {});\n", cond));
            } else {
                let bias = match (c >> 16) & 3 { 1 => 0.5, 2 => -0.5, _ => 0.0 };
                let sub = (c >> 18) & 1 != 0;
                let scale = match (c >> 20) & 3 { 1 => 2.0, 2 => 4.0, 3 => 0.5, _ => 1.0 };
                w.push_str(&format!("    var co = (cd + {}mix(ca, cb, cc) + vec3<f32>({})) * {};\n", if sub { "-" } else { "" }, f(bias), f(scale)));
            }
            if clampc { w.push_str("    co = clamp(co, vec3<f32>(0.0), vec3<f32>(1.0));\n"); }
            let (ad, ac, ab, aa) = ((al >> 4) & 7, (al >> 7) & 7, (al >> 10) & 7, (al >> 13) & 7);
            let aclamp = (al >> 19) & 1 != 0; let adest = ((al >> 22) & 3) as usize;
            if (al >> 16) & 3 == 3 {
                let op = if (al >> 18) & 1 != 0 { "==" } else { ">" };
                w.push_str(&format!("    var ao = {} + select(0.0, {}, q8({}) {} q8({}));\n", aarg(ad), aarg(ac), aarg(aa), op, aarg(ab)));
            } else {
                let abias = match (al >> 16) & 3 { 1 => 0.5, 2 => -0.5, _ => 0.0 };
                let asub = (al >> 18) & 1 != 0;
                let ascale = match (al >> 20) & 3 { 1 => 2.0, 2 => 4.0, 3 => 0.5, _ => 1.0 };
                w.push_str(&format!("    var ao = ({} + {}mix({}, {}, {}) + {}) * {};\n", aarg(ad), if asub { "-" } else { "" }, aarg(aa), aarg(ab), aarg(ac), f(abias), f(ascale)));
            }
            if aclamp { w.push_str("    ao = clamp(ao, 0.0, 1.0);\n"); }
            w.push_str(&format!("    {n} = vec4<f32>(co, {n}.w);\n    {m} = vec4<f32>({m}.xyz, ao);\n", n = regn[dest], m = regn[adest]));
            w.push_str("  }\n");
        }
        w.push_str("  var o = clamp(prev, vec4<f32>(0.0), vec4<f32>(1.0));\n");
        // Alpha-Test
        let ar = self.acomp;
        let (ref0, ref1) = (ar & 0xFF, (ar >> 8) & 0xFF);
        let (c0, c1, lg) = ((ar >> 16) & 7, (ar >> 19) & 7, (ar >> 22) & 3);
        if !(c0 == 7 && c1 == 7 && lg == 0) {
            let cmpf = |c: u32, r: u32| -> String { match c { 0 => "false".into(), 1 => format!("av < {}u", r), 2 => format!("av == {}u", r), 3 => format!("av <= {}u", r), 4 => format!("av > {}u", r), 5 => format!("av != {}u", r), 6 => format!("av >= {}u", r), _ => "true".into() } };
            w.push_str("  let av = q8(o.w);\n");
            w.push_str(&format!("  let t0 = {}; let t1 = {};\n", cmpf(c0, ref0), cmpf(c1, ref1)));
            let pass = match lg { 0 => "t0 && t1", 1 => "t0 || t1", 2 => "t0 != t1", _ => "t0 == t1" };
            w.push_str(&format!("  if (!({})) {{ discard; }}\n", pass));
        }
        // Nebel
        if self.fog_on {
            let fsel = (self.fog[3] >> 21) & 7; let proj = (self.fog[3] >> 20) & 1 != 0;
            w.push_str("  let z24 = in.p.z * 16777215.0;\n");
            if !proj { w.push_str("  let den = u.fogp.y - floor(z24 / exp2(u.fogp.z));\n  var ze = 0.0; if (abs(den) > 0.000001) { ze = u.fogp.x / den; }\n"); }
            else { w.push_str("  let ze = u.fogp.x * (z24 / 16777215.0);\n"); }
            w.push_str("  var fg = clamp(ze - u.fogp.w, 0.0, 1.0);\n");
            match fsel {
                4 => w.push_str("  fg = 1.0 - exp2(-8.0 * fg);\n"),
                5 => w.push_str("  fg = 1.0 - exp2(-8.0 * fg * fg);\n"),
                6 => w.push_str("  fg = 1.0 - fg; fg = 1.0 - exp2(-8.0 * fg);\n"),
                7 => w.push_str("  fg = 1.0 - fg; fg = 1.0 - exp2(-8.0 * fg * fg);\n"),
                _ => {} }
            w.push_str("  o = vec4<f32>(mix(o.xyz, u.fogc.xyz, clamp(fg, 0.0, 1.0)), o.w);\n");
        }
        w.push_str("  return o;\n}\n");
        w
    }
}
