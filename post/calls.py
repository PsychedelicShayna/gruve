"""Find the endpoint calls written in a node's source, without running it.

Studio's model form, the list of companies a post-processor contacts and the converter all
read the same thing: `endpoints.NAME.send(chat, model="...")` and `judges.ask(endpoints.NAME, ...)`.
Only what is written out is found. An endpoint chosen by a condition stays in the editor.
"""
from __future__ import annotations

import ast
from dataclasses import dataclass

from . import endpoints

TEXT = {name: value for name, value in vars(endpoints).items() if isinstance(value, endpoints.Endpoint)}
DECISIONS = {name: value for name, value in vars(endpoints).items() if isinstance(value, endpoints.DecisionEndpoint)}
ENUMS = {kind.__name__: kind for kind in (endpoints.Effort, endpoints.Thinking, endpoints.Tier)}
SETTINGS = {"effort": endpoints.Effort, "thinking": endpoints.Thinking, "tier": endpoints.Tier}
UNREAD = object()   # A setting that is written, but not as a value this module can read.
JUDGES = ("ask", "ask_all", "pick_one", "pick_several", "rank")
COMPANIES = {"ANTHROPIC_MESSAGES": "Anthropic", "OPENAI_RESPONSES": "OpenAI", "OPENAI_COMPLETIONS": "OpenAI", "CODEX_RESPONSES": "OpenAI",
             "OPENAI_DECISIONS": "OpenAI", "OPENROUTER_COMPLETIONS": "OpenRouter", "OPENROUTER_RESPONSES": "OpenRouter",
             "OPENROUTER_DECISIONS": "OpenRouter", "XAI_COMPLETIONS": "xAI",
             "NEOPROXY": "NeoProxy"}


@dataclass(frozen=True)
class Found:
    """One call. `kind` is "send" or "judge", `endpoint` the constant's name, `target` its expression."""
    kind: str
    endpoint: str
    call: ast.Call
    target: ast.expr

    @property
    def keywords(self):
        return {item.arg: item for item in self.call.keywords if item.arg}

    @property
    def model(self):
        """The model's name when it is written as text, else None."""
        value = getattr(self.keywords.get("model"), "value", None)
        return value.value if isinstance(value, ast.Constant) and isinstance(value.value, str) else None


def bound(tree, exports):
    """Names imported straight from the library and never given another meaning in the file.

    `exports` is {module: names}. The result is {local name: library name}. A file that binds
    the name again anywhere is left out: better to miss a call than to edit somebody's own
    function of the same name.
    """
    imports = {a for stmt in tree.body if isinstance(stmt, ast.ImportFrom) and not stmt.level
               for a in stmt.names if a.name in exports.get(stmt.module, ())}
    found = {}
    for item in imports:
        key = item.asname or item.name
        found[key] = item.name if key not in found else None
    for node in ast.walk(tree):
        if isinstance(node, ast.Name) and isinstance(node.ctx, (ast.Store, ast.Del)):
            found.pop(node.id, None)
        elif isinstance(node, ast.arg):
            found.pop(node.arg, None)
        elif isinstance(node, ast.alias) and node not in imports:
            if node.name == "*":
                return {}
            found.pop(node.asname or node.name.split(".")[0], None)
        elif isinstance(node, (ast.ClassDef, ast.AsyncFunctionDef, ast.FunctionDef,
                               ast.ExceptHandler, ast.MatchAs, ast.MatchStar)):
            found.pop(node.name, None)
    return {key: value for key, value in found.items() if value}


def names(tree):
    """How this file refers to the library: {local name: "endpoints", "judges", "Effort" or a constant's name}."""
    return bound(tree, {"gruve.post": ("endpoints", "judges", *ENUMS),
                        "gruve.post.endpoints": (*TEXT, *DECISIONS, *ENUMS)})


def constant(expr, known):
    """The endpoint constant an expression names, or None."""
    if isinstance(expr, ast.Attribute) and isinstance(expr.value, ast.Name) and known.get(expr.value.id) == "endpoints":
        return expr.attr if expr.attr in TEXT or expr.attr in DECISIONS else None
    if isinstance(expr, ast.Name) and known.get(expr.id) in COMPANIES:
        return known[expr.id]
    return None


def find(tree):
    """Every written-out endpoint call, in source order."""
    known, found = names(tree), []
    for call in ast.walk(tree):
        if not isinstance(call, ast.Call) or not isinstance(call.func, ast.Attribute):
            continue
        owner, method = call.func.value, call.func.attr
        if method == "send" and (name := constant(owner, known)) in TEXT:
            found.append(Found("send", name, call, owner))
        elif (method in JUDGES and isinstance(owner, ast.Name) and known.get(owner.id) == "judges" and call.args
              and (name := constant(call.args[0], known)) in DECISIONS):
            found.append(Found("judge", name, call, call.args[0]))
    return sorted(found, key=lambda item: (item.call.lineno, item.call.col_offset))


def companies(tree):
    """The companies whose endpoints this file names anywhere, also in a condition."""
    known = names(tree)
    return {COMPANIES[name] for expr in ast.walk(tree) if (name := constant(expr, known))}


def models(tree):
    """The models written out in calls, as "company model", for a summary. Lower case company."""
    return {f"{COMPANIES[item.endpoint].lower()} {item.model}" for item in find(tree) if item.model}


def setting(expr, kind, known):
    """What a written setting says: a member of `kind`, None, or UNREAD when it is computed."""
    if isinstance(expr, ast.Constant):
        if expr.value is None:
            return None
        try:
            return kind(expr.value)
        except ValueError:
            return UNREAD
    if isinstance(expr, ast.Attribute) and expr.attr in kind.__members__:
        owner = expr.value
        if isinstance(owner, ast.Name) and known.get(owner.id) == kind.__name__:
            return kind[expr.attr]
        if (isinstance(owner, ast.Attribute) and owner.attr == kind.__name__ and isinstance(owner.value, ast.Name)
                and known.get(owner.value.id) == "endpoints"):
            return kind[expr.attr]
    return UNREAD


def settings(found, known):
    """The settings of one send call as the form shows them. A missing one is None, cache is False."""
    written, result = found.keywords, {}
    for key, kind in SETTINGS.items():
        result[key] = setting(written[key].value, kind, known) if key in written else None
    cache = written.get("cache")
    result["cache"] = (False if cache is None else cache.value.value
                       if isinstance(cache.value, ast.Constant) and type(cache.value.value) is bool else UNREAD)
    return result


def _offsets(text):
    offsets = [0]
    for row in text.splitlines(keepends=True):
        offsets.append(offsets[-1] + len(row.encode()))
    return offsets


def span(text, node, offsets=None):
    """Where a piece of the syntax tree is in the file, in UTF-8 bytes."""
    offsets = offsets or _offsets(text)
    return offsets[node.lineno - 1] + node.col_offset, offsets[node.end_lineno - 1] + node.end_col_offset


def _written(value):
    if isinstance(value, str):
        return '"' + value.replace("\\", "\\\\").replace('"', '\\"') + '"'
    return repr(value)


def rewrite(text, tree, found, *, endpoint=None, changes=None):
    """Change one found call in place and return the new source. Everything else stays as written.

    endpoint: another constant's name, or None to keep it.
    changes:  {keyword: value}. A str or True is written as it is, an Effort, Thinking or Tier
              member as `Effort.LOW`, and None or False takes the keyword out. Keywords that are
              not named here are not touched.
    The names this needs are added to the file's own `from gruve.post import ...` line.
    """
    known, offsets = names(tree), _offsets(text)
    edits, wanted = [], []   # (start, end, new text), and names to import

    def local(name, module):
        """How this file can write a library name, importing it when it does not have it."""
        if have := next((key for key, value in known.items() if value == name), None):
            return have
        line = next((stmt for stmt in tree.body if isinstance(stmt, ast.ImportFrom) and not stmt.level
                     and stmt.module == module), None)
        if line is None and (owner := next((key for key, value in known.items() if value == "endpoints"), None)):
            return f"{owner}.{name}"
        if line is None:
            line = next(stmt for stmt in tree.body if isinstance(stmt, ast.ImportFrom) and not stmt.level
                        and stmt.module == "gruve.post.endpoints")
        if (line, name) not in wanted:
            wanted.append((line, name))
        return name

    if endpoint and endpoint != found.endpoint:
        target = found.target
        if isinstance(target, ast.Attribute):
            start, end = span(text, target, offsets)
            edits.append((span(text, target.value, offsets)[1], end, "." + endpoint))
        else:
            edits.append((*span(text, target, offsets), local(endpoint, "gruve.post.endpoints")))
    call = found.call
    parts = sorted([*call.args, *call.keywords], key=lambda item: (item.lineno, item.col_offset))
    added = []
    for key, value in (changes or {}).items():
        old = found.keywords.get(key)
        if value is None or value is False:
            if old is None:
                continue
            index = parts.index(old)
            start, end = span(text, old, offsets)
            if index:
                start = span(text, parts[index - 1], offsets)[1]
            elif len(parts) > 1:
                end = span(text, parts[1], offsets)[0]
            edits.append((start, end, ""))
            continue
        if isinstance(value, tuple(SETTINGS.values())):
            words = f"{local(type(value).__name__, 'gruve.post')}.{value.name}"
        else:
            words = _written(value)
        if old is None:
            added.append(f", {key}={words}")
        else:
            edits.append((*span(text, old.value, offsets), words))
    if added:
        if not parts:
            raise ValueError("This call has no arguments to add a setting after.")
        end = span(text, parts[-1], offsets)[1]
        edits.append((end, end, "".join(added)))
    for line in {id(line): line for line, _ in wanted}.values():
        end = span(text, line.names[-1], offsets)[1]
        edits.append((end, end, "".join(f", {name}" for owner, name in wanted if owner is line)))
    raw = text.encode()
    # Removing a keyword up to the argument before it can touch that argument's own edit point.
    for start, end, new in sorted(edits, key=lambda edit: (edit[0], edit[1]), reverse=True):
        raw = raw[:start] + new.encode() + raw[end:]
    return raw.decode()
