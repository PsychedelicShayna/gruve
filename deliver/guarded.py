"""Keep the active X11 destination and the clipboard tied to one dictation."""
import asyncio
import contextlib
import os
from pathlib import Path
import signal

from .input_methods import BUILTIN_INPUTS, INPUT_TIMEOUT
from ..core.process import installed, refuse_in_test, remember, run


async def focus():
    if os.environ.get("DISPLAY") and not os.environ.get("WAYLAND_DISPLAY"):
        try:
            window = (await run(["xdotool", "getactivewindow"], "", timeout=1)).strip()
            return window if window.isdecimal() and int(window) else ""
        except (OSError, RuntimeError):
            return ""
    return None


def builtin(path):
    """Only replace the stock scripts. Users may customize even a built-in name."""
    expected = BUILTIN_INPUTS.get(path.name)
    if expected is None or path.stat().st_size > 4096:
        return False
    return path.read_bytes() in (expected.encode(), expected.replace("GRUVE", "bnuuy-stt").encode())


async def end(proc):
    if proc is not None and proc.returncode is None:
        with contextlib.suppress(ProcessLookupError):
            proc.started.send_group(signal.SIGKILL)
        await proc.wait()


class Destination:
    def __init__(self):
        self.owner = None
        self.unconfirmed = set()

    async def close(self):
        await end(self.owner)
        self.owner = None

    async def send(self, method, text, target):
        if target is None or not builtin(method):
            await run([str(method)], text, INPUT_TIMEOUT, cwd=method.parent, private=True)
            return
        if not target or target in self.unconfirmed:
            raise RuntimeError("An earlier paste is unconfirmed. Check the destination before recovering this result.")
        payload = text.rstrip("\n") + " "
        if method.name == "type":
            async with asyncio.timeout(INPUT_TIMEOUT):
                # Address the original window explicitly, even between focus
                # checks. Never send a suffix to a newly focused application.
                for offset in range(0, len(payload), 24):
                    if await focus() != target:
                        raise RuntimeError("Typing stopped when the active window changed")
                    await run(["xdotool", "type", "--window", target, "--clearmodifiers", "--file", "-"],
                              payload[offset:offset+24], timeout=5, private=True)
            return
        path = Path(__file__).resolve().parent / "desk/target/release/gruve-paste"
        if not path.is_file():
            path = installed("gruve-paste", "gruve-paste")
        if not path.is_file():
            raise RuntimeError("Build gruve-paste in deliver/desk for X11. Recover the text from Voice Controls.")
        refuse_in_test(str(path))
        proc = remember(await asyncio.create_subprocess_exec(
            str(path), target, method.name, stdin=asyncio.subprocess.PIPE,
            stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL,
            start_new_session=True))
        try:
            async with asyncio.timeout(4):
                proc.stdin.write(payload.encode())
                await proc.stdin.drain()
                proc.stdin.close()
                if await proc.stdout.readline() != b"received\n":
                    raise RuntimeError("The target did not request the clipboard")
        except BaseException as exc:
            self.unconfirmed.add(target)
            await end(proc)
            if isinstance(exc, asyncio.CancelledError):
                raise
            raise RuntimeError("Paste unconfirmed. Check the destination and recover from Voice Controls.") from None
        # The old owner exits on SelectionClear. The new one continues
        # serving the clipboard until someone else replaces it.
        self.owner = proc
