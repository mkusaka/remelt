typedef unsigned char v8 __attribute__((ext_vector_type(8)));
unsigned long lanes(unsigned long word, unsigned char index, unsigned char peek, unsigned char x) {
    union { v8 v; unsigned long bits; } u = {.bits = word};
    u.v[index & 7] = x;
    unsigned char y = u.v[peek & 7];
    return u.bits ^ ((unsigned long)y << 32);
}
