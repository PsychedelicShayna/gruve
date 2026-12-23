"""Start programs and watch them."""
import contextlib
import os
import pwd
import shutil
import signal
import subprocess
import sys
from pathlib import Path

RECORDERS = ('arecord', 'pw-record')


def refuse_in_test(*command, source=''):
    """While GRUVE_TEST is set, refuse the microphone and what this user has installed, by path or by name.

    A test that forgot a stand-in has once recorded for real, and typed what was said.
    """
    if not os.environ.get('GRUVE_TEST'):
        return
    command = [str(part) for part in command]
    if source == 'mic' or ('--source', 'mic') in zip(command, command[1:]):
        raise RuntimeError('a test may not use the microphone')
    own = Path(pwd.getpwuid(os.getuid()).pw_dir) / '.local'  # Whatever HOME says.
    for part in command:
        if part == sys.executable:  # Python itself may be installed there.
            continue
        path = shutil.which(part) or part
        if any(Path(one).is_relative_to(own) for one in (path, os.path.realpath(path))):
            raise RuntimeError(f'a test may not use {path}')


def installed(name, old, folder=None):
    """An installed program of ours, or temporarily the name it had before GRUVE."""
    folder = Path(folder or Path.home() / '.local/bin')
    program = folder / (name if (folder / name).exists() or not (folder / old).exists() else old)
    refuse_in_test(program)
    return program


def argv(value):
    if not isinstance(value, list) or not value or not all(isinstance(x, str) for x in value) or not value[0]:
        raise ValueError('command must be a nonempty array of strings')
    return value


async def run(command, text, timeout=60, cwd=None):
    import asyncio  # Not above: loading it takes about 20 ms, and every key press starts a command that needs none of it.
    proc = await asyncio.create_subprocess_exec(*argv(command), stdin=asyncio.subprocess.PIPE,
        stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.PIPE, start_new_session=True, cwd=cwd)
    try:
        out, err = await asyncio.wait_for(proc.communicate(text.encode()), timeout)
    except BaseException as exc:
        try:
            os.killpg(proc.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        await proc.wait()
        if isinstance(exc, TimeoutError):
            # A bare TimeoutError has no message, which callers read as success.
            raise RuntimeError(f'{Path(command[0]).name} timed out after {timeout} s') from None
        raise
    if proc.returncode:
        raise RuntimeError(f'{Path(command[0]).name} exited {proc.returncode}: {err.decode(errors="replace").strip()[:500]}')
    return out.decode()


def detach(command):
    subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                     stderr=subprocess.DEVNULL, start_new_session=True)


def processor_time(pid):
    try:
        fields = Path(f'/proc/{pid}/stat').read_text().rpartition(')')[2].split()
    except OSError:
        return None
    return int(fields[11]) + int(fields[12])


def recorders(pid):
    """Running recorder processes started by pid."""
    found = set()
    for path in Path(f'/proc/{pid}/task').glob('*/children'):
        with contextlib.suppress(OSError):
            for child in path.read_text().split():
                with contextlib.suppress(OSError):
                    name, _, rest = Path(f'/proc/{child}/stat').read_text().partition('(')[2].rpartition(')')
                    if name in RECORDERS and rest.split()[0] not in 'ZX':
                        found.add(child)
    return found
