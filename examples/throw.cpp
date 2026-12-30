static __attribute__((noinline)) int adjust(int x) {
    if (x < 0) throw x;
    return x / 2;
}

extern "C" int recover(int x) {
    try {
        return adjust(x);
    } catch (int value) {
        return ~value;
    }
}
