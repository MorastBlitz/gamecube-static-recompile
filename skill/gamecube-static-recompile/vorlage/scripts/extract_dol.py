#!/usr/bin/env python3
"""Entnimmt main.dol aus einem GameCube-ISO: extract_dol.py <iso> <ziel.dol>. Gibt Spielkennung und Disc-Nummer aus."""
import struct, sys
f = open(sys.argv[1], 'rb'); h = f.read(0x440)
if h[0x1C:0x20] != b'\xC2\x33\x9F\x3D': sys.exit('Kein GameCube-ISO (RVZ zuerst mit rvz2iso.py umwandeln).')
off = struct.unpack('>I', h[0x420:0x424])[0]; f.seek(off); d = f.read(0x100)
size = max(o + z for o, z in zip(struct.unpack('>18I', d[:72]), struct.unpack('>18I', d[0x90:0xD8])))
f.seek(off); open(sys.argv[2], 'wb').write(f.read(size)); print(h[:6].decode('ascii'), h[6] + 1)
