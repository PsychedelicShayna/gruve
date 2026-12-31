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


def testing():
    """Whether this is a test, also one that was started without core/python/run_tests.py."""
    spec = getattr(sys.modules.get('__main__'), '__spec__', None)
    name = spec.name if spec else ''
    return bool(os.environ.get('GRUVE_TEST')) or 'pytest' in sys.modules \
        or name.startswith('unittest') or name.rpartition('.')[2].startswith('test_')


def without_installed(path):
    """PATH without the folders in which this user installs programs. A link out of their home may stay."""
    own = os.path.realpath(pwd.getpwuid(os.getuid()).pw_dir)
    return os.pathsep.join(folder for folder in path.split(os.pathsep)
                           if os.path.isabs(folder) and not Path(os.path.realpath(folder)).is_relative_to(own))


REFUSING = Path(__file__).with_name('refusing')


def path_in_test(path):
    """PATH for a test: recorders that refuse come first, and nothing that the user installed is left."""
    path = f'{REFUSING}{os.pathsep}{without_installed(path)}'
    for name in (*RECORDERS, 'parec'):
        if shutil.which(name, path=path) != str(REFUSING / name):  # The system would go on to the real one.
            raise RuntimeError(f'no test can run here: {REFUSING / name} is not executable, so it could record')
    return path


if testing():
    os.environ.setdefault('GRUVE_TEST', 'direct')
    if str(REFUSING) not in os.environ.get('PATH', '').split(os.pathsep):  # A test may have put its own recorder before it.
        os.environ['PATH'] = path_in_test(os.environ.get('PATH', os.defpath))


def birth(pid):
    """When a process started, in clock ticks since the computer did; None if there is none."""
    try:
        return int(Path(f'/proc/{pid}/stat').read_text().rpartition(')')[2].split()[19])
    except (FileNotFoundError, ProcessLookupError):
        return None


class Started:
    """A process that we started. Only this may send a signal to a process number.

    The number alone is not safe. 0, 1 and negative ones mean many processes at once, up to all
    of this user's, and a mock counts as 1. An old number can belong to another program by now.
    """
    def __init__(self, pid, born=None):
        if type(pid) is not int or pid <= 1:
            raise ValueError(f'not the number of a process that we started: {pid!r}')
        self.pid = pid
        self.born = birth(pid) if born is None else born
        self.group_ended = False

    def alive(self):
        """Also true for one that has ended but was not waited for."""
        return self.born is not None and birth(self.pid) == self.born

    def send(self, number):
        if self.pid == os.getpid():
            raise ValueError('refusing to signal this process itself')
        process = os.pidfd_open(self.pid)  # From here on the number cannot change its meaning.
        try:
            if not self.alive():
                raise ProcessLookupError(f'process {self.pid} has ended')
            signal.pidfd_send_signal(process, number)
        finally:
            os.close(process)

    def send_group(self, number):
        """To everything in the group that it leads, which can outlive it."""
        if self.pid == os.getpgrp():
            raise ValueError('refusing to signal our own process group')
        # While the group exists, the system gives its number to no new process. So without a leader
        # it is still ours, unless it was already found to be gone.
        self.group_ended |= birth(self.pid) not in (None, self.born)
        if self.group_ended:
            raise ProcessLookupError(f'the group of process {self.pid} has ended')
        try:
            os.killpg(self.pid, number)
        except ProcessLookupError:
            self.group_ended = True
            raise


def remember(process):
    """Note which process this is, right after starting it: `process.started` can then signal it."""
    process.started = Started(process.pid)
    return process


def refuse_in_test(*command, source=''):
    """In a test, refuse the microphone and what this user has installed, by path or by name.

    A test that forgot a stand-in has once recorded for real, and typed what was said.
    """
    if not testing():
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


def below(pid):
    """Every process that this one started, and those that they started."""
    found, todo = [], [pid]
    while todo:
        for path in Path(f'/proc/{todo.pop()}/task').glob('*/children'):
            with contextlib.suppress(OSError):
                todo += (children := [int(child) for child in path.read_text().split()])
                found += [Started(child) for child in children]
    return found


async def run(command, text, timeout=60, cwd=None, *, private=False, on_output=None, family=False):
    """An optional private protocol can close stdout before finishing background work.

    `family` also ends the programs that it started in a group of their own, when it has to be ended itself.
    """
    if on_output is not None and not private:
        raise ValueError("Early output requires private stderr.")
    refuse_in_test(*argv(command))
    import asyncio  # Not above: loading it takes about 20 ms, and every key press starts a command that needs none of it.
    proc = remember(await asyncio.create_subprocess_exec(*command, stdin=asyncio.subprocess.PIPE,
        stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL if private else asyncio.subprocess.PIPE,
        start_new_session=True, cwd=cwd))
    try:
        if on_output is None:
            out, err = await asyncio.wait_for(proc.communicate(text.encode()), timeout)
        else:
            async with asyncio.timeout(timeout):
                proc.stdin.write(text.encode())
                proc.stdin.close()
                out = await proc.stdout.read()
                on_output(out)
                await proc.wait()
    except BaseException as exc:
        rest = below(proc.pid) if family else ()  # Looked up first. Without it nobody knows whose they are.
        with contextlib.suppress(ProcessLookupError):
            proc.started.send_group(signal.SIGKILL)
        for one in rest:
            for end in one.send_group, one.send:  # It may lead a group, or be in the group of another one.
                with contextlib.suppress(ProcessLookupError):
                    end(signal.SIGKILL)
        await proc.wait()
        if isinstance(exc, TimeoutError):
            # A bare TimeoutError has no message, which callers read as success.
            raise RuntimeError(f'{Path(command[0]).name} timed out after {timeout} s') from None
        raise
    if proc.returncode:
        message = f'{Path(command[0]).name} exited {proc.returncode}'
        if not private:
            message += ': ' + err.decode(errors='replace').strip()[:500]
        raise RuntimeError(message)
    return out.decode()


def detach(command):
    refuse_in_test(*command)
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
