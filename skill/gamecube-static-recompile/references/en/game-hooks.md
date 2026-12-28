# Hooking into the game

For things the game does not offer: skipping intros, saving anywhere, disc changes without a prompt.
**Principle: trigger the game's own function, do not rebuild it.** Its checks and state stay valid that way.

## Attaching (`launcher/spiel.cpp`)

- Functions called through pointers (vtable, callback) can be replaced with `g_func_table.register_func(address, own)` without
  retranslating. Direct calls (`bl`) bypass the table; list the name in `symbols.csv` for those.
- The game tick is a good place: the function that runs once per frame through a pointer.
- Call guest functions with a copy of the context and a lowered r1 (`guest()`).

## Finding the places

1. **Strings:** search the DOL for text (file names, menu names, state names), then for the code that loads its address (`lis`+`addi`
   or an offset from r13). State names often reveal whole state machines.
2. **Compare memory:** dump RAM in known situations (walking, combat, text open, movie) and look for bytes that separate exactly the
   wanted one. Cross-check with further runs; candidates that fit by chance are common.
3. **Pointers over flags:** a pointer to the active mode object is more reliable than a set of single flags.

## Examples from our port

- **Intro:** the game listed the movie in a table as "cannot be skipped". Button presses therefore did nothing; calling the game's
  own abort function once the movie ran did.
- **Centred movies:** the game draws movies 512 lines tall but outputs only 464. The hook sets the height of the movie object to 464/512
  every frame. How we got there: `GC_DRAWLOG` showed position and vertex format of the movie quad, a search for exactly that `GXBegin` in
  the code found the drawing routine, and its callers led to the place where the game sets position and size.
- **Save anywhere:** the save manager is triggered as it is at a save point. The save held the exact position but also needed the
  number of a save point, otherwise the list name and the environment were missing after loading.
- **Locks:** allow it only while the "explore" mode is active, controls are free and there is no letterbox, for one full second.
  Between two scenes there are short gaps in which everything looks free.

## Check afterwards

New game up to free movement, later movies, save → restart → load → keep playing, setting off = original behaviour.
In the template's menu, "Jetzt speichern" (save now) and "Intro überspringen" (skip intro) do nothing until `spiel.cpp` connects them
(`gcsave_tick`, `gcskip_intro`).
