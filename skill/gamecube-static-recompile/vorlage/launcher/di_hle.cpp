#include <cstdlib>
// DVD-Interface (DI) als Gerät: Register 0xCC006000.., Lesen aus dem ISO-Image per DMA, Interrupt 21 (PI_DI).
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <fcntl.h>
#include <unistd.h>
#include <gcrecomp/runtime.h>
#include "game.h"

using namespace gcrecomp;
bool di_insert(const char* path);
extern "C" void gcs_post_event(uint32_t kind);
extern "C" int gcdisc_path(int disc, char* out, size_t cap);   // gcsched/src/discs.rs: Pfad der Disc, 0 = unbekannt
extern "C" void gcdisc_want(int disc);                         // Dateidialog öffnen; danach kommt Ereignis 6

namespace {
enum { ST_BRK = 1, ST_DEMASK = 2, ST_DEINT = 4, ST_TCMASK = 8, ST_TCINT = 0x10, ST_BRKMASK = 0x20, ST_BRKINT = 0x40 };
constexpr uint32_t CV_MASK = 2, CV_INT = 4;   // Deckelregister; Bit 0 = Deckel offen
uint32_t g_status = 0, g_cover = 0, g_cmd[3] = {}, g_mar = 0, g_len = 0, g_ctrl = 0, g_imm = 0, g_cfg = 0;
int g_log = 0;
int g_img = -1, g_disc = 0;   // eingelegtes Image und seine Nummer (0 oder 1)
int g_next = -1;              // Disc, auf die das Spiel bei stehendem Motor wartet

// Disc-Wechsel (DVDChangeDisk im SDK): Das Spiel stoppt den Motor, gibt den Deckel-Interrupt frei und liest danach ID und
// Dateitabelle neu. Welche Disc es will, steht in seinem laufenden Auftrag. Liefert -1, wenn der Motorstopp keinen Wechsel einleitet.
constexpr uint32_t DVD_EXECUTING = game::R13 + game::DVD_EXECUTING;   // Zeiger auf den laufenden DVDCommandBlock
int wanted_disc() {
    if (!game::DVD_EXECUTING) return -1;
    uint32_t blk = g_mem.read32(DVD_EXECUTING);
    if (blk < 0x80000000u || blk >= 0x81800000u || g_mem.read32(blk + 8) != 3) return -1;   // 3 = CHANGE_DISK
    uint32_t id = g_mem.read32(blk + 0x24);
    if (id < 0x80000000u || id >= 0x81800000u) return -1;
    int n = g_mem.read8(id + 6);
    return n <= 1 && n != g_disc ? n : -1;
}

void finish() {
    g_ctrl &= ~1u;
    if (g_ctrl & 2) g_len = 0;  // DMA fertig: verbleibende Länge = 0
    g_status |= ST_TCINT;
    gcs_post_event(6);
}

void run_cmd() {
    uint32_t op = g_cmd[0] >> 24;
    bool dma = g_ctrl & 2;
    uint32_t mar = g_mar < 0x80000000u ? (g_mar | 0x80000000u) : g_mar;
    if (g_log++ < 30 || getenv("GC_DI_LOG")) fprintf(stderr, "[DI] cmd=%08X %08X %08X mar=%08X len=%X dma=%d\n", g_cmd[0], g_cmd[1], g_cmd[2], mar, g_len, dma);
    switch (op) {
    case 0xA8: {  // Read
        uint32_t off = g_cmd[1] << 2, len = g_cmd[2];
        if (len > g_len) len = g_len;
        uint8_t* dst = g_mem.translate(mar);
        ssize_t r = g_img < 0 ? 0 : pread(g_img, dst, len, off); size_t n = r > 0 ? (size_t)r : 0;
        if (n < len) memset(dst + n, 0, len - n);
        break;
    }
    case 0x12: {  // Inquiry
        if (dma) memset(g_mem.translate(mar), 0, g_len < 0x20 ? g_len : 0x20);
        break;
    }
    case 0xE3:  // Motor aus
        g_next = wanted_disc(); g_imm = 0;
        if (g_next >= 0) fprintf(stderr, "[DISC] Spiel verlangt Disc %d\n", g_next + 1);
        break;
    default:  // Seek, Audio, RequestError usw.: sofort fertig, Antwort 0
        g_imm = 0;
        break;
    }
    finish();
}

// Gewünschte Disc einlegen, sobald das Spiel auf den Deckel wartet
bool insert_next() {
    if (g_next < 0 || !(g_cover & CV_MASK)) return false;
    char path[4096];
    if (!gcdisc_path(g_next, path, sizeof path) || !di_insert(path)) return false;
    g_next = -1; g_cover |= CV_INT;
    return true;
}
}  // namespace

/// Disc-Image einlegen. Das Spiel darf dabei nicht lesen (Start oder Motor aus).
bool di_insert(const char* path) {
    int fd = open(path, O_RDONLY); uint8_t h[8];
    if (fd < 0 || pread(fd, h, 8, 0) != 8) { fprintf(stderr, "[DISC] %s: nicht lesbar\n", path); if (fd >= 0) close(fd); return false; }
    if (g_img >= 0) close(g_img);
    g_img = fd; g_disc = h[6];
    fprintf(stderr, "[DISC] Disc %d eingelegt: %s\n", g_disc + 1, path);
    return true;
}

/// Vor der Zustellung von Interrupt 21; false = es gibt keinen, das Spiel wartet weiter auf die Disc
bool di_service() { return g_next < 0 || !(g_cover & CV_MASK) || insert_next(); }

bool di_r32(uint32_t a, uint32_t* out) {
    if (a < 0xCC006000 || a >= 0xCC006040) return false;
    switch (a - 0xCC006000) {
    case 0x00: *out = g_status; return true;
    case 0x04: *out = g_cover; return true;
    case 0x08: *out = g_cmd[0]; return true;
    case 0x0C: *out = g_cmd[1]; return true;
    case 0x10: *out = g_cmd[2]; return true;
    case 0x14: *out = g_mar; return true;
    case 0x18: *out = g_len; return true;
    case 0x1C: *out = g_ctrl; return true;
    case 0x20: *out = g_imm; return true;
    case 0x24: *out = g_cfg; return true;
    }
    return false;
}

bool di_w32(uint32_t a, uint32_t v) {
    if (a < 0xCC006000 || a >= 0xCC006040) return false;
    switch (a - 0xCC006000) {
    case 0x00:
        g_status = (g_status & ~(ST_BRK | ST_DEMASK | ST_TCMASK | ST_BRKMASK)) | (v & (ST_BRK | ST_DEMASK | ST_TCMASK | ST_BRKMASK));
        g_status &= ~(v & (ST_DEINT | ST_TCINT | ST_BRKINT));  // Write-1-to-clear
        return true;
    case 0x04:
        g_cover = (g_cover & ~CV_MASK & ~(v & CV_INT)) | (v & CV_MASK);   // Interrupt: Write-1-to-clear
        if (g_next >= 0 && (v & CV_MASK)) { if (insert_next()) gcs_post_event(6); else gcdisc_want(g_next); }
        return true;
    case 0x08: g_cmd[0] = v; return true;
    case 0x0C: g_cmd[1] = v; return true;
    case 0x10: g_cmd[2] = v; return true;
    case 0x14: g_mar = v; return true;
    case 0x18: g_len = v; return true;
    case 0x1C: g_ctrl = v; if (v & 1) run_cmd(); return true;
    case 0x20: g_imm = v; return true;
    case 0x24: g_cfg = v; return true;
    }
    return false;
}
