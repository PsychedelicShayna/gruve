#!/usr/bin/env python3
"""API rewrite route: socket transcript -> xAI profile -> desktop output."""

from __future__ import annotations

import sys
from pathlib import Path


SUPPORT = Path(__file__).resolve().parents[2] / "recipes"
sys.path.insert(0, str(SUPPORT))

from socket_model import main  # noqa: E402


if __name__ == "__main__":
    raise SystemExit(main())
