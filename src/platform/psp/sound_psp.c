#include <pspkernel.h>
#include <pspaudio.h>
#include <stdlib.h>
#include "sound.h"
#include "gd_sound.h"

// Sony PSP sound backend. Unlike the DS/3DS, where queuing a sample to the audio
// hardware returns immediately and playback runs on its own, the PSP's audio
// output calls (sceAudioSRCOutputBlocking) block the calling thread until the
// chunk has been consumed. So a dedicated worker thread owns playback: the game
// thread just signals a semaphore on a crash (sound_play_crash), and the worker streams
// the Wilhelm scream through the sample-rate-converter channel, which resamples
// our SOUND_SAMPLE_RATE clip up to the PSP's 44.1 kHz output.
//
// The clip is converted once at init from signed 8-bit mono to the 16-bit stereo
// frames sceAudioSRCOutputBlocking expects, padded up to a whole number of output
// chunks so the final Output call never reads past the buffer. If anything in the
// bring-up fails the backend silently disables itself (the SFX is non-essential),
// mirroring the 3DS backend.

#define CHUNK 1024                                  // frames per SRC output call (multiple of 64)
#define FRAMES (((WILHELM_LEN + CHUNK - 1) / CHUNK) * CHUNK)  // clip rounded up to whole chunks

// Input rate handed to the sample-rate converter. The clip is sampled at
// SOUND_SAMPLE_RATE (16384 Hz, a GBA-timer-friendly power of two), but the PSP's
// SRC channel only accepts a fixed set of standard rates — 8000/11025/12000/
// 16000/22050/24000/32000/44100/48000 — and rejects 16384, which made
// sceAudioSRCChReserve fail and left the crash SFX silent. 16000 is the nearest
// supported rate; the resulting ~2.4% pitch shift on a one-shot scream is inaudible.
#define PSP_SRC_RATE 16000

static short* g_clip;           // 16-bit stereo, SOUND_SAMPLE_RATE, FRAMES frames (zero-padded tail)
static SceUID g_play_sema;      // signalled by sound_play_crash, waited on by the worker (max 1)
static int g_ok;                // 1 once the clip and worker thread are ready

static int audio_thread(SceSize args, void* argp) {
    (void)args; (void)argp;

    // Reserve the SRC channel once for the life of the program (the hardware
    // converts our PSP_SRC_RATE clip up to its native 44.1 kHz output). Reserving
    // per playback and releasing afterwards fails on the *second* reserve, so only
    // the first crash ever played — keep the one channel held instead. If even the
    // first reserve fails, give up quietly (the SFX is non-essential).
    if (sceAudioSRCChReserve(CHUNK, PSP_SRC_RATE, 2) < 0) return 0;

    for (;;) {
        // Sleep until a play request: the thread is blocked (not polling) while
        // no crash is playing, so it costs nothing between crashes.
        if (sceKernelWaitSema(g_play_sema, 1, NULL) < 0) return 0;

        // Stream the clip; the channel stays reserved and simply goes idle (silent)
        // between crashes, ready for the next one.
        for (int frame = 0; frame < FRAMES; frame += CHUNK)
            sceAudioSRCOutputBlocking(PSP_AUDIO_VOLUME_MAX, g_clip + frame * 2);
    }
    return 0;
}

void sound_init(void) {
    // Convert the clip to padded 16-bit stereo once. wilhelm_pcm is signed 8-bit
    // mono at SOUND_SAMPLE_RATE; widen each sample to 16-bit (<<8) and duplicate it
    // to both channels. Frames beyond WILHELM_LEN stay zero (silence padding).
    g_clip = (short*)calloc(FRAMES * 2, sizeof(short));
    if (!g_clip) { g_ok = 0; return; }
    for (int i = 0; i < WILHELM_LEN; i++) {
        short s = (short)((int)wilhelm_pcm[i] << 8);
        g_clip[i * 2]     = s;
        g_clip[i * 2 + 1] = s;
    }

    g_play_sema = sceKernelCreateSema("crash_sfx", 0, 0, 1, NULL);
    if (g_play_sema < 0) { free(g_clip); g_clip = 0; g_ok = 0; return; }

    int thid = sceKernelCreateThread("audio_thread", audio_thread, 0x12, 0x1000, 0, 0);
    if (thid < 0) {
        sceKernelDeleteSema(g_play_sema);
        free(g_clip); g_clip = 0; g_ok = 0; return;
    }
    sceKernelStartThread(thid, 0, 0);
    g_ok = 1;
}

void sound_play_crash(void) {
    // Wake the worker, which plays the clip from the start. A crash hold (~2 s) is
    // longer than the clip (~1 s), so playback always finishes before the next
    // crash could retrigger it. The semaphore's max of 1 drops duplicate requests.
    if (g_ok) sceKernelSignalSema(g_play_sema, 1);
}

void sound_tick(void) {
    // Nothing to do: the worker thread owns playback once the flag is raised.
}
