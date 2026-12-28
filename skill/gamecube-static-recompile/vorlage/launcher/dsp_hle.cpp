// DSP als Gerät: Mailboxen (0xCC005000..), DSP_CONTROL, Boot-ROM-Handshake, Interrupt 7.
// Der DSP-Mikrocode selbst wird nicht ausgeführt; wir beantworten das Protokoll.
#include <utility>
#include "gcrecomp/runtime.h"
#include <cstdio>
#include <cstring>
#include <deque>
#include <vector>

using namespace gcrecomp;

extern "C" void gcs_post_event(uint32_t kind);
extern "C" uint32_t gcgx_token();
extern "C" void gcgx_write(uint64_t val, uint32_t size);
extern "C" uint32_t gcgx_take_irqs();
extern "C" void gcax_run(uint32_t list, uint8_t* ram, size_t ram_len, const uint8_t* aram, size_t aram_len);
extern "C" void gcau_dma(uint32_t rate);
extern "C" void gcau_push(const uint8_t* p, size_t bytes);

bool di_r32(uint32_t, uint32_t*);
bool di_w32(uint32_t, uint32_t);
bool si_r32(uint32_t, uint32_t*);
bool si_w32(uint32_t, uint32_t);
bool exi_r32(uint32_t, uint32_t*);
bool exi_w32(uint32_t, uint32_t);

namespace {

enum : uint16_t {
    C_RESET = 1 << 0, C_INT = 1 << 1, C_HALT = 1 << 2,
    C_AIDINT = 1 << 3, C_AIDINTMASK = 1 << 4, C_ARINT = 1 << 5, C_ARINTMASK = 1 << 6,
    C_DSPINT = 1 << 7, C_DSPINTMASK = 1 << 8,
    W1C = C_AIDINT | C_ARINT | C_DSPINT,
};

std::vector<uint8_t> g_aram_mem(16u << 20);
bool g_cp_bp = false;                 // FIFO-Breakpoint erreicht (CP_SR Bit 4)
uint16_t g_regs[0x20] = {};          // Register 0xCC005000..0x3F (Rohspeicher für nicht modellierte)
int g_aram_dmas = 0;
uint16_t g_ctrl = C_RESET | C_HALT;  // Reset-Zustand
uint16_t g_c2d_hi = 0, g_c2d_lo = 0;
std::deque<uint32_t> g_d2c;          // Mails DSP -> CPU
bool g_booted = false;               // Ucode läuft (Boot-ROM-Phase vorbei)
int g_boot_mails = 0;
bool g_verbose = getenv("GC_DSP_LOG") != nullptr;

// ---- AI-DMA (Audio-Ausgabe): Der Taktgeber in gcsched/src/audio.rs löst pro Puffer Ereignis 9 aus ----
void ai_dma_update(uint32_t aicr, uint16_t lenreg) {
    bool on = (lenreg & 0x8000) && (lenreg & 0x7FFF) && !getenv("GC_NOAI");
    gcau_dma(on ? ((aicr & 0x40) ? 32000 : 48000) : 0);   // AICR Bit 6: DSP-Abtastrate (gesetzt = 32 kHz)
}

void push_mail(uint32_t m, bool irq = true) {
    g_d2c.push_back(m);
    if (g_verbose) fprintf(stderr, "[DSP] DSP->CPU %08X%s\n", m, irq ? " (irq)" : "");
    if (irq) { g_ctrl |= C_DSPINT; gcs_post_event(3); }
}

void on_cpu_mail(uint32_t m) {
    if (g_verbose) fprintf(stderr, "[DSP] CPU->DSP %08X\n", m);
    if (!g_booted) {
        // Boot-ROM: 10 Mails (0x80F3xxxx-Tags + Daten); danach startet das Ucode und meldet DSP_INIT.
        if (++g_boot_mails == 10) {
            g_booted = true;
            push_mail(0xDCD10000);
        }
        return;
    }
    // Ucode-Phase (AX): 0xBABExxxx kündigt eine Kommandoliste an, die nächste Mail ist deren Adresse.
    static bool next_is_list = false;
    if (next_is_list) {
        next_is_list = false;
        // GC_POKE="Adresse:Wert,..." (hex, 16 Bit): vor jeder Tonliste in den Speicher schreiben (Testhilfe, z. B. Tonmodus erzwingen)
        static const std::vector<std::pair<uint32_t, uint16_t>> pokes = [] {
            std::vector<std::pair<uint32_t, uint16_t>> v; const char* e = getenv("GC_POKE"); unsigned a, x; int n = 0;
            while (e && sscanf(e, "%x:%x%n", &a, &x, &n) == 2) { v.push_back({a, (uint16_t)x}); e += n; if (*e == ',') e++; }
            return v;
        }();
        for (auto& [a, x] : pokes) g_mem.write16(a, x);
        if (uint8_t* ram = g_mem.translate(0x80000000u)) gcax_run(m, ram, 24u << 20, g_aram_mem.data(), g_aram_mem.size());
        push_mail(0xDCD10002);          // DSP_YIELD
        return;
    }
    if ((m & 0xFFFF0000) == 0xBABE0000) { next_is_list = true; return; }
    if ((m & 0xFFFF0000) == 0xCDD10000) return;   // Resume/Reset/Continue: keine Antwort nötig
}

void on_reset_release() {
    g_d2c.clear(); g_booted = false; g_boot_mails = 0;
    push_mail(0x8071FEED, false);  // Boot-ROM-Bereitschaft (ohne Interrupt)
}

void aram_dma_run() {
    uint32_t mm = (((uint32_t)g_regs[0x20 / 2] & 0x03FF) << 16) | (g_regs[0x22 / 2] & 0xFFE0);
    uint32_t ar = ((uint32_t)g_regs[0x24 / 2] << 16) | (g_regs[0x26 / 2] & 0xFFE0);
    bool to_ram = g_regs[0x28 / 2] & 0x8000;
    uint32_t len = ((((uint32_t)g_regs[0x28 / 2] & 0x03FF) << 16) | g_regs[0x2A / 2]) & ~0x1Fu;
    uint8_t* host = g_mem.translate(0x80000000u + mm);
    if (getenv("GC_ARLOG")) fprintf(stderr, "[AR] %s mm=%08X ar=%08X len=%X\n", to_ram ? "A->R" : "R->A", 0x80000000u + mm, ar, len);
    if (host && (uint64_t)ar + len <= g_aram_mem.size()) {
        if (to_ram) memcpy(host, &g_aram_mem[ar], len); else memcpy(&g_aram_mem[ar], host, len);
    }
    if (g_verbose) fprintf(stderr, "[DSP] ARAM-DMA %s mm=%08X ar=%08X len=%u\n", to_ram ? "ARAM->RAM" : "RAM->ARAM", mm, ar, len);
    g_regs[0x28 / 2] = 0; g_regs[0x2A / 2] = 0;  // Zähler = 0: fertig
    g_ctrl |= C_ARINT;
    if (++g_aram_dmas == 2) push_mail(0x47420000, false);  // Init-Code des OS meldet sich nach der 2. DMA
}

bool dsp_r16(uint32_t a, uint16_t* out) {
    switch (a) {
    case 0xCC005000: *out = g_c2d_hi & 0x7FFF; return true;  // Bit 15 = 0: Mail wurde abgeholt
    case 0xCC005002: *out = g_c2d_lo; return true;
    case 0xCC005004: *out = g_d2c.empty() ? 0 : (uint16_t)((g_d2c.front() >> 16) | 0x8000); return true;
    case 0xCC005006: {
        *out = g_d2c.empty() ? 0 : (uint16_t)(g_d2c.front() & 0xFFFF);
        if (!g_d2c.empty()) {
            g_d2c.pop_front();  // Lesen der unteren Hälfte schließt die Mail ab
            if (!g_d2c.empty()) { g_ctrl |= C_DSPINT; gcs_post_event(3); }
        }
        return true;
    }
    case 0xCC00500A: *out = g_ctrl; return true;
    case 0xCC000000: *out = 0x000C | (g_cp_bp ? 0x10 : 0); return true;   // CP_SR: Idle-Bits + Breakpoint
    case 0xCC00100E: *out = (uint16_t)gcgx_token(); return true;   // PE_TOKEN
    }
    if (a >= 0xCC005010 && a < 0xCC005040 && !(a & 1)) { *out = g_regs[(a - 0xCC005000) / 2]; return true; }
    return false;
}

// PI-CPU-FIFO (0xCC00300C/10/14): GXBeginDisplayList leitet die Write-Gather-Pipe in den RAM um.
// Ist die PI-FIFO ungleich der CP-FIFO (nicht verlinkt), landen die Daten im Speicher statt beim Parser.
uint32_t g_pi_base = 0, g_pi_end = 0, g_pi_wptr = 0, g_cp_base_lo = 0, g_cp_base_hi = 0;
inline uint8_t* hwreg(uint32_t a) { return g_mem.hw_regs + (a - 0xCC000000u); }
inline void put_be32(uint32_t a, uint32_t v) { uint8_t* p = hwreg(a); p[0] = v >> 24; p[1] = v >> 16; p[2] = v >> 8; p[3] = v; }
inline bool dl_mode() {
    uint32_t cp = ((g_cp_base_hi << 16) | g_cp_base_lo) & 0x03FFFFFF;
    return g_pi_base != 0 && cp != 0 && (g_pi_base & 0x03FFFFFF) != cp;
}
void wg_write(uint32_t v, int size) {
    if (!dl_mode()) { gcgx_write(v, size); return; }
    uint32_t wp = g_pi_wptr & 0x03FFFFFF;
    uint8_t* host = g_mem.translate(0x80000000u + wp);
    if (host) for (int i = 0; i < size; i++) host[i] = (uint8_t)(v >> (8 * (size - 1 - i)));
    g_pi_wptr = (g_pi_wptr & 0xFC000000u) | ((wp + size) & 0x03FFFFFF);
    put_be32(0xCC003014, g_pi_wptr);
}
bool pi_w32(uint32_t a, uint32_t v) {
    switch (a) {
    case 0xCC00300C: g_pi_base = v; put_be32(a, v); return true;
    case 0xCC003010: g_pi_end = v; put_be32(a, v); return true;
    case 0xCC003014: g_pi_wptr = v; put_be32(a, v); return true;
    }
    return false;
}

// GX-FIFO (Write-Gather-Pipe @ 0xCC008000): Bytes an den Befehlsprozessor, danach Interrupts melden.
void fifo_irqs() {
    uint32_t irq = gcgx_take_irqs();
    if (irq) fprintf(stderr, "[GX] irq-Bits %u aus FIFO\n", irq);
    if (irq & 1) gcs_post_event(4);  // PE_FINISH
    if (irq & 2) gcs_post_event(5);  // PE_TOKEN
}
bool dsp_w8(uint32_t a, uint8_t v) {
    if (a >= 0xCC008000 && a < 0xCC008020) { wg_write(v, 1); fifo_irqs(); return true; }
    return false;
}

bool dsp_w16(uint32_t a, uint16_t v) {
    if (a == 0xCC000020) g_cp_base_lo = v; else if (a == 0xCC000022) g_cp_base_hi = v;
    if (a == 0xCC000002) {   // CP_CR: Breakpoint aktivieren/deaktivieren
        if (!(v & 2)) g_cp_bp = false;
        else if (v & 0x20) { g_cp_bp = true; gcs_post_event(7); }
        return false;        // Wert zusätzlich im Rohspeicher ablegen
    }
    if (a >= 0xCC008000 && a < 0xCC008020) { wg_write(v, 2); fifo_irqs(); return true; }
    switch (a) {
    case 0xCC005000: g_c2d_hi = v & 0x7FFF; return true;
    case 0xCC005002: g_c2d_lo = v; on_cpu_mail((((uint32_t)g_c2d_hi << 16) | v) | ((g_c2d_hi == 0x3ABE) ? 0x80000000u : 0)); return true;
    case 0xCC00500A: {
        uint16_t old = g_ctrl;
        uint16_t keep = old & ~(uint16_t)(W1C | C_INT);
        uint16_t status = old & W1C & ~(v & W1C);       // 1 schreiben löscht
        g_ctrl = (uint16_t)((v & ~(uint16_t)(W1C | C_INT)) | status);
        (void)keep;
        if (v & C_RESET) {                 // Reset auslösen; Bit löscht sich selbst
            g_ctrl &= ~C_RESET; g_aram_dmas = 0;
            on_reset_release();
        }
        if (g_d2c.empty()) g_ctrl &= ~C_DSPINT;
        return true;
    }
    }
    if (a >= 0xCC005010 && a < 0xCC005040 && !(a & 1)) {
        g_regs[(a - 0xCC005000) / 2] = v;
        if (a == 0xCC005036) ai_dma_update(g_mem.read32(0xCC006C00), v);
        if (a == 0xCC00502A) aram_dma_run();   // CNT niedrig geschrieben -> Start
        return true;
    }
    return false;
}

bool dsp_r32(uint32_t a, uint32_t* out) {
    if (di_r32(a, out) || si_r32(a, out) || exi_r32(a, out)) return true;
    if (a >= 0xCC005000 && a < 0xCC005040 && (a & 3) == 0) {
        uint16_t h = 0, l = 0;
        if (dsp_r16(a, &h) && dsp_r16(a + 2, &l)) { *out = ((uint32_t)h << 16) | l; return true; }
    }
    return false;
}
bool dsp_w32(uint32_t a, uint32_t v) {
    if (di_w32(a, v) || si_w32(a, v) || exi_w32(a, v)) return true;
    if (a == 0xCC000020) { g_cp_base_hi = v >> 16; g_cp_base_lo = v & 0xFFFF; }
    if (a >= 0xCC00300C && a <= 0xCC003014 && pi_w32(a, v)) return true;
    if (a >= 0xCC008000 && a < 0xCC008020) { wg_write(v, 4); fifo_irqs(); return true; }
    if (a >= 0xCC005000 && a < 0xCC005040 && (a & 3) == 0) {
        return dsp_w16(a, v >> 16) && dsp_w16(a + 2, (uint16_t)v);
    }
    return false;
}

}  // namespace

void dsp_install() {
    g_hw_hooks.r16 = dsp_r16; g_hw_hooks.w16 = dsp_w16; g_hw_hooks.w8 = dsp_w8;
    g_hw_hooks.r32 = dsp_r32; g_hw_hooks.w32 = dsp_w32;
}

// Liefert true, solange ein DSP-Interrupt zugestellt werden soll.
// AI-DMA-Periode abgelaufen (im Gast-Thread aufgerufen): Status setzen, liefert true wenn Interrupt zugestellt werden soll
bool dsp_ai_tick() {
    // Die DMA übernimmt jetzt die zuletzt gesetzte Pufferadresse; der Interrupt fordert den übernächsten Puffer an.
    uint32_t addr = (((uint32_t)g_regs[0x30 / 2] & 0x03FF) << 16) | (g_regs[0x32 / 2] & 0xFFE0);
    uint32_t bytes = (uint32_t)(g_regs[0x36 / 2] & 0x7FFF) * 32;
    if ((g_regs[0x36 / 2] & 0x8000) && addr + bytes <= (24u << 20)) gcau_push(g_mem.translate(0x80000000u + addr), bytes);
    g_ctrl |= C_AIDINT;
    return (g_ctrl & C_AIDINTMASK) != 0;
}
bool dsp_irq_pending() { return (g_ctrl & C_DSPINT) && !g_d2c.empty(); }

uint8_t* dsp_aram() { return g_aram_mem.data(); }
size_t dsp_aram_size() { return g_aram_mem.size(); }
