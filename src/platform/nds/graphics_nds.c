#include <nds.h>
#include "graphics.h"

// NDS display backend. The DS main engine runs in LCDC framebuffer mode
// (MODE_FB0), displaying VRAM bank A directly as a 256x192 BGR555 image. The game
// renders at the native 256x192 into the shared back buffer (g_backbuf, defined
// in graphics.c); present_frame() copies it 1:1 over the whole framebuffer — no
// scaling, no letterbox border.
//
// On the DS, framebuffer bit 15 is the per-pixel "opaque" flag — pixels with it
// clear show as backdrop. On this target COLOR() and the sprite blitters already
// set it on every pixel (see COLOR_OPAQUE in platform.h), so the back buffers are
// in display format and present is a plain word copy.

// Copy n 32-bit words (n a multiple of 8), eight per iteration so the compiler
// emits ldm/stm bursts. Always full-word stores: VRAM ignores 8-bit writes, so
// this deliberately avoids memcpy's byte-store tail handling.
static void copy_words(u32* dst, const u32* src, int n) {
    for (; n > 0; n -= 8, src += 8, dst += 8) {
        u32 a = src[0], b = src[1], c = src[2], d = src[3];
        u32 e = src[4], f = src[5], g = src[6], h = src[7];
        dst[0] = a; dst[1] = b; dst[2] = c; dst[3] = d;
        dst[4] = e; dst[5] = f; dst[6] = g; dst[7] = h;
    }
}

void clear_screen(color_t color) {
    // 4-byte aligned, even pixel count: two pixels per store.
    u32 c2 = (u32)color | ((u32)color << 16);
    u32* b = (u32*)g_backbuf;
    for (int i = 0; i < SCREEN_WIDTH * SCREEN_HEIGHT / 2; i++) b[i] = c2;
}

void present_frame(void) {
    copy_words((u32*)VRAM_A, (const u32*)g_backbuf, SCREEN_WIDTH * SCREEN_HEIGHT / 2);
}

// Bottom-screen bitmap-background base, set by platform_init (sub engine, 16-bit
// extended-rotation BG in VRAM bank C). present_sub_frame copies the sub back
// buffer here each frame. NULL until the sub screen is set up.
color_t* g_sub_gfx;

void present_sub_frame(void) {
    if (!g_sub_gfx) return;
    // 256-px-wide bitmap BG, so the same stride as the back buffer.
    copy_words((u32*)g_sub_gfx, (const u32*)g_subbuf, SCREEN_WIDTH * SCREEN_HEIGHT / 2);
}

void present_sub_rect(int x, int y, int w, int h) {
    if (!g_sub_gfx) return;
    if (x < 0) { w += x; x = 0; }
    if (y < 0) { h += y; y = 0; }
    if (x + w > SCREEN_WIDTH) w = SCREEN_WIDTH - x;
    if (y + h > SCREEN_HEIGHT) h = SCREEN_HEIGHT - y;
    for (int j = 0; j < h; j++) {
        const color_t* src = g_subbuf + (y + j) * SCREEN_WIDTH + x;
        color_t* dst = g_sub_gfx + (y + j) * SCREEN_WIDTH + x;   // 16-bit stores
        for (int i = 0; i < w; i++) dst[i] = src[i];
    }
}

// Hardware master-brightness fades, mirroring the GBA BLDY darken effect.
// REG_MASTER_BRIGHT: bits 0..4 = factor (0..16), bits 14..15 = mode (2 = down).
#define BRIGHT_DOWN(f) ((2 << 14) | (f))
#define FADE_STEP 3

void fade_out(void) {
    for (int y = 0; y < 16; y += FADE_STEP) { swiWaitForVBlank(); REG_MASTER_BRIGHT = BRIGHT_DOWN(y); }
    swiWaitForVBlank(); REG_MASTER_BRIGHT = BRIGHT_DOWN(16);
}

void fade_in(void) {
    for (int y = 16; y > 0; y -= FADE_STEP) { swiWaitForVBlank(); REG_MASTER_BRIGHT = BRIGHT_DOWN(y); }
    swiWaitForVBlank();
    REG_MASTER_BRIGHT = 0;   // normal brightness
}
