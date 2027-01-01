/* Standalone pixel oracle with the subset of DDI fields used by the hook. */
typedef unsigned int ULONG, ROP4;
typedef int LONG, BOOL;
#define APIENTRY
#define TRUE 1
#define DC_TRIVIAL 0
#define XO_TRIVIAL 1
#define STYPE_BITMAP 0
#define BMF_32BPP 6
typedef struct { LONG x,y; } POINTL;
typedef struct { LONG left,top,right,bottom; } RECTL;
typedef struct { ULONG iSolidColor; } BRUSHOBJ;
typedef struct { ULONG iDComplexity; } CLIPOBJ;
typedef struct { ULONG flXlate; } XLATEOBJ;
typedef struct { void *hSurfEng, *ScreenPtr; ULONG ScreenDelta, BitsPerPixel; } PDEV, *PPDEV;
typedef struct {
    void *dhpdev, *pvScan0, *hsurf;
    LONG iType, iBitmapFormat, lDelta;
    struct { LONG cx,cy; } sizlBitmap;
    ULONG cjBits;
} SURFOBJ;
static int punts;
static BOOL EngBitBlt(SURFOBJ *d, SURFOBJ *s, SURFOBJ *m, CLIPOBJ *c,
                      XLATEOBJ *x, RECTL *r, POINTL *o, POINTL *mo,
                      BRUSHOBJ *b, POINTL *bo, ROP4 rop)
{
    (void)d; (void)s; (void)m; (void)c; (void)x; (void)r; (void)o;
    (void)mo; (void)b; (void)bo; (void)rop;
    ++punts;
    return 0;
}
#include "dine_blt.h"
#define CHECK(v) do { if (!(v)) return __LINE__; } while (0)
int main(void)
{
    ULONG pixels[12*8], expected[12*8];
    PDEV dev = {pixels,pixels,48,32};
    SURFOBJ dst = {&dev,pixels,pixels,0,6,48,{10,8},sizeof(pixels)};
    CLIPOBJ clip = {0};
    XLATEOBJ xlate = {1};
    BRUSHOBJ brush = {0x12345678};
    RECTL rect = {1,1,7,5};
    POINTL origin = {0,0};
    int i,x,y,dx,dy,sx,sy;
    for (dy=0;dy<=4;dy++) for (dx=0;dx<=4;dx++)
    for (sy=0;sy<=4;sy++) for (sx=0;sx<=4;sx++)
    {
        int punt = dy==sy && dx>sx;
        for (i=0;i<96;i++) pixels[i]=expected[i]=(ULONG)i;
        rect.left=dx; rect.right=dx+6; rect.top=dy; rect.bottom=dy+4;
        origin.x=sx; origin.y=sy;
        punts=0;
        CHECK(DineBitBlt(&dst,&dst,0,&clip,&xlate,&rect,&origin,0,0,0,0xcccc)==!punt);
        CHECK(punts==punt);
        if (!punt) for (y=0;y<4;y++) for (x=0;x<6;x++)
            expected[(dy+y)*12+dx+x]=(ULONG)((sy+y)*12+sx+x);
        for (i=0;i<96;i++) CHECK(pixels[i]==expected[i]);
    }
    for (i=0;i<3;i++)
    {
        ULONG colors[]={0,0xffffffffU,0x12345678};
        ROP4 ops[]={0,0xffff,0xf0f0};
        CHECK(DineBitBlt(&dst,0,0,0,0,&rect,0,0,&brush,0,ops[i]));
        for (y=0;y<8;y++) for (x=0;x<12;x++)
            CHECK(pixels[y*12+x]==((y>=4 && x>=4 && x<10)?colors[i]:expected[y*12+x]));
    }
    clip.iDComplexity=1;
    CHECK(!DineBitBlt(&dst,0,0,&clip,0,&rect,0,0,0,0,0));
    rect.right=11;
    CHECK(!DineBitBlt(&dst,0,0,0,0,&rect,0,0,0,0,0));
    rect.right=10;
    origin.x=-1;
    CHECK(!DineBitBlt(&dst,&dst,0,0,0,&rect,&origin,0,0,0,0xcccc));
    dst.cjBits=4;
    CHECK(!DineBitBlt(&dst,0,0,0,0,&rect,0,0,0,0,0));
    CHECK(punts==4);
    return 0;
}
