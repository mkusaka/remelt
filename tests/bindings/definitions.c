#include "host_types.h"
int32_t probe(unsigned int seed, const uint8_t *p, uint64_t len) {
    return p && len ? (int32_t)(seed + p[len-1]) : -7;
}
void modify(uint8_t *p, size_t n) {
    if (n) p[0] = 12;
}
mydst move_bytes(mydst dst, mysrc src, my_size n) {
    return __builtin_memmove(dst, src, n);
}
const void *find(const char *buf, int key, size_t l) {
    return __builtin_memchr(buf, key, l);
}
float square(float x) { return x*x; }
signed char neg(signed char x) { return -x; }
int mix(unsigned long long a, long b) { return (int)(a+b); }
uint32_t fixed(const int32_t v[static 8]) { return v[7]; }
void flag(_Bool set) { (void)set; }
