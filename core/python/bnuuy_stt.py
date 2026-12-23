"""Temporary: installed filters still import these modules by the name they had before GRUVE.

Remove this file once no filter in the settings folder says `bnuuy_stt`.
"""
import sys

from gruve.shape import decisions, inference
from gruve.shape.vim import filter as vim_filter

__path__ = []
for _module in (decisions, inference, vim_filter):
    # Under both names it is the same module, so nothing is loaded twice.
    sys.modules[f"bnuuy_stt.{'vim_filter' if _module is vim_filter else _module.__name__.rpartition('.')[2]}"] = _module
