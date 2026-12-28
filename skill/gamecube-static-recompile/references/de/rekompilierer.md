# Übersetzer (gcrecomp)

Quelle: https://github.com/sp00nznet/gcrecomp, Stand 67491ae, plus `patches/gcrecomp.patch`. Von gcrecomp werden nur Übersetzer und
Kernlaufzeit gebaut; dessen Grafik ist für Windows/D3D11. Nach Änderungen in `tools/gcrecomp` den Patch neu erzeugen
(`git -C tools/gcrecomp diff 67491ae > patches/gcrecomp.patch`), sonst gehen sie verloren.

## Ablauf in `scripts/build.sh`

1. Erster Durchgang findet Funktionen über Sprungziele.
2. `extra_funcs.py` ergänzt Einstiege, die nur über Zeiger erreicht werden: jede Adresse direkt nach `blr`/`rfi`,
   dazu die Weiterleitungen der C++-Mehrfachvererbung (`addi r3,r3,-N; b Ziel`), die auch auf ein `b` folgen.
3. Zweiter Durchgang mit dieser Liste. Fehlt ein Einstieg, meldet die Laufzeit beim indirekten Aufruf `Unresolved call`
   und macht weiter, als wäre nichts gewesen. Bei uns fehlte so das Aufblenden nach dem Kampf. Das Protokoll nach jedem Lauf danach absuchen.
4. `hle_patch.py` ersetzt die Rümpfe aller Funktionen aus `symbols.csv` durch einen Aufruf der eigenen Fassung.

Ein sauberer Build übersetzt über 10 000 Funktionen. Danach baut `cmake --build launcher/build` nur noch Geändertes.

## Was der Patch behebt

- **Einstieg:** Liegt ein Tail-Call-Ziel vor der Funktion, beginnt der erzeugte Code mit dem falschen Block. Fix: `goto` zum Einstieg.
- **ra = 0** in indizierten Ladebefehlen (`lbzx`, `lhzx`, `lwzx`, `dcbz`) heißt „Wert 0“, nicht Register r0.
- **Sprungtabellen**, deren Adresse weit vor dem `bctr` in ein Register geladen wird, werden in der ganzen Funktion gesucht.
- **Rc-Bit:** CR0 muss bei allen Arithmetik- und Logikbefehlen gesetzt werden.
- **Bedingte Rücksprünge** mit CTR und CR (`bdnzflr` usw.) waren falsch.
- **Vertauschte Opcodes:** `subfme`/`subfze`; `mtsr`, `mtsrin`, `mfsr`, `mfsrin`.
- **Fehlende Befehle:** `stfiwx`, `psq_lx/lux/stx/stux`, `mfspr/mtspr` für SRR, SPRG, HID, DMA.
- **Gleitkomma:** `fma` statt Mal-dann-Plus, einfache Genauigkeit erst am Ende runden, `stfs` schneidet ab statt zu runden,
  `fctiw` sättigt, Division durch 0 stürzt nicht ab.
- **Paired Singles:** ps0 *ist* das FPR (`f[i]`), kein eigener Speicher. Einfachbefehle schreiben auch ps1. Zieloperand kann Quelle
  sein, deshalb Zwischenvariablen. Quantisierung: 6 Bit Skalierung mit Vorzeichen, sättigend.
- **Interrupts:** An jedem Rückwärtssprung steht `IRQ_POLL()`, sonst wartet eine Schleife ewig auf einen Merker.
- **Speicherzugriff:** Schneller Weg für Haupt-RAM inline, alles andere (Geräte, MMU) in `*_slow`.

## Prüfen: `conform/`

`run.sh <Anzahl> <Startwert>` erzeugt zufällige Befehle, lässt sie im Rekompilat und in Unicorn laufen und vergleicht Register und
Speicher. `br` als drittes Argument prüft Sprünge gegen ein Python-Modell, `fp` Gleitkommabefehle. Braucht `capstone` und `unicorn` in `venv/` und
einen fertigen Launcher-Build (für die Laufzeitbibliothek). Unicorn beherrscht nicht jeden Gekko-Befehl; Paired Singles deshalb
zusätzlich gegen die Spezifikation prüfen.

Stand der Vorlage: ohne und mit `br` 0 Abweichungen. Mit `fp` bleiben zwei geklärte Gruppen, knapp 1 %:

- `fctiw`/`fctiwz` bei zu großen Werten: Unicorn liefert 0x80000000, laut Spezifikation ist 0x7FFFFFFF richtig.
- `fnmadd`/`fnmsub`: Bei einem Ergebnis von genau 0 ist das Vorzeichen falsch. Clang macht aus `-fma(…)` den arm64-Befehl `fnmadd`,
  der die Null anders behandelt. Bei uns ohne sichtbare Folgen und deshalb nicht behoben.

**Zuerst diesen Test, dann Fehlersuche im Spiel.** Ein falscher Befehl zeigt sich sonst tausend Aufrufe später als Skriptfehler.

## Kompilieren

`-fwrapv` ist nötig (Überlauf ist im Spiel definiert), `-O1` genügt. `-w`, weil erzeugter Code Tausende Warnungen liefert.
