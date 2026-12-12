#include <3ds.h>
#include <string.h>
#include "graphics.h"

// Nintendo 3DS display backend. Unlike the GBA/NDS, where the back buffer matches
// the framebuffer and present is a straight copy, the 3DS framebuffer is (a) in
// RGB565 (set by gfxInit in platform_init: 2 bytes/pixel, red in the high bits),
// not the game's 15-bit BGR, and (b) stored rotated 90 degrees (memory columns run
// along the screen's X, and each column runs bottom-to-top). So present walks the
// back buffer and scatters each pixel to its slot for (x, y), converting the
// colour as it goes. Two vertically adjacent pixels are neighbours in a column,
// so they are packed into one 32-bit store.
//
// The game renders at 400x240, the top screen's native size, so the top present
// fills it 1:1. The bottom screen is only 320 wide, so its present copies the
// centred 320px window of the (400-wide) sub back buffer — every dual-screen
// layout is centred on SCREEN_WIDTH/2, so nothing important falls in the margins.
//
// The top screen is double-buffered: presents write the hidden buffer and
// gfx3ds_finalize() (from platform_vsync) swaps it in at the next VBlank. A mono
// frame writes only the left eye and is swapped with hasStereo = false, so the
// hardware shows it to both eyes. The bottom screen is single-buffered (it is
// mostly static, and the gameplay minimap updates it in small rectangles), so its
// presents are visible as soon as they are flushed from the CPU cache.

#define FB_H    240                           // framebuffer "height" = screen height
#define BOT_W   320                           // bottom LCD width (px)
#define SUB_X   ((SCREEN_WIDTH - BOT_W) / 2)  // left edge of the centred bottom window

// Present walks the rotated framebuffer column by column, but g_backbuf is
// row-major, so a straight column read strides a whole row (SCREEN_WIDTH*2 bytes)
// and misses the cache on every pixel. Walking the copy in TILE-wide tiles instead
// lets the 16 columns of a tile reuse the cache lines already pulled in (one
// 32-byte line spans 16 px). 16 divides the top width (400), bottom width (320)
// and height (240).
#define TILE    16

// Current fade level, 0 = normal .. 16 = black, applied during colour conversion
// to mimic the GBA/NDS hardware brightness fades (the 3DS has no equivalent
// per-frame brightness register, so we dim in software here instead).
static int g_fade;

// Top-screen buffers written since the last swap, and whether the right eye got
// its own image (otherwise the left one is shown to both eyes).
static int g_top_dirty, g_top_stereo;

// BGR555 game pixel -> RGB565 framebuffer pixel, with the fade applied. Green's
// 6th bit replicates its top bit so full intensity stays full.
static inline __attribute__((always_inline)) u32 to565(color_t c, int fade) {
    u32 r = c & 0x1F, g = (c >> 5) & 0x1F, b = (c >> 10) & 0x1F;
    if (fade) {
        u32 k = 16 - fade;
        r = (r * k) >> 4; g = (g * k) >> 4; b = (b * k) >> 4;
    }
    return (r << 11) | (g << 6) | ((g >> 4) << 5) | b;
}

// Convert + rotate `w` columns of `src` (starting at column src_x) into a
// framebuffer. In a column, screen row y sits at slot FB_H-1-y, so rows y and y+1
// (y even) share the 32-bit word at slot FB_H-2-y: y+1 in the low half, y in the
// high half. Always inlined with a constant fade at the fast call site, so the
// common unfaded path has no fade test in the loop.
static inline __attribute__((always_inline))
void blit565(u16* fb, const color_t* src_buf, int src_x, int w, int fade) {
    for (int x0 = 0; x0 < w; x0 += TILE) {
        for (int y0 = 0; y0 < FB_H; y0 += TILE) {
            for (int x = x0; x < x0 + TILE; x++) {
                u32* col = (u32*)(fb + x * FB_H);
                const color_t* src = src_buf + y0 * SCREEN_WIDTH + src_x + x;
                for (int y = y0; y < y0 + TILE; y += 2) {
                    u32 hi = to565(src[0], fade);              // row y
                    u32 lo = to565(src[SCREEN_WIDTH], fade);   // row y + 1
                    col[(FB_H - 2 - y) >> 1] = lo | (hi << 16);
                    src += 2 * SCREEN_WIDTH;
                }
            }
        }
    }
}

void clear_screen(color_t color) {
    // Two pixels per store: the back buffer is 4-byte aligned and 96000 px (even),
    // so fill it as packed 32-bit words. Runs once per eye on the stereo path.
    uint32_t c2 = (uint32_t)color | ((uint32_t)color << 16);
    uint32_t* b = (uint32_t*)g_backbuf;
    for (int i = 0; i < SCREEN_WIDTH * SCREEN_HEIGHT / 2; i++) b[i] = c2;
}

// Present g_backbuf to one eye of the top screen (eye 0 = left, 1 = right). The
// stereo gameplay path renders a differently-parallaxed frame into g_backbuf
// before each call. Writes the hidden buffer; it appears after the next
// gfx3ds_finalize() + VBlank.
void present_frame_top(int eye) {
    u16* fb = (u16*)gfxGetFramebuffer(GFX_TOP, eye ? GFX_RIGHT : GFX_LEFT, NULL, NULL);
    if (g_fade) blit565(fb, g_backbuf, 0, SCREEN_WIDTH, g_fade);
    else        blit565(fb, g_backbuf, 0, SCREEN_WIDTH, 0);
    GSPGPU_FlushDataCache(fb, SCREEN_WIDTH * FB_H * sizeof(u16));
    g_top_dirty = 1;
    if (eye) g_top_stereo = 1;
}

void present_frame(void) {
    // Mono (menus, and gameplay with the 3D slider off): convert the left eye only
    // and let the swap duplicate it to the right eye (hasStereo = false) — half
    // the conversion work of writing both eyes, and flat regardless of the slider.
    present_frame_top(0);
}

// Bottom (sub) screen present: the bottom LCD is 320 wide, narrower than the
// 400-wide sub back buffer, so copy the centred 320px window (columns SUB_X..).
void present_sub_frame(void) {
    u16* fb = (u16*)gfxGetFramebuffer(GFX_BOTTOM, GFX_LEFT, NULL, NULL);
    blit565(fb, g_subbuf, SUB_X, BOT_W, 0);   // bottom never fades
    GSPGPU_FlushDataCache(fb, BOT_W * FB_H * sizeof(u16));
}

void present_sub_rect(int x, int y, int w, int h) {
    // Clip to the visible window, then to bottom-screen column coordinates.
    if (x < SUB_X) { w -= SUB_X - x; x = SUB_X; }
    if (x + w > SUB_X + BOT_W) w = SUB_X + BOT_W - x;
    if (y < 0) { h += y; y = 0; }
    if (y + h > FB_H) h = FB_H - y;
    if (w <= 0 || h <= 0) return;
    u16* fb = (u16*)gfxGetFramebuffer(GFX_BOTTOM, GFX_LEFT, NULL, NULL);
    int sx0 = x - SUB_X;
    for (int i = 0; i < w; i++) {
        u16* col = fb + (sx0 + i) * FB_H;
        const color_t* src = g_subbuf + y * SCREEN_WIDTH + x + i;
        for (int j = 0; j < h; j++, src += SCREEN_WIDTH)
            col[FB_H - 1 - (y + j)] = (u16)to565(*src, 0);
    }
    // Only the touched columns (contiguous in the rotated layout) need flushing.
    GSPGPU_FlushDataCache(fb + sx0 * FB_H, w * FB_H * sizeof(u16));
}

// Swap the freshly written top buffer in (shown after the next VBlank). Called
// once per frame from platform_vsync and by the fades. A frame with no top
// present doesn't swap, so an idle screen keeps showing its last frame.
void gfx3ds_finalize(void) {
    if (g_top_dirty) gfxScreenSwapBuffers(GFX_TOP, g_top_stereo);
    g_top_dirty = g_top_stereo = 0;
}

// Fill every framebuffer black once at init (see platform_init), so nothing
// flashes before the first present writes every pixel. Both buffers of the
// double-buffered top screen are cleared (one per swap).
void gfx3ds_clear_black(void) {
    u16 w, h;
    u8* fb;
    for (int i = 0; i < 2; i++) {
        fb = gfxGetFramebuffer(GFX_TOP, GFX_LEFT, &w, &h);
        memset(fb, 0, (size_t)w * h * sizeof(u16));
        GSPGPU_FlushDataCache(fb, (u32)w * h * sizeof(u16));
        fb = gfxGetFramebuffer(GFX_TOP, GFX_RIGHT, &w, &h);
        memset(fb, 0, (size_t)w * h * sizeof(u16));
        GSPGPU_FlushDataCache(fb, (u32)w * h * sizeof(u16));
        gfxScreenSwapBuffers(GFX_TOP, true);
        gspWaitForVBlank();
    }
    fb = gfxGetFramebuffer(GFX_BOTTOM, GFX_LEFT, &w, &h);
    memset(fb, 0, (size_t)w * h * sizeof(u16));
    GSPGPU_FlushDataCache(fb, (u32)w * h * sizeof(u16));
    gfxScreenSwapBuffers(GFX_BOTTOM, false);   // commit the bottom configuration
    gspWaitForVBlank();
}

// Software brightness fades of the top screen, mirroring the GBA BLDY darken /
// NDS master-brightness transitions. Each step re-presents whatever is currently
// in g_backbuf at the new fade level and swaps it in, so the displayed image
// dims to black (fade_out) or rises from black (fade_in). The bottom screen is
// left at full brightness, matching the NDS backend.
#define FADE_STEP 3

void fade_out(void) {
    for (int f = 0; f <= 16; f += FADE_STEP) {
        g_fade = f; present_frame(); gfx3ds_finalize(); gspWaitForVBlank();
    }
    g_fade = 16; present_frame(); gfx3ds_finalize(); gspWaitForVBlank();
}

void fade_in(void) {
    for (int f = 16; f > 0; f -= FADE_STEP) {
        g_fade = f; present_frame(); gfx3ds_finalize(); gspWaitForVBlank();
    }
    g_fade = 0; present_frame(); gfx3ds_finalize(); gspWaitForVBlank();
}
