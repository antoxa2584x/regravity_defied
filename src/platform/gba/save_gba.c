#include "gba.h"
#include "save.h"

// GBA storage backend: battery-backed cartridge SRAM. SRAM lives at 0x0E000000
// and must be accessed one byte at a time.
#define SRAM ((volatile uint8_t*)0x0E000000)

// Emulators/flashcarts enable 32 KB SRAM when this marker is present in the ROM.
__attribute__((used)) static const char sram_sig[] = "SRAM_V113";

#if defined(GBA_BATTERYLESS)
// --- Batteryless saving (make BATTERYLESS=1) ---------------------------------
// Cheap reproduction carts often have an SRAM chip but no battery, so SRAM is
// lost at power-off. Their ROM is a writable NOR flash chip, though, so this
// build keeps the save in a spare flash sector instead: the first 256 KB-aligned
// offset past the end of the ROM image (sectors are <= 256 KB, so it never
// shares a sector with game data and survives re-flashing the same-size ROM).
//
// The chip is probed once at boot with the AMD autoselect command, in both wirings
// seen on these boards: standard, and with data lines D0/D1 swapped (so the 0xAA /
// 0x55 unlock bytes must be sent as 0xA9 / 0x56). Data round-trips through the
// same swap, so only command bytes need it; 0x80/0x30/0xA0/0x90/0xF0 are
// symmetric. Same approach as metroid-maniac's gba-auto-batteryless-patcher (MIT).
// If no flash answers (emulators, original carts, battery carts) it falls back to
// SRAM. Not enabled in the default ROM: on flashcarts that run games from PSRAM,
// command writes into ROM space would land in the loaded game image.
//
// While the flash is in command mode it can't be read, so everything touching it
// runs from IWRAM with interrupts off and the sound DMA (which streams from ROM)
// stopped. A save erases one sector (~0.5-1 s on these chips: the game pauses
// briefly) and is skipped when the flash already holds identical data.

#define ROM16 ((volatile uint16_t*)0x08000000)
extern const uint8_t __rom_end[];      // end of the ROM image (gba.ld)

static int s_flash = -1;               // -1 = not probed, 0 = none, 1 = found
static uint16_t s_unlock1, s_unlock2;  // 0xAA/0x55, or 0xA9/0x56 with D0/D1 swapped
static uint32_t s_save_off;            // byte offset of the save sector in the ROM

#define FLASH_TIMEOUT 0x4000000u       // poll limit (seconds) so a dead chip can't hang

// Autoselect mode makes address 0 read back the manufacturer/device IDs instead
// of the ROM, so a change there means a flash chip accepted the command.
IWRAM_FN static int flash_probe(uint16_t u1, uint16_t u2) {
    uint16_t r0 = ROM16[0], r1 = ROM16[1];
    ROM16[0] = 0xF0;
    ROM16[0x555] = u1; ROM16[0x2AA] = u2; ROM16[0x555] = 0x90;
    uint16_t i0 = ROM16[0], i1 = ROM16[1];
    ROM16[0] = 0xF0;
    return i0 != r0 || i1 != r1;
}

// Erase the sector at `off`, then program n bytes of src (halfwords).
IWRAM_FN static void flash_store(uint32_t off, const uint8_t* src, int n,
                                 uint16_t u1, uint16_t u2) {
    volatile uint16_t* sa = ROM16 + off / 2;
    sa[0] = 0xF0;
    ROM16[0x555] = u1; ROM16[0x2AA] = u2; ROM16[0x555] = 0x80;
    ROM16[0x555] = u1; ROM16[0x2AA] = u2; sa[0] = 0x30;
    for (uint32_t t = FLASH_TIMEOUT; t && sa[0] != 0xFFFF; t--) {}
    for (int i = 0; i < n; i += 2) {
        uint16_t w = src[i] | ((i + 1 < n ? src[i + 1] : 0xFF) << 8);
        ROM16[0x555] = u1; ROM16[0x2AA] = u2; ROM16[0x555] = 0xA0;
        sa[i / 2] = w;
        for (uint32_t t = FLASH_TIMEOUT; t && sa[i / 2] != w; t--) {}
    }
    sa[0] = 0xF0;
}

static void flash_init(void) {
    if (s_flash >= 0) return;
    s_save_off = ((uint32_t)__rom_end - 0x08000000u + 0x3FFFFu) & ~0x3FFFFu;
    uint16_t ime = REG_IME;
    REG_IME = 0;
    s_flash = 0;
    if (flash_probe(0xA9, 0x56))      { s_flash = 1; s_unlock1 = 0xA9; s_unlock2 = 0x56; }
    else if (flash_probe(0xAA, 0x55)) { s_flash = 1; s_unlock1 = 0xAA; s_unlock2 = 0x55; }
    REG_IME = ime;
}
#endif

void save_backend_read(void* dst, int n) {
    uint8_t* d = dst;
#if defined(GBA_BATTERYLESS)
    flash_init();
    if (s_flash) {
        const volatile uint8_t* f = (const volatile uint8_t*)(0x08000000u + s_save_off);
        for (int i = 0; i < n; i++) d[i] = f[i];
        return;
    }
#endif
    for (int i = 0; i < n; i++) d[i] = SRAM[i];
}

void save_backend_write(const void* src, int n) {
    const uint8_t* s = src;
#if defined(GBA_BATTERYLESS)
    flash_init();
    if (s_flash) {
        const volatile uint8_t* f = (const volatile uint8_t*)(0x08000000u + s_save_off);
        int same = 1;
        for (int i = 0; i < n && same; i++) same = f[i] == s[i];
        if (same) return;
        uint16_t ime = REG_IME;
        REG_IME = 0;
        REG_DMA1CNT_H = 0;   // the crash SFX DMA reads ROM, unreadable mid-command
        flash_store(s_save_off, s, n, s_unlock1, s_unlock2);
        REG_IME = ime;
        return;
    }
#endif
    for (int i = 0; i < n; i++) SRAM[i] = s[i];
}
