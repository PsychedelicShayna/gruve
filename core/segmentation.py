"""Settings for the pause-based cutter. Each provider has its own defaults."""
from dataclasses import asdict, dataclass
import json

from .engines import models
from .files import save
from .settings import config_path


@dataclass(frozen=True)
class Segmentation:
    soft: int = 6
    hard: int = 10
    speech_only: bool = True

    def __post_init__(self):
        if (type(self.soft) is not int or type(self.hard) is not int or type(self.speech_only) is not bool
                or not 1 <= self.soft <= self.hard or not 5 <= self.hard <= 30):
            raise ValueError("Prefer a pause at 1 s or later and cut at 5–30 s, at or after the preference")

    @staticmethod
    def path(provider):
        if not models(provider):
            raise ValueError("This provider has no file models")
        return config_path().with_name("segmented") / f"{provider}.json"

    def store(self, provider):
        save(self.path(provider), json.dumps(asdict(self)) + "\n")

    @classmethod
    def read(cls, provider):
        path = cls.path(provider)
        try:
            return cls(**json.loads(path.read_text(encoding="utf-8")))
        except FileNotFoundError:
            return cls()
        except (TypeError, ValueError) as exc:
            raise ValueError(f"Reset invalid Segmented settings for {provider}") from exc
