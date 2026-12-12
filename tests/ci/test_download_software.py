"""Downloader behavior with original synthetic archives; no external network."""
import contextlib
import hashlib
import io
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch
import zipfile

TOOLS = Path(__file__).resolve().parents[2] / "tools"
sys.path.insert(0, str(TOOLS))
import download_software as downloader
import makecpmshortcut as shortcut


class Downloads(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)

    def archive(self, entries):
        path = self.root / "input.zip"
        with zipfile.ZipFile(path, "w") as archive:
            for name, data in entries:
                info = zipfile.ZipInfo("placeholder")
                info.filename = info.orig_filename = name
                archive.writestr(info, data)
        return path

    def test_bad_hash_never_publishes_and_mirror_can_recover(self):
        payload = b"original synthetic data"
        item = dict(filename="file.zip", sha256=hashlib.sha256(payload).hexdigest(),
                    urls=["https://first.example/file", "https://second.example/file"])
        calls = []
        def transfer(url, target, timeout, transport):
            calls.append(url)
            target.write_bytes(b"corrupt" if len(calls) == 1 else payload)
        with patch.object(downloader, "transfer", side_effect=transfer):
            target = downloader.fetch(item, self.root / "cache")
        self.assertEqual(target.read_bytes(), payload)
        self.assertEqual(len(calls), 2)
        self.assertEqual(list(target.parent.iterdir()), [target])
        with patch.object(downloader, "transfer", side_effect=AssertionError("network")):
            self.assertEqual(downloader.fetch(item, target.parent), target)
        target.write_bytes(b"user file")
        with self.assertRaisesRegex(ValueError, "existing download differs"):
            downloader.fetch(item, target.parent)
        self.assertEqual(target.read_bytes(), b"user file")

    def test_failed_transfer_cleans_temporary_files(self):
        item = dict(filename="file.zip", sha256="0" * 64, urls=["https://example.test/a"])
        with patch.object(downloader, "transfer", side_effect=OSError("offline")):
            with self.assertRaisesRegex(ValueError, "offline"):
                downloader.fetch(item, self.root / "cache")
        self.assertEqual(list((self.root / "cache").iterdir()), [])

    def test_zip_paths_devices_case_collisions_and_links_are_rejected(self):
        for bad in ("../escape", "/absolute", "a/../../escape", "a\\escape", "X:escape",
                    "NUL.txt", "dir/COM1", "dir/name.", "dir/name ", "dir//file"):
            with self.subTest(bad=bad):
                path = self.archive([("GOOD.TXT", b"safe"), (bad, b"bad")])
                with self.assertRaises(ValueError):
                    downloader.unpack(path, self.root / "output")
                self.assertFalse((self.root / "output").exists())
        for entries in ([('A.TXT', b'a'), ('a.txt', b'b')],
                        [('DIR', b'a'), ('dir/file', b'b')]):
            with self.assertRaises(ValueError):
                downloader.unpack(self.archive(entries), self.root / "output")
        path = self.root / "link.zip"
        with zipfile.ZipFile(path, "w") as archive:
            link = zipfile.ZipInfo("link")
            link.create_system = 3
            link.external_attr = 0o120777 << 16
            archive.writestr(link, "../escape")
        with self.assertRaisesRegex(ValueError, "special file"):
            downloader.unpack(path, self.root / "output")

    def test_conflicts_abort_before_other_files_are_added(self):
        target = self.root / "output"
        target.mkdir()
        (target / "keep.txt").write_bytes(b"mine")
        path = self.archive([("ADD.TXT", b"new"), ("KEEP.TXT", b"upstream")])
        with self.assertRaisesRegex(ValueError, "keeping existing"):
            downloader.unpack(path, target)
        self.assertFalse((target / "ADD.TXT").exists())
        self.assertEqual((target / "keep.txt").read_bytes(), b"mine")
        (target / "BIN").write_bytes(b"not a folder")
        with self.assertRaisesRegex(ValueError, "parent is a file"):
            downloader.unpack(self.archive([("ADD.TXT", b"new"), ("BIN/TOOL.COM", b"tool")]), target)
        self.assertFalse((target / "ADD.TXT").exists())

    def test_extraction_size_limit_and_corrupt_crc_leave_destination_untouched(self):
        path = self.archive([("ONE.TXT", b"original fixture contents")])
        with patch.object(downloader, "MAX_UNPACKED", 4):
            with self.assertRaisesRegex(ValueError, "extraction limits"):
                downloader.unpack(path, self.root / "output")
        payload = path.read_bytes().replace(b"original fixture contents", b"modified fixture contents")
        path.write_bytes(payload)
        with self.assertRaises(zipfile.BadZipFile):
            downloader.unpack(path, self.root / "output")
        self.assertFalse((self.root / "output").exists())

    def test_destination_link_is_rejected(self):
        path = self.archive([("ONE.TXT", b"fixture")])
        output = self.root / "output"
        original = Path.is_symlink
        def linked(candidate):
            return candidate == output or original(candidate)
        with patch.object(Path, "is_symlink", linked):
            with self.assertRaisesRegex(ValueError, "destination link"):
                downloader.unpack(path, output)
        self.assertFalse(output.exists())

    def test_cpm_uses_existing_files_across_drives_and_user_areas(self):
        disk = self.root / "shared" / "disks"
        prior = disk / "B" / "3"
        prior.mkdir(parents=True)
        (prior / "tool.com").write_bytes(b"existing tool")
        destination = disk / "A" / "0"
        path = self.archive([("TOOL.COM", b"existing tool"), ("NEW.COM", b"new tool")])
        downloader.unpack(path, destination, disk)
        self.assertFalse((destination / "TOOL.COM").exists())
        self.assertEqual((destination / "NEW.COM").read_bytes(), b"new tool")
        downloader.unpack(path, destination, disk)
        self.assertTrue(downloader.installed_cpm(dict(reuse_files={
            "TOOL.COM": hashlib.sha256(b"existing tool").hexdigest(),
            "NEW.COM": hashlib.sha256(b"new tool").hexdigest()}), disk))

    def test_cpm_destination_respects_flat_drive_and_user_zero(self):
        item = dict(install="cpm")
        disk = self.root / "disks"
        (disk / "a").mkdir(parents=True)
        self.assertEqual(downloader.install_destination(item, self.root, self.root, disk, "A"), disk / "a")
        (disk / "a" / "0").mkdir()
        self.assertEqual(downloader.install_destination(item, self.root, self.root, disk, "A"), disk / "a" / "0")

    def test_shared_cpm_resolution_environment_explicit_and_sibling(self):
        checkout = self.root / "pil"
        checkout.mkdir()
        sibling = self.root / "z80-cpm" / "disks"
        sibling.mkdir(parents=True)
        with patch.object(shortcut, "root", checkout), patch.object(shortcut, "default_disk_root", checkout / "cpm_disks"), patch.dict(os.environ, {}, clear=True):
            self.assertEqual(downloader.resolve_disk_root(None), sibling)
            self.assertFalse((checkout / "cpm_disks").exists())
            with patch.dict(os.environ, {"PIL_CPM_DISK": "../other/disks"}):
                self.assertEqual(downloader.resolve_disk_root(None).resolve(), self.root / "other" / "disks")
                self.assertEqual(downloader.resolve_disk_root("explicit"), checkout / "explicit")

    def test_installed_cpm_skips_network_and_second_tree(self):
        disk = self.root / "disks"
        disk.mkdir()
        (disk / "TOOL.COM").write_bytes(b"tool")
        item = dict(id="sample", group="cpm", title="Synthetic", version="1", install="cpm", compatibility="test",
                    reuse_files={"TOOL.COM": hashlib.sha256(b"tool").hexdigest()})
        with patch.object(downloader, "load_catalog", return_value={"packages": [item]}), patch.object(downloader, "fetch", side_effect=AssertionError("network")):
            self.assertEqual(downloader.main(["sample", "--cpm-disk", str(disk)]), 0)
        self.assertEqual(list(disk.iterdir()), [disk / "TOOL.COM"])

    def test_catalog_and_dry_run_never_write_or_fetch(self):
        catalog = downloader.load_catalog()
        self.assertEqual({p['group'] for p in catalog['packages']}, {'dos', 'cpm', 'kolibri', 'reactos', 'legacy'})
        cache = self.root / "cache"
        shared = self.root / "shared"
        with patch.object(downloader, "fetch", side_effect=AssertionError("network")), contextlib.redirect_stdout(io.StringIO()) as output:
            result = downloader.main(["--group", "all", "--unpack", "--dry-run", "--destination", str(cache), "--hd-folder", str(shared), "--cpm-disk", str(self.root / "disks")])
        self.assertEqual(result, 0)
        self.assertIn(str(shared.resolve() / "APPS" / "EDIT"), output.getvalue())
        self.assertFalse(cache.exists())
        self.assertFalse(shared.exists())

    def test_http_and_redirect_downgrade_are_rejected(self):
        for url in ("http://example.test/a", "file:///x", "https://user:pass@example.test"):
            with self.assertRaises(ValueError):
                downloader.secure_url(url)
        handler = downloader.HTTPSRedirect()
        with self.assertRaises(ValueError):
            handler.redirect_request(None, None, 302, "Found", {}, "http://example.test/a")


if __name__ == "__main__":
    unittest.main()
