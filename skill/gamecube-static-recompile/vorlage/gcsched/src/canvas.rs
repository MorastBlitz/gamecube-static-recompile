//! Zeichenfläche der Menüebene: Flächen und geglättete Schrift (Systemschrift) auf RGBA mit eingerechneter Deckkraft.

use fontdue::{Font, FontSettings, Metrics};
use std::collections::HashMap;

pub struct Fonts { reg: Font, bold: Font, cache: HashMap<(char, u32, bool), (Metrics, Vec<u8>)> }
impl Fonts {
    pub fn load() -> Fonts {
        let f = |list: &[(&str, u32)]| list.iter().find_map(|(p, i)| Font::from_bytes(std::fs::read(p).ok()?, FontSettings { collection_index: *i, ..Default::default() }).ok()).expect("Systemschrift nicht gefunden");
        Fonts {
            reg: f(&[("/System/Library/Fonts/HelveticaNeue.ttc", 0), ("/System/Library/Fonts/Helvetica.ttc", 0), ("/System/Library/Fonts/Supplemental/Arial.ttf", 0)]),
            bold: f(&[("/System/Library/Fonts/HelveticaNeue.ttc", 1), ("/System/Library/Fonts/Helvetica.ttc", 1), ("/System/Library/Fonts/Supplemental/Arial Bold.ttf", 0)]),
            cache: HashMap::new(),
        }
    }
    fn font(&self, bold: bool) -> &Font { if bold { &self.bold } else { &self.reg } }
    pub fn width(&self, t: &str, px: f32, bold: bool) -> f32 { t.chars().map(|c| self.font(bold).metrics(c, px).advance_width).sum() }
    /// Kürzt den Text mit „…“, bis er in `max` passt
    pub fn fit(&self, t: &str, px: f32, bold: bool, max: f32) -> String {
        if self.width(t, px, bold) <= max { return t.into(); }
        let mut s: Vec<char> = t.chars().collect();
        while !s.is_empty() { s.pop(); let r = s.iter().collect::<String>().trim_end().to_string() + "…"; if self.width(&r, px, bold) <= max { return r; } }
        String::new()
    }
}

/// `used` = bemalter Bereich (x0, y0, x1, y1), nur er muss zur GPU
pub struct Canvas { pub px: Vec<u8>, pub w: usize, pub h: usize, pub used: [usize; 4] }
impl Canvas {
    pub fn new(w: usize, h: usize) -> Canvas { Canvas { px: vec![0; w * h * 4], w, h, used: [w, h, 0, 0] } }
    /// Leeren; liefert den Bereich, der bisher bemalt war
    pub fn clear(&mut self) -> [usize; 4] {
        let u = std::mem::replace(&mut self.used, [self.w, self.h, 0, 0]);
        for y in u[1]..u[3] { let r = y * self.w; if u[0] < u[2] { self.px[(r + u[0]) * 4..(r + u[2]) * 4].fill(0); } }
        u
    }
    fn blend(&mut self, x: i32, y: i32, col: u32, a: f32) {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h || a <= 0.0 { return; }
        let (ux, uy) = (x as usize, y as usize); let r = &mut self.used;
        r[0] = r[0].min(ux); r[1] = r[1].min(uy); r[2] = r[2].max(ux + 1); r[3] = r[3].max(uy + 1);
        let i = (uy * self.w + ux) * 4; let a = a.min(1.0);
        for k in 0..3 { let s = ((col >> (16 - 8 * k)) & 255) as f32; self.px[i + k] = (s * a + self.px[i + k] as f32 * (1.0 - a) + 0.5) as u8; }
        self.px[i + 3] = (255.0 * a + self.px[i + 3] as f32 * (1.0 - a) + 0.5) as u8;
    }
    /// Rechteck mit runden Ecken
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, r: f32, col: u32, alpha: f32) {
        use rayon::prelude::*;
        let (cx, cy) = (x + w / 2.0, y + h / 2.0); let cut = |v: f32, n: usize| (v.max(0.0) as usize).min(n);
        let (x0, x1, y0, y1) = (cut(x.floor(), self.w), cut((x + w).ceil(), self.w), cut(y.floor(), self.h), cut((y + h).ceil(), self.h));
        if x0 >= x1 || y0 >= y1 || alpha <= 0.0 { return; }
        let over = |p: i32, c: f32, half: f32| ((p as f32 + 0.5 - c).abs() - half + r).max(0.0);
        let qx: Vec<f32> = (x0..x1).map(|p| over(p as i32, cx, w / 2.0)).collect(); let rgb = [col >> 16, col >> 8, col].map(|v| (v & 255) as f32);
        let paint = |(i, line): (usize, &mut [u8])| {
            let qy = over((y0 + i) as i32, cy, h / 2.0); let flat = (alpha * (r + 0.5 - qy).clamp(0.0, 1.0)).min(1.0);
            for (px, &q) in line[x0 * 4..x1 * 4].chunks_exact_mut(4).zip(&qx) {
                let a = if q == 0.0 { flat } else { (alpha * (r + 0.5 - (q * q + qy * qy).sqrt()).clamp(0.0, 1.0)).min(1.0) };
                for k in 0..3 { px[k] = (rgb[k] * a + px[k] as f32 * (1.0 - a) + 0.5) as u8; }
                px[3] = (255.0 * a + px[3] as f32 * (1.0 - a) + 0.5) as u8;
            }
        };
        let rows = &mut self.px[y0 * self.w * 4..y1 * self.w * 4];
        if (x1 - x0) * (y1 - y0) > 20_000 { rows.par_chunks_mut(self.w * 4).enumerate().for_each(paint); } else { rows.chunks_mut(self.w * 4).enumerate().for_each(paint); }
        let u = &mut self.used; *u = [u[0].min(x0), u[1].min(y0), u[2].max(x1), u[3].max(y1)];
    }
    /// Strecke mit runden Enden
    pub fn line(&mut self, a: [f32; 2], b: [f32; 2], w: f32, col: u32, alpha: f32) {
        let r = w / 2.0; let d = [b[0] - a[0], b[1] - a[1]]; let l2 = (d[0] * d[0] + d[1] * d[1]).max(1e-6);
        let (lo, hi) = (a[0].min(b[0]) - r, a[0].max(b[0]) + r); let reach = (r + 1.5) * l2.sqrt() / d[1].abs().max(1e-3);
        for y in (a[1].min(b[1]) - r).floor() as i32..=(a[1].max(b[1]) + r).ceil() as i32 {
            // nur die Umgebung der Strecke in dieser Zeile
            let m = a[0] + d[0] * ((y as f32 + 0.5 - a[1]) / if d[1].abs() < 1e-3 { 1e-3 } else { d[1] }).clamp(0.0, 1.0); let reach = reach + r;
            for x in lo.max(m - reach).floor() as i32..=hi.min(m + reach).ceil() as i32 {
                let q = [x as f32 + 0.5 - a[0], y as f32 + 0.5 - a[1]]; let t = ((q[0] * d[0] + q[1] * d[1]) / l2).clamp(0.0, 1.0);
                let e = ((q[0] - d[0] * t).powi(2) + (q[1] - d[1] * t).powi(2)).sqrt(); self.blend(x, y, col, alpha * (r + 0.5 - e).clamp(0.0, 1.0));
            }
        }
    }
    /// Deckendes Bild auf w x h Pixel skaliert (Mittelwert beim Verkleinern, sonst bilinear)
    pub fn image(&mut self, x: f32, y: f32, w: f32, h: f32, im: &Image) {
        let (x0, y0, w, h) = (x.round() as i32, y.round() as i32, w.round() as i32, h.round() as i32);
        let (kx, ky) = (im.w as f32 / w as f32, im.h as f32 / h as f32); let n = kx.max(ky).ceil().max(1.0) as i32;
        let at = |fx: f32, fy: f32| -> [f32; 3] {
            let (fx, fy) = ((fx - 0.5).clamp(0.0, im.w as f32 - 1.0), (fy - 0.5).clamp(0.0, im.h as f32 - 1.0));
            let (ix, iy) = (fx as usize, fy as usize); let (tx, ty) = (fx - ix as f32, fy - iy as f32); let (jx, jy) = ((ix + 1).min(im.w - 1), (iy + 1).min(im.h - 1));
            let p = |x: usize, y: usize, k: usize| im.px[(y * im.w + x) * 3 + k] as f32;
            std::array::from_fn(|k| (p(ix, iy, k) * (1.0 - tx) + p(jx, iy, k) * tx) * (1.0 - ty) + (p(ix, jy, k) * (1.0 - tx) + p(jx, jy, k) * tx) * ty)
        };
        for yy in 0..h { for xx in 0..w {
            let mut s = [0f32; 3];
            for b in 0..n { for a in 0..n {
                let c = at((xx as f32 + (a as f32 + 0.5) / n as f32) * kx, (yy as f32 + (b as f32 + 0.5) / n as f32) * ky);
                for k in 0..3 { s[k] += c[k]; }
            } }
            let q = |v: f32| (v / (n * n) as f32 + 0.5) as u32;
            self.blend(x0 + xx, y0 + yy, q(s[0]) << 16 | q(s[1]) << 8 | q(s[2]), 1.0);
        } }
    }
    /// Deckendes Bild mit Maßstab `k` ab (ox, oy), am Rand der Fläche abgeschnitten. Bikubisch (Catmull-Rom), erst waagerecht, dann senkrecht;
    /// schnell genug, um das Bild bei voller Fenstergröße flüssig zu verschieben.
    pub fn image_zoom(&mut self, ox: f32, oy: f32, k: f32, im: &Image) {
        use rayon::prelude::*;
        let span = |o: f32, n: usize, max: usize| ((o.round().max(0.0) as usize).min(max), ((o + n as f32 * k).round().max(0.0) as usize).min(max));
        let ((x0, x1), (y0, y1)) = (span(ox, im.w, self.w), span(oy, im.h, self.h)); if x0 >= x1 || y0 >= y1 { return; }
        // Je Zielpunkt vier Quellpunkte mit Gewichten
        let taps = |a: usize, b: usize, o: f32, n: usize| -> Vec<([usize; 4], [f32; 4])> { (a..b).map(|p| {
            let s = (p as f32 + 0.5 - o) / k - 0.5; let i = s.floor(); let t = s - i;
            (std::array::from_fn(|j| (i as i32 + j as i32 - 1).clamp(0, n as i32 - 1) as usize),
             [((2.0 - t) * t - 1.0) * t * 0.5, ((3.0 * t - 5.0) * t * t + 2.0) * 0.5, ((4.0 - 3.0 * t) * t + 1.0) * t * 0.5, (t - 1.0) * t * t * 0.5])
        }).collect() };
        let (tx, ty) = (taps(x0, x1, ox, im.w), taps(y0, y1, oy, im.h)); let n = (x1 - x0) * 3;
        let (r0, r1) = ty.iter().flat_map(|t| t.0).fold((usize::MAX, 0), |(a, b), r| (a.min(r), b.max(r)));
        let mut rows = vec![0f32; (r1 - r0 + 1) * n];
        rows.par_chunks_mut(n).enumerate().for_each(|(r, out)| {
            let src = &im.px[(r0 + r) * im.w * 3..][..im.w * 3];
            for (o, (i, g)) in out.chunks_exact_mut(3).zip(&tx) { for c in 0..3 { o[c] = (0..4).map(|j| src[i[j] * 3 + c] as f32 * g[j]).sum(); } }
        });
        self.px.par_chunks_mut(self.w * 4).skip(y0).zip(&ty).for_each(|(line, (i, g))| {
            let r: [&[f32]; 4] = std::array::from_fn(|j| &rows[(i[j] - r0) * n..][..n]);
            for (x, o) in line[x0 * 4..x1 * 4].chunks_exact_mut(4).enumerate() {
                for c in 0..3 { let q = x * 3 + c; o[c] = (r[0][q] * g[0] + r[1][q] * g[1] + r[2][q] * g[2] + r[3][q] * g[3] + 0.5) as u8; }
                o[3] = 255;
            }
        });
        let u = &mut self.used; *u = [u[0].min(x0), u[1].min(y0), u[2].max(x1), u[3].max(y1)];
    }
    /// Text, senkrecht um `cy` zentriert
    pub fn text(&mut self, f: &mut Fonts, x: f32, cy: f32, t: &str, px: f32, bold: bool, col: u32) {
        let base = (cy + px * 0.355).round(); let mut pen = x;   // Versalhöhe rund 0,71 em
        for c in t.chars() {
            if !f.cache.contains_key(&(c, px.to_bits(), bold)) { let g = f.font(bold).rasterize(c, px); f.cache.insert((c, px.to_bits(), bold), g); }
            let (m, b) = &f.cache[&(c, px.to_bits(), bold)];
            let (gx, gy) = ((pen + m.xmin as f32).round() as i32, base as i32 - m.height as i32 - m.ymin);
            for yy in 0..m.height { for xx in 0..m.width { let a = b[yy * m.width + xx]; if a > 0 { self.blend(gx + xx as i32, gy + yy as i32, col, a as f32 / 255.0); } } }
            pen += m.advance_width;
        }
    }
}

/// Bild als RGB
pub struct Image { pub px: Vec<u8>, pub w: usize, pub h: usize }
impl Image {
    pub fn load_png(path: &std::path::Path) -> Option<Image> {
        let mut d = png::Decoder::new(std::fs::File::open(path).ok()?);
        d.set_transformations(png::Transformations::normalize_to_color8());
        let mut r = d.read_info().ok()?; let mut b = vec![0; r.output_buffer_size()];
        let i = r.next_frame(&mut b).ok()?; let (w, h) = (i.width as usize, i.height as usize);
        let n = i.color_type.samples();
        let px = b[..w * h * n].chunks_exact(n).flat_map(|p| if n < 3 { [p[0]; 3] } else { [p[0], p[1], p[2]] }).collect();
        Some(Image { px, w, h })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zoomed_image_is_cut_at_the_window_and_exact_at_full_size() {
        let im = Image { px: (0..8 * 6 * 3).map(|i| (i * 7 % 251) as u8).collect(), w: 8, h: 6 };
        let mut c = Canvas::new(5, 4); c.image_zoom(-2.0, -1.0, 1.0, &im);     // Ausschnitt ab Bildpunkt (2, 1)
        for y in 0..4 { for x in 0..5 { let (i, j) = ((y * 5 + x) * 4, ((y + 1) * 8 + x + 2) * 3); assert_eq!((&c.px[i..i + 3], c.px[i + 3]), (&im.px[j..j + 3], 255), "{x},{y}"); } }
        let mut c = Canvas::new(40, 30); c.image_zoom(4.0, 3.0, 3.0, &im);     // kleiner als das Fenster: daneben bleibt es leer
        assert_eq!(c.used, [4, 3, 28, 21]); assert_eq!(c.px[3], 0); assert_eq!(c.px[(3 * 40 + 4) * 4 + 3], 255);
    }
    /// Rechteck Punkt für Punkt: langsam, dafür offensichtlich richtig
    fn plain_rect(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, r: f32, col: u32, alpha: f32) {
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        for py in y.floor() as i32..(y + h).ceil() as i32 { for px in x.floor() as i32..(x + w).ceil() as i32 {
            let qx = ((px as f32 + 0.5 - cx).abs() - w / 2.0 + r).max(0.0); let qy = ((py as f32 + 0.5 - cy).abs() - h / 2.0 + r).max(0.0);
            c.blend(px, py, col, alpha * (r + 0.5 - (qx * qx + qy * qy).sqrt()).clamp(0.0, 1.0));
        } }
        }
    #[test]
    fn fast_rect_looks_like_the_plain_one() {
        for (x, y, w, h, r, a) in [(3.2, 2.7, 30.5, 20.1, 6.0, 0.8), (-9.0, -4.0, 400.0, 300.0, 0.0, 0.35), (5.0, 5.0, 12.0, 12.0, 6.0, 1.0), (100.0, 100.0, 0.4, 9.0, 1.0, 1.0), (10.5, 0.0, 180.0, 150.0, 14.0, 1.0), (500.0, 2.0, 9.0, 9.0, 1.0, 1.0)] {
            let (mut p, mut q) = (Canvas::new(200, 160), Canvas::new(200, 160));
            for c in [&mut p, &mut q] { for (i, b) in c.px.iter_mut().enumerate() { *b = (i * 31 % 256) as u8; } }
            plain_rect(&mut p, x, y, w, h, r, 0x3563B0, a); q.rect(x, y, w, h, r, 0x3563B0, a);
            assert!(p.px == q.px, "{x} {y} {w} {h} {r} {a}"); let (u, v) = (p.used, q.used); assert!(v[0] <= u[0] && v[1] <= u[1] && v[2] >= u[2] && v[3] >= u[3]);
        }
    }
    #[test]
    fn line_covers_exactly_the_points_near_it() {
        for (a, b, w) in [([10.0, 10.0], [90.0, 70.0], 3.0), ([90.0, 20.0], [15.0, 24.0], 4.0), ([50.0, 5.0], [50.0, 75.0], 1.5), ([5.0, 40.0], [95.0, 40.0], 6.0), ([30.0, 30.0], [30.0, 30.0], 8.0)] {
            let mut c = Canvas::new(100, 80); c.line(a, b, w, 0xFFFFFF, 1.0); let d = [b[0] - a[0], b[1] - a[1]]; let l2 = (d[0] * d[0] + d[1] * d[1]).max(1e-6f32);
            for y in 0..80 { for x in 0..100 {
                let q = [x as f32 + 0.5 - a[0], y as f32 + 0.5 - a[1]]; let t = ((q[0] * d[0] + q[1] * d[1]) / l2).clamp(0.0, 1.0);
                let e = (w / 2.0 + 0.5 - ((q[0] - d[0] * t).powi(2) + (q[1] - d[1] * t).powi(2)).sqrt()).clamp(0.0, 1.0) * 255.0;
                assert!((c.px[(y * 100 + x) * 4 + 3] as f32 - e).abs() <= 1.0, "{a:?} {b:?} bei {x},{y}");
            } }
        }
    }
    #[test]
    fn clear_erases_exactly_the_used_area() {
        let mut c = Canvas::new(20, 10);
        c.rect(3.0, 2.0, 4.0, 5.0, 0.0, 0xFFFFFF, 1.0); c.rect(-5.0, 8.0, 7.0, 9.0, 0.0, 0xFF, 0.5);
        assert_eq!(c.used, [0, 2, 7, 10]);
        assert_eq!(c.clear(), [0, 2, 7, 10]); assert!(c.px.iter().all(|&b| b == 0)); assert_eq!(c.used, [20, 10, 0, 0]);
    }
}
