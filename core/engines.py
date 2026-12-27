"""Built-in engine labels in selector order, followed by configured extras."""
from collections.abc import Iterable
from dataclasses import dataclass, replace


@dataclass(frozen=True)
class Recognition:
    provider: str
    model: str
    mode: str
    label: str
    retires: str | None = None  # Published target date, subject to change by the provider.

    @property
    def legacy(self):
        return self.retires is not None

    @property
    def words_during_capture(self):
        if self.mode == STREAMING:
            if self.provider == 'openai':
                return self.model == 'gpt-live-transcribe'
            return self.provider != 'local'
        return self.mode == SEGMENTED


# Engine ids are part of the control protocol. In particular, keep the original
# short provider ids for their default models so saved selections keep working.
AFTER_STOP = 'After stop'
SEGMENTED = 'Segmented'
STREAMING = 'Streaming'
PROVIDERS = {'soniox': 'Soniox', 'assemblyai': 'AssemblyAI', 'xai': 'Grok',
             'openai': 'OpenAI', 'local': 'On device', 'listener': 'Parakeet listener'}
RECOGNITION = {
    'assemblyai': Recognition('assemblyai', 'assemblyai-stt-3-7', AFTER_STOP, 'AssemblyAI 3.7'),
    'soniox': Recognition('soniox', 'stt-async-v6', AFTER_STOP, 'Soniox v6'),
    'openai/gpt-transcribe': Recognition('openai', 'gpt-transcribe', AFTER_STOP, 'GPT Transcribe'),
    'openai/gpt-4o-mini-transcribe': Recognition('openai', 'gpt-4o-mini-transcribe', AFTER_STOP, '4o Mini STT', '2027-02-26'),
    'openai/gpt-4o-transcribe': Recognition('openai', 'gpt-4o-transcribe', AFTER_STOP, '4o STT', '2027-02-26'),
    'openai/whisper-1': Recognition('openai', 'whisper-1', AFTER_STOP, 'Whisper API', '2027-02-26'),
    'parakeet': Recognition('listener', 'parakeet', 'Buffered phrases', 'Parakeet'),
    'parakeet-classic': Recognition('listener', 'parakeet', 'Each phrase', 'Parakeet phrases'),
    'local/nemotron-streaming-en-0.6b': Recognition('local', 'nemotron-streaming-en-0.6b', STREAMING, 'Nemotron EN'),
    'local/parakeet-tdt-0.6b-v3': Recognition('local', 'parakeet-tdt-0.6b-v3', AFTER_STOP, 'Parakeet v3'),
    'local/whisper-base': Recognition('local', 'whisper-base', AFTER_STOP, 'Whisper Base'),
    'local/whisper-large-v3-turbo': Recognition('local', 'whisper-large-v3-turbo', AFTER_STOP, 'Whisper Turbo'),
    'local/whisper-small': Recognition('local', 'whisper-small', AFTER_STOP, 'Whisper Small'),
    'xai': Recognition('xai', 'grok-stt', AFTER_STOP, 'Grok'),
    'assemblyai/universal-2': Recognition('assemblyai', 'universal-2', AFTER_STOP, 'Universal 2'),
    'assemblyai/universal-3-pro': Recognition('assemblyai', 'universal-3-pro', AFTER_STOP, 'Universal 3 Pro', '2027-02-01'),
    'assemblyai/universal-3-5-pro': Recognition('assemblyai', 'universal-3-5-pro', AFTER_STOP, 'Universal 3.5 Pro', '2027-03-01'),
    'soniox/stt-async-v5': Recognition('soniox', 'stt-async-v5', AFTER_STOP, 'Soniox v5', '2027-02-01'),
    'openai/gpt-4o-transcribe-diarize': Recognition('openai', 'gpt-4o-transcribe-diarize', AFTER_STOP, '4o Diarize', '2027-02-26'),
}


# The first two ids are already saved on machines using the early cutter.
_SEGMENT_IDS = {'xai': 'segments', 'soniox': 'segments-soniox', 'assemblyai': 'segments-assemblyai'}
for _name, _route in tuple(RECOGNITION.items()):
    if _route.mode == AFTER_STOP:
        RECOGNITION[_SEGMENT_IDS.get(_name, f'segmented/{_name}')] = replace(
            _route, mode=SEGMENTED, label=f'{_route.label} · Segmented')


_STREAMS = {
    'soniox': (
        ('stt-rt-v6', 'Soniox v6', None),
        ('stt-rt-v5', 'Soniox v5', '2027-02-01'),
    ),
    'assemblyai': (
        ('assemblyai-stt-3-7-realtime', 'AssemblyAI 3.7', None),
        ('assemblyai-stt-3-7-realtime-agent', 'AssemblyAI Agent', None),
        ('universal-3-6-pro', 'Universal 3.6 Pro', None),
        ('universal-3-5-pro', 'Universal 3.5 Pro', '2027-02-01'),
        ('universal-streaming-english', 'Universal English', '2027-02-01'),
        ('universal-streaming-multilingual', 'Universal Multi', '2027-02-01'),
    ),
    'xai': (('grok-voice-transcribe-2.0', 'Grok Voice 2', None),),
    'openai': (
        ('gpt-live-transcribe', 'OpenAI Realtime', None),
        ('gpt-transcribe', 'GPT Transcribe', None),
        ('gpt-4o-mini-transcribe', '4o Mini STT', '2027-02-26'),
        ('gpt-4o-transcribe', '4o STT', '2027-02-26'),
        ('whisper-1', 'Whisper API', '2027-02-26'),
    ),
}
for _provider, _choices in _STREAMS.items():
    for _model, _label, _date in _choices:
        RECOGNITION[f'streaming/{_provider}/{_model}'] = Recognition(
            _provider, _model, STREAMING, f'{_label} · Streaming', _date)


def models(provider: str, mode: str = AFTER_STOP) -> tuple[str, ...]:
    return tuple(r.model for r in RECOGNITION.values() if r.provider == provider and r.mode == mode)


ENGINE_LABELS = {name: item.label for name, item in RECOGNITION.items()}
ENGINE_ORDER = tuple(ENGINE_LABELS)


def engine_names(configured: Iterable[str]) -> list[str]:
    return [*ENGINE_ORDER, *sorted(set(configured).difference(ENGINE_ORDER))]
