"""Ask the installed native client to review a particular browser operation.

The browser never submits an approval. No draft, credential or private URL
is passed on a command line. The HTTP response goes to the initiating tab.
"""
from contextlib import suppress
from importlib.util import find_spec
import json
import os
from pathlib import Path
from select import select
import signal
import subprocess
import sys
from threading import Thread
from time import monotonic

from ...core.paths import PACKAGE
from ...core.process import remember
from ...shape.filters import gallery

_MODULE = 'gruve.apps.controls.web_review'


class Declined(ValueError):
    pass


def _open(command, body, options):
    """Return as soon as a new desktop page opens. Closing the tab cannot kill a draft."""
    if len(body) > 16 << 10:
        raise ValueError('The Studio address is too long')
    proc = remember(subprocess.Popen(command, **options))
    opened = False
    try:
        with proc.stdin:
            proc.stdin.write(body)
        with proc.stdout:
            if select([proc.stdout], [], [], 10)[0]:
                opened = os.read(proc.stdout.fileno(), 64) == b'opened\n'
        if not opened:
            raise Declined('Could not open the requested page. Your browser draft was kept.')
        return True
    finally:
        if not opened and proc.poll() is None:
            with suppress(ProcessLookupError):
                proc.started.send(signal.SIGKILL)
        Thread(target=proc.wait, daemon=True).start()


def decide(home, runtime, proposal, closing):
    if closing.is_set():
        raise Declined('The browser session ended')
    if find_spec(_MODULE) is None:
        raise gallery.NativeOnly('Open the pipeline in the native Studio to review this change.')
    command = [sys.executable, '-BP', '-m', 'gruve.apps.filter_studio.handoff']
    body = json.dumps(dict(root=str(home.root.resolve()), runtime=str(runtime.resolve()),
                           proposal=proposal), ensure_ascii=False, allow_nan=False).encode()
    if len(body) > 12 << 20:
        raise ValueError('This change is too large to review. Save smaller groups of edits.')
    options = dict(env={**os.environ, 'PYTHONPATH': PACKAGE}, cwd='/', stdin=subprocess.PIPE,
                   stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, start_new_session=True)
    if proposal['op'] == 'open':
        return _open(command, body, options)
    deadline = monotonic() + 600
    with subprocess.Popen(command, **options) as proc:
        remember(proc)
        try:
            while not closing.is_set() and monotonic() < deadline:
                try:
                    output, _ = proc.communicate(body, timeout=.25)
                    break
                except subprocess.TimeoutExpired:
                    body = None
            else:
                raise Declined('Review expired. Your browser draft is still available.')
        finally:
            if proc.returncode is None:
                with suppress(ProcessLookupError):
                    proc.started.send(signal.SIGKILL)
        if proc.returncode:
            raise Declined('Native Studio could not finish the review. Your draft was kept.')
        return output == b'approved\n'


def _ready():
    sys.stdout.buffer.write(b'opened\n')
    sys.stdout.buffer.flush()


if __name__ == '__main__':
    from ..controls import web_review
    from ...core.menu_window import auxiliary
    from ...service.pipeline import Home
    data = json.loads(sys.stdin.buffer.read(12 << 20))
    runtime = Path(data['runtime'])
    home, proposal = Home(Path(data['root'])), data['proposal']
    with auxiliary(runtime):
        if proposal['op'] == 'open':
            web_review.open_page(home, runtime, proposal, _ready)
        elif web_review.review(home, runtime, proposal) is True:
            sys.stdout.buffer.write(b'approved\n')
