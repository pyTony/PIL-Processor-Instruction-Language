/* DOS VGA/VBE diagnostic, GNU as --32, linked at 100h. 386+ for VBE.
 * /A automatic combined run; /G visual VGA; /C register probes;
 * /V visual VBE; /P 16-colour planar VGA; /M legacy EGA mono 0Fh.
 * No arguments: visual menu. /A keeps unattended text reports.
 * Every visual frame has its own rasterized labels and palette samples.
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
    call log_open
    mov dx,offset log_header
    call puts
    mov si,0x81
args:
    lodsb
    cmp al,' '
    je args
    cmp al,13
    je menu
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
    cmp al,'P'
    je only_planar
    cmp al,'H'
    je only_12h
usage:
    mov dx,offset help
    call puts
    call log_close
    mov ax,0x4c02
    int 0x21
menu:
    call text_mode
    mov dx,offset menu_msg
    call puts
menu_key:
    xor ah,ah
    int 0x16
    cmp al,27
    je finish
    and al,0xdf
    cmp al,'G'
    je only_vga
    cmp al,'P'
    je only_planar
    cmp al,'H'
    je only_12h
    cmp al,'V'
    je only_vbe
    cmp al,'C'
    je only_crtc
    cmp al,'M'
    je mono
    cmp al,'A'
    je auto
    jmp menu_key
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
only_planar:
    mov si,offset modes_planar
    call vga_loop
    jmp finish
only_12h:
    mov si,offset mode_12h
    call vga_loop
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
    mov ax,[passed_count]
    call decimal_output
    mov dx,offset total_fail_msg
    call puts
    mov ax,[failed_count]
    call decimal_output
    mov dx,offset summary_end
    call puts
    call log_close
    mov al,[failures]
    mov ah,0x4c
    int 0x21

/* On manual runs keep the pattern visible until the user presses a key.
 * Escape aborts with status 2; no PASS is printed for an aborted test. */
pause_frame:
    cmp byte ptr [automatic],0
    jne pause_done
pause_key:
    xor ah,ah
    int 0x16
    cmp al,13
    je visual_ok
    cmp al,' '
    je visual_ok
    cmp al,'F'
    je visual_bad
    cmp al,'f'
    je visual_bad
    cmp al,27
    jne pause_key
    call text_mode
    mov dx,offset aborted
    call puts
    call log_close
    mov ax,0x4c02
    int 0x21
visual_ok:
    mov byte ptr [visual_state],1
    ret
visual_bad:
    mov byte ptr [visual_state],2
pause_done:
    ret
text_mode:
    mov ax,3
    int 0x10
    ret
/* Append a transcript in the current DOS directory. Never truncate an
 * existing report. If the directory is read-only, console output (including
 * redirection) still works. All writes happen in text mode, not the renderer. */
log_open:
    pushad
    mov dx,offset log_name
    mov ax,0x3d01
    int 0x21
    jnc log_seek
    cmp ax,2
    jne log_open_failed
    mov dx,offset log_name
    xor cx,cx
    mov ah,0x3c
    int 0x21
    jc log_open_failed
log_seek:
    mov [log_handle],ax
    mov bx,ax
    mov ax,0x4202
    xor cx,cx
    xor dx,dx
    int 0x21
    jnc log_open_done
    call log_close
log_open_failed:
    call log_warning
log_open_done:
    popad
    ret
log_close:
    pushad
    mov bx,[log_handle]
    cmp bx,0xffff
    je log_close_done
    mov word ptr [log_handle],0xffff
    mov ah,0x3e
    int 0x21
    jnc log_close_done
    call log_warning
log_close_done:
    popad
    ret
log_warning:
    pushad
    mov dx,offset log_unavailable
    mov ah,9
    int 0x21
    popad
    ret
/* Write DS:DX, CX bytes, without disturbing the caller. */
log_write:
    pushad
    mov bx,[log_handle]
    cmp bx,0xffff
    je log_write_done
    test cx,cx
    jz log_write_done
    mov ah,0x40
    int 0x21
    jc log_write_failed
    cmp ax,cx
    je log_write_done
log_write_failed:
    call log_close
    call log_warning
log_write_done:
    popad
    ret
puts:
    pushad
    mov ah,9
    int 0x21
    popad
    pushad
    cmp word ptr [log_handle],0xffff
    je puts_done
    mov si,dx
    xor cx,cx
puts_length:
    cmp byte ptr [si],'$'
    je puts_log
    inc si
    inc cx
    jmp puts_length
puts_log:
    call log_write
puts_done:
    popad
    ret
digit:
    and al,15
    add al,'0'
    cmp al,'9'
    jbe digit_out
    add al,7
digit_out:
    mov dl,al
    mov [log_digit],al
    mov ah,2
    int 0x21
    pushad
    mov dx,offset log_digit
    mov cx,1
    call log_write
    popad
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
    mov dx,offset fail
result_print:
    call puts
    cmp byte ptr [bad],0
    je visual_result
    mov dx,[stage]
    call puts
    mov dx,offset nl
    call puts
visual_result:
    cmp byte ptr [visual_state],1
    jne check_visual_fail
    mov dx,offset visual_pass_msg
    call puts
    jmp count_result
check_visual_fail:
    cmp byte ptr [visual_state],2
    jne count_result
    mov dx,offset visual_fail_msg
    call puts
count_result:
    cmp byte ptr [bad],0
    jne count_fail
    cmp byte ptr [visual_state],2
    je count_fail
    inc word ptr [passed_count]
    ret
count_fail:
    inc word ptr [failed_count]
    mov byte ptr [failures],1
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
    mov word ptr [stage],offset crtc_msg
    mov byte ptr [visual_state],0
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
    mov [display_mode],ax
    mov byte ptr [visual_kind],0
    mov byte ptr [visual_state],0
    mov byte ptr [bad],0
    /* Geometry and visible palette size of the selected standard mode. */
    mov si,offset standard_modes
find_geometry:
    cmp al,[si]
    je found_geometry
    add si,6
    jmp find_geometry
found_geometry:
    mov ax,[si+1]
    mov [frame_w],ax
    mov ax,[si+3]
    mov [frame_h],ax
    mov al,[si+5]
    mov [frame_bpp],al
    xor cx,cx
    mov cl,al
    mov ax,1
    shl ax,cl
    mov [frame_colors],ax
    mov word ptr [frame_pitch],0
    call build_title
    call announce_title
    mov word ptr [stage],offset stage_mode
    mov al,[mode]
    xor ah,ah
    int 0x10
    mov ah,0x0f
    int 0x10
    and al,0x7f
    cmp al,[mode]
    jne vga_bad
    /* Test every palette index supported by this standard mode, not only
     * colour 1. Mode 13h exercises all 256 codes; planar modes all 16. */
    mov word ptr [stage],offset stage_pixels
    xor si,si
palette_test_loop:
    mov cx,si
    inc cx
    mov dx,[frame_h]
    dec dx
    mov ax,si
    mov ah,0x0c
    xor bh,bh
    push si
    push cx
    push dx
    int 0x10
    pop dx
    pop cx
    xor bh,bh
    mov ax,0x0d00
    int 0x10
    pop si
    xor ah,ah
    cmp ax,si
    je palette_test_ok
    call mark_bad
palette_test_ok:
    inc si
    cmp si,[frame_colors]
    jb palette_test_loop
    cmp byte ptr [automatic],0
    jne vga_report
    call visual_pattern
    jc vga_bad
    call pause_frame
    jmp vga_report
vga_bad:
    call mark_bad
vga_report:
    call text_mode
    call announce_title
    call result
    call pause_error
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
    call puts
    call decimal_output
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
    inc word ptr [failed_count]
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
    inc word ptr [failed_count]
    mov byte ptr [failures],1
    ret
vbe_one:
    push si
    mov [vbe_mode],ax
    mov [display_mode],ax
    mov byte ptr [visual_kind],2
    mov byte ptr [visual_state],0
    mov byte ptr [blank_state],0
    mov byte ptr [bad],0
    mov word ptr [frame_w],0
    mov word ptr [frame_h],0
    mov word ptr [frame_pitch],0
    mov byte ptr [frame_bpp],0
    call build_title
    call announce_title
    mov word ptr [stage],offset stage_info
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
    mov [frame_w],ax
    test ax,ax
    jz vbe_bad
    mov ax,[mode_info+0x14]
    mov [frame_h],ax
    test ax,ax
    jz vbe_bad
    mov al,[mode_info+0x19]
    mov [frame_bpp],al
    test al,al
    jz vbe_bad
    mov ax,[mode_info+0x10]
    mov [frame_pitch],ax
    test ax,ax
    jz vbe_bad
    call build_title
    call announce_title
    mov word ptr [stage],offset stage_mode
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
    mov word ptr [stage],offset stage_lfb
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
    mov word ptr [stage],offset stage_pitch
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
    mov word ptr [stage],offset stage_start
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
    mov word ptr [stage],offset stage_banks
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
    mov word ptr es:[0],0
    mov word ptr es:[0xfffe],0
    push ds
    pop es
    inc word ptr [bank]
    mov ax,[bank]
    cmp ax,[total_banks]
    jb bank_read
    mov word ptr [bank],0
    call select_bank
    jc vbe_bad
    jmp vbe_visual
bank_bad:
    push ds
    pop es
    jmp vbe_bad
vbe_planar:
    mov word ptr [stage],offset stage_planar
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
    jnz vbe_planar_second
    mov es,[window_seg]
    mov byte ptr es:[0],0
    push ds
    pop es
    jmp vbe_visual
vbe_planar_second:
    mov word ptr [bank],1
    call select_bank
    jc vbe_bad
    mov es,[window_seg]
    mov byte ptr es:[0],0xaa
    cmp byte ptr es:[0],0xaa
    jne bank_bad
    mov byte ptr es:[0],0
    push ds
    pop es
    mov word ptr [bank],0
    call select_bank
    jc vbe_bad
    mov es,[window_seg]
    cmp byte ptr es:[0],0x55
    jne bank_bad
    mov byte ptr es:[0],0
    push ds
    pop es
    jmp vbe_visual
vbe_skip_bank:
    mov word ptr [stage],offset stage_bank_layout
    /* Report non-covered tests as incomplete, never a false PASS. */
    call mark_bad
    mov byte ptr [skip_bank],1
vbe_visual:
    cmp byte ptr [skip_bank],0
    jne vbe_report
    mov word ptr [stage],offset stage_visual
    call prepare_vbe_visual
    jc vbe_bad
    /* The mode set requested cleared memory. After removing only our test
     * signatures verify the whole visible byte span (all four planes for
     * planar). Do not clear unexpected content: it is valuable evidence. */
    mov word ptr [stage],offset stage_clear
    call check_blank
    mov byte ptr [blank_state],1
    jnc vbe_blank_ok
    mov byte ptr [blank_state],2
    call mark_bad
vbe_blank_ok:
    cmp byte ptr [automatic],0
    jne vbe_report
    call visual_pattern
    jc vbe_bad
    call pause_frame
    jmp vbe_report
vbe_bad:
    call mark_bad
vbe_report:
    call text_mode
    call announce_title
    cmp byte ptr [skip_bank],0
    je vbe_result
    mov byte ptr [skip_bank],0
    mov dx,offset skip_msg
    call puts
vbe_result:
    cmp byte ptr [blank_state],0
    je vbe_result_checks
    mov dx,offset blank_pass
    cmp byte ptr [blank_state],1
    je vbe_report_blank
    mov dx,offset blank_fail
vbe_report_blank:
    call puts
vbe_result_checks:
    call result
    call pause_error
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

/* Report strings are built once and reused on the graphics screen and in
 * redirected text logs. Mode identifiers are hex; dimensions are decimal. */
append_string:
    lodsb
    test al,al
    jz append_done
    stosb
    jmp append_string
append_done:
    ret
append_hex:
    push ax
    push bx
    push cx
    mov bx,ax
    mov cx,4
append_hex_loop:
    rol bx,4
    mov al,bl
    and al,15
    add al,'0'
    cmp al,'9'
    jbe append_hex_digit
    add al,7
append_hex_digit:
    stosb
    loop append_hex_loop
    pop cx
    pop bx
    pop ax
    ret
append_decimal:
    push ax
    push bx
    push cx
    push dx
    mov bx,10
    xor cx,cx
decimal_div:
    xor dx,dx
    div bx
    push dx
    inc cx
    test ax,ax
    jnz decimal_div
decimal_digits:
    pop ax
    add al,'0'
    stosb
    loop decimal_digits
    pop dx
    pop cx
    pop bx
    pop ax
    ret
decimal_output:
    push es
    push ds
    pop es
    push di
    mov di,offset number_buf
    call append_decimal
    mov byte ptr es:[di],'$'
    pop di
    pop es
    mov dx,offset number_buf
    call puts
    ret
build_title:
    pushad
    push es
    push ds
    pop es
    cld
    mov di,offset title_buf
    mov si,offset title_vga
    cmp byte ptr [visual_kind],0
    je title_prefix
    mov si,offset title_vbe
title_prefix:
    call append_string
    mov ax,[display_mode]
    call append_hex
    mov al,'H'
    stosb
    cmp word ptr [frame_w],0
    je title_end
    mov al,' '
    stosb
    mov ax,[frame_w]
    call append_decimal
    mov al,'X'
    stosb
    mov ax,[frame_h]
    call append_decimal
    mov al,' '
    stosb
    cmp byte ptr [visual_kind],0
    jne title_bits
    mov ax,[frame_colors]
    call append_decimal
    mov si,offset title_colors
    call append_string
    jmp title_end
title_bits:
    mov al,[frame_bpp]
    xor ah,ah
    call append_decimal
    mov si,offset title_bpp
    call append_string
title_end:
    mov byte ptr es:[di],'$'
    mov di,offset pitch_buf
    cmp word ptr [frame_pitch],0
    je pitch_end
    mov si,offset title_pitch
    call append_string
    mov ax,[frame_pitch]
    call append_decimal
    mov si,offset title_bytes
    call append_string
pitch_end:
    mov byte ptr es:[di],'$'
    pop es
    popad
    ret
announce_title:
    mov dx,offset title_buf
    call puts
    mov dx,offset nl
    call puts
    cmp word ptr [frame_pitch],0
    je title_announced
    mov dx,offset pitch_buf
    call puts
    mov dx,offset nl
    call puts
title_announced:
    ret
pause_error:
    cmp byte ptr [automatic],0
    jne error_done
    cmp byte ptr [bad],0
    je error_done
    cmp byte ptr [visual_state],0
    jne error_done
    mov dx,offset error_wait_msg
    call puts
error_key:
    xor ah,ah
    int 0x16
    cmp al,27
    je abort_report
    cmp al,13
    jne error_key
error_done:
    ret
abort_report:
    call text_mode
    mov dx,offset aborted
    call puts
    call log_close
    mov ax,0x4c02
    int 0x21

/* Prepare one drawing path for VBE planar/indexed/direct colour. The
 * preceding guest checks must already have validated the banked window.
 * Never use BIOS graphics character output in a VBE mode: some BIOSes
 * leave it pointing at a legacy text page. */
prepare_vbe_visual:
    mov byte ptr [visual_kind],2
    mov word ptr [frame_colors],16
    mov word ptr [visual_bank],0xffff
    cmp byte ptr [mode_info+0x1b],3
    je visual_planar_setup
    cmp byte ptr [mode_info+0x1b],4
    je visual_indexed_setup
    cmp byte ptr [mode_info+0x1b],6
    jne visual_setup_bad
    mov al,[frame_bpp]
    cmp al,15
    je direct_cpp
    cmp al,16
    je direct_cpp
    cmp al,24
    je direct_cpp
    cmp al,32
    jne visual_setup_bad
direct_cpp:
    add al,7
    shr al,3
    mov [cpp],al
    /* Validate three reported channel sizes and positions. */
    mov si,offset mode_info+0x1f
    mov cx,3
visual_mask_check:
    mov al,[si]
    cmp al,1
    jb visual_setup_bad
    cmp al,8
    ja visual_setup_bad
    add al,[si+1]
    jc visual_setup_bad
    mov bl,[cpp]
    shl bl,3
    cmp al,bl
    ja visual_setup_bad
    add si,2
    loop visual_mask_check
    /* Convert conventional RGBI colors using the real VBE masks. */
    mov si,offset rgbi
    mov di,offset palette32
    mov bp,16
visual_palette_loop:
    xor ebx,ebx
    mov dx,offset mode_info+0x1f
    mov cx,3
visual_component_loop:
    push cx
    push di
    mov di,dx
    movzx eax,byte ptr [si]
    inc si
    mov cl,8
    sub cl,[di]
    shr eax,cl
    mov cl,[di+1]
    shl eax,cl
    or ebx,eax
    add dx,2
    pop di
    pop cx
    loop visual_component_loop
    mov [di],ebx
    add di,4
    dec bp
    jnz visual_palette_loop
    jmp packed_geometry
visual_indexed_setup:
    cmp byte ptr [frame_bpp],8
    jne visual_setup_bad
    mov byte ptr [cpp],1
    mov di,offset palette32
    xor eax,eax
    mov cx,16
indexed_palette_loop:
    mov [di],eax
    add di,4
    inc eax
    loop indexed_palette_loop
packed_geometry:
    movzx eax,word ptr [frame_w]
    movzx ecx,byte ptr [cpp]
    mul ecx
    movzx ecx,word ptr [frame_pitch]
    cmp eax,ecx
    ja visual_setup_bad
    /* Refuse any visual access past the reported physical VRAM. */
    movzx eax,word ptr [frame_h]
    mul ecx
    movzx ecx,word ptr [total_banks]
    shl ecx,16
    cmp eax,ecx
    ja visual_setup_bad
    clc
    ret
visual_planar_setup:
    cmp byte ptr [frame_bpp],4
    jne visual_setup_bad
    mov byte ptr [visual_kind],1
    mov ax,[frame_w]
    add ax,7
    jc visual_setup_bad
    shr ax,3
    cmp ax,[frame_pitch]
    ja visual_setup_bad
    mov dx,0x3c4
    mov ax,0x0f02
    out dx,ax
    mov dx,0x3ce
    mov ax,0x0001
    out dx,ax
    mov ax,0x0003
    out dx,ax
    mov ax,0x0205
    out dx,ax
    clc
    ret
visual_setup_bad:
    stc
    ret

/* Scan all visible bytes in 32KiB chunks, keeping the bank address in
 * EAX. REPE SCASB needs a 16-bit count smaller than 65536. For planar
 * mode, select each of the four read planes, then restore read map zero.
 * Return CF on nonzero bytes or unavailable bank; do not overwrite them. */
check_blank:
    pushad
    push es
    mov byte ptr [blank_plane],0
blank_plane_start:
    cmp byte ptr [visual_kind],1
    jne blank_span
    mov dx,0x3ce
    mov al,4
    mov ah,[blank_plane]
    out dx,ax
blank_span:
    movzx eax,word ptr [frame_pitch]
    movzx ecx,word ptr [frame_h]
    mul ecx
    mov ebp,eax
    xor eax,eax
blank_chunk:
    mov ecx,ebp
    cmp ecx,0x8000
    jbe blank_count
    mov ecx,0x8000
blank_count:
    mov ebx,ecx
    call visual_map
    jc blank_failed
    push eax
    xor al,al
    cld
    repe scasb
    pop eax
    jne blank_failed
    add eax,ebx
    sub ebp,ebx
    jnz blank_chunk
    cmp byte ptr [visual_kind],1
    jne blank_passed
    inc byte ptr [blank_plane]
    cmp byte ptr [blank_plane],4
    jb blank_plane_start
blank_passed:
    clc
    jmp blank_done
blank_failed:
    stc
blank_done:
    pushf
    cmp byte ptr [visual_kind],1
    jne blank_restore
    mov dx,0x3ce
    mov ax,0x0004
    out dx,ax
blank_restore:
    popf
    pop es
    popad
    ret

/* EAX = byte offset in a banked framebuffer. Return ES:DI. Only call VBE
 * on a bank boundary; preserve all other caller registers. */
visual_map:
    push eax
    shr eax,16
    cmp ax,[visual_bank]
    je visual_mapped
    mov [bank],ax
    pushad
    push es
    call select_bank
    pop es
    popad
    jc visual_map_error
    mov [visual_bank],ax
visual_mapped:
    pop eax
    mov di,ax
    mov es,[window_seg]
    clc
    ret
visual_map_error:
    pop eax
    stc
    ret

/* Plot a single indexed RGBI colour AL at CX,DX, preserving registers.
 * Standard VGA uses the same INT 10h pixel path as the readback test.
 * VBE packed colors use the mode's byte pitch and reported bit masks;
 * split individual pixels as necessary across bank boundaries. */
plot:
    cmp cx,[frame_w]
    jae plot_done
    cmp dx,[frame_h]
    jae plot_done
    cmp byte ptr [render_failed],0
    jne plot_done
    pushad
    push es
    mov [pixel_color],al
    cmp byte ptr [visual_kind],0
    jne plot_vbe
    mov ah,0x0c
    xor bh,bh
    int 0x10
    jmp plot_restore
plot_vbe:
    movzx eax,dx
    movzx ebx,word ptr [frame_pitch]
    mul ebx
    movzx ebx,cx
    cmp byte ptr [visual_kind],1
    je plot_planar
    movzx ecx,byte ptr [cpp]
    imul ebx,ecx
    add eax,ebx
    movzx bx,byte ptr [pixel_color]
    shl bx,2
    mov ebx,[palette32+bx]
plot_packed_byte:
    call visual_map
    jc plot_failed
    mov es:[di],bl
    shr ebx,8
    inc eax
    loop plot_packed_byte
    jmp plot_restore
plot_planar:
    shr ebx,3
    add eax,ebx
    call visual_map
    jc plot_failed
    and cl,7
    mov ah,0x80
    shr ah,cl
    mov al,8
    mov dx,0x3ce
    out dx,ax
    mov al,es:[di]
    mov al,[pixel_color]
    mov es:[di],al
    jmp plot_restore
plot_failed:
    mov byte ptr [render_failed],1
plot_restore:
    pop es
    popad
plot_done:
    ret

/* Plot a font cell pixel scaled by one or two in both directions. */
font_dot:
    pushad
    mov bx,cx
    mov si,[scale]
font_dot_row:
    mov cx,bx
    mov di,[scale]
font_dot_col:
    call plot
    inc cx
    dec di
    jnz font_dot_col
    inc dx
    dec si
    jnz font_dot_row
    popad
    ret

/* SI points to a dollar-terminated label. Font glyphs are original
 * project's 8x8 printable ASCII (from pil-bios/src/font8x8.txt). */
draw_text:
    pushad
    mov [text_color],al
draw_char:
    lodsb
    cmp al,'$'
    je draw_text_done
    cmp al,32
    jb draw_char_next
    cmp al,126
    ja draw_char_next
    sub al,32
    xor ah,ah
    shl ax,3
    mov di,offset visual_font
    add di,ax
    push cx
    push dx
    mov bp,8
font_row:
    mov al,[di]
    inc di
    mov [glyph_bits],al
    push cx
    mov bx,8
font_col:
    shl byte ptr [glyph_bits],1
    jnc font_blank
    mov al,[text_color]
    call font_dot
font_blank:
    add cx,[scale]
    dec bx
    jnz font_col
    pop cx
    add dx,[scale]
    dec bp
    jnz font_row
    pop dx
    pop cx
draw_char_next:
    add cx,[char_step]
    jmp draw_char
draw_text_done:
    popad
    ret

/* Fill CX,DX + SI x DI with AL; plot clips to valid geometry. */
fill_rect:
    pushad
    test si,si
    jz rect_done
    test di,di
    jz rect_done
    mov bx,cx
    mov bp,di
rect_row:
    mov cx,bx
    push si
rect_col:
    call plot
    inc cx
    dec si
    jnz rect_col
    pop si
    inc dx
    dec bp
    jnz rect_row
rect_done:
    popad
    ret

/* Pattern has a full perimeter, centered labelled palette swatches,
 * guest-check status and navigation. The same layout is used regardless
 * of whether the mode is BIOS VGA or the banked VBE renderer. */
visual_pattern:
    mov byte ptr [render_failed],0
    mov word ptr [scale],1
    cmp word ptr [frame_w],640
    jb pattern_size
    cmp word ptr [frame_h],350
    jb pattern_size
    mov word ptr [scale],2
pattern_size:
    mov ax,[scale]
    shl ax,3
    mov [char_step],ax
    mov ax,[frame_colors]
    cmp ax,16
    jbe palette_size
    mov ax,16
palette_size:
    mov [swatch_count],ax
    dec ax
    mov [white],al
    mov ax,[swatch_count]
    cmp ax,8
    jbe swatch_columns
    mov ax,8
swatch_columns:
    mov [swatch_cols],ax
    mov bx,ax
    mov ax,[frame_w]
    cmp ax,320
    jb pattern_bad
    cmp word ptr [frame_h],200
    jb pattern_bad
    sub ax,16
    xor dx,dx
    div bx
    mov [swatch_step],ax
    sub ax,8
    cmp ax,48
    jbe swatch_width
    mov ax,48
swatch_width:
    mov [swatch_w],ax
    mov ax,[frame_h]
    shr ax,3
    cmp ax,32
    jbe swatch_height
    mov ax,32
swatch_height:
    mov [swatch_h],ax
    /* Four exact screen edges reveal stride, cropping and missing rows. */
    mov al,[white]
    xor cx,cx
    xor dx,dx
    mov si,[frame_w]
    mov di,1
    call fill_rect
    mov dx,[frame_h]
    dec dx
    call fill_rect
    xor dx,dx
    mov si,1
    mov di,[frame_h]
    call fill_rect
    mov cx,[frame_w]
    dec cx
    call fill_rect
    /* Upper-left title and decimal pitch, with enough margin for border. */
    mov cx,8
    mov dx,8
    mov si,offset title_buf
    call draw_text
    mov bx,[char_step]
    add bx,2
    add dx,bx
    cmp word ptr [frame_pitch],0
    je pattern_status
    mov si,offset pitch_buf
    call draw_text
    add dx,bx
pattern_status:
    mov si,offset screen_pass
    cmp byte ptr [bad],0
    je pattern_status_ready
    mov si,offset screen_fail
pattern_status_ready:
    call draw_text
    mov dx,[frame_h]
    shr dx,1
    sub dx,20
    sub dx,[char_step]
    mov si,offset screen_samples
    call draw_text
    mov word ptr [swatch_i],0
swatch_loop:
    mov ax,[swatch_i]
    xor dx,dx
    div word ptr [swatch_cols]
    /* AX=row, DX=column. */
    mov bx,[swatch_h]
    add bx,[char_step]
    add bx,6
    mul bx
    mov bx,[frame_h]
    shr bx,1
    add ax,bx
    sub ax,16
    mov [swatch_y],ax
    mov ax,[swatch_i]
    xor dx,dx
    div word ptr [swatch_cols]
    mov ax,dx
    mul word ptr [swatch_step]
    mov bx,[swatch_step]
    sub bx,[swatch_w]
    shr bx,1
    add ax,bx
    add ax,8
    mov [swatch_x],ax
    mov cx,ax
    mov dx,[swatch_y]
    mov si,[swatch_w]
    mov di,[swatch_h]
    mov al,[white]
    call fill_rect
    inc cx
    inc dx
    sub si,2
    sub di,2
    mov ax,[swatch_i]
    call fill_rect
    /* Numeric palette code directly below its coloured swatch. */
    mov ax,[swatch_i]
    add al,'0'
    cmp al,'9'
    jbe swatch_digit
    add al,7
swatch_digit:
    mov [swatch_label],al
    mov cx,[swatch_x]
    mov dx,[swatch_y]
    add dx,[swatch_h]
    add dx,2
    mov si,offset swatch_label
    mov al,[white]
    call draw_text
    inc word ptr [swatch_i]
    mov ax,[swatch_i]
    cmp ax,[swatch_count]
    jb swatch_loop
    mov al,[white]
    mov cx,8
    mov dx,[frame_h]
    sub dx,[char_step]
    sub dx,6
    mov si,offset screen_keys
    call draw_text
    cmp byte ptr [render_failed],0
    jne pattern_bad
    clc
    ret
pattern_bad:
    mov word ptr [stage],offset stage_visual
    stc
    ret


modes: .byte 4,5,6,0x0d,0x0e,0x10,0x11,0x12,0x13,0xff
modes_planar: .byte 0x0d,0x0e,0x10,0x12,0xff
mode_12h: .byte 0x12,0xff
standard_modes:
    .byte 4
    .word 320,200
    .byte 2
    .byte 5
    .word 320,200
    .byte 2
    .byte 6
    .word 640,200
    .byte 1
    .byte 0x0d
    .word 320,200
    .byte 4
    .byte 0x0e
    .word 640,200
    .byte 4
    .byte 0x0f
    .word 640,350
    .byte 1
    .byte 0x10
    .word 640,350
    .byte 4
    .byte 0x11
    .word 640,480
    .byte 1
    .byte 0x12
    .word 640,480
    .byte 4
    .byte 0x13
    .word 320,200
    .byte 8
mode_mono: .byte 0x0f,0xff
probe_ports: .word 0x3b0,0x3b1,0x3b2,0x3b3,0x3b6,0x3b7,0x3b8,0x3b9,0x3d0,0x3d1,0x3d2,0x3d3,0x3d6,0x3d7,0x3de,0x3df,0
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
help: .ascii "VGATEST /G VGA; /P 16-color; /H 640x480x16; /V VBE; /C ports; /M EGA mono; /A automatic.\r\n$"
menu_msg: .ascii "PIL Graphics Test\r\n\r\n G  Standard VGA modes\r\n P  16-color planar modes (0D/0E/10/12h)\r\n H  640x480, 16 colors (12h only)\r\n V  Advertised VBE/SVGA modes\r\n C  CRTC hardware probes\r\n M  Legacy EGA mono (0Fh)\r\n A  Automatic all-mode report\r\nEsc Exit\r\n\r\nVisual tests: Enter=OK, F=bad picture, Esc=abort.\r\n$"
crtc_msg: .ascii "CRTC index/data, colour/mono decode, legacy probes\r\n$"
port_msg: .ascii "PORT $"
value_msg: .ascii " = $"
memory_msg: .ascii "VBE VRAM in 64KiB blocks: $"
nl: .ascii "\r\n$"
pass: .ascii "Guest checks: PASS\r\n$"
fail: .ascii "Guest checks: FAIL at $"
visual_pass_msg: .ascii "Visual inspection: accepted\r\n$"
visual_fail_msg: .ascii "Visual inspection: rejected\r\n$"
summary: .ascii "VGATEST complete. Passed: $"
total_fail_msg: .ascii " Failed: $"
summary_end: .ascii "\r\nExit 0=pass, 1=fail, 2=abort.\r\n$"
stage_info: .ascii "VBE mode information$"
stage_mode: .ascii "BIOS mode set/readback$"
stage_pixels: .ascii "BIOS palette-index pixel readback$"
stage_lfb: .ascii "linear framebuffer selection$"
stage_pitch: .ascii "scanline pitch and bounds$"
stage_start: .ascii "display-start readback$"
stage_banks: .ascii "bank selection or VRAM signature$"
stage_bank_layout: .ascii "unsupported diagnostic bank layout$"
stage_planar: .ascii "planar aperture or bank selection$"
stage_visual: .ascii "visual renderer/window mapping$"
stage_clear: .ascii "mode-set clear left nonzero VRAM after signature cleanup$"
error_wait_msg: .ascii "Enter=next mode, Esc=abort\r\n$"
aborted: .ascii "ABORT\r\n$"
bad_list: .ascii "FAIL VBE mode list missing terminator (256 entry cap)\r\n$"
no_vbe_msg: .ascii "FAIL VBE controller not available\r\n$"
skip_msg: .ascii "INCOMPLETE bank layout not covered\r\n$"
info: .space 512
mode_info: .space 256
mode_list: .space 512

/* Visual-only state. */
passed_count: .word 0
failed_count: .word 0
visual_state: .byte 0
blank_plane: .byte 0
blank_state: .byte 0
blank_pass: .ascii "Blank framebuffer: PASS\r\n$"
blank_fail: .ascii "Blank framebuffer: FAIL\r\n$"
log_handle: .word 0xffff
log_digit: .byte 0
log_name: .asciz "VGATEST.LOG"
log_header: .ascii "\r\n--- VGATEST session (report: VGATEST.LOG) ---\r\n$"
log_unavailable: .ascii "WARNING: cannot append VGATEST.LOG; use redirected output.\r\n$"
stage: .word stage_mode
display_mode: .word 0
frame_w: .word 0
frame_h: .word 0
frame_pitch: .word 0
frame_colors: .word 16
frame_bpp: .byte 0
visual_kind: .byte 0
visual_bank: .word 0xffff
cpp: .byte 0
pixel_color: .byte 0
render_failed: .byte 0
text_color: .byte 0
glyph_bits: .byte 0
scale: .word 1
char_step: .word 8
white: .byte 15
swatch_count: .word 0
swatch_cols: .word 0
swatch_step: .word 0
swatch_w: .word 0
swatch_h: .word 0
swatch_i: .word 0
swatch_x: .word 0
swatch_y: .word 0
title_buf: .space 64
pitch_buf: .space 32
number_buf: .space 8
swatch_label: .ascii "0$"
title_vga: .asciz "VGA MODE "
title_vbe: .asciz "VBE MODE "
title_colors: .asciz " COLORS"
title_bpp: .asciz " BPP"
title_pitch: .asciz "PITCH "
title_bytes: .asciz " BYTES"
screen_pass: .ascii "GUEST CHECK: PASS$"
screen_fail: .ascii "GUEST CHECK: FAIL$"
screen_keys: .ascii "ENTER OK  F BAD  ESC EXIT$"
screen_samples: .ascii "COLOUR SAMPLES$"
palette32: .space 64
/* Standard RGBI colour order, including brown at index 6. */
rgbi:
    .byte 0,0,0, 0,0,170, 0,170,0, 0,170,170
    .byte 170,0,0, 170,0,170, 170,85,0, 170,170,170
    .byte 85,85,85, 85,85,255, 85,255,85, 85,255,255
    .byte 255,85,85, 255,85,255, 255,255,85, 255,255,255
/* Printable ASCII subset of PIL's original 8x8 ROM font. */
visual_font:
    .byte 0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00  /* 20 */
    .byte 0x30,0x30,0x30,0x30,0x30,0x00,0x30,0x00  /* 21 */
    .byte 0x6c,0x6c,0x24,0x00,0x00,0x00,0x00,0x00  /* 22 */
    .byte 0x6c,0x6c,0xfe,0x6c,0xfe,0x6c,0x6c,0x00  /* 23 */
    .byte 0x30,0x7c,0xc0,0x78,0x06,0xf8,0x30,0x00  /* 24 */
    .byte 0xc6,0xcc,0x18,0x30,0x60,0xcc,0x8c,0x00  /* 25 */
    .byte 0x38,0x6c,0x38,0x76,0xdc,0xcc,0x76,0x00  /* 26 */
    .byte 0x30,0x30,0x60,0x00,0x00,0x00,0x00,0x00  /* 27 */
    .byte 0x18,0x30,0x60,0x60,0x60,0x30,0x18,0x00  /* 28 */
    .byte 0x60,0x30,0x18,0x18,0x18,0x30,0x60,0x00  /* 29 */
    .byte 0x00,0x6c,0x38,0xfe,0x38,0x6c,0x00,0x00  /* 2A */
    .byte 0x00,0x30,0x30,0xfc,0x30,0x30,0x00,0x00  /* 2B */
    .byte 0x00,0x00,0x00,0x00,0x00,0x30,0x30,0x60  /* 2C */
    .byte 0x00,0x00,0x00,0xfc,0x00,0x00,0x00,0x00  /* 2D */
    .byte 0x00,0x00,0x00,0x00,0x00,0x30,0x30,0x00  /* 2E */
    .byte 0x06,0x0c,0x18,0x30,0x60,0xc0,0x80,0x00  /* 2F */
    .byte 0x7c,0xc6,0xce,0xd6,0xe6,0xc6,0x7c,0x00  /* 30 */
    .byte 0x30,0x70,0x30,0x30,0x30,0x30,0x78,0x00  /* 31 */
    .byte 0x78,0xcc,0x0c,0x38,0x60,0xcc,0xfc,0x00  /* 32 */
    .byte 0x78,0xcc,0x0c,0x38,0x0c,0xcc,0x78,0x00  /* 33 */
    .byte 0x1c,0x3c,0x6c,0xcc,0xfe,0x0c,0x1e,0x00  /* 34 */
    .byte 0xfc,0xc0,0xf8,0x0c,0x0c,0xcc,0x78,0x00  /* 35 */
    .byte 0x38,0x60,0xc0,0xf8,0xcc,0xcc,0x78,0x00  /* 36 */
    .byte 0xfc,0xcc,0x0c,0x18,0x30,0x30,0x30,0x00  /* 37 */
    .byte 0x78,0xcc,0xcc,0x78,0xcc,0xcc,0x78,0x00  /* 38 */
    .byte 0x78,0xcc,0xcc,0x7c,0x0c,0x18,0x70,0x00  /* 39 */
    .byte 0x00,0x30,0x30,0x00,0x00,0x30,0x30,0x00  /* 3A */
    .byte 0x00,0x30,0x30,0x00,0x00,0x30,0x30,0x60  /* 3B */
    .byte 0x18,0x30,0x60,0xc0,0x60,0x30,0x18,0x00  /* 3C */
    .byte 0x00,0x00,0xfc,0x00,0xfc,0x00,0x00,0x00  /* 3D */
    .byte 0x60,0x30,0x18,0x0c,0x18,0x30,0x60,0x00  /* 3E */
    .byte 0x78,0xcc,0x0c,0x18,0x30,0x00,0x30,0x00  /* 3F */
    .byte 0x7c,0xc6,0xde,0xde,0xdc,0xc0,0x78,0x00  /* 40 */
    .byte 0x30,0x78,0xcc,0xcc,0xfc,0xcc,0xcc,0x00  /* 41 */
    .byte 0xfc,0x66,0x66,0x7c,0x66,0x66,0xfc,0x00  /* 42 */
    .byte 0x3c,0x66,0xc0,0xc0,0xc0,0x66,0x3c,0x00  /* 43 */
    .byte 0xf8,0x6c,0x66,0x66,0x66,0x6c,0xf8,0x00  /* 44 */
    .byte 0xfe,0x62,0x68,0x78,0x68,0x62,0xfe,0x00  /* 45 */
    .byte 0xfe,0x62,0x68,0x78,0x68,0x60,0xf0,0x00  /* 46 */
    .byte 0x3c,0x66,0xc0,0xc0,0xce,0x66,0x3e,0x00  /* 47 */
    .byte 0xcc,0xcc,0xcc,0xfc,0xcc,0xcc,0xcc,0x00  /* 48 */
    .byte 0x78,0x30,0x30,0x30,0x30,0x30,0x78,0x00  /* 49 */
    .byte 0x1e,0x0c,0x0c,0x0c,0xcc,0xcc,0x78,0x00  /* 4A */
    .byte 0xe6,0x66,0x6c,0x78,0x6c,0x66,0xe6,0x00  /* 4B */
    .byte 0xf0,0x60,0x60,0x60,0x62,0x66,0xfe,0x00  /* 4C */
    .byte 0xc6,0xee,0xfe,0xfe,0xd6,0xc6,0xc6,0x00  /* 4D */
    .byte 0xc6,0xe6,0xf6,0xde,0xce,0xc6,0xc6,0x00  /* 4E */
    .byte 0x38,0x6c,0xc6,0xc6,0xc6,0x6c,0x38,0x00  /* 4F */
    .byte 0xfc,0x66,0x66,0x7c,0x60,0x60,0xf0,0x00  /* 50 */
    .byte 0x78,0xcc,0xcc,0xcc,0xdc,0x78,0x1c,0x00  /* 51 */
    .byte 0xfc,0x66,0x66,0x7c,0x6c,0x66,0xe6,0x00  /* 52 */
    .byte 0x78,0xcc,0xe0,0x70,0x1c,0xcc,0x78,0x00  /* 53 */
    .byte 0xfc,0xb4,0x30,0x30,0x30,0x30,0x78,0x00  /* 54 */
    .byte 0xcc,0xcc,0xcc,0xcc,0xcc,0xcc,0xfc,0x00  /* 55 */
    .byte 0xcc,0xcc,0xcc,0xcc,0xcc,0x78,0x30,0x00  /* 56 */
    .byte 0xc6,0xc6,0xc6,0xd6,0xfe,0xee,0xc6,0x00  /* 57 */
    .byte 0xc6,0xc6,0x6c,0x38,0x6c,0xc6,0xc6,0x00  /* 58 */
    .byte 0xcc,0xcc,0xcc,0x78,0x30,0x30,0x78,0x00  /* 59 */
    .byte 0xfe,0xc6,0x8c,0x18,0x32,0x66,0xfe,0x00  /* 5A */
    .byte 0x78,0x60,0x60,0x60,0x60,0x60,0x78,0x00  /* 5B */
    .byte 0xc0,0x60,0x30,0x18,0x0c,0x06,0x02,0x00  /* 5C */
    .byte 0x78,0x18,0x18,0x18,0x18,0x18,0x78,0x00  /* 5D */
    .byte 0x10,0x38,0x6c,0xc6,0x00,0x00,0x00,0x00  /* 5E */
    .byte 0x00,0x00,0x00,0x00,0x00,0x00,0x00,0xff  /* 5F */
    .byte 0x30,0x30,0x18,0x00,0x00,0x00,0x00,0x00  /* 60 */
    .byte 0x00,0x00,0x78,0x0c,0x7c,0xcc,0x76,0x00  /* 61 */
    .byte 0xe0,0x60,0x60,0x7c,0x66,0x66,0xdc,0x00  /* 62 */
    .byte 0x00,0x00,0x78,0xcc,0xc0,0xcc,0x78,0x00  /* 63 */
    .byte 0x1c,0x0c,0x0c,0x7c,0xcc,0xcc,0x76,0x00  /* 64 */
    .byte 0x00,0x00,0x78,0xcc,0xfc,0xc0,0x78,0x00  /* 65 */
    .byte 0x38,0x6c,0x60,0xf0,0x60,0x60,0xf0,0x00  /* 66 */
    .byte 0x00,0x00,0x76,0xcc,0xcc,0x7c,0x0c,0xf8  /* 67 */
    .byte 0xe0,0x60,0x6c,0x76,0x66,0x66,0xe6,0x00  /* 68 */
    .byte 0x30,0x00,0x70,0x30,0x30,0x30,0x78,0x00  /* 69 */
    .byte 0x0c,0x00,0x1c,0x0c,0x0c,0xcc,0xcc,0x78  /* 6A */
    .byte 0xe0,0x60,0x66,0x6c,0x78,0x6c,0xe6,0x00  /* 6B */
    .byte 0x70,0x30,0x30,0x30,0x30,0x30,0x78,0x00  /* 6C */
    .byte 0x00,0x00,0xd8,0xfe,0xfe,0xd6,0xc6,0x00  /* 6D */
    .byte 0x00,0x00,0xf8,0xcc,0xcc,0xcc,0xcc,0x00  /* 6E */
    .byte 0x00,0x00,0x78,0xcc,0xcc,0xcc,0x78,0x00  /* 6F */
    .byte 0x00,0x00,0xdc,0x66,0x66,0x7c,0x60,0xf0  /* 70 */
    .byte 0x00,0x00,0x76,0xcc,0xcc,0x7c,0x0c,0x1e  /* 71 */
    .byte 0x00,0x00,0xdc,0x76,0x66,0x60,0xf0,0x00  /* 72 */
    .byte 0x00,0x00,0x7c,0xc0,0x78,0x0c,0xf8,0x00  /* 73 */
    .byte 0x10,0x30,0x7c,0x30,0x30,0x34,0x18,0x00  /* 74 */
    .byte 0x00,0x00,0xcc,0xcc,0xcc,0xcc,0x76,0x00  /* 75 */
    .byte 0x00,0x00,0xcc,0xcc,0xcc,0x78,0x30,0x00  /* 76 */
    .byte 0x00,0x00,0xc6,0xd6,0xfe,0xfe,0x6c,0x00  /* 77 */
    .byte 0x00,0x00,0xc6,0x6c,0x38,0x6c,0xc6,0x00  /* 78 */
    .byte 0x00,0x00,0xcc,0xcc,0xcc,0x7c,0x0c,0xf8  /* 79 */
    .byte 0x00,0x00,0xfc,0x98,0x30,0x64,0xfc,0x00  /* 7A */
    .byte 0x1c,0x30,0x30,0xe0,0x30,0x30,0x1c,0x00  /* 7B */
    .byte 0x18,0x18,0x18,0x18,0x18,0x18,0x18,0x00  /* 7C */
    .byte 0xe0,0x30,0x30,0x1c,0x30,0x30,0xe0,0x00  /* 7D */
    .byte 0x76,0xdc,0x00,0x00,0x00,0x00,0x00,0x00  /* 7E */
