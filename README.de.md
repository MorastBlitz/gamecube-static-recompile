# GameCube Static Recompile

[English](README.md) · Deutsch

Baukasten, um ein GameCube-Spiel als natives Programm für Apple Silicon zu bauen: Der PowerPC-Code des Spiels wird nach C++
übersetzt, eine eigene Laufzeit ersetzt die Hardware der Konsole. Entstanden aus dem fertigen Port von „Das dritte Zeitalter“.

**Es sind keine Spieldaten enthalten.** Nötig ist ein eigenes Disc-Abbild.

## Inhalt

| Pfad | Zweck |
|---|---|
| `skill/gamecube-static-recompile/SKILL.md` | Anleitung für Claude Code: Etappen, Prüfungen, Symptome und Ursachen ([deutsch](skill/gamecube-static-recompile/SKILL.de.md)) |
| `skill/…/references/de`, `…/en` | Erkenntnisse nach Themen: Übersetzer, Laufzeit, Grafik und Ton, Testen und Leistung, Eingriffe ins Spiel, fertige App |
| `skill/…/neues_projekt.sh` | legt aus einem ISO ein neues Projekt an |
| `skill/…/vorlage/` | Laufzeit, Menü (F1 oder Select), Bildfilter, Prüfprogramme und Skripte |

## Neues Spiel beginnen

Benötigt: Xcode-Werkzeuge, CMake, Rust, Python 3, Internet (gcrecomp wird geladen).

    sh skill/gamecube-static-recompile/neues_projekt.sh ~/Projekte/MeinSpiel "Mein Spiel" ~/ISOs/MeinSpiel.iso 1
    cd ~/Projekte/MeinSpiel
    sh scripts/build.sh
    sh scripts/run.sh ~/ISOs/MeinSpiel.iso
    sh scripts/make_app.sh       # App für den Doppelklick; braucht danach nur noch das ISO

Die letzte Zahl der ersten Zeile ist die Anzahl der Discs. Das Projekt gehört auf ein lokales Laufwerk, denn der Bau erzeugt sehr
viele Dateien.

## Als Skill einrichten

    cp -R skill/gamecube-static-recompile ~/.claude/skills/

Danach genügt in Claude Code zum Beispiel: „Rekompiliere dieses GameCube-Spiel statisch: ~/ISOs/MeinSpiel.iso“.

## Was zu erwarten ist

Geprüft ist der Baukasten mit **einem** Spiel: Ein neu angelegtes Projekt dafür baut ohne Handarbeit und läuft bis in die spielbare
Szene. Ein anderes Spiel braucht Arbeit:

- Andere SDK-Fassungen haben andere Funktionen. `find_sdk.py` nennt dann Kandidaten, die von Hand zu prüfen sind.
- Grafik- und Tonfunktionen, die das erste Spiel nicht nutzte, fehlen teilweise (siehe `references/de/grafik-ton.md`).
- „Jetzt speichern“ und „Intro überspringen“ im Menü brauchen je Spiel eine eigene Anbindung in `launcher/spiel.cpp`.
- Menütexte und Kommentare im Quellcode sind deutsch.

## Lizenz

[MIT](LICENSE). Hinweise zu fremden Bestandteilen: [THIRD-PARTY.md](THIRD-PARTY.md). Die Lizenz gilt nicht für Spiele: Programme, die
mit dem Baukasten entstehen, enthalten übersetzten Code des Spiels und dürfen nicht weitergegeben werden.
