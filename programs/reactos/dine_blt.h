/* SPDX-License-Identifier: GPL-2.0-or-later
 * Included once after framebuf.h. Use PIL's page-bounded REP paths through
 * the ordinary VBEMP mapping. No private physical addresses or new IOCTLs.
 */
#if !defined(__GNUC__) || (!defined(__i386__) && !defined(__x86_64__))
#error This experimental framebuf extension requires x86 GNU inline assembly
#endif

static BOOL APIENTRY
DineBitBlt(SURFOBJ *dst, SURFOBJ *src, SURFOBJ *mask, CLIPOBJ *clip,
           XLATEOBJ *xlate, RECTL *rect, POINTL *origin, POINTL *maskOrigin,
           BRUSHOBJ *brush, POINTL *brushOrigin, ROP4 rop)
{
    LONG width, height, row, step, end;
    ULONG color = 0;
    BOOL copy = rop == 0xcccc;
    PPDEV dev;

    /* Source-only hooks can also receive a system bitmap destination. */
    if (!dst || !dst->dhpdev || !dst->pvScan0 || !rect || mask ||
        (clip && clip->iDComplexity != DC_TRIVIAL) ||
        (xlate && !(xlate->flXlate & XO_TRIVIAL)) ||
        dst->iType != STYPE_BITMAP || dst->iBitmapFormat != BMF_32BPP ||
        dst->lDelta <= 0 || (dst->lDelta & 3) ||
        dst->sizlBitmap.cx <= 0 || dst->sizlBitmap.cy <= 0 ||
        dst->sizlBitmap.cx > dst->lDelta / 4 ||
        (ULONG)dst->sizlBitmap.cy > dst->cjBits / (ULONG)dst->lDelta ||
        rect->left < 0 || rect->top < 0 ||
        rect->right > dst->sizlBitmap.cx || rect->bottom > dst->sizlBitmap.cy ||
        rect->right <= rect->left || rect->bottom <= rect->top)
        goto fallback;

    /* Only dereference a PDEV belonging to this driver's destination.
     * A source hook with a foreign destination must go straight to GDI. */
    if (src && src != dst)
        goto fallback;
    dev = (PPDEV)dst->dhpdev;
    if (dev->hSurfEng != dst->hsurf || dev->ScreenPtr != dst->pvScan0 ||
        dev->ScreenDelta != (ULONG)dst->lDelta || dev->BitsPerPixel != 32)
        goto fallback;

    width = rect->right - rect->left;
    height = rect->bottom - rect->top;
    row = 0;
    step = 1;
    end = height;
    if (copy)
    {
        if (src != dst || !origin || origin->x < 0 || origin->y < 0 ||
            origin->x > dst->sizlBitmap.cx - width ||
            origin->y > dst->sizlBitmap.cy - height)
            goto fallback;
        /* Rightward same-row overlap would propagate the first pixels. */
        if (origin->y == rect->top && origin->x < rect->left &&
            rect->left - origin->x < width)
            goto fallback;
        if (rect->top > origin->y)
        {
            row = height - 1;
            step = -1;
            end = -1;
        }
    }
    else if (rop == 0xf0f0 && brush && brush->iSolidColor != 0xffffffffU)
        color = brush->iSolidColor;
    else if (rop == 0xffff)
        color = 0xffffffffU;
    else if (rop != 0)
        goto fallback;

    for (; row != end; row += step)
    {
        ULONG count = (ULONG)width;
        ULONG stride = (ULONG)dst->lDelta / 4;
        ULONG *out = (ULONG *)dst->pvScan0 + (ULONG)(rect->top + row) * stride + rect->left;
        if (copy)
        {
            ULONG *in = (ULONG *)dst->pvScan0 + (ULONG)(origin->y + row) * stride + origin->x;
            __asm__ volatile ("cld; rep movsl" : "+D"(out), "+S"(in), "+c"(count) : : "memory", "cc");
        }
        else
            __asm__ volatile ("cld; rep stosl" : "+D"(out), "+c"(count) : "a"(color) : "memory", "cc");
    }
    return TRUE;

fallback:
    return EngBitBlt(dst, src, mask, clip, xlate, rect, origin, maskOrigin,
                     brush, brushOrigin, rop);
}
