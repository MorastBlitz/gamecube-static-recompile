# Graphics, video, audio

## Reference

Dolphin (`brew install --cask dolphin`) with its own user folder: `Dolphin -u <folder> -b -e <iso>`. Picture: view the same scene side
by side. Audio: `-C Dolphin.DSP.DumpAudio=True`, with LLE (`DSPHLE=False`) for exact comparisons, because Dolphin's HLE itself
deviates from the original in interpolation. Dolphin is GPL: compare behaviour, do not copy code, or the MIT License no longer fits.

## GX (`gcsched/src/gx*`)

- A separate thread reads commands from the FIFO, decodes vertices and draws with wgpu/Metal. TEV stages become WGSL shaders
  (`tevgpu.rs`), cached by register state.
- **PI FIFO:** `GXBeginDisplayList` redirects writes to RAM (PI base ≠ CP base). Ignoring this yields empty display lists; in our
  port the entire floor was missing because of it.
- The range 0xCC008000–1F counts as FIFO, for `psq_st` and `stfd` as well.
- Scale texture coordinates by SU_SSIZE/TSIZE (BP 0x30+2i). Respect the scissor offset in BP 0x59.
- The copy rectangle (BP 0x49/0x4A) defines the output, not a fixed 640×480.
- EFB copies are often blur stages. At a higher internal resolution, enlarge only 1:1 copies or the glow disappears.
- Texture cache: check frequently changing textures (text, video) completely, sample the rest.
- `GC_SOFT=1` draws on the CPU. If it shows the same fault, the cause lies before the GPU (decoding, state).

Not used so far, therefore not implemented or not verified: lines and points, colour channel 1, specular, emboss texgen, Z textures,
MSAA, mipmaps. Another game may need them.

## Finding a fault within one frame

1. Pin down frame and frame number: `GC_SHOTEVERY`, `GC_SCRIPT_BYFRAME=1`.
2. `GC_DRAWLOG=<frame>` lists all draw calls with their state.
3. `GC_STEPF=<frame> GC_STEPN=<n>` draws n more calls with every frame from there on; with `GC_STEPSKIP=1` a different block of n calls
   is left out per frame instead. The frame in which the fault appears or vanishes names the block. Reduce n.
4. Compare its state with Dolphin. `GC_TEXDUMP`, `GC_TEXLOG`, `GC_COPYLOG`, `GC_DLLOG` show textures, copies, lists.

## Presentation

Hand the finished frame to the window as a shared Metal texture (no readback through the CPU). VBlank follows the display clock
(CVDisplayLink, 59–61 Hz); a second timer causes dropped frames. Filters and menu render at window resolution.

## Audio (`ax.rs`, `audio.rs`)

- The AX mixer executes the game's command list directly. Report unknown commands instead of skipping them: their length is unknown
  and the rest of the list is lost.
- AI DMA is 32 kHz (AICR bit 6). The fill level of the ring buffer (target 40 ms) sets the pace.
- Check: `GC_WAVOUT=<file>` (raw s16le stereo, 32 kHz) against the Dolphin dump; our intro was bit-identical.
- Not implemented: ITD, compressor, streaming from disc (DTK).
