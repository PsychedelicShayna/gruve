"""Move the old installation in place. Never export or duplicate credentials.

The old folder itself becomes the new one, preserving locks, relative paths,
and the active-preset inode to which Luna consent is bound. Other GRUVE apps
may already have created siblings such as canvas.json or converse/. No name
may be present on both sides, including a second, partial set of keys.
"""
import fcntl
import os
import stat
import tempfile
from contextlib import ExitStack

from ..core import paths
from ..shape.filters.library import rename

_MOVING = ".gruve-migration"


def _owned(path, *, directory=True, private=False):
    st = path.lstat()
    kind = stat.S_ISDIR if directory else stat.S_ISREG
    if not kind(st.st_mode) or st.st_uid != os.getuid() or st.st_mode & 0o022:
        raise ValueError(f"Expected a user-owned {'folder' if directory else 'file'} at {path}")
    if private and stat.S_IMODE(st.st_mode) != (0o700 if directory else 0o600):
        raise ValueError(f"Check the permissions on {path}")


def _lock(stack, path, *, directory=False, private=True):
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK
    if directory:
        flags |= os.O_DIRECTORY
    else:
        flags |= os.O_CREAT
    fd = os.open(path, flags, 0o600)
    stack.callback(os.close, fd)
    if not directory:
        _owned(path, directory=False, private=private)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        raise ValueError(f"{path} is in use. Finish work and stop the dictation service before migrating.") from None


def _check_keys(folder):
    # A later release may know providers we do not. Move them all together.
    if os.path.lexists(folder):
        _owned(folder, private=True)
        for key in folder.iterdir():
            _owned(key, directory=False, private=True)


def _plan():
    roots = (
        ("settings", paths.config_home(), "gruve"),
        ("data", paths.data_home(), "gruve"),
        ("state", paths.state_home(), "gruve/dictation"),
    )
    if not any(os.path.lexists(home / paths.DICTATION) or (home / rel / _MOVING).exists()
               for _, home, rel in roots):
        return
    if len({home.resolve() for _, home, _ in roots}) != len(roots):
        raise ValueError("Use distinct XDG folders for settings, data and state")
    for role, home, relative in roots:
        old, new = home / paths.DICTATION, home / relative
        if not home.is_absolute():
            raise ValueError("Migration requires absolute XDG paths")
        if old.is_symlink():
            if old.resolve() != new.resolve() or not new.is_dir() or new.is_symlink():
                raise ValueError(f"Unexpected compatibility link at {old}")
            if not (new / _MOVING).exists():
                continue
        if new.parent != home and os.path.lexists(new.parent):
            _owned(new.parent)
        if os.path.lexists(new):
            _owned(new)
        # This also covers roots that never existed (e.g. no xAI login).
        # A rollback must see credentials created *after* migration as well.
        if not os.path.lexists(old) or (new / _MOVING).exists():
            if os.path.lexists(old) and not old.is_symlink():
                raise ValueError(f"Two installations at {new} and {old}. Resolve the conflict before continuing.")
            source = new
        else:
            _owned(old)
            source = old
            if new.exists():
                for item in new.iterdir():
                    if os.path.lexists(old / item.name):
                        raise ValueError(f"Both folders contain {item.name}. Kept both. Resolve the conflict before moving {role}.")
        if role == "settings":
            _check_keys(source / "keys")
            if new.exists() and source != new:
                _check_keys(new / "keys")
        if role == "data":
            for filename in ("auth.json", "auth.lock", "refresh-worker.lock", "refresh-result.json", ".env"):
                for folder in {source, new}:
                    if os.path.lexists(folder / filename):
                        _owned(folder / filename, directory=False, private=filename != ".env")
        if os.path.lexists(source / _MOVING):
            _owned(source / _MOVING, directory=False, private=True)
            if (source / _MOVING).read_bytes() != role.encode():
                raise ValueError(f"Invalid migration marker in {source}")
        yield role, old, new, source


def _sync(folder):
    fd = os.open(folder, os.O_DIRECTORY | os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def _move(role, old, new, source):
    marker = source / _MOVING
    if source == old:
        if not marker.exists():
            with tempfile.TemporaryDirectory(dir=old, prefix=".moving-") as folder:
                staged = os.path.join(folder, "ready")
                with open(staged, "xb", opener=lambda p, f: os.open(p, f, 0o600)) as stream:
                    stream.write(role.encode())
                    stream.flush()
                    os.fsync(stream.fileno())
                rename(staged, marker)
        source.chmod(0o700)
        new.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        with ExitStack() as revert:
            # Keep every path relative to the old root unchanged, including
            # unknown future files. The destination must be empty at rename.
            if new.exists():
                for item in list(new.iterdir()):
                    rename(item, old / item.name)
                    revert.callback(rename, old / item.name, item)
            if role == "data" and (old / ".env").exists():
                (old / ".env").chmod(0o600)
            _sync(old)
            os.rename(old, new)
            revert.pop_all()
    elif role == "data" and (new / ".env").exists():
        (new / ".env").chmod(0o600)
    if not os.path.lexists(old):
        old.symlink_to(os.path.relpath(new, old.parent), target_is_directory=True)
    if not old.is_symlink() or old.resolve() != new.resolve():
        raise ValueError(f"Another installation appeared at {old}. Kept both folders.")
    _sync(new.parent)
    _sync(old.parent)
    (new / _MOVING).unlink(missing_ok=True)
    _sync(new)


def migrate(*, apply=False, runtime=None):
    plan = list(_plan())
    if not plan:
        return ["GRUVE folders are already in use."]
    if apply:
        if runtime is None and not os.environ.get("XDG_RUNTIME_DIR"):
            raise ValueError("Set XDG_RUNTIME_DIR or pass --runtime to identify the dictation service")
        with ExitStack() as locks:
            directories = {runtime} - {None}
            if os.environ.get("XDG_RUNTIME_DIR"):
                directories.add(paths.runtime_folder(paths.DICTATION))
            for directory in {path.resolve() for path in directories}:
                directory.mkdir(parents=True, exist_ok=True, mode=0o700)
                _owned(directory)
                # A terminal launch with umask 022 can leave a 0644 empty lock.
                _lock(locks, directory / "controller.lock", private=False)
            for role, old, new, source in plan:
                if source == new:
                    new.mkdir(mode=0o700, parents=True, exist_ok=True)
                    _owned(new)
                    new.chmod(0o700)
                folders = [source]
                if source != new and new.is_dir():
                    folders.append(new)
                for folder in folders:
                    _lock(locks, folder, directory=True)
                if role == "data":
                    # Reuse each lock inode, even when the old folder is
                    # empty and a newer sign-in already lives at the target.
                    for filename in ("refresh-worker.lock", "auth.lock"):
                        existing = next((root / filename for root in folders
                                         if os.path.lexists(root / filename)), None)
                        owner = new if (new / "auth.json").is_file() else source
                        _lock(locks, existing or owner / filename)
                if role == "settings":
                    for folder in folders:
                        if (folder / "presets").is_dir():
                            _lock(locks, folder / "presets", directory=True)
            if list(_plan()) != plan:
                raise ValueError("The installation changed. Review the migration again.")
            for entry in plan:
                _move(*entry)
    return [f"{'Moved' if apply else 'Would move'} {role} from {old} to {new}" for role, old, new, _ in plan]
