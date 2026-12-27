"""Bind one file model for an entire recorder or segment worker."""
from functools import partial

from .. import batch
from ...core.engines import models


class FileProvider:
    TRIM_SILENCE = True

    def __init__(self, module, model: str, language: str):
        if model not in models(module.PROVIDER):
            raise ValueError(f"Unsupported {module.PROVIDER} model")
        self.model = model
        self.language = language
        self.preflight = module.preflight
        self.connect = module.connect
        self.transcribe_recording = partial(module.transcribe_recording, model=model)


def main(module):
    return batch.main(partial(FileProvider, module), models=models(module.PROVIDER),
                      default_model=module.DEFAULT_MODEL)
