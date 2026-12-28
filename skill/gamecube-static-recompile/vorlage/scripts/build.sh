#!/bin/sh
# Komplett-Build: Recompile -> HLE-Patch -> native Binary (arm64). TRACE_RANGE="LO HI" protokolliert Funktionsaufrufe.
set -e
cd "$(dirname "$0")/.."
R=./tools/gcrecomp/build/gcrecomp_recompiler
if [ ! -f extra_funcs.txt ]; then   # Einstiege, die nur über Zeiger erreicht werden: erster Durchgang findet die bekannten
  rm -rf recompiled; $R dol/main.dol --output recompiled --project Spiel --namespace ta >/dev/null
  python3 -I scripts/extra_funcs.py dol/main.dol recompiled/recomp_register.cpp extra_funcs.txt
fi
rm -rf recompiled
$R dol/main.dol --output recompiled --project Spiel --namespace ta --extra-funcs extra_funcs.txt | grep -E "Done|Phase 2"
python3 -I scripts/hle_patch.py symbols.csv recompiled
[ -n "$TRACE_RANGE" ] && python3 -I scripts/trace_patch.py $TRACE_RANGE
cmake -S launcher -B launcher/build -DCMAKE_BUILD_TYPE=Release >/dev/null
cmake --build launcher/build -j"$(sysctl -n hw.ncpu)" 2>&1 | grep -E "error|Linking CXX executable|Built target" || true
