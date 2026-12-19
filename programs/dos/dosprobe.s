/* DOS compatibility probe: run unchanged in PILdos, booted DOS and Win95.
 * No disk modifications or resident code; prints raw AX/BX/CX/DX/FLAGS
 * in hexadecimal. Exit 1 for a failure of a standard DOS contract.
 */
.code16
.intel_syntax noprefix
.global _start
.text
_start:
    push cs
    pop ds
    mov dx,offset title
    call puts
    mov dx,offset ver_msg
    call puts
    mov ax,0x3000
    xor bx,bx
    xor cx,cx
    xor dx,dx
    int 0x21
    call save_result
    call print_result
    mov dx,offset close_msg
    call puts
    mov ax,0x3e00
    mov bx,0xffff
    int 0x21
    call save_result
    /* AH59 must immediately follow the failing DOS call, before output. */
    mov ax,0x5900
    xor bx,bx
    int 0x21
    pushf
    pop word ptr [extended+8]
    mov [extended],ax
    mov [extended+2],bx
    mov [extended+4],cx
    mov [extended+6],dx
    test word ptr [result+8],1
    jz bad_close
    cmp word ptr [result],6
    je close_ok
bad_close:
    mov byte ptr [failed],1
close_ok:
    call print_result
    mov dx,offset ext_msg
    call puts
    mov si,offset extended
    mov di,offset result
    push ds
    pop es
    mov cx,5
    cld
    rep movsw
    cmp word ptr [result],6
    je ext_ok
    mov byte ptr [failed],1
ext_ok:
    call print_result
    # Move the stack into our retained PSP block before AH4Ah.
    # This utility has no outstanding CALL frames at this point.
    mov sp,offset stack_top
    push ds
    pop es
    mov bx,offset stack_top
    add bx,15
    mov cl,4
    shr bx,cl
    mov ah,0x4a
    int 0x21
    jnc resized
    mov byte ptr [failed],1
resized:
    mov dx,offset mem_msg
    call puts
    mov ax,0x4800
    mov bx,0xffff
    int 0x21
    call save_result
    test word ptr [result+8],1
    jnz mem_failed_expected
    /* Do not leak memory even on an unexpected success. */
    mov es,ax
    mov ah,0x49
    int 0x21
    jmp bad_mem
mem_failed_expected:
    cmp word ptr [result],8
    je mem_ok
bad_mem:
    mov byte ptr [failed],1
mem_ok:
    call print_result
    mov dx,offset alloc_msg
    call puts
    mov ax,0x4800
    mov bx,1
    int 0x21
    call save_result
    test word ptr [result+8],1
    jnz bad_alloc
    mov es,ax
    mov ah,0x49
    int 0x21
    jnc alloc_ok
bad_alloc:
    mov byte ptr [failed],1
alloc_ok:
    call print_result
    mov dx,offset win_msg
    call puts
    mov ax,0x1600
    xor bx,bx
    xor cx,cx
    xor dx,dx
    int 0x2f
    call save_result
    call print_result
    mov dx,offset done_msg
    call puts
    mov al,[failed]
    mov ah,0x4c
    int 0x21

/* MOV and CALL do not alter flags; take the snapshot before any output. */
save_result:
    pushf
    pop word ptr [result+8]
    mov [result],ax
    mov [result+2],bx
    mov [result+4],cx
    mov [result+6],dx
    ret
print_result:
    mov si,offset result
    mov cx,5
print_loop:
    lodsw
    call hexword
    mov dl,' '
    mov ah,2
    int 0x21
    loop print_loop
    mov dx,offset nl
    call puts
    ret
puts:
    mov ah,9
    int 0x21
    ret
hexword:
    push bx
    push cx
    mov bx,ax
    mov cx,4
hex_loop:
    rol bx,4
    mov dl,bl
    and dl,15
    add dl,'0'
    cmp dl,'9'
    jbe digit
    add dl,7
digit:
    mov ah,2
    int 0x21
    loop hex_loop
    pop cx
    pop bx
    ret

title: .ascii "DOSPROBE: fields AX BX CX DX FLAGS (hex); flags bit 0 = carry\r\n$"
ver_msg: .ascii "INT21 AH30 DOS version: $"
close_msg: .ascii "INT21 AH3E invalid handle (CF=1 AX=0006): $"
ext_msg: .ascii "INT21 AH59 extended error (AX=0006): $"
mem_msg: .ascii "INT21 AH48 max request (CF=1 AX=0008 BX=largest): $"
alloc_msg: .ascii "INT21 AH48 one paragraph (then AH49 free): $"
win_msg: .ascii "INT2F AX1600 Windows enhanced-mode query: $"
done_msg: .ascii "DOSPROBE complete (exit 0=contract checks pass, 1=fail)\r\n$"
nl: .ascii "\r\n$"
failed: .byte 0
result: .space 10
extended: .space 10

.balign 16
.space 2048
stack_top:
