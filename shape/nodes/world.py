"""Where nodes reach outside: files, the clipboard, the loudspeakers, other programs, and models."""
from __future__ import annotations

from contextlib import suppress
import os
from pathlib import Path
import signal
import subprocess

from ...core.process import remember


class World:
    """What a run may do outside.

    Without `does`, acts are only reported, and whoever started the run decides about each. Without
    `asks`, no model and no other program hears anything: words pass by them unchanged, and a decision
    is its first option.
    """

    def __init__(self, home: Path | str = '.', *, does: bool = True, asks: bool = True):
        self.home, self.does, self.asks = Path(home), does, asks
        self.programs = set()  # What is running now.

    # Acts ---------------------------------------------------------------------------------------

    def act(self, kind, text, **details):
        """`paste` is left to whoever started the run, because only they know which window it is about."""
        if self.does and kind != 'paste':
            getattr(self, f'_{kind}')(text, **details)

    def _run(self, command, text=None):
        subprocess.run(command, input=text, text=True, check=True, timeout=600, stdout=subprocess.DEVNULL)

    def _copy(self, text):
        command = ['wl-copy'] if os.environ.get('WAYLAND_DISPLAY') else ['xclip', '-selection', 'clipboard', '-in']
        subprocess.run(command, input=text, text=True, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)

    def _append(self, text, file):
        path = self.home / Path(file).expanduser()
        path.parent.mkdir(parents=True, exist_ok=True)
        with path.open('a', encoding='utf-8') as opened:
            opened.write(f'{text}\n')

    def _show(self, text, title):
        self._run(['notify-send', '--app-name=GRUVE', title, text])

    def _speak(self, text, voice):
        self._run([os.environ.get('GRUVE_SPEAK', 'gruve-speak'), *(['--voice', voice] if voice else [])], text)

    def stop(self):
        for process in list(self.programs):
            self._end(process)

    def _end(self, process):
        """Stop a program that is still being listened to, and whatever it started, even if it is gone itself."""
        if process in self.programs:
            with suppress(ProcessLookupError):  # It ended by itself just now.
                process.started.send_group(signal.SIGKILL)

    # Answers ------------------------------------------------------------------------------------

    def command(self, line, text, ticket):
        """Give text to a program and get what it prints. It ends when nobody wants the answer any more."""
        if not self.asks:
            return text, {'not_asked': True}
        process = remember(subprocess.Popen(
            ['/bin/sh', '-c', line], cwd=self.home, text=True, start_new_session=True,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE))
        self.programs.add(process)
        ticket.closers.append(lambda: self._end(process))
        try:
            ticket.check()
            said, problem = process.communicate(text)
            ticket.check()
        except BaseException:
            self._end(process)
            raise
        finally:
            process.wait()
            self.programs.discard(process)
        if process.returncode:
            reason = problem.strip().splitlines()
            raise RuntimeError(reason[-1] if reason else f'`{line}` ended with {process.returncode}')
        return said.removesuffix('\n'), {}

    def ask(self, model, rules, text, ticket):
        """The same request that the cleanup presets make, with the keys that GRUVE keeps."""
        if not self.asks:
            return text, {'not_asked': True}
        from ..filters import cleanup
        return cleanup.clean(
            text, provider=model.provider, model=model.name, prompt=rules, effort=model.effort, tier=model.tier,
            on_connect=lambda connection: ticket.closers.append(lambda: hang_up(connection))
        ), {}

    def weigh(self, model, question, options, text, ticket):
        """How well each option fits, from 0 to 1."""
        if not self.asks:
            return {name: float(name == next(iter(options))) for name in options}, {'not_asked': True}
        from ..decisions import decide
        meaning = '\n'.join(f'{name}: {meant}' for name, meant in options.items())
        choice = decide('openrouter' if model.provider == 'openrouter' else 'openai', f'{question}\n{meaning}', text,
                        list(options))
        return {name: float(name == choice) for name in options}, {}


def hang_up(connection):
    """End a request that is under way, so that no more of an answer is made or paid for."""
    import socket
    if connection.sock:
        connection.sock.shutdown(socket.SHUT_RDWR)
