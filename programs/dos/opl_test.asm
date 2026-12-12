org 100h

start:
    ; --- 1. AdLib / OPL2 Detection ---
    mov al, 04h
    mov ah, 60h          ; Reset timers 1 & 2
    call opl_write
    mov al, 04h
    mov ah, 80h          ; Reset IRQ
    call opl_write

    mov dx, 388h
    in  al, dx
    and al, 0E0h
    jnz .not_found       ; Must be 00h initially

    mov al, 02h
    mov ah, 0FFh         ; Timer 1 = 255 (1 tick = 80 us)
    call opl_write
    mov al, 04h
    mov ah, 21h          ; Mask T2, start T1
    call opl_write

    ; Delay > 80 us (read 388h 60 times)
    mov cx, 60
.wait_detect:
    mov dx, 388h
    in  al, dx
    loop .wait_detect

    in  al, dx
    and al, 0E0h
    cmp al, 0C0h         ; Expect IRQ (80h) + T1 (40h)
    jne .not_found

    ; Clean up timers
    mov al, 04h
    mov ah, 60h
    call opl_write
    mov al, 04h
    mov ah, 80h
    call opl_write

    mov dx, msg_ok
    mov ah, 09h
    int 21h

    ; --- 2. Program Channel 0 (440 Hz A4) ---
    mov al, 20h
    mov ah, 01h          ; Modulator: MULT=1
    call opl_write
    mov al, 40h
    mov ah, 10h          ; Modulator: TL=16
    call opl_write
    mov al, 60h
    mov ah, 0F0h         ; Modulator: A=15, D=0
    call opl_write
    mov al, 80h
    mov ah, 77h          ; Modulator: S=7, R=7
    call opl_write

    mov al, 23h
    mov ah, 01h          ; Carrier: MULT=1
    call opl_write
    mov al, 43h
    mov ah, 00h          ; Carrier: TL=0 (max volume)
    call opl_write
    mov al, 63h
    mov ah, 0F0h         ; Carrier: A=15, D=0
    call opl_write
    mov al, 83h
    mov ah, 77h          ; Carrier: S=7, R=7
    call opl_write

    mov al, 0C0h
    mov ah, 00h          ; Channel 0: FM mode, FB=0
    call opl_write

    ; A4 (440 Hz): Block=4, F-Num=0x244 (580)
    mov al, 0A0h
    mov ah, 44h          ; F-Num low byte
    call opl_write
    mov al, 0B0h
    mov ah, 32h          ; Key-On (20h) | Block 4 (10h) | F-Num high (02h)
    call opl_write

    ; Wait ~1 second (18 BIOS ticks at 0040:006Ch)
    xor ax, ax
    mov es, ax
    mov bx, [es:046Ch]
    add bx, 18
.wait_tone:
    cmp [es:046Ch], bx
    jb  .wait_tone

    ; Key-Off
    mov al, 0B0h
    mov ah, 12h
    call opl_write

    mov ax, 4C00h
    int 21h

.not_found:
    mov dx, msg_fail
    mov ah, 09h
    int 21h
    mov ax, 4C01h
    int 21h

; Input: AL = register, AH = data
opl_write:
    mov dx, 388h
    out dx, al
    mov cx, 6
.d1: in al, dx
    loop .d1
    mov dx, 389h
    mov al, ah
    out dx, al
    mov cx, 35
.d2: in al, dx
    loop .d2
    ret

msg_ok   db "OPL2 detected! Playing 440 Hz tone...", 13, 10, "$"
msg_fail db "OPL2 NOT detected.", 13, 10, "$"