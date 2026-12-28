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
    movzx si, cl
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
    cmp ecx, 0x10000
    je legacy
    cmp ecx, 0x10001
    jne unknown
    cmp si, 48
    jb unknown
    cmp di, 0xd8
    ja unknown
    add di, 4
    call config
    test cl, 1
    jz unknown
    add di, 4
.ifdef floppy
    # Exercise packed VBE on a disposable boot only.
    push bx
    push di
    mov ax, 0x4f02
    mov bx, 0x4101
    int 0x10
    pop di
    pop bx
    cmp ax, 0x004f
    jne failed
.endif
    mov ecx, 0x12340101
    mov ax, 0xb10d
    int 0x1a
    jc failed
    add di, 4
    call config
.ifndef floppy
    mov si, offset standard
    cmp ecx, 0x12340002
    je print
.endif
    cmp ecx, 0x12340001
    jne failed
.ifdef floppy
    add di, 4
    call config
    cmp ecx, 0x01080101
    jne failed
    add di, 4
    call config
    cmp ecx, 0x01e00280
    jne failed
    add di, 4
    call config
    cmp ecx, 640
    jne failed
.endif
    mov si, offset success
    jmp report
failed:
    mov si, offset failure
report:
.ifdef floppy
    push si
    mov ax, 3
    int 0x10
    pop si
.endif
    jmp print
unknown:
    mov si, offset unsupported
    jmp print
legacy:
    mov si, offset found
    jmp print
config:
    mov ax, 0xb10a
    int 0x1a
    jnc ok
    pop ax
absent:
    mov si, offset missing
    jmp report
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
found: .asciz "DINE 1.0 - discovery only\r\n"
missing: .asciz "DINE absent - use guest drivers\r\n"
unsupported: .asciz "DINE unsupported query\r\n"
failure: .asciz "DINE query failed\r\n"
.ifdef floppy
success: .asciz "DINE 1.1 - VBE 101h 640x480x8 pitch 640 OK\r\n"
    .org 510
    .word 0xaa55
.else
standard: .asciz "DINE 1.1 - no active VBE mode\r\n"
success: .asciz "DINE 1.1 - active VBE mode\r\n"
.endif
