"""Apply a menu choice and its capture controls inside the controller's selection lock."""
from dataclasses import asdict, dataclass
import json
from pathlib import Path

from ..core.engines import RECOGNITION, AFTER_STOP, SEGMENTED, STREAMING
from ..core.files import save
from ..core.gates import CaptureOptions
from ..core.segmentation import Segmentation


def settings_path(name, root):
    route = RECOGNITION.get(name)
    if route and route.mode == SEGMENTED:
        return Segmentation.path(route.provider, root)
    if route and route.mode in (AFTER_STOP, STREAMING):
        return CaptureOptions.path(route.provider, route.mode, root)
    raise ValueError("This engine manages its own audio settings")


def revision(path):
    try:
        info = path.stat()
    except FileNotFoundError:
        return None
    return f"{info.st_ino}/{info.st_mtime_ns}/{info.st_size}"


@dataclass(frozen=True)
class Change:
    name: str
    path: Path
    previous: str | None
    options: CaptureOptions | Segmentation

    def commit(self, persist):
        if revision(self.path) != self.previous:
            raise ValueError("The audio settings changed in another window. Reopen Dictation.")
        try:
            old = self.path.read_bytes()
        except FileNotFoundError:
            old = None
        save(self.path, json.dumps(asdict(self.options)) + "\n")
        try:
            persist(self.name)
        except Exception:
            if old is None:
                self.path.unlink(missing_ok=True)
            else:
                save(self.path, old)
            raise


def configure(name, root, request):
    path = settings_path(name, root)
    if str(root.resolve()) != request.get("root") or "revision" not in request:
        raise ValueError("Open the menu with the running service’s settings folder")
    raw = request.get("settings")
    if not isinstance(raw, dict):
        raise ValueError("Expected settings for this provider and mode")
    mode = RECOGNITION[name].mode
    if mode == SEGMENTED:
        options = Segmentation.from_dict(raw)
    else:
        options = CaptureOptions(**raw)
        options.validate_mode(mode)
    return Change(name, path, request["revision"], options)
