#!/usr/bin/env python3
"""Zusätzliche Funktionseinstiege: jede Adresse direkt nach einem unbedingten blr (4E800020)."""
import sys,re; sys.path.insert(0,__file__.rsplit('/',1)[0])
from dolimg import Dol
D=Dol(sys.argv[1]); known=set()
for l in open(sys.argv[2]):
    m=re.search(r"register_func\(0x([0-9A-F]+)",l)
    if m: known.add(int(m.group(1),16))
out=[]
for a,z in D.text():
    for ad in range(a,a+z-4,4):
        if D.w(ad) in (0x4E800020,0x4C000064):
            n=ad+4
            if n not in known and n<a+z:
                w=D.w(n)
                if w not in (0,0x60000000): out.append(n)
open(sys.argv[3],'w').write("\n".join("%08X"%x for x in out)+"\n"); print(len(out),"Kandidaten")
