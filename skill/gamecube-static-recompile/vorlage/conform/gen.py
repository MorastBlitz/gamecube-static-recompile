#!/usr/bin/env python3
"""Erzeugt Testinstruktionen, Mini-DOL und Referenzergebnisse (Unicorn)."""
import random,struct,sys
from unicorn import *
from unicorn.ppc_const import *
random.seed(int(sys.argv[2]) if len(sys.argv)>2 else 1)
N=int(sys.argv[1]) if len(sys.argv)>1 else 20000
EDGE=[0,1,2,3,0xFFFFFFFF,0xFFFFFFFE,0x7FFFFFFF,0x80000000,0x80000001,0x0000FFFF,0xFFFF0000,0x12345678,0xDEADBEEF,31,32,33,63,64]
def rv(): return random.choice(EDGE) if random.random()<0.5 else random.getrandbits(32)
def R(): return random.randrange(32)
def SIMM(): return random.choice([0,1,-1,0x7FFF,-0x8000,random.randrange(-0x8000,0x8000)])&0xFFFF
def D(op,rt,ra,imm): return (op<<26)|(rt<<21)|(ra<<16)|(imm&0xFFFF)
def X(op,rt,ra,rb,xo,rc=0): return (op<<26)|(rt<<21)|(ra<<16)|(rb<<11)|(xo<<1)|rc
def M(op,rs,ra,sh,mb,me,rc=0): return (op<<26)|(rs<<21)|(ra<<16)|(sh<<11)|(mb<<6)|(me<<1)|rc
tests=[]   # (word, kind)
XO_ARITH=[266,10,138,234,202,40,8,136,232,200,104,235,75,11,491,459]
XO_LOGIC=[28,60,444,412,316,476,124,284,24,536,792,26,954,922]
def gen():
    c=random.random()
    if c<0.12:
        op=random.choice([14,15,12,13,8,7]); return D(op,R(),R(),SIMM()),'alu'
    if c<0.20:
        op=random.choice([24,25,26,27,28,29]); return D(op,R(),R(),random.getrandbits(16)),'alu'
    if c<0.26:
        op=random.choice([11,10]); return (op<<26)|(random.randrange(8)<<23)|(R()<<16)|(SIMM() if op==11 else random.getrandbits(16)),'alu'
    if c<0.40:
        xo=random.choice(XO_ARITH); oe=random.choice([0,0x200]) if xo not in (75,11) else 0
        rb=0 if xo in (104,234,202,232,200) else R()
        w=(31<<26)|(R()<<21)|(R()<<16)|(rb<<11)|oe|(xo<<1)|random.randrange(2)
        return w,'alu'
    if c<0.55:
        xo=random.choice(XO_LOGIC); return X(31,R(),R(),0 if xo in (26,954,922) else R(),xo,random.randrange(2)),'alu'
    if c<0.58: return X(31,R(),R(),random.randrange(32),824,random.randrange(2)),'alu'
    if c<0.60: return (31<<26)|(random.randrange(8)<<23)|(R()<<16)|(R()<<11)|(random.choice([0,32])<<1),'alu'
    if c<0.70:
        op=random.choice([21,20,23]); return M(op,R(),R(),random.randrange(32),random.randrange(32),random.randrange(32),random.randrange(2)),'alu'
    if c<0.75:
        xo=random.choice([257,129,289,225,33,449,417,193]); return (19<<26)|(random.randrange(32)<<21)|(random.randrange(32)<<16)|(random.randrange(32)<<11)|(xo<<1),'alu'
    if c<0.77: return (19<<26)|(random.randrange(8)<<23)|(random.randrange(8)<<18),'alu'     # mcrf
    if c<0.80: return (31<<26)|(R()<<21)|(19<<1),'alu'                                           # mfcr
    if c<0.83: return (31<<26)|(R()<<21)|(random.getrandbits(8)<<12)|(144<<1),'alu'            # mtcrf
    if c<0.87:
        spr=random.choice([1,8,9]); enc=((spr&0x1f)<<5)|((spr>>5)&0x1f)
        return (31<<26)|(R()<<21)|(enc<<11)|(random.choice([339,467])<<1),'alu'
    # Speicher
    ra=random.randrange(1,32); rt=R()
    if c<0.88:
        if random.random()<0.5:
            rt=random.randrange(24,32); ra=random.randrange(1,rt); return D(46,rt,ra,random.randrange(-0x100,0x100)&~3),'mem%d'%ra
        rt=random.randrange(24,32); return D(47,rt,ra,random.randrange(-0x100,0x100)&~3),'mem%d'%ra
    if c<0.95:
        op=random.choice([32,33,34,35,36,37,38,39,40,41,42,43,44,45])
        if op in (33,35,41,43,37,39,45):
            rt=R()
            while rt==ra and op in(33,35,41,43): rt=R()
        return D(op,rt,ra,random.randrange(-0x300,0x300)),'mem%d'%ra
    xo=random.choice([23,87,279,343,151,215,407,534,790,662,918,55,119,311,375,247,439,183,63,119])
    xo=random.choice([23,87,279,343,151,215,407,534,790,662,918])
    if random.random()<0.3:   # ra=0 (nur Nicht-Update-Formen): EA = rb
        xo=random.choice([23,87,279,343,151,215,407,534,790,662,918,21,55,119,311,375])
        if xo in (55,119,311,375): xo=random.choice([23,87,279,343,151,215,407,534,790,662,918])
        rb=random.randrange(1,32); return X(31,rt,0,rb,xo),'memz%d'%rb
    rb=R()
    while rb==ra: rb=R()
    return X(31,rt,ra,rb,xo),'memx%d,%d'%(ra,rb)
import math
DEDGE=[0.0,-0.0,1.0,-1.0,0.5,-0.5,2.0,3.5,-7.9,1e10,-1e10,1e-10,5e-324,2.2250738585072014e-308,float('inf'),float('-inf'),float('nan'),2.0**52,2.0**31,-2.0**31,2.0**31-1,2.0**32,123456789.0,0.1,1.5,2.5,-2.5,100.0,16777217.0,3.4028236e38]
def dv():
    if random.random()<0.6: return random.choice(DEDGE)
    return struct.unpack('>d',struct.pack('>Q',random.getrandbits(64)))[0] if random.random()<0.3 else random.uniform(-1e6,1e6)
def d2i(d): return struct.unpack('>Q',struct.pack('>d',d))[0]
def FR(): return random.randrange(32)
def gen_fp():
    c=random.random()
    if c<0.40:
        op=random.choice([63,59]); xo=random.choice([21,20,18,25,29,28,31,30]) 
        frc=FR() if xo==25 else (FR() if xo in (29,28,31,30) else 0)
        frb=FR() if xo!=25 else 0
        w=(op<<26)|(FR()<<21)|(FR()<<16)|(frb<<11)|(frc<<6)|(xo<<1)|random.randrange(2)
        if xo in (21,20,18): w&=~(31<<6)
        return w,'fp'
    if c<0.50: return (63<<26)|(FR()<<21)|(FR()<<16)|(FR()<<11)|(FR()<<6)|(23<<1)|random.randrange(2),'fp'   # fsel
    if c<0.72:
        xo=random.choice([12,14,15,40,72,136,264]); return (63<<26)|(FR()<<21)|(FR()<<11)|(xo<<1)|random.randrange(2),'fp'
    if c<0.78: return (63<<26)|(random.randrange(8)<<23)|(FR()<<16)|(FR()<<11)|(random.choice([0,32])<<1),'fp'   # fcmpu/fcmpo
    ra=random.randrange(1,32)
    if c<0.92:
        op=random.choice([48,49,50,51,52,53,54,55]); return D(op,FR(),ra,random.randrange(-0x300,0x300)),'mem%d'%ra
    xo=random.choice([535,599,663,727,983]); rb=R()
    while rb==ra: rb=R()
    return X(31,FR(),ra,rb,xo),'memx%d,%d'%(ra,rb)
FPMODE=len(sys.argv)>3 and sys.argv[3]=='fp'
BRMODE=len(sys.argv)>3 and sys.argv[3]=='br'
STRIDE=32 if BRMODE else 8
def gen_br():
    bo=random.choice([0,2,4,6,8,10,12,14,16,18,20,24,26,28])|0   # inkl. ungültige Kombos ausgeschlossen unten
    bo=random.choice([0,2,4,8,10,12,16,18,20,1,3,5,9,11,13])&0x1F
    bi=random.randrange(32); lk=random.randrange(2)
    if random.random()<0.6:   # bc  Ziel = +12 (Wort 3)
        return (16<<26)|(bo<<21)|(bi<<16)|12|lk,'br'
    return (19<<26)|(bo<<21)|(bi<<16)|(16<<1)|lk,'br'     # bclr(l)
BASE=0x80100800
words=[];inits=[];kinds=[]
for i in range(N):
    w,k=(gen_br() if BRMODE else (gen_fp() if FPMODE else gen()))
    regs=[rv() for _ in range(32)]
    if BRMODE: regs[30]=0x1234
    cr=random.getrandbits(32); xer=random.getrandbits(32)&0xE0000000; lr=rv(); ctr=rv()
    if k.startswith('mem'):
        if k.startswith('memz'):
            rb=int(k[4:]); regs[rb]=BASE+random.randrange(0,0x200)
        elif k.startswith('memx'):
            ra,rb=map(int,k[4:].split(','))
            regs[ra]=BASE; 
            if rb!=ra: regs[rb]=random.randrange(-0x200,0x200)&0xFFFFFFFF
        else:
            regs[int(k[3:])]=BASE
    fregs=[d2i(dv()) for _ in range(32)]
    words.append(w);inits.append((regs,cr,xer,lr,ctr,fregs));kinds.append(k)
mem0=bytes(random.getrandbits(8) for _ in range(4096))
open('mem.bin','wb').write(mem0)
# tests.bin
with open('tests.bin','wb') as f:
    for regs,cr,xer,lr,ctr,fr in inits: f.write(struct.pack('<36I32QI',*regs,cr,xer,lr,ctr,*fr,0))
# DOL
if BRMODE: code=b''.join(struct.pack('>8I',w,0x3BC00001,0x4E800020,0x3BC00002,0x4E800020,0x60000000,0x60000000,0x60000000) for w in words)
else: code=b''.join(struct.pack('>II',w,0x4E800020) for w in words)
code+=bytes(128)
hdr=bytearray(0x100); struct.pack_into('>I',hdr,0,0x100); struct.pack_into('>I',hdr,0x48,0x80003100); struct.pack_into('>I',hdr,0x90,len(code)); struct.pack_into('>I',hdr,0xe0,0x80003100)
open('test.dol','wb').write(bytes(hdr)+code)
open('extra.txt','w').write("\n".join("%08X"%(0x80003100+STRIDE*i) for i in range(N))+"\n")
# Referenz via Unicorn
mu=Uc(UC_ARCH_PPC,UC_MODE_PPC32|UC_MODE_BIG_ENDIAN)
mu.mem_map(0x1000,0x1000); mu.mem_map(0x80100000,0x1000)
mu.reg_write(UC_PPC_REG_MSR, mu.reg_read(UC_PPC_REG_MSR)|0x2000)
FN=[UC_PPC_REG_FPR0+i for i in range(32)]
RN=[getattr(__import__('unicorn.ppc_const',fromlist=['x']),'UC_PPC_REG_%d'%i) for i in range(32)]
with open('ref.bin','wb') as f, open('refmem.bin','wb') as fm:
    for w,(regs,cr,xer,lr,ctr,fr) in zip(words,inits):
        mu.mem_write(0x80100000,mem0)
        if BRMODE: mu.mem_write(0x1000,struct.pack('>5I',w,0x3BC00001,0x4E800020,0x3BC00002,0x4E800020))
        else: mu.mem_write(0x1000,struct.pack('>I',w))
        for i in range(32): mu.reg_write(RN[i],regs[i]); mu.reg_write(FN[i],fr[i])
        mu.reg_write(UC_PPC_REG_CR,cr); mu.reg_write(UC_PPC_REG_XER,xer); mu.reg_write(UC_PPC_REG_LR,lr); mu.reg_write(UC_PPC_REG_CTR,ctr)
        try: mu.emu_start(0x1000,0x1004 if not BRMODE else 0x2000,count=1 if not BRMODE else 3)
        except UcError as e: pass
        out=[mu.reg_read(RN[i]) for i in range(32)]+[mu.reg_read(UC_PPC_REG_CR),mu.reg_read(UC_PPC_REG_XER),mu.reg_read(UC_PPC_REG_LR),mu.reg_read(UC_PPC_REG_CTR)]
        out+= [mu.reg_read(FN[i]) for i in range(32)]
        f.write(struct.pack('<36I32QI',*out,0)); fm.write(bytes(mu.mem_read(0x80100000,4096)))
import pickle; pickle.dump((words,inits,kinds),open('meta.pkl','wb'))
print("erzeugt",N)
