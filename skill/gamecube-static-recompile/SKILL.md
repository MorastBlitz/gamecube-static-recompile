---
name: gamecube-static-recompile
description: Use when porting a GameCube game to a native program by static recompilation (PowerPC DOL to C++), when working with gcrecomp, or when such a port hangs at boot, never wakes a thread, shows missing geometry, broken video, wrong textures, humming audio or stutter. Auch auf Deutsch - GameCube-Spiel statisch rekompilieren, nativer Port, DOL, GX, AX, Dolphin-Vergleich.
---

# GameCube Static Recompile

Deutsche Fassung: [SKILL.de.md](SKILL.de.md)

## Overview

The game's PowerPC code is translated to C++ once and compiled natively. Everything the console did around it (thread switching,
interrupts, disc, memory card, DSP, GX) is replaced by our own runtime. **Core principle: keep the original SDK code running and
replace only the hardware below it.** Emulate devices at register level; replace an SDK function only when it switches stacks or
touches CPU state that does not exist natively.

The template in `vorlage/` is a working runtime taken from a finished port (Apple Silicon, Metal). It has booted **one** game so
far. Expect the runtime to carry over and the addresses, SDK version and rarely used hardware features to differ.

## Rules

- Game data never enters git: ISO, DOL, `recompiled/`, memory cards, captured frames, RAM dumps, cover art. The template's
  `.gitignore` covers them. The finished program contains translated game code and must not be distributed either.
- The user supplies their own disc images. Do not look for downloads.
- Tests run on copies of settings and memory card (`GC_SETTINGS`, `GC_MEMCARD`), never on the user's files.

## Start

    sh neues_projekt.sh <target folder> "<game name>" <disc1.iso> [number of discs]
    cd <target folder> && sh scripts/build.sh

This extracts the DOL, clones and patches gcrecomp, finds SDK functions by fingerprint and writes `symbols.csv` and
`launcher/game.h`. If it lists open entries, the game uses another SDK version: resolve them first, see
[runtime.md](references/en/runtime.md). RVZ images: `scripts/rvz2iso.py` first (needs `zstandard`).

## Milestones

Do not start a milestone before the check of the previous one holds.

| # | Goal | Check | Read |
|---|---|---|---|
| 1 | Translator is correct | `conform/run.sh 20000 1` and `... br` report no unexplained deviation | [recompiler.md](references/en/recompiler.md) |
| 2 | OS boots | log shows the game's own messages, several threads switch, no "Bad address" | [runtime.md](references/en/runtime.md) |
| 3 | Devices answer | disc reads finish, main loop runs at 60 Hz | [runtime.md](references/en/runtime.md) |
| 4 | Menu and video | screenshot matches Dolphin | [graphics-audio.md](references/en/graphics-audio.md) |
| 5 | First 3D scene | same scene matches Dolphin, floor and shadows included | [graphics-audio.md](references/en/graphics-audio.md) |
| 6 | Audio | recorded output matches the Dolphin DSP dump | [graphics-audio.md](references/en/graphics-audio.md) |
| 7 | Saving | save, restart, load, keep playing | [runtime.md](references/en/runtime.md) |
| 8 | Speed | measured in the real window over a heavy scene | [testing-performance.md](references/en/testing-performance.md) |
| 9 | Extras | menu, filters, skipping intros, hooks | [game-hooks.md](references/en/game-hooks.md) |
| 10 | Finished app | starts by double click with only the ISOs; quitting repeatedly in the running game leaves no crash report | [finished-app.md](references/en/finished-app.md) |

## Symptom → cause

| Symptom | Cause in our port |
|---|---|
| Fatal error in game scripts, positions slightly off | float/paired-single semantics in the translator |
| Function starts in the middle of nowhere | entry is not the lowest block (tail-call targets before it) |
| Main thread sleeps forever | the device it waits for never raises its interrupt |
| Endless loop after a disc read | DI length register not 0 after DMA |
| Heap returns NULL, crash after a loading screen | arena too small, or file table lies inside the heap |
| Interrupt handler runs but the game misses it | flag is cleared *after* the triggering write; delay PE_FINISH/TOKEN to VBlank |
| Menu page change takes hundreds of ms | same delay applied while the game is idle; deliver PE_FINISH at once there |
| Geometry missing, display lists of size 0 | PI FIFO redirect ignored while a list is recorded |
| Video quads garbage | texture coordinate scale SU_SSIZE/TSIZE missing |
| Bars or stale text in menus | texture cache checks too few bytes of a dynamic texture |
| Audio pitch wrong | AI DMA is 32 kHz, not 48 kHz (AICR bit 6) |
| Hum after enabling surround | unknown AX command aborts the list (0x10, 0x13 Pro Logic II) |
| Movies sit too low, cut off at the bottom | the game draws them taller (512 lines) than it outputs (464) |
| Picture stays black but the game responds | missing function: `Unresolved call` in `gc.log`, the call silently did nothing |
| Stutter although FPS says 60 | own limiter fights the display; pace by the display clock |
| Crash on quitting, only sometimes | `exit()` frees data the guest thread still uses |
| Save damaged after restoring a card | card file overwritten while the game had it open |

## Common mistakes

- **Guessing at rendering bugs.** Run the same scene in Dolphin, then bisect draw calls of one frame.
- **Tuning with live runs.** Capture frames once (`GC_FIFOCAP`) and measure offline; live runs vary more than the gain.
- **Trusting an FPS counter.** It may count presents. Look at frame intervals.
- **Blind scripted key presses.** Loading times shift, a press lands in the wrong menu and overwrites a save.
- **Declaring a feature done from the log.** Look at the screenshot.
- **Taking "does not happen" for fixed.** Widen the time window until a race fails reliably, then fix it.
