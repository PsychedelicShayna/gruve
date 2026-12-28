"""Write a GRUVE post-processor as a Python function or a graph of functions."""
from .diagram import Graph, graph, node, paste, source
from .runtime import run
from .value import Value

__all__ = ["Graph", "Value", "graph", "node", "paste", "run", "source"]
