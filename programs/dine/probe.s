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
.ifndef floppy
    cmp ecx, 0x10000
    je legacy
.endif
.ifdef floppy
    sub ecx, 0x10002
    cmp ecx, 0xfffd
    ja unknown
    cmp si, 60
    jb unknown
    cmp di, 0xcc
.else
    sub ecx, 0x10001
    cmp ecx, 0xfffe
    ja unknown
query:
    cmp si, 48
    jb unknown
    cmp di, 0xd8
.endif
    ja unknown
    add di, 4
    call config
.ifdef floppy
    and cl, 3
    cmp cl, 3
    jne unknown
.else
    test cl, 1
    jz unknown
.endif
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
    # Fill a 2x2 square at (1,1) and verify through the bank-zero aperture.
    add di, 16
    mov ecx, 0x10001
    call put
    mov ecx, 0x20002
    call put
    mov ecx, 0x5a
    call put
    sub di, 44
    mov ecx, 0x12340102
    call put
    call config
    cmp ecx, 0x12340004
    jne failed
    push 0xa000
    pop es
    cmp dword ptr es:[640], 0x005a5a00
    jne failed
    cmp dword ptr es:[1280], 0x005a5a00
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
.ifndef floppy
legacy:
    mov si, offset found
    jmp print
.else
put:
    mov ax, 0xb10d
    int 0x1a
    jc write_error
    add di, 4
    ret
write_error:
    pop ax
    jmp failed
.endif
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
.ifndef floppy
found: .asciz "DINE 1.0 - discovery only\r\n"
.endif
missing: .asciz "DINE absent\r\n"
unsupported: .asciz "Unsupported\r\n"
failure: .asciz "Failed\r\n"
.ifdef floppy
success: .asciz "DINE 1.2 - VBE fill OK\r\n"
    .org 510
    .word 0xaa55
.else
standard: .asciz "DINE - no active VBE mode\r\n"
success: .asciz "DINE - active VBE mode\r\n"
.endif
