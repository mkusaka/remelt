// Compare calls through a live staging handle with separate native objects.
// Host-to-stage transfers are timed independently of the guest invocation.
#define _POSIX_C_SOURCE 200809L
#include "remelt.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>
#include <time.h>

void *musl_memmove(void *, const void *, size_t);
int musl_memcmp(const void *, const void *, size_t);
int musl_strncmp(const char *, const char *, size_t);

static unsigned char input[4096], bytes[4096], expected[4096];
static volatile uint64_t sink;

static uint64_t now(void) {
    struct timespec t;
    assert(clock_gettime(CLOCK_THREAD_CPUTIME_ID, &t) == 0);
    return (uint64_t)t.tv_sec * 1000000000 + t.tv_nsec;
}

enum mode {
    CMP_NATIVE, CMP_GUEST, STR_NATIVE, STR_GUEST,
    COPY_NATIVE, COPY_GUEST, MOVE_NATIVE, MOVE_GUEST,
    IN_OUT, MODES
};

static void benchmark(unsigned n, unsigned size) {
    const uint64_t id = remelt_buffer_new(size), fuel = 1000000;
    assert(id && n > 0 && n * 2 <= size && size <= sizeof input);
    for (unsigned i = 0; i < size; ++i) input[i] = 1 + ((i % n) * 71) % 251;

    // Discard the warm-up. Rotate timing order to vary each mode's neighbors.
    for (unsigned round = 0; round <= 7; ++round) {
        for (unsigned m = 0; m < MODES; ++m) {
            unsigned mode = (m + round) % MODES;
            int guest = mode % 2;
            unsigned iters = guest ? (n == 64 ? 2048 : 128) : (n == 64 ? 200000 : 20000);
            if (mode == IN_OUT) iters = 100000 / size + 64;
            unsigned dst = 0;
            if (mode == COPY_NATIVE || mode == COPY_GUEST) dst = n;
            if (mode == MOVE_NATIVE || mode == MOVE_GUEST) dst = 1;
            memcpy(bytes, input, size);
            assert(remelt_buffer_copy_in(id, 0, input, size) == REMELT_OK);
            uint64_t sum = 0;
            uint64_t start = now();
            for (unsigned i = 0; i < iters; ++i) {
                unsigned a = (i & 1) * n, b = n - a;
                switch (mode) {
                case CMP_NATIVE:
                    sum += musl_memcmp(bytes + a, bytes + b, n);
                    break;
                case CMP_GUEST: {
                    struct remelt_result_memcmp r = remelt_region_call_memcmp(fuel, id, a, b, n);
                    assert(r.status == REMELT_OK);
                    sum += r.value;
                    break;
                }
                case STR_NATIVE:
                    sum += musl_strncmp((char *)bytes + a, (char *)bytes + b, n);
                    break;
                case STR_GUEST: {
                    struct remelt_result_strncmp r = remelt_region_call_strncmp(fuel, id, a, b, n);
                    assert(r.status == REMELT_OK);
                    sum += r.value;
                    break;
                }
                case COPY_NATIVE:
                case MOVE_NATIVE:
                    sum += (unsigned char *)musl_memmove(bytes + dst, bytes, n) - bytes;
                    break;
                case COPY_GUEST:
                case MOVE_GUEST: {
                    struct remelt_result_memmove r = remelt_region_call_memmove(fuel, id, dst, 0, n);
                    assert(r.status == REMELT_OK);
                    sum += r.value;
                    break;
                }
                case IN_OUT:
                    assert(remelt_buffer_copy_in(id, 0, input, size) == REMELT_OK);
                    assert(remelt_buffer_copy_out(id, 0, bytes, size) == REMELT_OK);
                    break;
                }
            }
            uint64_t elapsed = now() - start;
            sink = sum;
            assert(sum == (uint64_t)iters * dst);
            if (guest) assert(remelt_buffer_copy_out(id, 0, bytes, size) == REMELT_OK);
            memcpy(expected, input, size);
            if (dst) {
                for (unsigned i = 0; i < iters; ++i) memmove(expected + dst, expected, n);
            }
            assert(memcmp(expected, bytes, size) == 0);
            if (round) printf("%u %u %u %.2f\n", n, size, mode, (double)elapsed / iters);
        }
    }
    assert(remelt_buffer_free(id) == REMELT_OK);
}

int main(void) {
    benchmark(64, 128);
    benchmark(64, 4096);
    benchmark(1024, 2048);
}
