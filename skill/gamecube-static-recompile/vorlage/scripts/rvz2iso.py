#!/usr/bin/env python3
"""RVZ -> ISO (nur GameCube/Raw-Daten). Junk-Bereiche (Disc-Padding) werden mit Nullen gefüllt, nicht regeneriert."""
import struct, sys, zstandard

def main(src, dst):
    f = open(src, 'rb')
    h1 = f.read(0x48)
    magic, ver, ver_c, h2size = struct.unpack('>4sIII', h1[:16])
    iso_size, rvz_size = struct.unpack('>QQ', h1[0x24:0x34])
    assert magic == b'RVZ\x01', magic
    h2 = f.read(h2size)
    disc_type, comp, level, chunk = struct.unpack('>IIiI', h2[:16])
    disc_header = h2[16:16 + 0x80]
    o = 16 + 0x80
    nparts, psize, poff = struct.unpack('>IIQ', h2[o:o + 16]); o += 16 + 20
    nraw, rawoff, rawsize = struct.unpack('>IQI', h2[o:o + 16]); o += 16
    ngroups, grpoff, grpsize = struct.unpack('>IQI', h2[o:o + 16]); o += 16
    print(f"disc_type={disc_type} comp={comp} chunk={chunk:#x} parts={nparts} raw={nraw} groups={ngroups} iso={iso_size}")
    assert comp == 5, "nur zstd unterstützt"
    dctx = zstandard.ZstdDecompressor()
    def read_table(off, size, n, esz):
        f.seek(off); data = f.read(size)
        data = dctx.decompressobj().decompress(data)
        return [data[i * esz:(i + 1) * esz] for i in range(n)]
    raws = [struct.unpack('>QQII', e) for e in read_table(rawoff, rawsize, nraw, 24)]
    groups = [struct.unpack('>III', e) for e in read_table(grpoff, grpsize, ngroups, 12)]
    out = open(dst, 'wb'); out.truncate(iso_size)
    out.seek(0); out.write(disc_header)
    for (doff, dsize, gidx, ng) in raws:
        skip = doff % 0x8000
        pos0 = doff - skip; total = dsize + skip
        for g in range(ng):
            goff, gsz, packed = groups[gidx + g]
            gpos = pos0 + g * chunk
            glen = min(chunk, pos0 + total - gpos)
            csz = gsz & 0x7FFFFFFF
            if csz == 0: continue
            f.seek(goff * 4); raw = f.read(csz)
            if not (gsz & 0x80000000):
                data = raw            # Bit 31 nicht gesetzt: unkomprimiert
            else:
                try: data = dctx.decompressobj().decompress(raw)
                except zstandard.ZstdError: data = raw   # unkomprimiert gespeichert (z. B. reine Junk-Gruppen)
            if packed:
                res = bytearray(); p = 0
                while p < len(data) and len(res) < glen:
                    sz = struct.unpack('>I', data[p:p + 4])[0]; p += 4
                    if sz & 0x80000000:
                        sz &= 0x7FFFFFFF; p += 68; res += bytes(sz)   # Junk -> Nullen
                    else:
                        res += data[p:p + sz]; p += sz
                data = bytes(res)
            if False: print('G', gidx + g, 'gpos', hex(gpos), 'glen', hex(glen), 'csz', csz, 'packed', packed, 'len', len(data), data[:16].hex())
            data = data[:glen]
            out.seek(gpos); out.write(data)
    out.close()
    print("fertig", dst)
main(sys.argv[1], sys.argv[2])
