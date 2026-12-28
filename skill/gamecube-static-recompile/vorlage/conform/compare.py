import struct,pickle,collections
from capstone import *
md=Cs(CS_ARCH_PPC,CS_MODE_32|CS_MODE_BIG_ENDIAN)
words,inits,kinds=pickle.load(open('meta.pkl','rb'))
import math,sys
def isnan64(v): return (v>>52)&0x7FF==0x7FF and (v&((1<<52)-1))!=0
N=len(words)
res=open('results.bin','rb').read(); ref=open('ref.bin','rb').read()
mres=open('memres.bin','rb').read(); mref=open('refmem.bin','rb').read()
SZ=36*4+32*8+4
def rec(b,i): return struct.unpack_from('<36I32QI',b,i*SZ)
names=['r%d'%i for i in range(32)]+['cr','xer','lr','ctr']
def desc(w):
    for i in md.disasm(struct.pack('>I',w),0): return "%s %s"%(i.mnemonic,i.op_str)
    return "?%08x"%w
def key(w):
    op=w>>26
    if op in (59,63):
        x10=(w>>1)&0x3FF
        return "op%d xo%d"%(op, x10 if x10 in (0,32,12,14,15,40,72,136,264,583) else (w>>1)&0x1F)
    if op in (31,19): return "op%d xo%d"%(op,(w>>1)&0x3FF)
    return "op%d"%op
M=0xFFFFFFFF
def sext16(v): v&=0xFFFF; return v|0xFFFF0000 if v&0x8000 else v
def addc_(a,b,c): t=(a&M)+(b&M)+c; return t&M,t>>32
def model(w,regs,xer):
    # liefert (rd_index,result,ca) für Carry-Operationen oder None
    op=w>>26; rd=(w>>21)&31; ra=(w>>16)&31; rb=(w>>11)&31; xo=(w>>1)&0x1FF; ca=(xer>>29)&1
    A=regs[ra]; B=regs[rb]
    if op==12 or op==13: r,c=addc_(A,sext16(w),0); return rd,r,c
    if op==8: r,c=addc_(~A&M,sext16(w),1); return rd,r,c
    if op==31:
        t={10:lambda:addc_(A,B,0),138:lambda:addc_(A,B,ca),234:lambda:addc_(A,M,ca),202:lambda:addc_(A,0,ca),
           8:lambda:addc_(~A&M,B,1),136:lambda:addc_(~A&M,B,ca),232:lambda:addc_(~A&M,M,ca),200:lambda:addc_(~A&M,0,ca)}
        if xo in t: r,c=t[xo](); return rd,r,c
        if (w>>1)&0x3FF in (792,824):
            rs=rd; ra2=ra; S=regs[rs]
            n=((w>>11)&31) if ((w>>1)&0x3FF)==824 else B&0x3F
            neg=S>>31
            if n>=32: r=M if neg else 0; c=neg
            else:
                r=((S-(1<<32) if neg else S)>>n)&M; c=1 if neg and (S&((1<<n)-1)) else 0
            return ra2,r,c
    return None
CAOPS=lambda w: model(w,[0]*32,0) is not None
BRMODE=any((w>>26) in (16,) and False for w in words) or (len(sys.argv)>1 and sys.argv[1]=='br')
def brmodel(w,regs,cr,ctr):
    bo=(w>>21)&31; bi=(w>>16)&31
    if not bo&4: ctr=(ctr-1)&M
    ctr_ok=bool(bo&4) or ((ctr!=0)!=bool(bo&2))
    cond_ok=bool(bo&0x10) or (((cr>>(31-bi))&1)==(1 if bo&8 else 0))
    taken=ctr_ok and cond_ok
    if (w>>26)==16: r30=2 if taken else 1
    else: r30=0x1234 if taken and not w&1 else 1   # mit Link: Aufruf, danach geht es hinter dem Befehl weiter
    return r30,ctr
bad=collections.defaultdict(list); total=collections.Counter()
for i in range(N):
    w=words[i]; a=rec(res,i); b=rec(ref,i); regs=inits[i][0]
    inits[i]=inits[i][:5]+(inits[i][5],)
    total[key(w)]+=1
    ign=set()
    op=w>>26; xo=(w>>1)&0x3FF
    if op<59 and op==31 and (xo&0x1FF) in (491,459):                       # divw/divwu
        rb=(w>>11)&31; ra=(w>>16)&31
        if regs[rb]==0 or ((xo&0x1FF)==491 and regs[ra]==0x80000000 and regs[rb]==0xFFFFFFFF):
            ign={(w>>21)&31,'cr','xer'}
    if op in (16,19) and (w&1): ign.add('lr')
    if BRMODE:
        r30,c2=brmodel(w,regs,inits[i][1],inits[i][4])
        d=[]
        if a[30]!=r30: d.append('r30: recomp=%08x model=%08x'%(a[30],r30))
        if a[35]!=c2: d.append('ctr: recomp=%08x model=%08x'%(a[35],c2))
        if d: bad[key(w)].append((i,w,d))
        continue
    diffs=[]
    mo=model(w,regs,inits[i][2]) if CAOPS(w) else None
    for j,nm in enumerate(names):
        if j in ign or nm in ign: continue
        x,y=a[j],b[j]
        if nm=='xer': continue
        if nm=='cr':
            m_=~0x11111111&M
            if (w>>26) in (59,63,4,48,49,50,51,52,53,54,55): m_&=~0x0F000000&M
            x&=m_; y&=m_
        if mo and j==mo[0]: y=mo[1]
        if op==31 and xo==339 and j==(w>>21)&31 and (w>>11)&0x3FF==0x20: y=inits[i][2]   # mfxer: Unicorn setzt beim Schreiben von XER das OV-Bit dazu
        if x!=y: diffs.append((nm,x,y))
    if mo:
        got=(a[33]>>29)&1
        if got!=mo[2]: diffs.append(('CA',got,mo[2]))
        if (w&1) and (w>>26)==31 or ((w>>26) in (13,) ):
            r=mo[1]; sg=r>>31; exp=8 if sg else (2 if r==0 else 4)
            if ((a[32]>>28)&0xE)!=exp: diffs.append(('cr0',(a[32]>>28)&0xE,exp))
        # CR0 der Referenz (Unicorn) ist hier unzuverlässig
        diffs=[d for d in diffs if not (d[0]=='cr' and True)]
    op=w>>26; xo2=(w>>1)&0x3FF
    for k in range(32):
        x=a[36+k]; y=b[36+k]
        if x==y: continue
        if isnan64(x) and isnan64(y): continue
        if op==63 and xo2 in (14,15) and ((w>>21)&31)==k and (x&0xFFFFFFFF)==(y&0xFFFFFFFF): continue
        diffs.append(('f%d'%k,x,y))
    if mres[i*4096:(i+1)*4096]!=mref[i*4096:(i+1)*4096]: diffs.append(('mem',0,0))
    if diffs: bad[key(w)].append((i,w,diffs))
nb=sum(len(v) for v in bad.values())
print("Tests:",N,"Abweichungen:",nb)
for k,v in sorted(bad.items(),key=lambda kv:-len(kv[1])):
    print("\n[%s] %d/%d"%(k,len(v),total[k]))
    for i,w,d in v[:2]:
        regs,cr,xer,lr,ctr=inits[i][:5]
        ra=(w>>16)&31; rb=(w>>11)&31; rs=(w>>21)&31
        print("   %s | rt/rs=%08x ra=%08x rb=%08x cr=%08x xer=%08x"%(desc(w),regs[rs],regs[ra],regs[rb],cr,xer))
        def fmt(n,x,y):
            if n.startswith('f') and n[1:].isdigit():
                f=lambda v: "%016x(%r)"%(v,struct.unpack('>d',struct.pack('>Q',v))[0])
                return "%s: recomp=%s ref=%s"%(n,f(x),f(y))
            return "%s: recomp=%08x ref=%08x"%(n,x,y)
        if key(w).startswith(('op59','op63')):
            fr=inits[i][5]; ra=(w>>16)&31; rb=(w>>11)&31; rc=(w>>6)&31
            print("      in fa=%r fb=%r fc=%r"%tuple(struct.unpack('>d',struct.pack('>Q',fr[k]))[0] for k in (ra,rb,rc)))
        print("     ",[dd if isinstance(dd,str) else fmt(*dd) for dd in d[:3]])
