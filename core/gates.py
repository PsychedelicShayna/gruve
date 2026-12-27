"""Recording controls shared by the menu and dictation engines.

A streaming session owns its audio clock. Only file-based recognizers can
exclude quiet sections here. The separate listener reads its own settings.
"""
from dataclasses import asdict, dataclass
import json
from pathlib import Path

from .engines import AFTER_STOP, STREAMING, models
from .files import save
from .settings import config_path


def bounded(name, value, low, high):
    if type(value) is not int or not low <= value <= high:
        raise ValueError(f"{name} must be an integer from {low} to {high}")


@dataclass(frozen=True)
class CaptureOptions:
    detector: str = "silero"
    threshold: int = 15  # Silero score, in hundredths.
    floor_db: int | None = None  # RMS dBFS.
    band_percent: int = 0  # Minimum power between 90 and 4100 Hz. Zero disables.
    max_seconds: int | None = None  # None defers to the engine's command line.
    timeout: int | None = None

    def __post_init__(self):
        if self.detector not in ("silero", "earshot", "off"):
            raise ValueError("Choose Silero, Earshot, or no speech detector")
        bounded("Silero threshold", self.threshold, 1, 99)
        if self.floor_db is not None:
            bounded("Level gate (dBFS)", self.floor_db, -80, -10)
        bounded("Voice band (%)", self.band_percent, 0, 95)
        if self.max_seconds is not None:
            bounded("Recording limit (s)", self.max_seconds, 0, 1209600)
        if self.timeout is not None:
            bounded("Recognition timeout (s)", self.timeout, 1, 600)

    @property
    def enabled(self):
        return self.detector != "off" or self.floor_db is not None or self.band_percent > 0

    @property
    def custom_gate(self):
        return self.enabled and (self.detector != "silero" or self.threshold != 15
                                 or self.floor_db is not None or self.band_percent > 0)

    @classmethod
    def defaults(cls, mode):
        return cls(detector="off" if mode == STREAMING else "silero")

    @staticmethod
    def path(provider, mode, root=None):
        if mode not in (AFTER_STOP, STREAMING) or not models(provider, mode):
            raise ValueError("Select a supported After stop or Streaming provider")
        group = "after-stop" if mode == AFTER_STOP else "streaming"
        return Path(root or config_path().parent) / group / f"{provider}.json"

    def validate_mode(self, mode):
        if mode == STREAMING and self.enabled:
            raise ValueError("Streaming requires uninterrupted audio")

    def store(self, provider, mode, root=None):
        self.validate_mode(mode)
        save(self.path(provider, mode, root), json.dumps(asdict(self)) + "\n")

    @classmethod
    def read(cls, provider, mode, root=None):
        path = cls.path(provider, mode, root)
        try:
            value = cls(**json.loads(path.read_text(encoding="utf-8")))
            value.validate_mode(mode)
            return value
        except FileNotFoundError:
            return cls.defaults(mode)
        except (TypeError, ValueError) as exc:
            raise ValueError(f"Reset invalid {mode} settings for {provider}") from exc
