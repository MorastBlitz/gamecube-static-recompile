#!/usr/bin/env python3
"""Sucht SDK-Funktionen (OS, VI, AR, DVD) in einer DOL und schreibt symbols.csv und launcher/game.h.

  find_sdk.py find  dol/main.dol sdk_sigs.json [--csv symbols.csv] [--header launcher/game.h]
  find_sdk.py learn dol/main.dol namen.csv sdk_sigs.json     Fingerabdrücke aus einer DOL mit bekannten Namen ergänzen

namen.csv: "ADRESSE,Name" je Funktion ("Name?" = nicht in jedem Spiel
vorhanden; drittes Feld "adresse" = nur die Adresse merken, die Funktion bleibt original); "ADRESSE,=KONSTANTE,art" für eine Konstante, die der Befehl an ADRESSE verrät:
art sda = Versatz zu r13, abs = Adresse aus lis+addi (ADRESSE = der addi).

Ein Fingerabdruck ist ein Hash über die Befehle ohne alles, was der Linker einsetzt (Sprungziele, r13-/r2-Versätze,
lis-Adressen). Er passt nur bei gleicher SDK-Fassung. Für andere Fassungen nennt "find" die ähnlichsten Funktionen;
solche Treffer von Hand prüfen, sie werden nicht übernommen.
"""
import bisect, hashlib, json, struct, sys


class Dol:
    def __init__(s, path):
        d = open(path, 'rb').read()
        u = lambda o, n: struct.unpack('>%dI' % n, d[o:o + 4 * n])
        s.secs = [(a, struct.unpack('>%dI' % (z // 4), d[o:o + z // 4 * 4]), i < 7) for i, (o, a, z) in enumerate(zip(u(0, 18), u(0x48, 18), u(0x90, 18))) if z]
        s.entry = u(0xE0, 1)[0]
        s.code = {}
        for a, w, text in s.secs:
            if text: s.code.update((a + 4 * i, x) for i, x in enumerate(w))
        s.starts = s._starts()

    def _starts(s):
        out = {s.entry}
        for a, w in s.code.items():
            if w & 0xFC000003 == 0x48000001:                       # bl
                t = a + sx(w & 0x3FFFFFC, 26)
                if t in s.code: out.add(t)
            if w in (0x4E800020, 0x4C000064):                      # nach blr/rfi beginnt meist eine neue Funktion
                n = a + 4
                while s.code.get(n) == 0: n += 4                   # Füllwörter
                if n in s.code: out.add(n)
        return sorted(out)

    def func_of(s, a): return s.starts[bisect.bisect_right(s.starts, a) - 1]

    def words(s, a, n=None):
        if n is None:
            i = bisect.bisect_right(s.starts, a); n = (s.starts[i] - a) // 4 if i < len(s.starts) else 64
        return [s.code.get(a + 4 * k, 0) for k in range(n)]


def sx(v, bits): return v - (1 << bits) if v >> (bits - 1) else v


def mask(words):
    """Alles entfernen, was der Linker einsetzt."""
    out, addr_regs = [], set()
    for w in words:
        op, rt, ra = w >> 26, w >> 21 & 31, w >> 16 & 31
        if op == 18: w &= 0xFC000003
        elif op == 15 and ra == 0:
            hi = w & 0xFFFF; addr_regs.discard(rt)
            if 0x8000 < hi < 0x8180: addr_regs.add(rt); w &= 0xFFFF0000   # 0x8000 selbst = OS-Globale, bleibt
        elif (op in (14, 24) or 32 <= op <= 55):
            base = rt if op == 24 else ra
            if base in (2, 13) or base in addr_regs: w &= 0xFFFF0000
        out.append(w)
    return out


def digest(m): return hashlib.sha1(struct.pack('>%dI' % len(m), *m)).hexdigest()[:16]
def shingles(m): return sorted({int(hashlib.sha1(struct.pack('>4I', *m[i:i + 4])).hexdigest()[:6], 16) for i in range(max(1, len(m) - 3)) if len(m) >= 4})


def r13(dol):
    """__init_registers lädt r13 mit lis+ori (oder lis+addi)."""
    for a, w in dol.code.items():
        if w & 0xFFFF0000 == 0x3DA00000:
            n = dol.code.get(a + 4, 0)
            if n >> 16 == 0x61AD: return (w & 0xFFFF) << 16 | n & 0xFFFF
            if n >> 16 == 0x39AD: return ((w & 0xFFFF) << 16) + sx(n & 0xFFFF, 16) & 0xFFFFFFFF
    return 0


def constant(dol, addr, kind):
    w = dol.code[addr]; lo = sx(w & 0xFFFF, 16)
    if kind == 'sda': return lo
    base = w >> 16 & 31
    for back in range(1, 40):                                      # zugehöriges lis suchen
        p = dol.code.get(addr - 4 * back, 0)
        if p >> 26 == 15 and p >> 21 & 31 == base: return ((p & 0xFFFF) << 16) + lo & 0xFFFFFFFF
    raise ValueError('kein lis zu %08X' % addr)


def learn(dol, names, out):
    try: db = json.load(open(out))
    except FileNotFoundError: db = []
    fn, consts, keep = {}, [], set()
    for l in open(names):
        p = [x.strip() for x in l.split('#')[0].split(',')]
        if len(p) < 2: continue
        a = int(p[0], 16)
        if p[1][0] == '=': consts.append((a, p[1][1:], p[2]))
        else:
            fn[a] = p[1]
            if p[2:] == ['adresse']: keep.add(a)
    maybe = {n.rstrip('?') for n in fn.values() if n.endswith('?')}; fn = {a: n.rstrip('?') for a, n in fn.items()}
    for a, _, _ in consts:
        s = dol.func_of(a); fn.setdefault(s, '')
    for a, name in sorted(fn.items()):
        m = mask(dol.words(a)); h = digest(m)
        if any(e['hash'] == h and e['name'] == name for e in db): continue
        db.append({'name': name, 'optional': name in maybe, 'hle': bool(name) and a not in keep, 'len': len(m), 'hash': h, 'like': shingles(m),
                   'const': [[c, (x - a) // 4, k] for x, c, k in consts if dol.func_of(x) == a]})
    json.dump(db, open(out, 'w'), separators=(',', ':')); print(len(db), 'Fingerabdrücke in', out)


def find(dol, db, csv, header):
    by_len, cache = {}, {}
    for a in dol.starts: by_len.setdefault(len(dol.words(a)), []).append(a)
    found, values, open_ = {}, {}, []
    for e in db:
        hit = [a for a in by_len.get(e['len'], []) if digest(mask(dol.words(a))) == e['hash']]
        label = e['name'] or 'Quelle von ' + ', '.join(c[0] for c in e['const'])
        if len(hit) == 1:
            if e['name']: found[hit[0]] = e['name']
            for c, i, k in e['const']: values[c] = (constant(dol, hit[0] + 4 * i, k), k)
            print('%08X  %s' % (hit[0], label)); continue
        if len(hit) > 1: open_.append((label, 'mehrdeutig: ' + ' '.join('%08X' % a for a in hit[:6]))); continue
        want = set(e['like'])
        def score(a):
            if a not in cache: cache[a] = set(shingles(mask(dol.words(a))))
            return len(want & cache[a]) / max(1, len(want | cache[a]))
        best = sorted(((score(a), a) for a in dol.starts), reverse=True)[:3] if want else []
        open_.append((label, 'ähnlich: ' + ', '.join('%08X (%.0f %%)' % (a, 100 * s) for s, a in best) if best and best[0][0] > .15 else 'kein Kandidat'))
    maybe = {e['name'] for e in db if e.get('optional')}
    names_open = [o for o in open_ if o[0] not in maybe and o[0] not in found.values()]   # mehrere SDK-Fassungen je Name erlaubt
    print('\n%d gefunden, %d offen' % (len(found), len(names_open)))
    for n, t in names_open: print('  OFFEN %-28s %s' % (n, t))
    hle = {e['name'] for e in db if e.get('hle')}
    if csv:
        open(csv, 'w').write('# Adresse,Name der Funktionen, die der Launcher ersetzt (von find_sdk.py; offene Einträge von Hand ergänzen)\n' + ''.join('%08X,%s\n' % x for x in sorted(found.items()) if x[1] in hle))
    if header:
        need = sorted({(c[0], c[2]) for e in db for c in e['const']})
        t = '// Adressen dieses Spiels, erzeugt von scripts/find_sdk.py. 0 = nicht gefunden: von Hand eintragen.\n#pragma once\n#include <cstdint>\nnamespace game {\n'
        t += 'constexpr uint32_t R13 = 0x%08Xu;\n' % r13(dol)
        for c, k in need:
            v = values.get(c, (0, k))[0]
            t += ('constexpr int32_t %s = %s;\n' % (c, ('-0x%X' % -v if v < 0 else '0x%X' % v))) if k == 'sda' else 'constexpr uint32_t %s = 0x%08Xu;\n' % (c, v)
        inv = {n: a for a, n in found.items()}
        for e in sorted({e['name'] for e in db if e['name']}): t += 'constexpr uint32_t FN_%s = 0x%08Xu;\n' % (e.lstrip('_'), inv.get(e, 0))
        open(header, 'w').write(t + '}  // namespace game\n')
    return not names_open


if __name__ == '__main__':
    a = sys.argv[1:]
    if len(a) >= 4 and a[0] == 'learn': learn(Dol(a[1]), a[2], a[3])
    elif len(a) >= 3 and a[0] == 'find':
        opt = lambda n: a[a.index(n) + 1] if n in a else None
        sys.exit(0 if find(Dol(a[1]), json.load(open(a[2])), opt('--csv'), opt('--header')) else 2)
    else: sys.exit(__doc__)
