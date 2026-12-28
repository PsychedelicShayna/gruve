"""Direct provider keys. Double Base64 is reversible obfuscation, not encryption."""
from __future__ import annotations

import base64
import contextlib
import os
import stat
import sys

from ..paths import command_line, settings_folder

_PROVIDERS = ("assemblyai", "soniox", "elevenlabs", "openai", "openrouter", "neoproxy", "anthropic", "fish")
_COMMAND = command_line("gruve.core.signin.keys")


def _failure(provider: str) -> str:
    return f"{provider} key unavailable; run {_COMMAND} {provider}"


def _token(raw: bytes) -> str:
    if not raw or raw.startswith((b'{', b'[', b'"')) or not all(33 <= c <= 126 for c in raw):
        raise ValueError
    return raw.decode("ascii")


@contextlib.contextmanager
def _directory(*, create: bool):
    path = settings_folder() / "keys"
    if create:
        path.mkdir(mode=0o700, parents=True, exist_ok=True)
    fd = os.open(path, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW)
    try:
        info = os.fstat(fd)
        if info.st_uid != os.getuid() or stat.S_IMODE(info.st_mode) != 0o700:
            raise PermissionError
        yield fd
    finally:
        os.close(fd)


def _encode(raw: bytes) -> bytes:
    return base64.b64encode(base64.b64encode(raw))


def load_key(provider: str) -> str:
    if provider not in _PROVIDERS:
        raise RuntimeError("Unsupported key provider")
    try:
        with _directory(create=False) as directory:
            flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
            fd = os.open(f"{provider}.b64", flags, dir_fd=directory)
            try:
                info = os.fstat(fd)
                if (not stat.S_ISREG(info.st_mode) or info.st_uid != os.getuid()
                        or stat.S_IMODE(info.st_mode) != 0o600):
                    raise PermissionError
                with os.fdopen(fd, "rb", closefd=False) as stream:
                    encoded = stream.read()
            finally:
                os.close(fd)
        raw = base64.b64decode(base64.b64decode(encoded, validate=True), validate=True)
        if _encode(raw) != encoded:
            raise ValueError
        return _token(raw)
    except (OSError, ValueError):
        raise RuntimeError(_failure(provider)) from None


def _store(provider: str, raw: bytes) -> None:
    import secrets
    with _directory(create=True) as directory:
        name = f".tmp-{secrets.token_hex(16)}"
        flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW
        fd = os.open(name, flags, 0o600, dir_fd=directory)
        try:
            with os.fdopen(fd, "wb") as stream:
                os.fchmod(fd, 0o600)
                stream.write(_encode(raw))
                stream.flush()
                os.fsync(fd)
            os.replace(name, f"{provider}.b64", src_dir_fd=directory, dst_dir_fd=directory)
            os.fsync(directory)
        except BaseException:
            with contextlib.suppress(FileNotFoundError):
                os.unlink(name, dir_fd=directory)
            raise


def set_key(provider: str, value: str) -> None:
    """Store a direct key from native entry without putting its value in an error."""
    if not isinstance(provider, str) or provider not in _PROVIDERS:
        raise ValueError("Choose a supported API provider")
    if not isinstance(value, str):
        raise ValueError("Enter a single API key")
    try:
        raw = value.encode("ascii")
        _token(raw)
    except ValueError:
        raise ValueError("Enter a single API key without spaces or line breaks") from None
    try:
        _store(provider, raw)
    except OSError:
        raise ValueError("Could not save the key. Check the private keys folder.") from None


def _direct_key(provider: str) -> bytes:
    """Read a private value from a terminal or a pipe, never from argv."""
    if sys.stdin.isatty():
        import getpass
        import warnings
        with warnings.catch_warnings():
            warnings.simplefilter("error", getpass.GetPassWarning)
            try:
                return getpass.getpass(f"{provider} API key: ").encode("ascii")
            except getpass.GetPassWarning:
                raise ValueError from None
    return sys.stdin.buffer.read().removesuffix(b"\n").removesuffix(b"\r")


def availability() -> dict[str, str]:
    """Report only the result of the normal reader. Never return a key or its metadata."""
    result = {}
    for provider in _PROVIDERS:
        try:
            load_key(provider)
        except RuntimeError:
            path = settings_folder() / "keys" / f"{provider}.b64"
            result[provider] = "unavailable" if os.path.lexists(path) else "not set"
        else:
            result[provider] = "stored"
    return result


def main(argv: list[str] | None = None) -> int:
    import subprocess
    args = sys.argv[1:] if argv is None else argv
    direct = args[:1] == ["--direct"]
    if direct:
        args = args[1:]
    if len(args) != 1 or args[0] not in _PROVIDERS:
        print(f"Usage: {_COMMAND} [--direct] {{{','.join(_PROVIDERS)}}}", file=sys.stderr)
        return 2
    provider = args[0]
    try:
        if direct or provider in ("neoproxy", "anthropic", "fish"):
            raw = _direct_key(provider)
        else:
            result = subprocess.run(
                ["npi-nightly", "token", provider], stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, timeout=60, check=True,
            )
            output = result.stdout
            raw = output[:-2] if output.endswith(b"\r\n") else output.removesuffix(b"\n")
        _token(raw)
        _store(provider, raw)
    except (OSError, ValueError, EOFError, subprocess.SubprocessError):
        print(_failure(provider), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
