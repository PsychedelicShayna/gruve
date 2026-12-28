"""Read back from the source what each placed node is called and how it was written.

The graph is drawn by running its source, which gives the edges but not the words. Each placed node
knows the position of the `edge | node` that made it. Here that position is looked up in the syntax
tree, so `quick := words | rewrite(Model("…"))` gives the name `quick` and the text
`rewrite(Model("…"))`. The editor needs both to write the graph back after a change on the canvas.
"""
import ast
import linecache


class Written:
    """One source text, with every `a | b` and `f(a)` findable by its position."""

    def __init__(self, text):
        self.text = text
        self.tree = ast.parse(text)
        self.at = {}
        self.parent = {}
        for parent in ast.walk(self.tree):
            for child in ast.iter_child_nodes(parent):
                self.parent[child] = parent
            if isinstance(parent, (ast.BinOp, ast.Call)):
                self.at[(parent.lineno, parent.col_offset, parent.end_lineno, parent.end_col_offset)] = parent

    def segment(self, part):
        return ast.get_source_segment(self.text, part) or ''

    def read(self, where):
        """(name, text) of the node placed at that position. Either may be None."""
        found = self.at.get(tuple(where[1:]))
        if found is None:
            return None, None
        if isinstance(found, ast.BinOp):
            if not isinstance(found.op, ast.BitOr):
                return None, None
            text = self.segment(found.right)
        else:
            rest = [self.segment(a) for a in found.args[1:]] + [self.segment(k) for k in found.keywords]
            text = self.segment(found.func) + (f'({", ".join(rest)})' if rest else '')
        return self._bound_name(found), text

    def _bound_name(self, expression):
        holder = self.parent.get(expression)
        if isinstance(holder, ast.NamedExpr) and holder.value is expression:
            return holder.target.id
        if (isinstance(holder, ast.Assign) and holder.value is expression and len(holder.targets) == 1
                and isinstance(holder.targets[0], ast.Name)):
            return holder.targets[0].id
        return None


def name_from_source(placed, sources=None):
    """Fill in `name` and `text` of each placed node from the file it was written in.

    `sources` maps a file name to text that is not on disk, such as what is open in the editor.
    """
    written = {}
    for one in placed:
        if one.where is None:
            continue
        file = one.where.file
        if file not in written:
            text = (sources or {}).get(file)
            if text is None:
                text = ''.join(linecache.getlines(file))
            try:
                written[file] = Written(text) if text else None
            except SyntaxError:
                written[file] = None
        if written[file] is not None:
            name, text = written[file].read(one.where)
            one.name = one.name or name
            one.text = one.text or text
