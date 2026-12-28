// Fernsehgehäuse: 1 = Holz (70er), 2 = silberne Streifenröhre (um 2000), 3 = Elbenarbeit. Wird nur bei neuer Fenstergröße einmal in eine Textur gezeichnet.
// Alle Maße in Bildhöhen (h), Licht kommt von oben. Rechnet linear, Ausgabe sRGB.
fn hash(p: vec2<f32>) -> f32 { let q = fract(p * vec2<f32>(0.1031, 0.1130)); let r = q + dot(q, q.yx + 33.33); return fract((r.x + r.y) * r.x * 43.17); }
fn noise(p: vec2<f32>) -> f32 {
    let i = floor(p); let f = fract(p); let s = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2<f32>(1.0, 0.0)), s.x), mix(hash(i + vec2<f32>(0.0, 1.0)), hash(i + vec2<f32>(1.0, 1.0)), s.x), s.y);
}
fn fbm(p: vec2<f32>) -> f32 { return noise(p) * 0.5 + noise(p * 2.1 + 7.0) * 0.27 + noise(p * 4.3 + 19.0) * 0.15 + noise(p * 8.7 + 31.0) * 0.08; }
fn rbox(p: vec2<f32>, half: vec2<f32>, r: f32) -> f32 { let q = abs(p) - half + r; return length(max(q, vec2<f32>(0.0))) + min(max(q.x, q.y), 0.0) - r; }

fn wood(p: vec2<f32>) -> vec3<f32> {
    let bend = fbm(vec2<f32>(p.x * 1.3, p.y * 3.0)) * 0.55;
    let ring = 0.5 + 0.5 * sin((p.y * 9.0 + bend * 5.0) * 6.2832);
    let fine = fbm(vec2<f32>(p.x * 14.0, p.y * 420.0));
    let pore = smoothstep(0.62, 0.80, noise(vec2<f32>(p.x * 45.0, p.y * 900.0)));
    let c = mix(vec3<f32>(0.060, 0.024, 0.010), vec3<f32>(0.190, 0.082, 0.032), ring * 0.55 + fine * 0.45);
    return c * (1.0 - 0.35 * pore) * (0.8 + 0.4 * fbm(p * 2.0 + 3.0));
}

// Drehknopf mit Skala; liefert Farbe und Deckkraft
fn knob(p: vec2<f32>, r: f32, angle: f32, px: f32) -> vec4<f32> {
    let l = length(p); let a = atan2(p.y, p.x);
    if (l > r * 1.75) { return vec4<f32>(0.0); }
    var c = vec3<f32>(0.0); var o = 0.0;
    // Striche rundum
    let seg = 6.2832 / 16.0; let t = abs(fract(a / seg + 0.5) - 0.5) * seg * l;
    let tick = (1.0 - smoothstep(r * 0.022, r * 0.022 + px, t)) * smoothstep(r * 1.34 - px, r * 1.34, l) * (1.0 - smoothstep(r * 1.54, r * 1.54 + px, l));
    c = vec3<f32>(0.42, 0.40, 0.34); o = tick * 0.8;
    // Schlagschatten
    let sh = 1.0 - smoothstep(r * 0.92, r * 1.28, length(p - vec2<f32>(0.0, r * 0.13)));
    c = mix(c, vec3<f32>(0.0), sh * 0.75); o = max(o, sh * 0.75);
    // geriffelter Rand und gedrehte Metallkappe
    let body = 1.0 - smoothstep(r - px, r, l);
    let up = -p.y / max(l, 1e-4);
    let ridge = 0.75 + 0.25 * sin(a * 48.0);
    var b = vec3<f32>(0.030, 0.029, 0.028) * ridge * (1.0 + 1.6 * max(up, 0.0));
    let cap = 1.0 - smoothstep(r * 0.74 - px, r * 0.74, l);
    let spin = 0.55 + 0.45 * pow(abs(cos(a - 0.9)), 3.0) + 0.05 * noise(vec2<f32>(l / r * 90.0, 2.0));
    let metal = vec3<f32>(0.36, 0.33, 0.27) * spin * (0.75 + 0.35 * up * l / r);
    b = mix(b, metal, cap);
    let edge = smoothstep(r * 0.70 - px, r * 0.72, l) * cap; b = mix(b, vec3<f32>(0.55, 0.50, 0.42) * (0.6 + 0.5 * up), edge * 0.7);
    // Zeiger
    let d = vec2<f32>(sin(angle), -cos(angle)); let along = dot(p, d); let off = abs(dot(p, vec2<f32>(-d.y, d.x)));
    let hand = (1.0 - smoothstep(r * 0.045, r * 0.045 + px, off)) * step(r * 0.18, along) * (1.0 - smoothstep(r * 0.64, r * 0.64 + px, along));
    b = mix(b, vec3<f32>(0.02), hand);
    return vec4<f32>(mix(c, b, body), max(o, body));
}

// Ausschnitt des Fensters: Lage p, Fenstergröße win, Röhre von r0 bis r1 (alles in Bildhöhen), px = ein Bildschirmpixel
struct Geo { p: vec2<f32>, win: vec2<f32>, r0: vec2<f32>, r1: vec2<f32>, px: f32 };

fn case_wood(e: Geo) -> vec3<f32> {
    let p = e.p; let win = e.win; let r0 = e.r0; let r1 = e.r1; let px = e.px;
    // Holzgehäuse mit abgerundeter Außenkante
    var c = wood(p);
    let outer = -rbox(p - win * 0.5, win * 0.5, 0.03);
    c *= 0.35 + 0.65 * smoothstep(0.0, 0.020, outer);
    c += vec3<f32>(0.10, 0.06, 0.035) * smoothstep(0.016, 0.0, abs(p.y - 0.012)) * 0.5;
    c *= 1.12 - 0.35 * p.y / win.y;

    // Seitenfelder: links Lautsprecher, rechts Bedienfeld
    let left = p.x < win.x * 0.5;
    let x0 = select(r1.x + 0.050, 0.024, left); let x1 = select(win.x - 0.024, r0.x - 0.050, left);
    let fw = x1 - x0; let mid = vec2<f32>((x0 + x1) * 0.5, win.y * 0.5); let fh = win.y * 0.86;
    if (fw > 0.035) {
        let q = p - mid; let b = rbox(q, vec2<f32>(fw, fh) * 0.5, 0.012);
        // Metallleiste um das Feld
        let trim = 1.0 - smoothstep(0.0, px * 1.5, b - 0.0045);
        c *= 1.0 - 0.5 * (1.0 - smoothstep(0.0, 0.014, b)) * (1.0 - trim);
        c = mix(c, vec3<f32>(0.34, 0.29, 0.20) * (0.55 + 0.55 * smoothstep(0.004, -0.004, q.y / fh * 0.02 + b)), trim);
        let inside = 1.0 - smoothstep(-px, 0.0, b);
        var f = vec3<f32>(0.020, 0.019, 0.018) * (0.85 + 0.3 * noise(p * vec2<f32>(900.0, 900.0)));
        if (left) {
            // Lamellen
            let pitch = 0.0165; let s = fract(p.y / pitch); 
            let lam = smoothstep(0.0, 0.12, s) * (1.0 - smoothstep(0.52, 0.64, s));
            let col = vec3<f32>(0.105, 0.075, 0.048) * (1.35 - 1.1 * s) * (0.85 + 0.3 * fbm(vec2<f32>(p.x * 30.0, floor(p.y / pitch) * 9.0)));
            let cloth = vec3<f32>(0.012, 0.010, 0.008) * (0.6 + 0.8 * hash(floor(p * 700.0)));
            let ins = smoothstep(-0.006, -0.010, b);
            f = mix(f, mix(cloth, col, lam), ins);
        } else {
            let r = min(fw * 0.29, 0.060);
            let k1 = knob(q - vec2<f32>(0.0, -fh * 0.33), r, 0.7, px); f = mix(f, k1.rgb, k1.a);
            let k2 = knob(q - vec2<f32>(0.0, -fh * 0.33 + r * 3.9), r, -1.1, px); f = mix(f, k2.rgb, k2.a);
            // drei kleine Regler
            for (var i = 0; i < 3; i++) {
                let k = knob(q - vec2<f32>(0.0, fh * 0.14 + f32(i) * r * 1.75), r * 0.42, f32(i) * 0.8 - 0.6, px); f = mix(f, k.rgb, k.a);
            }
            // Betriebslampe
            let lp = length(q - vec2<f32>(0.0, fh * 0.44)); 
            f += vec3<f32>(0.55, 0.05, 0.015) * exp(-lp * 95.0) * 0.5;
            f = mix(f, vec3<f32>(1.0, 0.16, 0.05), 1.0 - smoothstep(0.0048, 0.0048 + px, lp));
        }
        // Schatten der oberen Kante
        f *= 0.45 + 0.55 * smoothstep(0.0, 0.018, q.y + fh * 0.5);
        c = mix(c, f, inside);
    }
    return c;
}

fn seg(p: vec2<f32>, a: vec2<f32>, b: vec2<f32>) -> f32 { let d = b - a; return length(p - a - d * clamp(dot(p - a, d) / dot(d, d), 0.0, 1.0)); }
// AV-Eingang: Schriftzug, darunter die Cinch-Buchsen für Bild (gelb) und Ton (weiß, rot); Farbe und Deckkraft
fn av_input(q: vec2<f32>, px: f32) -> vec4<f32> {
    let t = q - vec2<f32>(0.0, -0.0145); let hh = 0.0055;                  // halbe Schrifthöhe
    let a = t - vec2<f32>(-0.0062, 0.0); let v = t - vec2<f32>(0.0062, 0.0);
    var d = min(seg(a, vec2<f32>(-0.0044, hh), vec2<f32>(0.0, -hh)), seg(a, vec2<f32>(0.0044, hh), vec2<f32>(0.0, -hh)));
    d = min(d, seg(a, vec2<f32>(-0.0028, 0.0018), vec2<f32>(0.0028, 0.0018)));
    d = min(d, min(seg(v, vec2<f32>(-0.0044, -hh), vec2<f32>(0.0, hh)), seg(v, vec2<f32>(0.0044, -hh), vec2<f32>(0.0, hh))));
    var c = vec3<f32>(0.62, 0.64, 0.66); var o = 1.0 - smoothstep(0.0009, 0.0009 + px, d);
    for (var i = 0; i < 3; i++) {
        let s = q - vec2<f32>((f32(i) - 1.0) * 0.0290, 0.0085); let l = length(s); let up = -s.y / 0.0095;
        var plug = vec3<f32>(0.85, 0.55, 0.02);
        if (i == 1) { plug = vec3<f32>(0.70, 0.70, 0.68); }
        if (i == 2) { plug = vec3<f32>(0.62, 0.025, 0.020); }
        var k = plug * (0.75 + 0.45 * up);                                 // farbiger Kunststoffring
        k = mix(k, vec3<f32>(0.42, 0.43, 0.45) * (0.85 + 0.6 * up), 1.0 - smoothstep(0.0062 - px, 0.0062, l));   // Metallkragen
        k = mix(k, vec3<f32>(0.006), 1.0 - smoothstep(0.0040 - px, 0.0040, l));
        k = mix(k, vec3<f32>(0.30, 0.27, 0.20), 1.0 - smoothstep(0.0011, 0.0011 + px, l));                       // Mittelkontakt
        let m = 1.0 - smoothstep(0.0095 - px, 0.0095, l); c = mix(c, k, m); o = max(o, m);
    }
    return vec4<f32>(c, o);
}

// Eingesteckte Cinch-Stecker, schräg von oben gesehen: Griff in der Kennfarbe, Knickschutz, dann das Kabel nach unten aus dem Bild
fn av_plugs(c0: vec3<f32>, q: vec2<f32>, px: f32) -> vec3<f32> {
    var c = c0; let y0 = 0.0085; if (q.y < y0 - 0.02 || abs(q.x) > 0.06) { return c; }
    // erst alle Schatten, damit keiner auf einem Nachbarkabel liegt
    for (var layer = 0; layer < 2; layer++) { for (var i = 0; i < 3; i++) {
        let sx = (f32(i) - 1.0) * 0.0290; let y = q.y - y0;
        let s = smoothstep(0.018, 0.085, y); let bend = 1.0 - 0.62 * s;
        let mid = sx * bend + 0.0022 * sin(y * 60.0 + f32(i) * 2.1) * s;                         // die Kabel laufen locker zusammen
        let slope = -sx * 0.62 * 6.0 * clamp((y - 0.018) / 0.067, 0.0, 1.0) * (1.0 - clamp((y - 0.018) / 0.067, 0.0, 1.0)) / 0.067;
        let x = (q.x - mid) / sqrt(1.0 + slope * slope);
        // halbe Breite entlang des Steckers: Griff, Absatz, Knickschutz, Kabel
        var hw = 0.0034; if (y < 0.0290) { hw = 0.0052 - (y - 0.0200) * 0.16; } if (y < 0.0200) { hw = 0.0088 - 0.0010 * smoothstep(0.004, 0.0200, y); }
        var d = abs(x) - hw; if (y < 0.0) { d = length(vec2<f32>(x, y)) - 0.0088; }
        if (layer == 0) {
            let sh = vec2<f32>(q.x - mid - 0.0035, y - 0.004); let e = select(abs(sh.x) - hw, length(sh) - 0.0088, y < 0.004);
            c *= 1.0 - 0.60 * (1.0 - smoothstep(-0.002, 0.0055, e)); continue;
        }
        let a = 1.0 - smoothstep(-px, 0.0, d); if (a <= 0.0) { continue; }
        var col = vec3<f32>(0.85, 0.50, 0.015);
        if (i == 1) { col = vec3<f32>(0.68, 0.68, 0.66); }
        if (i == 2) { col = vec3<f32>(0.60, 0.022, 0.018); }
        let r = clamp(x / hw, -1.0, 1.0); let round = sqrt(max(1.0 - r * r, 0.0));
        var k = vec3<f32>(0.0);
        if (y < 0.0200) {
            k = col * (0.28 + 0.80 * round);
            if (y > 0.0045 && y < 0.0175) { k *= 0.72 + 0.28 * smoothstep(-0.2, 0.5, sin((y - 0.0045) * 6.2832 / 0.00325)); }   // Griffrillen
            if (y < 0.0) { k = mix(k, col * 1.15, smoothstep(0.0088, 0.0050, length(vec2<f32>(x, y)))); }
            k *= 1.0 - 0.45 * smoothstep(0.0185, 0.0200, y);
        } else {
            k = vec3<f32>(0.030, 0.031, 0.035) * (0.45 + 1.0 * round);
            if (y < 0.0290) { k *= 0.65 + 0.5 * smoothstep(-0.2, 0.4, sin((y - 0.02) * 6.2832 / 0.0030)); }
        }
        k += vec3<f32>(0.20) * pow(max(1.0 - abs(r + 0.38) * 2.6, 0.0), 2.0) * select(0.35, 1.0, y < 0.0200);                    // Glanzlicht
        c = mix(c, k, a);
    } }
    return c;
}

// Silbernes Kunststoffgehäuse mit gelochten Lautsprechern an beiden Seiten
fn case_silver(e: Geo) -> vec3<f32> {
    let p = e.p; let win = e.win; let px = e.px;
    let fleck = noise(p * 1300.0);
    var c = vec3<f32>(0.285, 0.295, 0.315) * (0.93 + 0.14 * fleck) * (1.16 - 0.42 * p.y / win.y);
    let outer = -rbox(p - win * 0.5, win * 0.5, 0.022);
    c *= 0.30 + 0.70 * smoothstep(0.0, 0.012, outer);
    c += vec3<f32>(0.26, 0.27, 0.29) * smoothstep(0.007, 0.0, abs(outer - 0.010)) * smoothstep(0.06, 0.0, p.y);
    let left = p.x < win.x * 0.5;
    let x = min(p.x, win.x - p.x);                        // Abstand vom äußeren Rand, beide Seiten gleich
    let inner = e.r0.x - 0.046;
    // Fuge zwischen Seitenteil und Bildteil
    let seam = abs(x - inner); c *= 1.0 - 0.75 * (1.0 - smoothstep(0.0009, 0.0009 + px, seam)); c += vec3<f32>(0.10) * (1.0 - smoothstep(0.0, px * 1.5, abs(x - inner + 0.0022)));
    let x0 = 0.020; let x1 = inner - 0.016; let fw = x1 - x0;
    if (fw > 0.03) {
        let low = select(0.24, 0.24 * u.scan.y, left);    // rechts bleibt unten Platz für die Tasten, links für die Leistungsanzeige
        let top = 0.055; let bot = win.y - 0.055 - low;
        let q = vec2<f32>(x - (x0 + x1) * 0.5, p.y - (top + bot) * 0.5);
        let b = rbox(q, vec2<f32>(fw, bot - top) * 0.5, min(fw * 0.5, 0.030));
        // eingelassenes Lochblech
        c *= 1.0 - 0.35 * (1.0 - smoothstep(0.0, 0.006, b)) * smoothstep(0.0, -0.02, q.y / (bot - top));
        c += vec3<f32>(0.16) * (1.0 - smoothstep(0.0, px * 2.0, abs(b - 0.0015))) * smoothstep(-0.1, 0.5, q.y / (bot - top));
        let ins = 1.0 - smoothstep(-px, 0.0, b);
        let pitch = 0.0072; var g = q / vec2<f32>(pitch, pitch * 0.866); let row = floor(g.y); g.x += 0.5 * (row - 2.0 * floor(row * 0.5));
        let hole = length((fract(g) - 0.5) * vec2<f32>(pitch, pitch * 0.866)) ;
        var f = vec3<f32>(0.175, 0.182, 0.198) * (0.95 + 0.1 * fleck) * (1.1 - 0.35 * p.y / win.y);
        f = mix(f, vec3<f32>(0.010), (1.0 - smoothstep(0.0022, 0.0022 + px, hole)) * smoothstep(-0.004, -0.007, b));
        f += vec3<f32>(0.10) * (1.0 - smoothstep(0.0, px, abs(hole - 0.0026))) * step(0.5, fract(g.y)) * smoothstep(-0.004, -0.007, b);
        // Membran schimmert durch das Blech
        let dome = length(vec2<f32>(q.x, abs(q.y) - (bot - top) * 0.27)) / (fw * 0.52);
        f *= 0.70 + 0.30 * smoothstep(0.85, 1.05, dome) + 0.10 * smoothstep(0.35, 0.0, dome);
        f *= 0.55 + 0.45 * smoothstep(0.0, 0.016, -b + max(q.y, 0.0) * 0.05);
        c = mix(c, f, ins);
        if (!left) {
            let mx = win.x - (x0 + x1) * 0.5; let o = vec2<f32>(p.x - mx, p.y - (win.y - 0.055 - 0.20));
            // Netzschalter mit Leuchte, darunter vier Tasten und die Klappe der Anschlüsse
            let pw = length(o - vec2<f32>(0.0, 0.028)); let pr = min(fw * 0.20, 0.018);
            c *= 1.0 - 0.55 * (1.0 - smoothstep(pr, pr * 1.35, length(o - vec2<f32>(0.0, 0.030))));
            let up = -(o.y - 0.028) / pr;
            c = mix(c, vec3<f32>(0.34, 0.35, 0.37) * (0.75 + 0.35 * up), 1.0 - smoothstep(pr - px, pr, pw));
            c = mix(c, vec3<f32>(0.05), (1.0 - smoothstep(px * 0.6, px * 1.6, abs(pw - pr * 0.42))) * step(-0.5, -up) );
            let lp = length(o - vec2<f32>(0.0, 0.0)); c += vec3<f32>(0.02, 0.32, 0.06) * exp(-lp * 150.0); c = mix(c, vec3<f32>(0.25, 1.0, 0.35), 1.0 - smoothstep(0.0026, 0.0026 + px, lp));
            for (var i = 0; i < 4; i++) {
                let bw = fw * 0.36; let k = o - vec2<f32>((f32(i & 1) - 0.5) * fw * 0.46, 0.076 + f32(i >> 1u) * 0.022);
                let d = rbox(k, vec2<f32>(bw * 0.5, 0.0055), 0.0050);
                c *= 1.0 - 0.5 * (1.0 - smoothstep(0.0, 0.004, d - k.y * 0.2));
                c = mix(c, vec3<f32>(0.36, 0.37, 0.39) * (0.85 - k.y * 45.0), 1.0 - smoothstep(-px, 0.0, d));
            }
            let fl = rbox(o - vec2<f32>(0.0, 0.155), vec2<f32>(fw * 0.5, 0.028), 0.006);
            c = mix(c, vec3<f32>(0.045, 0.047, 0.052) * (1.5 - (o.y - 0.127) * 14.0), 1.0 - smoothstep(-px, 0.0, fl));
            c += vec3<f32>(0.14) * (1.0 - smoothstep(0.0, px * 1.5, abs(fl))) * step(0.155, o.y);
            let ak = min(fw / 0.102, 1.2); let aq = (o - vec2<f32>(0.0, 0.155)) / ak;
            let av = av_input(aq, px / ak); c = mix(c, av.rgb, av.a);
            c = av_plugs(c, aq, px / ak);
        }
    }
    return c;
}

// ---- Elbenarbeit: Relief aus Ranken, Blättern und Spitzbögen; Licht und Spiegelung entstehen aus der Höhe ----
fn ridge(d: f32, w: f32) -> f32 { return sqrt(max(1.0 - (d / w) * (d / w), 0.0)); }            // runder Draht
// Blatt von (0,0) nach (0,-len): spitz an beiden Enden, mit Mittelrippe
fn leaf(q: vec2<f32>, len: f32, wide: f32) -> f32 {
    let t = -q.y / len; if (t <= 0.0 || t >= 1.0) { return 0.0; }
    let hw = wide * pow(sin(3.1416 * pow(t, 0.8)), 1.2) + 1e-5; let s = abs(q.x) / hw;
    if (s >= 1.0) { return 0.0; }
    let vein = 0.16 * smoothstep(0.30, 0.0, abs(fract((t + s * 0.16) * 6.0) - 0.5)) * s;
    return (1.0 - s * s) * 0.75 + 0.35 * smoothstep(0.16, 0.0, s) - vein;
}
fn rot(q: vec2<f32>, a: f32) -> vec2<f32> { let c = cos(a); let s = sin(a); return vec2<f32>(c * q.x + s * q.y, c * q.y - s * q.x); }
// Spitzbogenfeld (oben und unten spitz): Abstand zum Rand, innen negativ
fn lancet(q: vec2<f32>, a: f32, h: f32) -> f32 {
    let y = max(abs(q.y) - (h - a * 2.4), 0.0); let r = a * 3.38;                                // Radius so, dass sich die Bögen bei 2,4 a treffen
    return length(vec2<f32>(abs(q.x) + r - a, y)) - r;
}
struct Elf { q: vec2<f32>, a: f32, h: f32 };                                                      // Seitenfeld: Mitte, halbe Breite, halbe Höhe
fn elf_height(e: Elf) -> f32 {
    let q = e.q; let a = e.a; let d = lancet(q, a, e.h); var z = 0.0;
    z = max(z, 1.10 * ridge(d + a * 0.02, a * 0.075));                                            // äußerer Bogen
    z = max(z, 0.60 * ridge(d + a * 0.20, a * 0.028));
    if (d < -a * 0.16) {
        // zwei verflochtene Ranken, abwechselnd oben und unten
        let a0 = a * 0.40; let tip = e.h - a0;                                                    // Beginn am Reif des Steins
        let n = max(round(tip / (a * 2.6)), 2.0); let len = (tip - a * 0.9) / n; let k = 3.1416 / len; let ay = abs(q.y) - a0;
        let amp = a * 0.52 * smoothstep(tip - a * 0.9, tip - a * 2.6, ay) * step(0.0, ay);
        let f = amp * sin(ay * k); let g = amp * k * cos(ay * k); let c = 1.0 / sqrt(1.0 + g * g);
        let over = 0.30 * cos(ay * k);
        z = max(z, (0.80 + over) * ridge((q.x - f) * c, a * 0.062)); z = max(z, (0.80 - over) * ridge((q.x + f) * c, a * 0.062));
        // in jedem Auge ein Blatt nach außen, dazu zwei kleine an den Kreuzungen
        let cell = floor(ay / len); let ly = ay - (cell + 0.5) * len; let fade = smoothstep(tip - a * 1.5, tip - a * 2.2, (cell + 0.5) * len);
        z = max(z, 0.85 * leaf(vec2<f32>(q.x, -ly - len * 0.30), len * 0.62, a * 0.17) * fade * step(0.0, ay));
        let ny = round(ay / len); let s = vec2<f32>(abs(q.x), ay - ny * len); let fade2 = smoothstep(tip - a * 1.2, tip - a * 2.0, ny * len);
        z = max(z, 0.70 * leaf(rot(s - vec2<f32>(a * 0.12, 0.0), 1.5708), a * 0.62, a * 0.15) * fade2 * step(0.5, ny));
    }
    // Fassung des Steins mit achtstrahligem Stern
    let l = length(q); let an = atan2(q.x, -q.y);
    z = max(z, 1.25 * ridge(l - a * 0.40, a * 0.075));
    let sp = abs(fract(an / 0.7854 + 0.5) - 0.5) * 0.7854; let long = select(0.72, 0.96, abs(fract(an / 1.5708 + 0.5) - 0.5) < 0.25);
    let ray = 1.0 - sp * l / (a * 0.085 * max(1.0 - l / (a * long), 0.0) + 1e-5);
    if (l > a * 0.44 && ray > 0.0) { z = max(z, 0.9 * ray); }
    return z;
}
// poliertes Silber: Himmel oben, dunkler Wald unten
fn silver(n: vec3<f32>, tint: vec3<f32>) -> vec3<f32> {
    let r = reflect(vec3<f32>(0.0, 0.0, -1.0), n); let up = -r.y;
    var c = mix(vec3<f32>(0.030, 0.036, 0.042), vec3<f32>(0.42, 0.47, 0.50), smoothstep(-0.55, 0.75, up));
    c += vec3<f32>(0.75, 0.80, 0.82) * pow(max(dot(n, normalize(vec3<f32>(-0.35, -0.65, 0.70))), 0.0), 26.0);
    return c * tint;
}
fn gem(q: vec2<f32>, r: f32, px: f32) -> vec4<f32> {
    let l = length(q) / r; let o = 1.0 - smoothstep(1.0 - px / r, 1.0, l);
    let deep = mix(vec3<f32>(0.45, 0.85, 1.00), vec3<f32>(0.035, 0.16, 0.36), smoothstep(0.0, 1.0, length(q - vec2<f32>(0.0, r * 0.30)) / r));
    let facet = 0.82 + 0.30 * abs(cos(atan2(q.y, q.x) * 4.0)) * l;
    let spec = exp(-dot(q - vec2<f32>(-0.30, -0.42) * r, q - vec2<f32>(-0.30, -0.42) * r) / (r * r * 0.030));
    return vec4<f32>(deep * facet + vec3<f32>(0.95) * spec, o);
}
fn case_elven(e: Geo) -> vec3<f32> {
    let p = e.p; let win = e.win; let px = e.px;
    // helles, silbrig schimmerndes Holz mit fließender Maserung
    let bend = fbm(vec2<f32>(p.x * 2.2, p.y * 1.1)); let grain = 0.5 + 0.5 * sin((p.x * 26.0 + bend * 9.0) * 3.0);
    let fine = fbm(vec2<f32>(p.x * 380.0, p.y * 9.0));
    var c = mix(vec3<f32>(0.120, 0.128, 0.112), vec3<f32>(0.205, 0.212, 0.190), grain * 0.45 + fine * 0.55) * (1.20 - 0.45 * p.y / win.y);
    let outer = -rbox(p - win * 0.5, win * 0.5, 0.040);
    c *= 0.30 + 0.70 * smoothstep(0.0, 0.020, outer);
    let x = min(p.x, win.x - p.x); let x1 = e.r0.x - 0.040;
    let a = min((x1 - 0.012) * 0.5, 0.105);                                                       // halbe Breite des Bogenfelds
    if (a > 0.018) {
        let q = vec2<f32>(x - (x1 + 0.010) * 0.5, p.y - win.y * 0.5); let hh = win.y * 0.5 - 0.022;
        let el = Elf(q, a, hh); let d = lancet(q, a, hh); let ins = 1.0 - smoothstep(-px, px, d);
        // Grund: nachtblauer Schmelz, zur Mitte hin vom Stein beleuchtet
        let l = length(q);
        var g = vec3<f32>(0.006, 0.019, 0.026) * (0.8 + 0.5 * fbm(p * 24.0)) * (0.40 + 0.60 * smoothstep(0.0, a * 0.35, -d));
        g += vec3<f32>(0.030, 0.105, 0.150) * exp(-l * 1.35 / a);
        let st = floor(p * 230.0); let tw = hash(st); let sd = length(fract(p * 230.0) - 0.5);
        g += vec3<f32>(0.35, 0.55, 0.62) * step(0.988, tw) * smoothstep(0.35, 0.0, sd) * (0.3 + 0.7 * hash(st + 9.0));
        c *= 1.0 - 0.55 * (1.0 - smoothstep(0.0, a * 0.22, d)) * (1.0 - ins);
        c = mix(c, g, ins);
        // Relief
        let s = max(a * 0.010, px * 0.6); let z = elf_height(el);
        let zx = elf_height(Elf(q + vec2<f32>(s, 0.0), a, hh)) - elf_height(Elf(q - vec2<f32>(s, 0.0), a, hh));
        let zy = elf_height(Elf(q + vec2<f32>(0.0, s), a, hh)) - elf_height(Elf(q - vec2<f32>(0.0, s), a, hh));
        let sh = elf_height(Elf(q - vec2<f32>(a * 0.02, a * 0.07), a, hh)); c *= 1.0 - 0.60 * clamp(sh, 0.0, 1.0);   // Schlagschatten
        let n = normalize(vec3<f32>(-zx, -zy, 2.0 * s / (a * 0.075)));
        var m = silver(n, vec3<f32>(0.92, 1.0, 0.98)) + vec3<f32>(0.03, 0.13, 0.19) * exp(-l * 1.1 / a) * (0.4 + 0.6 * z);
        c = mix(c, m, smoothstep(0.02, 0.22, z));
        let k = gem(q, a * 0.345, px); c = mix(c, k.rgb, k.a);
        c += vec3<f32>(0.05, 0.17, 0.25) * exp(-max(l - a * 0.3, 0.0) * 3.2 / a) * 0.55;            // Schein des Steins
        // kleine Steine in den Spitzen
        let t = vec2<f32>(q.x, abs(q.y) - (hh - a * 1.02)); let tr = a * 0.13;
        let ring = ridge(length(t) - tr * 1.2, a * 0.045); c = mix(c, silver(normalize(vec3<f32>(t / max(length(t), 1e-4) * (length(t) - tr * 1.2) / (a * 0.045), 0.7)), vec3<f32>(0.95, 1.0, 1.0)), smoothstep(0.0, 0.3, ring));
        let k2 = gem(t, tr, px); c = mix(c, k2.rgb, k2.a); c += vec3<f32>(0.04, 0.14, 0.20) * exp(-length(t) * 9.0 / a) * 0.6;
    }
    return c;
}

@fragment fn bezel(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let h = u.rect.w; let px = 1.0 / h;
    let e = Geo(pos.xy / h, vec2<f32>(u.win) / h, u.rect.xy / h, (u.rect.xy + u.rect.zw) / h, px); let p = e.p;
    let d = tube(pos.xy) / h;
    let g = normalize(vec2<f32>(tube(pos.xy + vec2<f32>(2.0, 0.0)) - tube(pos.xy - vec2<f32>(2.0, 0.0)), tube(pos.xy + vec2<f32>(0.0, 2.0)) - tube(pos.xy - vec2<f32>(0.0, 2.0))) + vec2<f32>(1e-5));
    var c: vec3<f32>;
    switch u.frame { case 2u: { c = case_silver(e); } case 3u: { c = case_elven(e); } default: { c = case_wood(e); } }

    // Blende um die Röhre: außen gewölbt, innen zum Glas hin abfallend
    let w = 0.034;
    let m = 1.0 - smoothstep(w - px, w, d);
    c *= 1.0 - 0.55 * (1.0 - smoothstep(w, w + 0.022, d + g.y * -0.006)) * (1.0 - m);
    let t = clamp(d / w, 0.0, 1.0);
    let slope = cos(clamp((t - 0.62) / 0.38, -1.0, 1.0) * 1.5708);        // Wulst
    var mold = vec3<f32>(0.028, 0.027, 0.026) * (0.9 + 0.2 * noise(p * 1100.0));
    let innerl = smoothstep(0.62, 0.0, t);                                // Innenfläche: unten hell, oben im Schatten
    mold *= 1.0 + innerl * g.y * 0.85;
    mold += vec3<f32>(0.075, 0.072, 0.068) * pow(max(slope, 0.0), 6.0) * (0.45 - 0.55 * g.y);
    mold *= 0.25 + 0.75 * smoothstep(0.0, 0.16, t);
    if (u.frame == 2u) {
        // glatte, fast schwarze Blende mit schmaler Silberkante
        mold = vec3<f32>(0.013, 0.014, 0.016) * (1.0 + 1.3 * innerl * g.y) + vec3<f32>(0.050, 0.054, 0.060) * smoothstep(0.10, 0.0, abs(t - 0.66)) * (0.5 - 0.5 * g.y);
        mold = mix(mold, vec3<f32>(0.36, 0.37, 0.39) * (0.70 - 0.45 * g.y), smoothstep(0.885, 0.915, t));
        mold *= 0.25 + 0.75 * smoothstep(0.0, 0.10, t);
    } else if (u.frame == 3u) {
        // Silberreif aus zwei Drähten mit eingelegtem dunklem Band
        let a1 = (t - 0.80) / 0.20; let a2 = (t - 0.34) / 0.10;
        mold = vec3<f32>(0.010, 0.026, 0.033) * (0.7 + 0.9 * innerl * max(g.y, 0.0));
        if (abs(a1) < 1.0) { mold = silver(normalize(vec3<f32>(g * a1, sqrt(1.0 - a1 * a1) + 0.05)), vec3<f32>(0.92, 1.0, 0.98)); }
        if (abs(a2) < 1.0) { mold = silver(normalize(vec3<f32>(g * a2, sqrt(1.0 - a2 * a2) + 0.05)), vec3<f32>(0.75, 0.82, 0.82)); }
        mold *= 0.20 + 0.80 * smoothstep(0.0, 0.22, t);
    }
    c = mix(c, mold, m);
    return vec4<f32>(pow(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2)), 1.0);
}
