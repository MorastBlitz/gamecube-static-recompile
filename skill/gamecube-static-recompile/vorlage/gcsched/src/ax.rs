//! AX-Mixer: führt die Kommandolisten aus, die das Spiel dem DSP schickt (Ersatz für das AX-Ucode).
//!
//! Ein Block umfasst 160 Samples (5 ms bei 32 kHz). Stimmen (Parameter-Blöcke, PB) liegen im RAM, ihre Samples im ARAM.
//! Busse: Main, Aux A, Aux B, jeweils Links/Rechts/Surround, als 32-Bit-Summen.
//! Feldreihenfolge und Mixer-Bits sind aus dem SDK-Code des Spiels abgelesen (0x800113C8 ff., 0x80011D0C ff.).

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::Mutex;

pub const BLOCK: usize = 160;
const MS: usize = 32;

// Wort-Offsets im PB
const NEXT: usize = 0; const SRC: usize = 4; const MIX: usize = 6; const STATE: usize = 7; const STREAM: usize = 8;
const VOL: usize = 9; const ITD: usize = 27; const UPD: usize = 34; const UPD_PTR: usize = 39; const DPOP: usize = 41;
const VE: usize = 50; const LOOP: usize = 55; const FMT: usize = 56; const LOOP_A: usize = 57; const END_A: usize = 59; const CUR_A: usize = 61;
const COEF: usize = 63; const GAIN: usize = 79; const PS: usize = 80; const YN1: usize = 81; const YN2: usize = 82;
const RATIO: usize = 83; const FRAC: usize = 85; const HIST: usize = 86; const L_PS: usize = 90; const L_YN1: usize = 91; const L_YN2: usize = 92;
const LPF: usize = 93;
const PB_WORDS: usize = 122;

/// (Bus, Bit "mischen", Bit "Rampe", Wort-Offset von Lautstärke/Delta, Wort-Offset des Depop-Werts)
const ROUTES: [(usize, u16, u16, usize, usize); 9] = [
    (0, 0x0001, 0x0008, VOL, DPOP), (1, 0x0002, 0x0008, VOL + 2, DPOP + 3),
    (3, 0x0010, 0x0040, VOL + 4, DPOP + 1), (4, 0x0020, 0x0040, VOL + 6, DPOP + 4),
    (6, 0x0200, 0x0800, VOL + 8, DPOP + 2), (7, 0x0400, 0x0800, VOL + 10, DPOP + 5),
    (8, 0x1000, 0x2000, VOL + 12, DPOP + 8), (2, 0x0004, 0x0008, VOL + 14, DPOP + 6), (5, 0x0080, 0x0100, VOL + 16, DPOP + 7),
];

/// Gast-Speicher (Big Endian); Zugriffe außerhalb lesen 0 bzw. werden verworfen.
pub struct Mem<'a> { pub ram: &'a mut [u8], pub aram: &'a [u8] }
impl Mem<'_> {
    fn off(a: u32) -> usize { (a & 0x01FF_FFFF) as usize }
    fn r16(&self, a: u32) -> u16 { let o = Self::off(a); self.ram.get(o..o + 2).map_or(0, |b| u16::from_be_bytes([b[0], b[1]])) }
    fn r32(&self, a: u32) -> u32 { (self.r16(a) as u32) << 16 | self.r16(a + 2) as u32 }
    fn w16(&mut self, a: u32, v: u16) { let o = Self::off(a); if let Some(b) = self.ram.get_mut(o..o + 2) { b.copy_from_slice(&v.to_be_bytes()); } }
    fn w32(&mut self, a: u32, v: u32) { self.w16(a, (v >> 16) as u16); self.w16(a + 2, v as u16); }
}

fn hl(w: &[u16], i: usize) -> u32 { (w[i] as u32) << 16 | w[i + 1] as u32 }
fn set_hl(w: &mut [u16], i: usize, v: u32) { w[i] = (v >> 16) as u16; w[i + 1] = v as u16; }

/// Nächstes Sample der Stimme (Accelerator des DSP): ADPCM, PCM16 oder PCM8, mit Schleife bzw. Ende.
fn next_sample(pb: &mut [u16; PB_WORDS], aram: &[u8]) -> i16 {
    if pb[STATE] != 1 { return 0; }
    let mut cur = hl(pb, CUR_A);
    let byte = |a: u32| aram.get(a as usize).copied().unwrap_or(0);
    let raw = match pb[FMT] {
        0 => {
            // Adressen in Nibbles; je 16 Nibbles beginnen mit einem Byte Predictor/Skalierung
            if cur & 15 == 0 { pb[PS] = byte(cur >> 1) as u16; cur += 2; }
            let b = byte(cur >> 1); let n = if cur & 1 == 0 { b >> 4 } else { b & 15 };
            let nib = ((n << 4) as i8 >> 4) as i32;
            let c = COEF + ((pb[PS] >> 4) & 7) as usize * 2;
            let v = ((nib << (pb[PS] & 15)) << 11) as i64 + 1024 + pb[c] as i16 as i64 * pb[YN1] as i16 as i64 + pb[c + 1] as i16 as i64 * pb[YN2] as i16 as i64;
            (v >> 11).clamp(-32768, 32767) as i16
        }
        f => {
            // PCM durchläuft im DSP denselben Filter mit Verstärkung (0x0A: 16 Bit, sonst 8 Bit)
            let x = if f == 0x0A { i16::from_be_bytes([byte(cur * 2), byte(cur * 2 + 1)]) as i64 } else { byte(cur) as i8 as i64 };
            let c = COEF + ((pb[PS] >> 4) & 7) as usize * 2;
            let v = x * pb[GAIN] as i16 as i64 + pb[c] as i16 as i64 * pb[YN1] as i16 as i64 + pb[c + 1] as i16 as i64 * pb[YN2] as i16 as i64;
            (if f == 0x0A { v >> 11 } else { v }).clamp(-32768, 32767) as i16
        }
    };
    pb[YN2] = pb[YN1]; pb[YN1] = raw as u16;
    if cur == hl(pb, END_A) {
        if pb[LOOP] != 0 {
            cur = hl(pb, LOOP_A); pb[PS] = pb[L_PS];
            if pb[STREAM] == 0 { pb[YN1] = pb[L_YN1]; pb[YN2] = pb[L_YN2]; }   // Streams laufen über die Naht weiter
        } else { pb[STATE] = 0; }
    } else { cur += 1; }
    set_hl(pb, CUR_A, cur);
    raw
}

/// 1 ms der Stimme mit Abtastratenwandlung.
fn resample(pb: &mut [u16; PB_WORDS], aram: &[u8]) -> [i32; MS] {
    let mut out = [0i32; MS];
    if pb[SRC] == 2 { for o in &mut out { *o = next_sample(pb, aram) as i32; } return out; }
    let ratio = hl(pb, RATIO); let mut frac = pb[FRAC] as u32;
    let mut h: [i16; 4] = std::array::from_fn(|i| pb[HIST + i] as i16);
    for o in &mut out {
        frac = frac.wrapping_add(ratio);
        for _ in 0..(frac >> 16).min(64) { h = [h[1], h[2], h[3], next_sample(pb, aram)]; }
        frac &= 0xFFFF;
        let [a, b, c, d] = h.map(|x| x as i32);
        *o = if pb[SRC] == 1 { c + (((d - c) as i64 * frac as i64) >> 16) as i32 } else {   // wie das Ucode (Dolphins HLE nimmt a, b)
            // Das Original nutzt eine 4-Punkt-Koeffiziententabelle im DSP-ROM; hier eine kubische Interpolation
            let t = frac as f32 / 65536.0; let (a, b, c, d) = (a as f32, b as f32, c as f32, d as f32);
            (b + 0.5 * t * (c - a + t * (2.0 * a - 5.0 * b + 4.0 * c - d + t * (3.0 * (b - c) + d - a)))).clamp(-32768.0, 32767.0) as i32
        };
    }
    pb[FRAC] = frac as u16;
    for i in 0..4 { pb[HIST + i] = h[i] as u16; }
    out
}

#[derive(Default)]
pub struct Seen { pub voices: u64, pub cmds: u64, pub src: u64, pub fmt: u64, pub itd: u64, pub lpf: u64 }

pub struct Ax { bus: [[i32; BLOCK]; 9], pub seen: Seen }

impl Ax {
    pub const fn new() -> Ax { Ax { bus: [[0; BLOCK]; 9], seen: Seen { voices: 0, cmds: 0, src: 0, fmt: 0, itd: 0, lpf: 0 } } }

    fn voice(&mut self, pb: &mut [u16; PB_WORDS], m: &Mem) {
        let mut upd = hl(pb, UPD_PTR);
        for ms in 0..BLOCK / MS {
            // Zeitgenaue Änderungen des Spiels: Paare (Wort-Offset, Wert)
            for _ in 0..pb[UPD + ms].min(64) {
                let (o, v) = (m.r16(upd) as usize, m.r16(upd + 2)); upd += 4;
                if let Some(w) = pb.get_mut(o) { *w = v; }
            }
            if pb[STATE] != 1 { continue; }
            if ms == 0 {
                self.seen.voices += 1; self.seen.src |= 1 << pb[SRC].min(7); self.seen.fmt |= 1 << (pb[FMT] & 31);
                self.seen.itd |= pb[ITD] as u64; self.seen.lpf |= pb[LPF] as u64;
            }
            let mut s = resample(pb, m.aram);
            let (mut vol, dv) = (pb[VE] as i32, pb[VE + 1] as i16 as i32);
            for x in &mut s { *x = (*x * vol) >> 15; vol = (vol + dv).clamp(0, 0xFFFF); }
            pb[VE] = vol as u16;
            if pb[LPF] == 1 {
                let (a0, b0) = (pb[LPF + 2] as i32, pb[LPF + 3] as i32); let mut y = pb[LPF + 1] as i16 as i32;
                for x in &mut s { y = ((*x * a0 + y * b0) >> 15).clamp(-32768, 32767); *x = y; }
                pb[LPF + 1] = y as u16;
            }
            let ctrl = pb[MIX];
            for (bus, on, ramp, v, dp) in ROUTES {
                if ctrl & on == 0 { continue; }
                let (mut vol, dv) = (pb[v] as i32, if ctrl & ramp != 0 { pb[v + 1] as i16 as i32 } else { 0 });
                let out = &mut self.bus[bus][ms * MS..(ms + 1) * MS]; let mut last = 0;
                for (o, x) in out.iter_mut().zip(&s) { last = (*x * vol) >> 15; *o += last; vol = (vol + dv).clamp(0, 0xFFFF); }
                pb[v] = vol as u16; pb[dp] = last as u16;
            }
        }
    }

    /// Bus-Startwerte: Beim Abschalten einer Stimme lässt das Spiel deren letzten Wert sanft auslaufen (kein Knacken).
    fn setup(&mut self, a: u32, m: &Mem) {
        for (i, b) in self.bus.iter_mut().enumerate() {
            let p = a + 6 * i as u32; let mut v = m.r32(p) as i32; let d = m.r16(p + 4) as i16 as i32;
            if v == 0 { b.fill(0); } else { for o in b { v = v.wrapping_add(d); *o = v; } }
        }
    }

    pub fn run(&mut self, list: u32, m: &mut Mem) {
        let mut p = list;
        macro_rules! word { () => {{ let v = m.r16(p); p += 2; v }} }
        macro_rules! addr { () => {{ let v = m.r32(p); p += 4; v }} }
        let mut pbs = 0u32;
        for _ in 0..64 {
            let op = word!();
            self.seen.cmds |= 1 << op.min(63);
            match op {
                0x00 => { let a = addr!(); self.setup(a, m); }
                0x02 => pbs = addr!(),
                0x03 => {
                    let mut a = pbs;
                    for _ in 0..128 {
                        if a & 0x01FF_FFFF == 0 { break; }
                        let mut pb: [u16; PB_WORDS] = std::array::from_fn(|i| m.r16(a + 2 * i as u32));
                        if pb[STATE] == 1 || pb[UPD..UPD + 5].iter().any(|&n| n != 0) {
                            let next = hl(&pb, NEXT);
                            self.voice(&mut pb, m);
                            for (i, w) in pb.iter().enumerate().skip(4) { m.w16(a + 2 * i as u32, *w); }
                            a = next;
                        } else { a = hl(&pb, NEXT); }
                    }
                }
                0x04 | 0x05 => {
                    // Aux-Bus ans Spiel geben (dort läuft der Hall) und dessen Ergebnis des vorigen Blocks dazumischen
                    let (w, r) = (addr!(), addr!()); let first = if op == 4 { 3 } else { 6 };
                    for ch in 0..3 { self.upload(first + ch, w + (4 * BLOCK * ch) as u32, m); }
                    self.add_aux(r, m);
                }
                0x07 | 0x11 => {
                    let a = addr!();
                    for i in 0..BLOCK { let v = m.r32(a + 4 * i as u32) as i32; self.bus[0][i] += if op == 7 { v } else { v.wrapping_neg() }; self.bus[1][i] += v; }
                }
                0x09 => { let r = addr!(); self.add_aux(r, m); }
                0x0D => p = addr!(),
                0x10 => {
                    // Pro Logic II: hintere Kanäle (Aux B L/R) ablegen und die des vorigen Blocks gegenphasig auf Main mischen
                    let (w, r) = (addr!(), addr!());
                    for ch in 0..2 { self.upload(6 + ch, w + (4 * BLOCK * ch) as u32, m); }
                    for i in 0..BLOCK as u32 {
                        let (l, rr) = (m.r32(r + 4 * i) as i32, m.r32(r + 4 * (BLOCK as u32 + i)) as i32); let i = i as usize;
                        self.bus[0][i] = self.bus[0][i].wrapping_add(l); self.bus[1][i] = self.bus[1][i].wrapping_sub(rr);
                    }
                }
                0x13 => {
                    // Vierkanaliger Hall: Aux A L/R/S und Aux B S hoch; zurück auf Main L/R und hinten (Aux B) L/R
                    let (wa, wb) = (addr!(), addr!());
                    for ch in 0..3 { self.upload(3 + ch, wa + (4 * BLOCK * ch) as u32, m); }
                    self.upload(8, wb, m);
                    for bus in [0, 1, 6, 7] { let r = addr!(); self.mix_in(bus, r, m); }
                }
                0x12 => p += 8,   // Kompressor (Schwelle, Blockzahl, Tabelle); das Spiel schickt ihn nur in den ersten zwei Listen
                0x0E => {
                    let (sur, lr) = (addr!(), addr!());
                    for i in 0..BLOCK {
                        m.w32(sur + 4 * i as u32, self.bus[2][i] as u32);
                        let c = |v: i32| v.clamp(-32768, 32767) as i16 as u16;
                        m.w16(lr + 4 * i as u32, c(self.bus[1][i])); m.w16(lr + 4 * i as u32 + 2, c(self.bus[0][i]));   // Rechts zuerst
                    }
                }
                0x0F => return,
                _ => {
                    static N: AtomicU64 = AtomicU64::new(0);
                    if N.fetch_add(1, Relaxed) < 8 { let w: Vec<String> = (0..32).map(|i| format!("{:04X}", m.r16(list + 2 * i))).collect(); eprintln!("[AX] unbekanntes Kommando {op:#04x} in Liste {list:08X}: {}", w.join(" ")); }
                    return;
                }
            }
        }
    }

    fn upload(&self, bus: usize, w: u32, m: &mut Mem) { for i in 0..BLOCK { m.w32(w + 4 * i as u32, self.bus[bus][i] as u32); } }
    fn mix_in(&mut self, bus: usize, r: u32, m: &Mem) { for i in 0..BLOCK { self.bus[bus][i] = self.bus[bus][i].wrapping_add(m.r32(r + 4 * i as u32) as i32); } }
    fn add_aux(&mut self, r: u32, m: &Mem) { for ch in 0..3 { self.mix_in(ch, r + (4 * BLOCK * ch) as u32, m); } }
}

static AX: Mutex<Ax> = Mutex::new(Ax::new());

/// Führt die Kommandoliste `list` aus (Gast-Adresse).
#[no_mangle]
pub unsafe extern "C" fn gcax_run(list: u32, ram: *mut u8, ram_len: usize, aram: *const u8, aram_len: usize) {
    let mut m = Mem { ram: std::slice::from_raw_parts_mut(ram, ram_len), aram: std::slice::from_raw_parts(aram, aram_len) };
    let mut ax = AX.lock().unwrap();
    let t = std::time::Instant::now();
    ax.run(list, &mut m);
    if crate::gx_flag("GC_AXLOG") {
        static N: AtomicU64 = AtomicU64::new(0); static NS: AtomicU64 = AtomicU64::new(0);
        NS.fetch_add(t.elapsed().as_nanos() as u64, Relaxed);
        if N.fetch_add(1, Relaxed) % 1000 == 999 {
            let s = std::mem::take(&mut ax.seen);
            eprintln!("[AX] {:.1} Stimmen/Block, {:.0} us/Block, Kommandos {:#x} SRC-Arten {:#x} Formate {:#x} ITD {:#x} LPF {:#x}, {} Tonaussetzer", s.voices as f64 / 1000.0, NS.swap(0, Relaxed) as f64 / 1e6, s.cmds, s.src, s.fmt, s.itd, s.lpf, crate::audio::take_underruns());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: u32 = 0x1000; const PBA: u32 = 0x2000; const OUT: u32 = 0x4000; const ZERO: u32 = 0x8000;

    struct Rig { ram: Vec<u8>, aram: Vec<u8>, ax: Ax }
    impl Rig {
        fn new() -> Rig {
            let mut r = Rig { ram: vec![0; 0x10000], aram: vec![0; 0x10000], ax: Ax::new() };
            let l: [u16; 15] = [0, 0, ZERO as u16, 2, 0, PBA as u16, 3, 0x0E, 0, 0x6000, 0, OUT as u16, 0x0F, 0, 0];
            for (i, v) in l.iter().enumerate() { r.w(LIST + 2 * i as u32, *v); }
            for (o, v) in [(STATE, 1), (SRC, 2), (MIX, 3), (VOL, 0x7FFF), (VOL + 2, 0x4000), (VE, 0x7FFF), (FMT, 0x0A), (GAIN, 0x800), (END_A + 1, 0x7FF)] { r.pb(o, v); }
            r
        }
        fn w(&mut self, a: u32, v: u16) { self.ram[a as usize..a as usize + 2].copy_from_slice(&v.to_be_bytes()); }
        fn pb(&mut self, o: usize, v: u16) { self.w(PBA + 2 * o as u32, v); }
        fn get(&self, a: u32) -> i16 { i16::from_be_bytes([self.ram[a as usize], self.ram[a as usize + 1]]) }
        fn run(&mut self) -> Vec<(i16, i16)> {
            self.ax.run(LIST, &mut Mem { ram: &mut self.ram, aram: &self.aram });
            (0..BLOCK as u32).map(|i| (self.get(OUT + 4 * i + 2), self.get(OUT + 4 * i))).collect()
        }
        fn pcm(&mut self, i: usize, v: i16) { self.aram[2 * i..2 * i + 2].copy_from_slice(&v.to_be_bytes()); }
    }

    #[test] fn pcm16_routes_left_and_right() {
        let mut r = Rig::new();
        for i in 0..400 { r.pcm(i, i as i16 * 16); }
        let o = r.run();
        assert!((o[100].0 - 1600).abs() <= 2 && (o[100].1 - 800).abs() <= 2, "{:?}", o[100]);
        assert!((r.run()[0].0 - 2560).abs() <= 2);   // zweiter Block schließt nahtlos an
    }
    #[test] fn voice_stops_at_end_or_loops() {
        let mut r = Rig::new(); for i in 0..400 { r.pcm(i, 1000); }
        r.pb(END_A + 1, 49);
        let o = r.run(); assert!(o[49].0 > 990 && o[50].0 == 0); assert_eq!(r.get(PBA + 2 * STATE as u32), 0);
        let mut r = Rig::new(); for i in 0..50 { r.pcm(i, i as i16 * 100); }
        r.pb(END_A + 1, 49); r.pb(LOOP, 1); r.pb(LOOP_A + 1, 10);
        let o = r.run(); assert!((o[50].0 - 1000).abs() <= 2 && (o[90].0 - 1000).abs() <= 2); assert_eq!(r.get(PBA + 2 * STATE as u32), 1);
    }
    #[test] fn linear_resampling_halves_pitch() {
        let mut r = Rig::new(); for i in 0..400 { r.pcm(i, i as i16 * 100); }
        r.pb(SRC, 1); r.pb(RATIO + 1, 0x8000);
        let o = r.run(); let d: Vec<i16> = o[10..60].windows(2).map(|w| w[1].0 - w[0].0).collect();
        assert!(d.iter().all(|x| (x - 50).abs() <= 1), "{d:?}");
    }
    #[test] fn adpcm_decodes_header_and_nibbles() {
        // Koeffizienten 0: Ausgabe = Nibble << Skalierung
        let mut r = Rig::new(); r.pb(FMT, 0); r.pb(END_A + 1, 0xFFF);
        for f in 0..32 { r.aram[f * 8] = 0x08; for k in 1..8 { r.aram[f * 8 + k] = 0x1F; } }
        let o = r.run();
        // Toleranz 2: zwei Lautstärkestufen mit 0x7FFF runden je einmal ab
        assert!((o[0].0 - 256).abs() <= 2 && (o[1].0 + 256).abs() <= 2 && (o[14].0 - 256).abs() <= 2, "{:?}", &o[..16]);
    }
    #[test] fn volume_ramp_and_timed_update() {
        let mut r = Rig::new(); for i in 0..400 { r.pcm(i, 10000); }
        r.pb(MIX, 1 | 8); r.pb(VOL, 0); r.pb(VOL + 1, 100);
        r.pb(UPD + 2, 1); r.pb(UPD_PTR + 1, 0x3000); r.w(0x3000, STATE as u16); r.w(0x3002, 0);   // nach 2 ms abschalten
        let o = r.run(); assert!(o[63].0 > o[32].0 && o[32].0 > 0 && o[64].0 == 0);
    }
}
