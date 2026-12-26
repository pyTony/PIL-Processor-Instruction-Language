"""Compare both native readers with the PE32 run and known small examples."""
from pathlib import Path
import subprocess
import tempfile

root = Path(__file__).resolve().parents[2]
target = root / 'target'
readers = [target / 'readers' / app for app in ('Native_MDVIEW', 'Native_MDTEXT')]
with tempfile.TemporaryDirectory() as work:
    path = Path(work) / 'TEST.MD'
    for data, expected in [
        (b'# Test\r\n**Hi** [link](path)\n', b'Test\r\n====\r\nHi link\r\n'),
        (b'```sh\n**literal**\n```\n', b'**literal**\r\n'),
        (b'| <img src="a"> | <img src="b"> |\n| **DOS** | Win |\n',
         b'| DOS | Win |\r\n'),
        (b'| <img src="a"> | text |\n', b'|  | text |\r\n'),
        (b'', b''),
        ((root / 'README.md').read_bytes(), None),
        (b'x' * 16385, b'MDView: supply a readable Markdown file up to 16 KiB.\r\n'),
    ]:
        path.write_bytes(data)
        commands = [[target / 'debug/pil', '--run-pe', target / 'mdview/MDTEXT.EXE']]
        commands.extend([app] for app in readers)
        for command in commands:
            result = subprocess.run([*command, path.name], cwd=work, stdout=subprocess.PIPE,
                                    timeout=60)
            if expected is None:
                expected = result.stdout
                assert b'Quick start' in expected
            assert result.stdout == expected, (command, result.stdout[:100])
            assert result.returncode == int(len(data) > 16384), (command, result.returncode)
print('All reader comparisons passed.')
