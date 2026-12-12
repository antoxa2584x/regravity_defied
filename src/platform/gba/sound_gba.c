#include "gba.h"
#include "sound.h"
#include "gd_sound.h"

// DirectSound A streams the clip through its FIFO: DMA1 refills the FIFO on
// demand and Timer 1 overflows once per output sample to clock it. Timer 2,
// cascaded off Timer 1, counts the samples played and raises an interrupt after
// STOP_AFTER of them; the IRQ handler (crt0.s) then stops the DMA and both
// timers. Ending playback in hardware rather than from the frame loop matters:
// a long frame (a fade, a slow solver step) used to let the DMA run past the
// clip into unrelated ROM data — a burst of loud noise.
//
// STOP_AFTER lands midway into the trailing-silence guard at the end of the
// buffer (see gd_sound.h), so the DAC has settled at zero (no pop) and the DMA,
// which reads a few words ahead of playback, never leaves the buffer.
#define GUARD_LEN  ((int)sizeof(wilhelm_pcm) - WILHELM_LEN)
#define STOP_AFTER (WILHELM_LEN + GUARD_LEN / 2)

void sound_init(void) {
    REG_SOUNDBIAS  = 0x0200;   // default output bias
    REG_SOUNDCNT_X = 0x0080;   // master sound enable (must precede CNT_H writes)
    // DirectSound A: 100% volume, output to both speakers, clocked by Timer 1.
    REG_SOUNDCNT_H = 0x0004 | 0x0100 | 0x0200 | 0x0400;
    REG_IE |= IRQ_TIMER2;      // end-of-clip interrupt (IME is on: platform_init)
}

void sound_play_crash(void) {
    // Stop any current playback and rewind to the start of the sample.
    REG_DMA1CNT_H  = 0;
    REG_TM1CNT_H   = 0;
    REG_TM2CNT_H   = 0;
    REG_SOUNDCNT_H |= 0x0800;  // reset FIFO A (auto-clears)

    REG_DMA1SAD   = (uint32_t)wilhelm_pcm;
    REG_DMA1DAD   = REG_FIFO_A;
    REG_DMA1CNT_H = DMA_SOUND_FIFO;   // wait for FIFO requests, 4 words each

    // Sample counter first (it counts Timer 1 overflows), then the sample clock.
    REG_TM2CNT_L = 65536 - STOP_AFTER;
    REG_TM2CNT_H = TM_ENABLE | TM_CASCADE | TM_IRQ;
    REG_TM1CNT_L = 65536 - (16777216 / SOUND_SAMPLE_RATE);
    REG_TM1CNT_H = TM_ENABLE;         // prescaler /1 (counts CPU cycles)
}

void sound_tick(void) {
    // Nothing to do: playback ends in hardware (Timer 2 IRQ, see above).
}
