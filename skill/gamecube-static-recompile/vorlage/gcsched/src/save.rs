//! "Jetzt speichern" im F1-Menü. Ob es gerade geht, meldet der Spiel-Thread in jedem Bild (launcher/save_hle.cpp);
//! dort wird auch der Speichervorgang des Spiels ausgelöst.
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

static STATE: AtomicU64 = AtomicU64::new(0);   // Zeitpunkt (VBlank) << 8 | Zustand
static WANT: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Save { NoWorld, Ready, Fight, Scene, Busy }

/// Zustand aus der letzten Meldung. Bleibt sie eine halbe Sekunde aus, läuft gerade keine Spielwelt (Laden, Film, Hauptmenü).
fn decode(s: u64, now: u64) -> Save {
    if now.saturating_sub(s >> 8) > 30 { return Save::NoWorld; }
    match s & 0xFF { 1 => Save::Ready, 2 => Save::Fight, 3 => Save::Scene, 4 => Save::Busy, _ => Save::NoWorld }
}
pub fn state() -> Save { decode(STATE.load(Relaxed), crate::VBLANKS.load(Relaxed)) }

impl Save {
    pub fn text(self) -> &'static str {
        match self { Save::Ready => "bereit", Save::Fight => "nicht im Kampf", Save::Scene => "gerade nicht möglich", Save::Busy => "läuft bereits", Save::NoWorld => "erst im laufenden Spiel" }
    }
}
/// Speichern anfordern; false, wenn es gerade nicht geht
pub fn request() -> bool { let ok = state() == Save::Ready; if ok { WANT.store(true, Relaxed); } ok }

/// Vom Spieltakt: Zustand melden. Liefert 1, wenn jetzt gespeichert werden soll. Eine Anforderung verfällt, sobald es nicht mehr geht.
#[no_mangle]
pub extern "C" fn gcsave_tick(state: u32) -> u32 {
    STATE.store(crate::VBLANKS.load(Relaxed) << 8 | state as u64 & 0xFF, Relaxed);
    (WANT.swap(false, Relaxed) && state == 1) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn meldung_veraltet() {
        assert_eq!(decode(100 << 8 | 1, 110), Save::Ready);
        assert_eq!(decode(100 << 8 | 2, 130), Save::Fight);
        assert_eq!(decode(100 << 8 | 1, 131), Save::NoWorld);
        assert_eq!(decode(0, 5), Save::NoWorld);
    }
}
