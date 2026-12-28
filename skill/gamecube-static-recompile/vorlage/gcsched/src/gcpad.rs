//! Zeichnung eines GameCube-Controllers für die Belegungsseite. Alle Maße in halben Controllerbreiten: x -1..1 nach rechts, y nach unten.

use crate::canvas::Image;

/// Was gerade gedrückt und ausgewählt ist. Reihenfolge der Tasten wie `ui::ACTIONS`: A B X Y Start Z L R, Steuerkreuz hoch runter links rechts.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct State { pub down: u16, pub stick: [i8; 2], pub c: [i8; 2], pub sel: Option<usize> }
pub const STICK: usize = 12;
pub const CSTICK: usize = 13;
pub const BOTH: usize = 14;   // beide Sticks (Totzone)
/// Mitte jeder Taste und beider Sticks
pub const AT: [[f32; 2]; 14] = [[0.60, -0.16], [0.385, -0.01], [0.823, -0.18], [0.58, -0.384], [0.0, -0.16], [0.62, -0.548], [-0.63, -0.575], [0.63, -0.60],
    [-0.30, 0.175], [-0.30, 0.325], [-0.375, 0.25], [-0.225, 0.25], [-0.60, -0.16], [0.30, 0.25]];
/// Höhe der Zeichnung im Verhältnis zur Breite
pub const ASPECT: f32 = 0.70;
pub const HALF: f32 = 1.03;   // halbe Breite der Zeichnung

type V = [f32; 2];
fn sub(a: V, b: V) -> V { [a[0] - b[0], a[1] - b[1]] }
fn len(a: V) -> f32 { (a[0] * a[0] + a[1] * a[1]).sqrt() }
fn disc(p: V, c: V, r: f32) -> f32 { len(sub(p, c)) - r }
fn rbox(p: V, c: V, h: V, r: f32) -> f32 { let q = [(p[0] - c[0]).abs() - h[0] + r, (p[1] - c[1]).abs() - h[1] + r]; len([q[0].max(0.0), q[1].max(0.0)]) + q[0].max(q[1]).min(0.0) - r }
fn smin(a: f32, b: f32, k: f32) -> f32 { let h = (k - (a - b).abs()).max(0.0) / k; a.min(b) - h * h * k * 0.25 }
/// Griff: Strecke von a nach b, deren Dicke sich von ra auf rb ändert
fn grip(p: V, a: V, b: V, ra: f32, rb: f32) -> f32 {
    let (d, q) = (sub(b, a), sub(p, a)); let h = len(d); let q = [(q[0] * d[1] - q[1] * d[0]).abs() / h, (q[0] * d[0] + q[1] * d[1]) / h];
    let s = (ra - rb) / h; let c = (1.0 - s * s).sqrt(); let k = q[1] * c - q[0] * s;
    if k < 0.0 { len(q) - ra } else if k > c * h { len([q[0], q[1] - h]) - rb } else { q[0] * c + q[1] * s - ra }
}
/// Bogenstück um `c`, Winkel `mid` ± `half` (0 = rechts, im Uhrzeigersinn): die nierenförmigen Tasten X und Y
fn arc(p: V, c: V, r: f32, mid: f32, half: f32, thick: f32) -> f32 {
    let q = sub(p, c); let (s, k) = mid.sin_cos(); let q = [q[0] * k + q[1] * s, (q[1] * k - q[0] * s).abs()];
    let (s, k) = half.sin_cos();
    (if q[1] * k > q[0] * s { len(sub(q, [r * k, r * s])) } else { (len(q) - r).abs() }) - thick
}
fn oct(p: V, c: V, r: f32) -> f32 { let q = sub(p, c); let (x, y) = (q[0].abs(), q[1].abs()); (x.max(y)).max((x + y) * 0.7071) - r }

fn body(p: V) -> f32 {
    let p = [p[0].abs(), p[1]];   // beide Hälften gleich
    let mut d = smin(disc(p, [0.60, -0.17], 0.355), rbox(p, [0.0, -0.21], [0.55, 0.20], 0.10), 0.10);
    d = smin(d, grip(p, [0.70, 0.02], [0.80, 0.53], 0.235, 0.125), 0.07);
    smin(d, disc(p, [0.30, 0.25], 0.205), 0.07)
}
/// Umriss einer Taste oder eines Sticks
fn shape(i: usize, p: V) -> f32 {
    let c = AT[i];
    match i {
        0 => disc(p, c, 0.135), 1 => disc(p, c, 0.075),
        2 => arc(p, AT[0], 0.224, -0.09, 0.50, 0.055), 3 => arc(p, AT[0], 0.224, -1.66, 0.50, 0.055),
        4 => disc(p, c, 0.036), 5 => rbox(p, c, [0.185, 0.028], 0.024), 6 | 7 => rbox(p, c, [0.185, 0.075], 0.060),
        8 | 9 => rbox(p, [c[0], c[1] - 0.004 * (if i == 8 { 1.0 } else { -1.0 })], [0.038, 0.040], 0.012), 10 | 11 => rbox(p, c, [0.040, 0.038], 0.012),
        12 => oct(p, c, 0.185), _ => oct(p, c, 0.135),
    }
}

struct Px { c: [f32; 3], aa: f32 }
impl Px {
    fn over(&mut self, col: [f32; 3], a: f32) { let a = a.clamp(0.0, 1.0); for k in 0..3 { self.c[k] += (col[k] - self.c[k]) * a; } }
    fn cover(&self, d: f32) -> f32 { (0.5 - d / self.aa).clamp(0.0, 1.0) }
    fn mul(&mut self, k: f32) { for v in &mut self.c { *v *= k; } }
    /// Gewölbter Knopf mit Schlagschatten; Licht von oben
    fn knob(&mut self, p: V, f: &dyn Fn(V) -> f32, base: [f32; 3], bevel: f32, lit: bool) {
        let d = f(p); if d > 0.04 { return; }
        if d > -self.aa { self.mul(1.0 - 0.45 * (1.0 - f([p[0], p[1] - 0.012]).max(0.0) / 0.028).clamp(0.0, 1.0)); }   // weiter innen verdeckt ihn der Knopf
        if d > self.aa { return; }
        let edge = (1.0 + d / bevel).clamp(0.0, 1.0); let mut l = 1.0;
        if edge > 0.0 { let e = 0.004; l += 0.42 * (f([p[0], p[1] - e]) - f([p[0], p[1] + e])) / (2.0 * e) * edge * edge; }   // Kante zeigt nach oben: heller
        let mut b = base; if lit { l += 0.12; for v in &mut b { *v += (1.0 - *v) * 0.50; } }
        self.over(b.map(|v| v * l), self.cover(d));
    }
    /// Stick: achteckige Führung, darin die Kappe mit Rillen
    fn stick(&mut self, p: V, i: usize, cap: f32, col: [f32; 3], off: V) {
        let (c, g) = (AT[i], shape(i, p)); if g > 0.03 { return; }
        let q = sub(p, c);
        self.over([0.80, 0.80, 0.84].map(|v| v * (0.95 + 1.1 * q[1])), 0.55 * self.cover(g - 0.010) * (1.0 - self.cover(g)));     // heller Rand
        self.over([0.10, 0.09, 0.15].map(|v| v * (1.0 + 2.2 * q[1])), self.cover(g));
        let c = [c[0] + off[0], c[1] + off[1]]; let r = len(sub(p, c));
        self.knob(p, &|p| disc(p, c, cap), col, cap * 0.30, false);
        if r < cap * 0.80 { let w = (r / cap * 31.4).cos(); self.mul(1.0 - 0.10 * w.max(0.0) - 0.10 * (1.0 - r / cap)); }
    }
}

/// Zeichnet den Controller `w` Pixel breit auf den Hintergrund `bg`
pub fn draw(w: usize, bg: u32, s: &State) -> Image {
    let h = (w as f32 * ASPECT) as usize; let mut im = Image { px: vec![0; w * h * 3], w, h };
    paint(&mut im, bg, s, [0, 0, w, h]); im
}

/// Wie `draw`, zeichnet gegenüber dem letzten Aufruf aber nur die Stellen neu, an denen sich etwas geändert hat
pub fn cached(w: usize, bg: u32, s: &State, show: impl FnOnce(&Image)) {
    thread_local! { static LAST: std::cell::RefCell<Option<(u32, State, Image)>> = const { std::cell::RefCell::new(None) }; }
    LAST.with_borrow_mut(|last| {
        match last {
            Some((b, old, im)) if im.w == w && *b == bg => {
                let marked = |st: &State, i: usize| st.sel == Some(i) || (st.sel == Some(BOTH) && i >= STICK);
                let k = w as f32 / 2.0 / HALF; let (cx, cy, h) = (im.w as f32 / 2.0, im.h as f32 / 2.0, im.h);
                for i in 0..AT.len() {
                    let moved = match i { STICK => old.stick != s.stick, CSTICK => old.c != s.c, _ => (old.down ^ s.down) >> i & 1 == 1 };
                    if !moved && marked(old, i) == marked(s, i) { continue; }
                    let at = |v: f32, max: usize| (v.max(0.0) as usize).min(max); const R: f32 = 0.31;   // größer als jede Taste samt Schatten und Umriss
                    paint(im, bg, s, [at(cx + (AT[i][0] - R) * k, w), at(cy + (AT[i][1] - R) * k, h), at(cx + (AT[i][0] + R) * k, w), at(cy + (AT[i][1] + R) * k, h)]);
                }
                *old = *s;
            }
            _ => *last = Some((bg, *s, draw(w, bg, s))),
        }
        show(&last.as_ref().unwrap().2)
    })
}

/// Ausschnitt x0, y0, x1, y1 zeichnen
fn paint(im: &mut Image, bg: u32, s: &State, a: [usize; 4]) {
    use rayon::prelude::*;
    let (w, h) = (im.w, im.h); let k = w as f32 / 2.0 / HALF;
    let grey = [0.76, 0.77, 0.81]; let on = |i: usize| s.down >> i & 1 == 1; let ground = [bg >> 16, bg >> 8, bg].map(|v| (v & 255) as f32 / 255.0);
    let tilt = |v: [i8; 2], r: f32| { let q = v.map(|x| x as f32 / 100.0); let l = len(q).max(1.0); q.map(|x| x / l * r) };
    im.px.par_chunks_exact_mut(w * 3).enumerate().take(a[3]).skip(a[1]).for_each(|(y, line)| for (x, out) in line.chunks_exact_mut(3).enumerate().take(a[2]).skip(a[0]) {
        let p = [(x as f32 + 0.5 - w as f32 / 2.0) / k, (y as f32 + 0.5 - h as f32 / 2.0) / k]; let mut c = Px { c: ground, aa: 1.0 / k };
        // Schultertasten liegen hinter dem Gehäuse, gedrückt rutschen sie etwas hinein
        for i in [6, 7] { let dy = if on(i) { 0.018 } else { 0.0 }; c.knob(p, &|p| shape(i, [p[0], p[1] - dy]), [0.56, 0.56, 0.62], 0.06, on(i)); }
        c.knob(p, &|p| shape(5, p), [0.26, 0.22, 0.62], 0.02, on(5));
        let d = body(p);
        if d < 0.03 {
            c.knob(p, &body, [0.37, 0.32, 0.64], 0.085, false);
            // Mulden der unteren Bedienteile
            if d < 0.0 { for m in [[-0.30, 0.25], [0.30, 0.25]] { let e = disc(p, m, 0.175); c.mul(1.0 - 0.10 * c.cover(e)); c.over([0.62, 0.57, 0.88], 0.30 * (1.0 - e.abs() / 0.006).clamp(0.0, 1.0) * (0.5 + (p[1] - m[1]) * 2.5).clamp(0.0, 1.0)); } }
        }
        c.stick(p, STICK, 0.125, [0.70, 0.71, 0.75], tilt(s.stick, 0.055));
        c.stick(p, CSTICK, 0.080, [0.96, 0.76, 0.16], tilt(s.c, 0.045));
        let cross = |p: V| rbox(p, [-0.30, 0.25], [0.118, 0.040], 0.014).min(rbox(p, [-0.30, 0.25], [0.040, 0.118], 0.014));
        c.knob(p, &cross, grey, 0.022, false);
        for i in 8..12 { if on(i) { let a = c.cover(shape(i, p)); c.over([0.98, 0.98, 1.0], 0.85 * a); } }
        c.knob(p, &|p| shape(4, p), grey, 0.02, on(4));
        for (i, col, b) in [(0, [0.10, 0.62, 0.50], 0.050), (1, [0.80, 0.16, 0.20], 0.035), (2, grey, 0.035), (3, grey, 0.035)] { c.knob(p, &|p| shape(i, p), col, b, on(i)); }
        // Auswahl: goldener Umriss
        if let Some(sel) = s.sel {
            let e = if sel == BOTH { shape(STICK, p).min(shape(CSTICK, p)) } else { shape(sel.min(CSTICK), p) } - 0.020;
            c.over([1.0, 0.84, 0.42], 0.30 * (1.0 - (e.abs() - 0.008) / 0.030).clamp(0.0, 1.0)); c.over([1.0, 0.84, 0.42], c.cover(e.abs() - 0.008));
        }
        for i in 0..3 { out[i] = (c.c[i].clamp(0.0, 1.0) * 255.0 + 0.5) as u8; }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    const W: usize = 420;
    fn at(im: &Image, p: [f32; 2]) -> [u8; 3] { let k = W as f32 / 2.0 / HALF; let (x, y) = ((im.w as f32 / 2.0 + p[0] * k) as usize, (im.h as f32 / 2.0 + p[1] * k) as usize); let i = (y * im.w + x) * 3; [im.px[i], im.px[i + 1], im.px[i + 2]] }
    fn diff(a: [u8; 3], b: [u8; 3]) -> i32 { (0..3).map(|k| (a[k] as i32 - b[k] as i32).abs()).sum() }
    #[test]
    fn colours_are_those_of_the_original() {
        let im = draw(W, 0x10141F, &State::default()); assert_eq!((im.w, im.h), (W, (W as f32 * ASPECT) as usize));
        let [a, b, c] = [at(&im, [0.60, -0.12]), at(&im, [0.385, 0.01]), at(&im, [0.33, 0.27])];
        assert!(a[1] > a[0] + 40, "A grün: {a:?}"); assert!(b[0] > b[1] + 80, "B rot: {b:?}"); assert!(c[0] > 150 && c[1] > 110 && c[2] < 110, "C-Stick gelb: {c:?}");
        let g = at(&im, [-0.75, 0.3]); assert!(g[2] > g[1] + 30, "Gehäuse violett: {g:?}"); assert_eq!(at(&im, [0.0, 0.6]), [0x10, 0x14, 0x1F]);
    }
    #[test]
    fn a_pressed_button_lights_up_alone() {
        let idle = draw(W, 0x10141F, &State::default());
        for i in 0..12 { let im = draw(W, 0x10141F, &State { down: 1 << i, ..State::default() });
            for j in 0..12 { let d = diff(at(&idle, AT[j]), at(&im, AT[j])); if i == j { assert!(d > 40, "Taste {i} leuchtet nicht: {d}"); } else { assert!(d == 0, "Taste {i} ändert {j}: {d}"); } } }
    }
    #[test]
    fn partial_redraw_equals_a_full_one() {
        let mut n = 7u32; let mut rnd = |m: u32| { n = n.wrapping_mul(1664525).wrapping_add(1013904223); (n >> 8) % m };
        for _ in 0..60 {
            let mut ax = || (rnd(201) as i32 - 100) as i8; let (stick, c) = ([ax(), ax()], [ax(), ax()]);
            let s = State { down: rnd(4096) as u16, stick, c, sel: Some(rnd(17) as usize).filter(|&v| v <= BOTH) };
            cached(W, 0x10141F, &s, |im| assert!(im.px == draw(W, 0x10141F, &s).px, "{s:?}"));
        }
    }
    #[test]
    fn sticks_follow_and_selection_is_outlined() {
        let idle = draw(W, 0x10141F, &State::default());
        let l = draw(W, 0x10141F, &State { stick: [-100, 0], ..State::default() }); assert!(l.px != idle.px); assert_eq!(at(&l, AT[CSTICK]), at(&idle, AT[CSTICK]));
        for sel in 0..=BOTH { let im = draw(W, 0x10141F, &State { sel: Some(sel), ..State::default() }); let n = im.px.chunks(3).zip(idle.px.chunks(3)).filter(|(a, b)| a != b).count(); assert!(n > 60, "Auswahl {sel}: {n}"); }
    }
}
