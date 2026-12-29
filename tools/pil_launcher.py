"""Dev-only forwarding shim; the canonical launcher lives in launcher/pil_launcher.py."""
from pathlib import Path
import sys

_LAUNCHER = Path(__file__).resolve().parents[1] / "launcher"
if str(_LAUNCHER) not in sys.path:
    sys.path.insert(0, str(_LAUNCHER))

from pil_launcher import *  # noqa: E402, F401, F403
import pil_launcher as _impl  # noqa: E402

if __name__ == "__main__":
    _impl.main()
