#include <nds.h>
#include <fat.h>
#include <stdio.h>
#include <string.h>
#include "save.h"

// NDS storage backend: a flat save file on the SD card (flashcart DLDI on DS,
// internal SD on DSi) via libfat. The save struct is small and only written in
// menus / on finish, so reading and writing the whole blob each time is fine.
// Each mod pack (MOD_NAME, one .nds per levels/*.mrg) keeps its own file, since
// progress is indexed by the pack's track order.

#define SAVE_PATH        "regravity_" MOD_NAME ".sav"
#define LEGACY_SAVE_PATH "regravity.sav"

static int fat_ready = -1;   // -1 = not yet probed

static int ensure_fat(void) {
    if (fat_ready < 0) fat_ready = fatInitDefault() ? 1 : 0;
    return fat_ready;
}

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
    if (!ensure_fat()) return;
    if (read_file(SAVE_PATH, dst, n)) return;
    // One-time migration: older builds kept a single save shared by every mod,
    // so finishing Classic pre-completed the first tracks of other packs. That
    // progress belongs to Classic; adopt it there and drop the old file.
    if (strcmp(MOD_NAME, "classic") == 0 && read_file(LEGACY_SAVE_PATH, dst, n)) {
        if (write_file(SAVE_PATH, dst, n)) remove(LEGACY_SAVE_PATH);
    }
}

void save_backend_write(const void* src, int n) {
    if (!ensure_fat()) return;
    write_file(SAVE_PATH, src, n);
}
