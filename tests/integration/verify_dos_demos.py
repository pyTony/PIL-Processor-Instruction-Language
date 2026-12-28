#!/usr/bin/env python3
"""Run the project's own DOS demos in Dine and compare with Python oracles.

FACTOR.COM (0!..99!, argument parsing), RECURFIB.COM (recursive Fibonacci,
regenerated from tools/build_recursive_fib.py) and the MZ argument demo
(tools/build_mz_demo.py, relocation and command tails). Every program runs
through the same `pil --dos-session` engine as any other DOS program.
"""
import argparse
import math
import os
from pathlib import Path
import tempfile
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
from build_mz_demo import build as build_mz
from build_recursive_fib import USAGE as FIB_USAGE, build as build_fib
from dos_terminal import Session

ROOT = Path(__file__).resolve().parents[2]
FACTOR_USAGE = b'Usage: FACTOR [n]   prints 0! .. n! for n up to 99 (default 25)\r\n'


def factorials(n):
    return ''.join(f'{i:2d}! = {math.factorial(i)}\r\n' for i in range(n + 1)).encode('ascii')


def fibonacci(n):
    a, b, lines = 0, 1, []
    for i in range(n + 1):
        lines.append(f'{i} = {a}\r\n')
        a, b = b, a + b
    return ''.join(lines).encode()


def dine(engine, program, text):
    session = Session(engine, program, args=text, stop_log='')
    output = bytearray()
    try:
        for _ in range(30):
            frame = session.send('run 1000000')
            output.extend(frame['output'].encode('utf-8'))
            if frame['status'] != 'running':
                break
        return frame, bytes(output)
    finally:
        session.close()


def check(engine, program, cases):
    for text, expected in cases:
        frame, output = dine(engine, program, text)
        assert frame['status'] == 'exit' and output == expected, (program.name, text, frame.get('detail'), output[:200])


def check_vgatest_visual(engine, mount):
    """The visible mode-12h diagnostic must actually contain its labels,
    all sixteen palette indices and the full-screen border."""
    session = Session(engine, ROOT / 'programs/dos/VGATEST.COM',
                      args='/H', mount=mount, stop_log='')
    try:
        for _ in range(120):
            frame = session.send('run 1000000')
            if frame['status'] != 'running':
                break
        assert frame['status'] == 'waiting_input', frame.get('detail')
        assert (frame['planar_mode'], frame['planar_width'],
                frame['planar_height']) == (0x12, 640, 480)
        data = bytes.fromhex(frame['graphics_planar'])
        pitch, height = 80, 480
        size = pitch * height
        assert len(data) == 4 * size
        planes = [data[i * size:(i + 1) * size] for i in range(4)]

        def pixel(x, y):
            return sum(((planes[i][y * pitch + x // 8] >> (7 - x % 8)) & 1) << i
                       for i in range(4))

        for x in range(640):
            assert pixel(x, 0) == pixel(x, 479) == 15
        for y in range(480):
            assert pixel(0, y) == pixel(639, y) == 15
        # The 48x32 swatches are centered in eight 78-pixel slots.
        for color in range(16):
            x = 23 + (color % 8) * 78
            y = 224 + (color // 8) * 54
            assert pixel(x, y) == 15
            assert all(pixel(a, b) == color
                       for b in range(y + 1, y + 31)
                       for a in range(x + 1, x + 47)), color
        # Compare rasterized title against the project's original font,
        # not host text or the utility's own output strings.
        lines = [line for line in (ROOT / 'crates/pil-bios/src/font8x8.txt')
                 .read_text(encoding='utf-8').splitlines() if not line.startswith(';')]
        for index, ch in enumerate(b'VGA MODE 0012H 640X480 16 COLORS'):
            glyph = lines[ch * 9 + 1:ch * 9 + 9]
            for row, bits in enumerate(glyph):
                for col, bit in enumerate(bits):
                    expected = 15 if bit == '#' else 0
                    for dy in (0, 1):
                        for dx in (0, 1):
                            assert pixel(8 + index * 16 + col * 2 + dx,
                                         8 + row * 2 + dy) == expected
        # User rejection of a correct guest readback is still a failure.
        session.send('key 102 33')  # f
        frame = session.send('run 1000000')
        assert frame['status'] == 'exit' and frame['detail'] == 'exit code 1', frame.get('detail')
        assert 'graphics_planar' not in frame
        assert 'Visual inspection: rejected' in frame['output'], frame['output']
        report = (mount / 'VGATEST.LOG').read_bytes()
        assert report.startswith(b'earlier report\r\n'), report[:100]
        assert b'VGA MODE 0012H 640X480 16 COLORS' in report
        assert b'Visual inspection: rejected' in report
        assert b'Passed: 0 Failed: 1' in report
        print('PASS: VGATEST mode 12h border, 16 swatches, caption, visual rejection and appended log')
    finally:
        session.close()


def check_vgatest_vbe(engine, mount):
    """The bank signature test must not leave the visible framebuffer dirty."""
    session = Session(engine, ROOT / 'programs/dos/VGATEST.COM',
                      args='/V', mount=mount, stop_log='')
    try:
        # 100h and 101h are packed 8-bit; 102h is planar 4-bit.
        for mode in ('0100H', '0101H', '0102H'):
            for _ in range(120):
                frame = session.send('run 1000000')
                if frame['status'] != 'running':
                    break
            assert frame['status'] == 'waiting_input', (mode, frame.get('detail'))
            session.send('key 13 28')
        # Run through the next mode to its visual pause, then abort.
        for _ in range(120):
            frame = session.send('run 1000000')
            if frame['status'] != 'running':
                break
        assert frame['status'] == 'waiting_input', frame.get('detail')
        session.send('key 27 1')
        frame = session.send('run 1000000')
        assert frame['status'] == 'exit' and frame['detail'] == 'exit code 2', frame.get('detail')
        report = (mount / 'VGATEST.LOG').read_text(encoding='ascii')
        for mode in ('0100H', '0101H', '0102H'):
            # Each mode is announced again immediately before its verdict.
            section = report.rsplit('VBE MODE ' + mode, 1)[-1].split('VBE MODE ', 1)[0]
            assert 'Blank framebuffer: PASS' in section, (mode, section)
            assert 'Guest checks: PASS' in section, (mode, section)
            assert 'Visual inspection: accepted' in section, (mode, section)
        print('PASS: VGATEST packed and planar VBE signature cleanup and blank framebuffer scan')
    finally:
        session.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--engine', type=Path, default=ROOT / 'target/debug' / ('pil.exe' if os.name == 'nt' else 'pil'))
    args = parser.parse_args()
    engine = args.engine.resolve()
    check(engine, ROOT / 'programs/dos/FACTOR.COM',
          [(text, FACTOR_USAGE if n is None else factorials(n)) for text, n in
           [(None, 25), ('0', 0), ('1', 1), ('10', 10), ('50', 50), ('99', 99), ('09', 9), ('   ', 25),
            ('100', None), ('abc', None), ('-1', None), ('3x', None), ('1 2', None)]])
    fib = ROOT / 'programs/dos/RECURFIB.COM'
    binary, asm = build_fib()
    assert fib.read_bytes() == binary and (ROOT / 'programs/dos/recurfib.asm').read_text() == asm
    check(engine, fib, [(text, FIB_USAGE if n is None else fibonacci(n)) for text, n in
                        [(None, 12), ('0', 0), ('1', 1), ('8', 8), ('20', 20), ('  ', 12), ('21', None), ('abc', None)]])
    with tempfile.TemporaryDirectory(prefix='mz-demo-') as temp:
        program = Path(temp) / 'ARGS.EXE'
        program.write_bytes(build_mz())
        check(engine, program, [(text, ('PIL MZ: ' + (' ' + text if text is not None else '') + '\r\n').encode('utf-8'))
                                for text in [None, 'Hello from PIL', '   ']])
    print('PASS: FACTOR, RECURFIB and the MZ argument demo match their Python oracles in Dine')
    with tempfile.TemporaryDirectory(prefix='vgatest-') as temp:
        mount = Path(temp)
        (mount / 'VGATEST.LOG').write_bytes(b'earlier report\r\n')
        check_vgatest_visual(engine, mount)
        check_vgatest_vbe(engine, mount)


if __name__ == '__main__':
    main()
