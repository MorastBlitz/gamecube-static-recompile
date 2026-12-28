# Testing and performance

## Repeatable runs

    GC_HEADLESS=1 GC_TURBO=4 GC_SCRIPT_BYFRAME=1 GC_SCRIPT="1100:start,2700:a" \
    GC_SHOTSTART=100 GC_SHOTEVERY=100 GC_SHOTDIR=<folder> GC_MEMCARD=<copy> \
    timeout 45 launcher/build/<program> <iso> --run
    python3 scripts/shots.py <folder> sheet.png      # contact sheet (needs Pillow)

| Switch | Effect |
|---|---|
| `GC_HEADLESS=1` | no window, no audio |
| `GC_TURBO=n` | n-fold speed; `GC_TURBO_FRAME`, `GC_TURBO_UNTIL=<draws>` return to real time |
| `GC_SCRIPT="frame:button,…"` | a b x y start up down left right z l r |
| `GC_STICK="frame:x:y:duration,…"` | analog stick, −100 to 100 |
| `GC_SCRIPT_BYFRAME=1` | counts frames instead of time, hence repeatable |
| `GC_SETTINGS`, `GC_MEMCARD`, `GC_DISCS` | other files for tests |
| `GC_UISHOT=<ppm>`, `GC_UISHOT_AT=n` | screenshot of the window including menu and filter |
| `GC_MENU=n`, `GC_UINAV="frame:u\|d\|l\|r\|o\|b\|m\|s,…"` | open and operate the menu, `s` skips the boot animation |
| `GC_WINSIZE=<w>x<h>`, `GC_UIFRAME=<ppm>` | fixed window size; test picture (640×480 or multiples) instead of the game picture |

- Two or three runs at a time at most: each needs about 3 GB in turbo mode, and they slow each other down.
- Press buttons only when the picture shows the expected place. Frame numbers shift as soon as something is skipped.
- A clean log does not replace looking at the picture.

## Proving rare crashes

Nine normal runs did not show the crash on quitting although the user had it. How to prove it: read the crash report
(`~/Library/Logs/DiagnosticReports/*.ips`: which thread, and what is the other one doing), then widen the time window artificially in a
test build (here `usleep` in the destructor of an early global object). That made 6 of 6 runs fail, and none after the fix.

## What the Rust tests cover

`cd gcsched && cargo test --release --lib`. The test `shader_is_valid` compiles the presentation shaders; without it a mistake there shows
only when the program starts. Faster drawing routines are compared pixel by pixel with the plain version.

## Measuring

1. **Capture:** `GC_FIFOCAP=<folder>` stores GX frames, from frame `GC_FIFOSTART` (2400), every `GC_FIFOEVERY`-th (150). They contain game data, so keep them out of git.
2. **Measure offline:** in `gcsched/`: `cargo run --release --example gxbench -- -n 40 --ref <reference images> <frames>/*.gxf`. `--save
   <folder>` creates the reference images. Takes seconds and compares the images as well. Use `--profile quick` for fast intermediate builds.
3. **Confirm in the window:** `GC_FRAMELOG=1`, `GC_PACELOG=1` (frame intervals, dropped frames), `GC_GPUSTAT=1`, `GC_AXLOG=1` (audio dropouts).

## What helped most

- GX on its own thread with a queue. Watch the order of PE_FINISH/TOKEN and the time at which RAM is read.
- Inline main RAM access instead of a general address translation.
- Recompute draw state only when registers change, index buffers, compact vertex format, culling on the GPU.
- Double-buffered readback, later none at all.
- Building a shader on first use costs 20 to 80 ms once; acceptable while a scene loads.

Our final result: 60 frames per second at four times the resolution on an M4, 0 audio dropouts.
