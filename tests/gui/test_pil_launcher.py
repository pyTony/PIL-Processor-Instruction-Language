"""Synthetic launcher media. No guest or desktop session is started."""
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import Mock, patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "launcher"))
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

    def test_mcc_uses_floppy_and_installed_disk_independently_of_linux(self):
        (self.root / "linux.conf").touch()
        folder = self.images / "mcc-1.0"
        folder.mkdir()
        (folder / "hd40-backup.img").touch()
        for name in ("nocdboot", "hd40.img"):
            card = self.cards()["MCC Linux 1.0"]
            self.assertIn(name, card.detail)
            self.assertFalse(card.command)
            self.assertTrue(card.problem)
            (folder / name).touch()
        card = self.cards()["MCC Linux 1.0"]
        self.assertFalse(card.problem)
        self.assertEqual(card.source, folder / "hd40.img")
        self.assertEqual(card.command, (str(self.engine.resolve()), "--dos-console", "--window",
                                        "--boot", "images/mcc-1.0/nocdboot", "--hd-image",
                                        "images/mcc-1.0/hd40.img", "--rtc-year", "1994", "--fpu", "80387"))
        self.assertIn("ro root=301", card.detail)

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

    def test_edited_launch_can_turn_off_profile_defaults_and_replace_media(self):
        profile = self.root / "linux.conf"
        original = "boot_hd=images/base.img\nmouse=true\nnet=true\nram_mb=128M\nload_state=old.pilstate\n"
        profile.write_text(original)
        (self.images / "new disk.img").touch()
        (self.images / "test.iso").touch()
        card = self.cards()["Linux"]
        values = launcher.settings.defaults(card, self.root)
        self.assertEqual(values["ram"], "128")
        self.assertTrue(values["mouse"] and values["net"])
        values.update(boot="images/new disk.img", cdrom="images/test.iso", mouse=False, net=False,
                      ram="256", disk_mode=launcher.settings.DISK_MODE_COW)
        args, text = launcher.settings.command(card, values, self.root)
        self.assertEqual(args[3:], ("--boot-hd", str(self.images / "new disk.img"),
                                    "--cdrom", str(self.images / "test.iso"), "--cow"))
        for value in ("ram=256", "mouse=false", "net=false"):
            self.assertIn(value, text.splitlines())
        self.assertNotIn("load_state", text)
        self.assertEqual(profile.read_text(), original)
        self.assertEqual(card.command, self.cards()["Linux"].command)
        for ram in ("0", "1025", "1.5", "32\nnet=true"):
            with self.assertRaises(ValueError):
                launcher.settings.command(card, dict(values, ram=ram), self.root)

    def test_configure_missing_media_and_dos_drives(self):
        disk = self.images / "chosen.img"
        disk.touch()
        card = self.cards()["KolibriOS"]
        values = launcher.settings.defaults(card, self.root)
        values.update(boot=str(disk), hd_folder=str(self.images))
        with self.assertRaisesRegex(ValueError, "fixed disk"):
            launcher.settings.command(card, values, self.root)
        values.update(hd_folder="", net=True)
        args, text = launcher.settings.command(card, values, self.root)
        self.assertIn("--boot", args)
        self.assertIn("net=true", text)
        card = self.cards()["DOS"]
        values = launcher.settings.defaults(card, self.root)
        values.update(program="images/chosen.img::SHELL.COM", d="images", args="/K TEST")
        args, text = launcher.settings.command(card, values, self.root)
        self.assertIn(f"program={disk}::SHELL.COM", text)
        self.assertIn(f"d={self.images}", text)
        self.assertIn("args=/K TEST", text)

    def test_auxiliary_tile_settings(self):
        with patch.object(launcher, "WINDOWS", True):
            cards = self.cards()
        fixture = self.images / "chosen file"
        fixture.touch()
        for name, flag in [("Retro", "--dos-catalog"), ("Disk images", "--dos-media"), ("CP/M", "--disk")]:
            card = cards[name]
            values = launcher.settings.defaults(card, self.root)
            self.assertTrue(launcher.settings.fields(name))
            values.update(shell=str(fixture), catalog=str(fixture), image=str(fixture),
                          disk=str(self.images), backspace="bs")
            args, text = launcher.settings.command(card, values, self.root)
            self.assertEqual(args[1], flag)
            self.assertEqual(args[-1], "bs" if name == "CP/M" else str(fixture))
            self.assertFalse(text)

    def test_browser_proxy_is_optional_and_reuses_the_running_listener(self):
        settings = launcher.settings
        values = settings.defaults(self.cards()["Windows 95"], self.root)
        self.assertIsNone(settings.proxy_command(values, self.root))
        values.update(proxy=True, net=False)
        with self.assertRaisesRegex(ValueError, "Networking"):
            settings.proxy_command(values, self.root)
        script = self.root / "programs" / "local_browser" / "host_browser.py"
        script.parent.mkdir(parents=True)
        script.touch()
        values.update(net=True, proxy_url="https://example.org/a?q=one&b=2")
        spec = settings.proxy_command(values, self.root)
        self.assertEqual(spec[0][1:], (str(script), "--port", "8765", "--url", values["proxy_url"]))
        processes = {}
        with patch.object(settings, "listening", return_value=False), patch.object(settings.subprocess, "Popen") as run:
            process = settings.start_proxy(spec, processes)
            process.poll.return_value = None
            process.args = spec[0]
            self.assertIs(settings.start_proxy(spec, processes), process)
            run.assert_called_once()
            self.assertEqual(run.call_args.args[0], spec[0])
            with self.assertRaisesRegex(ValueError, "another URL"):
                settings.start_proxy(settings.proxy_command(dict(values, proxy_url="about:blank"), self.root), processes)
        with patch.object(settings, "listening", return_value=True):
            with self.assertRaisesRegex(ValueError, "in use"):
                settings.start_proxy(spec, {})
        with self.assertRaisesRegex(ValueError, "port"):
            settings.proxy_command(dict(values, proxy_port="65536"), self.root)

    def test_native_browser_is_preferred_and_python_remains_selectable(self):
        settings = launcher.settings
        values = dict(proxy=True, net=True, proxy_port="8765", proxy_url="https://example.org")
        folder = self.root / "programs" / "local_browser"
        native = folder / "native" / "target" / "release" / ("pil-browser.exe" if os.name == "nt" else "pil-browser")
        native.parent.mkdir(parents=True)
        native.touch()
        self.assertEqual(settings.proxy_command(values, self.root)[0],
                         (str(native), "--port", "8765", "--url", "https://example.org"))
        script = folder / "host_browser.py"
        script.touch()
        with patch.dict(os.environ, {"PIL_BROWSER_PYTHON": "1"}):
            self.assertEqual(settings.proxy_command(values, self.root)[0][1], str(script))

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

    def test_fresh_and_resume_enable_child_only_performance_logging(self):
        (self.root / "win95.conf").touch()
        fresh = self.cards()["Windows 95"]
        resume = launcher.Card("Saved", "", "", "", ("pil", "--dos-console", "--window",
                                                     "--load-state", "test.pilstate"))
        with patch.object(launcher.subprocess, "Popen") as run:
            for card in (fresh, resume):
                launcher.launch(card)
                self.assertEqual(run.call_args.kwargs["env"]["PIL_PERF_LOG"], "1")
                self.assertNotIn("PIL_PERF_LOG", os.environ)
            launcher.launch(self.cards()["DOS"])
            self.assertIsNone(run.call_args.kwargs["env"])
            with patch.dict(os.environ, {"PIL_PERF_LOG": "0"}):
                launcher.launch(resume)
                self.assertEqual(run.call_args.kwargs["env"]["PIL_PERF_LOG"], "0")

    def test_graph_opens_newest_complete_samples_without_overwriting_svg(self):
        self.assertEqual(launcher.performance_logs(self.root), [])
        older = self.root / "PILdos-perf-2.csv"
        older.touch()
        os.utime(older, (1, 1))
        (self.root / "other.csv").touch()
        log = self.root / "PILdos-perf-1.csv"
        log.write_text("elapsed_s,interval_s,msteps_s,avg_msteps_s,run_pct,file_pct,"
                       "draw_pct,cap_pct,wait_pct,other_pct,hd0_read,hd0_write,hd1_read,"
                       "hd1_write,cd_read,cd_write\n1,1,1,1,100,0,0,0,0,0,0,0,,,,0\n2,")
        self.assertEqual([p for _, p in launcher.performance_logs(self.root)], [log, older])
        log.with_suffix(".svg").write_text("existing")
        with patch.object(launcher.webbrowser, "open", return_value=True) as browser:
            graph = launcher.open_performance_graph(log)
            self.addCleanup(graph.unlink)
            browser.assert_called_once_with(graph.resolve().as_uri())
            self.assertIn("Throughput", graph.read_text(encoding="utf-8"))
            self.assertEqual(log.with_suffix(".svg").read_text(), "existing")
            with self.assertRaisesRegex(ValueError, "No complete samples"):
                launcher.open_performance_graph(older)
            browser.assert_called_once()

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
        forced = s.command(self.engine, reopened, paths, force=True)
        self.assertIn("--force-load-state", forced)
        ppm = state.with_name(state.name + ".ppm")
        png = state.with_name(state.name + ".png")
        self.assertIsNone(s.thumbnail_path(state))
        png.write_bytes(b"png")
        self.assertEqual(s.thumbnail_path(state), png)
        ppm.write_bytes(b"P6\n1 1\n255\n\x00\x00\x00")
        self.assertEqual(s.thumbnail_path(state), ppm)
        state.write_bytes(state.read_bytes().replace(b"base.img", b"else.img"))
        with self.assertRaisesRegex(ValueError, "changed"):
            s.command(self.engine, reopened, paths)

    def test_snapshot_bounds_and_disk_paths(self):
        import struct
        from pil_launcher import snapshots as s
        outside = self.root / "outside.img"
        outside.touch()
        sibling_dir = self.root / "drive_sibling"
        sibling_dir.mkdir()
        state = self.images / "test.pilstate"

        def make_state(slot, kind, rel_bytes):
            return (struct.pack("<8sIBQIBBQ", b"PILSTAT1", 1, 0, 1 << 20, 1, slot, kind, len(rel_bytes))
                    + rel_bytes + bytes(35))

        # One-level sibling paths are allowed (matching PR #621).
        state.write_bytes(make_state(2, 0, b"../outside.img"))
        snapshot = s.read(state)
        self.assertEqual(s.assignments(snapshot, self.root, database=self.root / "db")[2], outside.resolve())

        state.write_bytes(make_state(3, 1, b"../drive_sibling"))
        snapshot = s.read(state)
        self.assertEqual(s.assignments(snapshot, self.root, database=self.root / "db")[3], sibling_dir.resolve())

        # Deeper traversal, backslashes, and nested .. remain rejected.
        for bad in (b"../../escape.img", b"..\\outside.img", b"sub/../outside.img", b"../"):
            state.write_bytes(make_state(2, 0, bad))
            snapshot = s.read(state)
            self.assertIsNone(s.assignments(snapshot, self.root, database=self.root / "db")[2], bad)

        raw = struct.pack("<8sIBQIBBQ", b"PILSTAT1", 1, 0, 1 << 20, 1, 2, 0, 14)
        state.write_bytes(raw[:-8] + bytes([255]) * 8)
        states, errors = s.discover(self.root)
        self.assertFalse(states)
        self.assertEqual(len(errors), 1)

    def test_snapshot_discovery_sorts_newest_first_and_formats_saved_time(self):
        import os
        import struct
        import time
        from pil_launcher import snapshots as s

        def write_min(path, mtime):
            rel = b"base.img"
            data = (struct.pack("<8sIBQIBBQ", b"PILSTAT1", 1, 0, 1 << 20, 1, 2, 0, len(rel))
                    + rel + bytes(35))
            path.write_bytes(data)
            os.utime(path, (mtime, mtime))

        now = time.time()
        old_state = self.images / "alpha-old.pilstate"
        new_state = self.images / "zeta-new.pilstate"
        write_min(old_state, now - 7200)
        write_min(new_state, now - 180)

        states, errors = s.discover(self.root)
        self.assertEqual(errors, [])
        self.assertEqual([st.path.name for st in states], ["zeta-new.pilstate", "alpha-old.pilstate"])

        ref = 1_800_000_000.0
        self.assertEqual(s.format_saved_time(0.0, ref), "")
        self.assertEqual(s.format_saved_time(-5.0, ref), "")
        self.assertIn("(just now)", s.format_saved_time(ref - 20, ref))
        self.assertIn("(3m ago)", s.format_saved_time(ref - 180, ref))
        self.assertIn("(2h ago)", s.format_saved_time(ref - 7200, ref))
        self.assertIn("(3d ago)", s.format_saved_time(ref - 3 * 86400, ref))
        self.assertIn("(2w ago)", s.format_saved_time(ref - 14 * 86400, ref))
        future = s.format_saved_time(ref + 600, ref)
        self.assertTrue(future and "(" not in future, future)

        label = s.picker_label(s.Snapshot(new_state, (), False, 1 << 20, ref - 180),
                               "images/zeta-new.pilstate", ref)
        self.assertTrue(label.startswith("images/zeta-new.pilstate  —  "), label)
        self.assertTrue(label.endswith("(3m ago)"), label)

    def test_vmdk_and_raw_default_to_private_copies(self):
        vmdk_dir = self.images / "Windows 98"
        vmdk_dir.mkdir()
        (vmdk_dir / "Windows 98.vmdk").touch()
        card = self.cards()["Windows 98"]
        self.assertFalse(card.problem)
        self.assertIn("--boot-hd", card.command)
        self.assertIn("images/Windows 98/Windows 98.vmdk", card.command)
        self.assertIn("--cow-persist", card.command)
        self.assertNotIn("--cow", card.command)
        settings = launcher.settings
        defaults = settings.defaults(card, self.root)
        self.assertEqual(defaults["mode"], "Hard disk")
        self.assertEqual(defaults["disk_mode"], settings.DISK_MODE_AUTO)
        with self.assertRaisesRegex(ValueError, "read-only"):
            settings.command(card, {**defaults, "disk_mode": settings.DISK_MODE_NORMAL}, self.root)
        cow_args, _ = settings.command(card, {**defaults, "disk_mode": settings.DISK_MODE_COW}, self.root)
        self.assertIn("--cow", cow_args)
        self.assertNotIn("--cow-persist", cow_args)
        persist_args, _ = settings.command(card, {**defaults, "disk_mode": settings.DISK_MODE_PERSIST}, self.root)
        self.assertIn("--cow-persist", persist_args)
        self.assertNotIn("--cow", persist_args)

        # Direct writes require an explicit choice.
        raw_img = self.images / "reactos.img"
        raw_img.touch()
        raw_card = self.cards()["ReactOS"]
        raw_defaults = settings.defaults(raw_card, self.root)
        self.assertEqual(raw_defaults["disk_mode"], settings.DISK_MODE_AUTO)
        normal_args, _ = settings.command(raw_card, {**raw_defaults, "disk_mode": settings.DISK_MODE_NORMAL}, self.root)
        self.assertNotIn("--cow", normal_args)
        self.assertNotIn("--cow-persist", normal_args)

    def test_simultaneous_private_sessions_and_promotion(self):
        import struct
        import zlib

        def journal(byte):
            def checked(data):
                return data + struct.pack("<I", zlib.crc32(data))
            return (checked(struct.pack("<8sIIQQI8x", b"PILCOW01", 1, 1, 512, 0, 512))
                    + checked(bytes(8) + bytes([byte]) * 512))

        image = self.images / "tinycore.img"
        image.write_bytes(bytes(512))
        (self.root / "linux.conf").write_text("boot_hd=images/tinycore.img\nnet=true\n")
        command = self.cards()["Linux"].command
        prepare = launcher.settings.automatic_session
        args, (one,) = prepare(command, self.root)
        self.assertIn("--cow-copy", args)
        _, (two,) = prepare(command, self.root)
        self.assertNotEqual(one.private, two.private)
        one.private.parent.mkdir()
        one.private.write_bytes(journal(1))
        two.private.write_bytes(journal(2))
        self.assertIsNone(one.promote())
        with self.assertRaises(ValueError):
            two.promote()
        self.assertEqual(two.private.read_bytes(), journal(2))
        _, (three,) = prepare(command, self.root)
        three.private.write_bytes(journal(3)[:-1])
        with self.assertRaises(ValueError):
            three.promote()
        wrong = bytearray(journal(3))
        wrong[32:36] = (1024).to_bytes(4, "little")
        wrong[44:48] = zlib.crc32(wrong[:44]).to_bytes(4, "little")
        three.private.write_bytes(wrong)
        with self.assertRaisesRegex(ValueError, "geometry"):
            three.promote()
        self.assertEqual(one.default.read_bytes(), journal(1))
        three.private.write_bytes(journal(3))
        backup = three.promote()
        self.assertEqual(backup.read_bytes(), journal(1))
        self.assertEqual(one.default.read_bytes(), journal(3))
        self.assertEqual(image.read_bytes(), bytes(512))
        self.assertEqual(prepare((*command, "--cow"), self.root)[1], ())

    def test_named_session_config_and_terminal(self):
        (self.images / "tinycore.img").touch()
        (self.root / "linux.conf").write_text(
            "boot_hd=images/tinycore.img\nnet=true\ncow_session=test-1\ncow_copy=true\nseparate_terminal=true\n")
        card = self.cards()["Linux"]
        settings = launcher.settings
        values = settings.defaults(card, self.root)
        self.assertEqual(values["disk_mode"], settings.DISK_MODE_COPY)
        args, profile = settings.command(card, values, self.root)
        self.assertIn("cow_session=test-1", profile)
        self.assertIn("cow_copy=true", profile)
        self.assertIn("net=true", profile)
        self.assertIn("--cow-persist", args)
        self.assertEqual(settings.automatic_session(card.command, self.root)[1], ())
        with self.assertRaises(ValueError):
            settings.command(card, {**values, "cow_session": "../bad"}, self.root)
        with patch.object(launcher.subprocess, "Popen") as run:
            launcher.launch(card)
            if launcher.WINDOWS:
                self.assertEqual(run.call_args.kwargs["creationflags"], launcher.subprocess.CREATE_NEW_CONSOLE)
            else:
                self.assertEqual(run.call_args.args[0][:2], ("xterm", "-e"))

    def test_default_window_icon_and_fallback(self):
        app, tk = Mock(), Mock()
        tk.TclError = RuntimeError
        icons = self.root / "launcher" / "icons"
        with patch.object(launcher, "ROOT", self.root), patch.object(launcher, "WINDOWS", True):
            launcher.set_window_icon(app, tk)
            app.iconbitmap.assert_called_once_with(default=str(icons / "PILlauncher.ico"))
            tk.PhotoImage.assert_not_called()
            app.iconbitmap.side_effect = tk.TclError()
            launcher.set_window_icon(app, tk)
            tk.PhotoImage.assert_called_once_with(master=app, file=str(icons / "PILlauncher.png"))
            app.iconphoto.assert_called_once_with(True, tk.PhotoImage.return_value)
        with patch.object(launcher, "WINDOWS", False):
            app.reset_mock()
            tk.PhotoImage.side_effect = tk.TclError()
            launcher.set_window_icon(app, tk)
            app.iconbitmap.assert_not_called()
            app.iconphoto.assert_not_called()

    def test_icons_live_in_contained_launcher_dir_and_catalog_status_works(self):
        root = Path(__file__).resolve().parents[2]
        for stem in ("PILlauncher", "PILdos", "PILcpm", "PILkolibri", "PILlinux"):
            self.assertTrue(launcher.boot.icon_path(root, stem, "png").is_file())
            self.assertTrue(launcher.boot.icon_path(root, stem, "ico").is_file())
        rows, sources = launcher.catalog_status(root)
        self.assertTrue(rows)
        self.assertTrue(sources)
        ids = {row["id"] for row in rows}
        self.assertTrue(set(launcher.STARTER_PACK).issubset(ids))
        for row in rows:
            self.assertIn(row["status"], ("Available", "Cached", "Installed"))

    def test_documentation_links_resolve_dev_and_main_layouts(self):
        root = Path(__file__).resolve().parents[2]
        dev_docs = launcher.documentation_links(root)
        self.assertEqual(len(dev_docs), 7)
        titles = [d["title"] for d in dev_docs]
        self.assertIn("Overview & Features", titles)
        self.assertIn("Usage Reference", titles)
        self.assertIn("Project Milestone Timeline", titles)
        for item in dev_docs:
            self.assertTrue(item["url"].startswith("https://github.com/pyTony/PIL-Processor-Instruction-Language"))
            self.assertIsNotNone(item["path"], f"missing local doc for {item['title']}")
            self.assertTrue(item["path"].is_file())

        # Synthetic exported main layout (docs/*.md and docs/TIMELINE.html without delivery/source/).
        main_root = self.root / "main_export"
        (main_root / "docs").mkdir(parents=True)
        (main_root / "launcher").mkdir(parents=True)
        for rel in ("README.md", "launcher/README.md", "docs/USAGE.md",
                    "docs/EXAMPLES.md", "docs/PYTHON_EXTRAS.md", "docs/CREDITS.md",
                    "docs/TIMELINE.html"):
            (main_root / rel).write_text("doc", encoding="utf-8")
        main_docs = launcher.documentation_links(main_root)
        self.assertEqual(len(main_docs), 7)
        for item in main_docs:
            self.assertIsNotNone(item["path"], f"missing main doc for {item['title']}")
            self.assertTrue(item["path"].is_relative_to(main_root))
            self.assertNotIn("delivery", item["path"].parts)

    def test_snapshot_failure_classification_drive_stripping_and_removal(self):
        import sqlite3
        from pil_launcher import snapshots as s

        state = self.images / "broken.pilstate"
        state.write_bytes(b"PILSTAT1")
        thumb = state.with_name(state.name + ".ppm")
        thumb.write_bytes(b"P6\n1 1\n255\n\x00\x00\x00")
        db = self.root / "media.sqlite"
        with sqlite3.connect(db) as conn:
            conn.execute("CREATE TABLE media (state TEXT, slot INTEGER, identity TEXT, path TEXT, PRIMARY KEY(state, slot))")
            conn.execute("INSERT INTO media VALUES (?,?,?,?)", (str(state.resolve()), 3, "1", "shared_dir"))
        conn.close()

        cmd = (
            str(self.engine), "--dos-console", "--window",
            "--load-state", str(state), "--cow",
            "--hd-folder", str(self.root / "shared_dir"),
            "--cdrom", str(self.images / "sample.iso"),
        )
        self.assertEqual(s.snapshot_path_from_command(cmd), state)
        self.assertIsNone(s.snapshot_path_from_command((str(self.engine), "--dos-console")))

        empty_dir = self.root / "empty_dir"
        no_folder = s.command_without_folder_drive(cmd, empty_dir)
        self.assertEqual(no_folder[no_folder.index("--hd-folder") + 1], str(empty_dir))
        self.assertIn("--cdrom", no_folder)
        self.assertIsNone(s.command_without_folder_drive((str(self.engine), "--load-state", str(state)), empty_dir))

        no_cd = s.command_without_cdrom(cmd)
        self.assertNotIn("--cdrom", no_cd)
        self.assertNotIn(str(self.images / "sample.iso"), no_cd)
        self.assertIn("--hd-folder", no_cd)
        self.assertIsNone(s.command_without_cdrom((str(self.engine), "--load-state", str(state))))

        folder_err = s.classify_resume_failure(
            cmd,
            "shared_dir: contents no longer fit the snapshot's 429-cylinder (211.1 MiB) disk geometry",
        )
        self.assertEqual(
            folder_err,
            {"can_force": False, "can_drop_folder": True, "can_drop_cdrom": False, "can_remove_snapshot": True},
        )

        disk_err = s.classify_resume_failure(cmd, "HD0 (80h) contents changed since save")
        self.assertTrue(disk_err["can_force"])
        self.assertTrue(disk_err["can_remove_snapshot"])

        cd_err = s.classify_resume_failure(cmd, "CD-ROM image sample.iso could not be read")
        self.assertTrue(cd_err["can_drop_cdrom"])
        self.assertTrue(cd_err["can_remove_snapshot"])

        plain_err = s.classify_resume_failure((str(self.engine), "--dos-console"), "disk error")
        self.assertFalse(any(plain_err.values()))

        self.assertTrue(s.is_load_failure(cmd, "HD0 (80h) contents changed since save"))
        self.assertFalse(
            s.is_load_failure(cmd, 'Loaded state from sample.pilstate in 44 ms\nError: "DOS stopped: unimplemented service"')
        )
        self.assertFalse(s.is_load_failure((str(self.engine), "--dos-console"), "disk error"))

        not_snap = self.images / "keep.img"
        not_snap.write_bytes(b"data")
        with self.assertRaises(ValueError):
            s.remove_snapshot(not_snap, database=db)
        self.assertTrue(not_snap.is_file())

        removed = s.remove_snapshot(state, database=db)
        self.assertEqual(set(removed), {state.resolve(), thumb.resolve()})
        self.assertFalse(state.exists())
        self.assertFalse(thumb.exists())
        with sqlite3.connect(db) as conn:
            rows = conn.execute("SELECT * FROM media WHERE state=?", (str(state.resolve()),)).fetchall()
        conn.close()
        self.assertEqual(rows, [])
