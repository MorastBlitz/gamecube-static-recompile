# Translator (gcrecomp)

Source: https://github.com/sp00nznet/gcrecomp at 67491ae plus `patches/gcrecomp.patch`. Only the translator and the core runtime are
built; its graphics backend is Windows/D3D11. After changing `tools/gcrecomp`, regenerate the patch
(`git -C tools/gcrecomp diff 67491ae > patches/gcrecomp.patch`) or the changes are lost.

## Steps in `scripts/build.sh`

1. The first pass finds functions through branch targets.
2. `extra_funcs.py` adds entries that are only reached through pointers: every address right after `blr`/`rfi`,
   plus the forwarding stubs of C++ multiple inheritance (`addi r3,r3,-N; b target`), which may also follow a `b`.
3. Second pass with that list. If an entry is missing, the runtime logs `Unresolved call` at the indirect call
   and carries on as if nothing had happened. In our port this lost the fade-in after a battle. Search the log for it after every run.
4. `hle_patch.py` replaces the body of every function in `symbols.csv` with a call to our own version.

A clean build compiles more than 10,000 functions. After that `cmake --build launcher/build` only builds what changed.

## What the patch fixes

- **Entry point:** if a tail-call target lies before the function, the generated code started with the wrong block. Fix: `goto` the entry.
- **ra = 0** in indexed loads (`lbzx`, `lhzx`, `lwzx`, `dcbz`) means the value 0, not register r0.
- **Jump tables** whose address is loaded into a register far ahead of the `bctr` are searched for in the whole function.
- **Rc bit:** CR0 must be set for all arithmetic and logic instructions.
- **Conditional returns** using CTR and CR (`bdnzflr` etc.) were wrong.
- **Swapped opcodes:** `subfme`/`subfze`; `mtsr`, `mtsrin`, `mfsr`, `mfsrin`.
- **Missing instructions:** `stfiwx`, `psq_lx/lux/stx/stux`, `mfspr/mtspr` for SRR, SPRG, HID, DMA.
- **Floating point:** `fma` instead of multiply-then-add, round to single only at the end, `stfs` truncates instead of rounding,
  `fctiw` saturates, division by zero does not crash.
- **Paired singles:** ps0 *is* the FPR (`f[i]`), not separate storage. Single instructions also write ps1. The target may be a source,
  so use temporaries. Quantization uses a signed 6-bit scale and saturates.
- **Interrupts:** every backward branch contains `IRQ_POLL()`; otherwise a loop waits forever for a flag.
- **Memory access:** inline fast path for main RAM, everything else (devices, MMU) in `*_slow`.

## Checking: `conform/`

`run.sh <count> <seed>` generates random instructions, runs them in the recompiled code and in Unicorn, and compares registers and
memory. `br` as a third argument checks branches against a Python model, `fp` checks floating point. Needs `capstone` and `unicorn` in `venv/` and a finished
launcher build (for the runtime library). Unicorn does not support every Gekko instruction, so check paired singles against the
specification as well.

State of the template: 0 deviations without an argument and with `br`. With `fp` two explained groups remain, just under 1 %:

- `fctiw`/`fctiwz` with values that are too large: Unicorn returns 0x80000000; by the specification 0x7FFFFFFF is right.
- `fnmadd`/`fnmsub`: the sign is wrong when the result is exactly 0. Clang turns `-fma(…)` into the arm64 instruction `fnmadd`, which
  treats zero differently. No visible effect in our port, therefore not fixed.

**Run this test before debugging inside the game.** Otherwise a wrong instruction surfaces a thousand calls later as a script error.

## Compiling

`-fwrapv` is required (the game relies on overflow), `-O1` is enough. `-w` because generated code produces thousands of warnings.
