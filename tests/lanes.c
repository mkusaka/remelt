typedef float Four __attribute__((vector_size(16)));
typedef double Two __attribute__((vector_size(16)));

void transform(Four *v) {
    Four x = v[0];
    Four y = v[1];
    Four a = x * (Four){1.25f, -0.5f, 4.0f, 0.25f};
    Four b = __builtin_shufflevector(y, x, 1, 0, 7, 6);
    v[0] = a + b;
    v[1] = -(x - y);
}
void ratios(Two *v) {
    Two x = v[0], y = v[1];
    v[0] = x / y;
    v[1] = (Two){y[0], x[1]};
}

void fused(Four *v) {
    Four x = v[0];
    Four y = v[1];
    v[0] = __builtin_elementwise_fma(x, y, x);
    v[1] = __builtin_elementwise_floor(__builtin_elementwise_abs(y));
}

typedef int Int4 __attribute__((vector_size(16)));
typedef unsigned UInt4 __attribute__((vector_size(16)));
typedef double Wide __attribute__((vector_size(32)));

void conversions(Four *v) {
    Int4 left = (Int4)v[0];
    UInt4 right = (UInt4)v[1];
    Wide a = __builtin_convertvector(left, Wide);
    Wide b = __builtin_convertvector(right, Wide);
    Wide c = __builtin_convertvector(v[0], Wide);
    v[0] = __builtin_convertvector(a - b, Four);
    v[1] = __builtin_convertvector(c + b, Four);
}

void to_integers(Four *v) {
    v[0] = (Four)__builtin_convertvector(v[0], Int4);
    v[1] = (Four)__builtin_convertvector(v[1], UInt4);
}
