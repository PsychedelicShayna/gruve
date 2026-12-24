"""Built-in engine labels in selector order, followed by configured extras."""
from collections.abc import Iterable


ENGINE_LABELS = {
    'assemblyai': 'AssemblyAI',
    'soniox': 'Soniox',
    'openai/gpt-transcribe': 'GPT Transcribe',
    'openai/gpt-4o-mini-transcribe': '4o Mini STT',
    'openai/gpt-4o-transcribe': '4o STT',
    'openai/whisper-1': 'Whisper API',
    'parakeet': 'Parakeet',
    'parakeet-classic': 'Parakeet Live',
    'local/nemotron-streaming-en-0.6b': 'Nemotron EN',
    'local/parakeet-tdt-0.6b-v3': 'Parakeet v3',
    'local/whisper-base': 'Whisper Base',
    'local/whisper-large-v3-turbo': 'Whisper Turbo',
    'local/whisper-small': 'Whisper Small',
    'xai': 'Grok',
    'segments': 'Grok Live',
    'segments-soniox': 'Soniox Live',
}
ENGINE_ORDER = tuple(ENGINE_LABELS)


def engine_names(configured: Iterable[str]) -> list[str]:
    return [*ENGINE_ORDER, *sorted(set(configured).difference(ENGINE_ORDER))]
