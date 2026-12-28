import struct
try: from capstone import *
except ImportError: Cs=None   # nur zum Disassemblieren nötig
class Dol:
    def __init__(s,path):
        d=open(path,'rb').read(); s.d=d
        off=struct.unpack(">18I",d[0:72]); adr=struct.unpack(">18I",d[0x48:0x90]); sz=struct.unpack(">18I",d[0x90:0xd8])
        s.secs=[(o,a,z,i<7) for i,(o,a,z) in enumerate(zip(off,adr,sz)) if z]
        s.entry=struct.unpack(">I",d[0xe0:0xe4])[0]
        if Cs: s.md=Cs(CS_ARCH_PPC,CS_MODE_32|CS_MODE_BIG_ENDIAN|CS_MODE_PS); s.md.detail=False
    def read(s,addr,n):
        for o,a,z,t in s.secs:
            if a<=addr<a+z: return s.d[o+addr-a:o+addr-a+n]
        return None
    def w(s,addr):
        b=s.read(addr,4); return struct.unpack(">I",b)[0] if b else None
    def text(s):
        return [(a,z) for o,a,z,t in s.secs if t]
    def dis(s,addr,n=40):
        b=s.read(addr,n*4); out=[]
        for i in s.md.disasm(b,addr):
            out.append("%08X  %-8s %s"%(i.address,i.mnemonic,i.op_str))
        return out
    def find(s,words,mask=None):
        # find sequences of 32-bit words (ints) in text; returns addresses
        res=[]
        pat=b''.join(struct.pack(">I",w) for w in words)
        for a,z in s.text():
            base=[o for o,aa,zz,t in s.secs if aa==a][0]
            blob=s.d[base:base+z]; i=blob.find(pat)
            while i>=0:
                if i%4==0: res.append(a+i)
                i=blob.find(pat,i+1)
        return res
if __name__=="__main__":
    import sys
    D=Dol("dol/main.dol")
    a=int(sys.argv[1],16); n=int(sys.argv[2]) if len(sys.argv)>2 else 40
    print("\n".join(D.dis(a,n)))
