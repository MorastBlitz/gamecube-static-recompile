# Fertige App für macOS

Alles hier steckt schon in der Vorlage. Die Gründe stehen dabei, damit es bei Änderungen nicht wieder verloren geht.

## Start und Dateien

- **Die App braucht nur die ISOs.** `main.dol` liest der Launcher aus dem Disc-Abbild (Lage im Kopf bei 0x420, Länge aus den 18 Abschnitten).
  `dol/main.dol` ist nur zum Bauen nötig.
- Ohne Argumente gestartet, wechselt das Programm nach `~/Library/Application Support/<Name>/`. Dort liegen Speicherkarte,
  Einstellungen, Protokoll `gc.log` und `discs.ini`. Mit `<iso> --run` gilt der aktuelle Ordner; so laufen Tests, ohne Dateien des
  Nutzers zu berühren.
- `scripts/make_app.sh` baut und signiert in einem lokalen Zwischenordner. Auf Netzlaufwerken scheitert `codesign` gelegentlich; ein
  verschluckter Fehler ergibt eine App ohne gültige Signatur. Deshalb bricht das Skript ab und prüft die Signatur am Ziel noch einmal.
- Beigaben, die nicht ins Git gehören: `cover/front.png`, `cover/back.png` (Spielhülle), `startup/*.mp4` (Startanimation), `icon/AppIcon.icns`.

## Beenden

`exit()` gibt die globalen C++-Daten frei (Funktionstabelle, Speicher), während der Gast-Thread noch rechnet. Das stürzt nur manchmal
ab, je nach Zeitpunkt. Lösung: Eine per `atexit` angemeldete Funktion leert die Puffer und ruft `_exit(0)`. Sie wird als letzte
angemeldet, läuft deshalb als erste und deckt Menü, Fensterknopf und Cmd+Q zugleich ab. Voraussetzung: Speicherkarte und
Einstellungen werden bei jeder Änderung sofort geschrieben, nicht erst beim Beenden.

„Konsole zurücksetzen“ ist ein Neustart des Programms (`open -n <App>`), denn Gast-Threads lassen sich nicht zurückspulen.

## Speicherkarte wiederherstellen

Das laufende Spiel hält die Kartendatei offen und die Karte im RAM. Wer die Datei überschreibt, bekommt beim nächsten Speichern eine
Mischung aus zwei Ständen. `card.rs` legt die Sicherung deshalb als neue Datei an und tauscht sie per `rename` ein: Das alte Programm
schreibt höchstens noch in die beiseitegelegte Karte. Danach startet das Spiel neu. Gesperrt, solange die letzte Schreibaktion keine
zwei Sekunden her ist, denn ein Spielstand kommt in vielen Stücken an.

## Fenster und Vollbild

macOS verschluckt das Umschalten ins Vollbild, wenn das Fenster noch kein Bild gezeigt hat oder gerade eine andere Vollbild-Instanz
endet. `FullSync` vergleicht deshalb Wunsch und Wirklichkeit und versucht es bis zu fünfmal. Der grüne Fensterknopf ändert die Einstellung mit.

## Bild

- **Helligkeit** ist ein Gamma nur auf dem Spielbild, nicht auf Menü und Gehäuse. Weiß bleibt Weiß, Schatten kommen hoch. Vorher
  messen, was dunkel macht: Unsere Röhrenfilter dämpfen nur die hellsten Stellen (255 → 215), Schatten lassen sie unverändert.
- Das Menü zeichnet die CPU in Fensterauflösung. Im Vollbild sind das über fünf Millionen Punkte: Flächen zeilenweise parallel füllen
  und nur geänderte Teile neu zeichnen (Hauptseite 29 → 3 ms, Controllerseite 83 → 13 ms).

## Startanimation

`boot.rs` lässt macOS (AVFoundation) ein beigelegtes Video dekodieren und gibt Bild und Ton über die Ausgabe des Spiels aus. Der
Gast-Thread wartet so lange. Öffnet die Animation das Audiogerät mit 32 kHz und nutzt das Spiel 48 kHz, stellt `audio.rs` die Rate um.
Im Vollbild beginnt sie erst nach dem Übergang, sonst fehlt der Anfang.

## Controller

Select und Home (`Button::Mode`) öffnen das Menü, solange sie nicht belegt sind; der GameCube hat beide Tasten nicht. Auf Home allein
ist kein Verlass, denn macOS kann die Taste für sich nutzen.
