#include "host_types.h"
#include <assert.h>
#include <string.h>
#include <stdio.h>
int main(void) {
    uint8_t bytes[17]={0};
    const uint8_t src[17]={5,4,3,2,1};
    for(unsigned i=0; i<=255; i++) {
        bytes[16]=i;
        assert(probe(1, bytes, 17)==1+(int)i);
        assert(probe(1, NULL, 17)==-7);
        assert(neg((signed char)i)==(signed char)(-i));
        assert(mix(i,-1)==(int)i-1);
        assert(square(i)==(float)(i*i));
    }
    flag(1);
    modify(bytes,sizeof bytes);
    assert(bytes[0]==12);
    assert(move_bytes(bytes,src,17)==bytes && !memcmp(bytes,src,17));
    assert(find((const char *)bytes, 1, 17)==bytes+4);
    assert(find((const char *)bytes, 99,17)==NULL);
    const int32_t nums[8]={1,2,3,4,5,6,7,8};
    assert(fixed(nums)==8);
    for(unsigned a=0;a<17;a++) for(unsigned b=0;b<17;b++) {
        uint8_t u[17],v[17];
        for(unsigned j=0;j<17;++j) u[j]=v[j]=(uint8_t)(j*7);
        size_t n = 17-(a>b ? a : b);
        assert(move_bytes(u+a,u+b,n)==u+a);
        memmove(v+a,v+b,n);
        assert(!memcmp(u,v,17));
    }
    puts("native prototypes matched");
}
