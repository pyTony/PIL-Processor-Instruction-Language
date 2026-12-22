## PCI audio playback

A booted PC exposes an Intel 82801AA-compatible AC97 controller at
`00:04.0` (PCI ID `8086:2415`) alongside the ISA Sound Blaster. No network
option is required. The codec and bus master I/O BARs default to D800h
and DC00h. INTA is wired to IRQ10. The guest driver must enable PCI I/O
and bus mastering, release cold reset and unmute master and PCM output.

The playback engine consumes a 32-entry physical descriptor list at
48 kHz, signed 16-bit stereo. Each length counts samples across both
channels. The console downmixes to mono for its existing audio backend.
The host queue is bounded and may drop samples on stalls. Headless runs
advance the DMA position and interrupts independently of host audio.
Capture, variable sample rates and surround are unimplemented.

For a guest smoke test, check for the PCI ID and a bound audio driver.
Select the corresponding playback device and play a short 48 kHz PCM
file. Check audible output and position, pause and resume, then play
again. A tray volume control alone does not establish driver binding.
