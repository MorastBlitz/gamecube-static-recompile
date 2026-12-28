// Launcher: lädt das DOL in den emulierten RAM und ruft den Einstiegspunkt.
#include "gcrecomp/runtime.h"
#include "gcrecomp/dol.h"
#include <cstdio>
#include <cstring>
#include <cstdlib>
#include <unistd.h>
using namespace gcrecomp;

void register_recompiled_functions(FuncTable& table);
void os_sched_start();
void os_sched_run_main(void (*f)());
static uint32_t g_entry;
static void guest_main() {
    g_func_table.call(g_entry, &g_ctx, &g_mem);
}

namespace gcrecomp { void gc_watch_init(); }
void spiel_install();
bool di_insert(const char* path);
extern "C" int gcdisc_locate(char* disc1, char* disc2, size_t cap);

extern "C" int gcdisc_enter_data_dir();
extern "C" uint8_t* gcdisc_dol(const char* iso, size_t* len);

// Ohne Argumente (Start als App) liegt alles, was das Programm anlegt, in ~/Library/Application Support/<Name des Spiels>: Speicherkarte,
// Einstellungen, gc.log und discs.ini mit den Pfaden der Disc-Images; fehlen sie, fragt ein Dateidialog danach (gcsched/src/discs.rs).
// Mit Argumenten (Tests) gilt der aktuelle Ordner.
static const char* locate_disc() {
    static char d1[4096], d2[4096];
    if (!gcdisc_enter_data_dir()) { fprintf(stderr, "Datenordner nicht nutzbar\n"); exit(1); }
    if (!getenv("GC_NOLOG") && !isatty(2)) { freopen("gc.log", "w", stderr); freopen("gc.log", "a", stdout); setvbuf(stderr, nullptr, _IOLBF, 0); setvbuf(stdout, nullptr, _IOLBF, 0); }
    if (!gcdisc_locate(d1, d2, sizeof d1)) exit(0);   // Auswahl abgebrochen
    return d1;
}

int main(int argc, char** argv) {
    if (argc == 2 && argv[1][0] == '-') { fprintf(stderr, "Aufruf: %s [spiel.iso [--run]]\n", argv[0]); return 1; }
    const bool run = argc < 2 || (argc > 2 && !strcmp(argv[2], "--run"));
    const char* const iso_path = argc < 2 ? locate_disc() : argv[1];
    if (!runtime_init()) return 1;

    DOLFile dol;
    size_t dol_len = 0; uint8_t* dol_data = gcdisc_dol(iso_path, &dol_len);
    FILE* dol_file = dol_data ? fmemopen(dol_data, dol_len, "rb") : nullptr;
    if (!dol_file || !dol.load(dol_file)) { fprintf(stderr, "DOL laden fehlgeschlagen\n"); return 1; }
    fclose(dol_file);
    for (auto& s : dol.sections) {
        uint8_t* dst = g_mem.translate(s.address);
        if (dst && !s.data.empty()) memcpy(dst, s.data.data(), s.data.size());
    }
    printf("[*] %zu Sektionen geladen, Entry 0x%08X\n", dol.sections.size(), dol.entry_point);

    GameConfig cfg;
    { FILE* iso = fopen(iso_path, "rb"); char id[8]; if (iso && fread(id, 1, 8, iso) == 8) { memcpy(cfg.game_id, id, 4); memcpy(cfg.company_code, id + 4, 2); cfg.disc_number = id[6]; } if (iso) fclose(iso); }
    gcrecomp::gc_watch_init();
    init_low_memory(&g_mem, cfg);
    register_os_functions();
    if (!mount_disc_image(iso_path, &g_mem)) fprintf(stderr, "[!] ISO nicht gemountet\n");
    // Platz für die Dateitabelle: Größe der längsten aller Discs (Disc-Kopf 0x42C), sonst bricht das Spiel beim Wechsel auf Disc 2 ab
    { uint8_t m[4]; if (di_insert(iso_path) && disc_read(0x42C, m, 4) == 4) g_mem.write32(0x8000003C, m[0] << 24 | m[1] << 16 | m[2] << 8 | m[3]); }

    register_recompiled_functions(g_func_table);
    spiel_install();
    printf("[*] %zu Funktionen registriert\n", g_func_table.table.size());

    if (run) {
        printf("[*] Starte Entry...\n");
        g_entry = dol.entry_point;
        os_sched_start();
        os_sched_run_main(guest_main);
    }
    runtime_shutdown();
    return 0;
}
