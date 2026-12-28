# GNU as, 386 real mode. Build as a boot sector or a DOS COM program.
.code16
.intel_syntax noprefix
.global _start
_start:
.ifdef floppy
    cli
    xor ax, ax
    mov ss, ax
    mov sp, 0x7c00
    mov ds, ax
    sti
.endif
    mov ax, 0xb101
    int 0x1a
    jc absent
    cmp edx, 0x20494350
    jne absent
    mov ax, 0xb102
    mov dx, 0xfffe
    mov cx, 0x5049
    xor si, si
    int 0x1a
    jc absent
    mov di, 4
    call config
    test ecx, 0x00100000
    jz absent
    mov di, 0x34
    call config
    mov bp, 48
next:
    and cx, 0xfc
    cmp cx, 0x40
    jb absent
    mov di, cx
    call config
    cmp cl, 9
    je vendor
advance:
    mov cl, ch
    dec bp
    jnz next
    jmp absent
vendor:
    mov dx, cx  # retain next pointer while inspecting the payload
    cmp di, 0xf0
    ja advance
    shr ecx, 16
    cmp cl, 16
    mov cx, dx
    jb advance
    add di, 4
    call config
    cmp ecx, 0x454e4944
    mov cx, dx
    jne advance
    add di, 4
    call config
    mov si, offset unsupported
    cmp ecx, 0x10000
    jne print
    add di, 4
    call config
    mov si, offset changed
    test ecx, ecx
    jnz print
    mov si, offset found
    jmp print
config:
    mov ax, 0xb10a
    int 0x1a
    jnc ok
    pop ax
absent:
    mov si, offset missing
print:
    cld
    lodsb
    test al, al
    jz done
    mov ah, 0x0e
    mov bx, 7
    int 0x10
    jmp print
ok:
    ret
done:
.ifdef floppy
    sti
idle:
    hlt
    jmp idle
.else
    mov ax, 0x4c00
    int 0x21
.endif
found: .asciz "DINE 1.0 - discovery only, no services enabled\r\n"
missing: .asciz "DINE absent - use guest drivers\r\n"
unsupported: .asciz "DINE unknown ABI - use guest drivers\r\n"
changed: .asciz "DINE 1.0 - unrecognized features, use guest drivers\r\n"
.ifdef floppy
    .org 510
    .word 0xaa55
.endif
