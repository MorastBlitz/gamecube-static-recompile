# Eingriffe ins Spiel

Für Dinge, die das Spiel selbst nicht anbietet: Vorspann überspringen, überall speichern, Disc-Wechsel ohne Dialog.
**Grundsatz: die vorhandene Funktion des Spiels auslösen, nicht nachbauen.** So bleiben Prüfungen und Spielzustand gültig.

## Einhängen (`launcher/spiel.cpp`)

- Funktionen, die über Zeiger gerufen werden (vtable, Rückruf), lassen sich mit `g_func_table.register_func(Adresse, eigene)` ohne
  Neuübersetzung ersetzen. Direkte Aufrufe (`bl`) gehen an der Tabelle vorbei; dafür den Namen in `symbols.csv` eintragen.
- Gut geeignet ist der Spieltakt: die Funktion, die je Bild einmal über einen Zeiger läuft.
- Gastfunktionen mit einer Kopie des Kontexts und abgesenktem r1 rufen (`guest()`).

## Stellen finden

1. **Texte:** Zeichenketten in der DOL suchen (Dateinamen, Menünamen, Zustandsnamen), dann den Code, der ihre Adresse lädt
   (`lis`+`addi` oder Versatz zu r13). Zustandsnamen verraten oft ganze Zustandsautomaten.
2. **Speicher vergleichen:** RAM in bekannten Lagen sichern (frei laufen, Kampf, Text offen, Film) und Bytes suchen, die genau die
   gesuchte Lage unterscheiden. Mit weiteren Läufen gegenprüfen; Kandidaten, die nur zufällig passen, sind häufig.
3. **Zeiger statt Merker:** Ein Zeiger auf das aktive Modusobjekt ist zuverlässiger als eine Reihe einzelner Merker.

## Beispiele aus unserem Port

- **Vorspann:** Das Spiel führte den Film in einer Tabelle als „nicht abbrechbar“. Tasten halfen deshalb nicht; der Aufruf der
  eigenen Abbruchfunktion, sobald der Film lief, schon.
- **Filme mittig:** Das Spiel zeichnet Filme 512 Zeilen hoch, gibt aber nur 464 aus. Der Eingriff setzt die Höhe des Filmobjekts je Bild auf
  464/512. Weg dorthin: `GC_DRAWLOG` zeigte Lage und Vertexformat der Filmfläche, eine Suche nach genau diesem `GXBegin` im Code die
  Zeichenroutine, deren Aufrufer die Stelle, an der das Spiel Lage und Größe setzt.
- **Überall speichern:** Der Speichermanager wird wie am Speicherpunkt angestoßen. Der Stand enthielt die genaue Position, brauchte
  aber zusätzlich die Nummer eines Speicherpunkts, sonst fehlten Listenname und Umgebung nach dem Laden.
- **Sperren:** Nur zulassen, wenn der Modus „Erkunden“ aktiv, die Steuerung frei und kein Kinobalken da ist, und das eine Sekunde
  lang. Zwischen zwei Szenen gibt es kurze Lücken, in denen alles frei aussieht.

## Danach prüfen

Neues Spiel bis zur freien Bewegung, spätere Filme, Speichern → Neustart → Laden → Weiterspielen, Einstellung aus = Originalverhalten.
Im Menü der Vorlage tun „Jetzt speichern“ und „Intro überspringen“ erst etwas, wenn `spiel.cpp` sie anbindet
(`gcsave_tick`, `gcskip_intro`).
