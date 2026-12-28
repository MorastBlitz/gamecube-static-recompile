// EXI als Gerät: Kanal 0 / Gerät 0 = Memory Card in Slot A (2 MB, Datei memcard_A.raw), übrige Geräte leer.
// Die CARD-Bibliothek des Spiels läuft nativ; wir bedienen nur die Register und das Karten-Protokoll.
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>
#include <ctime>
#include <gcrecomp/runtime.h>

using namespace gcrecomp;
extern "C" void gcs_post_event(uint32_t kind);

namespace {
// CSR-Bits
constexpr uint32_t EXIINTMASK = 1, EXIINT = 2, TCINTMASK = 4, TCINT = 8, EXTINTMASK = 0x400, EXTINT = 0x800, EXT = 0x1000;

constexpr uint32_t CARD_SIZE = 0x200000;       // 16 Mbit, 251 Blöcke
constexpr uint32_t CARD_ID = 0x00000010;
constexpr uint8_t ST_IDLE = 0x80 | 0x40 | 0x01;  // BUSY(=bereit) | UNLOCKED | READY

struct Chan { uint32_t csr = 0, mar = 0, len = 0, cr = 0, data = 0; } g_ch[3];

std::vector<uint8_t> g_card;
FILE* g_file = nullptr;
bool g_init = false;
// Kartenzustand
int g_pos = 0;           // Anzahl Bytes seit Select
uint8_t g_cmd = 0;
uint32_t g_addr = 0;
uint8_t g_status = ST_IDLE;
bool g_int_switch = false, g_int_pending = false;
uint8_t g_pagebuf[128];

// ---- EXI-Gerät 1: RTC (0x20000000) und SRAM (0x20000100), Schreibzugriffe 0xA0......, UART 0xA0000600 ----
uint8_t g_sram[64];
uint32_t g_d1_cmd = 0; int g_d1_n = 0; uint32_t g_d1_addr = 0;
void sram_init() {
    memset(g_sram, 0, sizeof g_sram);
    g_sram[0x0C] = 0;       // counterBias = 0
    g_sram[0x12] = 1;       // Sprache: Deutsch
    g_sram[0x13] = 0x04;    // Flags: Stereo
    // Flash-ID der Karte in Slot A
    static const uint8_t fid[12] = {0x41, 0x7B, 0x2E, 0x91, 0x0C, 0x5D, 0xA3, 0x68, 0x00, 0x00, 0x00, 0x00};
    memcpy(&g_sram[0x14], fid, 12);
    for (int ch = 0; ch < 2; ch++) {
        uint32_t sum = 0; for (int i = 0; i < 8; i++) sum += g_sram[0x14 + ch * 12 + i];
        g_sram[0x3A + ch] = (uint8_t)~sum;
    }
    uint16_t a = 0, b = 0;
    for (int i = 4; i < 0x14; i += 2) { uint16_t w = (g_sram[i] << 8) | g_sram[i + 1]; a += w; b += (uint16_t)~w; }
    g_sram[0] = a >> 8; g_sram[1] = a; g_sram[2] = b >> 8; g_sram[3] = b;
}
uint8_t dev1_byte(uint8_t in, bool write_only) {
    uint8_t out = 0xFF;
    if (g_d1_n < 4) {
        g_d1_cmd = (g_d1_cmd << 8) | in; g_d1_n++;
        if (g_d1_n == 4) {
            uint32_t c = g_d1_cmd;
            if ((c & 0x3FFFF000u) == 0x20000000u && (c & 0xFFF) == 0x100) g_d1_addr = 0;           // SRAM
            else g_d1_addr = 0;
        }
        return out;
    }
    uint32_t c = g_d1_cmd;
    if (c == 0x20000100u) { if (!write_only) out = g_sram[(g_d1_addr++) & 63]; }
    else if (c == 0xA0000100u) { g_sram[(g_d1_addr++) & 63] = in; }
    else if (c == 0x20000000u) {   // RTC: Sekunden seit 2000-01-01
        uint32_t t = (uint32_t)(time(nullptr) - 946684800);
        out = (t >> (24 - 8 * (g_d1_addr++ & 3))) & 0xFF;
    }
    return out;
}

void card_init() {
    if (g_init) return;
    g_init = true;
    sram_init();
    const char* path = getenv("GC_MEMCARD") ? getenv("GC_MEMCARD") : "memcard_A.raw";
    g_card.assign(CARD_SIZE, 0xFF);
    g_file = fopen(path, "r+b");
    if (g_file) {
        size_t n = fread(g_card.data(), 1, CARD_SIZE, g_file);
        fprintf(stderr, "[CARD] %s geladen (%zu Byte)\n", path, n);
    } else {
        g_file = fopen(path, "w+b");
        if (g_file) { fwrite(g_card.data(), 1, CARD_SIZE, g_file); fflush(g_file); }
        fprintf(stderr, "[CARD] neue leere Karte %s\n", path);
    }
}
void persist(uint32_t off, uint32_t len) {
    if (!g_file) return;
    fseek(g_file, off, SEEK_SET);
    fwrite(g_card.data() + off, 1, len, g_file);
    fflush(g_file);
}

void raise_tc(int ch) {
    g_ch[ch].csr |= TCINT;
    if (ch == 0 && (g_ch[ch].csr & TCINTMASK)) gcs_post_event(10);
}
void update_card_int() {
    Chan& c = g_ch[0];
    if (g_int_pending && g_int_switch) c.csr |= EXIINT;
    if ((c.csr & EXIINT) && (c.csr & EXIINTMASK)) gcs_post_event(11);
}
void cmd_done() { g_int_pending = true; update_card_int(); }

// Ein Byte an die Karte (Schreibrichtung); `out` = Antwortbyte (Leserichtung)
uint8_t card_byte(uint8_t in, bool is_write_only) {
    uint8_t out = 0xFF;
    if (g_pos == 0) {
        g_cmd = in; g_addr = 0;
        if (g_cmd == 0x89) { g_status &= ~(0x10 | 0x08); g_int_pending = false; g_ch[0].csr &= ~EXIINT; }
        g_pos++;
        return out;
    }
    int p = g_pos++;
    switch (g_cmd) {
    case 0x00:  // Nintendo-ID: 2 Befehlsbytes (0x0000), dann 4 Byte ID
        out = (p >= 2) ? (CARD_ID >> (24 - (((p - 2) & 3) * 8))) & 0xFF : 0xFF; break;
    case 0x85:  // ReadID (2 Byte)
        out = (p >= 2) ? ((0xC221u >> (8 - (((p - 2) & 1) * 8))) & 0xFF) : 0xFF; break;
    case 0x83: out = g_status; break;           // Status lesen
    case 0x81: if (p == 1) g_int_switch = (in != 0); break;
    case 0x52:  // Read Array: 1 Befehl + 4 Adressbytes, dann (Latenz-)Dummybytes, dann Daten
        if (p == 1) g_addr = (uint32_t)in << 17;
        else if (p == 2) g_addr |= (uint32_t)in << 9;
        else if (p == 3) g_addr |= (uint32_t)(in & 3) << 7;
        else if (p == 4) g_addr |= (in & 0x7F);
        else if (!is_write_only) out = g_card[(g_addr++) & (CARD_SIZE - 1)];
        break;
    case 0xF1:  // Sector Erase: 2 Adressbytes
        if (p == 1) g_addr = (uint32_t)in << 17;
        else if (p == 2) {
            g_addr |= (uint32_t)in << 9;
            uint32_t a = g_addr & (CARD_SIZE - 1) & ~0x1FFFu;
            fprintf(stderr, "[CARD] Sektor löschen @%06X\n", a);
            memset(g_card.data() + a, 0xFF, 0x2000);
            persist(a, 0x2000);
            cmd_done();
        }
        break;
    case 0xF2:  // Page Program: Adresse (4 Byte), dann Daten
        if (p == 1) g_addr = (uint32_t)in << 17;
        else if (p == 2) g_addr |= (uint32_t)in << 9;
        else if (p == 3) g_addr |= (uint32_t)(in & 3) << 7;
        else if (p == 4) g_addr |= (in & 0x7F);
        else { uint32_t a = (g_addr++) & (CARD_SIZE - 1); g_card[a] &= in; }
        break;
    case 0xF4:  // Chip Erase
        if (p == 2) { memset(g_card.data(), 0xFF, CARD_SIZE); persist(0, CARD_SIZE); cmd_done(); }
        break;
    default: break;
    }
    return out;
}

void card_finish_program(uint32_t start, uint32_t n) { persist(start & (CARD_SIZE - 1), n); }

void select_changed(int ch, uint32_t old_cs, uint32_t new_cs) {
    static bool lg = getenv("GC_EXILOG") != nullptr;
    if (lg) fprintf(stderr, "[EXI] ch%d select %u -> %u\n", ch, old_cs, new_cs);
    g_pos = 0; g_d1_n = 0; g_d1_cmd = 0; g_d1_addr = 0;
}

// Transfer ausführen
void transfer(int ch) {
    Chan& c = g_ch[ch];
    uint32_t cs = (c.csr >> 7) & 7;
    static bool lg = getenv("GC_EXILOG") != nullptr;
    if (lg) fprintf(stderr, "[EXI] ch%d cs=%u cr=%08X data=%08X mar=%08X len=%X pos=%d cmd=%02X\n", ch, cs, c.cr, c.data, c.mar, c.len, g_pos, g_cmd);
    bool dma = c.cr & 2;
    uint32_t rw = (c.cr >> 2) & 3;            // 0 lesen, 1 schreiben, 2 lesen/schreiben
    bool card = (ch == 0 && cs == 1);
    bool d1 = (ch == 0 && cs == 2);
    if (dma) {
        uint32_t mar = c.mar < 0x80000000u ? (c.mar | 0x80000000u) : c.mar;
        uint8_t* p = g_mem.translate(mar);
        if (card) {
            if (rw == 0) { for (uint32_t i = 0; i < c.len; i++) p[i] = card_byte(0, false); }
            else if (rw == 1) {
                uint32_t start = g_addr;
                for (uint32_t i = 0; i < c.len; i++) card_byte(p[i], true);
                if (g_cmd == 0xF2) { static int pn = 0; if (pn++ < 200) fprintf(stderr, "[CARD] Seite schreiben @%06X (%u Byte)\n", start & (CARD_SIZE - 1), c.len); card_finish_program(start, c.len); cmd_done(); }
            }
        } else if (d1) {
            if (rw == 0) { for (uint32_t i = 0; i < c.len; i++) p[i] = dev1_byte(0, false); }
            else if (rw == 1) { for (uint32_t i = 0; i < c.len; i++) dev1_byte(p[i], true); }
        } else if (rw == 0) memset(p, 0xFF, c.len);
    } else {
        uint32_t n = ((c.cr >> 4) & 3) + 1;
        if (card) {
            uint32_t d = c.data, res = 0;
            for (uint32_t i = 0; i < n; i++) {
                uint8_t in = (d >> (24 - 8 * i)) & 0xFF;
                uint8_t o = card_byte(in, rw == 1);
                res |= (uint32_t)o << (24 - 8 * i);
            }
            if (rw != 1) c.data = res;
        } else if (d1) {
            uint32_t d = c.data, res = 0;
            for (uint32_t i = 0; i < n; i++) {
                uint8_t o = dev1_byte((d >> (24 - 8 * i)) & 0xFF, rw == 1);
                res |= (uint32_t)o << (24 - 8 * i);
            }
            if (rw != 1) c.data = res;
        } else if (rw != 1) c.data = 0xFFFFFFFFu << (8 * (4 - n));
    }
    if (lg) fprintf(stderr, "[EXI]   -> data=%08X\n", c.data);
    c.cr &= ~1u;
    c.len = 0;
    raise_tc(ch);
}
}  // namespace

bool exi_r32(uint32_t a, uint32_t* out) {
    if (a < 0xCC006800 || a >= 0xCC006840) return false;
    card_init();
    uint32_t o = a - 0xCC006800; int ch = o / 0x14, f = (o % 0x14) / 4;
    if (ch > 2) { *out = 0; return true; }
    Chan& c = g_ch[ch];
    switch (f) {
    case 0: *out = c.csr | (ch == 0 ? EXT : 0); return true;
    case 1: *out = c.mar; return true;
    case 2: *out = c.len; return true;
    case 3: *out = c.cr; return true;
    default: *out = c.data; return true;
    }
}

bool exi_w32(uint32_t a, uint32_t v) {
    if (a < 0xCC006800 || a >= 0xCC006840) return false;
    card_init();
    uint32_t o = a - 0xCC006800; int ch = o / 0x14, f = (o % 0x14) / 4;
    if (ch > 2) return true;
    Chan& c = g_ch[ch];
    switch (f) {
    case 0: {
        uint32_t old_cs = (c.csr >> 7) & 7;
        uint32_t w1c = v & (EXIINT | TCINT | EXTINT);
        uint32_t keep = c.csr & (EXIINT | TCINT | EXTINT) & ~w1c;
        c.csr = (v & ~(EXIINT | TCINT | EXTINT | EXT)) | keep;
        if (ch == 0 && (w1c & EXIINT)) g_int_pending = false;
        uint32_t new_cs = (c.csr >> 7) & 7;
        if (new_cs != old_cs) select_changed(ch, old_cs, new_cs);
        if (ch == 0 && g_int_pending && g_int_switch) update_card_int();
        return true;
    }
    case 1: c.mar = v; return true;
    case 2: c.len = v; return true;
    case 3: c.cr = v; if (v & 1) transfer(ch); return true;
    default: c.data = v; return true;
    }
}

bool exi_tc_pending() { return (g_ch[0].csr & TCINT) && (g_ch[0].csr & TCINTMASK); }
bool exi_int_pending() { return (g_ch[0].csr & EXIINT) && (g_ch[0].csr & EXIINTMASK); }
