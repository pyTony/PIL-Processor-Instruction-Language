# Dine Display 1.0 on Android

The native Android viewer connects to PIL running in Termux on the same
phone. It uses the regular VGA renderer, including text fonts, cursor,
VBE and palette changes. No X11, browser, root or guest driver is required.
This is a local preview. The app uses Android Canvas and receives full
changed frames. It does not expose a network server or use GPU passthrough.

## Try it on a phone

1. From the dev checkout in Termux, run the following commands. The
   compact interpreter keeps compilation small. Use plain `cargo light`
   for the full instruction table.

   ```sh
   pkg install rust
   cargo light --features compact-interpreter
   termux-open programs/android/DineDisplay.apk
   ```

2. Install the included debug-signed APK on Android 8 or later. Android may
   ask to allow installation from Termux. If you prefer to build it yourself,
   see below. Disable the install permission again after installation.
3. Start the palette-cycling Mandelbrot demo from the checkout root.

   ```sh
   DINE_TEXT=viewer ./target/light/pil --dos-console --mouse programs/dos/MANDCYC.COM
   ```

4. Open **Dine Display**. Enter or paste the `port-PIN` code printed by PIL
   (with or without the hyphen). Keep leading zeros in the PIN. Tap
   **Connect**. The first render may take a while. Any guest key exits this
   demo.

The same prefix works with `--dos-console --boot` and `--boot-hd`. Use a
disposable image for initial testing. Leave Termux running. Android can
suspend or kill background apps, so use split screen if necessary. The
viewer requests a fresh frame when it reconnects. Disconnecting leaves PIL
running. **Stop** ends the console after confirmation. Shut down the guest
first to avoid losing writes. A very short program can finish before you
connect. Terminal input is unavailable in viewer mode.

Touch sends the primary mouse button and position within the scaled image.
The keyboard field sends printable ASCII. Use the buttons for navigation,
Backspace, Tab, Enter and Escape. Physical keyboards also support F1–F12.
Input uses key taps. Held keys, multitouch and pointer capture are pending.
The viewer scales the image to fit the screen while preserving its aspect
ratio, with a **Fit** / **Int** toggle for integer pixel scaling. At most one
viewer can connect at a time.

## Serve from a PC to an emulator or phone

`DINE_TEXT=viewer` also runs on Windows and Linux. On Windows PowerShell:

```powershell
$env:DINE_TEXT = "viewer"
.\target\debug\pil.exe --dos-console --mouse programs\dos\MANDCYC.COM
```

Note the port in the `Dine Display 1.0  <port>-<pin>` line, then forward it
over `adb reverse` (loopback only). For MuMuPlayer 12, connect to its ADB port
first (`127.0.0.1:16384` by default):

```powershell
adb connect 127.0.0.1:16384
adb install programs\android\DineDisplay.apk
adb reverse tcp:<port> tcp:<port>
```

Open **Dine Display** on the emulator or phone and connect using the printed
port and PIN. Remove the forwarding when finished:

```powershell
adb reverse --remove tcp:<port>
```

## Build and verify

On Linux with JDK 17, zip, Android SDK platform 35 and Build Tools 35.0.0,
set `ANDROID_HOME` to the SDK root and run `sh programs/android/build.sh`.
The script writes `target/android/DineDisplay.apk` and keeps the local debug
key in `target/android/`. Android requires uninstalling the previous build
before switching signing keys. The included APK is for testing only.

Run `python tests/integration/verify_dine_display.py` after the light build on Linux.
It creates a temporary DOS program and checks rejection of an invalid PIN,
text and graphics frames, a known pixel, unchanged frames, reconnection
and keyboard-driven exit. It does not exercise the Android UI.

## Local wire protocol

The viewer frontend listens on an ephemeral IPv4 loopback port only when
explicitly selected. A fresh PIN is generated for each session. Anyone with
the code on the same device can view, type into and stop the session. Keep
the code private. Traffic is unencrypted. Do not forward this port.

All integers use network byte order. The client sends four ASCII bytes
`DDS1` then the twelve ASCII PIN digits. The server echoes `DDS1` on success
and closes on failure. Each pull starts with a one-byte count (0–32)
followed by that many six-byte events, then waits for one frame reply.

| Type byte | Flags byte | First u16 | Second u16 |
|---|---|---|---|
| 1 key tap | Shift 1, Ctrl 2, Alt 4 | Key code | 0 |
| 2 pointer | Left down 1, released 0 | X 0–65535 | Y 0–65535 |
| 3 stop | 0 | 0 | 0 |

Key codes include printable ASCII, 8, 9, 13, 27, values 256–265 for Up,
Down, Left, Right, Home, End, Page Up, Page Down, Insert and Delete,
and 273–284 for unmodified function keys. Invalid messages close the session
connection. Disconnect releases the primary button.

The reply contains u16 width and height followed by row-major opaque ARGB
bytes, four bytes per pixel. Two zero dimensions indicate no new frame.
The viewer caps each axis at 4096 and the pixel count at 4,194,304. A guest
exit or stop can close the socket without a final reply. Network I/O runs on
a worker. PIL only renders on demand and never waits for a client to read.
