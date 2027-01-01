"""The delivered Rust tree must not depend on unexported development tests."""
import importlib.util
from pathlib import Path
import unittest
import tempfile
from unittest.mock import patch

spec = importlib.util.spec_from_file_location(
    "export_runtime", Path(__file__).resolve().parents[2] / "tools" / "export_runtime.py")
exporter = importlib.util.module_from_spec(spec)
spec.loader.exec_module(exporter)


class RuntimeExportTests(unittest.TestCase):
    def test_runtime_keeps_light_build_without_development_probe(self):
        path = ".cargo/config.toml"
        self.assertIn(path, exporter.PATTERNS)
        config = exporter.strip_dev_sections((exporter.ROOT / path).read_bytes())
        self.assertIn("[profile.light]", config)
        self.assertIn("light = \"build --locked --jobs 1 --profile light --bins --no-default-features\"", config)
        self.assertNotIn("probe", config)
        self.assertNotIn("development", config)

    def test_external_and_inline_tests_and_development_commands_are_removed(self):
        source = ('pub fn entry() {}\n#[cfg(test)]\n'
                  '#[path="../tests/unit/not_delivered.rs"]\nmod tests;\n'
                  '#[cfg(test)]\nmod inline { #[test] fn sample() {} }\n'
                  '#[cfg(feature = "development")]\nfn demo() {}\n'
                  'pub fn after() {}\n')
        files = {"module.rs": source.encode()}
        exporter.filter_sources(files)
        self.assertEqual(files["module.rs"], b"pub fn entry() {}\npub fn after() {}\n")

    def test_program_copy_is_development_only(self):
        self.assertIn("src/host/own_programs.rs", exporter.DEV_FILES)
        files = {path: (exporter.ROOT / path).read_bytes() for path in
                 ("src/lib.rs", "src/host/config.rs", "src/host/config_edit.rs",
                  "src/host/setup.rs", "src/dos.rs")}
        exporter.filter_sources(files)
        for data in files.values():
            for marker in (b"dos_own_programs", b"refresh_own_programs", b"set_environment_path", b"Own programs"):
                self.assertNotIn(marker, data)
        example = (exporter.ROOT / "pildos.conf.example").read_bytes()
        self.assertNotIn(b"own_programs", example)
        self.assertIn(b"D=driveD", example)

    def test_gui_has_no_demo_or_case_controls(self):
        data = exporter.runtime_frontend((exporter.ROOT / "tools/pil_debugger.py").read_bytes())
        for marker in (b"demo hello", b"self.demo", b"cases.json", b"self.case_", b"load_case_index",
                       b"--dos-probe", b"Run DOS Probe"):
            self.assertNotIn(marker, data)
        self.assertIn(b"dos_mode=True", data)
        with self.assertRaises(ValueError):
            exporter.runtime_frontend(b"# dev-only begin\n")

    def test_terminal_has_no_diagnostic_flags(self):
        data = exporter.runtime_frontend(
            (exporter.ROOT / "tools/dos_terminal.py").read_bytes(),
            "tools/dos_terminal.py",
        )
        for marker in (b"'--stop-log'", b"'--profile'", b"'--ignore-unassigned-out'"):
            self.assertNotIn(marker, data)

    def test_delivery_matches_exactly_except_for_workflow(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            exported, checkout = root / 'export', root / 'checkout'
            for folder in (exported, checkout):
                folder.mkdir()
                (folder / 'payload').write_bytes(b'runtime')
            names = b'payload\0.github/workflows/runtime.yml\0'
            with patch.object(exporter.subprocess, 'check_output', return_value=names) as listing:
                exporter.check_tree(exported, checkout)
                listing.return_value = names + b'tests/leaked.rs\0'
                with self.assertRaisesRegex(SystemExit, 'leaked.rs'):
                    exporter.check_tree(exported, checkout)
                listing.return_value = names
                (checkout / 'payload').write_bytes(b'changed')
                with self.assertRaisesRegex(SystemExit, 'Changed.*payload'):
                    exporter.check_tree(exported, checkout)

    def test_runtime_ships_contained_launcher_and_single_shortcut_maker(self):
        patterns = set(exporter.PATTERNS)
        for expected in (
            "launcher/README.md",
            "launcher/PILlauncher.cmd",
            "launcher/PILlauncher.sh",
            "launcher/make_launcher_shortcut.py",
            "launcher/pil_launcher.py",
            "tools/plot_perf.py",
            "launcher/pil_launch_settings.py",
            "launcher/pil_snapshots.py",
            "launcher/pil_media.py",
            "launcher/pil_installer.py",
            "launcher/icons/*.ico",
            "launcher/icons/*.png",
        ):
            self.assertIn(expected, patterns)
        for removed in (
            "tools/makeshortcut.py",
            "tools/make_retro_shortcut.py",
            "tools/makecpmshortcut.py",
            "tools/PILdos.ico",
            "tools/PILdos.png",
        ):
            self.assertNotIn(removed, patterns)
