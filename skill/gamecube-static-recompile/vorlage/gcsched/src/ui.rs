//! Fenster, Eingabe (Tastatur + Gamepad) und Einstellungsmenü (F1).
//! Das Menü liegt als eigene Ebene in Fensterauflösung über dem Bild (canvas.rs, present.rs), die Einstellungen in `settings.ini`.

use crate::canvas::{Canvas, Fonts, Image};
use crate::present::{picture_aspect, picture_x, side_panel, Presenter, CASES, FILTERS};
use crate::sysstat::{self, Sample};
use crate::{boot, discs};
use gilrs::{Axis, Button, EventType, Gilrs};
use minifb::{Key, KeyRepeat, Window, WindowOptions};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

macro_rules! keytab { ($($k:ident),* $(,)?) => { &[$((Key::$k, stringify!($k))),*] }; }
static KEYS: &[(Key, &str)] = keytab!(
    Key0, Key1, Key2, Key3, Key4, Key5, Key6, Key7, Key8, Key9,
    A, B, C, D, E, F, G, H, I, J, K, L, M, N, O, P, Q, R, S, T, U, V, W, X, Y, Z,
    F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12,
    Down, Left, Right, Up, Apostrophe, Backquote, Backslash, Comma, Equal, LeftBracket, Minus, Period, RightBracket,
    Semicolon, Slash, Backspace, Delete, End, Enter, Home, Insert, PageDown, PageUp, Space, Tab,
    LeftShift, RightShift, LeftCtrl, RightCtrl, LeftAlt, RightAlt,
    NumPad0, NumPad1, NumPad2, NumPad3, NumPad4, NumPad5, NumPad6, NumPad7, NumPad8, NumPad9,
    NumPadDot, NumPadSlash, NumPadAsterisk, NumPadMinus, NumPadPlus, NumPadEnter,
);
macro_rules! btntab { ($($k:ident),* $(,)?) => { &[$((Button::$k, stringify!($k))),*] }; }
static BUTTONS: &[(Button, &str)] = btntab!(
    South, East, North, West, C, Z, LeftTrigger, LeftTrigger2, RightTrigger, RightTrigger2,
    Select, Start, Mode, LeftThumb, RightThumb, DPadUp, DPadDown, DPadLeft, DPadRight,
);
fn key_name(k: Key) -> &'static str { KEYS.iter().find(|(x, _)| *x == k).map(|(_, n)| *n).unwrap_or("?") }
fn key_from(s: &str) -> Option<Key> { KEYS.iter().find(|(_, n)| *n == s).map(|(k, _)| *k) }
fn btn_name(b: Button) -> &'static str { BUTTONS.iter().find(|(x, _)| *x == b).map(|(_, n)| *n).unwrap_or("?") }
fn btn_from(s: &str) -> Option<Button> { BUTTONS.iter().find(|(_, n)| *n == s).map(|(b, _)| *b) }

/// (Kennung, Anzeigename, GC-Tastenbit; 0 = Stick-Richtung)
pub const ACTIONS: [(&str, &str, u64); 20] = [
    ("a", "A", 0x0100), ("b", "B", 0x0200), ("x", "X", 0x0400), ("y", "Y", 0x0800), ("start", "Start", 0x1000),
    ("z", "Z", 0x0010), ("l", "L", 0x0040), ("r", "R", 0x0020),
    ("up", "Steuerkreuz hoch", 0x0008), ("down", "Steuerkreuz runter", 0x0004), ("left", "Steuerkreuz links", 0x0001), ("right", "Steuerkreuz rechts", 0x0002),
    ("su", "Stick hoch", 0), ("sd", "Stick runter", 0), ("sl", "Stick links", 0), ("sr", "Stick rechts", 0),
    ("cu", "C-Stick hoch", 0), ("cd", "C-Stick runter", 0), ("cl", "C-Stick links", 0), ("cr", "C-Stick rechts", 0),
];
const NBTN: usize = 12; // die ersten 12 Aktionen sind Tasten (auch auf dem Gamepad belegbar)

/// Stufen der Leistungsanzeige, F2 schaltet weiter
const STATS: [&str; 4] = ["Aus", "Nur FPS", "FPS, CPU, GPU, RAM", "Alles mit CPU-Kernen"];

#[derive(Clone)]
pub struct Settings {
    pub aspect: u8,   // 0 = 4:3, 1 = 16:9, 2 = Fenster füllen
    pub scale: u8,    // 1 oder 2
    pub deadzone: u8, // Prozent
    pub skip_intro: bool,
    pub bright: u8,          // Helligkeit in Prozent (Gamma)
    pub boot: bool,          // Startanimation
    pub stats: u8,    // Index in STATS
    pub volume: u8,   // Prozent
    pub filter: u8,   // Index in present::FILTERS
    pub res: u8,      // interne Auflösung, 1..4 mal 640x480
    pub scan: u8,     // Stärke der Bildzeilen beim Röhrenfilter in Prozent
    pub frame: u8,  // Fernsehgehäuse um das Bild, 0 = aus (CASES; nur Röhrenfilter und 4:3)
    pub full: bool, // Vollbild
    pub sens: [u8; 2], // Empfindlichkeit linker Stick / C-Stick in Prozent
    pub kb: Vec<Key>,
    pub pad: Vec<Button>,
}

impl Settings {
    pub fn default() -> Settings {
        use Key::*;
        Settings {
            aspect: 0, scale: 1, deadzone: 15, skip_intro: false, boot: true, bright: 100, stats: 0, volume: 100, filter: 0, res: 3, scan: 70, frame: 1, full: false, sens: [100; 2],
            kb: vec![X, Z, S, A, Enter, W, Q, E, I, K, J, L, Up, Down, Left, Right, T, G, F, H],
            pad: vec![Button::South, Button::West, Button::East, Button::North, Button::Start, Button::RightTrigger,
                      Button::LeftTrigger2, Button::RightTrigger2, Button::DPadUp, Button::DPadDown, Button::DPadLeft, Button::DPadRight],
        }
    }
    fn path() -> String { std::env::var("GC_SETTINGS").unwrap_or_else(|_| "settings.ini".into()) }
    fn parse(&mut self, t: &str) {
        let s = self;
        for l in t.lines() {
            let Some((k, v)) = l.split_once('=') else { continue };
            let (k, v) = (k.trim(), v.trim());
            match k {
                "aspect" => s.aspect = v.parse().unwrap_or(0).min(2),
                "scale" => s.scale = v.parse().unwrap_or(1).clamp(1, 2),
                "skip_intro" => s.skip_intro = v == "1",
                "startup" => s.boot = v == "1",
                "bright" => s.bright = v.parse::<u32>().unwrap_or(100).clamp(50, 200) as u8,
                "stats" => s.stats = v.parse().unwrap_or(0).min(STATS.len() as u8 - 1),
                "filter" => s.filter = v.parse().unwrap_or(0).min(FILTERS.len() as u8 - 1),
                "res" => s.res = v.parse().unwrap_or(3).clamp(1, 4),
                "scan" => s.scan = v.parse().unwrap_or(70).min(100),
                "frame" => s.frame = v.parse::<u8>().unwrap_or(1).min(CASES.len() as u8 - 1),
                "sens_stick" => s.sens[0] = v.parse().unwrap_or(100).clamp(50, 200),
                "sens_cstick" => s.sens[1] = v.parse().unwrap_or(100).clamp(50, 200),
                "fullscreen" => s.full = v == "1",
                "volume" => s.volume = v.parse().unwrap_or(100).min(100),
                "deadzone" => s.deadzone = v.parse().unwrap_or(15).min(50),
                _ => {
                    if let Some(id) = k.strip_prefix("kb.") { if let (Some(i), Some(key)) = (ACTIONS.iter().position(|a| a.0 == id), key_from(v)) { s.kb[i] = key; } }
                    if let Some(id) = k.strip_prefix("pad.") { if let (Some(i), Some(b)) = (ACTIONS.iter().position(|a| a.0 == id), btn_from(v)) { if i < NBTN { s.pad[i] = b; } } }
                }
            }
        }
    }
    pub fn load() -> Settings {
        let mut s = Settings::default();
        if let Ok(t) = std::fs::read_to_string(Self::path()) {
            s.parse(&t);
        }
        crate::audio::VOLUME.store(s.volume as u32, std::sync::atomic::Ordering::Relaxed);
        s
    }
    pub fn save(&self) { let _ = std::fs::write(Self::path(), self.text()); }
    fn text(&self) -> String {
        let mut t = format!("aspect={}\nscale={}\ndeadzone={}\nskip_intro={}\nstats={}\nvolume={}\nfilter={}\nres={}\nscan={}\nframe={}\nsens_stick={}\nsens_cstick={}\n", self.aspect, self.scale, self.deadzone, self.skip_intro as u8, self.stats, self.volume, self.filter, self.res, self.scan, self.frame as u8, self.sens[0], self.sens[1]);
        for (i, a) in ACTIONS.iter().enumerate() {
            t += &format!("kb.{}={}\n", a.0, key_name(self.kb[i]));
            if i < NBTN { t += &format!("pad.{}={}\n", a.0, btn_name(self.pad[i])); }
        }
        t += &format!("fullscreen={}\nstartup={}\nbright={}\n", self.full as u8, self.boot as u8, self.bright);
        t
    }
}

/// Helligkeit verstellen: schmale Leiste, damit das Bild zu sehen ist
fn draw_brightness(c: &mut Canvas, f: &mut Fonts, st: &Settings) {
    let u = unit(c); let (w, h) = (c.w as f32, c.h as f32); let bw = (560.0 * u).min(w - 24.0 * u); let (x, y) = ((w - bw) / 2.0, h - 110.0 * u); let cy = y + 26.0 * u;
    c.rect(x, y, bw, 72.0 * u, 12.0 * u, 0x10141F, 0.88);
    c.text(f, x + 22.0 * u, cy, "Helligkeit", 18.0 * u, true, 0xF2D48A);
    let v = format!("{} %", st.bright); let vw = f.width(&v, 18.0 * u, true); c.text(f, x + bw - 22.0 * u - vw, cy, &v, 18.0 * u, true, 0xFFFFFF);
    let (tx, tw) = (x + 136.0 * u, bw - 136.0 * u - 92.0 * u); let k = (st.bright as f32 - 50.0) / 150.0;
    c.rect(tx, cy - 3.0 * u, tw, 6.0 * u, 3.0 * u, 0x3A4258, 1.0); c.rect(tx, cy - 3.0 * u, (tw * k).max(6.0 * u), 6.0 * u, 3.0 * u, 0x5E8FE8, 1.0);
    c.rect(tx + tw / 3.0 - 1.0 * u, cy - 7.0 * u, 2.0 * u, 14.0 * u, 0.0, 0x8490AE, 1.0);   // 100 %
    c.rect(tx + tw * k - 8.0 * u, cy - 8.0 * u, 16.0 * u, 16.0 * u, 8.0 * u, 0xFFFFFF, 1.0);
    c.text(f, x + 22.0 * u, y + 54.0 * u, "Links/rechts: ändern   ·   Esc/B: zurück zum Menü", 14.0 * u, false, 0x8490AE);
}

/// GameCube-Controller mit der Belegung an jeder Taste, im Rechteck `r`
fn draw_pad(c: &mut Canvas, f: &mut Fonts, st: &Settings, s: &crate::gcpad::State, r: [f32; 4], u: f32) {
    use crate::gcpad::{self, AT, BOTH, CSTICK, HALF, STICK};
    // Beschriftung: Taste, Platz (Mitte x in Controllermaßen, Reihe: -2 -1 oben, 1 2 unten)
    const TAGS: [(usize, &str, f32, i32); 10] = [(6, "L", -0.80, -2), (4, "Start", -0.04, -2), (5, "Z", 0.56, -2), (STICK, "Stick", -0.42, -1), (3, "Y", 0.27, -1), (7, "R", 0.84, -1),
        (8, "Steuerkreuz", -0.50, 1), (1, "B", 0.40, 1), (2, "X", 0.86, 1), (CSTICK, "C-Stick", 0.02, 2)];
    let (iw, th) = (r[2].floor(), 46.0 * u); let ih = iw * gcpad::ASPECT; let k = iw / 2.0 / HALF; let (mx, my) = (r[0] + iw / 2.0, r[1] + r[3] / 2.0);
    let top = (my - ih / 2.0).round(); gcpad::cached(iw as usize, 0x10141F, s, |im| c.image_zoom(r[0].round(), top, 1.0, im));
    let pos = |p: [f32; 2]| [mx + p[0] * k, my + p[1] * k];
    let mut tag = |c: &mut Canvas, i: usize, name: &str, x: f32, row: i32| {
        let sel = s.sel.is_some_and(|v| v == i || (v == BOTH && i >= STICK) || (i == 8 && (8..12).contains(&v)));
        let what = match i {
            STICK => "Linker Stick".into(), CSTICK => "Rechter Stick".into(),
            8 => { let v = s.sel.filter(|v| (8..12).contains(v)); let std = Settings::default().pad; if v.is_none() && st.pad[8..12] == std[8..12] { "Steuerkreuz".to_string() } else { let v = v.unwrap_or(8); format!("{}: {}", ["hoch", "runter", "links", "rechts"][v - 8], btn_label(st.pad[v])) } }
            _ => btn_label(st.pad[i]).to_string() };
        let (n, w) = (14.0 * u, 13.0 * u); let what = f.fit(&what, w, false, 150.0 * u); let (nw, ww) = (f.width(name, n, true), f.width(&what, w, false)); let half = nw.max(ww) / 2.0 + 2.0 * u;
        let tx = (mx + x * k).clamp(r[0] + half, r[0] + r[2] - half);
        let edge = ih / 2.0 + 4.0 * u + (row.abs() - 1) as f32 * th; let ty = if row < 0 { my - edge - th } else { my + edge };           // Oberkante der Beschriftung
        let a = pos(if i == 8 { [-0.30, 0.25] } else { AT[i] }); let b = [tx, if row < 0 { ty + th - 6.0 * u } else { ty + 4.0 * u }];
        let col = if sel { 0xF2D48A } else { 0x8FA3D0 };
        c.line(a, b, 1.5 * u, col, if sel { 1.0 } else { 0.75 }); c.rect(a[0] - 3.0 * u, a[1] - 3.0 * u, 6.0 * u, 6.0 * u, 3.0 * u, col, 1.0);
        c.text(f, tx - nw / 2.0, ty + 14.0 * u, name, n, true, if sel { 0xF2D48A } else { 0xFFFFFF }); c.text(f, tx - ww / 2.0, ty + 31.0 * u, &what, w, false, if sel { 0xF2D48A } else { 0xAEBBD8 });
    };
    for (i, name, x, row) in TAGS { tag(c, i, name, x, row); }
    tag(c, 0, "A", 0.62, 2);
}

/// Lesbare Namen für die Belegungsseiten
fn btn_label(b: Button) -> &'static str {
    match b { Button::South => "Untere Taste", Button::East => "Rechte Taste", Button::North => "Obere Taste", Button::West => "Linke Taste",
        Button::LeftTrigger => "L1", Button::LeftTrigger2 => "L2", Button::RightTrigger => "R1", Button::RightTrigger2 => "R2",
        Button::LeftThumb => "Linker Stick gedrückt", Button::RightThumb => "Rechter Stick gedrückt", Button::Mode => "Home",
        Button::DPadUp => "Steuerkreuz hoch", Button::DPadDown => "Steuerkreuz runter", Button::DPadLeft => "Steuerkreuz links", Button::DPadRight => "Steuerkreuz rechts",
        b => btn_name(b) }
}
fn key_label(k: Key) -> &'static str {
    match k { Key::Up => "Pfeil hoch", Key::Down => "Pfeil runter", Key::Left => "Pfeil links", Key::Right => "Pfeil rechts", Key::Enter => "Eingabe", Key::Space => "Leertaste",
        Key::Backspace => "Rücktaste", Key::Delete => "Entfernen", Key::Tab => "Tabulator", Key::LeftShift => "Umschalt links", Key::RightShift => "Umschalt rechts",
        Key::LeftCtrl => "Ctrl links", Key::RightCtrl => "Ctrl rechts", Key::LeftAlt => "Option links", Key::RightAlt => "Option rechts", k => key_name(k) }
}

// ---------------------------------------------------------------- Menü
#[derive(PartialEq, Clone, Copy)]
enum Page { Main, Display, Keys, Pad, Card, Cover }

struct Item { label: String, value: String, adj: bool }

struct Menu { open: bool, page: Page, cur: usize, capture: bool, armed: bool, msg: String, cover: CoverView, preview: bool }   // armed: Zurücksetzen wartet auf Bestätigung

enum Nav { None, Up, Down, Left, Right, Ok, Back }

struct Gp { gilrs: Option<Gilrs> }

impl Gp {
    fn name(&self) -> Option<String> {
        self.gilrs.as_ref()?.gamepads().find(|(_, g)| g.is_connected()).map(|(_, g)| g.name().to_string())
    }
}

fn aspect_name(a: u8) -> &'static str { ["4:3", "16:9 (Breitbild)", "Fenster füllen"][a as usize] }

fn card_path() -> std::path::PathBuf { std::env::var_os("GC_MEMCARD").unwrap_or("memcard_A.raw".into()).into() }
fn slot_name(n: usize) -> String { format!("memcard_slot{n}.raw") }

/// Womit das Programm neu gestartet wird: die App über macOS (kommt so in den Vordergrund), ein loses Programm direkt
fn relaunch_command(exe: &std::path::Path, args: &[String]) -> (std::path::PathBuf, Vec<String>) {
    match exe.ancestors().find(|p| p.extension().is_some_and(|e| e == "app")) {
        Some(app) => ("/usr/bin/open".into(), vec!["-n".into(), app.display().to_string()]),
        None => (exe.into(), args.to_vec()),
    }
}
/// Konsole zurücksetzen: wie die Reset-Taste beginnt das Spiel ganz von vorn, hier durch einen Neustart des Programms
fn reset_console() -> Result<(), String> {
    let (cmd, args) = relaunch_command(&std::env::current_exe().map_err(|e| e.to_string())?, &std::env::args().skip(1).collect::<Vec<_>>());
    let open = cmd.ends_with("open");
    let mut p = std::process::Command::new(cmd).args(args).spawn().map_err(|e| e.to_string())?;
    if open && !p.wait().is_ok_and(|s| s.success()) { return Err("macOS hat die App nicht gestartet".into()); }
    std::process::exit(0)
}

impl Menu {
    /// „Konsole zurücksetzen“ gewählt: erst nachfragen, beim zweiten Mal `true`. Nie mitten im Speichern.
    fn reset_pressed(&mut self, s: crate::save::Save) -> bool {
        if s == crate::save::Save::Busy { self.armed = false; self.msg = "Es wird gerade gespeichert, bitte kurz warten.".into(); return false; }
        if self.armed { return true; }
        self.armed = true; self.msg = "Ungespeichertes geht verloren: noch einmal drücken".into();
        false
    }
    /// Speicherkartenseite: 0–2 sichern, 3–5 wiederherstellen. Fragt nach, bevor etwas ersetzt wird; `true` = wiederhergestellt, jetzt neu starten.
    /// Beim Verstellen der Helligkeit steht nur eine Leiste unten im Bild. Jede andere Eingabe bringt das Menü zurück.
    fn leave_preview(&mut self, nav: &Nav) -> bool {
        let out = self.preview && matches!(nav, Nav::Up | Nav::Down | Nav::Ok | Nav::Back); if out { self.preview = false; } out
    }
    fn card_pressed(&mut self, i: usize, dir: &std::path::Path, card: &std::path::Path) -> bool {
        let n = i % 3 + 1; let slot = dir.join(slot_name(n)); let sure = std::mem::take(&mut self.armed);
        if i >= 3 && !slot.exists() { self.msg = format!("Slot {n} ist leer."); return false; }
        if !sure && slot.exists() {
            self.armed = true;
            self.msg = if i < 3 { format!("Slot {n} überschreiben? Dann noch einmal drücken") } else { "Karte ersetzen und neu starten? Dann noch einmal drücken".into() };
            return false;
        }
        let r = if i < 3 { crate::card::backup(card, &slot) } else { crate::card::restore(card, &slot, &dir.join("memcard_vor_wiederherstellung.raw")) };
        let ok = r.is_ok(); self.msg = match r { Ok(()) if i < 3 => format!("Gesichert in Slot {n}."), Ok(()) => "Wiederhergestellt.".into(), Err(e) => e };
        ok && i >= 3
    }
    fn items(&self, st: &Settings, gp: &Gp) -> (String, Vec<Item>) {
        let go = |t: &str| Item { label: t.into(), value: String::new(), adj: false };
        let val = |t: &str, v: String| Item { label: t.into(), value: v, adj: false };
        let adj = |t: &str, v: String| Item { label: t.into(), value: v, adj: true };
        let onoff = |b: bool| if b { "An".to_string() } else { "Aus".to_string() };
        match self.page {
            Page::Main => ("Einstellungen".into(), vec![val("Jetzt speichern", crate::save::state().text().into()), go("Bild, Ton und Start"), go("Tastaturbelegung"), go("Controller"), go("Speicherkarte"), go("Spielhülle ansehen"),
                go("Auf Standard zurücksetzen"), go("Menü schließen"), go("Konsole zurücksetzen"), go("Spiel beenden")]),
            Page::Card => {
                let mut v = Vec::new();
                let at = |p: std::path::PathBuf| crate::card::saved_at(&p).map(crate::card::date);
                for t in ["Sichern in", "Wiederherstellen aus"] { for i in 1..=3 { v.push(val(&format!("{t} Slot {i}"), at(slot_name(i).into()).unwrap_or("leer".into()))); } }
                v.push(go("Im Finder zeigen")); v.push(go("Zurück"));
                (match at(card_path()) { Some(d) => format!("Speicherkarte (Stand: {d})"), None => "Speicherkarte".into() }, v)
            }
            Page::Display => ("Bild, Ton und Start".into(), vec![
                adj("Seitenverhältnis", aspect_name(st.aspect).into()), adj("Fenstergröße", format!("{}x", st.scale)), adj("Auflösung des Spiels", format!("{}x ({} × {})", st.res, 640 * st.res as u32, 480 * st.res as u32)),
                adj("Helligkeit", format!("{} %", st.bright)), adj("Bildfilter", FILTERS[st.filter as usize].into()), adj("Bildzeilen (bei Röhre)", format!("{} %", st.scan)), adj("Fernsehgehäuse (bei Röhre und 4:3)", CASES[st.frame as usize].into()),
                adj("Lautstärke", format!("{} %", st.volume)), if boot::file().is_some() { adj("Startanimation", onoff(st.boot)) } else { val("Startanimation", "kein Video vorhanden".into()) }, adj("Intro überspringen", onoff(st.skip_intro)), adj("Leistungsanzeige (F2)", STATS[st.stats as usize].into()), adj("Vollbild (F3)", onoff(st.full)), go("Zurück")]),
            Page::Cover => (crate::spiel::NAME.into(), vec![go("Zurück")]),
            Page::Keys => {
                let mut v: Vec<Item> = ACTIONS.iter().enumerate().map(|(i, a)| val(a.1, if self.capture && i == self.cur { "Taste drücken …".into() } else { key_label(st.kb[i]).into() })).collect();
                v.push(go("Zurück"));
                ("Tastaturbelegung".into(), v)
            }
            Page::Pad => {
                let mut v: Vec<Item> = (0..NBTN).map(|i| val(ACTIONS[i].1, if self.capture && i == self.cur { "Taste drücken …".into() } else { btn_label(st.pad[i]).into() })).collect();
                v.push(adj("Empfindlichkeit linker Stick", format!("{} %", st.sens[0])));
                v.push(adj("Empfindlichkeit C-Stick (Kamera)", format!("{} %", st.sens[1])));
                v.push(adj("Totzone der Sticks", format!("{} %", st.deadzone)));
                v.push(go("Zurück"));
                (match gp.name() { Some(n) => format!("Controller: {n}"), None => "Controller (keiner erkannt)".into() }, v)
            }
        }
    }

    /// Verarbeitet Eingaben; liefert true, wenn das Fenster neu aufgebaut werden muss.
    fn update(&mut self, win: &Window, nav: &Nav, pad_btn: Option<Button>, st: &mut Settings, gp: &Gp) -> bool {
        let n = self.items(st, gp).1.len();
        let mut refit = false;
        if self.leave_preview(nav) { return false; }
        if self.capture {
            if win.is_key_pressed(Key::Escape, KeyRepeat::No) { self.capture = false; return false; }
            match self.page {
                Page::Keys => {
                    for k in win.get_keys_pressed(KeyRepeat::No) {
                        if KEYS.iter().any(|(x, _)| *x == k) { st.kb[self.cur] = k; st.save(); self.capture = false; break; }
                    }
                }
                Page::Pad => {
                    if let Some(b) = pad_btn { if BUTTONS.iter().any(|(x, _)| *x == b) { st.pad[self.cur] = b; st.save(); self.capture = false; } }
                }
                _ => self.capture = false,
            }
            return false;
        }
        match nav {
            Nav::Up => { self.msg.clear(); self.armed = false; self.cur = (self.cur + n - 1) % n; }
            Nav::Down => { self.msg.clear(); self.armed = false; self.cur = (self.cur + 1) % n; }
            Nav::Back => { self.msg.clear(); self.armed = false; if self.page == Page::Main { self.open = false; } else { self.page = Page::Main; self.cur = 0; } }
            Nav::Left | Nav::Right | Nav::Ok => {
                let dir: i32 = if matches!(nav, Nav::Left) { -1 } else { 1 };
                match (self.page, self.cur) {
                    (Page::Main, 0) if matches!(nav, Nav::Ok) => { if crate::save::request() { self.open = false; } }
                    (Page::Main, 1) if matches!(nav, Nav::Ok) => { self.page = Page::Display; self.cur = 0; }
                    (Page::Main, 2) if matches!(nav, Nav::Ok) => { self.page = Page::Keys; self.cur = 0; }
                    (Page::Main, 3) if matches!(nav, Nav::Ok) => { self.page = Page::Pad; self.cur = 0; }
                    (Page::Main, 4) if matches!(nav, Nav::Ok) => { self.page = Page::Card; self.cur = 0; self.msg.clear(); }
                    (Page::Main, 5) if matches!(nav, Nav::Ok) => { self.page = Page::Cover; self.cur = 0; self.cover = CoverView::new(); }
                    (Page::Main, 6) if matches!(nav, Nav::Ok) => { let d = Settings::default(); st.kb = d.kb; st.pad = d.pad; st.deadzone = d.deadzone; st.sens = d.sens; st.stats = d.stats; st.save(); self.msg = "Belegung und Sticks sind zurückgesetzt.".into(); }
                    (Page::Main, 7) if matches!(nav, Nav::Ok) => self.open = false,
                    (Page::Main, 8) if matches!(nav, Nav::Ok) => { if self.reset_pressed(crate::save::state()) { if let Err(e) = reset_console() { self.msg = format!("Neustart fehlgeschlagen: {e}"); } } }
                    (Page::Main, 9) if matches!(nav, Nav::Ok) => std::process::exit(0),
                    (Page::Display, 0) => { st.aspect = ((st.aspect as i32 + dir).rem_euclid(3)) as u8; st.save(); refit = true; }
                    (Page::Display, 1) => { st.scale = if st.scale == 1 { 2 } else { 1 }; st.save(); refit = true; }
                    (Page::Display, 2) => { st.res = (st.res as i32 + dir).clamp(1, 4) as u8; st.save(); crate::RES.store(st.res as u32, Ordering::Relaxed); }
                    (Page::Display, 3) if !matches!(nav, Nav::Ok) => { st.bright = (st.bright as i32 + dir * 10).clamp(50, 200) as u8; st.save(); self.preview = true; }
                    (Page::Display, 3) => self.preview = true,
                    (Page::Display, 4) => { st.filter = (st.filter as i32 + dir).rem_euclid(FILTERS.len() as i32) as u8; st.save(); refit = true; }
                    (Page::Display, 5) => { st.scan = (st.scan as i32 + 10 * dir).clamp(0, 100) as u8; st.save(); }
                    (Page::Display, 6) => { st.frame = (st.frame as i32 + dir).rem_euclid(CASES.len() as i32) as u8; st.save(); refit = true; }
                    (Page::Display, 7) => { st.volume = (st.volume as i32 + 10 * dir).clamp(0, 100) as u8; st.save(); crate::audio::VOLUME.store(st.volume as u32, Ordering::Relaxed); }
                    (Page::Display, 8) => if boot::file().is_some() { st.boot = !st.boot; st.save(); }
                    (Page::Display, 9) => { st.skip_intro = !st.skip_intro; SKIP_INTRO.store(st.skip_intro, Ordering::Relaxed); st.save(); }
                    (Page::Display, 10) => { st.stats = (st.stats as i32 + dir).rem_euclid(STATS.len() as i32) as u8; st.save(); }
                    (Page::Display, 11) => st.full = !st.full,   // das Fenster folgt in window_loop
                    (Page::Display, 12) if matches!(nav, Nav::Ok) => { self.page = Page::Main; self.cur = 1; }
                    (Page::Card, i) if i < 6 && matches!(nav, Nav::Ok) => {
                        if crate::save::state() == crate::save::Save::Busy { self.armed = false; self.msg = "Es wird gerade gespeichert, bitte kurz warten.".into(); }
                        else if self.card_pressed(i, std::path::Path::new(""), &card_path()) {
                            if reset_console().is_err() { self.msg = "Wiederhergestellt. Bitte das Programm beenden und neu starten.".into(); }
                        }
                    }
                    (Page::Card, 6) if matches!(nav, Nav::Ok) => {
                        let ok = std::process::Command::new("/usr/bin/open").arg("-R").arg(card_path()).status().is_ok_and(|s| s.success());
                        if !ok { self.msg = "Der Finder ließ sich nicht öffnen.".into(); }
                    }
                    (Page::Card, 7) if matches!(nav, Nav::Ok) => { self.page = Page::Main; self.cur = 4; }
                    (Page::Keys, i) if i < ACTIONS.len() && matches!(nav, Nav::Ok) => self.capture = true,
                    (Page::Keys, i) if i == ACTIONS.len() && matches!(nav, Nav::Ok) => { self.page = Page::Main; self.cur = 2; }
                    (Page::Pad, i) if i < NBTN && matches!(nav, Nav::Ok) => self.capture = true,
                    (Page::Pad, i) if i == NBTN || i == NBTN + 1 => { let v = &mut st.sens[i - NBTN]; *v = (*v as i32 + dir * 10).clamp(50, 200) as u8; st.save(); }
                    (Page::Pad, i) if i == NBTN + 2 => { st.deadzone = (st.deadzone as i32 + dir * 5).clamp(0, 50) as u8; st.save(); }
                    (Page::Pad, i) if i == NBTN + 3 && matches!(nav, Nav::Ok) => { self.page = Page::Main; self.cur = 3; }
                    _ => {}
                }
            }
            Nav::None => {}
        }
        refit
    }

    fn draw(&self, c: &mut Canvas, f: &mut Fonts, st: &Settings, gp: &Gp, covers: &[Image], pad_now: u64) {
        if self.preview { return draw_brightness(c, f, st); }
        if self.page == Page::Cover { return self.draw_cover(c, f, covers); }
        let (title, items) = self.items(st, gp);
        let u = unit(c); let (w, h) = (c.w as f32, c.h as f32);
        let (row, fs, pad) = (33.0 * u, 18.0 * u, 26.0 * u);
        let (head, foot) = (66.0 * u, 64.0 * u);
        let vis = (((h - 24.0 * u - head - foot) / row) as usize).clamp(3, items.len().max(3)).min(items.len());
        let first = self.cur.saturating_sub(vis / 2).min(items.len() - vis);
        let bw = (if self.page == Page::Pad { 1120.0 * u } else { 760.0 * u }).min(w - 24.0 * u); let bh = head + foot + vis as f32 * row;
        let (bx, by) = (((w - bw) / 2.0).round(), ((h - bh) / 2.0).round());
        c.rect(0.0, 0.0, w, h, 0.0, 0x000000, 0.35);
        c.rect(bx, by, bw, bh, 14.0 * u, 0x10141F, 1.0);
        // Hauptseite: Vorderseite der Hülle rechts im Fenster, die Liste bekommt den Rest
        let mut lw = bw;
        if let (Page::Main, Some(im)) = (&self.page, covers.first()) {
            let ih = bh - 2.0 * pad; let iw = ih * im.w as f32 / im.h as f32;
            picture(c, bx + bw - pad - iw, by + pad, iw, ih, u, im); lw -= iw + pad;
        }
        if self.page == Page::Pad { lw = 450.0 * u; draw_pad(c, f, st, &pad_view(pad_now, self.cur), [bx + lw, by + 14.0 * u, bw - lw - 14.0 * u, bh - 28.0 * u], u); }
        let t = f.fit(&title, 24.0 * u, true, lw - 2.0 * pad); c.text(f, bx + pad, by + 36.0 * u, &t, 24.0 * u, true, 0xF2D48A);
        c.rect(bx + pad, by + head - 8.0 * u, lw - 2.0 * pad, (1.0 * u).max(1.0), 0.0, 0x4A5470, 1.0);
        for (r, i) in (first..first + vis).enumerate() {
            let it = &items[i]; let y = by + head + r as f32 * row; let cy = y + row / 2.0; let sel = i == self.cur;
            if sel { c.rect(bx + 12.0 * u, y + 1.0 * u, lw - 24.0 * u, row - 2.0 * u, 7.0 * u, 0x3563B0, 1.0); }
            // Wert rechts (höchstens 45 % der Breite), Beschriftung bekommt den Rest: Überlagerung ist ausgeschlossen
            let arrow = if it.adj { 20.0 * u } else { 0.0 };
            let v = f.fit(&it.value, fs, false, lw * 0.45); let vw = f.width(&v, fs, false);
            let vx = bx + lw - pad - arrow - vw;
            if !v.is_empty() {
                c.text(f, vx, cy, &v, fs, false, if sel { 0xFFFFFF } else { 0xAEBBD8 });
                if it.adj { let col = if sel { 0xFFFFFF } else { 0x66738F }; c.text(f, vx - 16.0 * u, cy, "‹", fs, false, col); c.text(f, bx + lw - pad - 10.0 * u, cy, "›", fs, false, col); }
            }
            let end = if v.is_empty() { bx + lw - pad } else { vx - 34.0 * u };
            let l = f.fit(&it.label, fs, false, end - bx - pad); c.text(f, bx + pad, cy, &l, fs, false, if sel { 0xFFFFFF } else { 0xD8DEEC });
        }
        if vis < items.len() {   // Bildlaufanzeige
            let (ty, th) = (by + head, vis as f32 * row); let k = th / items.len() as f32;
            c.rect(bx + lw - 8.0 * u, ty + first as f32 * k, 3.0 * u, vis as f32 * k, 1.5 * u, 0x6F7FA6, 1.0);
        }
        let y = by + bh - foot;
        if !self.msg.is_empty() { let m = f.fit(&self.msg, 15.0 * u, false, lw - 2.0 * pad); c.text(f, bx + pad, y + 16.0 * u, &m, 15.0 * u, false, 0x8FE39A); }
        let help = if self.capture { "Neue Taste drücken   ·   Esc: abbrechen" } else { "Pfeile: wählen, ändern   ·   Eingabe/A: öffnen   ·   Esc/B: zurück" };
        let t = f.fit(help, 14.0 * u, false, lw - 2.0 * pad); c.text(f, bx + pad, y + 42.0 * u, &t, 14.0 * u, false, 0x8490AE);
    }

    /// Vorder- und Rückseite der Hülle nebeneinander
    fn draw_cover(&self, c: &mut Canvas, f: &mut Fonts, covers: &[Image]) {
        let u = unit(c); let (w, h) = (c.w as f32, c.h as f32); let pad = 26.0 * u;
        if let (1.., Some(im)) = (self.cover.zoom, covers.get(self.cover.sel)) {
            let mut v = CoverView { sel: 0, zoom: self.cover.zoom, at: self.cover.at };
            let [x, y, k] = v.place([w, h], [im.w as f32, im.h as f32], [0.0; 2]);
            c.rect(0.0, 0.0, w, h, 1.0, 0x05070C, 1.0); c.image_zoom(x, y, k, im);
            let t = if v.zoom < 4 { format!("Eingabe/A: Zoom {}x   ·   Pfeile/Stick: bewegen   ·   Esc/B: Übersicht", v.zoom + 1) } else { "Eingabe/A: ganzes Bild   ·   Pfeile/Stick: bewegen   ·   Esc/B: Übersicht".into() };
            let tw = f.width(&t, 14.0 * u, false); let x = (w - tw) / 2.0;
            c.rect(x - 12.0 * u, h - 40.0 * u, tw + 24.0 * u, 28.0 * u, 7.0 * u, 0x000000, 0.7); c.text(f, x, h - 26.0 * u, &t, 14.0 * u, false, 0xD0D8F0);
            return;
        }
        let ih = (560.0 * u).min(h - 130.0 * u); let ws: Vec<f32> = covers.iter().map(|i| ih * i.w as f32 / i.h as f32).collect();
        let k = ((w - 24.0 * u - pad * (covers.len() + 1) as f32) / ws.iter().sum::<f32>().max(1.0)).min(1.0); let ih = if covers.is_empty() { 40.0 * u } else { ih * k };
        let bw = (ws.iter().sum::<f32>() * k + pad * (covers.len() + 1) as f32).max(560.0 * u); let bh = ih + pad + 44.0 * u;
        let (bx, by) = (((w - bw) / 2.0).round(), ((h - bh) / 2.0).round());
        c.rect(0.0, 0.0, w, h, 0.0, 0x000000, 0.6);
        c.rect(bx, by, bw, bh, 14.0 * u, 0x10141F, 1.0);
        let mut x = bx + pad;
        for (i, (im, iw)) in covers.iter().zip(&ws).enumerate() {
            if i == self.cover.sel { c.rect(x - 5.0 * u, by + pad - 5.0 * u, iw * k + 10.0 * u, ih + 10.0 * u, 5.0 * u, 0xF2D48A, 1.0); }
            picture(c, x, by + pad, iw * k, ih, u, im); x += iw * k + pad; }
        if covers.is_empty() { c.text(f, bx + pad, by + pad + ih / 2.0, "Keine Bilder gefunden (cover/front.png und cover/back.png)", 16.0 * u, false, 0xD8DEEC); }
        c.text(f, bx + pad, by + bh - 21.0 * u, "Links/rechts: wählen   ·   Eingabe/A: vergrößern   ·   Esc/B: zurück", 14.0 * u, false, 0x8490AE);
    }
}

/// Coverseite: Übersicht (zoom 0) oder ein Bild vergrößert; zoom 1 = ganzes Bild im Fenster. `at` = Bildmitte im Fenster, 0..1.
struct CoverView { sel: usize, zoom: u32, at: [f32; 2] }
impl CoverView {
    fn new() -> CoverView { CoverView { sel: 0, zoom: 0, at: [0.5; 2] } }
    /// Eingabe verarbeiten; `true` = zurück ins Menü
    fn nav(&mut self, nav: &Nav, count: usize) -> bool {
        match (nav, self.zoom) {
            (Nav::Back, 0) => return true,
            (Nav::Ok, 0) if count == 0 => return true,
            (Nav::Back, _) => self.zoom = 0,
            (Nav::Ok, z) => { if z == 0 { self.at = [0.5; 2]; } self.zoom = z % 4 + 1; }
            (Nav::Left | Nav::Right, 0) if count > 0 => self.sel = (self.sel + 1) % count,
            _ => {}
        }
        false
    }
    /// Um `by` (in Fensterhöhen) verschieben. Liefert linke obere Ecke und Maßstab; der Bildrand bleibt am Fensterrand stehen.
    fn place(&mut self, win: [f32; 2], im: [f32; 2], by: [f32; 2]) -> [f32; 3] {
        let k = (win[0] / im[0]).min(win[1] / im[1]) * self.zoom.max(1) as f32; let mut o = [0.0, 0.0, k];
        for i in 0..2 {
            let size = im[i] * k; let half = win[i] / 2.0 / size;
            self.at[i] = if half >= 0.5 { 0.5 } else { (self.at[i] + by[i] * win[1] / size).clamp(half, 1.0 - half) };
            o[i] = win[i] / 2.0 - self.at[i] * size;
        }
        o
    }
}

fn picture(c: &mut Canvas, x: f32, y: f32, w: f32, h: f32, u: f32, im: &Image) {
    c.rect(x - 2.0 * u, y - 2.0 * u, w + 4.0 * u, h + 4.0 * u, 3.0 * u, 0x4A5470, 1.0);
    c.image(x, y, w, h, im);
}
/// Vorder- und Rückseite aus dem App-Bundle, sonst aus `cover/` im Arbeitsordner
fn load_covers() -> Vec<Image> {
    let res = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join("../Resources")));
    ["front.png", "back.png"].iter().filter_map(|n| res.as_ref().and_then(|r| Image::load_png(&r.join(n))).or_else(|| Image::load_png(&std::path::Path::new("cover").join(n)))).collect()
}

/// Maßstab der Menüebene: 1,0 bei einem Fenster mit 960x720 Pixeln
fn unit(c: &Canvas) -> f32 { (c.w as f32 / 960.0).min(c.h as f32 / 720.0).max(0.5) }

// ---------------------------------------------------------------- Fenster und Eingabe
fn make_window() -> Window {
    let mut win = Window::new(crate::spiel::NAME, 640, 480, WindowOptions { resize: true, ..Default::default() }).expect("Fenster");
    win.set_target_fps(0);  // kein eigener Limiter: es wird genau dann gezeichnet, wenn das Spiel ein neues Bild liefert
    win
}

/// Gleicht die Einstellung „Vollbild“ mit dem Fenster ab. Zeiten in Sekunden.
struct FullSync { seen: bool, last: f64, tries: u32 }
#[derive(PartialEq, Debug)]
enum Full { Same, Changed, Toggle }
impl FullSync {
    fn new() -> FullSync { FullSync { seen: false, last: f64::MIN, tries: 0 } }
    /// `is`: Zustand des Fensters, `want`: Einstellung (Menü, F3). Ein Wechsel am Fenster selbst (grüner Knopf) ändert die Einstellung.
    /// macOS ignoriert das Umschalten während anderer Übergänge, etwa solange sich eine gerade beendete Instanz abbaut: dann wiederholen.
    fn step(&mut self, is: bool, want: &mut bool, now: f64) -> Full {
        if is != self.seen { self.seen = is; self.tries = 0; *want = is; return Full::Changed; }
        if *want == is { self.tries = 0; return Full::Same; }
        if now - self.last < 1.5 { return Full::Same; }
        if self.tries >= 5 { self.tries = 0; *want = is; return Full::Same; }
        self.tries += 1; self.last = now;
        Full::Toggle
    }
}

/// Select (View, Create, −) oder Home öffnet und schließt das Menü, solange die Taste nicht fürs Spiel belegt ist. Der GameCube kennt beide nicht.
fn opens_menu(b: Button, st: &Settings) -> bool { matches!(b, Button::Select | Button::Mode) && !st.pad.contains(&b) }

/// Tasten, die die Startanimation überspringen: alle Spieltasten, Eingabe, Leertaste und Esc
fn skips_boot(k: Key, st: &Settings) -> bool { matches!(k, Key::Enter | Key::Space | Key::Escape) || st.kb.contains(&k) }

static SKIP_INTRO: AtomicBool = AtomicBool::new(false);
/// Für launcher/intro_hle.cpp: Vorspann abbrechen? Ohne Fenster entscheidet GC_SKIPINTRO.
#[no_mangle]
pub extern "C" fn gcskip_intro() -> u32 { (SKIP_INTRO.load(Ordering::Relaxed) || std::env::var("GC_SKIPINTRO").is_ok()) as u32 }

/// Tasten aus GC_SCRIPT und GC_AUTOA für Eingabeschritt `n` (60 pro Sekunde).
pub(crate) fn script_pad(n: u64) -> u64 {
    let mut b: u64 = 0;
    // Skripteingabe: GC_SCRIPT="Frame:Taste,..." (Tasten: a b x y start up down left right z l r), 6 Frames gedrückt
    {
        use std::sync::OnceLock;
        static SCRIPT: OnceLock<Vec<(u64, u64)>> = OnceLock::new();
        let sc = SCRIPT.get_or_init(|| std::env::var("GC_SCRIPT").ok().map(|v| v.split(',').filter_map(|e| {
            let (f, t) = e.split_once(':')?;
            let bit = match t.trim() { "a" => 0x0100, "b" => 0x0200, "x" => 0x0400, "y" => 0x0800, "start" => 0x1000, "left" => 1, "right" => 2,
                "down" => 4, "up" => 8, "z" => 0x10, "r" => 0x20, "l" => 0x40, _ => return None };
            Some((f.trim().parse().ok()?, bit))
        }).collect()).unwrap_or_default());
        for (f, bit) in sc { if n >= *f && n < *f + 6 { b |= *bit; } }
        // GC_STICK="<Bild>:<x>:<y>:<Dauer>,...": Analogstick, -100..100
        static STICK: OnceLock<Vec<[i64; 4]>> = OnceLock::new();
        for [f, x, y, d] in STICK.get_or_init(|| std::env::var("GC_STICK").ok().map(|v| v.split(',').filter_map(|e| {
            let p: Vec<i64> = e.split(':').filter_map(|x| x.trim().parse().ok()).collect(); p.try_into().ok()
        }).collect()).unwrap_or_default()) {
            if (n as i64) >= *f && (n as i64) < f + d { b |= ((128 + x) as u64 ^ 0x80) << 16 | ((128 + y) as u64 ^ 0x80) << 24; }   // XOR: Ruhelage 0x80 kommt beim Aufrufer dazu
        }
    }
    if b & 0x40 != 0 { b |= 0xFF << 48; } if b & 0x20 != 0 { b |= 0xFF << 56; }   // Schultertasten auch analog
    let auto = std::env::var("GC_AUTOA").is_ok();
    if auto && n % 360 >= 200 && n % 360 < 206 { b |= 0x0100; }
    if auto && n % 360 >= 300 && n % 360 < 306 && n > 800 { b |= 0x1000; }
    if auto && n % 720 >= 60 && n % 720 < 66 { b |= 0x0004; }
    b
}

fn compute_pad(win: &Window, st: &Settings, gilrs: &Option<Gilrs>) -> u64 {
    let mut b = script_pad(crate::VBLANKS.load(Ordering::Relaxed));   // die Fensterschleife selbst läuft öfter als 60-mal pro Sekunde
    let k = |i: usize| win.is_key_down(st.kb[i]);
    for i in 0..NBTN { if k(i) { b |= ACTIONS[i].2; } }
    let ax = |neg: bool, pos: bool| -> i32 { if neg { -100 } else if pos { 100 } else { 0 } };
    let mut sx = ax(k(14), k(15)); let mut sy = ax(k(13), k(12));
    let mut cx = ax(k(18), k(19)); let mut cy = ax(k(17), k(16));
    let (mut lv, mut rv) = (if k(6) { 255u64 } else { 0 }, if k(7) { 255u64 } else { 0 });
    // Gamepad
    if let Some(g) = gilrs {
        if let Some((_, gp)) = g.gamepads().find(|(_, g)| g.is_connected()) {
            for i in 0..NBTN { if gp.is_pressed(st.pad[i]) { b |= ACTIONS[i].2; } }
            let dz = st.deadzone as f32 / 100.0;
            let axis = |a: Axis| { let v = gp.value(a); if v.abs() < dz { 0.0 } else { (v.abs() - dz) / (1.0 - dz) * v.signum() } };
            let (sl, sc) = (st.sens[0] as f32 / 100.0, st.sens[1] as f32 / 100.0);   // über 100 % ist der Vollausschlag früher erreicht
            let (lx, ly, rx, ry) = (axis(Axis::LeftStickX) * sl, axis(Axis::LeftStickY) * sl, axis(Axis::RightStickX) * sc, axis(Axis::RightStickY) * sc);
            if lx != 0.0 { sx = (lx * 100.0) as i32; }
            if ly != 0.0 { sy = (ly * 100.0) as i32; }
            if rx != 0.0 { cx = (rx * 100.0) as i32; }
            if ry != 0.0 { cy = (ry * 100.0) as i32; }
            if gp.is_pressed(st.pad[6]) { lv = 255; }
            if gp.is_pressed(st.pad[7]) { rv = 255; }
        }
    }
    let c = |v: i32| (128 + v.clamp(-100, 100)) as u64;
    (b ^ (c(sx) << 16) ^ (c(sy) << 24)) | (c(cx) << 32) | (c(cy) << 40) | (lv << 48) | (rv << 56)
}

/// Zustand für das Controllerbild: was im Spiel ankäme, dazu die gewählte Zeile der Belegungsseite
fn pad_view(pad: u64, cur: usize) -> crate::gcpad::State {
    let ax = |s: u32| ((pad >> s & 255) as i32 - 128).clamp(-100, 100) as i8;
    let down = (0..NBTN).filter(|&i| pad & ACTIONS[i].2 != 0).fold(0, |m, i| m | 1 << i);
    crate::gcpad::State { down, stick: [ax(16), -ax(24)], c: [ax(32), -ax(40)], sel: Some(cur).filter(|&c| c <= crate::gcpad::BOTH) }
}

/// Richtung zum Verschieben, je Achse -1..1 (rechts und unten positiv)
fn pan_input(win: &Window, gilrs: &Option<Gilrs>, deadzone: u8) -> [f32; 2] {
    let ax = |neg: bool, pos: bool| pos as i32 as f32 - neg as i32 as f32;
    let mut d = [ax(win.is_key_down(Key::Left), win.is_key_down(Key::Right)), ax(win.is_key_down(Key::Up), win.is_key_down(Key::Down))];
    if let Some((_, g)) = gilrs.as_ref().and_then(|g| g.gamepads().find(|(_, g)| g.is_connected())) {
        let dz = deadzone as f32 / 100.0; let v = |a: Axis| { let v = g.value(a); if v.abs() < dz { 0.0 } else { (v.abs() - dz) / (1.0 - dz) * v.signum() } };
        d[0] += v(Axis::LeftStickX) + ax(g.is_pressed(Button::DPadLeft), g.is_pressed(Button::DPadRight));
        d[1] += -v(Axis::LeftStickY) + ax(g.is_pressed(Button::DPadUp), g.is_pressed(Button::DPadDown));
    }
    d.map(|v| v.clamp(-1.0, 1.0))
}

struct Stats { t0: std::time::Instant, frames0: u64, win0: u32, game_fps: f32, win_fps: f32, ms: f32 }
impl Stats {
    fn new() -> Stats { Stats { t0: Instant::now(), frames0: 0, win0: 0, game_fps: 0.0, win_fps: 0.0, ms: 0.0 } }
    fn update(&mut self, win_frames: u32) {
        let dt = self.t0.elapsed().as_secs_f64();
        if dt >= 0.5 {
            let gf = crate::GAME_FRAMES.load(Ordering::Relaxed);
            self.game_fps = ((gf - self.frames0) as f64 / dt) as f32;
            self.win_fps = ((win_frames - self.win0) as f64 / dt) as f32;
            self.ms = if self.game_fps > 0.0 { 1000.0 / self.game_fps } else { 0.0 };
            if crate::gx_flag("GC_FPSLOG") { eprintln!("[FPS] frame={} game={:.1} win={:.0}", gf, self.game_fps, self.win_fps); }
            self.t0 = Instant::now(); self.frames0 = gf; self.win0 = win_frames;
        }
    }
    /// Zeilen (Name, Wert) der eingestellten Stufe
    fn lines(&self, level: u8, s: &Option<Sample>) -> Vec<(&'static str, String)> {
        let mut v = vec![("FPS", format!("{:.0}  ({} ms)", self.game_fps, comma(self.ms)))];
        if let (true, Some(s)) = (level >= 2, s) {
            v.push(("CPU", format!("{:.0} %", 100.0 * s.cpu / s.cores.len().max(1) as f32)));
            v.push(("GPU", s.gpu.map_or("unbekannt".into(), |g| format!("{g} %"))));
            v.push(("RAM", format!("{} MB von {} GB", s.ram >> 20, s.ram_total >> 30)));
        }
        if level >= 3 { v.push(("Fenster", format!("{:.0} Hz", self.win_fps))); }
        v
    }
    fn draw(&self, c: &mut Canvas, f: &mut Fonts, level: u8, s: &Option<Sample>) {
        let rows = self.lines(level, s); let u = unit(c); let (fs, row, x) = (14.0 * u, 20.0 * u, 18.0 * u);
        let col = if level >= 2 { 62.0 * u } else { 36.0 * u };
        let cores = s.as_ref().filter(|s| level >= 3 && !s.cores.is_empty());
        let step = 25.0 * u; let gap = 12.0 * u;
        let mut bw = col + rows.iter().map(|r| f.width(&r.1, fs, false)).fold(0.0, f32::max);
        if let Some(s) = cores { bw = bw.max(step * s.cores.len() as f32 + gap); }
        let bh = row * rows.len() as f32 + 8.0 * u + if cores.is_some() { 74.0 * u } else { 0.0 };
        c.rect(8.0 * u, 8.0 * u, bw + 20.0 * u, bh, 7.0 * u, 0x000000, 0.70);
        for (i, (n, v)) in rows.iter().enumerate() {
            let y = 12.0 * u + row * (i as f32 + 0.5);
            let vc = if i > 0 { 0xE4E9F6 } else if self.game_fps >= 55.0 { 0x80FF80 } else if self.game_fps >= 40.0 { 0xFFE060 } else { 0xFF7070 };
            c.text(f, x, y, n, fs, false, 0x93A0C0); c.text(f, x + col, y, v, fs, i == 0, vc);
        }
        // Ein Balken je Kern: E = Effizienz, P = Performance
        if let Some(s) = cores {
            let (top, hh, bar) = (12.0 * u + row * rows.len() as f32 + 6.0 * u, 34.0 * u, 19.0 * u);
            for (i, &p) in s.cores.iter().enumerate() {
                let perf = i >= s.e_cores; let bx = x + step * i as f32 + if perf { gap } else { 0.0 };
                c.rect(bx, top, bar, hh, 2.0 * u, 0x3A4258, 0.9);
                let fh = hh * p as f32 / 100.0; let bc = if p >= 85 { 0xFF7A5C } else if perf { 0x6FB4FF } else { 0x7BE0A0 };
                if fh >= 1.0 { c.rect(bx, top + hh - fh, bar, fh, 0.0, bc, 1.0); }
                let t = format!("{p}"); let ts = 10.0 * u; let tw = f.width(&t, ts, false); c.text(f, bx + (bar - tw) / 2.0, top + hh + 8.0 * u, &t, ts, false, 0xB8C2DA);
                let t = if perf { "P" } else { "E" }; let tw = f.width(t, ts, true); c.text(f, bx + (bar - tw) / 2.0, top + hh + 20.0 * u, t, ts, true, bc);
            }
        }
    }
}
/// Farben der Anzeige im Fernsehgehäuse: Glas, Rahmen, Beschriftung, Wert (passend zu Holz, Silber, Elben)
const PANEL: [[u32; 4]; 3] = [[0x140B04, 0x8C7446, 0xA87432, 0xFFB64A], [0x06090A, 0x74797F, 0x4E9A6C, 0x7DF5A5], [0x06151E, 0xA9BDBF, 0x6C9FB2, 0xC4EEFA]];

impl Stats {
    /// Kurzform für das schmale Feld im Fernsehgehäuse
    fn short(&self, level: u8, s: &Option<Sample>) -> Vec<(&'static str, String)> {
        let mut v = vec![("FPS", format!("{:.0}", self.game_fps)), ("Bild", format!("{} ms", comma(self.ms)))];
        if let (true, Some(s)) = (level >= 2, s) {
            v.push(("CPU", format!("{:.0} %", 100.0 * s.cpu / s.cores.len().max(1) as f32)));
            v.push(("GPU", s.gpu.map_or("–".into(), |g| format!("{g} %"))));
            v.push(("RAM", format!("{} MB", s.ram >> 20)));
        }
        if level >= 3 { v.push(("Takt", format!("{:.0} Hz", self.win_fps))); }
        v
    }
    /// Leistungsanzeige als eingelassenes Display links im Gehäuse. `r` = verfügbarer Platz (present::side_panel), das Display sitzt unten darin.
    fn draw_panel(&self, c: &mut Canvas, f: &mut Fonts, level: u8, s: &Option<Sample>, r: [f32; 4], case: u8) {
        let [glass, trim, label, value] = PANEL[(case as usize).clamp(1, 3) - 1];
        let rows = self.short(level, s); let cores = s.as_ref().filter(|s| level >= 3 && !s.cores.is_empty());
        let pad = r[2] * 0.09; let iw = r[2] - 2.0 * pad;
        // Schrift so groß, dass auch „999 MB“ neben die Beschriftung passt; die Größe springt dadurch nicht mit den Werten
        let fs = 100.0 * iw / (f.width("RAM", 100.0, false) + f.width("9999 MB", 100.0, true) + 30.0);
        let row = fs * 1.55; let bars = if cores.is_some() { row * 1.9 } else { 0.0 };
        let h = (2.0 * pad + row * rows.len() as f32 + bars).min(r[3]); let (x, y) = (r[0], r[1] + r[3] - h);
        let t = (r[2] * 0.016).max(1.0); let rad = r[2] * 0.07;
        c.rect(x, y, r[2], h, rad, trim, 1.0);
        c.rect(x + t, y + t, r[2] - 2.0 * t, h - 2.0 * t, rad - t, glass, 1.0);
        for (i, (n, v)) in rows.iter().enumerate() {
            let cy = y + pad + row * (i as f32 + 0.5);
            let col = if i > 0 || self.game_fps >= 55.0 { value } else if self.game_fps >= 40.0 { 0xFFE060 } else { 0xFF7070 };
            c.text(f, x + pad, cy, n, fs, false, label);
            let w = f.width(v, fs, true); c.text(f, x + r[2] - pad - w, cy, v, fs, true, col);
        }
        // Kerne als Balken: erst Effizienz, nach der Lücke Performance
        if let Some(s) = cores {
            let n = s.cores.len() as f32; let gap = if s.e_cores > 0 && s.e_cores < s.cores.len() { iw * 0.06 } else { 0.0 };
            let step = (iw - gap) / n; let (top, bh) = (y + pad + row * rows.len() as f32 + row * 0.35, row * 1.45);
            for (i, &p) in s.cores.iter().enumerate() {
                let bx = x + pad + step * i as f32 + if i >= s.e_cores { gap } else { 0.0 };
                c.rect(bx, top, step * 0.72, bh, 1.0, label, 0.28);
                let fh = bh * p as f32 / 100.0; if fh >= 1.0 { c.rect(bx, top + bh - fh, step * 0.72, fh, 1.0, if p >= 85 { 0xFF7A5C } else { value }, 1.0); }
            }
        }
    }
}
fn comma(v: f32) -> String { format!("{v:.1}").replace('.', ",") }

pub fn window_loop(done: &dyn Fn() -> bool) {
    let mut st = Settings::load(); SKIP_INTRO.store(st.skip_intro, Ordering::Relaxed);
    let mut gp = Gp { gilrs: Gilrs::new().ok() };
    if let Some(r) = std::env::var("GC_SCALE").ok().and_then(|v| v.parse().ok()) { st.res = r; }
    crate::RES.store(st.res as u32, Ordering::Relaxed);
    crate::WINDOWED.store(true, Ordering::Relaxed);
    if std::env::var("GC_NODISPSYNC").is_err() { crate::vsync::start(); }
    let mut win = make_window();
    let mut out = Presenter::new(&win, &st).expect("Bildausgabe");
    out.fit_window(&st);
    let mut fonts = Fonts::load();
    let covers = load_covers();
    let mut c = Canvas::new(1, 1);
    let mut shown = String::new();   // Inhalt der Menüebene beim letzten Zeichnen
    // GC_UIFRAME=<PPM>: festes Bild statt des Spielbilds (zum Prüfen der Filter)
    let test_img = std::env::var("GC_UIFRAME").ok().and_then(|f| std::fs::read(f).ok()).map(|d| {
        let k = (d.len() as f64 / (640.0 * 480.0 * 3.0)).sqrt() as usize; let (w, h) = (640 * k, 480 * k);   // interne Auflösung 1x bis 4x
        (d[d.len() - w * h * 3..].chunks_exact(3).map(|p| (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32).collect::<Vec<u32>>(), w as u32, h as u32)
    });
    if let Some((t, w, h)) = &test_img { out.set_pixels(t, *w, *h); }
    let mut menu = Menu { open: false, page: Page::Main, cur: 0, capture: false, armed: false, msg: String::new(), cover: CoverView::new(), preview: false };
    let mut hint = 360u32;
    if let Ok(v) = std::env::var("GC_MENU") { menu.open = true; menu.page = match v.as_str() { "1" => Page::Display, "2" => Page::Keys, "3" => Page::Pad, "4" => Page::Card, "5" => Page::Cover, _ => Page::Main }; }
    let mut frames = 0u32;
    // GC_UINAV="Bild:u|d|l|r|o|b|s,...": Menübedienung per Skript (Testhilfe, zusammen mit GC_MENU), s = Startanimation überspringen
    let nav_script: Vec<(u32, String)> = std::env::var("GC_UINAV").map(|v| v.split(',').filter_map(|e| { let (f, c) = e.split_once(':')?; Some((f.parse().ok()?, c.to_string())) }).collect()).unwrap_or_default();
    let mut nav_done = u32::MAX;
    let shot_at: u32 = std::env::var("GC_UISHOT_AT").ok().and_then(|v| v.parse().ok()).unwrap_or(90);
    let mut stats = Stats::new();
    let (mut disc_asked, mut disc_a) = (false, true);
    let mut held = false;
    let mut pan_t = Instant::now();
    let (mut full, t0) = (FullSync::new(), Instant::now());
    // Startanimation. Das Spiel beginnt erst danach (boot::wait).
    let mut movie = if st.boot && test_img.is_none() { boot::file().map(boot::Movie::open) } else { None };
    if movie.is_none() { boot::release(); }
    let mut shown_boot = 0;
    let mut settled = None;   // seit wann das Vollbild steht
    while win.is_open() && !done() {
        let mut newf = false;
        if let Some(fr) = crate::pop_frame() {
            newf = true;
            if test_img.is_none() { if let Some(t) = &fr.tex { out.set_frame(t); } else if !fr.px.is_empty() { out.set_pixels(&fr.px, fr.w, fr.h); } }
        }
        // Gamepad-Ereignisse
        let mut pad_btn: Option<Button> = None; let mut pad_nav = Nav::None; let mut toggle = false;
        if let Some(g) = gp.gilrs.as_mut() {
            while let Some(ev) = g.next_event() {
                if let EventType::ButtonPressed(b, _) = ev.event {
                    pad_btn = Some(b);
                    match b {
                        Button::DPadUp => pad_nav = Nav::Up, Button::DPadDown => pad_nav = Nav::Down,
                        Button::DPadLeft => pad_nav = Nav::Left, Button::DPadRight => pad_nav = Nav::Right,
                        Button::South => pad_nav = Nav::Ok, Button::East => pad_nav = Nav::Back,
                        b if opens_menu(b, &st) && !menu.capture => toggle = true,
                        _ => {}
                    }
                }
            }
        }
        if win.is_key_pressed(Key::F1, KeyRepeat::No) { toggle = true; }
        if win.is_key_pressed(Key::F2, KeyRepeat::No) { st.stats = (st.stats + 1) % STATS.len() as u8; st.save(); }
        if win.is_key_pressed(Key::F3, KeyRepeat::No) && !menu.capture { st.full = !st.full; }
        stats.update(frames);
        if nav_script.iter().any(|(f, c)| *f == frames && c == "m") { toggle = true; }
        if toggle { menu.open = !menu.open; menu.capture = false; menu.armed = false; menu.preview = false; menu.msg.clear(); menu.page = Page::Main; menu.cur = 0; }
        let was_open = menu.open; let mut refit = false; let mut pad_now = 0x0000_0000_8080_8080_0000u64;   // für das Controllerbild
        if menu.open {
            let nav = if let Nav::None = pad_nav {
                if win.is_key_pressed(Key::Up, KeyRepeat::Yes) { Nav::Up }
                else if win.is_key_pressed(Key::Down, KeyRepeat::Yes) { Nav::Down }
                else if win.is_key_pressed(Key::Left, KeyRepeat::Yes) { Nav::Left }
                else if win.is_key_pressed(Key::Right, KeyRepeat::Yes) { Nav::Right }
                else if win.is_key_pressed(Key::Enter, KeyRepeat::No) { Nav::Ok }
                else if win.is_key_pressed(Key::Escape, KeyRepeat::No) { Nav::Back }
                else { Nav::None }
            } else { pad_nav };
            let nav = match nav_script.iter().find(|(f, _)| *f == frames && nav_done != frames) {
                Some((_, c)) => { nav_done = frames; match c.as_str() { "u" => Nav::Up, "d" => Nav::Down, "l" => Nav::Left, "r" => Nav::Right, "o" => Nav::Ok, "b" => Nav::Back, _ => Nav::None } }
                None => nav };
            if menu.page == Page::Cover { if menu.cover.nav(&nav, covers.len()) { menu.page = Page::Main; menu.cur = 5; } }
            else { refit = menu.update(&win, &nav, pad_btn, &mut st, &gp); }
            crate::PAD.store(0x0000_0000_8080_8080_0000, Ordering::Relaxed);
            held = true;
            if menu.page == Page::Pad { pad_now = compute_pad(&win, &st, &gp.gilrs); }
        } else {
            let mut pad = compute_pad(&win, &st, &gp.gilrs);
            // Die Taste, die das Menü geschlossen hat, soll nicht noch im Spiel ankommen
            if held { if pad & 0xFFFF != 0 { pad = 0x0000_0000_8080_8080_0000; } else { held = false; } }
            crate::PAD.store(pad, Ordering::Relaxed);
            // Disc-Wechsel ohne bekannte Datei: einmal von selbst fragen, nach dem Abbrechen erst wieder auf A
            if discs::wanted().is_some() {
                let a = pad & 0x0100 != 0;
                if !disc_asked || (a && !disc_a) { discs::ask_wanted(); disc_asked = true; }
                disc_a = a;
            } else { disc_asked = false; }
        }
        // Vollbild: Menü und F3 ändern die Einstellung, der grüne Fensterknopf das Fenster; beides wird hier abgeglichen
        if frames > 0 {   // vorher ist das Fenster noch nicht aufgebaut
            let is = out.fullscreen();
            match full.step(is, &mut st.full, t0.elapsed().as_secs_f64()) {
                Full::Changed => { st.save(); win.set_cursor_visibility(!is); refit |= !is; }
                Full::Toggle => out.toggle_fullscreen(),
                Full::Same => {}
            }
        }
        let (w, h, resized) = out.resize();
        if let Some(m) = movie.as_mut() {
            // Startet das Programm im Vollbild, zuerst den Übergang von macOS abwarten
            if settled.is_none() && out.fullscreen() { settled = Some(t0.elapsed()); }
            let now = t0.elapsed(); let ready = !st.full || settled.is_some_and(|t| now > t + Duration::from_millis(900)) || now > Duration::from_secs(3);
            let skip = !was_open && !toggle && (pad_btn.is_some() || nav_script.iter().any(|(f, c)| *f == frames && c == "s") || win.get_keys_pressed(KeyRepeat::No).iter().any(|k| skips_boot(*k, &st)));
            match if skip { boot::Step::End } else { m.step(Instant::now(), ready) } {
                boot::Step::Show(f) => { let (px, pw, ph) = boot::cut(&f, picture_aspect(w as u32, h as u32, &st)); out.set_rgba(&px, pw, ph); newf = true; shown_boot += 1; }
                boot::Step::End => { eprintln!("[BOOT] Startanimation: {shown_boot} Bilder, zu Ende nach {:.1} s", now.as_secs_f32()); out.set_pixels(&[0; 4], 2, 2); newf = true; movie = None; held = true; boot::release(); }   // held: die Taste soll nicht im Spiel ankommen
                boot::Step::Same => {}
            }
        }
        // Vergrößertes Cover: gehaltene Pfeiltasten, Steuerkreuz und linker Stick verschieben es gleichmäßig
        let dt = pan_t.elapsed().as_secs_f32().min(0.1); pan_t = Instant::now();
        if let (true, Page::Cover, 1.., Some(im)) = (menu.open, menu.page, menu.cover.zoom, covers.get(menu.cover.sel)) {
            let d = pan_input(&win, &gp.gilrs, st.deadzone).map(|v| v * dt * 1.1);
            menu.cover.place([w as f32, h as f32], [im.w as f32, im.h as f32], d);
        }
        // Menüebene nur neu zeichnen, wenn sich ihr Inhalt geändert hat
        if !menu.open && hint > 0 && newf && movie.is_none() { hint -= 1; }
        let note = match discs::wanted() { Some(n) => format!("Disc {} fehlt. A-Taste: Datei auswählen", n + 1), None if hint > 0 && movie.is_none() => if gp.name().is_some() { "F1 oder Select: Einstellungen   F3: Vollbild".into() } else { "F1: Einstellungen   F3: Vollbild".into() }, None => String::new() };
        let mut key = format!("{w}x{h}|{note}");
        let panel = if st.stats > 0 { side_panel(w as u32, h as u32, &st) } else { None };
        let show = st.stats > 0 && movie.is_none() && (!menu.open || panel.is_some());   // im Gehäuse stört die Anzeige auch das Menü nicht
        key += &format!("{panel:?}{}", st.frame);
        sysstat::set_active(st.stats >= 2);
        let load = if show && st.stats >= 2 { sysstat::latest() } else { None };
        if show { key += &format!("{:?}{:?}", stats.lines(st.stats, &load), load.as_ref().filter(|_| st.stats >= 3).map(|s| &s.cores)); }
        if menu.open { key += &format!("|{}|{}|{}|{}|", menu.page as u8, menu.cur, menu.capture, menu.msg); for i in menu.items(&st, &gp).1 { key += &i.label; key += &i.value; } let v = &menu.cover; key += &format!("{}{}{:?}{}{pad_now}", v.sel, v.zoom, v.at, menu.preview); }
        let dirty = key != shown;
        if !newf && !resized && !dirty { win.update(); std::thread::sleep(Duration::from_micros(1000)); continue; }
        if dirty {
            if c.w != w || c.h != h { c = Canvas::new(w, h); }   // neue Größe: auch die Textur ist leer
            let old = c.clear();
            if let (true, Some(r)) = (show, panel) { stats.draw_panel(&mut c, &mut fonts, st.stats, &load, r, st.frame); }
            if menu.open { menu.draw(&mut c, &mut fonts, &st, &gp, &covers, pad_now); }
            else if !note.is_empty() { let u = unit(&c); let x = 10.0 * u + if panel.is_some() { picture_x(w as u32, h as u32, &st) } else { 0.0 }; let tw = fonts.width(&note, 15.0 * u, false); c.rect(x, h as f32 - 40.0 * u, tw + 20.0 * u, 30.0 * u, 7.0 * u, 0x000000, 0.5); c.text(&mut fonts, x + 10.0 * u, h as f32 - 25.0 * u, &note, 15.0 * u, false, 0xD0D8F0); }
            if show && panel.is_none() { stats.draw(&mut c, &mut fonts, st.stats, &load); }
            let n = c.used; out.set_overlay(&c.px, [old[0].min(n[0]), old[1].min(n[1]), old[2].max(n[2]), old[3].max(n[3])]); shown = key;
        }
        out.draw(&st);
        frames += 1;
        if frames == shot_at { if let Ok(dir) = std::env::var("GC_PRESBENCH") { out.bench(&st, &dir); return; } if let Ok(path) = std::env::var("GC_UISHOT") { out.screenshot(&st, &path); } }
        win.update(); if newf { crate::pace_tick(1); }
        if refit { out.fit_window(&st); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn menu() -> Menu { Menu { open: true, page: Page::Main, cur: 0, capture: false, armed: false, msg: String::new(), cover: CoverView::new(), preview: false } }

    #[test]
    fn select_and_home_open_the_menu_unless_used_in_game() {
        let mut st = Settings::default();
        assert!(opens_menu(Button::Select, &st) && opens_menu(Button::Mode, &st) && !opens_menu(Button::Start, &st));
        st.pad[0] = Button::Select; assert!(!opens_menu(Button::Select, &st));
    }
    #[test]
    fn boot_animation_is_on_until_switched_off() {
        assert!(Settings::default().boot);
        let mut s = Settings { boot: false, ..Settings::default() }; let t = s.text(); s.boot = true; s.parse(&t); assert!(!s.boot);
        let st = Settings::default(); assert!(skips_boot(Key::Enter, &st) && skips_boot(st.kb[0], &st) && !skips_boot(Key::F1, &st) && !skips_boot(Key::LeftSuper, &st));
    }
    #[test]
    fn brightness_is_kept_and_limited() {
        let mut s = Settings::default(); assert_eq!(s.bright, 100);
        let t = Settings { bright: 130, ..Settings::default() }.text(); s.parse(&t); assert_eq!(s.bright, 130);
        s.parse("bright=900"); assert_eq!(s.bright, 200); s.parse("bright=1"); assert_eq!(s.bright, 50);
    }
    #[test]
    fn brightness_preview_ends_before_the_menu_does() {
        let mut m = menu(); m.page = Page::Display; m.preview = true;
        assert!(!m.leave_preview(&Nav::Right) && m.preview); assert!(m.leave_preview(&Nav::Back) && !m.preview && m.open && m.page == Page::Display);
        assert!(!m.leave_preview(&Nav::Back));
    }
    #[test]
    fn pad_picture_shows_what_the_game_receives() {
        let neutral = 0x0000_8080_8080_0000u64;
        assert_eq!(pad_view(neutral, 3), crate::gcpad::State { sel: Some(3), ..Default::default() });
        for i in 0..NBTN { assert_eq!(pad_view(neutral | ACTIONS[i].2, 15).down, 1 << i); }
        let v = pad_view(0x0000_80E4_1C80_0000, 12); assert_eq!((v.stick, v.c, v.sel), ([0, 100], [100, 0], Some(12)));      // Stick runter, C-Stick rechts
        assert_eq!(pad_view(neutral, 15).sel, None);                                                                                  // „Zurück“
    }
    #[test]
    fn cover_zoom_steps_in_and_out() {
        let mut v = CoverView::new();
        assert!(!v.nav(&Nav::Right, 2)); assert_eq!((v.sel, v.zoom), (1, 0));      // Rückseite gewählt
        for z in [1, 2, 3, 4, 1] { assert!(!v.nav(&Nav::Ok, 2)); assert_eq!((v.sel, v.zoom), (1, z)); }
        v.nav(&Nav::Left, 2); assert_eq!(v.sel, 1);                                // vergrößert bewegen die Pfeile das Bild
        assert!(!v.nav(&Nav::Back, 2)); assert_eq!(v.zoom, 0);
        assert!(v.nav(&Nav::Back, 2));                                             // aus der Übersicht zurück ins Menü
        assert!(CoverView::new().nav(&Nav::Ok, 0));                                // ohne Bilder gibt es nichts zu vergrößern
    }
    #[test]
    fn zoomed_cover_stays_in_the_window() {
        let (win, im) = ([1600.0, 1000.0], [500.0, 800.0]);
        let mut v = CoverView { sel: 0, zoom: 1, at: [0.5; 2] };
        assert_eq!(v.place(win, im, [0.0; 2]), [487.5, 0.0, 1.25]);                // passt genau in die Höhe, seitlich mittig
        v.zoom = 4; let [x, y, k] = v.place(win, im, [-99.0, -99.0]);
        assert_eq!([x, y, k], [0.0, 0.0, 5.0]);                                    // linke obere Ecke
        let [x, y, _] = v.place(win, im, [99.0, 99.0]); assert_eq!([x, y], [1600.0 - 2500.0, 1000.0 - 4000.0]);
        v.zoom = 1; assert_eq!(v.place(win, im, [1.0, 1.0]), [487.5, 0.0, 1.25]);
    }
    #[test]
    fn reset_needs_a_second_press() {
        let mut m = menu();
        assert!(!m.reset_pressed(crate::save::Save::Ready)); assert!(m.msg.contains("noch einmal"), "{}", m.msg);
        assert!(m.reset_pressed(crate::save::Save::Ready));
    }
    #[test]
    fn occupied_slot_and_restore_ask_first() {
        let d = std::env::temp_dir().join(format!("gcs_slots_{}", std::process::id())); let _ = std::fs::remove_dir_all(&d); std::fs::create_dir_all(&d).unwrap();
        let card = d.join("memcard_A.raw"); let first = |n: &str| std::fs::read(d.join(n)).unwrap()[0];
        let put = |v: u8| { std::fs::write(&card, vec![v; crate::card::SIZE]).unwrap(); std::fs::File::options().write(true).open(&card).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(60)).unwrap(); };
        let mut m = menu(); m.page = Page::Card; put(5);
        assert!(!m.card_pressed(4, &d, &card)); assert!(m.msg.contains("leer") && !m.armed, "{}", m.msg);
        assert!(!m.card_pressed(1, &d, &card)); assert_eq!(first("memcard_slot2.raw"), 5);            // leerer Slot: sofort
        put(6);
        assert!(!m.card_pressed(1, &d, &card)); assert!(m.msg.contains("noch einmal"), "{}", m.msg); assert_eq!(first("memcard_slot2.raw"), 5);
        assert!(!m.card_pressed(1, &d, &card)); assert!(!m.armed); assert_eq!(first("memcard_slot2.raw"), 6);
        put(7);
        assert!(!m.card_pressed(4, &d, &card)); assert!(m.msg.contains("noch einmal"), "{}", m.msg); assert_eq!(first("memcard_A.raw"), 7);
        assert!(m.card_pressed(4, &d, &card)); assert_eq!(first("memcard_A.raw"), 6);                 // jetzt Neustart
    }
    #[test]
    fn reset_waits_for_running_save() {
        let mut m = menu(); m.armed = true;
        assert!(!m.reset_pressed(crate::save::Save::Busy)); assert!(m.msg.contains("gespeichert"), "{}", m.msg);
    }
    #[test]
    fn app_restarts_through_macos_and_plain_binary_directly() {
        let args = vec!["spiel.iso".to_string(), "--run".to_string()];
        assert_eq!(relaunch_command(std::path::Path::new("/A b/Mein Spiel.app/Contents/MacOS/x"), &args), ("/usr/bin/open".into(), vec!["-n".to_string(), "/A b/Mein Spiel.app".to_string()]));
        assert_eq!(relaunch_command(std::path::Path::new("/w/build/x"), &args), ("/w/build/x".into(), args));
    }
    #[test]
    fn ignored_fullscreen_switch_is_repeated() {
        let (mut f, mut want) = (FullSync::new(), true);
        assert_eq!(f.step(false, &mut want, 0.0), Full::Toggle);
        assert_eq!(f.step(false, &mut want, 0.5), Full::Same);      // macOS Zeit für den Übergang lassen
        assert_eq!(f.step(false, &mut want, 2.0), Full::Toggle);
        assert_eq!(f.step(true, &mut want, 2.1), Full::Changed); assert!(want);
        assert_eq!(f.step(true, &mut want, 9.0), Full::Same);
    }
    #[test]
    fn green_window_button_changes_the_setting() {
        let (mut f, mut want) = (FullSync::new(), false);
        assert_eq!(f.step(true, &mut want, 1.0), Full::Changed); assert!(want);
        assert_eq!(f.step(true, &mut want, 5.0), Full::Same);
    }
    #[test]
    fn impossible_fullscreen_is_given_up() {
        let (mut f, mut want) = (FullSync::new(), true);
        let n = (0..100).filter(|i| f.step(false, &mut want, *i as f64) == Full::Toggle).count();
        assert_eq!(n, 5); assert!(!want);
    }
    #[test]
    fn fullscreen_setting_is_kept() {
        let f = std::env::temp_dir().join(format!("gcset-{}.ini", std::process::id())); std::env::set_var("GC_SETTINGS", &f);
        let mut s = Settings::load(); assert!(!s.full);
        s.full = true; s.save(); assert!(Settings::load().full);
        std::env::remove_var("GC_SETTINGS"); std::fs::remove_file(f).unwrap();
    }
}
