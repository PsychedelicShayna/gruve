"""Classify real Studio files without importing a user's program or running a command."""
import ast
import os
from pathlib import Path
import re
import shlex
import stat

from ...core.files import executable

MAX_SOURCE = 256 * 1024


def python_header(line):
    """Recognize direct and env Python 3 interpreters, including the -PS fast path."""
    if not line.startswith('#!') or len(line) > 255:
        return False
    try:
        words = shlex.split(line[2:])
    except ValueError:
        return False
    if not words or not words[0].startswith('/'):
        return False
    if words[0] in ('/bin/env', '/usr/bin/env'):
        words = words[1:]
        if words[:1] == ['-S']:
            words = words[1:]
        elif len(words) != 1:
            return False
    return bool(words and re.fullmatch(r'python(?:3(?:\.\d+)?)?', Path(words[0]).name)
                and all(re.fullmatch('-[BbEIOPqSsux]+', option) for option in words[1:]))


def _open(path):
    def regular(name, flags):
        fd = os.open(name, flags | os.O_NOFOLLOW | os.O_NONBLOCK)
        info = os.fstat(fd)
        if not stat.S_ISREG(info.st_mode) or info.st_nlink != 1:
            os.close(fd)
            raise ValueError('Only regular, unlinked Studio files are editable')
        return fd
    return open(path, 'rb', opener=regular)


def python_script(path):
    if path.suffix == '.action' or path.is_symlink() or not executable(path):
        return False
    try:
        with _open(path) as source:
            return python_header(source.readline(256).decode('ascii').rstrip('\r\n'))
    except (OSError, ValueError):
        return False


def identity(info):
    return info.st_dev, info.st_ino, info.st_mode, info.st_size, info.st_mtime_ns, info.st_ctime_ns


def read(path, *, expected=None):
    def check(source):
        if expected is not None and identity(os.fstat(source.fileno())) != expected:
            raise ValueError('File changed during inspection')

    with _open(path) as source:
        check(source)
        data = source.read(MAX_SOURCE + 1)
        check(source)
    if len(data) > MAX_SOURCE:
        raise ValueError(f'{path.name} exceeds the 256 KiB Studio limit')
    if b'\0' in data:
        raise ValueError('Studio can edit text files only')
    return data.decode('utf-8')


def check_python(name, source):
    if not isinstance(source, str) or not python_header(source.partition('\n')[0]):
        raise ValueError('Start the script with a Python 3 interpreter such as #!/usr/bin/env python3')
    if len(source.encode('utf-8')) > MAX_SOURCE:
        raise ValueError('Python scripts must fit in 256 KiB')
    compile(source, name, 'exec', dont_inherit=True)


def paired_prompt(source):
    """Only associate a neighbor if this script addresses its same-stem prompt."""
    try:
        tree = ast.parse(source)
        return any(isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute)
                   and node.func.attr == 'with_suffix'
                   and ast.unparse(node) == "Path(__file__).with_suffix('.md')" for node in ast.walk(tree))
    except (SyntaxError, ValueError, RecursionError):
        return False


def companion(path, *, candidates=None):
    """Only a named, non-executable Markdown companion belongs to a shared script."""
    if not python_script(path):
        return None
    prompt = path.with_suffix('.md')
    if prompt == path or prompt.is_symlink() or not prompt.is_file() or executable(prompt):
        return None
    try:
        if not paired_prompt(read(path)):
            return None
    except (OSError, ValueError):
        return None
    # A Gallery scan has already listed every executable. Standalone file
    # operations still check the directory at the point of use.
    if candidates is None:
        candidates = path.parent.iterdir()
    if any(p != path and not p.name.startswith('.') and p.with_suffix('.md') == prompt
           and python_script(p) for p in candidates):
        return None
    return prompt


def kind(path):
    if path.is_dir():
        return 'pipeline'
    if executable(path):
        if path.suffix == '.action':
            return 'action'
        return 'python' if python_script(path) else 'executable'
    return 'file'


def entry(path, *, prompt=False):
    what = 'prompt' if prompt else kind(path)
    info = path.lstat()
    editable = (what in ('python', 'prompt') and stat.S_ISREG(info.st_mode) and info.st_nlink == 1
                and info.st_size <= MAX_SOURCE)
    return dict(name=path.name, kind=what, editable=editable)


def model_info(source):
    """Recognize declarative cleanup calls. Everything else remains a custom script."""
    try:
        parsed = _template(source)
    except (SyntaxError, TypeError, ValueError, RecursionError):
        return None
    return parsed[0] if parsed else None


_OPTIONS = {
    'effort': ('none', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max'),
    'thinking': ('disabled', 'adaptive'),
    'tier': ('auto', 'default', 'flex', 'priority', 'scale'),
}


def _template(source):
    """Only describe the exact built-in adapter. Never infer a model from a folder name."""
    # Inspection can run on the recording start path. The bundled adapters
    # are under 1 KiB. Keep larger programs editable as ordinary Python.
    if (not isinstance(source, str) or len(source) > 16 * 1024
            or 'gruve' not in source or 'cleanup' not in source):
        return None
    try:
        tree = ast.parse(source)
    except (SyntaxError, ValueError, RecursionError):
        return None
    body = tree.body[int(ast.get_docstring(tree) is not None):]
    imports = []
    while body and isinstance(body[0], (ast.Import, ast.ImportFrom)):
        imports.append(ast.unparse(body.pop(0)))
    local = 'from gruve.shape.filters.cleanup import clean, instructions, run'
    shared = 'from gruve.shape.filters.cleanup import clean, run'
    if (not set(imports).intersection((local, shared))
            or set(imports) - {local, shared, 'from pathlib import Path', 'import os'}):
        return None
    if len(body) != 2 or not isinstance(body[0], ast.FunctionDef) or body[0].name != 'transform':
        return None
    function, main = body
    if (function.decorator_list or getattr(function, 'type_params', None)
            or function.returns is not None and ast.unparse(function.returns) != 'str'
            or ast.unparse(function.args) != 'text: str'
            or len(function.body) != 1 or not isinstance(function.body[0], ast.Return)
            or ast.unparse(main) != "if __name__ == '__main__':\n    raise SystemExit(run(transform))"):
        return None
    call = function.body[0].value
    if (not isinstance(call, ast.Call) or ast.unparse(call.func) != 'clean'
            or len(call.args) != 1 or ast.unparse(call.args[0]) != 'text'):
        return None
    args = {item.arg: item.value for item in call.keywords}
    if len(args) != len(call.keywords):
        return None
    prompt = args.pop('prompt', None)
    linked = (isinstance(prompt, ast.Call) and ast.unparse(prompt.func) == 'instructions'
              and not prompt.keywords and len(prompt.args) == 2 and ast.unparse(prompt.args[0]) == '__file__'
              and isinstance(prompt.args[1], ast.Constant) and isinstance(prompt.args[1].value, str))
    if prompt is None or not linked and ast.unparse(prompt) not in (
            'instructions(__file__)', "Path(__file__).with_suffix('.md').read_text(encoding='utf-8')"):
        return None
    if ((linked or ast.unparse(prompt) == 'instructions(__file__)') and local not in imports
            or ast.unparse(prompt).startswith('Path(') and 'from pathlib import Path' not in imports):
        return None
    if set(args) - {'provider', 'model', 'tier', 'effort', 'thinking'}:
        return None
    details, overrides = {}, {}
    for key, value in args.items():
        if isinstance(value, ast.Constant) and isinstance(value.value, str):
            details[key] = value.value
        elif key in ('effort', 'thinking') and ast.unparse(value) == {
                'effort': "os.getenv('CLEANUP_EFFORT', 'low')",
                'thinking': "os.getenv('CLEANUP_THINKING', 'disabled')"}[key] and 'import os' in imports:
            overrides[key] = value.args[0].value
            details[key] = value.args[1].value
        else:
            return None
    if details.get('provider') not in ('openai', 'anthropic'):
        return None
    if not _model_id(details['provider'], details.get('model', '')):
        return None
    # Both provider functions accept the same call signature. A hand-edited
    # provider change can leave a harmless option from the previous service.
    unused = 'thinking' if details['provider'] == 'openai' else 'tier'
    if unused in details:
        details['ignored'] = [unused]
        details.pop(unused)
        overrides.pop(unused, None)
    if any(k in details and details[k] not in values for k, values in _OPTIONS.items()):
        return None
    if details['provider'] == 'openai':
        details.setdefault('tier', 'priority')
    else:
        details.setdefault('thinking', 'disabled')
    details.setdefault('effort', 'low')
    if overrides:
        details['overrides'] = overrides
    return details, args, call


def _model_id(provider, name):
    # Unrecognized deployments can still be edited as source. Only public-style
    # model identifiers belong in the service's status stream.
    pattern = r'claude-[a-zA-Z0-9_.-]{1,88}' if provider == 'anthropic' else r'(?:gpt-[a-zA-Z0-9]|o[134])[a-zA-Z0-9_.-]{0,90}'
    return isinstance(name, str) and re.fullmatch(pattern, name)


def validate_settings(details):
    """Reject what the provider's own list rules out. A model it does not list is not judged."""
    from ...post import catalog
    provider, model = details['provider'], details['model']
    for name in ('effort', 'tier' if provider == 'openai' else 'thinking'):
        if details.get(name) is not None and details[name] not in _OPTIONS[name]:
            raise ValueError(f'Choose a valid {name} for this provider')
    # This reads the saved list and never asks the provider. Without a list there is nothing to check.
    known = catalog.find(provider, model)
    if not known:
        return
    effort, thinking = details.get('effort'), details.get('thinking')
    if effort is not None and known.efforts is not None and effort not in known.efforts:
        if not known.efforts:
            raise ValueError(f'{model} does not accept an effort setting')
        raise ValueError(f'Choose {_either(known.efforts)} effort for {model}')
    if provider == 'anthropic' and thinking is not None and known.thinking is not None and thinking not in known.thinking:
        usable = [kind for kind in _OPTIONS['thinking'] if kind in known.thinking]
        if not usable:
            raise ValueError(f'{model} does not accept a thinking setting')
        raise ValueError(f'Choose {_either(usable)} thinking for {model}')


def _either(words):
    return ' or '.join(filter(None, (', '.join(words[:-1]), words[-1])))


def switch_provider(source, options):
    """Retarget a recognised clean() in the native source editor. Keep its input and prompt."""
    if not model_info(source):
        raise ValueError("Choose a recognized cleanup script.")
    _, _, call = _template(source)
    provider = options.get("provider")
    if provider not in ("openai", "anthropic") or not _model_id(provider, options.get("model")):
        raise ValueError("Choose a model for this provider.")
    option = "tier" if provider == "openai" else "thinking"
    if set(options) != {"model", "provider", "effort", option}:
        raise ValueError("Check the model settings for this provider.")
    validate_settings(options)
    prompt = next(k.value for k in call.keywords if k.arg == "prompt")
    expression = ast.get_source_segment(source, prompt)
    if expression == "instructions(__file__)":
        expression = "instructions(__file__, 'system-prompt.md')"
    # Keep the adapter's wrapping, key lookup and response handling. Replace the
    # provider-specific arguments as a group so an old setting cannot leak through.
    lines = source.encode().splitlines(keepends=True)
    start = sum(map(len, lines[:call.lineno-1])) + call.col_offset
    end = sum(map(len, lines[:call.end_lineno-1])) + call.end_col_offset
    indent = " " * (call.col_offset + len("clean("))
    updated = (f"clean(text, prompt={expression},\n"
               f"{indent}provider={provider!r}, model={options['model']!r},\n"
               f"{indent}effort={options['effort']!r}, {option}={options[option]!r})")
    raw = source.encode()
    result = (raw[:start] + updated.encode() + raw[end:]).decode()
    check_python("cleanup.py", result)
    if model_info(result) != options:
        raise ValueError("Could not confirm the new cleanup settings.")
    return result


def configure(source, changes):
    """Edit only the selected literal arguments, preserving comments and line breaks."""
    if not model_info(source):
        raise ValueError('Open this custom script as Python to change its configuration')
    details, args, call = _template(source)
    if not isinstance(changes, dict) or set(changes) - (details.keys() - {'provider', 'overrides', 'ignored'}):
        raise ValueError('Choose a setting supported by this cleanup script')
    # AST columns are UTF-8 byte offsets, including when comments contain Unicode.
    lines = source.encode('utf-8').splitlines(keepends=True)
    starts = [0]
    for line in lines:
        starts.append(starts[-1] + len(line))
    edits = []
    missing = []
    for key, value in changes.items():
        valid = (_model_id(details['provider'], value) if key == 'model'
                 else isinstance(value, str) and value in _OPTIONS[key])
        if not valid:
            raise ValueError(f'Choose a valid {key} for this provider')
        if key in args:
            node = args[key]
            edits.append((starts[node.lineno-1] + node.col_offset, starts[node.end_lineno-1] + node.end_col_offset,
                          repr(value).encode()))
        else:
            missing.append(f'{key}={value!r}')
    if missing:
        last = call.keywords[-1].value
        pos = starts[last.end_lineno-1] + last.end_col_offset
        edits.append((pos, pos, (', ' + ', '.join(missing)).encode()))
    data = b''.join(lines)
    for begin, end, replacement in sorted(edits, reverse=True):
        data = data[:begin] + replacement + data[end:]
    result = data.decode('utf-8')
    check_python('cleanup.py', result)
    updated = model_info(result)
    if not updated:
        raise ValueError('Could not update the cleanup settings')
    validate_settings(updated)
    return result
