"""Run a command, and fail if anything that it started is still running afterwards: contain.py command...

A program in a session of its own outlives both the command and a `timeout` around it. Here all of
them become children of this process when their parent ends, so they are found, named and ended.
"""
import ctypes
import os
from pathlib import Path
import signal
import subprocess
import sys
import time

from gruve.core.process import Started

SET_PDEATHSIG, SET_CHILD_SUBREAPER = 1, 36
GRACE = 3  # seconds for programs that have been asked to end


def children():
    """Our running children by PID; those that have ended are cleared away."""
    while True:
        try:
            if not os.waitpid(-1, os.WNOHANG)[0]:
                break
        except ChildProcessError:
            return {}
    found = {}
    for pid in Path(f'/proc/self/task/{os.getpid()}/children').read_text().split():
        try:
            found[int(pid)] = Path(f'/proc/{pid}/cmdline').read_bytes().replace(b'\0', b' ').decode(errors='replace').strip()
        except OSError:
            pass
    return found


def end_all():
    while left := children():  # Ending one can hand us its own children.
        for pid in left:
            Started(pid).send(signal.SIGKILL)
        time.sleep(.02)


def wait_for(process):
    """How it ended. Orphans that end before it are cleared away, or the tests would see them as still there."""
    while True:
        pid, status = os.waitpid(-1, 0)
        if pid == process.pid:
            process.returncode = os.waitstatus_to_exitcode(status)
            return process.returncode


def stop(number, _):
    raise SystemExit(128 + number)


def main(command):
    libc = ctypes.CDLL(None, use_errno=True)
    for option, value in (SET_CHILD_SUBREAPER, 1), (SET_PDEATHSIG, signal.SIGTERM):
        if libc.prctl(option, value, 0, 0, 0):
            raise OSError(ctypes.get_errno(), 'prctl')
    for number in signal.SIGTERM, signal.SIGINT, signal.SIGHUP:
        signal.signal(number, stop)
    try:
        status = wait_for(subprocess.Popen(command))
        deadline = time.monotonic() + GRACE
        while (left := children()) and time.monotonic() < deadline:
            time.sleep(.02)
        for pid, line in left.items():
            print(f'still running afterwards: {pid} {line[:300]}', file=sys.stderr)
        return status or bool(left)
    finally:
        end_all()


if __name__ == '__main__':
    raise SystemExit(main(sys.argv[1:]))
