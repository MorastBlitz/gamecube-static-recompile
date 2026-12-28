# Laufzeit: Threads, Interrupts, Speicher, Geräte

## Adressen finden

`scripts/find_sdk.py find dol/main.dol scripts/sdk_sigs.json --csv symbols.csv --header launcher/game.h`

- Treffer stimmen exakt mit der bekannten SDK-Fassung überein, Konstanten in `game.h` sind dann aus dem Code abgelesen.
- „OFFEN … ähnlich“ nennt Kandidaten einer anderen Fassung. Mit `venv/bin/python scripts/dolimg.py <Adresse> <Anzahl Befehle>` ansehen, dann in
  `symbols.csv` und `game.h` eintragen. Die Versätze sind die `r13`-Zugriffe der genannten Funktion.
- Danach mit `find_sdk.py learn` die neue Fassung in `sdk_sigs.json` aufnehmen. So wächst der Baukasten mit jedem Spiel.

Weitere Wege: `callcount.py LO HI` zählt Aufrufe von außen (häufig aufgerufen = API), `funclist.py LO HI` listet Funktionen mit ihren
Aufrufen. Geräteregister verraten die Bibliothek: 0xCC002000 VI, 3000 PI, 5000 DSP/AR, 6000 DI, 6400 SI, 6800 EXI, 6C00 AI, 8000 FIFO.

## Threads

Das OS des Spiels behält seine Thread-Strukturen und Warteschlangen im Gast-RAM. Ersetzt wird nur `__SelectThread` samt
`OSSaveContext`/`OSLoadContext`: Jeder Gast-Thread ist ein Host-Thread, ein Staffelstab sorgt dafür, dass immer nur einer läuft.
Der Interrupt-Zustand (`g_ie`) gehört zum Thread und wird beim Wechsel gesichert. Folge: Echte Savestates sind nicht möglich, weil
Gast-Threads auf Host-Stapeln liegen.

## Interrupts

Geräte melden Ereignisse mit `gcs_post_event(Art)`; zugestellt wird im laufenden Gast-Thread an `IRQ_POLL` oder beim Freigeben der
Interrupts, indem der Handler aus der Interrupt-Tabelle des Spiels gerufen wird.

| Ereignis | Interrupt | Quelle |
|---|---|---|
| 1 | VBlank: Zähler, Rückrufe, Zeitgeber | Bildschirmtakt |
| 2 | ARAM-Rückruf | ARStartDMA |
| 3 | 7 DSP | DSP-Mail |
| 4 / 5 / 7 | 19 / 18 / 17 PE_FINISH / PE_TOKEN / CP | GX |
| 6 | 21 DI | Laufwerk |
| 8 | 20 SI | Controller |
| 9 | 5 AI | Tonpuffer leer |
| 10 / 11 | 10 / 9 EXI | Speicherkarte |

- Handler mit abgesenktem r1 rufen (0x400), sonst überschreiben sie Daten unterhalb des Stapelzeigers.
- PE_FINISH/TOKEN bis zum VBlank zurückhalten, solange das Spiel rechnet; im Leerlauf PE_FINISH sofort zustellen.
- `OSSetAlarm` braucht den Decrementer: Alarmliste bei jedem Ereignis prüfen.
- Zeitbasis exakt 40,5 MHz.

## Speicher

- Arena bis 0x817E0000, Dateitabelle darüber. Eine zu kleine Arena fällt erst beim Laden großer Gebiete auf.
- Bei mehreren Discs Platz für die größte Dateitabelle reservieren (Disc-Kopf 0x42C).
- Locked Cache (0xE0000000, 16 KB) samt DMA wird benutzt.
- Manche Spiele lagern Daten mit Nintendos VM-Bibliothek ins ARAM aus (Adressen ab 0x7E000000). Dann Seitentabelle auswerten und
  Seitenfehler an den Handler des Spiels geben. R- und C-Bit immer setzen, sonst wird nicht zurückgeschrieben.
- 0x800000CC = 1 bei PAL-Discs. Trotzdem prüfen, was `VIConfigure` bekommt: Unser Spiel lief auch auf PAL mit 60 Hz.

## Geräte

- **DI:** Lesen direkt aus dem ISO. Nach dem DMA Länge = 0. Disc-Wechsel: Motor-Stopp (E3) → gewünschte Disc aus dem laufenden
  DVD-Auftrag lesen → einlegen → Deckel-Interrupt.
- **DSP:** Mailbox-Protokoll beantworten, der Mikrocode läuft nicht. Handshake 0x8071FEED, dann DSP_INIT 0xDCD10000.
- **SI:** Controller an Port 0. Bei Skripteingaben Ruhelage der Sticks 0x80 beachten.
- **EXI:** Speicherkarte 2 MB als Rohdatei. SRAM braucht gültige Prüfsummen, sonst gilt die Karte als beschädigt.
- **CP/PI-FIFO:** siehe Grafik.

## Hängt es?

1. Protokoll: Welcher Thread schläft zuletzt, worauf wartet er (Adresse der Warteschlange)?
2. Welches Gerät weckt diese Warteschlange? Kommt sein Interrupt an, hat die Tabelle einen Handler?
3. `TRACE_RANGE="LO HI" sh scripts/build.sh` protokolliert Aufrufe eines Adressbereichs.
4. `GC_WATCH=<Adresse>` hält beim Schreiben an, `GC_DUMP=<Adressen>` zeigt Speicher beim ersten ungültigen Zugriff.
