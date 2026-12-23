"""One owner for speech selection, synthesis and cancellation; no capture."""
import argparse
import contextlib
import fcntl
import json
import os
from pathlib import Path
import shutil
import signal
import socket
import socketserver
import struct
import subprocess
import sys
import tempfile
import warnings

from .voice_card import choose_local_voice, validate_tweaks
from ..cloud import xai
from ...core.paths import python_path
from ...core.process import installed

PHONON = 'local:phonon-31m'
COMMAND = [sys.executable, '-P', '-m', 'gruve.speak.dispatch']


def local_command(command, *arguments):
    binary = os.environ.get('BNUUY_TTS_BIN') or str(installed('gruve-voices', 'bnuuy-tts'))
    return subprocess.run([binary, command, *arguments], capture_output=True, text=True, timeout=70)


def local_voices(preferred=None):
    result = local_command('voices')
    if result.returncode:
        raise RuntimeError(result.stderr.strip() or 'Local voice discovery failed')
    voices = []
    default = None
    for line in result.stdout.splitlines():
        name, style, *settings = line.split('\t')
        choice = 'local:' + name
        settings = dict(setting.split('=', 1) for setting in settings)
        language = settings['language_name']
        label = 'Local Phonon 31M · English' if choice == PHONON else f'Local Kokoro · {name} · {language}'
        voices.append({
            'id': choice, 'name': label, 'style': style,
            'language': settings['language'], 'language_name': language,
            'defaults': {'speed': float(settings['speed']), 'initial_silence': int(settings['initial_silence'])},
        })
        if settings.get('default') == 'true':
            default = choice
    preferred = preferred if preferred and preferred != 'local' else default
    voices.sort(key=lambda voice: (
        voice['id'] != preferred,
        1 if voice['language'] == 'es' else 0,
        voice['id'],
    ))
    return voices


def resolve_choice(choice):
    if choice != 'local':
        return choice
    voices = local_voices()
    if not voices:
        raise RuntimeError('No selectable local voices')
    return voices[0]['id']


def roster(offline=True, preferred=None):
    result = local_voices(preferred)
    voices = xai.list_voices(offline=offline)
    priority = {'altair': 0, 'kepler': 1}
    voices.sort(key=lambda voice: priority.get(voice['id'].casefold(), 2))
    result.extend({'id': 'xai:' + v['id'], 'name': 'xAI · ' + v['name']} for v in voices)
    return result


def atomic(path, value):
    path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    temporary = path.with_suffix('.tmp')
    temporary.write_text(json.dumps(value) + '\n')
    temporary.chmod(0o600)
    temporary.replace(path)


def request(runtime, message):
    with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as stream:
        stream.settimeout(75)
        stream.connect(str(runtime / 'control.sock'))
        stream.sendall(json.dumps(message).encode() + b'\n')
        response = json.loads(stream.makefile('rb').readline())
    if not response['ok']: raise RuntimeError(response['error'])
    return response['result']


class Controller:
    def __init__(self, args):
        self.args = args
        state = json.loads(args.state.read_text()) if args.state.exists() else {'choice': 'local'}
        self.choice = resolve_choice(state['choice'])
        self.tweaks = {choice: validate_tweaks(values) for choice, values in state.get('tweaks', {}).items()}
        self.worker = None
        self.job = None
        self.error = None

    def local(self, command, *arguments, required=True):
        result = local_command(command, *arguments)
        if result.returncode and required:
            raise RuntimeError(result.stderr.strip() or result.stdout.strip() or 'Local TTS command failed: ' + command)
        return result

    def reap(self):
        if self.worker is not None and self.worker.poll() is not None:
            code = self.worker.returncode
            if code:
                self.error = (self.job / 'worker.log').read_text(errors='replace')[-4000:] or f'Speech worker exited {code}'
            self.worker = None
            shutil.rmtree(self.job)
            self.job = None

    def stop_worker(self):
        self.reap()
        if self.worker is not None:
            # The process group belongs to the live Popen child, never a persisted PID.
            try: os.killpg(self.worker.pid, signal.SIGTERM)
            except ProcessLookupError: pass
            try: self.worker.wait(timeout=3)
            except subprocess.TimeoutExpired:
                os.killpg(self.worker.pid, signal.SIGKILL)
                self.worker.wait()
            self.worker = None
            shutil.rmtree(self.job)
            self.job = None

    def xai_phase(self):
        if self.worker is None:
            return None
        return 'playing' if (self.job / 'playing').exists() else 'synthesizing'

    def local_status(self):
        result = self.local('status', required=False)
        if result.returncode:
            return None
        return dict(line.split('=', 1) for line in result.stdout.splitlines() if '=' in line)

    def stop(self):
        self.stop_worker()
        # Clear queued local speech as well: switching engines cannot resume an old queue.
        self.local('clear')

    def status(self):
        self.reap()
        return {'choice': self.choice, 'tweaks': self.tweaks, 'xai_busy': self.worker is not None, 'xai_phase': self.xai_phase(), 'error': self.error, 'local': self.local_status()}

    def ensure_local_voice(self, choice, tweaks=None):
        tweaks = self.tweaks.get(choice, {}) if tweaks is None else tweaks
        parameters = [f'{key}={value}' for key, value in tweaks.items()]
        self.local('use', choice.removeprefix('local:'), *parameters)

    def handle(self, message):
        command = message['command']
        self.reap()
        if command == 'status': return self.status()
        if command == 'indicator':
            return {'choice': self.choice, 'xai_phase': self.xai_phase(), 'error': self.error}
        if command == 'stop':
            self.stop()
            return self.status()
        if command == 'choose':
            choice = resolve_choice(message['choice'])
            if choice not in {v['id'] for v in roster()}: raise ValueError('Unknown voice: ' + choice)
            tweaks = validate_tweaks(message.get('tweaks', self.tweaks.get(choice, {})))
            self.stop()
            if choice.startswith('local:'):
                self.ensure_local_voice(choice, tweaks)
                self.tweaks[choice] = tweaks
            atomic(self.args.state, {'choice': choice, 'tweaks': self.tweaks})
            self.choice = choice
            self.error = None
            return self.status()
        if command != 'toggle': raise ValueError('Unknown command: ' + command)
        if self.worker is not None:
            self.stop()
            return self.status()
        local = self.local_status()
        if local is None:
            raise RuntimeError('Local TTS status unavailable; refusing potentially overlapping playback')
        busy = local.get('speaking') == 'true' or int(local.get('queue_depth', '0'))
        if busy:
            self.stop()
            return self.status()
        self.error = None
        if self.choice.startswith('local:'):
            self.ensure_local_voice(self.choice)
            self.local('toggle-primary')
            return self.status()
        if self.choice not in {v['id'] for v in roster()}: raise ValueError('Selected voice is no longer supported; select another')
        # Reuse exactly Go's persisted newest PRIMARY/CLIPBOARD tracking.
        text = self.local('selection').stdout
        if not text.strip(): raise ValueError('Selection is empty')
        self.job = Path(tempfile.mkdtemp(prefix='speech-', dir=self.args.runtime))
        (self.job / 'text').write_text(text)
        (self.job / 'text').chmod(0o600)
        with (self.job / 'worker.log').open('wb') as log:
            self.worker = subprocess.Popen([*COMMAND, '_worker', self.choice[4:], str(self.job)], stdout=log, stderr=log, stdin=subprocess.DEVNULL, start_new_session=True)
        return self.status()


def daemon(args):
    args.runtime.mkdir(parents=True, exist_ok=True, mode=0o700)
    args.runtime.chmod(0o700)
    lock = (args.runtime / 'owner.lock').open('a')
    fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    control = Controller(args)
    address = args.runtime / 'control.sock'
    address.unlink(missing_ok=True)

    class Handler(socketserver.StreamRequestHandler):
        def handle(self):
            self.request.settimeout(5)
            _, uid, _ = struct.unpack('3i', self.request.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
            if uid != os.getuid(): return
            try:
                line = self.rfile.readline(65537)
                if len(line) > 65536: raise ValueError('Control request too large')
                result = {'ok': True, 'result': control.handle(json.loads(line))}
            except Exception as error:
                result = {'ok': False, 'error': str(error)}
            try: self.wfile.write(json.dumps(result).encode() + b'\n')
            except BrokenPipeError: pass

    stopping = False
    def stop_signal(*unused):
        nonlocal stopping
        stopping = True
    signal.signal(signal.SIGTERM, stop_signal)
    signal.signal(signal.SIGINT, stop_signal)
    try:
        with socketserver.UnixStreamServer(str(address), Handler) as server:
            address.chmod(0o600)
            server.timeout = 0.2
            print('gruve speak READY', flush=True)
            while not stopping:
                server.handle_request()
                control.reap()
    finally:
        control.stop_worker()
        address.unlink(missing_ok=True)
        lock.close()


def select(args):
    error = None
    status = request(args.runtime, {'command': 'status'})
    current = status['choice']
    try:
        discovery = subprocess.run([*COMMAND, '_discover', current], capture_output=True, text=True, timeout=3)
        if discovery.returncode:
            raise RuntimeError(discovery.stderr.strip() or 'Discovery failed')
        voices = json.loads(discovery.stdout)
        error = discovery.stderr.strip() or None
    except Exception as exc:
        voices = roster(preferred=current)
        error = 'Using cached/documented xAI voices: ' + str(exc)
    if error: print(error, file=sys.stderr)
    selected = next((i for i, voice in enumerate(voices) if voice['id'] == current), 0)
    command = ['rofi', '-dmenu', '-i', '-no-sort', '-no-custom', '-format', 'i', '-p', 'Speak with', '-selected-row', str(selected)]
    if error: command.extend(['-mesg', error])
    result = subprocess.run(command, input='\n'.join(v['name'] for v in voices) + '\n', text=True, capture_output=True)
    if result.returncode == 1: return
    if result.returncode: raise RuntimeError(result.stderr.strip() or 'Rofi failed')
    index = int(result.stdout.strip())
    if not 0 <= index < len(voices): raise ValueError('Invalid picker selection')
    voice = voices[index]
    message = {'command': 'choose', 'choice': voice['id']}
    if voice['id'].startswith('local:') and voice['id'] != PHONON:
        tweaks = choose_local_voice(voice, status.get('tweaks', {}).get(voice['id'], {}))
        if tweaks is None:
            return
        message['tweaks'] = tweaks
    request(args.runtime, message)


def play_xai(text, voice, playing):
    # mpv starts while the first sentence is synthesised, so its start-up is not waited for.
    player = subprocess.Popen(['mpv', '--no-video', '--no-terminal', '--demuxer=rawaudio', '--demuxer-rawaudio-format=s16le',
        '--demuxer-rawaudio-channels=1', f'--demuxer-rawaudio-rate={xai.RATE}', '-'], stdin=subprocess.PIPE)
    try:
        for chunk in xai.stream(text, voice):
            player.stdin.write(chunk)
            player.stdin.flush()
            playing.touch()
    except BrokenPipeError:
        pass  # The player's exit code says why it left.
    finally:
        # What has arrived is still played, also when a later piece fails.
        with contextlib.suppress(BrokenPipeError):
            player.stdin.close()
        code = player.wait()
    if code:
        raise RuntimeError(f'mpv exited {code}')


def _run():
    if len(sys.argv) > 1 and sys.argv[1] == '_discover':
        with warnings.catch_warnings(record=True) as notices:
            warnings.simplefilter('always')
            voices = roster(offline=False, preferred=sys.argv[2] if len(sys.argv) > 2 else None)
        print(json.dumps(voices))
        for notice in notices:
            print(str(notice.message)[:240], file=sys.stderr)
        return
    if len(sys.argv) > 1 and sys.argv[1] == '_worker':
        voice, folder = sys.argv[2:]
        folder = Path(folder)
        play_xai((folder / 'text').read_text(), voice, folder / 'playing')
        return
    parser = argparse.ArgumentParser(prog='gruve speak', description=__doc__)
    parser.add_argument('--runtime', type=Path, default=Path(os.environ.get('XDG_RUNTIME_DIR', f'/tmp/bnuuy-voice-{os.getuid()}')) / 'bnuuy-voice')
    parser.add_argument('--state', type=Path, default=Path(os.environ.get('XDG_STATE_HOME', Path.home() / '.local/state')) / 'bnuuy-voice/selection.json')
    parser.add_argument('--refresh', action='store_true', help='Explicitly refresh the xAI voice roster (network)')
    parser.add_argument('command', choices=['daemon', 'select', 'choose', 'toggle', 'stop', 'status', 'voices'])
    parser.add_argument('choice', nargs='?')
    args = parser.parse_args()
    if args.refresh:
        xai.list_voices(refresh=True)
    if args.command == 'daemon': daemon(args)
    elif args.command == 'select': select(args)
    elif args.command == 'voices': print(json.dumps(roster(), indent=2))
    else: print(json.dumps(request(args.runtime, {'command': args.command, 'choice': args.choice}), indent=2))


def main():
    os.environ['PYTHONPATH'] = python_path()  # The worker and the voice discovery import this package too.
    try: _run()
    except (Exception, KeyboardInterrupt) as error:
        print('gruve speak: ' + (str(error) or 'interrupted'), file=sys.stderr)
        return 1
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
