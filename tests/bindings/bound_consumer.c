#include "host_types.h"
#include <assert.h>
#include <string.h>
#include <stdio.h>
#include <signal.h>
#include <stdlib.h>
static void expected_abort(int sig) { _Exit(sig == SIGABRT ? 77 : 78); }
int main(int argc, char **argv) {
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
    uint8_t adjacent[2] = {1,2};
    assert(edge(adjacent,adjacent+1,0)==adjacent+1 && adjacent[0]==23);
    if (argc > 1) {
        if (signal(SIGABRT, expected_abort) == SIG_ERR) return 79;
        if (!strcmp(argv[1],"origin")) return edge(adjacent,adjacent+1,1)==adjacent+1 ? 0 : 1;
        return last(nums, SIZE_MAX / sizeof *nums + 1);
    }
    Point overlap[2] = {{1,0x01000000}, {2,3}};
    const unsigned char *prefix = (const unsigned char *)&overlap + sizeof overlap[0] - 1;
    int expected = overlap[1].x + prefix[0];
    assert(alias_start(overlap+1,prefix)==overlap+1);
    assert(overlap[1].x == expected);
    Point points[3] = {{1,2}, {3,4}, {5,6}};
    const Point delta = {10,20};
    assert(translate(NULL,3,&delta)==NULL);
    assert(translate(points,3,NULL)==NULL);
    assert(translate(points,3,&delta)==&points[2]);
    assert(points[2].x==25 && points[2].y==16);
    assert(translate(points,2,&points[1])==&points[1]);
    assert(points[1].x==7 && points[1].y==11);
    assert(points[0].x==1 && points[0].y==2);
    assert(fixed(nums)==8);
    assert(last(NULL,SIZE_MAX)==-1);
    assert(last(nums,0)==-1);
    for (size_t n=1; n<=8; ++n) assert(last(nums,n)==(int32_t)n);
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
