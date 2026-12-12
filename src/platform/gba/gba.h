#ifndef GBA_H
#define GBA_H

#include "platform.h"

// GBA hardware register map. This header is GBA-only: it is included by the
// bare-metal GBA backends (platform_gba.c, graphics_gba.c, sound_gba.c,
// save_gba.c) and by the generated asset headers. Everything portable lives in
// platform.h, which this file pulls in so existing `#include "gba.h"` sites keep
// seeing color_t, COLOR, the KEY_* masks and the read_be helpers.

// GBA Register Definitions
#define REG_DISPCNT  (*(volatile uint32_t*)0x04000000)
#define REG_VCOUNT   (*(volatile uint16_t*)0x04000006)
#define REG_KEYINPUT (*(volatile uint16_t*)0x04000130)
#define REG_WAITCNT  (*(volatile uint16_t*)0x04000204)
#define REG_DISPSTAT (*(volatile uint16_t*)0x04000004)
#define DISPSTAT_VBLANK_IRQ 0x0008

// Interrupts: only VBlank is used, to let vsync() halt the CPU (see below).
#define REG_IE  (*(volatile uint16_t*)0x04000200)
#define REG_IME (*(volatile uint16_t*)0x04000208)
#define IRQ_VBLANK 0x0001
#define IRQ_TIMER2 0x0020
// The BIOS IRQ dispatcher jumps through this IWRAM word (set in platform_init).
#define REG_IRQ_HANDLER (*(void (**)(void))0x03007FFC)
#ifndef VRAM
#define VRAM 0x06000000
#endif

// DMA channel 3 — general-purpose, used for fast screen fill
#define REG_DMA3SAD   (*(volatile uint32_t*)0x040000D4)
#define REG_DMA3DAD   (*(volatile uint32_t*)0x040000D8)
#define REG_DMA3CNT_L (*(volatile uint16_t*)0x040000DC)
#define REG_DMA3CNT_H (*(volatile uint16_t*)0x040000DE)
// DMACNT_H bits: enable(15) | 32-bit(10) | src-fixed(8-7=10)
#define DMA_ENABLE_32_SRCFIX 0x8500
// Same, but src + dst both increment — used for the back-buffer -> VRAM blit.
#define DMA_ENABLE_32 0x8400

// Timer 0 — free-running clock for the fixed-timestep game loop.
#define REG_TM0CNT_L (*(volatile uint16_t*)0x04000100)
#define REG_TM0CNT_H (*(volatile uint16_t*)0x04000102)
// Timer 1 — sample clock for DirectSound (Timer 0 is the game clock).
#define REG_TM1CNT_L (*(volatile uint16_t*)0x04000104)
#define REG_TM1CNT_H (*(volatile uint16_t*)0x04000106)
// Timer 2 — counts played samples (cascaded off Timer 1) to end the SFX.
#define REG_TM2CNT_L (*(volatile uint16_t*)0x04000108)
#define REG_TM2CNT_H (*(volatile uint16_t*)0x0400010A)
#define TM_CASCADE    0x0004
#define TM_IRQ        0x0040
#define TM_ENABLE     0x0080
#define TM_PRESCALE_1024 0x0003

// --- DirectSound (channel A) + DMA1 feeding its FIFO ---------------------
#define REG_SOUNDCNT_L (*(volatile uint16_t*)0x04000080)
#define REG_SOUNDCNT_H (*(volatile uint16_t*)0x04000082)
#define REG_SOUNDCNT_X (*(volatile uint16_t*)0x04000084)
#define REG_SOUNDBIAS  (*(volatile uint16_t*)0x04000088)
#define REG_FIFO_A     0x040000A0
#define REG_DMA1SAD   (*(volatile uint32_t*)0x040000BC)
#define REG_DMA1DAD   (*(volatile uint32_t*)0x040000C0)
#define REG_DMA1CNT_L (*(volatile uint16_t*)0x040000C4)
#define REG_DMA1CNT_H (*(volatile uint16_t*)0x040000C6)
// DMA1 control for FIFO: enable | special-timing | 32-bit | repeat | dest-fixed.
#define DMA_SOUND_FIFO 0xB640

// Internal memory control. Writing 0x0E000020 sets EWRAM to 1 wait state
// (vs the BIOS default 2), ~33% faster RAM — matters because the back buffer
// lives in EWRAM and is both drawn into and DMA-copied out every frame.
#define REG_MEMCTL (*(volatile uint32_t*)0x04000800)

// Video mode 3: 240x160, 16-bit color
#define MODE3 0x0003
#define BG2_ENABLE 0x0400

// Brightness blend, used for screen fades. BLDCNT selects the target layer and
// effect; BLDY is the 0..16 coefficient (0 = normal, 16 = fully black/white).
#define REG_BLDCNT (*(volatile uint16_t*)0x04000050)
#define REG_BLDY   (*(volatile uint16_t*)0x04000054)
#define BLD_BG2     0x0004   // BG2 (the MODE3 bitmap) is the 1st-target layer
#define BLD_DARKEN  0x00C0   // brightness-decrease mode (fade toward black)

// Wait for the next vblank START so rendering begins at scanline 160 (not
// scanline 0). BIOS VBlankIntrWait halts the CPU until the VBlank interrupt
// (enabled in platform_init, acknowledged by irq_handler in crt0.s) instead of
// spinning on VCOUNT, so idle time costs no power. Like the old polling loop it
// always waits for a fresh vblank, even when called inside one.
static inline void vsync(void) {
#if defined(HOST_BUILD)
    while (REG_VCOUNT >= 160);
    while (REG_VCOUNT < 160);
#elif defined(__thumb__)
    __asm__ volatile("swi 0x05" ::: "r0", "r1", "r2", "r3", "memory");
#else
    __asm__ volatile("swi 0x050000" ::: "r0", "r1", "r2", "r3", "memory");
#endif
}

#endif // GBA_H
