"""How to start each engine."""
import sys

from ..core.paths import OLD_LISTENER, listener_environment, listener_options
from ..core.process import argv, installed


# Temporary: a configuration from before GRUVE can name an engine by its old module.
OLD_ENGINES = {f'bnuuy_stt.engines.{name}': f'gruve.transcribe.cloud.{name}' for name in ('xai', 'assemblyai', 'soniox', 'openai')}
OLD_ENGINES['bnuuy_stt.engines.local'] = 'gruve.transcribe.local.worker'


def engine_spec(name, configured):
    """What the settings say about this engine, or else how to start a built-in one."""
    if name in configured:
        spec = configured[name]
    elif name == 'parakeet-classic' and 'parakeet' in configured:
        spec = configured['parakeet']
    elif name in ('parakeet', 'parakeet-classic'):
        spec = {'protocol': 'process', 'argv': [
            *listener_environment(), str(installed('gruve-listen', OLD_LISTENER)), *listener_options(),
            '--source', 'mic', '--output', 'unix:{socket}', '--format', 'jsonl']}
    else:
        spec = {'protocol': 'jsonl', 'argv': [sys.executable, '-P', '-m', *_program(name), '--socket', '{socket}']}
    if not isinstance(spec, dict) or spec.get('protocol') not in ('jsonl', 'process'):
        raise ValueError(f'unknown engine or invalid protocol: {name}')
    command = list(argv(spec.get('argv')))
    if '-m' in command[:-1]:
        module = command.index('-m') + 1
        command[module] = OLD_ENGINES.get(command[module], command[module])
    return {**spec, 'argv': command}


def _program(name):
    provider, _, model = name.partition('/')
    if name in ('xai', 'assemblyai', 'soniox'):
        return [f'gruve.transcribe.cloud.{name}']
    if provider == 'openai':
        from ..transcribe.cloud.openai import MODEL_KEYS
        module = 'gruve.transcribe.cloud.openai'
    elif provider == 'local':
        from ..transcribe.local.worker import MODEL_KEYS
        module = 'gruve.transcribe.local.worker'
    else:
        MODEL_KEYS = ()
    if model not in MODEL_KEYS:
        raise ValueError(f'unknown engine or invalid protocol: {name}')
    return [module, '--model', model]
