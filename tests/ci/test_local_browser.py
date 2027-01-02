"""Unit tests for the PIL local browser host bridge helpers."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import select
import socket
import struct
import sys
import tempfile
import unittest
import urllib.error
import urllib.request

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "programs" / "local_browser"))
import host_browser  # noqa: E402


class LocalBrowserTests(unittest.TestCase):
    def test_encode_ansi_title_uses_cp1252_and_strips_soft_hyphen(self):
        title = "Tämä kylätie jä\u00adädytti turistit – katso video"
        encoded = host_browser.encode_ansi_title(title)
        self.assertEqual(encoded, "Tämä kylätie jäädytti turistit – katso video".encode("cp1252"))
        self.assertNotIn(b"\xc3\xa4", encoded)
        self.assertNotIn(b"\xad", encoded)

    def test_encode_ansi_title_replaces_unencodable_chars_and_truncates(self):
        encoded = host_browser.encode_ansi_title("Hello \U0001f600 world", limit=8)
        self.assertEqual(encoded, b"Hello ? ")
        self.assertEqual(len(encoded), 8)

    def test_direct_video_preview_backpressure_and_fallback(self):
        class Capture:
            calls = []

            def capture_video_i420(self, x, y, w, h, sw, sh):
                self.calls.append((sw, sh))
                return bytes([80]) * (sw * sh * 3 // 2)

        rect = (2, 4, 1280, 720)
        browser = Capture()
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            listener.listen()
            listener.settimeout(2)
            direct = host_browser.DirectVideo(listener.getsockname()[1], 30)
            self.addCleanup(direct.close)
            preview = direct.step(browser, rect)
            self.assertEqual(struct.unpack("<6HBB", preview[:14]), (*rect, 160, 90, 1, 0))
            with listener.accept()[0] as peer:
                peer.settimeout(2)
                token = preview[-16:]
                self.assertEqual(token[:4], b"DV01")
                self.assertEqual(host_browser.recv_exact(peer, 20), token + bytes(4))
                self.assertEqual(direct.step(browser, rect), b"")
                self.assertEqual(browser.calls, [(160, 90)])
                peer.sendall(b"+")
                self.assertTrue(select.select([direct.sock], [], [], 2)[0])
                # Drain concurrently even with small OS socket buffers.
                size = 1280 * 720 * 3 // 2
                with ThreadPoolExecutor(1) as pool:
                    wire = pool.submit(host_browser.recv_exact, peer, 20 + size)
                    self.assertEqual(direct.step(browser, rect), b"")
                    self.assertEqual(wire.result(), token + struct.pack("<HH", 1280, 720) + bytes([80]) * size)
                self.assertEqual(direct.step(browser, rect), b"")
                self.assertEqual(len(browser.calls), 2)
                direct.waiting -= 3
                self.assertIsNone(direct.step(browser, rect))
                self.assertIsNone(direct.sock)
                self.assertIsNone(direct.step(browser, rect))

    def test_direct_video_adapts_and_defaults_off(self):
        video = host_browser.DirectVideo(0, 30)
        self.assertIsNone(video.step(None, (0, 0, 640, 480)))
        for _ in range(6):
            video.adapt(0.06)
        self.assertEqual(video.sizes[video.level], (640, 360))
        for _ in range(45):
            video.adapt(0.01)
        self.assertEqual(video.sizes[video.level], (960, 540))

    def test_video_overlay_geometry_helpers(self):
        self.assertEqual(host_browser.clamp_video_rect([-10, 20, 200, 150], 320, 240), (0, 20, 190, 150))
        self.assertEqual(host_browser.clamp_video_rect([300, 200, 100, 100], 320, 240), None)
        self.assertEqual(host_browser.clamp_video_rect(None, 320, 240), None)
        sw, sh = host_browser.compute_overlay_src_size(640, 360)
        self.assertEqual((sw % 2, sh % 2), (0, 0))
        self.assertLessEqual(sw, host_browser.OVERLAY_MAX_W)
        self.assertLessEqual(sh, host_browser.OVERLAY_MAX_H)
        self.assertEqual((sw, sh), (416, 234))
        bw, bh = host_browser.compute_overlay_src_size(1280, 720, max_w=800, max_h=600)
        self.assertEqual((bw % 2, bh % 2), (0, 0))
        self.assertLessEqual((bw * bh * 3) // 2, host_browser.OVERLAY_MAX_BYTES)
        self.assertTrue(host_browser.tile_covered_by_rect(64, 64, 64, 64, (0, 0, 200, 200)))
        self.assertFalse(host_browser.tile_covered_by_rect(192, 64, 64, 64, (0, 0, 200, 200)))

    def test_image_to_i420_solid_frame(self):
        if host_browser.Image is None:
            self.skipTest("Pillow not installed")
        img = host_browser.Image.new("RGB", (64, 48), (128, 128, 128))
        yuv = host_browser.image_to_i420(img, 32, 24)
        self.assertEqual(len(yuv), 32 * 24 + 16 * 12 * 2)
        y_end = 32 * 24
        u_end = y_end + 16 * 12
        self.assertTrue(all(120 <= b <= 136 for b in yuv[:y_end]))
        self.assertTrue(all(124 <= b <= 132 for b in yuv[y_end:u_end]))
        self.assertTrue(all(124 <= b <= 132 for b in yuv[u_end:]))

    def test_image_to_i420_bt601_limited_range(self):
        if host_browser.Image is None:
            self.skipTest("Pillow not installed")
        cases = [
            ((0, 0, 0), (16, 16), (128, 128), (128, 128)),
            ((255, 255, 255), (235, 235), (128, 128), (128, 128)),
            ((255, 0, 0), (79, 83), (88, 92), (238, 242)),
        ]
        for rgb, y_rng, u_rng, v_rng in cases:
            img = host_browser.Image.new("RGB", (16, 16), rgb)
            yuv = host_browser.image_to_i420(img, 16, 16)
            y_end = 16 * 16
            u_end = y_end + 8 * 8
            self.assertTrue(y_rng[0] <= yuv[0] <= y_rng[1], f"{rgb}: Y={yuv[0]}")
            self.assertTrue(u_rng[0] <= yuv[y_end] <= u_rng[1], f"{rgb}: U={yuv[y_end]}")
            self.assertTrue(v_rng[0] <= yuv[u_end] <= v_rng[1], f"{rgb}: V={yuv[u_end]}")

    def test_build_browser_args_audio_flag(self):
        unmuted = host_browser.build_browser_args(
            "chrome", 800, 600, 9222, "profile_dir", "https://example.com"
        )
        self.assertNotIn("--mute-audio", unmuted)
        self.assertNotIn("--disable-gpu", unmuted)
        self.assertIn("--autoplay-policy=no-user-gesture-required", unmuted)
        self.assertIn("--headless=new", unmuted)
        self.assertIn("--window-size=800,600", unmuted)
        self.assertIn("--remote-debugging-port=9222", unmuted)
        self.assertIn("--user-data-dir=profile_dir", unmuted)
        self.assertEqual(unmuted[-1], "https://example.com")

        muted = host_browser.build_browser_args(
            "chrome",
            800,
            600,
            9222,
            "profile_dir",
            "https://example.com",
            mute_audio=True,
            disable_gpu=True,
        )
        self.assertIn("--mute-audio", muted)
        self.assertIn("--disable-gpu", muted)

    def test_select_overlay_video_filters_muted_previews_and_offscreen(self):
        self.assertIsNone(host_browser.select_overlay_video((10, 20, 320, 180, True), 800, 600))
        self.assertEqual(
            host_browser.select_overlay_video((10, 20, 320, 180, False), 800, 600),
            (10, 20, 320, 180),
        )
        self.assertEqual(
            host_browser.select_overlay_video((10, 20, 640, 360, True), 800, 600),
            (10, 20, 640, 360),
        )
        self.assertIsNone(host_browser.select_overlay_video((0, 700, 640, 360, False), 800, 600))

    def test_parse_byte_range(self):
        self.assertEqual(host_browser.parse_byte_range("bytes=0-9", 100), (0, 9))
        self.assertEqual(host_browser.parse_byte_range("bytes=90-", 100), (90, 99))
        self.assertEqual(host_browser.parse_byte_range("bytes=-15", 100), (85, 99))
        self.assertIsNone(host_browser.parse_byte_range("bytes=100-110", 100))
        self.assertIsNone(host_browser.parse_byte_range("bytes=50-20", 100))
        self.assertIsNone(host_browser.parse_byte_range("invalid", 100))
        self.assertIsNone(host_browser.parse_byte_range(None, 100))

    def test_local_media_server_supports_full_and_range_requests(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            sample = Path(tmpdir) / "clip.bin"
            sample.write_bytes(b"0123456789abcdef")
            server, url = host_browser.start_local_media_server(tmpdir)
            try:
                with urllib.request.urlopen(url + "clip.bin", timeout=5) as resp:
                    self.assertEqual(resp.status, 200)
                    self.assertEqual(resp.headers.get("Accept-Ranges"), "bytes")
                    self.assertEqual(resp.read(), b"0123456789abcdef")

                req = urllib.request.Request(url + "clip.bin", headers={"Range": "bytes=4-9"})
                with urllib.request.urlopen(req, timeout=5) as resp:
                    self.assertEqual(resp.status, 206)
                    self.assertEqual(resp.headers.get("Content-Range"), "bytes 4-9/16")
                    self.assertEqual(resp.read(), b"456789")

                bad = urllib.request.Request(url + "clip.bin", headers={"Range": "bytes=50-60"})
                with self.assertRaises(urllib.error.HTTPError) as ctx:
                    urllib.request.urlopen(bad, timeout=5)
                self.assertEqual(ctx.exception.code, 416)
                ctx.exception.close()
            finally:
                server.shutdown()
                server.server_close()


if __name__ == "__main__":
    unittest.main()
