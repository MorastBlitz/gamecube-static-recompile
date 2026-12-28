# Fremde Bestandteile / Third-party parts

**Deutsch.** `skill/gamecube-static-recompile/vorlage/patches/gcrecomp.patch` ändert
[gcrecomp](https://github.com/sp00nznet/gcrecomp) (MIT, © 2026 sp00nznet; Teile davon nach pureikyubu CC0, libogc zlib und
GameCubeRecompiled CC0). gcrecomp selbst liegt nicht bei, sondern wird beim Anlegen eines Projekts geladen. Die Rust-Bibliotheken in
`gcsched/Cargo.toml` lädt Cargo; alle stehen unter freizügigen Lizenzen (MIT, Apache-2.0, Zlib, ISC, CC0, Unicode).
Dolphin (GPL) diente nur als Vergleich, es wurde kein Code übernommen.

**English.** `skill/gamecube-static-recompile/vorlage/patches/gcrecomp.patch` modifies
[gcrecomp](https://github.com/sp00nznet/gcrecomp) (MIT, © 2026 sp00nznet; parts after pureikyubu CC0, libogc zlib and
GameCubeRecompiled CC0). gcrecomp itself is not included; it is downloaded when a project is created. Cargo downloads the Rust
libraries listed in `gcsched/Cargo.toml`; all use permissive licenses (MIT, Apache-2.0, Zlib, ISC, CC0, Unicode).
Dolphin (GPL) served only as a reference; no code was copied.
