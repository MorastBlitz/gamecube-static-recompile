# GameCube Static Recompile

Deutsche Fassung von [SKILL.md](SKILL.md). Claude lädt SKILL.md; inhaltlich sind beide gleich.

## Überblick

Der PowerPC-Code des Spiels wird einmal nach C++ übersetzt und nativ kompiliert. Alles, was die Konsole darum herum getan hat
(Threadwechsel, Interrupts, Laufwerk, Speicherkarte, DSP, GX), übernimmt eine eigene Laufzeit. **Grundsatz: Der originale
SDK-Code läuft weiter, ersetzt wird nur die Hardware darunter.** Geräte werden auf Registerebene nachgebildet. Eine SDK-Funktion
wird nur ersetzt, wenn sie Stapel umschaltet oder CPU-Zustand anfasst, den es nativ nicht gibt.

Die Vorlage in `vorlage/` ist die Laufzeit eines fertigen Ports (Apple Silicon, Metal). Sie hat bisher **ein** Spiel gestartet.
Zu erwarten ist: Die Laufzeit passt, aber Adressen, SDK-Fassung und selten genutzte Hardwarefunktionen weichen ab.

## Regeln

- Spieldaten kommen nie ins Git: ISO, DOL, `recompiled/`, Speicherkarten, mitgeschnittene Frames, RAM-Abbilder, Hüllenbilder.
  Die `.gitignore` der Vorlage deckt das ab. Auch das fertige Programm enthält übersetzten Spielcode und darf nicht verteilt werden.
- Die Disc-Abbilder stellt der Nutzer selbst. Nicht nach Downloads suchen.
- Tests laufen auf Kopien von Einstellungen und Speicherkarte (`GC_SETTINGS`, `GC_MEMCARD`), nie auf den Dateien des Nutzers.

## Start

    sh neues_projekt.sh <Zielordner> "<Name des Spiels>" <Disc1.iso> [Anzahl Discs]
    cd <Zielordner> && sh scripts/build.sh

Das entnimmt die DOL, holt und ändert gcrecomp, findet SDK-Funktionen per Fingerabdruck und schreibt `symbols.csv` und
`launcher/game.h`. Meldet es offene Einträge, nutzt das Spiel eine andere SDK-Fassung: zuerst diese klären, siehe
[laufzeit.md](references/de/laufzeit.md). RVZ-Abbilder vorher mit `scripts/rvz2iso.py` umwandeln (braucht `zstandard`).

## Etappen

Eine Etappe erst beginnen, wenn die Prüfung der vorigen bestanden ist.

| # | Ziel | Prüfung | Lesen |
|---|---|---|---|
| 1 | Übersetzer stimmt | `conform/run.sh 20000 1` und `... br` ohne ungeklärte Abweichung | [rekompilierer.md](references/de/rekompilierer.md) |
| 2 | OS startet | Protokoll zeigt Meldungen des Spiels, mehrere Threads wechseln, kein „Bad address“ | [laufzeit.md](references/de/laufzeit.md) |
| 3 | Geräte antworten | Disc-Lesen wird fertig, Hauptschleife läuft mit 60 Hz | [laufzeit.md](references/de/laufzeit.md) |
| 4 | Menü und Video | Bild entspricht Dolphin | [grafik-ton.md](references/de/grafik-ton.md) |
| 5 | Erste 3D-Szene | dieselbe Szene entspricht Dolphin, auch Boden und Schatten | [grafik-ton.md](references/de/grafik-ton.md) |
| 6 | Ton | aufgenommene Ausgabe entspricht dem DSP-Mitschnitt von Dolphin | [grafik-ton.md](references/de/grafik-ton.md) |
| 7 | Speichern | speichern, neu starten, laden, weiterspielen | [laufzeit.md](references/de/laufzeit.md) |
| 8 | Tempo | im echten Fenster in einer schweren Szene gemessen | [testen-leistung.md](references/de/testen-leistung.md) |
| 9 | Extras | Menü, Filter, Vorspann überspringen, Eingriffe ins Spiel | [spiel-eingriffe.md](references/de/spiel-eingriffe.md) |
| 10 | Fertige App | startet per Doppelklick nur mit den ISOs, wiederholtes Beenden im laufenden Spiel hinterlässt keinen Absturzbericht | [fertige-app.md](references/de/fertige-app.md) |

## Symptom → Ursache

| Symptom | Ursache in unserem Port |
|---|---|
| Fatal-Fehler in Spielskripten, Positionen leicht daneben | Gleitkomma-/Paired-Single-Semantik im Übersetzer |
| Funktion beginnt an falscher Stelle | Einstieg ist nicht der niedrigste Block (Tail-Call-Ziele davor) |
| Hauptthread schläft für immer | das Gerät, auf das er wartet, löst seinen Interrupt nicht aus |
| Endlosschleife nach dem Lesen von Disc | DI-Längenregister nach dem DMA nicht 0 |
| Heap liefert NULL, Absturz nach Ladebildschirm | Arena zu klein, oder die Dateitabelle liegt im Heap |
| Interrupt läuft, das Spiel verpasst ihn | Merker wird erst *nach* dem auslösenden Schreiben gelöscht; PE_FINISH/TOKEN bis zum VBlank verzögern |
| Seitenwechsel im Menü dauert Hunderte ms | dieselbe Verzögerung im Leerlauf; dort PE_FINISH sofort zustellen |
| Geometrie fehlt, Display-Listen mit Größe 0 | Umleitung der PI-FIFO beim Aufzeichnen ignoriert |
| Videoflächen zeigen Müll | Skalierung der Texturkoordinaten SU_SSIZE/TSIZE fehlt |
| Balken oder alter Text in Menüs | Textur-Cache prüft zu wenige Bytes einer veränderlichen Textur |
| Tonhöhe falsch | AI-DMA läuft mit 32 kHz, nicht 48 kHz (AICR Bit 6) |
| Brummen bei Surround | unbekanntes AX-Kommando bricht die Liste ab (0x10, 0x13 Pro Logic II) |
| Filme sitzen zu tief, unten abgeschnitten | das Spiel zeichnet sie höher (512 Zeilen), als es ausgibt (464) |
| Bild bleibt schwarz, das Spiel reagiert aber | fehlende Funktion: `Unresolved call` in `gc.log`, der Aufruf ging still ins Leere |
| Ruckeln trotz 60 FPS | eigener Begrenzer arbeitet gegen den Bildschirm; nach dem Bildschirmtakt richten |
| Absturz beim Beenden, nur manchmal | `exit()` räumt Daten ab, die der Gast-Thread noch benutzt |
| Spielstand nach dem Wiederherstellen beschädigt | Kartendatei überschrieben, während das Spiel sie offen hatte |

## Häufige Fehler

- **Bei Grafikfehlern raten.** Dieselbe Szene in Dolphin ansehen, dann die Zeichenaufrufe eines Bildes halbieren.
- **Mit Live-Läufen optimieren.** Frames einmal mitschneiden (`GC_FIFOCAP`) und offline messen; Live-Läufe schwanken stärker als der Gewinn.
- **Einer FPS-Anzeige glauben.** Sie zählt womöglich Ausgaben. Bildabstände ansehen.
- **Tasten blind per Skript drücken.** Ladezeiten verschieben sich, die Taste landet im falschen Menü und überschreibt einen Spielstand.
- **Nach dem Protokoll fertig melden.** Das Bild ansehen.
- **„Tritt nicht auf“ für behoben halten.** Einen Wettlauf erst mit verlängertem Zeitfenster sicher auslösen, dann beheben.
