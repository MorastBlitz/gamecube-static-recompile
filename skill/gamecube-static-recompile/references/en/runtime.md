# Runtime: threads, interrupts, memory, devices

## Finding addresses

`scripts/find_sdk.py find dol/main.dol scripts/sdk_sigs.json --csv symbols.csv --header launcher/game.h`

- Hits match a known SDK version exactly; the constants in `game.h` are then read from the code itself.
- "OFFEN … ähnlich" (open … similar) lists candidates from another version. Inspect them with
  `venv/bin/python scripts/dolimg.py <address> <instruction count>` and enter them in `symbols.csv` and `game.h`. The offsets are the
  `r13` accesses of the named function.
- Then add the new version to `sdk_sigs.json` with `find_sdk.py learn`. The kit grows with every game.

Other ways in: `callcount.py LO HI` counts calls from outside (called often = API), `funclist.py LO HI` lists functions with their
calls. Device registers identify the library: 0xCC002000 VI, 3000 PI, 5000 DSP/AR, 6000 DI, 6400 SI, 6800 EXI, 6C00 AI, 8000 FIFO.

## Threads

The game's OS keeps its thread structures and queues in guest RAM. Only `__SelectThread` and `OSSaveContext`/`OSLoadContext` are
replaced: every guest thread is a host thread, and a baton ensures that only one runs at a time. The interrupt state (`g_ie`)
belongs to the thread and is saved on every switch. Consequence: real savestates are impossible, because guest threads live on host
stacks.

## Interrupts

Devices report events with `gcs_post_event(kind)`. They are delivered on the running guest thread at `IRQ_POLL` or when interrupts
are re-enabled, by calling the handler from the game's own interrupt table.

| Event | Interrupt | Source |
|---|---|---|
| 1 | VBlank: counter, callbacks, alarms | display clock |
| 2 | ARAM callback | ARStartDMA |
| 3 | 7 DSP | DSP mail |
| 4 / 5 / 7 | 19 / 18 / 17 PE_FINISH / PE_TOKEN / CP | GX |
| 6 | 21 DI | disc drive |
| 8 | 20 SI | controller |
| 9 | 5 AI | audio buffer empty |
| 10 / 11 | 10 / 9 EXI | memory card |

- Call handlers with r1 lowered by 0x400, otherwise they overwrite data below the stack pointer.
- Hold PE_FINISH/TOKEN until VBlank while the game is computing; deliver PE_FINISH at once when it is idle.
- `OSSetAlarm` needs the decrementer: check the alarm queue on every event.
- The time base is exactly 40.5 MHz.

## Memory

- Arena up to 0x817E0000, file table above it. An arena that is too small only shows when large areas load.
- With several discs, reserve room for the largest file table (disc header 0x42C).
- The locked cache (0xE0000000, 16 KB) and its DMA are used.
- Some games page data to ARAM with Nintendo's VM library (addresses from 0x7E000000). Walk the page table and hand page faults to the
  game's handler. Always set the R and C bits, otherwise pages are not written back.
- 0x800000CC = 1 for PAL discs. Still check what `VIConfigure` receives: our game ran at 60 Hz even on PAL.

## Devices

- **DI:** read straight from the ISO. Length = 0 after DMA. Disc change: motor stop (E3) → read the wanted disc from the current DVD
  command → insert → cover interrupt.
- **DSP:** answer the mailbox protocol; the microcode does not run. Handshake 0x8071FEED, then DSP_INIT 0xDCD10000.
- **SI:** controller on port 0. Scripted input must respect the stick rest position 0x80.
- **EXI:** 2 MB memory card as a raw file. SRAM needs valid checksums, otherwise the card counts as damaged.
- **CP/PI FIFO:** see graphics.

## Does it hang?

1. Log: which thread went to sleep last, and on which queue address?
2. Which device wakes that queue? Does its interrupt arrive, does the table contain a handler?
3. `TRACE_RANGE="LO HI" sh scripts/build.sh` logs calls within an address range.
4. `GC_WATCH=<address>` stops on a write, `GC_DUMP=<addresses>` shows memory at the first invalid access.
