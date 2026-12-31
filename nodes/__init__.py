"""The nodes of the visual editor, and what a graph file imports.

    from gruve.nodes import *

    @node
    def process(transcript: str) -> None:
        transcript |> strip |> paste

`python -m gruve.nodes` lists every node with what goes in and what comes out.
"""
from typing import Any

from . import prelude as _prelude
from . import ready as _ready  # noqa: F401  Its nodes join the others when it is read.
from .build import NODES as _nodes
from .build import node, outputs, primitive
from .prelude import Endpoint
from .spec import INPUT, By, NodeProblem, unwired


class _Nodes:
    """Every node by its name, also where something else in a graph has that name: `nodes.text("hey")`."""

    def __getattr__(self, name):
        if name in _nodes:
            return _nodes[name]
        from . import mine
        return getattr(mine, name)


nodes = _Nodes()
globals().update(_nodes)
globals().update({item.__name__: item for item in _prelude.CHOICES})

__all__ = ["Any", "By", "Endpoint", "INPUT", "NodeProblem", "node", "nodes", "outputs", "primitive", "unwired", *_nodes,
           *(item.__name__ for item in _prelude.CHOICES)]
