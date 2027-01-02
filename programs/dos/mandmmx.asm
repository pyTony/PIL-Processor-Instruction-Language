; MANDMMX.COM - MANDVGA with the iteration done in MMX: four pixels at a
; time in 16-bit lanes, the same 4.12 arithmetic and the same pixel drawing,
; so the picture is identical. Needs a Pentium MMX or later.
; Assemble with -dNODRAW to time the computation without the VGA writes.
        cpu p2                  ; MMX
        org 100h
MAXIT   equ 30
ONE     equ 4096
STEP    equ 21                  ; 3.25/640 in 4.12, the same on both axes
        cld
        mov ax,0012h
        int 10h
        mov ax,0a000h
        mov es,ax
        mov dx,3ceh
        mov ax,0205h            ; graphics mode register: write mode 2
        out dx,ax
        mov word [cy],-(240*STEP)
        mov word [line],0       ; offset of the row in video memory
        emms
        xor ah,ah               ; BIOS tick count (18.2 per second)
        int 1ah
        mov [t0],dx
.row:   mov word [cx_],-(9*ONE/4)
        mov word [xp],0
        movd mm7,[cy]
        punpcklwd mm7,mm7
        punpckldq mm7,mm7
        movq [cyv],mm7
.pt:    call point4             ; counts of 4 pixels in [cnt]
%ifndef NODRAW
        xor si,si
.px:    mov bx,[si+cnt]
        mov al,[bx+colours]
        mov [col],al
        mov bx,[xp]
        mov cl,bl
        and cl,7
        mov ah,80h
        shr ah,cl               ; the pixel in its byte
        mov al,8                ; bit mask register
        mov dx,3ceh
        out dx,ax
        mov di,[line]
        mov cl,3
        shr bx,cl
        add di,bx
        mov al,[es:di]          ; load the latches
        mov al,[col]
        mov [es:di],al
        inc word [xp]
        add si,2
        cmp si,8
        jb .px
%else
        add word [xp],4
%endif
        add word [cx_],4*STEP
        cmp word [xp],640
        jb .pt
        add word [cy],STEP
        add word [line],80
        cmp word [line],80*480
        jb .row
        xor ah,ah
        int 1ah
        sub dx,[t0]
        mov [ticks],dx
        mov dx,3ceh
        mov ax,0ff08h           ; bit mask FFh
        out dx,ax
        mov ax,0005h            ; write mode 0
        out dx,ax
        mov ah,2                ; cursor to row 29, column 0
        xor bh,bh
        mov dx,1d00h
        int 10h
        mov dx,caption
        mov ah,9
        int 21h
        mov ax,[ticks]          ; print the ticks in decimal
        mov bx,10
        xor cx,cx
.dig:   xor dx,dx
        div bx
        push dx
        inc cx
        test ax,ax
        jnz .dig
.put:   pop dx
        add dl,'0'
        mov ah,2
        int 21h
        loop .put
        xor ah,ah
        int 16h
        emms                    ; give the FPU registers back
        mov ax,0003h
        int 10h
        mov ax,4c00h
        int 21h

; Iteration counts of the points (cx_ + 0..3 * STEP, cy) into [cnt].
; mm0 zr, mm1 zi, mm2 counts, mm3 lanes still iterating, mm4 x,
; mm5 zr^2, mm6 zi^2, mm7 scratch. The 4.12 product is bits 12..27:
; (high word << 4) | (low word >> 12), as in the scalar fix routine.
point4: movd mm4,[cx_]           ; cx_ is followed by xp: only the low
        punpcklwd mm4,mm4       ; word is used after the broadcast
        punpckldq mm4,mm4
        paddw mm4,[xofs]
        pxor mm0,mm0
        pxor mm1,mm1
        pxor mm2,mm2
        pcmpeqw mm3,mm3
        mov bp,MAXIT
.it:    movq mm5,mm0            ; zr^2
        movq mm7,mm0
        pmulhw mm5,mm0
        pmullw mm7,mm0
        psllw mm5,4
        psrlw mm7,12
        por mm5,mm7
        movq mm6,mm1            ; zi^2
        movq mm7,mm1
        pmulhw mm6,mm1
        pmullw mm7,mm1
        psllw mm6,4
        psrlw mm7,12
        por mm6,mm7
        movq mm7,mm0            ; zr > -2
        pcmpgtw mm7,[neglim]
        pand mm3,mm7
        movq mm7,[lim]          ; zr < 2
        pcmpgtw mm7,mm0
        pand mm3,mm7
        movq mm7,mm1            ; zi > -2
        pcmpgtw mm7,[neglim]
        pand mm3,mm7
        movq mm7,[lim]          ; zi < 2
        pcmpgtw mm7,mm1
        pand mm3,mm7
        movq mm7,mm5            ; drop lanes with |z|^2 > 4
        paddw mm7,mm6
        pcmpgtw mm7,[four]
        pandn mm7,mm3
        movq mm3,mm7
        packsswb mm7,mm7        ; any lane left?
        movd eax,mm7
        test eax,eax
        jz .done
        psubw mm2,mm3           ; mask is -1: count the live lanes
        movq mm7,mm0
        pmulhw mm0,mm1          ; zr zi (old zr is no longer needed)
        pmullw mm7,mm1
        psllw mm0,4
        psrlw mm7,12
        por mm0,mm7
        paddw mm0,mm0
        paddw mm0,[cyv]         ; new zi = 2 zr zi + y
        movq mm1,mm0
        psubw mm5,mm6
        paddw mm5,mm4           ; new zr = zr^2 - zi^2 + x
        movq mm0,mm5
        dec bp
        jnz .it
.done:  movq [cnt],mm2
        ret

caption db 'VGA 640x480 Mandelbrot  ticks: $'
cy      dw 0
cx_     dw 0
xp      dw 0
line    dw 0
col     db 0
t0      dw 0
ticks   dw 0
; colour by iteration count: 1 + n mod 15, and 0 for n = MAXIT (inside)
colours db 1,2,3,4,5,6,7,8,9,10,11,12,13,14,15
        db 1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,0
        align 8
xofs    dw 0,STEP,2*STEP,3*STEP
lim     times 4 dw 2*ONE
neglim  times 4 dw -2*ONE
four    times 4 dw 4*ONE
cyv     times 4 dw 0
cnt     times 4 dw 0
