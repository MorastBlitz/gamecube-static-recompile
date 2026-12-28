// HLE des OS-Thread-Umschaltens: SelectThread/OSSaveContext/OSLoadContext, Idle, VBlank-Ereignisse.
// Die Thread-Datenstrukturen (Run-Queues, Zustände) bleiben das Original-OS im Gast-RAM.
#include "gcrecomp/runtime.h"
#include "game.h"   // Adressen dieses Spiels (scripts/find_sdk.py)
#include <cstdio>
#include <unistd.h>
#include <cstring>
#include <string>
#include <functional>
#include <unordered_map>
#include <vector>

using namespace gcrecomp;

bool di_service();
extern "C" {
void gcs_init(uint32_t id);
uint32_t gcs_current();
void gcs_switch_to(uint32_t next, void (*cb)(uint32_t));
void gcs_handoff_exit(uint32_t next, void (*cb)(uint32_t));
uint32_t gcs_take_events();
uint64_t gcs_timebase();
uint32_t gcs_has_events();
void gcs_wait_event(uint64_t timeout_us);
void gcs_start_vblank(uint32_t hz);
void gcs_run_main(void (*f)());
void gcs_post_event(uint32_t kind);
void gcgx_set_ram(const uint8_t* ptr, size_t len);
void gcgx_print_stats();
void gcs_bind_irq_flag(volatile uint32_t* p);
}

void dsp_install();
uint8_t* dsp_aram();
size_t dsp_aram_size();
bool dsp_irq_pending();

void si_vblank();
bool dsp_ai_tick();

bool exi_tc_pending();
bool exi_int_pending();
namespace {

constexpr uint32_t CUR_THREAD  = 0x800000E4;
constexpr uint32_t CUR_CTX     = 0x800000D4;
constexpr uint32_t CUR_CTX_PHY = 0x800000C0;
constexpr uint32_t CTX_FLAG    = 0x800000D8;
constexpr uint32_t RUNQ        = game::RUNQ;
constexpr uint32_t IDLE_CTX    = game::RUNQ + 0x730;
constexpr uint32_t EXC_CTX     = 0xCC00FE00;  // Platzhalter-Kontext "im Interrupt"
constexpr uint32_t VI_QUEUE    = 0xCC00FF00;  // OSThreadQueue für VIWaitForRetrace (liegt in hw_regs)

// Versätze zu r13
constexpr int32_t O_RESCHED = game::RESCHED_OFF, O_BITS = game::RUNQ_BITS, O_HINT = game::RUNQ_HINT, O_CB = game::SWITCH_CB;

struct ThreadExit {};
struct ExcReturn {};

bool g_ie = false;
uint32_t g_retrace = 0;
bool g_in_pump = false;
uint32_t g_vm_r2 = 0;
int g_ar_pending = 0;

inline uint32_t clz32(uint32_t v) { return v ? __builtin_clz(v) : 32; }

void call_guest(PPCContext* c, uint32_t addr) { g_func_table.call(addr, c, &g_mem); }

// ---- Ereignisse -------------------------------------------------------------------------
// idle: kein Gast-Thread ist lauffähig (alle schlafen)
void pump_events(PPCContext* ctx, bool idle = false) {
    static uint32_t gx_deferred = 0;
    if (g_in_pump) return;
    uint32_t ev = gcs_take_events();
    if (!ev && !(idle && (gx_deferred & (1u << 4)))) return;
    g_in_pump = true;
    PPCContext c = *ctx;
    c.r[1] = (c.r[1] - 0x400u) & ~7u;   // Schutz vor Daten unterhalb von r1 (Red Zone) der unterbrochenen Funktion
    uint32_t saved_ctx = g_mem.read32(CUR_CTX);
    g_mem.write32(CUR_CTX, EXC_CTX);  // Reschedule im Handler unterdrücken
    if (ev & (1u << 2)) {             // ARAM-DMA fertig -> Callback (ARRegisterDMACallback)
        while (g_ar_pending > 0) {
            g_ar_pending--;
            uint32_t cb = g_mem.read32(game::R13 + game::AR_CALLBACK);
            if (cb) { PPCContext cc = c; try { call_guest(&cc, cb); } catch (ExcReturn&) {} }
        }
    }
    if (ev & (1u << 3)) {             // DSP-Mail -> Interrupt 7 (DSP_DSP)
        for (int guard = 0; dsp_irq_pending() && guard < 16; guard++) {
            uint32_t table = g_mem.read32(game::R13 + game::IRQ_TABLE);
            uint32_t h = table ? g_mem.read32(table + 7 * 4) : 0;
            if (!h) break;
            PPCContext cc = c; cc.r[3] = 7; cc.r[4] = EXC_CTX;
            try { call_guest(&cc, h); } catch (ExcReturn&) {}
        }
    }
    // Grafik: PE_FINISH (19) und PE_TOKEN (18) werden bis zum nächsten VBlank verzögert: Das Spiel setzt sein
    // 'fertig'-Flag erst NACH dem Schreiben des Befehls zurück und würde einen sofortigen Interrupt verpassen.
    // Im Leerlauf gibt es diese Lücke nicht: Wer in GXDrawDone schläft, bekommt PE_FINISH sofort (sonst kostet jedes
    // GXDrawDone bis zu 16,7 ms; beim Seitenwechsel im Spielmenü sind das 20 bis 50 Stück hintereinander).
    gx_deferred |= ev & ((1u << 4) | (1u << 5) | (1u << 7));
    ev &= ~((1u << 4) | (1u << 5) | (1u << 7));
    if (ev & (1u << 1)) { ev |= gx_deferred; gx_deferred = 0; }
    else if (idle) { ev |= gx_deferred & (1u << 4); gx_deferred &= ~(1u << 4); }
    for (int k = 4; k <= 7; k++) {
        if (k == 6 || !(ev & (1u << k))) continue;
        uint32_t irq = (k == 4) ? 19 : (k == 5) ? 18 : 17;
        { static int gn = 0; if (gn++ < 30) fprintf(stderr, "[GX-IRQ] %u zugestellt\n", irq); }
        uint32_t table = g_mem.read32(game::R13 + game::IRQ_TABLE);
        uint32_t h = table ? g_mem.read32(table + irq * 4) : 0;
        if (!h) { fprintf(stderr, "[GX] Interrupt %u ohne Handler\n", irq); continue; }
        PPCContext cc = c; cc.r[3] = irq; cc.r[4] = EXC_CTX;
        try { call_guest(&cc, h); } catch (ExcReturn&) {}
    }
    if ((ev & (1u << 6)) && di_service()) {             // DVD (DI) -> Interrupt 21
        { static int dn = 0; if (dn++ < 60) fprintf(stderr, "[DI-IRQ] zugestellt (ie=%d)\n", (int)g_ie); }
        uint32_t table = g_mem.read32(game::R13 + game::IRQ_TABLE);
        uint32_t h = table ? g_mem.read32(table + 21 * 4) : 0;
        if (h) { PPCContext cc = c; cc.r[3] = 21; cc.r[4] = EXC_CTX; try { call_guest(&cc, h); } catch (ExcReturn&) {} }
        else fprintf(stderr, "[DI] Interrupt ohne Handler\n");
    }
    if (ev & (1u << 9)) {             // AI-DMA-Puffer fertig -> Interrupt 5 (DSP_AI)
        if (dsp_ai_tick()) {
            uint32_t table = g_mem.read32(game::R13 + game::IRQ_TABLE);
            uint32_t h = table ? g_mem.read32(table + 5 * 4) : 0;
            if (h) { PPCContext cc = c; cc.r[3] = 5; cc.r[4] = EXC_CTX; try { call_guest(&cc, h); } catch (ExcReturn&) {} }
        }
    }
    if (ev & (1u << 11)) {            // EXI0 Geräte-Interrupt (Memory Card) -> Interrupt 9
        uint32_t table = g_mem.read32(game::R13 + game::IRQ_TABLE);
        uint32_t h = table ? g_mem.read32(table + 9 * 4) : 0;
        if (h && exi_int_pending()) { PPCContext cc = c; cc.r[3] = 9; cc.r[4] = EXC_CTX; try { call_guest(&cc, h); } catch (ExcReturn&) {} }
    }
    if (ev & (1u << 10)) {            // EXI0 Transfer fertig -> Interrupt 10
        uint32_t table = g_mem.read32(game::R13 + game::IRQ_TABLE);
        uint32_t h = table ? g_mem.read32(table + 10 * 4) : 0;
        if (h && exi_tc_pending()) { PPCContext cc = c; cc.r[3] = 10; cc.r[4] = EXC_CTX; try { call_guest(&cc, h); } catch (ExcReturn&) {} }
    }
    if (ev & (1u << 8)) {             // SI -> Interrupt 20 (PI_SI)
        uint32_t table = g_mem.read32(game::R13 + game::IRQ_TABLE);
        uint32_t h = table ? g_mem.read32(table + 20 * 4) : 0;
        if (h) { PPCContext cc = c; cc.r[3] = 20; cc.r[4] = EXC_CTX; try { call_guest(&cc, h); } catch (ExcReturn&) {} }
    }
    if (ev & (1u << 1)) {             // VBlank
        si_vblank();
        g_retrace++;
        if (g_retrace % 120 == 0) gcgx_print_stats();
        // Retrace-Callbacks des Spiels (VISetPre/PostRetraceCallback): Zähler und Zeiger liegen im SDA-Bereich der VI-Lib
        const uint32_t r13 = game::R13;
        g_mem.write32(r13 + game::RETRACE_COUNT, g_retrace);
        for (int32_t off : {game::VI_PRE_CB, game::VI_POST_CB}) {
            uint32_t cb = g_mem.read32(r13 + off);
            if (cb) { PPCContext cc = c; cc.r[3] = g_retrace; try { call_guest(&cc, cb); } catch (ExcReturn&) {} }
        }
        try { c.r[3] = VI_QUEUE; call_guest(&c, game::FN_OSWakeupThread); } catch (ExcReturn&) {}
    }
    // Zeitgeber (OSSetAlarm): auf der Konsole der Decrementer-Interrupt. Geprüft wird bei jedem Ereignis, also spätestens beim nächsten VBlank.
    for (int guard = 0; guard < 8; guard++) {
        uint32_t al = g_mem.read32(game::R13 + game::ALARM_QUEUE);   // Kopf der nach Zeit sortierten Liste
        if (!al || (int64_t)((uint64_t)g_mem.read32(al + 8) << 32 | g_mem.read32(al + 12)) > (int64_t)gcs_timebase()) break;
        PPCContext cc = c; cc.r[3] = 8; cc.r[4] = EXC_CTX;
        try { call_guest(&cc, game::FN_DecrementerExceptionHandler); } catch (ExcReturn&) {}
    }
    g_mem.write32(CUR_CTX, saved_ctx);
    g_in_pump = false;
    // wie der Exception-Ausgang: ggf. umschalten
    PPCContext c2 = *ctx;
    call_guest(&c2, game::FN_OSReschedule);
}

// ---- Software-MMU: Seitenfehler (DSI) -> VM-Handler des Spiels (game::FN_VMFaultHandler, Argument = Fehleradresse) ----
bool g_in_dsi = false;
bool dsi_fault(uint32_t addr) {
    if (!game::FN_VMFaultHandler || g_in_dsi || addr < 0x7E000000u || addr >= 0x7F000000u) return false;  // nur der VM-Bereich des Spiels
    g_in_dsi = true;
    PPCContext c; c.reset();
    c.r[1] = 0x817FF000u;       // eigener Stapel oberhalb von FST/Arena
    c.r[2] = g_vm_r2; c.r[13] = game::R13;
    c.r[3] = addr;
    c.lr = 0;
    static int n = 0; if (n++ < 20) fprintf(stderr, "[VM] Seitenfehler @%08X\n", addr);
    bool ie_saved = g_ie; g_ie = false;   // Exception-Eintritt sperrt Interrupts, rfi stellt MSR wieder her
    try { call_guest(&c, game::FN_VMFaultHandler); } catch (ExcReturn&) {}
    g_ie = ie_saved;
    g_in_dsi = false;
    return true;
}

// ---- Gast-Thread-Einstieg (Host-Thread) -------------------------------------------------
void guest_thread_entry(uint32_t thr) {
    PPCContext c; c.reset();
    for (int i = 0; i < 32; i++) c.r[i] = g_mem.read32(thr + 4 * i);
    c.cr = g_mem.read32(thr + 0x80);
    c.lr = g_mem.read32(thr + 0x84);
    c.ctr = g_mem.read32(thr + 0x88);
    c.xer = g_mem.read32(thr + 0x8C);
    for (int i = 0; i < 32; i++) c.f[i] = g_mem.readf64(thr + 0x90 + 8 * i);
    for (int i = 0; i < 8; i++) c.gqr[i] = g_mem.read32(thr + 0x1A4 + 4 * i);
    uint32_t entry = g_mem.read32(thr + 0x198);
    g_vm_r2 = c.r[2];
    fprintf(stderr, "[SCHED] neuer Thread %08X entry=%08X r1=%08X r3=%08X r13=%08X lr=%08X\n", thr, entry, c.r[1], c.r[3], c.r[13], c.lr);
    uint32_t exit_fn = c.lr;
    try {
        call_guest(&c, entry);
        c.lr = 0;
        call_guest(&c, exit_fn);  // OSExitThread(retval in r3)
    } catch (ThreadExit&) {
    }
}

// ---- SelectThread -----------------------------------------------------------------------
void hle_SelectThread(PPCContext* ctx, Memory* mem) {
    g_vm_r2 = ctx->r[2];
    const uint32_t r13 = ctx->r[13];
    auto G  = [&](int32_t o) { return mem->read32(r13 + o); };
    auto W  = [&](int32_t o, uint32_t v) { mem->write32(r13 + o, v); };
    const uint32_t yield = ctx->r[3];
    ctx->r[3] = 0;

    if ((int32_t)G(O_RESCHED) > 0) return;
    uint32_t cur = mem->read32(CUR_THREAD);
    if (mem->read32(CUR_CTX) != cur) return;  // im Interrupt/Idle: nicht umschalten

    if (cur) {
        if (!gcs_current()) gcs_init(cur);  // Haupt-Host-Thread adoptieren
        if (mem->read16(cur + 0x2C8) == 2) {  // RUNNING
            int32_t pri = (int32_t)mem->read32(cur + 0x2D0);
            if (!yield && pri <= (int32_t)clz32(G(O_BITS))) return;
            mem->write16(cur + 0x2C8, 1);  // READY
            uint32_t q = RUNQ + pri * 8;
            mem->write32(cur + 0x2DC, q);
            uint32_t tail = mem->read32(q + 4);
            if (!tail) mem->write32(q, cur); else mem->write32(tail + 0x2E0, cur);
            mem->write32(cur + 0x2E4, tail);
            mem->write32(cur + 0x2E0, 0);
            mem->write32(q + 4, cur);
            W(O_BITS, G(O_BITS) | (1u << (31 - pri)));
            W(O_HINT, 1);
        }
    }

    if (G(O_BITS) == 0) {  // Idle
        uint32_t cb = G(O_CB);
        if (cb) { PPCContext c = *ctx; c.r[3] = mem->read32(CUR_THREAD); c.r[4] = 0; call_guest(&c, cb); }
        { static bool dumped = false; if (!dumped) { dumped = true;
            uint32_t tb = mem->read32(r13 + game::IRQ_TABLE);
            for (int i = 0; i < 32; i++) { uint32_t h = tb ? mem->read32(tb + i * 4) : 0; if (h) fprintf(stderr, "[IRQ-TABLE] %2d -> %08X\n", i, h); } } }
        mem->write32(CUR_THREAD, 0);
        mem->write32(CUR_CTX, IDLE_CTX);
        mem->write32(CUR_CTX_PHY, IDLE_CTX & 0x3FFFFFFF);
        g_ie = true;
        while (G(O_BITS) == 0) {
            pump_events(ctx, true);
            if (G(O_BITS) != 0) break;
            gcs_wait_event(2000);
        }
        mem->write32(CUR_CTX, 0);
        mem->write32(CUR_CTX_PHY, 0);
    }

    W(O_HINT, 0);
    uint32_t bits = G(O_BITS);
    uint32_t idx = clz32(bits);
    uint32_t q = RUNQ + idx * 8;
    uint32_t next = mem->read32(q);
    uint32_t nn = mem->read32(next + 0x2E0);
    if (!nn) mem->write32(q + 4, 0); else mem->write32(nn + 0x2E4, 0);
    mem->write32(q, nn);
    if (!mem->read32(q)) W(O_BITS, bits & ~(1u << (31 - idx)));
    mem->write32(next + 0x2DC, 0);
    mem->write16(next + 0x2C8, 2);  // RUNNING

    fprintf(stderr, "[SCHED] %08X -> %08X (yield=%u)\n", cur, next, yield);
    uint32_t cb = G(O_CB);
    uint32_t prev = mem->read32(CUR_THREAD);
    if (cb) { PPCContext c = *ctx; c.r[3] = prev; c.r[4] = next; call_guest(&c, cb); }
    mem->write32(CUR_THREAD, next);
    mem->write32(CUR_CTX, next);
    mem->write32(CUR_CTX_PHY, next & 0x3FFFFFFF);

    // Umschalten (= OSLoadContext(next)); Rückkehr bedeutet "wieder drangekommen".
    const bool dying = cur && mem->read16(cur + 0x2C8) == 8;  // MORIBUND
    if (!cur) {  // aus Idle: Host-Identität des aufrufenden Threads unbekannt -> bleibt TLS-Id
    }
    // Interrupt-Zustand gehört zum Thread-Kontext (MSR[EE]): beim Umschalten sichern/wiederherstellen
    if (next != cur) {
        static std::unordered_map<uint32_t, bool> ie_of;
        if (cur) ie_of[cur] = g_ie;
        auto it = ie_of.find(next);
        g_ie = (it == ie_of.end()) ? true : it->second;
    }
    if (dying && next != cur) { gcs_handoff_exit(next, guest_thread_entry); throw ThreadExit{}; }
    if (next != cur && gcs_current() != next) gcs_switch_to(next, guest_thread_entry);
    ctx->r[3] = 0;
}

void hle_OSSaveContext(PPCContext* ctx, Memory*) { ctx->r[3] = 0; }
void hle_OSLoadContext(PPCContext*, Memory*) { throw ExcReturn{}; }

// ---- Interrupts -------------------------------------------------------------------------
void hle_OSDisableInterrupts(PPCContext* ctx, Memory*) { ctx->r[3] = g_ie; g_ie = false; }
void hle_OSEnableInterrupts(PPCContext* ctx, Memory*) {
    ctx->r[3] = g_ie; g_ie = true;
    if (gcs_has_events()) pump_events(ctx);
}
void hle_OSRestoreInterrupts(PPCContext* ctx, Memory*) {
    bool prev = g_ie; g_ie = ctx->r[3] != 0;
    ctx->r[3] = prev;
    if (g_ie && gcs_has_events()) { uint32_t keep = ctx->r[3]; pump_events(ctx); ctx->r[3] = keep; }
}

// ---- OSReport (printf mit GameCube-ABI) -------------------------------------------------
std::string guest_cstr(Memory* mem, uint32_t a, size_t max = 1024) {
    std::string s;
    for (size_t i = 0; a && i < max; i++) { char c = (char)mem->read8(a + i); if (!c) break; s += c; }
    return s;
}
std::string guest_format_args(Memory* mem, const std::string& fmt, std::function<uint32_t()> next_int, std::function<double()> next_dbl);
std::string guest_format(PPCContext* ctx, Memory* mem, uint32_t fmt_reg) {
    std::string fmt = guest_cstr(mem, ctx->r[fmt_reg]);
    int gi = fmt_reg + 1, fi = 1;
    uint32_t stack = ctx->r[1] + 8;
    auto next_int = [&]() -> uint32_t { if (gi <= 10) return ctx->r[gi++]; uint32_t v = mem->read32(stack); stack += 4; return v; };
    auto next_dbl = [&]() -> double { if (fi <= 8) return ctx->f[fi++]; double v = mem->readf64(stack); stack += 8; return v; };
    return guest_format_args(mem, fmt, next_int, next_dbl);
}
// va_list (GameCube/EABI): { u8 gpr; u8 fpr; u16 pad; void* overflow; void* reg_save; }
std::string guest_vformat(Memory* mem, uint32_t fmt_addr, uint32_t va) {
    std::string fmt = guest_cstr(mem, fmt_addr);
    auto next_int = [=]() -> uint32_t {
        uint32_t gpr = mem->read8(va);
        if (gpr < 8) { mem->write8(va, gpr + 1); return mem->read32(mem->read32(va + 8) + gpr * 4); }
        uint32_t ov = mem->read32(va + 4); mem->write32(va + 4, ov + 4); return mem->read32(ov);
    };
    auto next_dbl = [=]() -> double {
        uint32_t fpr = mem->read8(va + 1);
        if (fpr < 8) { mem->write8(va + 1, fpr + 1); return mem->readf64(mem->read32(va + 8) + 32 + fpr * 8); }
        uint32_t ov = (mem->read32(va + 4) + 7) & ~7u; mem->write32(va + 4, ov + 8); return mem->readf64(ov);
    };
    return guest_format_args(mem, fmt, next_int, next_dbl);
}
std::string guest_format_args(Memory* mem, const std::string& fmt, std::function<uint32_t()> next_int, std::function<double()> next_dbl) {
    std::string out;
    for (size_t i = 0; i < fmt.size(); i++) {
        if (fmt[i] != '%') { out += fmt[i]; continue; }
        size_t j = i + 1; std::string spec = "%";
        while (j < fmt.size() && strchr("-+ #0123456789.*", fmt[j])) {
            if (fmt[j] == '*') spec += std::to_string((int)next_int()); else spec += fmt[j];
            j++;
        }
        bool lng = false, ll = false;
        while (j < fmt.size() && (fmt[j] == 'l' || fmt[j] == 'h' || fmt[j] == 'z')) { if (fmt[j] == 'l') { if (lng) ll = true; lng = true; } j++; }
        if (j >= fmt.size()) break;
        char c = fmt[j]; char buf[512];
        switch (c) {
        case '%': out += '%'; break;
        case 'd': case 'i': if (ll) { next_int(); } snprintf(buf, sizeof buf, (spec + "d").c_str(), (int)next_int()); out += buf; break;
        case 'u': case 'x': case 'X': case 'o': case 'c': snprintf(buf, sizeof buf, (spec + c).c_str(), next_int()); out += buf; break;
        case 'p': snprintf(buf, sizeof buf, "0x%08X", next_int()); out += buf; break;
        case 's': { std::string s = guest_cstr(mem, next_int()); snprintf(buf, sizeof buf, (spec + "s").c_str(), s.c_str()); out += buf; break; }
        case 'f': case 'g': case 'e': case 'G': case 'E': snprintf(buf, sizeof buf, (spec + c).c_str(), next_dbl()); out += buf; break;
        default: out += spec; out += c; break;
        }
        i = j;
    }
    return out;
}
void hle_vprintf(PPCContext* ctx, Memory* mem) {
    std::string s = guest_vformat(mem, ctx->r[3], ctx->r[4]);
    fprintf(stderr, "[game] %s", s.c_str());
    ctx->r[3] = (uint32_t)s.size();
}
void hle_OSReport(PPCContext* ctx, Memory* mem) { fprintf(stderr, "[OSReport] %s", guest_format(ctx, mem, 3).c_str()); }

// ---- VI ---------------------------------------------------------------------------------
void hle_VIWaitForRetrace(PPCContext* ctx, Memory* mem) {
    uint32_t start = g_retrace;
    do { ctx->r[3] = VI_QUEUE; call_guest(ctx, game::FN_OSSleepThread); } while (g_retrace == start);
}
void hle_VIGetRetraceCount(PPCContext* ctx, Memory*) { ctx->r[3] = g_retrace; }

// ---- ARAM (Audio-RAM) -------------------------------------------------------------------
void hle_ARInit(PPCContext* ctx, Memory* mem) {
    const uint32_t r13 = ctx->r[13];
    mem->write32(r13 + game::AR_BLOCKS, ctx->r[4]);
    mem->write32(r13 + game::AR_COUNT, ctx->r[3]);
    mem->write32(r13 + game::AR_STACK, 0x4000);
    mem->write32(r13 + game::AR_SIZE, (uint32_t)dsp_aram_size());  // ARGetSize
    mem->write32(r13 + game::AR_CALLBACK, 0);                         // DMA-Callback
    mem->write32(r13 + game::AR_INITED, 1);                         // initialisiert
    ctx->r[3] = 0x4000;
}
// ARStartDMA(type, mainmem, aram, length); type 0 = RAM->ARAM, 1 = ARAM->RAM
void hle_ARStartDMA(PPCContext* ctx, Memory* mem) {
    uint32_t type = ctx->r[3], mm = ctx->r[4], ar = ctx->r[5], len = ctx->r[6];
    uint8_t* host = mem->translate(mm);
    if (getenv("GC_ARLOG")) fprintf(stderr, "[AR] type=%u mm=%08X ar=%08X len=%X lr=%08X\n", type, mm, ar, len, ctx->lr);
    if (host && (uint64_t)ar + len <= dsp_aram_size()) {
        if (type == 0) memcpy(dsp_aram() + ar, host, len); else memcpy(host, dsp_aram() + ar, len);
    } else {
        fprintf(stderr, "[ARAM] ungültige DMA type=%u mm=%08X ar=%08X len=%u\n", type, mm, ar, len);
    }
    g_ar_pending++;
    gcs_post_event(2);
}

const std::unordered_map<std::string, RecompiledFunc> kTable = {
    {"ARInit", hle_ARInit},
    {"ARStartDMA", hle_ARStartDMA},
    {"__SelectThread", hle_SelectThread},
    {"OSReport", hle_OSReport},
    {"vprintf", hle_vprintf},
    {"OSSaveContext", hle_OSSaveContext},
    {"OSLoadContext", hle_OSLoadContext},
    {"OSDisableInterrupts", hle_OSDisableInterrupts},
    {"OSEnableInterrupts", hle_OSEnableInterrupts},
    {"OSRestoreInterrupts", hle_OSRestoreInterrupts},
    {"VIWaitForRetrace", hle_VIWaitForRetrace},
    {"VIGetRetraceCount", hle_VIGetRetraceCount},
};

}  // namespace

// Registry: eigene HLE-Funktionen haben Vorrang vor denen der gcrecomp-Laufzeit.
RecompiledFunc gc_lookup_hle(const char* name) {
    auto it = kTable.find(name);
    if (it != kTable.end()) return it->second;
    RecompiledFunc f = lookup_os_func(name);
    if (!f) { fprintf(stderr, "[HLE] unbekannt: %s\n", name); }
    return f;
}

void irq_poll_cb(PPCContext* ctx, Memory*) {
    if (!g_ie || g_in_pump) {
        static uint64_t n = 0; if ((++n & 0x3FFFFF) == 0) fprintf(stderr, "[IRQ] Aufruf mit g_ie=%d g_in_pump=%d (lr=%08X)\n", (int)g_ie, (int)g_in_pump, ctx->lr);
        return;
    }
    g_irq_flag = 0;
    pump_events(ctx);
}

void os_sched_start() {
    gcgx_set_ram(g_mem.ram, g_mem.ram_size);
    dsp_install();
    g_irq_poll_cb = irq_poll_cb;
    g_dsi_cb = dsi_fault;
    gcs_bind_irq_flag(&g_irq_flag);
    gcs_start_vblank(60);  // Spiel konfiguriert NTSC-Timing (VIConfigure tv=0) auch auf PAL-Disc
}
void os_sched_run_main(void (*f)()) { gcs_run_main(f); }
