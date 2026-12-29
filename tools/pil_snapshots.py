"""Dev-only forwarding shim; canonical code lives in launcher/pil_snapshots.py."""
from pathlib import Path
import sys

_LAUNCHER = Path(__file__).resolve().parents[1] / "launcher"
if str(_LAUNCHER) not in sys.path:
    sys.path.insert(0, str(_LAUNCHER))

from pil_snapshots import *  # noqa: E402, F401, F403
