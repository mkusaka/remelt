#ifndef HOST_TYPES_H
#define HOST_TYPES_H
#include <stdint.h>
#include <stddef.h>
typedef unsigned long my_size;
typedef const uint8_t *mysrc;
typedef uint8_t *mydst;
int32_t probe(unsigned int seed, const uint8_t *p, uint64_t len);
void modify(const mydst p, size_t n);
mydst move_bytes(const mydst dst, const mysrc src, my_size n);
const void *find(const char *buf, int key, size_t l);
float square(float x);
signed char neg(signed char x);
int mix(unsigned long long, long);
uint32_t fixed(const int32_t v[static 8]);
int32_t last(const int32_t *p, size_t count);
typedef struct { int32_t x, y; } Point;
typedef const Point *PointSource;
Point *translate(Point *data, size_t count, PointSource delta);
Point *alias_start(Point *data, const unsigned char *prefix);
uint8_t *edge(uint8_t *left, uint8_t *right, int select_right);
void flag(_Bool set);
#endif
