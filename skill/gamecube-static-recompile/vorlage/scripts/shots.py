#!/usr/bin/env python3
"""Fügt die internen Screenshots (GC_SHOTEVERY) zu einem Kontaktbogen zusammen: shots.py <Ordner> <Ausgabe.png> [Spalten] [Breite]"""
import sys, glob
from PIL import Image
d, out = sys.argv[1], sys.argv[2]
cols = int(sys.argv[3]) if len(sys.argv) > 3 else 4
w = int(sys.argv[4]) if len(sys.argv) > 4 else 320
fs = sorted(glob.glob(d + '/f*.ppm'))
ims = [Image.open(f).resize((w, w * 3 // 4)) for f in fs]
rows = (len(ims) + cols - 1) // cols
m = Image.new('RGB', (cols * w, rows * (w * 3 // 4)))
for i, im in enumerate(ims): m.paste(im, ((i % cols) * w, (i // cols) * (w * 3 // 4)))
m.save(out); print(len(ims), 'Bilder')
