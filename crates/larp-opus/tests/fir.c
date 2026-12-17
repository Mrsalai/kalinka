// From third-party/opus-1.5.2, compile with
// cc -O2 -msse2 -Iinclude -Icelt -Isilk ../../crates/larp-opus/tests/fir.c silk/resampler_rom.c silk/resampler_private_up2_HQ.c -o /tmp/test-fir
#define OPUS_BUILD
#define USE_ALLOCA
#include <stdio.h>
#include <string.h>
#include <time.h>

// Build both paths in the same translation unit under identical compiler flags.
#define silk_resampler_private_IIR_FIR scalar
#define silk_resampler_private_IIR_FIR_INTERPOL scalar_interpol
#include "resampler_private_IIR_FIR.c"
#undef silk_resampler_private_IIR_FIR
#undef silk_resampler_private_IIR_FIR_INTERPOL
#define OPUS_X86_PRESUME_SSE2
#include "resampler_private_IIR_FIR.c"

typedef void (*filter)(void *, opus_int16 *, const opus_int16 *, opus_int32);

// Time the whole upsampling block, including the IIR and coefficient setup.
static double bench(filter f, silk_resampler_state_struct state, const opus_int16 *in) {
    opus_int16 out[960];
    volatile int checksum = 0;
    clock_t start = clock();
    for (int i = 0; i < 10000; i++) {
        f(&state, out, in, state.batchSize * 2);
        checksum ^= out[i % 960];
    }
    return (double)(clock() - start) * 1e9 / (CLOCKS_PER_SEC * 10000.0);
}

int main(int argc, char **argv) {
    unsigned seed = 1;
    opus_int16 samples[9], pcm[12];
    for (int trial = 0; trial < 10000; ++trial) {
        for (int i = 0; i < 9; ++i) {
            seed = seed * 1664525u + 1013904223u;
            samples[i] = trial < 256 ? ((trial >> (i & 7)) & 1 ? 32767 : -32768) : (opus_int16)(seed >> 16);
        }
        opus_int16 *x = samples + (trial & 1);
        // ceil(65536/12) visits all twelve phases with the same sample window.
        if (silk_resampler_private_IIR_FIR_INTERPOL(pcm, x, 65536, 5462) != pcm + 12) return 1;
        for (int phase = 0; phase < 12; ++phase) {
            int sum = 0;
            for (int k = 0; k < 4; ++k) {
                sum += x[k] * silk_resampler_frac_FIR_12[phase][k];
                sum += x[7-k] * silk_resampler_frac_FIR_12[11-phase][k];
            }
            if (pcm[phase] != silk_SAT16(silk_RSHIFT_ROUND(sum, 15))) return 2;
        }
    }
    // 20 ms packets, two 10 ms blocks per call, carrying state across calls.
    for (int rate = 8; rate <= 16; rate += 4) {
        silk_resampler_state_struct a = {0};
        a.batchSize = 10 * rate;
        a.invRatio_Q16 = (2 * rate * 65536 + 47) / 48;
        silk_resampler_state_struct b = a;
        opus_int16 in[320], ref[960], out[960];
        for (int packet = 0; packet < 500; packet++) {
            for (int i = 0; i < rate * 20; i++) {
                seed = seed * 1664525u + 1013904223u;
                in[i] = (opus_int16)(seed >> 16);
            }
            scalar(&a, ref, in, rate * 20);
            silk_resampler_private_IIR_FIR(&b, out, in, rate * 20);
            if (memcmp(out, ref, sizeof(out)) || memcmp(a.sIIR, b.sIIR, sizeof(a.sIIR)) ||
                memcmp(a.sFIR.i16, b.sFIR.i16, sizeof(a.sFIR.i16))) return 3;
        }
        if (argc == 2 && !strcmp(argv[1], "--bench")) {
            for (int i = 0; i < 10; i++) {
                filter simd = silk_resampler_private_IIR_FIR;
                double first = bench(i % 2 ? simd : scalar, a, in);
                double second = bench(i % 2 ? scalar : simd, a, in);
                printf("%d %.0f %.0f\n", rate, i % 2 ? second : first, i % 2 ? first : second);
            }
        }
    }
    return 0;
}
