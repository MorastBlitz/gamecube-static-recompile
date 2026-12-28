# GameCube Static Recompile

English · [Deutsch](README.de.md)

A toolkit for building a GameCube game as a native program for Apple Silicon: the game's PowerPC code is translated to C++, and our
own runtime replaces the console hardware. It grew out of the finished port of "The Third Age" (German version).

**No game data is included.** You need your own disc image.

## Contents

| Path | Purpose |
|---|---|
| `skill/gamecube-static-recompile/SKILL.md` | Guide for Claude Code: milestones, checks, symptoms and causes ([German](skill/gamecube-static-recompile/SKILL.de.md)) |
| `skill/…/references/en`, `…/de` | Findings by topic: translator, runtime, graphics and audio, testing and performance, hooking into the game, the finished app |
| `skill/…/neues_projekt.sh` | creates a new project from an ISO |
| `skill/…/vorlage/` | template: runtime, menu (F1 or Select), picture filters, test programs and scripts |

## Starting a new game

Requires Xcode command line tools, CMake, Rust, Python 3 and internet access (gcrecomp is downloaded).

    sh skill/gamecube-static-recompile/neues_projekt.sh ~/projects/MyGame "My Game" ~/isos/MyGame.iso 1
    cd ~/projects/MyGame
    sh scripts/build.sh
    sh scripts/run.sh ~/isos/MyGame.iso
    sh scripts/make_app.sh       # app for double-clicking; needs only the ISO from then on

The last number in the first line is the number of discs. Keep the project on a local drive, because the build creates a very large
number of files.

## Installing the skill

    cp -R skill/gamecube-static-recompile ~/.claude/skills/

After that, a request such as "Statically recompile this GameCube game: ~/isos/MyGame.iso" is enough in Claude Code.

## What to expect

The toolkit has been verified with **one** game: a freshly created project for it builds without manual work and runs into the
playable scene. Another game needs work:

- Other SDK versions contain different functions. `find_sdk.py` then lists candidates that must be checked by hand.
- Some graphics and audio features the first game did not use are missing (see `references/en/graphics-audio.md`).
- "Jetzt speichern" (save now) and "Intro überspringen" (skip intro) in the menu need a connection in `launcher/spiel.cpp` per game.
- Menu texts and source code comments are in German.

## License

[MIT](LICENSE). Notes on third-party parts: [THIRD-PARTY.md](THIRD-PARTY.md). The license does not cover games: programs built with
this toolkit contain translated code of the game and must not be distributed.
