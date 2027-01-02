# Linux programs

Sources to compile inside a booted Linux under PIL (docs/BOOT.md).

- `mandmmx.c` ports the DOS MMX Mandelbrot to Linux. Build with
  `gcc -O2 -march=i686 -mmmx -mno-sse -mno-sse2 mandmmx.c -o mandmmx`
  on 32-bit x86. Run `./mandmmx` to time the four-lane 4.12 calculation
  or `./mandmmx mandel.ppm` to also save the VGA colours. The 640×480
  grid with 30 iterations gives a count sum of 2896327. The timer
  excludes the checksum and image output. No SVGAlib is needed.

- mandel.c: the text Mandelbrot of programs/dos/MANDEL.COM (79x24, 8.8
  fixed point, 15 iterations, the same shade characters, ANSI colours),
  in C for gcc 2.5.8 on MCC Interim 1.0+. `mandel i N` draws it N times in
  fixed point (16-bit arithmetic, as the DOS program), `mandel f N` in
  double precision; both print the clock ticks from times() and a sum of
  the iteration counts (fixed 15564, float 15584), so a run can be checked
  against the host's own build of the same file.
- vgamand.c: a Mandelbrot through svgalib 1.1 (`vgamand [256|16]
  [reps]`): 320x200 in 256 colours or 640x480 in 16, 32-bit integers with
  12 fraction bits, 64 iterations, each point drawn with vga_drawpixel.
  After Enter it returns to text and prints the times() ticks and the sum
  of the iteration counts (1104757 for 320x200, 5294314 for 640x480).
