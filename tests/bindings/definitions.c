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
int32_t last(const int32_t *p, size_t count) {
    if (!p || !count || count > 8) return -1;
    return p[count - 1];
}
Point *translate(Point *data, size_t count, PointSource delta) {
    if (!data || !count || !delta) return NULL;
    Point *target = &data[count - 1];
    target->x += delta->y;
    target->y += delta->x;
    return target;
}
Point *alias_start(Point *data, const unsigned char *prefix) {
    data->x += prefix[0];
    return data;
}
uint8_t *edge(uint8_t *left, uint8_t *right, int select_right) {
    left[0] = 23;
    return select_right ? right : left + 1;
}
