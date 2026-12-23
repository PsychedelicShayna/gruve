"""Explicit, revision-pinned provisioning for the native ASR worker."""
from collections.abc import Callable
from dataclasses import dataclass
import errno
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import sys
import tempfile
from urllib.request import urlopen


_SHERPA_FILES = ("encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx", "tokens.txt")
_WHISPER = ("ggerganov/whisper.cpp", "5359861c739e955e79d9a303bcbc70fb988958b1")
_SOURCES = {
    "nemotron-streaming-en-0.6b": (
        "csukuangfj2/sherpa-onnx-nemotron-speech-streaming-en-0.6b-160ms-int8-2026-04-25",
        "237e551abd7a411ef92d3595454d9f6ab5fe7d6c",
    ),
    "parakeet-tdt-0.6b-v3": (
        "csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8",
        "47ae16ffe8296c615b38407145d645adf5f9e8c0",
    ),
    "whisper-base": _WHISPER,
    "whisper-large-v3-turbo": _WHISPER,
    "whisper-small": _WHISPER,
}
MODEL_KEYS = tuple(_SOURCES)


def model_root() -> Path:
    root = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share")
    return root / "bnuuy-stt/models"


def filenames(key: str) -> tuple[str, ...]:
    if _SOURCES[key] == _WHISPER:
        return (f"ggml-{key.removeprefix('whisper-')}.bin",)
    return _SHERPA_FILES


def _cache_dir(key: str) -> Path | None:
    if key == "whisper-base":
        return Path.home() / ".cache/mic2txt/models"
    if _SOURCES[key] == _WHISPER:
        return None
    return Path.home() / ".omp/agent/cache/tiny-models" / _SOURCES[key][0]


@dataclass(frozen=True)
class _File:
    size: int
    sha256: str | None

    def matches(self, path: Path) -> bool:
        if path.is_symlink() or not path.is_file() or path.stat().st_size != self.size:
            return False
        if self.sha256 is None:
            return True
        with path.open("rb") as source:
            return hashlib.file_digest(source, "sha256").hexdigest() == self.sha256


def _metadata(repo: str, revision: str) -> dict[str, _File]:
    url = f"https://huggingface.co/api/models/{repo}/revision/{revision}?blobs=true"
    with urlopen(url, timeout=60) as response:
        data = json.load(response)
    if data["sha"] != revision:
        raise ValueError("wrong model revision")
    wanted = {name for key, source in _SOURCES.items() if source == (repo, revision)
              for name in filenames(key)}
    files = {}
    for entry in data["siblings"]:
        name = entry["rfilename"]
        if name not in wanted:
            continue
        size = entry["size"]
        if type(size) is not int or size <= 0 or name in files:
            raise ValueError("invalid file metadata")
        digest = None
        if name != "tokens.txt" or entry.get("lfs") is not None:
            lfs = entry["lfs"]
            digest = lfs["sha256"]
            if lfs["size"] != size or not re.fullmatch(r"[0-9a-f]{64}", digest):
                raise ValueError("invalid LFS metadata")
        files[name] = _File(size, digest)
    return files


def _install(dest: Path, cached: Path | None, expected: _File, url: str) -> None:
    if expected.matches(dest):
        return
    with tempfile.TemporaryDirectory(dir=dest.parent) as work:
        temp = Path(work) / dest.name
        if cached is not None and cached.is_file() and not cached.is_symlink():
            try:
                os.link(cached, temp)
            except OSError as exc:
                if exc.errno != errno.EXDEV:
                    raise
                shutil.copyfile(cached, temp)
            if expected.matches(temp):
                temp.replace(dest)
                return
            # Never open a hard link to an invalid shared cache entry for writing.
            temp.unlink()
        with urlopen(url, timeout=120) as response, temp.open("xb") as output:
            shutil.copyfileobj(response, output, length=1024 * 1024)
        if not expected.matches(temp):
            raise ValueError("download did not match pinned metadata")
        temp.replace(dest)


def prefetch(verify: Callable[[str], None]) -> int:
    """Install and load one model at a time; never load weights during import."""
    root = model_root()
    root.mkdir(mode=0o700, parents=True, exist_ok=True)
    if shutil.disk_usage(root).free < 10 * 1024**3:
        print("Local ASR prefetch stopped: less than 10 GiB free", file=sys.stderr)
        return 1
    metadata = {}
    failed = False
    for key, source in _SOURCES.items():
        repo, revision = source
        stage = "metadata"
        try:
            if source not in metadata:
                metadata[source] = _metadata(repo, revision)
            folder = root / key
            folder.mkdir(mode=0o700, exist_ok=True)
            cache = _cache_dir(key)
            for name in filenames(key):
                stage = f"install {name}"
                _install(folder / name, cache / name if cache else None, metadata[source][name],
                         f"https://huggingface.co/{repo}/resolve/{revision}/{name}")
            stage = "load"
            verify(key)
        except Exception as exc:
            failed = True
            print(f"{key}: {stage} failed ({type(exc).__name__})", file=sys.stderr)
        else:
            print(f"{key}: ready", file=sys.stderr)
    return int(failed)
