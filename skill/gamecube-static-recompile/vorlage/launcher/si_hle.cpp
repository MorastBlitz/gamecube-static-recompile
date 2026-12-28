// Serial Interface (SI) als Gerät: Controller an Port 0 (Tastatur über das Fenster), Ports 1-3 leer.
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <gcrecomp/runtime.h>

using namespace gcrecomp;
extern "C" void gcs_post_event(uint32_t kind);
extern "C" uint64_t gcpad_state();

namespace {
constexpr uint32_t C_TCINT = 1u << 31, C_TCMASK = 1u << 30, C_COMERR = 1u << 29, C_RDINT = 1u << 28, C_RDMASK = 1u << 27;

uint32_t g_out[4], g_inh[4], g_inl[4], g_poll, g_comcsr, g_sisr, g_exilk;
uint8_t g_io[128];

bool irq_asserted() { return ((g_comcsr & C_TCINT) && (g_comcsr & C_TCMASK)) || ((g_comcsr & C_RDINT) && (g_comcsr & C_RDMASK)); }
void update_irq() { if (irq_asserted()) gcs_post_event(8); }

// Antwort eines Controllers auf Kommando `cmd`; liefert Länge (0 = keine Antwort)
int respond(int chan, const uint8_t* in, uint8_t* out) {
    if (chan != 0) return 0;
    uint64_t st = gcpad_state();
    uint16_t btn = st & 0xFFFF;
    uint8_t sx = st >> 16, sy = st >> 24, cx = st >> 32, cy = st >> 40, l = st >> 48, r = st >> 56;
    switch (in[0]) {
    case 0x00: case 0xFF: out[0] = 0x09; out[1] = 0x00; out[2] = 0x00; return 3;
    case 0x40: out[0] = btn >> 8; out[1] = (btn & 0xFF) | 0x80; out[2] = sx; out[3] = sy; out[4] = cx; out[5] = cy; out[6] = l; out[7] = r; return 8;
    case 0x41: case 0x42:
        out[0] = 0; out[1] = 0x80; out[2] = 128; out[3] = 128; out[4] = 128; out[5] = 128; out[6] = 0; out[7] = 0; out[8] = 0; out[9] = 0; return 10;
    default: return 0;
    }
}
}  // namespace

bool si_r32(uint32_t a, uint32_t* out) {
    if (a < 0xCC006400 || a >= 0xCC006500) return false;
    uint32_t o = a - 0xCC006400;
    if (o < 0x30) {
        int ch = o / 12, f = (o % 12) / 4;
        if (f == 0) *out = g_out[ch];
        else if (f == 1) { *out = g_inh[ch]; }
        else { *out = g_inl[ch]; g_sisr &= ~(0x20u << (8 * (3 - ch))); }   // Lesen von INBUFL quittiert RDST
        return true;
    }
    switch (o) {
    case 0x30: *out = g_poll; return true;
    case 0x34: *out = g_comcsr; return true;
    case 0x38: *out = g_sisr; return true;
    case 0x3C: *out = g_exilk; return true;
    }
    if (o >= 0x80) { uint32_t i = o - 0x80; *out = (g_io[i] << 24) | (g_io[i + 1] << 16) | (g_io[i + 2] << 8) | g_io[i + 3]; return true; }
    return false;
}

bool si_w32(uint32_t a, uint32_t v) {
    if (a < 0xCC006400 || a >= 0xCC006500) return false;
    uint32_t o = a - 0xCC006400;
    if (o < 0x30) {
        int ch = o / 12, f = (o % 12) / 4;
        if (f == 0) g_out[ch] = v; else if (f == 1) g_inh[ch] = v; else g_inl[ch] = v;
        return true;
    }
    switch (o) {
    case 0x30: g_poll = v; return true;
    case 0x34: {
        uint32_t keep = g_comcsr & (C_TCINT | C_RDINT | C_COMERR);
        keep &= ~(v & (C_TCINT | C_RDINT));              // Write-1-to-clear
        g_comcsr = (v & ~(C_TCINT | C_RDINT | C_COMERR | 1u)) | keep;
        if (v & 1) {                                     // Transfer starten
            int ch = (v >> 1) & 3;
            uint32_t outlen = (v >> 16) & 0x7F, inlen = (v >> 8) & 0x7F;
            if (!outlen) outlen = 128; if (!inlen) inlen = 128;
            (void)outlen;
            uint8_t resp[128] = {};
            int n = respond(ch, g_io, resp);
            if (n > 0) { memcpy(g_io, resp, n < (int)inlen ? n : inlen); g_comcsr &= ~C_COMERR; }
            else { g_comcsr |= C_COMERR; g_sisr |= 0x08u << (8 * (3 - ch)); }   // NOREP
            g_comcsr |= C_TCINT;
            update_irq();
        } else if (irq_asserted()) update_irq();
        return true;
    }
    case 0x38: g_sisr &= ~(v & 0x0F0F0F0F); if (v & 0x80000000u) { for (int c = 0; c < 4; c++) { g_inh[c] = g_inh[c]; } } return true;
    case 0x3C: g_exilk = v; return true;
    }
    if (o >= 0x80) { uint32_t i = o - 0x80; g_io[i] = v >> 24; g_io[i + 1] = v >> 16; g_io[i + 2] = v >> 8; g_io[i + 3] = v; return true; }
    return false;
}

// Pro VBlank: aktiviertes Polling -> Antwort in INBUF, RDST setzen, ggf. Interrupt
void si_vblank() {
    static int n = 0; if (n++ % 300 == 0) fprintf(stderr, "[SI] poll=%08X comcsr=%08X sisr=%08X out0=%08X\n", g_poll, g_comcsr, g_sisr, g_out[0]);
    for (int ch = 0; ch < 4; ch++) {
        if (!(g_poll & (0x80u >> ch))) continue;            // EN0 = Bit 7 ... EN3 = Bit 4
        uint8_t cmd[3] = { (uint8_t)(g_out[ch] >> 16), (uint8_t)(g_out[ch] >> 8), (uint8_t)g_out[ch] };
        uint8_t resp[16] = {};
        int n = respond(ch, cmd, resp);
        if (n >= 8) {
            g_inh[ch] = (resp[0] << 24) | (resp[1] << 16) | (resp[2] << 8) | resp[3];
            g_inl[ch] = (resp[4] << 24) | (resp[5] << 16) | (resp[6] << 8) | resp[7];
            g_sisr |= 0x20u << (8 * (3 - ch));
            g_comcsr |= C_RDINT;
        }
    }
    update_irq();
}
