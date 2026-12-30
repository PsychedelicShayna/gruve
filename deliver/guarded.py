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


def paste_helper():
    path = Path(__file__).resolve().parent / "desk/target/release/gruve-paste"
    if not path.is_file():
        path = installed("gruve-paste", "gruve-paste")
    if not path.is_file():
        raise RuntimeError("Build gruve-paste in deliver/desk for X11. Recover the text from Voice Controls.")
    refuse_in_test(str(path))
    return str(path)


def _check_voice_target(target):
    if (not os.environ.get("DISPLAY") or os.environ.get("WAYLAND_DISPLAY")
            or not isinstance(target, str) or not target.isascii() or not target.isdecimal()
            or len(target) > 10 or target.startswith("0") or int(target) > 0xffffffff):
        raise RuntimeError("Voice delivery requires a verified X11 window.")


def _check_pin(target, pin):
    if (not isinstance(pin, str) or not pin.startswith(f"v1/{target}/")
            or len(pin) > 256 or not pin.isprintable()):
        raise RuntimeError("Missing or invalid voice target receipt.")


async def pin_voice_target(target: str) -> str:
    """Capture the active window, X server process IDs and keyboard focus at voice start."""
    _check_voice_target(target)
    try:
        pin = (await run([paste_helper(), "--pin", target], "", timeout=2, private=True)).strip()
    except (OSError, UnicodeError, RuntimeError):
        raise RuntimeError("Could not verify the original window for voice dictation.") from None
    _check_pin(target, pin)
    return pin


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

    async def send_voice(self, method, text, target, pin, *, submit: bool, review=False) -> bool:
        """Return False only for a confirmed paste whose Enter was withheld."""
        _check_voice_target(target)
        _check_pin(target, pin)
        if (type(submit) is not bool or type(review) is not bool or (submit and review)
                or not isinstance(text, str) or not text.strip() or "\0" in text):
            raise RuntimeError("Invalid voice delivery request.")
        try:
            supported = method.name in ("ctrl-v", "ctrl-shift-v") and builtin(method)
        except OSError:
            supported = False
        if not supported:
            raise RuntimeError("Voice delivery requires a stock X11 clipboard input method.")
        if target in self.unconfirmed:
            raise RuntimeError("An earlier paste is unconfirmed. Check the destination before recovering this result.")
        flag = "--submit" if submit else "--voice"
        receipts = {b"submitted\n": True, b"withheld\n": False} if submit else {b"pasted\n": True}
        payload = text.rstrip("\n") + " "
        try:
            if review:
                return await self._paste(target, payload, ["--review", target, method.name, pin, str(len(payload.encode()))],
                                         {b"review\n": True, b"withheld\n": False}, keep_open=True)
            return await self._paste(target, payload, [flag, target, method.name, pin], receipts)
        except OSError:
            raise RuntimeError("Could not start the X11 voice paste helper.") from None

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
        await self._paste(target, payload, [target, method.name], {b"received\n": True})

    async def _paste(self, target, payload, args, receipts, *, keep_open=False):
        proc = remember(await asyncio.create_subprocess_exec(
            paste_helper(), *args, stdin=asyncio.subprocess.PIPE,
            stdout=asyncio.subprocess.PIPE, stderr=asyncio.subprocess.DEVNULL,
            start_new_session=True))
        try:
            async with asyncio.timeout(4):
                proc.stdin.write(payload.encode())
                await proc.stdin.drain()
                if not keep_open:
                    proc.stdin.close()
                result = receipts[await proc.stdout.readline()]
                if keep_open and not result:
                    proc.stdin.close()
        except BaseException as exc:
            self.unconfirmed.add(target)
            await end(proc)
            if isinstance(exc, asyncio.CancelledError):
                raise
            raise RuntimeError("Paste unconfirmed. Check the destination and recover from Voice Controls.") from None
        # The old owner exits on SelectionClear. The new one continues
        # serving the clipboard until someone else replaces it.
        self.owner = proc
        return result
