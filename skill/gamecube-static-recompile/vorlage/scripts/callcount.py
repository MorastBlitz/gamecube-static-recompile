#!/usr/bin/env python3
"""Zählt bl-Ziele im Bereich lo..hi, getrennt nach Aufrufern innerhalb/außerhalb."""
import sys,collections; sys.path.insert(0,__file__.rsplit('/',1)[0])
from dolimg import Dol
D=Dol("dol/main.dol"); lo,hi=int(sys.argv[1],16),int(sys.argv[2],16)
ext=collections.Counter(); inn=collections.Counter()
for a,z in D.text():
    for ad in range(a,a+z,4):
        w=D.w(ad)
        if (w&0xFC000003)==0x48000001:  # bl
            off=w&0x03FFFFFC
            if off&0x2000000: off-=0x4000000
            t=(ad+off)&0xFFFFFFFF
            if lo<=t<hi: (inn if lo<=ad<hi else ext)[t]+=1
for t,c in ext.most_common(int(sys.argv[3]) if len(sys.argv)>3 else 60):
    print("%08X ext=%4d int=%3d"%(t,c,inn[t]))
