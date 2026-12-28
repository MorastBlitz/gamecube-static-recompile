// Launcher: lädt das DOL in den emulierten RAM und ruft den Einstiegspunkt.
#include "gcrecomp/runtime.h"
#include "gcrecomp/dol.h"
#include <cstdio>
#include <cstring>
#include <cstdlib>
#include <string>
#include <vector>
#include <unistd.h>
#include <mach-o/dyld.h>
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

// Start aus dem .app-Bundle: Arbeitsordner steht in Contents/Resources/launch.cfg (cwd=). Wurde er verschoben, gilt der Ordner neben der App.
// Die Disc-Images stehen in ~/Library/Application Support/<Name>/discs.ini; fehlen sie, fragt ein Dateidialog danach (gcsched/src/discs.rs).
static bool load_bundle_cfg(std::vector<std::string>& args) {
    char exe[4096]; uint32_t n = sizeof exe;
    if (_NSGetExecutablePath(exe, &n) != 0) return false;
    std::string mac = exe; mac = mac.substr(0, mac.rfind('/'));
    FILE* f = fopen((mac + "/../Resources/launch.cfg").c_str(), "r"); if (!f) return false;
    char line[4096]; std::string cwd;
    while (fgets(line, sizeof line, f)) {
        std::string l = line; while (!l.empty() && (l.back() == '\n' || l.back() == '\r')) l.pop_back();
        if (l.rfind("cwd=", 0) == 0) cwd = l.substr(4);
    }
    fclose(f);
    auto usable = [](const std::string& d) { return !d.empty() && access((d + "/dol/main.dol").c_str(), R_OK) == 0; };
    if (!usable(cwd)) cwd = mac + "/../../..";
    if (!usable(cwd) || chdir(cwd.c_str()) != 0) return false;
    static char d1[4096], d2[4096];
    if (!gcdisc_locate(d1, d2, sizeof d1)) exit(0);   // Auswahl abgebrochen
    args = {"spiel", "dol/main.dol", d1, "--run"};
    return true;
}

int main(int argc, char** argv) {
    static std::vector<std::string> bundle_args; static std::vector<char*> bundle_argv;
    if (argc < 3 && load_bundle_cfg(bundle_args)) { for (auto& a : bundle_args) bundle_argv.push_back(a.data()); argc = (int)bundle_argv.size(); argv = bundle_argv.data();
        if (!getenv("GC_NOLOG")) { freopen("gc.log", "w", stderr); freopen("gc.log", "a", stdout); setvbuf(stderr, nullptr, _IOLBF, 0); setvbuf(stdout, nullptr, _IOLBF, 0); } }
    if (argc < 3) { fprintf(stderr, "usage: %s main.dol game.iso [--run]\n", argv[0]); return 1; }
    if (!runtime_init()) return 1;

    DOLFile dol;
    if (!dol.load(argv[1])) { fprintf(stderr, "DOL laden fehlgeschlagen\n"); return 1; }
    for (auto& s : dol.sections) {
        uint8_t* dst = g_mem.translate(s.address);
        if (dst && !s.data.empty()) memcpy(dst, s.data.data(), s.data.size());
    }
    printf("[*] %zu Sektionen geladen, Entry 0x%08X\n", dol.sections.size(), dol.entry_point);

    GameConfig cfg;
    { FILE* iso = fopen(argv[2], "rb"); char id[8]; if (iso && fread(id, 1, 8, iso) == 8) { memcpy(cfg.game_id, id, 4); memcpy(cfg.company_code, id + 4, 2); cfg.disc_number = id[6]; } if (iso) fclose(iso); }
    gcrecomp::gc_watch_init();
    init_low_memory(&g_mem, cfg);
    register_os_functions();
    if (!mount_disc_image(argv[2], &g_mem)) fprintf(stderr, "[!] ISO nicht gemountet\n");
    // Platz für die Dateitabelle: Größe der längsten aller Discs (Disc-Kopf 0x42C), sonst bricht das Spiel beim Wechsel auf Disc 2 ab
    { uint8_t m[4]; if (di_insert(argv[2]) && disc_read(0x42C, m, 4) == 4) g_mem.write32(0x8000003C, m[0] << 24 | m[1] << 16 | m[2] << 8 | m[3]); }

    register_recompiled_functions(g_func_table);
    spiel_install();
    printf("[*] %zu Funktionen registriert\n", g_func_table.table.size());

    if (argc > 3 && !strcmp(argv[3], "--run")) {
        printf("[*] Starte Entry...\n");
        g_entry = dol.entry_point;
        os_sched_start();
        os_sched_run_main(guest_main);
    }
    runtime_shutdown();
    return 0;
}
