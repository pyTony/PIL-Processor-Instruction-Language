#include <stdio.h>
#include <time.h>
#include <mmintrin.h>

#define V(n) _mm_set1_pi16(n)
#define ADD _mm_add_pi16
#define SUB _mm_sub_pi16
#define AND _mm_and_si64
#define GT _mm_cmpgt_pi16

static __m64 mul(__m64 a, __m64 b)
{
    return _mm_or_si64(_mm_slli_pi16(_mm_mulhi_pi16(a,b),4),
                       _mm_srli_pi16(_mm_mullo_pi16(a,b),12));
}

static unsigned short img[480][640];

static void render(void)
{
    for (int j=0; j<480; j++)
        for (int i=0; i<640; i+=4) {
            __m64 x=ADD(V(i*21-9216),_mm_set_pi16(63,42,21,0));
            __m64 y=V((j-240)*21), a=V(0), b=V(0), n=V(0), live=V(-1);
            for (int k=0; k<30; k++) {
                __m64 aa=mul(a,a), bb=mul(b,b);
                live=AND(live,AND(GT(a,V(-8192)),GT(V(8192),a)));
                live=AND(live,AND(GT(b,V(-8192)),GT(V(8192),b)));
                live=_mm_andnot_si64(GT(ADD(aa,bb),V(16384)),live);
                if (!_mm_cvtsi64_si32(_mm_packs_pi16(live,live))) break;
                n=SUB(n,live);
                __m64 ab=mul(a,b);
                b=ADD(ADD(ab,ab),y);
                a=ADD(SUB(aa,bb),x);
            }
            __builtin_memcpy(&img[j][i],&n,8);
        }
    _mm_empty();
}

int main(int argc, char **argv)
{
    clock_t start=clock();
    render();
    clock_t elapsed=clock()-start;
    unsigned sum=0;
    FILE *f=argc>1 ? fopen(argv[1],"wb") : NULL;
    if (argc>1 && !f) { perror(argv[1]); return 1; }
    if (f) fprintf(f,"P6\n640 480\n255\n");
    for (int j=0; j<480; j++)
        for (int i=0; i<640; i++) {
            int n=img[j][i], c=n==30 ? 0 : 1+n%15;
            sum+=n;
            if (f) for (int bit=4; bit; bit>>=1)
                fputc((c&8 ? 85:0)+(c&bit ? 170:0)
                      -(c==6 && bit==2 ? 85:0),f);
        }
    if (f && (ferror(f) || fclose(f))) return 1;
    printf("MMX 640x480 sum %u, %.3f CPU seconds\n",
           sum,(double)elapsed/CLOCKS_PER_SEC);
    return 0;
}
