#!/bin/sh
set -e
cd "$(dirname "$0")"
N=${1:-20000}; SEED=${2:-1}; STRIDE=8; [ "$3" = br ] && STRIDE=32
../venv/bin/python gen.py $N $SEED $3
rm -rf out && ../tools/gcrecomp/build/gcrecomp_recompiler test.dol --output out --namespace ta --extra-funcs extra.txt --funcs-per-file 4000 >/dev/null
# Dispatch-Funktion erzeugen
python3 - <<PY
n=$N
s='#include "recomp_common.h"\n#include "recomp_funcs.h"\nnamespace ta {\nvoid run_test(int i, PPCContext* ctx, Memory* mem) {\n switch(i){\n'
for i in range(n): s+='  case %d: func_%08X(ctx, mem); break;\n'%(i,0x80003100+$STRIDE*i)
s+=' }\n}\n}\n'
open('out/dispatch.cpp','w').write(s)
PY
clang++ -O1 -fwrapv -std=c++20 -w -I../tools/gcrecomp/include -Iout harness.cpp out/*.cpp ../launcher/build/gcrecomp/libgcrecomp_runtime.a -o harness
./harness >/dev/null
../venv/bin/python compare.py $3
