"""Build DOS and PE32 readers with GNU gcc and binutils on x86 Linux."""
from pathlib import Path
import subprocess

src = Path(__file__).resolve().parent
out = src.parents[1] / 'target/mdview'
out.mkdir(parents=True, exist_ok=True)

def call(*args):
    subprocess.run(args, cwd=out, check=True)

def compile_c(name, *args):
    call('gcc', '-Os', '-fno-ident', '-march=i386', '-ffreestanding', '-fno-pie',
         '-fno-stack-protector', '-fno-asynchronous-unwind-tables', '-I.',
         *args, '-c', src / 'view.c', '-o', name + '.o')

(out/'start.s').write_text("""
.code16gcc
.global _start
_start:
    cld
    xor %eax,%eax
    mov $bss,%di
    mov $end,%cx
    sub %di,%cx
    rep stosb
    call run
    mov $0x4c,%ah
    int $0x21
""")
(out/'dos.ld').write_text("""
SECTIONS {
  . = 0x100;
  .text : { start.o(.text) *(.text*) *(.rodata*) *(.data*) }
  bss = .;
  .bss : { *(.bss*) }
  end = .;
  ASSERT(end < 0xe000, "DOS stack space exhausted")
}
""")
call('as', '--32', 'start.s', '-o', 'start.o')
compile_c('dos', '-m16', '-DDOS')
call('ld', '-melf_i386', '-T', 'dos.ld', '--oformat', 'binary', 'start.o',
     'dos.o', '-o', 'MDVIEW.COM')

for gui in (False, True):
    name = 'MDWIN' if gui else 'MDTEXT'
    imports = {'KERNEL32': 'GetCommandLineA CreateFileA ReadFile CloseHandle ExitProcess'}
    if gui:
        imports['KERNEL32'] += ' GetModuleHandleA LoadLibraryA GetSystemDirectoryA'
        imports['USER32'] = ('RegisterClassA LoadCursorA CreateWindowExA GetClientRect '
                             'MoveWindow SetFocus ShowWindow DefWindowProcA PostQuitMessage '
                             'GetMessageA TranslateMessage '
                             'DispatchMessageA MessageBoxA SendMessageA DestroyWindow')
    else:
        imports['KERNEL32'] += ' GetStdHandle WriteFile'
    header = []
    asm = ['.text', '.global _start', '_start:', 'call run', 'push %eax', 'call ExitProcess']
    for dll, names in imports.items():
        asm += ['.section .idata$2,"aw"',
                f'.long lookup{dll}-0x400000,0,0,{dll}-0x400000,iat{dll}-0x400000',
                '.section .idata$4,"aw"', f'lookup{dll}:',
                '.section .idata$5,"aw"', f'iat{dll}:',
                '.section .idata$6,"aw"', f'{dll}: .asciz "{dll}.dll"']
        for fn in names.split():
            result = 'char *' if fn == 'GetCommandLineA' else 'int'
            header.append(f'{result} __attribute__((stdcall)) {fn}();')
            asm += ['.text', f'.global {fn}', f'{fn}: jmp *slot{fn}',
                    '.section .idata$4,"aw"', f'.long hint{fn}-0x400000',
                    '.section .idata$5,"aw"', f'slot{fn}: .long hint{fn}-0x400000',
                    '.section .idata$6,"aw"', '.balign 2', f'hint{fn}: .short 0',
                    f'.asciz "{fn}"']
        asm += ['.section .idata$4,"aw"', '.long 0', '.section .idata$5,"aw"', '.long 0']
    (out/'api.h').write_text('\n'.join(header) + '\n')
    (out/'imports.s').write_text('\n'.join(asm) + '\n')
    call('as', '--32', 'imports.s', '-o', 'imports.o')
    compile_c(name, '-m32', '-DGUI' if gui else '-DCONSOLE')
    call('ld', '-mi386pe', '--image-base', '0x400000', '--disable-reloc-section',
         '--disable-dynamicbase', '--subsystem', 'windows:4.0' if gui else 'console:4.0',
         '--major-os-version', '4', '--minor-os-version', '0', '--no-insert-timestamp',
         '-s', '-e', '_start', 'imports.o', name + '.o', '-o', name + '.EXE')
