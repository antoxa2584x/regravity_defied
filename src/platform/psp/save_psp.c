#include <stdio.h>
#include <string.h>
#include "save.h"

// Sony PSP storage backend: a flat save file on the Memory Stick, written with
// plain stdio. The save struct is small and only written in menus / on finish,
// so reading and writing the whole blob each time is fine — this mirrors the DS
// libfat and 3DS sdmc backends.
//
// The file sits next to the EBOOT (pspsdk's libc starts the process in the
// EBOOT's folder, so a relative path lands there): each mod pack has its own
// game folder and so its own progress. Older builds wrote a loose file into
// ms0:/PSP/SAVEDATA/, which the XMB lists as "corrupted data" because it isn't a
// save-data folder with a PARAM.SFO; it is migrated and removed on first run.

#define SAVE_PATH        "regravity_defied_" MOD_NAME ".sav"
#define LEGACY_SAVE_PATH "ms0:/PSP/SAVEDATA/regravity_defied.sav"

#ifndef MOD_NAME
#define MOD_NAME ""
#endif

// Read the save file into dst; returns 1 if it exists.
static int read_file(const char* path, void* dst, int n) {
    FILE* f = fopen(path, "rb");
    if (!f) return 0;
    fread(dst, 1, n, f);
    fclose(f);
    return 1;
}

// Write src to the save file; returns 1 on success.
static int write_file(const char* path, const void* src, int n) {
    FILE* f = fopen(path, "wb");
    if (!f) return 0;
    int ok = fwrite(src, 1, n, f) == (size_t)n;
    return fclose(f) == 0 && ok;
}

void save_backend_read(void* dst, int n) {
    // Default to all-zero so a missing/short file reads as "no save" (the magic
    // check in save_load then falls back to defaults).
    memset(dst, 0, n);
    if (read_file(SAVE_PATH, dst, n)) return;
    // One-time migration: older builds kept a single save shared by every mod,
    // so finishing Classic pre-completed the first tracks of other packs. That
    // progress belongs to Classic; adopt it there and drop the old file.
    if (strcmp(MOD_NAME, "classic") == 0 && read_file(LEGACY_SAVE_PATH, dst, n)) {
        if (write_file(SAVE_PATH, dst, n)) remove(LEGACY_SAVE_PATH);
    }
}

void save_backend_write(const void* src, int n) {
    write_file(SAVE_PATH, src, n);
}
