"""Unit tests for the PIL local browser host bridge helpers."""
from pathlib import Path
import sys
import unittest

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


if __name__ == "__main__":
    unittest.main()
