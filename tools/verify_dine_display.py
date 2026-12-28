"""Exercise a running console with a disposable DOS guest and DDS1."""
import argparse
import os
from pathlib import Path
import re
import socket
import struct
import subprocess
import tempfile


def receive(sock, size):
    data = bytearray()
    while len(data) < size:
        chunk = sock.recv(size - len(data))
        if not chunk:
            raise EOFError("display closed during a frame")
        data.extend(chunk)
    return data


def pull(sock, events=()):
    sock.sendall(bytes([len(events)]) + b"".join(struct.pack(">BBHH", *e) for e in events))
    w, h = struct.unpack(">HH", receive(sock, 4))
    assert w <= 4096 and h <= 4096
    return w, h, receive(sock, w*h*4)


def check(engine):
    with tempfile.TemporaryDirectory() as work:
        guest = Path(work) / "screen.com"
        # Wait in text mode, set mode 13h, draw a red pixel, wait and exit.
        guest.write_bytes(bytes.fromhex(
            "31 c0 cd 16 b8 13 00 cd 10 b8 00 a0 8e c0 26 c6 06 00 00 04 "
            "31 c0 cd 16 b8 00 4c cd 21"))
        with subprocess.Popen([engine, "--dos-console", "--mouse", str(guest)],
                              cwd=work, env=dict(os.environ, DINE_TEXT="viewer"),
                              stdin=subprocess.DEVNULL, stderr=subprocess.PIPE) as pil:
            try:
                line = pil.stderr.readline()
                match = re.search(rb"(\d+)-(\d{12})", line)
                assert match, line
                address = ("127.0.0.1", int(match[1]))
                hello = b"DDS1" + match[2]
                with socket.create_connection(address, 5) as sock:
                    sock.sendall(hello[:-1] + b"x")
                    assert not sock.recv(1)
                with socket.create_connection(address, 5) as sock:
                    sock.sendall(hello)
                    assert receive(sock, 4) == b"DDS1"
                    sock.sendall(b"\x21")
                    assert not sock.recv(1)
                with socket.create_connection(address, 5) as sock:
                    sock.sendall(hello)
                    assert receive(sock, 4) == b"DDS1"
                    w, h, pixels = pull(sock)
                    assert w >= 640 and h >= 200 and pixels[0] == 255, (w,h)
                    w,h,pixels = pull(sock, [(1, 0, 13, 0)])
                    for _ in range(20):
                        if (w,h) == (320,200):
                            break
                        w,h,pixels = pull(sock)
                    assert (w,h) == (320,200), (w,h)
                    assert pixels[:4] == bytes.fromhex("ff aa 00 00"), pixels[:4]
                    assert pull(sock) == (0,0,b"")
                assert pil.poll() is None
                with socket.create_connection(address, 5) as sock:
                    sock.sendall(hello)
                    assert receive(sock, 4) == b"DDS1"
                    assert pull(sock) == (w,h,pixels)
                    pull(sock, [(2,1,100,200), (2,0,100,200)])
                    sock.sendall(bytes.fromhex("01 01 00 00 1b 00 00"))
                    assert pil.wait(timeout=5) == 0
            finally:
                if pil.poll() is None:
                    pil.kill()
    print("DDS1 text, graphics, key input and reconnect passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--engine", type=Path, default=Path("target/light/pil.exe" if os.name == "nt" else "target/light/pil"))
    check(parser.parse_args().engine.resolve())
