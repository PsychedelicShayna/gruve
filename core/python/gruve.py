"""The whole repository as one Python package.

Only this folder goes on PYTHONPATH. `gruve.hear.vad` is then `hear/vad.py`, and general
folder names such as `core` or `apps` never become importable for the programs we start.
"""
from pathlib import Path

__path__ = [str(Path(__file__).resolve().parents[2])]
