# Grafik, Video, Ton

## Vergleichsmaßstab

Dolphin (`brew install --cask dolphin`), eigener Benutzerordner: `Dolphin -u <Ordner> -b -e <iso>`. Bild: dieselbe Szene
nebeneinander ansehen. Ton: `-C Dolphin.DSP.DumpAudio=True`, für genaue Vergleiche mit LLE (`DSPHLE=False`): Dolphins HLE weicht
bei der Interpolation selbst vom Original ab. Dolphin steht unter GPL: Verhalten vergleichen, keinen Code übernehmen, sonst passt
die MIT-Lizenz nicht mehr.

## GX (`gcsched/src/gx*`)

- Ein eigener Thread liest die Befehle aus der FIFO, dekodiert Vertices und zeichnet mit wgpu/Metal. TEV-Stufen werden zu
  WGSL-Shadern (`tevgpu.rs`), zwischengespeichert nach Registerzustand.
- **PI-FIFO:** `GXBeginDisplayList` leitet Schreibzugriffe in den RAM um (PI-Basis ≠ CP-Basis). Wer das ignoriert, bekommt leere
  Display-Listen; bei uns fehlte dadurch der gesamte Boden.
- Schreibbereich 0xCC008000–1F gilt als FIFO, auch für `psq_st` und `stfd`.
- Texturkoordinaten mit SU_SSIZE/TSIZE (BP 0x30+2i) skalieren. Scissor-Versatz BP 0x59 beachten.
- Beim Ausgeben gilt der Kopierbereich (BP 0x49/0x4A), nicht feste 640×480.
- EFB-Kopien sind oft Weichzeichner-Stufen. Bei höherer interner Auflösung nur 1:1-Kopien mitvergrößern, sonst verschwindet das Leuchten.
- Textur-Cache: Texturen mit häufig wechselndem Inhalt (Text, Video) vollständig prüfen, den Rest stichprobenartig.
- `GC_SOFT=1` zeichnet auf der CPU. Zeigt es denselben Fehler, liegt er vor der GPU (Dekodierung, Zustand).

Bisher nicht benutzt und deshalb nicht umgesetzt oder nicht geprüft: Linien und Punkte, Farbkanal 1, Specular, Emboss-Texgen,
Z-Texturen, MSAA, Mipmaps. Ein anderes Spiel kann sie brauchen.

## Fehlersuche in einem Bild

1. Bild und Bildnummer festhalten: `GC_SHOTEVERY`, `GC_SCRIPT_BYFRAME=1`.
2. `GC_DRAWLOG=<Bild>` listet alle Zeichenaufrufe mit Zustand.
3. `GC_STEPF=<Bild> GC_STEPN=<n>` zeichnet ab diesem Bild je Bild n Aufrufe mehr; mit `GC_STEPSKIP=1` fehlt stattdessen je Bild ein
   anderer Block von n Aufrufen. Das Bild, in dem der Fehler erscheint oder verschwindet, nennt den Block. n verkleinern.
4. Dessen Zustand mit Dolphin vergleichen. `GC_TEXDUMP`, `GC_TEXLOG`, `GC_COPYLOG`, `GC_DLLOG` zeigen Texturen, Kopien, Listen.

## Bildausgabe

Fertiges Bild als geteilte Metal-Textur an das Fenster geben (kein Rücklesen über die CPU). Der VBlank folgt dem Bildschirmtakt
(CVDisplayLink, 59–61 Hz); ein zweiter Zeitgeber erzeugt Aussetzer. Filter und Menü rechnen in Fensterauflösung.

## Ton (`ax.rs`, `audio.rs`)

- Der AX-Mixer führt die Kommandoliste des Spiels direkt aus. Unbekannte Kommandos nicht überspringen, sondern melden: Ihre
  Länge ist unbekannt, der Rest der Liste geht verloren.
- AI-DMA 32 kHz (AICR Bit 6). Der Füllstand des Ringpuffers (Ziel 40 ms) gibt den Takt vor.
- Prüfen: `GC_WAVOUT=<Datei>` (roh, s16le, Stereo, 32 kHz) gegen den Dolphin-Mitschnitt; unser Intro war bitgleich.
- Nicht umgesetzt: ITD, Kompressor, Streaming von Disc (DTK).
