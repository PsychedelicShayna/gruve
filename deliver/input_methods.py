"""Programs that put finished text into the focused application.

<root>/input-methods/<name>  executables that receive the text on stdin. type,
                             ctrl-v and ctrl-shift-v are built in and
                             regenerated whenever missing.
<root>/active-input-method   symlink to one of them. Absent: recreated
                             pointing at ctrl-shift-v.
"""
import os
from pathlib import Path

from ..core.files import executable, point

INPUT_TIMEOUT = 600  # Typing a long dictation at xdotool's default rate takes minutes.
DEFAULT_INPUT = 'ctrl-shift-v'

# Built-in input methods. Trailing newlines are dropped and one space appended
# so consecutive dictations do not run together. xclip and wl-copy fork to keep
# serving the clipboard, so their output must not hold the pipeline's pipes open.
_PASTE = '''#!/bin/sh
# Built-in GRUVE input method: clipboard, then {keys}.
# Deleting this file is harmless; GRUVE regenerates it. Copy it under a new
# name to customize.
text=$(cat)
if [ -n "$WAYLAND_DISPLAY" ]; then
    printf '%s ' "$text" | wl-copy --type 'text/plain;charset=utf-8' >/dev/null 2>&1 || exit 1
    exec wtype {wtype}
fi
printf '%s ' "$text" | xclip -selection clipboard -in >/dev/null 2>&1 || exit 1
exec xdotool key --clearmodifiers {keys}
'''
BUILTIN_INPUTS = {
    'type': '''#!/bin/sh
# Built-in GRUVE input method: type the text.
# Deleting this file is harmless; GRUVE regenerates it. Copy it under a new
# name to customize.
text=$(cat)
if [ -n "$WAYLAND_DISPLAY" ]; then
    exec wtype -- "$text "
fi
printf '%s ' "$text" | xdotool type --clearmodifiers --file -
''',
    'ctrl-v': _PASTE.replace('{keys}', 'ctrl+v').replace('{wtype}', '-M ctrl -k v -m ctrl'),
    'ctrl-shift-v': _PASTE.replace('{keys}', 'ctrl+shift+v').replace('{wtype}', '-M ctrl -M shift -k v -m shift -m ctrl'),
}


class InputMethods:
    def __init__(self, root):
        self.root = Path(root)
        self.inputs = self.root / 'input-methods'
        self.active_input = self.root / 'active-input-method'

    def ensure_inputs(self):
        self.root.mkdir(parents=True, exist_ok=True)
        self.inputs.mkdir(exist_ok=True)
        for name in BUILTIN_INPUTS:
            if not os.path.lexists(self.inputs / name):
                self.restore(name)
        if not os.path.lexists(self.active_input):
            point(self.active_input, self.inputs / DEFAULT_INPUT)

    def restore(self, name):
        path = self.inputs / name
        path.write_text(BUILTIN_INPUTS[name])
        path.chmod(0o755)

    def input_names(self):
        if not self.inputs.is_dir():
            return []
        return sorted(p.name for p in self.inputs.iterdir() if not p.name.startswith('.') and executable(p))

    def input_method(self):
        if not os.path.lexists(self.active_input):
            return None
        if self.active_input.is_symlink():
            direct = Path(os.path.abspath(self.root / self.active_input.readlink()))
            if direct.parent == self.inputs.absolute():
                return direct.name
        return Path(os.path.realpath(self.active_input)).name

    def resolve_input(self):
        if not os.path.lexists(self.active_input):
            point(self.active_input, self.inputs / DEFAULT_INPUT)
        target = Path(os.path.realpath(self.active_input))
        if not target.exists() and target.name in BUILTIN_INPUTS and target.parent == self.inputs.resolve():
            self.inputs.mkdir(parents=True, exist_ok=True)
            self.restore(target.name)
        if not executable(target):
            raise ValueError(f'active-input-method -> {os.readlink(self.active_input)} is not an executable file')
        return target

    def select_input(self, name):
        path = self.inputs / name
        if name in BUILTIN_INPUTS and not path.exists():
            self.restore(name)
        if not executable(path):
            raise ValueError(f'no executable input method {name!r} in {self.inputs}')
        point(self.active_input, path)
