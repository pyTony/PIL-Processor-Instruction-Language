# Original Win32 console filters. Assemble with --defsym upper=1 for ASCII
# uppercase, or upper=0 for ROT13. Only Win95-era KERNEL32 calls are used.
.intel_syntax noprefix
.global _start
.text
_start:
    push -10
    call [get_handle]
    mov esi, eax
    push -11
    call [get_handle]
    mov edi, eax
read_chunk:
    push 0
    push offset count
    push 1024
    push offset buffer
    push esi
    call [read_file]
    test eax, eax
    jz error
    mov ecx, [count]
    test ecx, ecx
    jz done
    mov ebx, offset buffer
convert:
    mov al, [ebx]
.if upper
    cmp al, 'a'
    jb skip
    cmp al, 'z'
    ja skip
    sub byte ptr [ebx], 32
.else
    or al, 32
    cmp al, 'a'
    jb skip
    cmp al, 'z'
    ja skip
    cmp al, 'm'
    ja second
    add byte ptr [ebx], 13
    jmp skip
second:
    sub byte ptr [ebx], 13
.endif
skip:
    inc ebx
    dec ecx
    jnz convert
    mov ebx, offset buffer
write_chunk:
    push 0
    push offset written
    push dword ptr [count]
    push ebx
    push edi
    call [write_file]
    test eax, eax
    jz error
    mov eax, [written]
    test eax, eax
    jz error
    add ebx, eax
    sub [count], eax
    jnz write_chunk
    jmp read_chunk
error:
    push 1
    call [exit_process]
done:
    push 0
    call [exit_process]

.data
count: .long 0
written: .long 0
buffer: .space 1024

# PE import descriptor, lookup table, address table and hint/name entries.
.section .idata$2,"aw"
    .long lookup-0x400000, 0, 0, kernel-0x400000, get_handle-0x400000
.section .idata$4,"aw"
lookup:
    .long h-0x400000, r-0x400000, w-0x400000, e-0x400000, 0
.section .idata$5,"aw"
get_handle: .long h-0x400000
read_file: .long r-0x400000
write_file: .long w-0x400000
exit_process: .long e-0x400000
    .long 0
.section .idata$6,"aw"
h: .short 0
    .asciz "GetStdHandle"
.balign 2
r: .short 0
    .asciz "ReadFile"
.balign 2
w: .short 0
    .asciz "WriteFile"
.balign 2
e: .short 0
    .asciz "ExitProcess"
kernel: .asciz "KERNEL32.dll"
