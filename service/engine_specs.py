"""How to start each engine."""
import sys

from ..core.engines import RECOGNITION, SEGMENTED, STREAMING
from ..core.paths import OLD_LISTENER, listener_options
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
            str(installed('gruve-listen', OLD_LISTENER)), *listener_options(),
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
    route = RECOGNITION.get(name)
    if route is None:
        raise ValueError(f'unknown engine or invalid protocol: {name}')
    if route.mode == STREAMING and route.provider != 'local':
        return ['gruve.transcribe.cloud.streaming', '--provider', route.provider, '--model', route.model]
    if route.mode == SEGMENTED:
        args = ['gruve.transcribe.dictation.engine', '--provider', route.provider, '--model', route.model]
        if route.provider == 'local':
            args.extend(['--timeout', '540'])
        return args
    module = ('gruve.transcribe.local.worker' if route.provider == 'local'
              else f'gruve.transcribe.cloud.{route.provider}')
    if name == route.provider:  # Keep old launch commands and external wrappers valid.
        return [module]
    return [module, '--model', route.model]
