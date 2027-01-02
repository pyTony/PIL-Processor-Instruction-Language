#!/usr/bin/env python3
"""Run programs/dos/MANDVGA.COM to its key wait and check every pixel.

The program computes all 640x480 pixels in VGA mode 12h and draws each through
the graphics controller (write mode 2, bit mask, latch reads). The reference
repeats its 4.12 fixed-point arithmetic in Python (escape when |zr| or |zi|
reaches 2.0 or the squared magnitude passes 4.0, 30 iterations) and
compares the four planes: colour 0 inside, otherwise 1 + iterations mod 15.
The 30th text row must hold the caption in the 8x16 font that INT 43h
points to in mode 12h (crates/pil-bios/src/font8x16.txt), in colour 7. Any key must return to text mode.
"""
from pathlib import Path
import os
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
from dos_terminal import Session, find_engine

root = Path(__file__).resolve().parents[2]
engine = Path(os.environ.get('PIL_TEST_ENGINE', root / 'target' / 'release' / ('pil.exe' if sys.platform == 'win32' else 'pil')))
CAPTION = b'VGA 640x480 Mandelbrot  any key=exit'
STEP = 21


def colour(px, py):
    cx, cy = -9216 + STEP * px, -240 * STEP + STEP * py
    zr = zi = 0
    for k in range(30):
        if not -8192 < zr < 8192 or not -8192 < zi < 8192:
            return 1 + k % 15
        zr2, zi2 = (zr * zr) >> 12, (zi * zi) >> 12
        if zr2 + zi2 > 16384:
            return 1 + k % 15
        zr, zi = zr2 - zi2 + cx, ((zr * zi) >> 12) * 2 + cy
    return 0


def font():
    lines = [l for l in (root / 'crates' / 'pil-bios' / 'src' / 'font8x16.txt').read_text(encoding='utf-8').splitlines() if not l.startswith(';')]
    return {int(lines[n * 17][:2], 16): [int(r.replace('#', '1').replace('.', '0'), 2) for r in lines[n * 17 + 1:n * 17 + 17]]
            for n in range(256)}


program = sys.argv[1] if len(sys.argv) > 1 else 'MANDVGA.COM'
assert program in ('MANDVGA.COM', 'MANDVGAT.COM', 'MANDMMX.COM')
timed = program != 'MANDVGA.COM'
if timed:
    CAPTION = b'VGA 640x480 Mandelbrot  ticks: '
session = Session(find_engine(str(engine)), root / 'programs' / 'dos' / program)
try:
    if program == 'MANDMMX.COM':
        assert session.send('cpu 686')['ok']
    for _ in range(480):
        reply = session.send('run 1000000')
        if reply['status'] != 'running':
            break
    assert reply['status'] == 'waiting_input', reply.get('detail')
    assert (reply['planar_mode'], reply['planar_width'], reply['planar_height']) == (0x12, 640, 480)
    data = bytes.fromhex(reply['graphics_planar'])
    size = 80 * 480
    planes = [data[n * size:(n + 1) * size] for n in range(4)]

    def pixel(x, y):
        return sum(((planes[n][y * 80 + x // 8] >> (7 - x % 8)) & 1) << n for n in range(4))

    wrong = []
    for y in range(464):
        wrong += [(x, y) for x in range(640) if pixel(x, y) != colour(x, y)]
    assert not wrong, f'{len(wrong)} pixels differ, first {wrong[:5]}'
    glyphs = font()
    for col, ch in enumerate(CAPTION):
        for r in range(16):
            got = [pixel(col * 8 + b, 464 + r) for b in range(8)]
            want = [7 if glyphs[ch][r] & (0x80 >> b) else 0 for b in range(8)]
            assert got == want, f'caption column {col} row {r}: {got} != {want}'
    if timed:
        row, end = reply['cursor']
        assert row == 29 and 1 <= end - len(CAPTION) <= 5, reply['cursor']
        for col in range(len(CAPTION), end):
            cell = [[pixel(col * 8 + b, 464 + r) for b in range(8)] for r in range(16)]
            assert any(cell == [[7 if mask & (0x80 >> b) else 0 for b in range(8)]
                                for mask in glyphs[ch]] for ch in b'0123456789'), col
    else:
        assert reply['cursor'] == [29, len(CAPTION)], reply['cursor']
    session.send('key 13 28')
    reply = session.send('run 100000')
    assert reply['status'] == 'exit' and reply['detail'] == 'exit code 0', reply
    assert 'graphics_planar' not in reply, 'text mode was not restored'
    print(f'PASS: {640 * 464} reference pixels in four planes, {len(CAPTION)}-character caption, key exit')
finally:
    session.close()
