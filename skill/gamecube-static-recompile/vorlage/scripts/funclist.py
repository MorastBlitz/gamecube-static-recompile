#!/usr/bin/env python3
"""Listet Funktionen in einem Adressbereich mit Größe, Aufrufen und auffälligen Konstanten."""
import sys,re; sys.path.insert(0,__file__.rsplit('/',1)[0])
from dolimg import Dol
D=Dol("dol/main.dol")
lo,hi=int(sys.argv[1],16),int(sys.argv[2],16)
known=set()
for l in open("recompiled/recomp_register.cpp"):
    m=re.search(r"register_func\(0x([0-9A-F]+)",l)
    if m: known.add(int(m.group(1),16))
starts=sorted(a for a in known if lo<=a<hi)
for s,e in zip(starts,starts[1:]+[hi]):
    ins=D.dis(s,min((e-s)//4,300))
    calls=[x.split()[-1][-4:] for x in ins if x.split()[1]=='bl']
    ls=[x for x in ins if ' lwz ' in x and 'r13' in x]
    print("%08X %4d bl:%s"%(s,e-s," ".join(calls[:8])))
