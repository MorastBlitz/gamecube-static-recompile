# The finished macOS app

Everything here is already part of the template. The reasons are given so that it does not get lost when you change things.

## Start and files

- **The app needs only the ISOs.** The launcher reads `main.dol` from the disc image (position in the header at 0x420, length from the 18
  sections). `dol/main.dol` is needed only for building.
- Started without arguments, the program changes to `~/Library/Application Support/<name>/`. Memory card, settings, the log `gc.log` and
  `discs.ini` live there. With `<iso> --run` the current folder applies; tests run that way without touching the user's files.
- `scripts/make_app.sh` builds and signs in a local temporary folder. On network drives `codesign` fails now and then, and a swallowed
  error yields an app without a valid signature. The script therefore aborts on errors and verifies the signature again at the target.
- Extras that do not belong in git: `cover/front.png`, `cover/back.png` (box art), `startup/*.mp4` (boot animation), `icon/AppIcon.icns`.

## Quitting

`exit()` frees the global C++ data (function table, memory) while the guest thread is still computing. It crashes only sometimes,
depending on timing. Solution: a function registered with `atexit` flushes the buffers and calls `_exit(0)`. It is registered last, so it
runs first, and it covers the menu, the window button and Cmd+Q alike. Precondition: memory card and settings are written on every
change, not on exit.

"Konsole zurücksetzen" (reset console) restarts the program (`open -n <app>`), because guest threads cannot be rewound.

## Restoring the memory card

The running game keeps the card file open and the card in RAM. Overwriting the file produces a mix of two saves the next time the game
saves. `card.rs` therefore writes the backup to a new file and swaps it in with `rename`: at most, the old program still writes to the
card that was set aside. Then the game restarts. Blocked while the last write is less than two seconds old, because a save arrives in
many pieces.

## Window and full screen

macOS drops the switch to full screen if the window has not shown a picture yet or another full-screen instance is just closing.
`FullSync` therefore compares wish and reality and tries up to five times. The green window button changes the setting as well.

## Picture

- **Brightness** is a gamma applied to the game picture only, not to menu or TV housing. White stays white, shadows come up. Measure
  first what makes the picture dark: our CRT filters dim only the brightest areas (255 → 215) and leave shadows unchanged.
- The CPU draws the menu at window resolution. In full screen that is more than five million pixels: fill areas in parallel by row and
  redraw only what changed (main page 29 → 3 ms, controller page 83 → 13 ms).

## Boot animation

`boot.rs` lets macOS (AVFoundation) decode a supplied video and sends picture and sound through the game's own output. The guest thread
waits meanwhile. If the animation opens the audio device at 32 kHz and the game uses 48 kHz, `audio.rs` changes the rate. In full
screen it starts after the transition, otherwise the beginning is lost.

## Controller

Select and Home (`Button::Mode`) open the menu as long as they are not assigned; the GameCube has neither. Do not rely on Home alone,
because macOS may use that button itself.
