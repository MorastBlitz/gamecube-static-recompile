# Testen und Leistung

## Wiederholbare Läufe

    GC_HEADLESS=1 GC_TURBO=4 GC_SCRIPT_BYFRAME=1 GC_SCRIPT="1100:start,2700:a" \
    GC_SHOTSTART=100 GC_SHOTEVERY=100 GC_SHOTDIR=<Ordner> GC_MEMCARD=<Kopie> \
    timeout 45 launcher/build/<Programm> <iso> --run
    python3 scripts/shots.py <Ordner> bogen.png      # Kontaktbogen (braucht Pillow)

| Schalter | Wirkung |
|---|---|
| `GC_HEADLESS=1` | ohne Fenster und Ton |
| `GC_TURBO=n` | n-fache Zeit; `GC_TURBO_FRAME`, `GC_TURBO_UNTIL=<Draws>` schalten zurück auf Echtzeit |
| `GC_SCRIPT="Bild:Taste,…"` | a b x y start up down left right z l r |
| `GC_STICK="Bild:x:y:Dauer,…"` | Analogstick, −100 bis 100 |
| `GC_SCRIPT_BYFRAME=1` | zählt Bilder statt Zeit, dadurch wiederholbar |
| `GC_SETTINGS`, `GC_MEMCARD`, `GC_DISCS` | andere Dateien für Tests |
| `GC_UISHOT=<ppm>`, `GC_UISHOT_AT=n` | Bildschirmfoto des Fensters samt Menü und Filter |
| `GC_MENU=n`, `GC_UINAV="Bild:u\|d\|l\|r\|o\|b\|m\|s,…"` | Menü öffnen und bedienen, `s` überspringt die Startanimation |
| `GC_WINSIZE=<B>x<H>`, `GC_UIFRAME=<ppm>` | feste Fenstergröße; Testbild (640×480 oder Vielfache) statt des Spielbilds |

- Höchstens zwei bis drei Läufe gleichzeitig: Jeder braucht im Turbo rund 3 GB, und sie bremsen sich gegenseitig.
- Tasten erst drücken, wenn das Bild die erwartete Stelle zeigt. Bildnummern verschieben sich, sobald etwas übersprungen wird.
- Ein Grün im Protokoll ersetzt nicht den Blick auf das Bild.

## Seltene Abstürze nachweisen

Neun normale Läufe zeigten den Absturz beim Beenden nicht, obwohl er beim Nutzer auftrat. Weg zum Nachweis: Absturzbericht lesen
(`~/Library/Logs/DiagnosticReports/*.ips`: welcher Thread, was tut der andere gerade), dann das Zeitfenster in einer Testfassung künstlich
verlängern (hier `usleep` im Destruktor eines früh angelegten globalen Objekts). Damit scheiterten 6 von 6 Läufen, nach der Korrektur keiner.

## Was die Rust-Tests abdecken

`cd gcsched && cargo test --release --lib`. Der Test `shader_is_valid` übersetzt die Shader der Bildausgabe; ohne ihn fällt ein Fehler dort
erst beim Programmstart auf. Schnellere Zeichenroutinen werden Punkt für Punkt mit der einfachen Fassung verglichen.

## Leistung messen

1. **Mitschneiden:** `GC_FIFOCAP=<Ordner>` speichert GX-Frames, ab Bild `GC_FIFOSTART` (2400) jedes `GC_FIFOEVERY`-te (150). Sie enthalten Spieldaten, also nicht ins Git.
2. **Offline messen:** in `gcsched/`: `cargo run --release --example gxbench -- -n 40 --ref <Referenzbilder> <frames>/*.gxf`. `--save <Ordner>`
   legt die Referenzbilder an. Misst in Sekunden und vergleicht zugleich die Bilder. Schnelle Zwischen-Builds mit `--profile quick`.
3. **Im Fenster bestätigen:** `GC_FRAMELOG=1`, `GC_PACELOG=1` (Bildabstände, verworfene Bilder), `GC_GPUSTAT=1`, `GC_AXLOG=1` (Tonaussetzer).

## Was am meisten gebracht hat

- GX in eigenem Thread mit Warteschlange. Achtung: Reihenfolge von PE_FINISH/TOKEN und Zeitpunkt der RAM-Zugriffe.
- Haupt-RAM-Zugriffe inline statt über eine allgemeine Übersetzung.
- Zeichenzustand nur bei Registeränderung neu berechnen, Index-Puffer, kompaktes Vertexformat, Aussortieren auf der GPU.
- Doppelt gepuffertes Rücklesen, später gar keines mehr.
- Shader beim ersten Auftreten zu bauen kostet einmalig 20 bis 80 ms; das ist beim Szenenladen verkraftbar.

Unser Endstand: 60 Bilder pro Sekunde bei vierfacher Auflösung auf einem M4, 0 Tonaussetzer.
