#!/bin/sh
# Neues Recompile-Projekt aus der Vorlage / new recompile project from the template:
#   sh neues_projekt.sh <Zielordner> "<Name des Spiels>" <Disc1.iso> [Anzahl Discs]
# Braucht / needs: git, cmake, cargo, python3, Xcode-Werkzeuge. GCRECOMP=<Ordner oder URL> nimmt eine andere Quelle für gcrecomp.
set -e
[ $# -ge 3 ] || { sed -n 2,4p "$0"; exit 1; }
SRC="$(cd "$(dirname "$0")" && pwd)/vorlage"; DIR=$1; NAME=$2; ISO=$3; DISCS=${4:-1}
[ -f "$ISO" ] || { echo "ISO fehlt: $ISO"; exit 1; }
[ -e "$DIR" ] && [ -n "$(ls -A "$DIR" 2>/dev/null)" ] && { echo "Zielordner ist nicht leer: $DIR"; exit 1; }
case "$ISO" in /*) ;; *) ISO="$(pwd)/$ISO";; esac
mkdir -p "$DIR/dol"; cp -R "$SRC/." "$DIR/"; cd "$DIR"; mv gitignore.txt .gitignore
ID=$(python3 -I scripts/extract_dol.py "$ISO" dol/main.dol)
ID=${ID%% *}; SLUG=$(printf %s "$NAME" | sed 's/ä/ae/g;s/ö/oe/g;s/ü/ue/g;s/Ä/Ae/g;s/Ö/Oe/g;s/Ü/Ue/g;s/ß/ss/g' | iconv -t ASCII//TRANSLIT 2>/dev/null | tr 'A-Z' 'a-z' | tr -cs 'a-z0-9' '_' | sed 's/^_//;s/_$//')
echo "Spiel $ID, Programmname $SLUG, $DISCS Disc(s)"
NAME="$NAME" SLUG="$SLUG" ID="$ID" DISCS="$DISCS" perl -pi -e 's/\@(NAME|SLUG|ID|DISCS)\@/$ENV{$1}/g' gcsched/src/spiel.rs launcher/CMakeLists.txt scripts/make_app.sh scripts/run.sh
git clone -q "${GCRECOMP:-https://github.com/sp00nznet/gcrecomp}" tools/gcrecomp
git -C tools/gcrecomp checkout -q -b spiel 67491ae
git -C tools/gcrecomp apply ../../patches/gcrecomp.patch
cmake -S tools/gcrecomp -B tools/gcrecomp/build -DCMAKE_BUILD_TYPE=Release >/dev/null
cmake --build tools/gcrecomp/build --target gcrecomp_recompiler -j"$(sysctl -n hw.ncpu)" 2>&1 | grep -E " error|Built target" || true
git init -q
python3 -I scripts/find_sdk.py find dol/main.dol scripts/sdk_sigs.json --csv symbols.csv --header launcher/game.h || echo "-> Offene Einträge in symbols.csv und launcher/game.h von Hand ergänzen, dann: sh scripts/build.sh"
echo "Fertig: $(pwd)"
