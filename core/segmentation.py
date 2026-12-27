"""Settings for the pause-based cutter. Each provider has its own defaults."""
from dataclasses import asdict, dataclass
import json
from pathlib import Path

from .engines import models
from .files import save
from .gates import CaptureOptions, bounded
from .settings import config_path


@dataclass(frozen=True)
class Segmentation:
    soft: int = 6
    hard: int = 10
    speech_only: bool = True
    capture: CaptureOptions | None = None
    pause_db: int | None = None  # None uses Earshot to find pauses.

    def __post_init__(self):
        if (type(self.soft) is not int or type(self.hard) is not int or type(self.speech_only) is not bool
                or not 1 <= self.soft <= self.hard or not 5 <= self.hard <= 30):
            raise ValueError("Prefer a pause at 1 s or later and cut at 5–30 s, at or after the preference")
        if self.pause_db is not None:
            bounded("Pause detector (dBFS)", self.pause_db, -80, -10)
        if self.capture is not None and (not isinstance(self.capture, CaptureOptions)
                                         or self.capture.enabled != self.speech_only):
            raise ValueError("Speech filtering and the selected detector disagree")

    @property
    def options(self):
        return self.capture or CaptureOptions(detector="silero" if self.speech_only else "off")

    @staticmethod
    def path(provider, root=None):
        if not models(provider):
            raise ValueError("This provider has no file models")
        return Path(root or config_path().parent) / "segmented" / f"{provider}.json"

    def store(self, provider, root=None):
        save(self.path(provider, root), json.dumps(asdict(self)) + "\n")

    @classmethod
    def from_dict(cls, raw):
        if isinstance(raw, dict) and raw.get("capture") is not None:
            raw = {**raw, "capture": CaptureOptions(**raw["capture"])}
        return cls(**raw)

    @classmethod
    def read(cls, provider, root=None):
        path = cls.path(provider, root)
        try:
            return cls.from_dict(json.loads(path.read_text(encoding="utf-8")))
        except FileNotFoundError:
            return cls()
        except (TypeError, ValueError) as exc:
            raise ValueError(f"Reset invalid Segmented settings for {provider}") from exc
