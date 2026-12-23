"""i3blocks indicator for the dictation service."""
import json
import socket
import sys
import threading
import time

from ...core.process import detach

# i3bar click buttons: left, middle, right, scroll up, scroll down.
OPEN, CONFIGURE, CYCLE_INPUT, PRESET_BACK, PRESET_NEXT = 1, 2, 3, 4, 5



class Bar:
    def __init__(self, runtime, home, configure_command):
        self.runtime, self.home, self.configure_command = runtime, home, configure_command
        self.state = None  # None while the controller is unreachable.
        self.notice = None
        self.printed = None
        self.lock = threading.Lock()

    def text(self):
        preset = self.home.preset() or 'raw'
        method = self.home.input_method() or '?'
        state = self.state
        if state is None:
            return f'STT offline | {method} | {preset}', '#ff7676'
        text = f"STT {state['state']} | {method} | {preset}"
        if state['pipeline'] != 'idle':
            text += ' | ' + state['pipeline']
        if state.get('usage'):
            text += ' | ' + json.dumps(state['usage'], separators=(',', ':'))
        error = self.notice or state.get('error')
        if error:
            text += ' | ' + error
        return text, '#ff7676' if error else '#c4e6db'

    def render(self):
        with self.lock:
            text, color = self.text()
            line = json.dumps({'full_text': text, 'color': color})
            if line != self.printed:
                print(line, flush=True)
                self.printed = line

    def click(self, button):
        self.notice = None
        if button == OPEN:
            detach(['xdg-open', str(self.home.root)])
        elif button == CONFIGURE:
            detach(self.configure_command)
        elif button == CYCLE_INPUT:
            self.home.cycle('input')
        elif button in (PRESET_BACK, PRESET_NEXT):
            self.home.cycle('preset', -1 if button == PRESET_BACK else 1)

    def clicks(self, stream):
        # i3blocks writes one click per line to a persistent block's stdin:
        # a JSON object with format=json, the bare button number otherwise.
        for line in stream:
            try:
                event = json.loads(line)
                button = int(event['button'] if isinstance(event, dict) else event)
            except (ValueError, KeyError, TypeError):
                continue
            try:
                self.click(button)
            except Exception as exc:
                self.notice = str(exc)
            self.render()

    def subscribe(self):
        with socket.socket(socket.AF_UNIX) as sock:
            sock.settimeout(2)
            sock.connect(str(self.runtime/'control.sock'))
            sock.sendall(b'{"command":"subscribe"}\n')
            # The 1s timeout re-renders so symlink changes made elsewhere show up promptly.
            sock.settimeout(1)
            buffer = b''
            while True:
                try:
                    chunk = sock.recv(65536)
                except TimeoutError:
                    self.render()
                    continue
                if not chunk:
                    return
                buffer += chunk
                *lines, buffer = buffer.split(b'\n')
                for line in lines:
                    self.state = json.loads(line)
                self.render()

    def run(self, stdin=sys.stdin):
        try:
            self.home.ensure()
        except OSError as exc:
            self.notice = str(exc)
        threading.Thread(target=self.clicks, args=(stdin,), daemon=True).start()
        while True:
            try:
                self.subscribe()
            except OSError:
                pass
            self.state = None
            self.render()
            time.sleep(1.5)
