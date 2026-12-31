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


# What the form offers for a cleaner it recognises. The words are the values of Effort, Tier and Thinking.
_OPTIONS = {
    'effort': ('none', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max'),
    'thinking': ('disabled', 'adaptive'),
    'tier': ('auto', 'default', 'flex', 'priority', 'scale'),
}
# The endpoints the form knows, with the provider it calls them by and the setting only that one has.
_ENDPOINTS = {'OPENAI_RESPONSES': ('openai', 'tier'), 'ANTHROPIC_MESSAGES': ('anthropic', 'thinking')}
_SHAPE = '''
async def process(said: str) -> str:
    chat = Conversation(system=INSTRUCTIONS)
    chat.append_user(f"<transcript>\\n{said.strip()}\\n</transcript>")
    reply = await ENDPOINT.send(chat)
    return reply.text.strip().removeprefix("<transcript>").removesuffix("</transcript>").strip()


if __name__ == "__main__":
    run(process)
'''
_PAIRED = "Path(__file__).with_suffix('.md').read_text(encoding='utf-8')"


def model_info(source):
    """The settings of a cleaner that still has the steps of the supplied ones, or None.

    The form and its real test know what such a script does without running it. A script
    with other steps is a program of its own. Only its source shows what it does.
    """
    found = _template(source)
    return found[0] if found else None


def _template(source):
    """(details, the send call, the syntax tree) for a recognised cleaner. Never infer a model from a folder name."""
    # Inspection can run on the recording start path. The supplied cleaners are under 1 KiB.
    if not isinstance(source, str) or len(source) > 16 * 1024 or 'gruve.post' not in source:
        return None
    from ...post import calls
    try:
        tree = ast.parse(source)
    except (SyntaxError, ValueError, RecursionError):
        return None
    sends = calls.find(tree)
    if len(sends) != 1 or sends[0].kind != 'send' or sends[0].endpoint not in _ENDPOINTS:
        return None
    call, = sends
    provider, own = _ENDPOINTS[call.endpoint]
    settings = calls.settings(call, calls.names(tree))
    if (sorted(item.arg or '' for item in call.call.keywords) != sorted(('model', 'effort', own))
            or call.call.args[1:] or not _model_id(provider, call.model)
            or any(not isinstance(settings[key], calls.SETTINGS[key]) or settings[key].value not in _OPTIONS[key]
                   for key in ('effort', own))):
        return None
    systems = [item for node in ast.walk(tree) if isinstance(node, ast.Call) and ast.unparse(node.func) == 'Conversation'
               for item in node.keywords if item.arg == 'system']
    if len(systems) != 1:
        return None
    system = systems[0].value
    linked = (isinstance(system, ast.Call) and ast.unparse(system.func) == 'prompt' and len(system.args) == 1
              and not system.keywords and isinstance(system.args[0], ast.Constant) and isinstance(system.args[0].value, str))
    if not linked and ast.unparse(system) != _PAIRED:
        return None
    body = tree.body[int(ast.get_docstring(tree) is not None):]
    imports = set()
    while body and isinstance(body[0], ast.ImportFrom):
        imports.add(ast.unparse(body.pop(0)))
    library = {line for line in imports if line.startswith('from gruve.post import ')}
    if len(library) != 1 or imports - library != (set() if linked else {'from pathlib import Path'}):
        return None
    # Compare the steps with the supplied ones, with the prompt and the request taken out.
    shape = ast.parse(ast.unparse(ast.Module(body, [])))
    for node in ast.walk(shape):
        if isinstance(node, ast.Call) and ast.unparse(node.func) == 'Conversation':
            node.keywords = [ast.keyword('system', ast.Name('INSTRUCTIONS'))]
        elif isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute) and node.func.attr == 'send':
            node.func.value, node.keywords = ast.Name('ENDPOINT'), []
    if ast.unparse(shape) != ast.unparse(ast.parse(_SHAPE)):
        return None
    details = dict(provider=provider, model=call.model, effort=settings['effort'].value)
    details[own] = settings[own].value
    return details, call, tree


def _model_id(provider, name):
    # Unrecognized deployments can still be edited as source. Only public-style
    # model identifiers belong in the service's status stream.
    pattern = r'claude-[a-zA-Z0-9_.-]{1,88}' if provider == 'anthropic' else r'(?:gpt-[a-zA-Z0-9]|o[134])[a-zA-Z0-9_.-]{0,90}'
    return isinstance(name, str) and re.fullmatch(pattern, name)


def validate_settings(details):
    """Ask the endpoint itself, so the form and a dictation refuse the same settings in the same words."""
    from ...post import calls
    name = next(key for key, (provider, _) in _ENDPOINTS.items() if provider == details['provider'])
    given = {key: value for key, value in details.items() if key in ('model', 'effort', 'tier', 'thinking') and value is not None}
    for key in given.keys() & _OPTIONS.keys():
        if given[key] not in _OPTIONS[key]:
            raise ValueError(f'Choose a valid {key} for this provider')
    calls.TEXT[name].check(**given)


def configure(source, changes):
    """Edit only the selected literal arguments, preserving comments and line breaks."""
    from ...post import calls
    found = _template(source)
    if not found:
        raise ValueError('Open this custom script as Python to change its configuration')
    details, call, tree = found
    if not isinstance(changes, dict) or set(changes) - (details.keys() - {'provider'}):
        raise ValueError('Choose a setting supported by this cleanup script')
    written = {}
    for key, value in changes.items():
        valid = (_model_id(details['provider'], value) if key == 'model'
                 else isinstance(value, str) and value in _OPTIONS[key])
        if not valid:
            raise ValueError(f'Choose a valid {key} for this provider')
        written[key] = value if key == 'model' else calls.SETTINGS[key](value)
    result = calls.rewrite(source, tree, call, changes=written)
    check_python('cleanup.py', result)
    updated = model_info(result)
    if not updated:
        raise ValueError('Could not update the cleanup settings')
    validate_settings(updated)
    return result
