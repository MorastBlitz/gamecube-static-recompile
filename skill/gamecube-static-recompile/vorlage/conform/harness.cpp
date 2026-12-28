// Führt die vom Recompiler erzeugten Testfunktionen aus: tests.bin -> results.bin
#include "gcrecomp/runtime.h"
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>
using namespace gcrecomp;
namespace ta { void run_test(int i, PPCContext* ctx, Memory* mem); }
#pragma pack(push,1)
struct Rec { uint32_t r[32], cr, xer, lr, ctr; uint64_t f[32]; uint32_t fpscr; };
#pragma pack(pop)
int main(int argc, char** argv) {
    FILE* f = fopen("tests.bin", "rb"); if (!f) return 1;
    fseek(f, 0, SEEK_END); long n = ftell(f) / sizeof(Rec); fseek(f, 0, SEEK_SET);
    std::vector<Rec> in(n), out(n); fread(in.data(), sizeof(Rec), n, f); fclose(f);
    FILE* mf = fopen("mem.bin", "rb"); std::vector<uint8_t> mem0(4096); fread(mem0.data(), 1, 4096, mf); fclose(mf);
    g_mem.init(24 * 1024 * 1024);
    std::vector<uint8_t> memout(4096 * n);
    for (long i = 0; i < n; i++) {
        memcpy(g_mem.ram + 0x100000, mem0.data(), 4096);
        PPCContext c; c.reset();
        memcpy(c.r, in[i].r, sizeof c.r); c.cr = in[i].cr; c.xer = in[i].xer; c.lr = in[i].lr; c.ctr = in[i].ctr;
        for (int k = 0; k < 32; k++) { memcpy(&c.f[k], &in[i].f[k], 8); float s = (float)c.f[k]; c.ps[k][0] = s; c.ps[k][1] = 0; }
        ta::run_test((int)i, &c, &g_mem);
        memcpy(out[i].r, c.r, sizeof c.r); out[i].cr = c.cr; out[i].xer = c.xer; out[i].lr = c.lr; out[i].ctr = c.ctr;
        for (int k = 0; k < 32; k++) memcpy(&out[i].f[k], &c.f[k], 8); out[i].fpscr = c.fpscr;
        memcpy(&memout[4096 * i], g_mem.ram + 0x100000, 4096);
    }
    f = fopen("results.bin", "wb"); fwrite(out.data(), sizeof(Rec), n, f); fclose(f);
    f = fopen("memres.bin", "wb"); fwrite(memout.data(), 1, memout.size(), f); fclose(f);
    return 0;
}
