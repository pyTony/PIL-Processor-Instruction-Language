/* DOS VGA/VBE diagnostic, GNU as --32, linked at 100h. 386+ for VBE.
 * /A automatic combined run; /G visual VGA; /C register probes;
 * /V visual VBE; /M separately probes legacy EGA monochrome 0Fh.
 * All output is in text mode; the LAST announced mode identifies a hard stop.
 */
.code16
.intel_syntax noprefix
.global _start
.text
_start:
    push cs
    pop ds
    push cs
    pop es
    cld
    mov si,0x81
args:
    lodsb
    cmp al,' '
    je args
    cmp al,13
    je auto
    cmp al,'/'
    jne usage
    lodsb
    and al,0xdf
    cmp al,'A'
    je auto
    cmp al,'C'
    je only_crtc
    cmp al,'G'
    je only_vga
    cmp al,'V'
    je only_vbe
    cmp al,'M'
    je mono
usage:
    mov dx,offset help
    call puts
    mov ax,0x4c02
    int 0x21
auto:
    mov byte ptr [automatic],1
    call crtc_test
    call vga_test
    call vbe_test
    jmp finish
only_crtc:
    call crtc_test
    jmp finish
only_vga:
    call vga_test
    jmp finish
only_vbe:
    call vbe_test
    jmp finish
mono:
    mov si,offset mode_mono
    call vga_loop
finish:
    call text_mode
    mov dx,offset summary
    call puts
    mov al,[failures]
    mov ah,0x4c
    int 0x21

/* On manual runs keep the pattern visible until the user presses a key.
 * Escape aborts with status 2; no PASS is printed for an aborted test. */
pause_frame:
    cmp byte ptr [automatic],0
    jne pause_done
    xor ah,ah
    int 0x16
    cmp al,27
    jne pause_done
    call text_mode
    mov dx,offset aborted
    call puts
    mov ax,0x4c02
    int 0x21
pause_done:
    ret
text_mode:
    mov ax,3
    int 0x10
    ret
puts:
    push ax
    push dx
    mov ah,9
    int 0x21
    pop dx
    pop ax
    ret
digit:
    and al,15
    add al,'0'
    cmp al,'9'
    jbe digit_out
    add al,7
digit_out:
    mov dl,al
    mov ah,2
    int 0x21
    ret
hexword:
    push ax
    push bx
    push cx
    push dx
    mov bx,ax
    mov cx,4
hex_loop:
    rol bx,4
    mov al,bl
    call digit
    loop hex_loop
    pop dx
    pop cx
    pop bx
    pop ax
    ret
field:
    call puts
    call hexword
    ret
result:
    mov dx,offset pass
    cmp byte ptr [bad],0
    je result_print
    mov byte ptr [failures],1
    mov dx,offset fail
result_print:
    call puts
    ret
mark_bad:
    mov byte ptr [bad],1
    ret

/* Only the real VGA indices must read back. Reserved ports are observed,
 * not required to float high on all physical/reference adapters. */
crtc_test:
    call text_mode
    mov dx,offset crtc_msg
    call puts
    mov byte ptr [bad],0
    mov dx,0x3cc
    in al,dx
    mov [misc],al
    mov dx,0x3c2
    or al,1
    out dx,al
    mov dx,0x3d4
    in al,dx
    mov [saved_index],al
    mov al,0x0f
    out dx,al
    inc dx
    in al,dx
    mov [saved_cursor],al
    dec dx
    mov ax,0x550f
    out dx,ax
    in ax,dx
    cmp ax,0x550f
    je color_ok
    call mark_bad
color_ok:
    mov dx,0x3b4
    in al,dx
    cmp al,0xff
    je inactive_ok
    call mark_bad
inactive_ok:
    mov dx,0x3c2
    mov al,[misc]
    and al,0xfe
    out dx,al
    mov dx,0x3b4
    mov al,0x0f
    out dx,al
    inc dx
    in al,dx
    cmp al,0x55
    je mono_ok
    call mark_bad
mono_ok:
    mov dx,0x3d5
    in al,dx
    cmp al,0xff
    je mono_restore
    call mark_bad
mono_restore:
    mov dx,0x3b4
    mov ah,[saved_cursor]
    mov al,0x0f
    out dx,ax
    mov al,[saved_index]
    out dx,al
    mov dx,0x3c2
    mov al,[misc]
    out dx,al
    /* Read-only legacy probes, including the reported Win95 03D1h stop. */
    mov si,offset probe_ports
probe_loop:
    lodsw
    or ax,ax
    jz probe_done
    push si
    push ax
    mov dx,offset port_msg
    call field
    pop dx
    in al,dx
    xor ah,ah
    mov dx,offset value_msg
    call field
    mov dx,offset nl
    call puts
    pop si
    jmp probe_loop
probe_done:
    call result
    ret

vga_test:
    mov si,offset modes
vga_loop:
    lodsb
    cmp al,0xff
    jne vga_one
    ret
vga_one:
    mov [mode],al
    push si
    xor ah,ah
    mov dx,offset vga_msg
    call field
    mov dx,offset nl
    call puts
    mov byte ptr [bad],0
    mov al,[mode]
    xor ah,ah
    int 0x10
    mov ah,0x0f
    int 0x10
    and al,0x7f
    cmp al,[mode]
    jne vga_bad
    /* BIOS pixel write/read; a diagonal remains visible for manual runs. */
    xor cx,cx
    xor dx,dx
vga_pixel_loop:
    push cx
    push dx
    mov ax,0x0c01
    xor bh,bh
    int 0x10
    pop dx
    pop cx
    push cx
    push dx
    mov ax,0x0d00
    xor bh,bh
    int 0x10
    pop dx
    pop cx
    cmp al,1
    je pixel_ok
    call mark_bad
pixel_ok:
    inc cx
    inc dx
    cmp cx,180
    jb vga_pixel_loop
    call pause_frame
    jmp vga_report
vga_bad:
    call mark_bad
vga_report:
    call text_mode
    call result
    pop si
    jmp vga_loop

/* Enumerate the BIOS's actual list rather than hard-coding resolutions.
 * Copy the bounded list first: firmware may reuse its storage after a set.
 */
vbe_test:
    push ds
    pop es
    mov di,offset info
    mov dword ptr [di],0x32454256  /* "VBE2" */
    mov ax,0x4f00
    int 0x10
    cmp ax,0x004f
    jne no_vbe
    cmp dword ptr [info],0x41534556 /* "VESA" */
    jne no_vbe
    mov ax,[info+18]
    mov [total_banks],ax
    mov dx,offset memory_msg
    call field
    mov dx,offset nl
    call puts
    les si,[info+14]
    mov di,offset mode_list
    mov cx,256
copy_modes:
    mov ax,es:[si]
    mov [di],ax
    cmp ax,0xffff
    je copied
    add si,2
    add di,2
    loop copy_modes
    push ds
    pop es
    mov dx,offset bad_list
    call puts
    mov byte ptr [failures],1
    ret
copied:
    push ds
    pop es
    mov si,offset mode_list
vbe_loop:
    lodsw
    cmp ax,0xffff
    jne vbe_one
    ret
no_vbe:
    mov dx,offset no_vbe_msg
    call puts
    /* Absence is a failure for the combined VBE compatibility baseline. */
    mov byte ptr [failures],1
    ret
vbe_one:
    push si
    mov [vbe_mode],ax
    mov byte ptr [bad],0
    mov dx,offset vbe_msg
    call field
    mov cx,[vbe_mode]
    push ds
    pop es
    mov di,offset mode_info
    mov ax,0x4f01
    int 0x10
    cmp ax,0x004f
    jne vbe_bad
    /* supported, graphics mode; require a nonzero pitch and dimensions */
    mov ax,[mode_info]
    and ax,0x11
    cmp ax,0x11
    jne vbe_bad
    mov ax,[mode_info+0x12]
    mov dx,offset width_msg
    call field
    test ax,ax
    jz vbe_bad
    mov ax,[mode_info+0x14]
    mov dx,offset height_msg
    call field
    test ax,ax
    jz vbe_bad
    mov al,[mode_info+0x19]
    xor ah,ah
    mov dx,offset bpp_msg
    call field
    test ax,ax
    jz vbe_bad
    mov ax,[mode_info+0x10]
    mov dx,offset pitch_msg
    call field
    test ax,ax
    jz vbe_bad
    mov dx,offset nl
    call puts
    mov bx,[vbe_mode]
    mov ax,0x4f02
    int 0x10
    cmp ax,0x004f
    jne vbe_bad
    mov ax,0x4f03
    int 0x10
    cmp ax,0x004f
    jne vbe_bad
    and bx,0x3fff
    cmp bx,[vbe_mode]
    jne vbe_bad
    /* If advertised, verify that LFB selection succeeds and round-trips.
     * Physical LFB reads need a protected-mode mapper (not provided by COM).
     * Return to banked mode before testing VRAM through the DOS aperture. */
    test word ptr [mode_info],0x80
    jz vbe_banked
    mov bx,[vbe_mode]
    or bx,0x4000
    mov ax,0x4f02
    int 0x10
    cmp ax,0x004f
    jne vbe_bad
    mov ax,0x4f03
    int 0x10
    cmp ax,0x004f
    jne vbe_bad
    and bx,0x7fff
    mov ax,[vbe_mode]
    or ax,0x4000
    cmp bx,ax
    jne vbe_bad
    mov bx,[vbe_mode]
    mov ax,0x4f02
    int 0x10
    cmp ax,0x004f
    jne vbe_bad
vbe_banked:
    mov ax,0x4f06
    mov bx,1
    int 0x10
    cmp ax,0x004f
    jne vbe_bad
    cmp bx,[mode_info+0x10]
    jne vbe_bad
    cmp dx,[mode_info+0x14]
    jb vbe_bad
    /* Invalid pitch must fail without changing the existing scanline. */
    mov ax,0x4f06
    mov bx,2
    xor cx,cx
    int 0x10
    cmp ax,0x004f
    je vbe_bad
    mov ax,0x4f06
    mov bx,1
    int 0x10
    cmp ax,0x004f
    jne vbe_bad
    cmp bx,[mode_info+0x10]
    jne vbe_bad
    /* Validate no-op display start and readback. */
    mov ax,0x4f07
    xor bx,bx
    xor cx,cx
    xor dx,dx
    int 0x10
    cmp ax,0x004f
    jne vbe_bad
    mov ax,0x4f07
    mov bx,1
    int 0x10
    cmp ax,0x004f
    jne vbe_bad
    or cx,dx
    jne vbe_bad
    /* Test packed-pixel banked memory using a unique signature per bank.
     * A 64-KiB granularity and readable/writable A window are required for
     * this particular test; other layouts are reported separately. */
    mov al,[mode_info+0x1b]
    cmp al,3
    je vbe_planar
    cmp al,4
    je packed
    cmp al,6
    jne vbe_skip_bank
packed:
    mov al,[mode_info+2]
    and al,7
    cmp al,7
    jne vbe_skip_bank
    cmp word ptr [mode_info+4],64
    jne vbe_skip_bank
    cmp word ptr [mode_info+6],64
    jne vbe_skip_bank
    mov ax,[mode_info+8]
    test ax,ax
    jz vbe_skip_bank
    mov [window_seg],ax
    /* Use the reported VRAM capacity, capped at 2048 banks (128 MiB).
     * This tests bank aliases even beyond the displayed frame. */
    mov ax,[total_banks]
    test ax,ax
    jz vbe_bad
    cmp ax,2048
    ja vbe_skip_bank
    mov word ptr [bank],0
bank_write:
    call select_bank
    jc vbe_bad
    mov es,[window_seg]
    mov ax,[bank]
    xor ax,0x5a5a
    mov es:[0],ax
    not ax
    mov es:[0xfffe],ax
    push ds
    pop es
    inc word ptr [bank]
    mov ax,[bank]
    cmp ax,[total_banks]
    jb bank_write
    mov word ptr [bank],0
bank_read:
    call select_bank
    jc vbe_bad
    mov es,[window_seg]
    mov ax,[bank]
    xor ax,0x5a5a
    cmp es:[0],ax
    jne bank_bad
    not ax
    cmp es:[0xfffe],ax
    jne bank_bad
    push ds
    pop es
    inc word ptr [bank]
    mov ax,[bank]
    cmp ax,[total_banks]
    jb bank_read
    mov word ptr [bank],0
    call select_bank
    jc vbe_bad
    /* Draw eight spaced horizontal stripes, using VRAM offsets derived
     * from the reported pitch and height. Split a stripe at bank boundaries.
     * All-bits-set pixels are visible without assuming a direct-colour BIOS
     * pixel service. The host can inspect scanout before advancing. */
    mov word ptr [row],0
stripe:
    movzx eax,word ptr [row]
    movzx ecx,word ptr [mode_info+0x10]
    mul ecx
    mov [linear_offset],eax
    mov [remaining],cx
stripe_piece:
    mov eax,[linear_offset]
    shr eax,16
    mov [bank],ax
    call select_bank
    jc vbe_bad
    mov es,[window_seg]
    mov di,word ptr [linear_offset]
    mov cx,[remaining]
    /* Distance to next bank; zero means a full 64 KiB, larger than CX. */
    mov ax,di
    neg ax
    jz stripe_size
    cmp cx,ax
    jbe stripe_size
    mov cx,ax
stripe_size:
    movzx eax,cx
    add [linear_offset],eax
    sub [remaining],cx
    mov al,0xff
    cld
    rep stosb
    push ds
    pop es
    cmp word ptr [remaining],0
    jne stripe_piece
    mov ax,[mode_info+0x14]
    shr ax,3
    jnz stripe_step
    inc ax
stripe_step:
    add [row],ax
    jc vbe_visual
    mov ax,[row]
    cmp ax,[mode_info+0x14]
    jb stripe
    jmp vbe_visual
bank_bad:
    push ds
    pop es
    jmp vbe_bad
vbe_planar:
    /* VBE planar mode: write and read a standard VGA plane-zero byte.
     * Exercise both mappings if a second 64-KiB bank spans the frame. */
    cmp word ptr [mode_info+4],64
    jne vbe_skip_bank
    cmp word ptr [mode_info+6],64
    jne vbe_skip_bank
    mov al,[mode_info+2]
    and al,7
    cmp al,7
    jne vbe_skip_bank
    mov ax,[mode_info+8]
    test ax,ax
    jz vbe_skip_bank
    mov [window_seg],ax
    mov dx,0x3c4
    mov ax,0x0102
    out dx,ax
    mov dx,0x3ce
    mov ax,0x0004
    out dx,ax
    mov ax,0x0005
    out dx,ax
    mov ax,0xff08
    out dx,ax
    mov word ptr [bank],0
    call select_bank
    jc vbe_bad
    mov es,[window_seg]
    mov byte ptr es:[0],0x55
    cmp byte ptr es:[0],0x55
    jne bank_bad
    push ds
    pop es
    mov ax,[mode_info+0x10]
    mul word ptr [mode_info+0x14]
    test dx,dx
    jz vbe_visual
    mov word ptr [bank],1
    call select_bank
    jc vbe_bad
    mov es,[window_seg]
    mov byte ptr es:[0],0xaa
    cmp byte ptr es:[0],0xaa
    jne bank_bad
    push ds
    pop es
    mov word ptr [bank],0
    call select_bank
    jc vbe_bad
    mov es,[window_seg]
    cmp byte ptr es:[0],0x55
    jne bank_bad
    push ds
    pop es
    jmp vbe_visual
vbe_skip_bank:
    /* Report non-covered tests as incomplete, never a false PASS. */
    call mark_bad
    mov byte ptr [skip_bank],1
vbe_visual:
    call pause_frame
    jmp vbe_report
vbe_bad:
    call mark_bad
vbe_report:
    call text_mode
    cmp byte ptr [skip_bank],0
    je vbe_result
    mov byte ptr [skip_bank],0
    mov dx,offset skip_msg
    call puts
vbe_result:
    call result
    pop si
    jmp vbe_loop

select_bank:
    mov dx,[bank]
    xor bx,bx
    mov ax,0x4f05
    int 0x10
    cmp ax,0x004f
    jne select_fail
    mov ax,0x4f05
    mov bx,0x0100
    int 0x10
    cmp ax,0x004f
    jne select_fail
    cmp dx,[bank]
    jne select_fail
    clc
    ret
select_fail:
    stc
    ret

modes: .byte 4,5,6,0x0d,0x0e,0x10,0x11,0x12,0x13,0xff
mode_mono: .byte 0x0f,0xff
probe_ports: .word 0x3b0,0x3b1,0x3b2,0x3b3,0x3b6,0x3b7,0x3b8,0x3b9,0x3bb,0x3d0,0x3d1,0x3d2,0x3d3,0x3d6,0x3d7,0x3db,0x3dc,0x3dd,0x3de,0x3df,0
automatic: .byte 0
failures: .byte 0
bad: .byte 0
skip_bank: .byte 0
mode: .byte 0
misc: .byte 0
saved_index: .byte 0
saved_cursor: .byte 0
vbe_mode: .word 0
total_banks: .word 0
bank: .word 0
window_seg: .word 0
row: .word 0
remaining: .word 0
linear_offset: .long 0
help: .ascii "VGATEST /A automatic; /C CRTC; /G VGA; /V VBE; /M EGA mono. Hex output. Esc aborts visual runs.\r\n$"
crtc_msg: .ascii "CRTC index/data, colour/mono decode, legacy probes\r\n$"
port_msg: .ascii "PORT $"
value_msg: .ascii " = $"
vga_msg: .ascii "VGA mode $"
vbe_msg: .ascii "VBE mode $"
memory_msg: .ascii "VBE VRAM in 64KiB blocks: $"
width_msg: .ascii " width=$"
height_msg: .ascii " height=$"
bpp_msg: .ascii " bpp=$"
pitch_msg: .ascii " pitch=$"
nl: .ascii "\r\n$"
pass: .ascii "PASS (guest checks only)\r\n$"
fail: .ascii "FAIL\r\n$"
summary: .ascii "VGATEST completed; DOS status 0=pass, 1=fail, 2=abort.\r\n$"
aborted: .ascii "ABORT\r\n$"
bad_list: .ascii "FAIL VBE mode list missing terminator (256 entry cap)\r\n$"
no_vbe_msg: .ascii "FAIL VBE controller not available\r\n$"
skip_msg: .ascii "INCOMPLETE bank layout not covered\r\n$"
info: .space 512
mode_info: .space 256
mode_list: .space 512
