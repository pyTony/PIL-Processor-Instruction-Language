"""Tests for launcher/pil_installer.py and launcher/make_launcher_shortcut.py."""
import io
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import MagicMock, patch
import zipfile

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "launcher"))
import make_launcher_shortcut as shortcut
import pil_installer as installer


class PilInstallerTests(unittest.TestCase):
    def test_detect_environment_reports_expected_keys(self):
        with tempfile.TemporaryDirectory() as tmp:
            info = installer.detect_environment(Path(tmp))
            for key in ("git", "rustc", "cargo", "c_toolchain", "python", "tkinter", "x11_dev", "pil_engine", "pil_cpm"):
                self.assertIn(key, info)
            self.assertTrue(info["python"].available)
            self.assertFalse(info["pil_engine"].available)

    def test_prerequisite_plan_windows_with_and_without_python(self):
        missing = {
            "rustc": installer.ToolStatus("Rust", False),
            "cargo": installer.ToolStatus("Cargo", False),
            "c_toolchain": installer.ToolStatus("C Build Tools", False),
            "python": installer.ToolStatus("Python", True),
            "tkinter": installer.ToolStatus("Tkinter", False),
            "x11_dev": installer.ToolStatus("X11", True),
        }
        steps = installer.prerequisite_install_plan(
            missing, include_rust=True, include_python=False, include_build_tools=True, platform_name="win32"
        )
        names = [s.name for s in steps]
        self.assertEqual(names, ["Rust & Cargo", "Visual Studio 2022 Build Tools (C Linker)"])

        steps_py = installer.prerequisite_install_plan(
            missing, include_rust=True, include_python=True, include_build_tools=True, platform_name="win32"
        )
        self.assertIn("Python 3.12 (with Tk)", [s.name for s in steps_py])
        self.assertTrue(all(s.command[0] == "winget" for s in steps_py))

    def test_prerequisite_plan_linux_all_pkg_managers(self):
        missing = {
            "rustc": installer.ToolStatus("Rust", False),
            "cargo": installer.ToolStatus("Cargo", False),
            "c_toolchain": installer.ToolStatus("C Build Tools", False),
            "python": installer.ToolStatus("Python", True),
            "tkinter": installer.ToolStatus("Tkinter", False),
            "x11_dev": installer.ToolStatus("X11", False),
        }
        for pm, expect_tk in [
            ("apt-get", "python3-tk"),
            ("dnf", "python3-tkinter"),
            ("pacman", "tk"),
            ("zypper", "python3-tk"),
        ]:
            with self.subTest(pm=pm):
                steps = installer.prerequisite_install_plan(
                    missing, include_rust=True, include_python=True,
                    include_build_tools=True, platform_name="linux", pkg_manager=pm,
                )
                self.assertEqual(len(steps), 2)
                self.assertIn(expect_tk, steps[0].command)
                self.assertIn("rustup.rs", " ".join(steps[1].command))

    def test_safe_extract_zipball_strips_top_dir_and_rejects_traversal(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            good_zip = root / "good.zip"
            with zipfile.ZipFile(good_zip, "w") as zf:
                zf.writestr("PIL-main/README.md", "hello")
                zf.writestr("PIL-main/launcher/pil_media.py", "# ok\n")
            dest = root / "out"
            count = installer._safe_extract_zipball(good_zip, dest)
            self.assertEqual(count, 2)
            self.assertEqual((dest / "README.md").read_text(), "hello")
            self.assertTrue((dest / "launcher" / "pil_media.py").is_file())

            bad_zip = root / "bad.zip"
            with zipfile.ZipFile(bad_zip, "w") as zf:
                zf.writestr("PIL-main/../../evil.txt", "nope")
            with self.assertRaisesRegex(ValueError, "unsafe archive path"):
                installer._safe_extract_zipball(bad_zip, root / "bad_out")

    def test_update_pil_main_rejects_dirty_repo_and_bad_branch(self):
        with self.assertRaisesRegex(ValueError, "invalid branch"):
            installer.update_pil_main(Path("."), branch="../bad")
        with tempfile.TemporaryDirectory() as tmp:
            dest = Path(tmp)
            (dest / ".git").mkdir()
            fake_status = MagicMock(returncode=0, stdout=" M README.md\n", stderr="")
            with patch.object(installer.shutil, "which", return_value="git"), \
                 patch.object(installer.subprocess, "run", return_value=fake_status):
                with self.assertRaisesRegex(ValueError, "uncommitted changes"):
                    installer.update_pil_main(dest, branch="main")

    def test_build_pil_invokes_cargo_release_and_optional_cpm(self):
        calls = []

        def fake_run(cmd, cwd, log):
            calls.append((cmd, cwd))
            return 0

        with patch.object(installer.shutil, "which", return_value="cargo"), \
             patch.object(installer, "_run_stream", side_effect=fake_run):
            installer.build_pil(ROOT, release=True, build_cpm=True, log=lambda _: None)
        self.assertEqual(len(calls), 2)
        self.assertEqual(calls[0][0], ["cargo", "build", "--locked", "--release"])
        self.assertEqual(calls[1][0], ["cargo", "build", "--locked", "-p", "pil-z80", "--example", "pil_cpm", "--release"])

    def test_single_launcher_shortcut_scripts(self):
        script, win_launcher, win_icon = shortcut.windows_shortcut_script(ROOT)
        self.assertEqual(win_launcher, ROOT / "launcher" / "PILlauncher.cmd")
        self.assertEqual(win_icon, ROOT / "launcher" / "icons" / "PILlauncher.ico")
        self.assertIn(str(win_icon), script)
        self.assertIn("PIL Launcher.lnk", script)
        self.assertIn("PILlauncher.cmd", script)

        entry, ux_launcher, ux_icon = shortcut.unix_desktop_entry(ROOT)
        self.assertEqual(ux_launcher, ROOT / "launcher" / "PILlauncher.sh")
        self.assertEqual(ux_icon, ROOT / "launcher" / "icons" / "PILlauncher.png")
        self.assertIn(str(ux_icon), entry)
        self.assertIn("Name=PIL Launcher", entry)
        self.assertIn("Terminal=false", entry)


if __name__ == "__main__":
    unittest.main()
