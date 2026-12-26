"""Check the exact RTF generator used by MDWIN, without a Windows desktop."""
from pathlib import Path
import subprocess
import tempfile

src = Path(__file__).resolve().parent
with tempfile.TemporaryDirectory() as work:
    exe = Path(work) / 'render'
    subprocess.run(['gcc', '-DTEST_RTF', src / 'view.c', '-o', exe], check=True)

    def render(data):
        return subprocess.check_output([exe], input=data)

    doc = render(b'# Title\n## Section\n**bold** and `code` [label](url)\n')
    assert br'\fs36 Title' in doc and br'\fs29 Section' in doc
    assert br'\b bold\b0 ' in doc and br'\f1\cf3 code' in doc
    assert br'{\ul\cf4 label}' in doc and b'url' not in doc
    assert b'====' not in doc
    assert b'a' * 100 in render(b'a' * 100)
    code = render(b'```\n' + br'{\field C:\DOCS\README.MD} **literal**' + b'\n```')
    assert br'\{\\field C:\\DOCS\\README.MD\} **literal**' in code
    assert b'Quick start' in render((src.parents[1] / 'README.md').read_bytes())
    assert subprocess.run([exe], input=b'\n' * 10000).returncode == 1
print('RTF checks passed.')
