# Debug: fügt Aufruf-Tracing am Anfang der Funktionen im Adressbereich LO..HI ein (nach build.sh, vor dem Kompilieren)
import re,sys,glob
lo,hi=int(sys.argv[1],16),int(sys.argv[2],16)
n=0
for f in glob.glob("recompiled/recomp_*.cpp"):
    t=open(f).read(); o=t
    def sub(m):
        global n
        a=int(m.group(1),16)
        if lo<=a<hi:
            n+=1
            return m.group(0)+'\n    { static int c_=0; if (c_++<400000) fprintf(stderr,"[T] %08X r3=%08X r4=%08X r5=%08X [r3]=%08X lr=%08X\\n",0x'+m.group(1)+'u,ctx->r[3],ctx->r[4],ctx->r[5],(ctx->r[3]>=0x80000000u&&ctx->r[3]<0x81800000u)?MEM_READ32(ctx->r[3]):0u,ctx->lr); }'
        return m.group(0)
    t=re.sub(r"^void func_([0-9A-F]{8})\(PPCContext\* ctx, Memory\* mem\) \{",sub,t,flags=re.M)
    if t!=o: open(f,"w").write(t)
print("traced",n)
