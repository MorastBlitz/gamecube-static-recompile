//! Wo liegen die beiden Disc-Images? Die Pfade stehen in `~/Library/Application Support/<Name>/discs.ini`. Fehlt dort ein Eintrag oder die Datei selbst,
//! fragt ein Dateidialog danach. Welche Disc eine Datei enthält, wird aus ihrem Kopf gelesen, nicht aus dem Namen.

use std::ffi::c_char;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{atomic::{AtomicI32, Ordering::Relaxed}, Mutex};

use crate::spiel::{DISCS, ID as GAME, NAME};

/// Nummer der Disc (0 oder 1) oder der Grund, warum die Datei nicht passt
pub fn identify(p: &Path) -> Result<usize, String> {
    let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
    let mut h = [0u8; 0x20];
    std::fs::File::open(p).and_then(|mut f| f.read_exact(&mut h)).map_err(|e| format!("„{name}“ lässt sich nicht lesen ({e})."))?;
    if matches!(&h[..4], b"RVZ\x01" | b"WIA\x01" | b"CISO") || h[..4] == [0x01, 0xC0, 0x0B, 0xB1] {
        return Err(format!("„{name}“ ist komprimiert. Bitte zuerst in Dolphin in eine ISO-Datei umwandeln."));
    }
    if h[0x1C..] != [0xC2, 0x33, 0x9F, 0x3D] { return Err(format!("„{name}“ ist kein GameCube-Disc-Image.")); }
    if &h[..6] != GAME { return Err(format!("„{name}“ ist ein anderes Spiel oder eine andere Sprachfassung ({}). Benötigt wird {}.", String::from_utf8_lossy(&h[..6]), String::from_utf8_lossy(GAME))); }
    if h[6] as usize >= DISCS { return Err(format!("„{name}“ hat eine unbekannte Disc-Nummer ({}).", h[6] + 1)); }
    Ok(h[6] as usize)
}

/// Ort der ini. Eine ältere Datei im Arbeitsordner zieht einmalig um.
fn default_ini(home: &Path, work: &Path) -> PathBuf {
    let dir = home.join("Library/Application Support").join(NAME);
    if let Err(e) = std::fs::create_dir_all(&dir) { eprintln!("[DISC] {}: {e}", dir.display()); }
    let (new, old) = (dir.join("discs.ini"), work.join("discs.ini"));
    if !new.exists() && old.exists() && std::fs::copy(&old, &new).is_ok() { let _ = std::fs::remove_file(&old); }
    new
}

type Discs = [Option<PathBuf>; 2];

fn load(ini: &Path) -> Discs {
    let mut d: Discs = [None, None];
    for l in std::fs::read_to_string(ini).unwrap_or_default().lines() {
        let Some((k, v)) = l.split_once('=') else { continue };
        let i = match k.trim() { "disc1" => 0, "disc2" => 1, _ => continue };
        let p = PathBuf::from(v.trim());
        if identify(&p) == Ok(i) { d[i] = Some(p); }   // verschoben, gelöscht oder vertauscht: neu fragen
    }
    d
}
fn save(ini: &Path, d: &Discs) {
    let s = |i: usize| d[i].as_ref().map(|p| p.display().to_string()).unwrap_or_default();
    if let Err(e) = std::fs::write(ini, format!("disc1={}\ndisc2={}\n", s(0), s(1))) { eprintln!("[DISC] {} nicht gespeichert: {e}", ini.display()); }
}
/// Gewählte Dateien einsortieren; liefert die Hinweise zu Dateien, die nicht passen
fn assign(d: &mut Discs, files: &[PathBuf]) -> Vec<String> {
    files.iter().filter_map(|f| match identify(f) { Ok(i) => { d[i] = Some(f.clone()); None } Err(e) => Some(e) }).collect()
}

/// Text im Dateidialog, je nachdem, was noch fehlt
fn prompt(d: &Discs, note: &str, running: bool) -> String {
    let t = match (&d[0], &d[1]) {
        _ if DISCS == 1 => format!("Bitte die Disc von „{NAME}“ auswählen"),
        (None, None) => format!("Bitte Disc 1 und Disc 2 von „{NAME}“ auswählen (Befehlstaste: beide markieren)"),
        (None, _) => format!("Bitte Disc 1 von „{NAME}“ auswählen"),
        _ if running => format!("Das Spiel geht auf Disc 2 weiter. Bitte Disc 2 von „{NAME}“ auswählen"),
        _ => format!("Bitte Disc 2 von „{NAME}“ auswählen (Abbrechen: ohne Disc 2 starten)"),
    };
    if note.is_empty() { t } else { format!("{note}\n{t}") }
}

/// Dateidialog zeigen. GC_DISCPICK="<Datei>;<Datei>" gibt die Antworten der Reihe nach vor, leer = Abbrechen (Testhilfe).
fn pick(dlg: rfd::FileDialog) -> Option<Vec<PathBuf>> {
    static N: AtomicI32 = AtomicI32::new(0);
    let Ok(v) = std::env::var("GC_DISCPICK") else { return dlg.pick_files() };
    let a = v.split(';').nth(N.fetch_add(1, Relaxed) as usize).unwrap_or("").to_string();
    eprintln!("[DISC] Dialogantwort: {}", if a.is_empty() { "Abbrechen" } else { &a });
    (!a.is_empty()).then(|| vec![a.into()])
}

/// Beide Discs aus der ini oder per Dialog. Abbrechen ohne Disc 1 beendet; Disc 2 darf fehlen, dann wird beim nächsten Start wieder gefragt.
fn locate(ini: &Path, running: bool) -> Discs {
    let mut d = load(ini);
    let mut note = String::new();
    while d[..DISCS].iter().any(|x| x.is_none()) {
        let mut dlg = rfd::FileDialog::new().set_title(prompt(&d, &note, running)).add_filter("GameCube-Disc-Image", &["iso", "gcm", "ISO", "GCM"]);
        if let Some(dir) = d.iter().flatten().next().and_then(|p| p.parent()).map(PathBuf::from).or_else(|| std::env::current_dir().ok()) { dlg = dlg.set_directory(dir); }
        let Some(files) = pick(dlg) else { break };
        note = assign(&mut d, &files).join("\n");
        save(ini, &d);
    }
    d
}

/// Schreibt die Pfade beider Discs (leer = nicht vorhanden). Liefert 0, wenn Disc 1 fehlt. Muss auf dem Hauptthread laufen.
#[no_mangle]
pub unsafe extern "C" fn gcdisc_locate(d1: *mut c_char, d2: *mut c_char, cap: usize) -> i32 {
    let d = locate(&ini(), false);
    for (p, out) in d.iter().zip([d1, d2]) { put(p, out, cap); }
    let ok = d[0].is_some();
    *KNOWN.lock().unwrap() = Some(d);
    ok as i32
}
fn ini() -> PathBuf {
    std::env::var_os("GC_DISCS").map(PathBuf::from)   // Testhilfe
        .unwrap_or_else(|| default_ini(Path::new(&std::env::var_os("HOME").unwrap_or_default()), Path::new(".")))
}
unsafe fn put(p: &Option<PathBuf>, out: *mut c_char, cap: usize) {
    let s = p.as_ref().map(|p| p.display().to_string()).unwrap_or_default(); let n = s.len().min(cap - 1);
    std::ptr::copy_nonoverlapping(s.as_ptr() as *const c_char, out, n); *out.add(n) = 0;
}

// ---- Disc-Wechsel im laufenden Spiel
static KNOWN: Mutex<Option<Discs>> = Mutex::new(None);
static WANT: AtomicI32 = AtomicI32::new(-1);

/// Pfad der Disc `n` (0 oder 1), falls bekannt und lesbar
#[no_mangle]
pub unsafe extern "C" fn gcdisc_path(n: i32, out: *mut c_char, cap: usize) -> i32 {
    let mut k = KNOWN.lock().unwrap(); let n = n as usize & 1;
    let p = k.get_or_insert_with(|| load(&ini()))[n].clone().filter(|p| identify(p) == Ok(n));
    put(&p, out, cap);
    p.is_some() as i32
}
/// Das Spiel wartet auf Disc `n`, deren Datei fehlt: Das Fenster fragt danach.
#[no_mangle]
pub extern "C" fn gcdisc_want(n: i32) { WANT.store(n, Relaxed); }

/// Nummer (0 oder 1) der Disc, auf die das Spiel wartet
pub fn wanted() -> Option<usize> { usize::try_from(WANT.load(Relaxed)).ok() }

/// Datei der gewünschten Disc erfragen (Hauptthread) und dem Laufwerk melden
pub fn ask_wanted() {
    let Some(n) = wanted() else { return };
    let d = locate(&ini(), true); let ok = d[n].is_some();
    *KNOWN.lock().unwrap() = Some(d);
    if ok { WANT.store(-1, Relaxed); crate::gcs_post_event(6); }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn image(dir: &Path, name: &str, id: &[u8; 6], disc: u8) -> PathBuf {
        let mut h = vec![0u8; 0x40]; h[..6].copy_from_slice(id); h[6] = disc; h[0x1C..0x20].copy_from_slice(&[0xC2, 0x33, 0x9F, 0x3D]);
        let p = dir.join(name); std::fs::write(&p, h).unwrap(); p
    }
    fn dir(n: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("gcdiscs-{}-{n}", std::process::id())); std::fs::create_dir_all(&d).unwrap(); d }

    #[test]
    fn discs_are_sorted_by_header_not_name() {
        if DISCS < 2 { return; }
        let t = dir("sort"); let (b, a) = (image(&t, "eins.iso", GAME, 1), image(&t, "zwei = ü.iso", GAME, 0));
        let mut d: Discs = [None, None];
        assert!(assign(&mut d, &[b.clone(), a.clone()]).is_empty());
        assert_eq!(d, [Some(a), Some(b)]);
        let ini = t.join("discs.ini"); save(&ini, &d); assert_eq!(load(&ini), d);
        std::fs::remove_dir_all(t).unwrap();
    }
    #[test]
    fn moved_or_swapped_files_are_asked_again() {
        if DISCS < 2 { return; }
        let t = dir("move"); let (a, b) = (image(&t, "a.iso", GAME, 0), image(&t, "b.iso", GAME, 1));
        let ini = t.join("discs.ini");
        save(&ini, &[Some(b.clone()), Some(a.clone())]); assert_eq!(load(&ini), [None, None]);
        save(&ini, &[Some(a.clone()), Some(b.clone())]); std::fs::remove_file(&b).unwrap(); assert_eq!(load(&ini), [Some(a), None]);
        assert_eq!(load(&t.join("fehlt.ini")), [None, None]);
        std::fs::remove_dir_all(t).unwrap();
    }
    #[test]
    fn prompt_names_the_missing_disc() {
        if DISCS < 2 { return; }
        let x = || Some(PathBuf::from("x"));
        assert!(prompt(&[None, None], "", false).contains("Disc 1 und Disc 2"));
        assert!(prompt(&[None, x()], "", false).starts_with("Bitte Disc 1 von"));
        assert!(prompt(&[x(), None], "Fehler.", false).starts_with("Fehler.\nBitte Disc 2 von"));
    }
    #[test]
    fn old_ini_moves_to_user_directory() {
        let t = dir("home"); let (home, work) = (t.join("home"), t.join("work")); std::fs::create_dir_all(&work).unwrap();
        std::fs::write(work.join("discs.ini"), "disc1=/a.iso\n").unwrap();
        let ini = default_ini(&home, &work);
        assert_eq!(std::fs::read_to_string(&ini).unwrap(), "disc1=/a.iso\n"); assert!(!work.join("discs.ini").exists());
        std::fs::write(work.join("discs.ini"), "alt").unwrap();   // eine vorhandene neue Datei wird nicht überschrieben
        assert_eq!(default_ini(&home, &work), ini); assert_eq!(std::fs::read_to_string(&ini).unwrap(), "disc1=/a.iso\n");
        std::fs::remove_dir_all(t).unwrap();
    }
    #[test]
    fn wrong_files_are_rejected() {
        let t = dir("wrong"); let us = image(&t, "us.iso", b"XXXX00", 0);
        let z = t.join("z.iso"); std::fs::write(&z, [&b"RVZ\x01"[..], &[0; 60]].concat()).unwrap();
        let k = t.join("k.iso"); std::fs::write(&k, b"zu kurz").unwrap();
        let mut d: Discs = [None, None];
        let e = assign(&mut d, &[us, z, k]);
        assert_eq!(d, [None, None]); assert!(e[0].contains("XXXX00") && e[1].contains("komprimiert") && e[2].contains("nicht lesen"), "{e:?}");
        std::fs::remove_dir_all(t).unwrap();
    }
}
