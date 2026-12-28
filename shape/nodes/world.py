"""Where nodes reach outside: models, the window in front, the clipboard, files.

There are two worlds. In a `Rehearsal` nothing leaves: acts are only shown, and stand-ins answer for
the models. In `ForReal` it all happens, through the same parts of GRUVE that dictation uses.
"""
from __future__ import annotations

import os
from pathlib import Path
import re
import subprocess

FILLERS = re.compile(r'\b(?:u+m+|u+h+|erm+|you know|I mean|basically|like,)\s*,?\s*', re.I)
TWICE = re.compile(r"\b([\w']+)((?:[ ,]+\1\b)+)", re.I)
THINKING = {'none': .4, 'low': 1, 'medium': 1.8, 'high': 3, 'xhigh': 4.5, 'max': 7}


def tidy(text: str) -> str:
    """What a stand-in says for a model: the words without the stumbling. No model is involved."""
    text = TWICE.sub(r'\1', FILLERS.sub('', text)).strip(' ,\n')
    text = re.sub(r'\s+', ' ', text)
    text = re.sub(r'(^|[.!?]\s+)(\w)', lambda found: found[1] + found[2].upper(), text)
    text = re.sub(r'\bi\b', 'I', text)
    return text if not text or text[-1] in '.!?…' else f'{text}.'


class Rehearsal:
    """Nothing leaves this computer, and nothing on it changes."""

    name = 'rehearsal'

    def __init__(self, haste: float = 1.0):
        self.haste = haste  # 0 makes stand-ins answer at once.

    def act(self, kind, text, **details):
        pass

    def ask(self, model, rules, text, ticket):
        ticket.wait(self.haste * model.pace * THINKING.get(model.effort, 1))
        return tidy(text), {'stand_in': True}

    def weigh(self, model, question, options, text, ticket):
        """How well each option fits, from 0 to 1. Shared words count, and longer texts lean to later options."""
        ticket.wait(self.haste * .25)
        words = set(re.findall(r'\w{4,}', text.lower()))
        length = min(len(text.split()) / 40, .999)
        scores = {}
        for place, (name, meaning) in enumerate(options.items()):
            shared = len(words & set(re.findall(r'\w{4,}', f'{name} {meaning}'.lower())))
            near = 1 - abs((place + .5) / len(options) - length)
            scores[name] = round(min(1, .6 * near + .4 * min(1, shared)), 3)
        return scores, {'stand_in': True}


class ForReal:
    """The real thing. Only `run --for-real` and the switch in the window lead here."""

    name = 'for real'

    def __init__(self, home: Path):
        self.home = Path(home)

    def act(self, kind, text, **details):
        getattr(self, f'_{kind}')(text, **details)

    def _run(self, command, text=None):
        subprocess.run(command, input=text, text=True, check=True, timeout=600, stdout=subprocess.DEVNULL)

    def _paste(self, text, keys):
        from ...deliver.input_methods import BUILTIN_INPUTS
        script = BUILTIN_INPUTS.get(keys.replace('+', '-'))
        if not script:
            raise ValueError(
                f'GRUVE pastes with {", ".join(name.replace("-", "+") for name in BUILTIN_INPUTS if "-" in name)}'
            )
        self._run(['/bin/sh', '-c', script], text)

    def _type(self, text):
        from ...deliver.input_methods import BUILTIN_INPUTS
        self._run(['/bin/sh', '-c', BUILTIN_INPUTS['type']], text)

    def _copy(self, text):
        command = ['wl-copy'] if os.environ.get('WAYLAND_DISPLAY') else ['xclip', '-selection', 'clipboard', '-in']
        subprocess.run(command, input=text, text=True, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def _append(self, text, file):
        path = (self.home / Path(file).expanduser()).resolve()
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open('a', encoding='utf-8') as opened:
            opened.write(f'{text}\n')

    def _show(self, text, title):
        self._run(['notify-send', '--app-name=GRUVE', title, text])

    def _speak(self, text, voice):
        self._run([os.environ.get('GRUVE_SPEAK', 'gruve-speak'), *(['--voice', voice] if voice else [])], text)

    def ask(self, model, rules, text, ticket):
        """The same request that the cleanup presets make, with the keys that GRUVE keeps."""
        from ..filters import cleanup
        opened = []

        def remember(connection):
            opened.append(connection)
            ticket.closers.append(lambda: hang_up(connection))

        answer = cleanup.clean(text, provider=model.provider, model=model.name, prompt=rules, effort=model.effort,
                               tier=model.tier, on_connect=remember)
        return answer, {}

    def weigh(self, model, question, options, text, ticket):
        from ..decisions import decide
        meaning = '\n'.join(f'{name}: {text}' for name, text in options.items())
        choice = decide('openrouter' if model.provider == 'openrouter' else 'openai', f'{question}\n{meaning}', text,
                        list(options))
        return {name: float(name == choice) for name in options}, {}


def hang_up(connection):
    """End a request that is under way, so that no more of an answer is made or paid for."""
    import socket
    if connection.sock:
        connection.sock.shutdown(socket.SHUT_RDWR)
