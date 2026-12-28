#!/usr/bin/env python3
"""Ersetzt recompilierte Funktionskörper durch HLE-Trampoline (Namen aus symbols.csv).
Nur Namen, die die gcrecomp-Laufzeit kennt (lookup_os_func), werden gebunden; andere bleiben Original."""
import re,sys,glob
csv,outdir,skip=sys.argv[1],sys.argv[2],set(sys.argv[3:])
syms={}
for l in open(csv):
    l=l.strip()
    if not l or l[0]=='#': continue
    a,n=l.split(',',1); syms[int(a,16)]=n.strip()
# Namen, für die es eine eigene Fassung gibt: Tabellen in launcher/os_sched.cpp und in der gcrecomp-Laufzeit
known=set()
for f in ["launcher/os_sched.cpp","tools/gcrecomp/src/os/os_funcs.cpp"]: known|=set(re.findall(r'"(\w+)"',open(f).read()))
bad=[n for n in syms.values() if n not in known]
if bad: sys.exit("symbols.csv: ohne eigene Fassung im Launcher: "+", ".join(bad))
done=0
for f in sorted(glob.glob(outdir+"/recomp_[0-9]*.cpp")):
    t=open(f).read(); o=t
    for a,n in syms.items():
        if n in skip: continue
        pat=re.compile(r"(void func_%08X\(PPCContext\* ctx, Memory\* mem\) \{\n).*?(\n\}\n)"%a,re.S)
        rep=r'\1    static gcrecomp::RecompiledFunc hle = gc_lookup_hle("%s");\n    hle(ctx, mem);\n    return;\2'%n
        t,c=pat.subn(rep,t,count=1); done+=c
    if t!=o:
        t=re.sub(r"^(namespace \w+ \{)",r"gcrecomp::RecompiledFunc gc_lookup_hle(const char* name);\n\1",t,count=1,flags=re.M)
        open(f,'w').write(t)
print("gepatcht:",done,"von",len(syms))
