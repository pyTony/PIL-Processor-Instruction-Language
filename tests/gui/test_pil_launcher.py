"""Synthetic launcher media. No guest or desktop session is started."""
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
import pil_launcher as launcher


class LauncherTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name) / "test checkout"
        self.images = self.root / "images"
        self.images.mkdir(parents=True)
        self.engine = self.root / "mock engine"
        self.engine.touch()
        env = patch.dict(os.environ, {"PILDOS_ENGINE": str(self.engine),
                                     "PIL_CPM_ENGINE": str(self.engine),
                                     "PIL_CPM_DISK": str(self.root / "disk")}, clear=True)
        env.start()
        self.addCleanup(env.stop)

    def cards(self):
        return {c.name: c for c in launcher.library(self.root)}

    def test_discovery_does_not_create_media_or_guess_an_unrelated_iso(self):
        (self.images / "tinycore.img").write_bytes(bytes(512))
        (self.images / "reactos.iso").touch()
        cards = self.cards()
        self.assertTrue(cards["Linux"].problem)
        self.assertIn("--boot", cards["ReactOS"].command)
        self.assertFalse((self.root / "disk").exists())
        self.assertEqual(len(list(self.images.iterdir())), 2)

    def test_linux_iso_disk_and_profile_precedence(self):
        (self.images / "TinyCore demo.iso").touch()
        disk = self.images / "tinycore.img"
        disk.touch()
        args = self.cards()["Linux"].command
        self.assertIn("images/TinyCore demo.iso", args)
        self.assertIn("--hd-image", args)
        disk.write_bytes(bytes(510) + bytes.fromhex("55aa"))
        self.assertIn("--boot-hd", self.cards()["Linux"].command)
        (self.root / "linux.conf").touch()
        self.assertEqual(self.cards()["Linux"].command[3:], ("--config", "linux.conf"))

    def test_window_invocation_and_missing_engine(self):
        (self.root / "win95.conf").touch()
        (self.images / "reactos.img").touch()
        cards = self.cards()
        self.assertIn("--boot-hd", cards["ReactOS"].command)
        win = cards["Windows 95"]
        self.assertEqual(win.command[1:], ("--dos-console", "--window", "--config",
                                           "win95.conf", "--mouse", "--net"))
        with patch.object(launcher.subprocess, "Popen") as run:
            launcher.launch(win)
            self.assertEqual(run.call_args.args[0], win.command)
            self.assertEqual(run.call_args.kwargs["cwd"], launcher.ROOT)
            self.engine.unlink()
            with self.assertRaises(ValueError):
                launcher.launch(self.cards()["Windows 95"])
            run.assert_called_once()
    def test_snapshot_reconnect_and_fresh_start(self):
        import struct
        from pil_launcher import snapshots as s
        database = self.root / "media.sqlite"
        profile = self.root / "linux.conf"
        profile.write_text("boot_hd=images/base.img\nload_state=images/custom.pilstate\n")
        card = self.cards()["Linux"]
        self.assertIn("--boot-hd", card.command)
        self.assertNotIn("--load-state", card.command)
        state = self.images / "custom.pilstate"
        (self.images / "base.img").touch()
        folder = self.root / "test folder"
        folder.mkdir()
        (self.images / "test.iso").touch()

        def record(slot, kind, value, overlay=False):
            header = struct.pack("<BBQ", slot, kind, len(value)) + value
            header += struct.pack("<QQIIIIBB", 512, slot, 1, 1, 1, 512, 0, overlay)
            return header + (struct.pack("<IQ512x", 1, 0) if overlay else b"")

        state.write_bytes(struct.pack("<8sIBQI", b"PILSTAT1", 1, 1, 1 << 20, 4)
                          + record(0, 2, b"embedded")
                          + record(2, 0, b"base.img", True)
                          + record(3, 1, b"")
                          + record(4, 0, b"test.iso") + b"machine")
        states, errors = s.discover(self.root)
        self.assertEqual(errors, [])
        snapshot, = states
        self.assertTrue(s.matches(snapshot, card.source))
        paths = s.assignments(snapshot, self.root, profile, database)
        with self.assertRaisesRegex(ValueError, "HD1"):
            s.command(self.engine, snapshot, paths)
        s.remember(snapshot, snapshot.disks[2], folder, database)
        reopened = s.read(state)
        paths = s.assignments(reopened, self.root, profile, database)
        args = s.command(self.engine, reopened, paths)
        for flag, expected in [("--hd-folder", folder), ("--cdrom", self.images / "test.iso"),
                               ("--boot-hd", self.images / "base.img"), ("--load-state", state)]:
            self.assertEqual(Path(args[args.index(flag) + 1]), expected.resolve())
        self.assertIn("--net", args)
        self.assertIn("--cow", args)
        self.assertFalse(set(args) & {"--config", "--force-load-state", "--ram", "--cpu"})
        state.write_bytes(state.read_bytes().replace(b"base.img", b"else.img"))
        with self.assertRaisesRegex(ValueError, "changed"):
            s.command(self.engine, reopened, paths)

    def test_snapshot_bounds_and_disk_paths(self):
        import struct
        from pil_launcher import snapshots as s
        outside = self.root / "outside.img"
        outside.touch()
        state = self.images / "test.pilstate"
        raw = struct.pack("<8sIBQIBBQ", b"PILSTAT1", 1, 0, 1 << 20, 1, 2, 0, 14)
        state.write_bytes(raw + b"../outside.img" + bytes(35))
        snapshot = s.read(state)
        self.assertIsNone(s.assignments(snapshot, self.root, database=self.root / "db")[2])
        state.write_bytes(raw[:-8] + bytes([255]) * 8)
        states, errors = s.discover(self.root)
        self.assertFalse(states)
        self.assertEqual(len(errors), 1)
