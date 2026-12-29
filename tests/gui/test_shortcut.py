import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[2]


class ShortcutTests(unittest.TestCase):
    def setUp(self):
        (ROOT / 'target').mkdir(exist_ok=True)
        self.temp = tempfile.TemporaryDirectory(prefix='shortcut-', dir=ROOT / 'target')
        self.addCleanup(self.temp.cleanup)
        self.environment = patch.dict(os.environ, {'PILDOS_CONFIG': '', 'PILDOS_ENGINE': '', 'PILDRIVE': 'driveD'})
        self.environment.start()
        self.addCleanup(self.environment.stop)

    def checkout(self, name):
        root = Path(self.temp.name) / name
        (root / 'tools').mkdir(parents=True)
        (root / 'launcher' / 'icons').mkdir(parents=True)
        shutil.copyfile(ROOT / 'tools/makeshortcut.py', root / 'tools/makeshortcut.py')
        for name in ('tools/PILdos.vbs', 'tools/PILdos.sh', 'launcher/icons/PILdos.ico', 'launcher/icons/PILdos.png'):
            (root / name).write_bytes(b'fixture')
        spec = importlib.util.spec_from_file_location('shortcut_fixture', root / 'tools/makeshortcut.py')
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        return module

    def engine(self, module):
        folder = module.root / 'target/release'
        folder.mkdir(parents=True)
        (folder / ('pil.exe' if sys.platform == 'win32' else 'pil')).write_bytes(b'fixture')

    def test_missing_engine_explains_how_to_build_in_this_checkout(self):
        module = self.checkout('renamed release')
        with self.assertRaisesRegex(SystemExit, 'cargo build --release --locked'):
            module.validate_setup()

    def test_built_engine_is_enough_without_config_or_default_data(self):
        # The setup screen starts from pildos.conf.example when pildos.conf
        # is missing, so no image or drive folder is needed for the shortcut.
        module = self.checkout('pil_main')
        self.engine(module)
        module.validate_setup()

    def test_pildos_engine_overrides_checkout_search(self):
        module = self.checkout('engine elsewhere')
        engine = Path(self.temp.name) / 'elsewhere' / 'pil'
        with patch.dict(os.environ, {'PILDOS_ENGINE': str(engine)}):
            with self.assertRaisesRegex(SystemExit, 'cargo build'):
                module.validate_setup()
            engine.parent.mkdir()
            engine.write_bytes(b'fixture')
            module.validate_setup()

    @unittest.skipIf(sys.platform == 'win32', 'desktop entries are for Linux')
    def test_desktop_entry_runs_launcher_in_a_terminal(self):
        module = self.checkout('desktop entry')
        home = Path(self.temp.name) / 'home'
        with patch.object(module.Path, 'home', return_value=home), \
             patch.object(module, 'desktop_folder', return_value=None), \
             patch.dict(os.environ, {'TERMUX_VERSION': '1', 'PREFIX': ''}):
            module.unix()
        entry = (home / '.local/share/applications/pildos.desktop').read_text()
        self.assertIn('Terminal=true', entry)
        self.assertIn('tools/PILdos.sh', entry)
        widget = (home / '.shortcuts' / 'PIL DOS').read_text()
        self.assertNotIn('termux-x11', widget)
        self.assertIn('tools/PILdos.sh', widget)

    def test_custom_config_does_not_require_default_data_paths(self):
        module = self.checkout('external data')
        self.engine(module)
        (module.root / 'pildos.conf').write_text('program=elsewhere/hello.com\n')
        module.validate_setup()

    def test_relative_config_uses_checkout_not_callers_working_directory(self):
        module = self.checkout('another folder')
        self.engine(module)
        (module.root / 'custom.conf').write_text('program=elsewhere/hello.com\n')
        with patch.dict(os.environ, {'PILDOS_CONFIG': 'custom.conf'}):
            module.validate_setup()
        with patch.dict(os.environ, {'PILDOS_CONFIG': 'missing.conf'}):
            with self.assertRaisesRegex(SystemExit, 'PILDOS_CONFIG does not exist'):
                module.validate_setup()

    @unittest.skipUnless(sys.platform == 'win32' and shutil.which('powershell.exe'), 'Windows shortcuts require PowerShell')
    def test_real_shortcut_tracks_renamed_checkout_with_spaces_and_quotes(self):
        desktop = Path(self.temp.name) / 'desktop'
        desktop.mkdir()
        for name in ('pil_main', "Release build's folder"):
            module = self.checkout(name)
            # Redirect only the output folder; exercise the generated PowerShell
            # and actual WScript shortcut persistence without touching Desktop.
            with patch.object(module.subprocess, 'run') as run:
                module.windows()
            script = run.call_args.args[0][-1]
            destination = "'" + str(desktop).replace("'", "''") + "'"
            script = script.replace("[Environment]::GetFolderPath('Desktop')", destination)
            subprocess.run(['powershell.exe', '-NoProfile', '-Command', script], check=True, capture_output=True)
            path = str(desktop / 'PIL DOS.lnk').replace("'", "''")
            inspect = "$s=(New-Object -ComObject WScript.Shell).CreateShortcut('" + path + "'); @{target=$s.TargetPath;directory=$s.WorkingDirectory;icon=$s.IconLocation} | ConvertTo-Json -Compress"
            result = subprocess.run(['powershell.exe', '-NoProfile', '-Command', inspect], check=True, capture_output=True, text=True)
            link = json.loads(result.stdout.lstrip('\ufeff'))
            self.assertEqual(Path(link['target']), module.root / 'tools/PILdos.vbs')
            self.assertEqual(Path(link['directory']), module.root)
            self.assertEqual(Path(link['icon'].rsplit(',', 1)[0]), module.root / 'launcher/icons/PILdos.ico')

    def test_cpm_and_os_shortcut_scripts_select_part_specific_icons(self):
        cpm_spec = importlib.util.spec_from_file_location('cpm_shortcut', ROOT / 'tools/makecpmshortcut.py')
        cpm = importlib.util.module_from_spec(cpm_spec)
        cpm_spec.loader.exec_module(cpm)
        self.assertEqual(cpm.icon, ROOT / 'launcher/icons/PILcpm.ico')
        self.assertEqual(cpm.png, ROOT / 'launcher/icons/PILcpm.png')
        self.assertTrue(cpm.icon.is_file())
        self.assertTrue(cpm.png.is_file())

        os_spec = importlib.util.spec_from_file_location('os_shortcuts', ROOT / 'tools/make_os_shortcuts.py')
        os_mod = importlib.util.module_from_spec(os_spec)
        os_spec.loader.exec_module(os_mod)
        for slug, stem in [('pil-kolibri', 'PILkolibri'), ('pil-linux', 'PILlinux'), ('pil-custom', 'PILdos')]:
            ico_path, png_path = os_mod.icons_for(slug)
            self.assertEqual(ico_path, ROOT / f'launcher/icons/{stem}.ico')
            self.assertEqual(png_path, ROOT / f'launcher/icons/{stem}.png')
            self.assertTrue(ico_path.is_file())
            self.assertTrue(png_path.is_file())

    def test_os_shortcut_win95_mbr_and_mouse_args(self):
        os_spec = importlib.util.spec_from_file_location('os_shortcuts_ext', ROOT / 'tools/make_os_shortcuts.py')
        os_mod = importlib.util.module_from_spec(os_spec)
        os_spec.loader.exec_module(os_mod)

        fake_root = Path(self.temp.name) / 'checkout'
        (fake_root / 'images').mkdir(parents=True)
        ico_path, png_path = os_mod.icons_for('pil-win95', fake_root)
        self.assertEqual(ico_path, fake_root / 'launcher/icons/PILwin95.ico')
        self.assertEqual(png_path, fake_root / 'launcher/icons/PILwin95.png')

        blank = fake_root / 'images/blank.img'
        blank.write_bytes(bytes(512))
        self.assertFalse(os_mod.has_mbr_boot_signature(blank))
        bootable = fake_root / 'images/boot.img'
        bootable.write_bytes(bytes(510) + b'\x55\xaa')
        self.assertTrue(os_mod.has_mbr_boot_signature(bootable))

        conf = fake_root / 'win95.conf'
        conf.write_text('cpu=686\n', encoding='utf-8')
        with patch.object(os_mod, 'emit_shortcut') as emit:
            os_mod.make_config_shortcut(fake_root, 'pil-win95', 'PIL Windows 95', 'desc', conf, True, mouse=True)
            self.assertEqual(emit.call_args.args[4], ['--config', 'win95.conf', '--mouse', '--net'])
            os_mod.make_shortcut(fake_root, 'pil-linux', 'PIL Linux', 'desc', bootable, '686', 1024, True, mouse=True, boot_hd=True)
            self.assertEqual(emit.call_args.args[4], ['--boot-hd', 'images/boot.img', '--cpu', '686', '--ram', '1024', '--mouse', '--net'])


if __name__ == '__main__':
    unittest.main()
