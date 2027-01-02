"""Include the standalone host proxy in frontend CI on both desktop hosts."""
from pathlib import Path
import shutil
import subprocess
import unittest


class NativeBrowserTests(unittest.TestCase):
    @unittest.skipUnless(shutil.which("cargo"), "Cargo is required to build the optional proxy")
    def test_native_protocol(self):
        crate = Path(__file__).resolve().parents[2] / "programs" / "local_browser" / "native"
        subprocess.run(["cargo", "test", "--locked", "--bin", "pil-browser"], cwd=crate, check=True)

    def test_guest_reconnect_after_frame_and_stop_after_refusal(self):
        """Use a freshly built Win32 client. No Chrome or guest disk needed."""
        import os
        import socket
        import struct

        exe = os.environ.get("PIL_TEST_PILBROW")
        if not exe:
            self.skipTest("Set PIL_TEST_PILBROW to the rebuilt client")
        with socket.socket() as server:
            server.bind(("127.0.0.1", 0))
            server.listen()
            server.settimeout(12)
            address = "127.0.0.1:%d" % server.getsockname()[1]
            client = subprocess.Popen([str(Path(exe).resolve()), address])
            try:
                for attempt in range(3):
                    conn, _ = server.accept()
                    with conn:
                        conn.settimeout(4)
                        with conn.makefile("rb") as stream:
                            hello = stream.read(16)
                        self.assertEqual(len(hello), 16)
                        op, length, width, height, bpp, _ = struct.unpack("<II4H", hello)
                        self.assertEqual((op, length, bpp), (1, 8, 24))
                        self.assertGreater(width * height, 0)
                        if attempt < 2:
                            # A completed frame arms recovery. The third connection
                            # simulates a refused host prompt by closing before COMMIT.
                            conn.sendall(struct.pack("<II", 13, 0))
                        conn.shutdown(socket.SHUT_WR)
                server.settimeout(3)
                with self.assertRaises(socket.timeout):
                    unexpected, _ = server.accept()
                    unexpected.close()
                self.assertIsNone(client.poll())
            finally:
                if client.poll() is None:
                    client.terminate()
                client.wait(timeout=5)
