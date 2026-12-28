//! Speicherkarte sichern und wiederherstellen
use std::{fs, path::{Path, PathBuf}, time::SystemTime};

pub const SIZE: usize = 2 << 20;   // wie CARD_SIZE in launcher/exi_hle.cpp

/// Wann der Stand in dieser Datei gespeichert wurde. Sicherungen behalten das Datum der Karte.
pub fn saved_at(p: &Path) -> Option<SystemTime> { fs::metadata(p).ok()?.modified().ok() }

/// Datum und Uhrzeit in Ortszeit, z. B. „28.12.2026, 14:43“
pub fn date(t: SystemTime) -> String {
    let s = t.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs()) as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() }; unsafe { libc::localtime_r(&s, &mut tm) };
    format!("{:02}.{:02}.{}, {:02}:{:02}", tm.tm_mday, tm.tm_mon + 1, tm.tm_year + 1900, tm.tm_hour, tm.tm_min)
}

/// Das Spiel schreibt einen Spielstand in vielen Stücken. Kurz nach dem letzten Stück ist die Karte womöglich noch nicht vollständig.
fn settled(card: &Path) -> Result<(), String> {
    match saved_at(card).and_then(|t| t.elapsed().ok()) { Some(d) if d.as_secs() < 2 => Err("Es wird gerade gespeichert, bitte kurz warten.".into()), _ => Ok(()) }
}

/// Inhalt und Datum von `from` in eine neue Datei neben `to`
fn copy_beside(from: &Path, to: &Path) -> Result<(PathBuf, Vec<u8>), String> {
    let data = fs::read(from).map_err(|e| format!("Lesen fehlgeschlagen: {e}"))?;
    if data.len() != SIZE { return Err("Fehlgeschlagen: Die Datei ist keine vollständige Speicherkarte.".into()); }
    let tmp = to.with_extension("neu");
    let write = || -> std::io::Result<()> { fs::write(&tmp, &data)?; let f = fs::File::options().write(true).open(&tmp)?; if let Some(t) = saved_at(from) { f.set_modified(t)?; } f.sync_all() };
    write().map_err(|e| { let _ = fs::remove_file(&tmp); format!("Schreiben fehlgeschlagen: {e}") })?;
    Ok((tmp, data))
}
fn put(tmp: &Path, to: &Path) -> Result<(), String> { fs::rename(tmp, to).map_err(|e| { let _ = fs::remove_file(tmp); format!("Schreiben fehlgeschlagen: {e}") }) }

pub fn backup(card: &Path, slot: &Path) -> Result<(), String> {
    settled(card)?; let (tmp, _) = copy_beside(card, slot)?; put(&tmp, slot)
}

/// Karte durch die Sicherung ersetzen; die bisherige liegt danach in `old`. Die Datei wird ausgetauscht statt überschrieben: Das noch laufende
/// Spiel hält die alte offen und kann deshalb nichts mehr in die wiederhergestellte schreiben.
pub fn restore(card: &Path, slot: &Path, old: &Path) -> Result<(), String> {
    settled(card)?; let (tmp, data) = copy_beside(slot, card)?;
    if let Ok(now) = fs::read(card) { if now != data {
        let _ = fs::remove_file(old);
        if let Err(e) = fs::hard_link(card, old).or_else(|_| fs::copy(card, old).map(|_| ())) { let _ = fs::remove_file(&tmp); return Err(format!("Alte Karte nicht gesichert: {e}")); }
    } }
    put(&tmp, card)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    fn dir(name: &str) -> PathBuf { let d = std::env::temp_dir().join(format!("gcs_card_{name}_{}", std::process::id())); let _ = fs::remove_dir_all(&d); fs::create_dir_all(&d).unwrap(); d }
    fn file(p: &Path, fill: u8, age: u64) -> SystemTime {
        fs::write(p, vec![fill; SIZE]).unwrap(); let t = SystemTime::now() - Duration::from_secs(age);
        fs::File::options().write(true).open(p).unwrap().set_modified(t).unwrap(); fs::metadata(p).unwrap().modified().unwrap()
    }
    #[test]
    fn backup_keeps_content_and_date() {
        let d = dir("sichern"); let (card, slot) = (d.join("a"), d.join("s")); let t = file(&card, 7, 5000); file(&slot, 1, 90);
        backup(&card, &slot).unwrap();
        assert_eq!(fs::read(&slot).unwrap(), fs::read(&card).unwrap()); assert_eq!(saved_at(&slot), Some(t)); assert_eq!(fs::read_dir(&d).unwrap().count(), 2);
    }
    #[test]
    fn nothing_is_copied_while_the_game_saves() {
        let d = dir("laufend"); let (card, slot) = (d.join("a"), d.join("s")); file(&card, 7, 0); file(&slot, 1, 90);
        assert!(backup(&card, &slot).unwrap_err().contains("gespeichert")); assert!(restore(&card, &slot, &d.join("v")).unwrap_err().contains("gespeichert"));
        assert_eq!((fs::read(&card).unwrap()[0], fs::read(&slot).unwrap()[0]), (7, 1));
    }
    #[test]
    fn running_game_cannot_write_into_the_restored_card() {
        use std::io::Write;
        let d = dir("zurueck"); let (card, slot, old) = (d.join("a"), d.join("s"), d.join("v")); file(&card, 7, 90); file(&slot, 1, 5000);
        let mut game = fs::File::options().write(true).open(&card).unwrap();                 // das laufende Spiel hält die Karte offen
        restore(&card, &slot, &old).unwrap(); game.write_all(&[9; 100]).unwrap();
        assert!(fs::read(&card).unwrap().iter().all(|&b| b == 1)); let o = fs::read(&old).unwrap(); assert_eq!((o[0], o[200]), (9, 7));
        restore(&card, &slot, &old).unwrap(); assert_eq!(fs::read(&old).unwrap()[200], 7);   // gleicher Stand: die beiseitegelegte Karte bleibt
    }
    #[test]
    fn missing_or_damaged_slot_leaves_the_card_alone() {
        let d = dir("kaputt"); let (card, slot, old) = (d.join("a"), d.join("s"), d.join("v")); file(&card, 7, 90);
        assert!(restore(&card, &slot, &old).is_err()); fs::write(&slot, b"kurz").unwrap(); assert!(restore(&card, &slot, &old).is_err());
        assert!(fs::read(&card).unwrap().iter().all(|&b| b == 7)); assert!(!old.exists());
    }
}
