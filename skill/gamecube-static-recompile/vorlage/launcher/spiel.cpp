// Spieleigene Eingriffe. Hier stehen Adressen, die find_sdk.py nicht kennt, weil sie zum Spiel und nicht zum SDK gehören.
//
// Muster: Eine Funktion, die das Spiel je Bild über einen Funktionszeiger aufruft ("Spieltakt"), wird durch einen eigenen Aufruf
// ersetzt. Das geht ohne Neuübersetzung. Direkte Aufrufe (bl) laufen NICHT über die Tabelle; dafür ist symbols.csv zuständig.
#include "gcrecomp/runtime.h"
#include "game.h"
using namespace gcrecomp;

extern "C" uint32_t gcsave_tick(uint32_t state);   // "Jetzt speichern" im F1-Menü: Zustand melden (1 = möglich), 1 zurück = jetzt speichern
extern "C" uint32_t gcskip_intro();                // Einstellung "Intro überspringen"

/// Gastfunktion rufen, ohne den Zustand des Aufrufers zu verändern
[[maybe_unused]] static uint32_t guest(PPCContext* ctx, uint32_t fn, uint32_t r3 = 0, uint32_t r4 = 0) {
    PPCContext c = *ctx; c.r[1] = (c.r[1] - 0x400u) & ~15u; c.r[3] = r3; c.r[4] = r4;
    g_func_table.call(fn, &c, &g_mem);
    return c.r[3];
}

/* Beispiel:
constexpr uint32_t TICK = 0x80000000;
static RecompiledFunc tick_original;
static void tick(PPCContext* ctx, Memory* mem) {
    if (gcskip_intro()) { ... Film läuft? -> guest(ctx, ABBRUCH); }
    tick_original(ctx, mem);
}
*/
void spiel_install() {
    // tick_original = g_func_table.lookup(TICK); g_func_table.register_func(TICK, tick);
}
