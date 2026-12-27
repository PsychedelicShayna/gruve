"""One loopback editor session, scoped to the preset chosen in rofi."""
import json
import secrets
import subprocess
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from . import author, nodes
from ...shape.filters import chain

_ASSETS = {'/': ('index.html', 'text/html'), '/studio.js': ('studio.js', 'text/javascript'),
           '/studio.css': ('studio.css', 'text/css'), '/nodes.js': ('nodes.js', 'text/javascript'),
           '/nodes.css': ('nodes.css', 'text/css'),
           '/author.js': ('author.js', 'text/javascript')}


class Studio(ThreadingHTTPServer):
    def __init__(self, home, name):
        self.home = home
        self.name = name
        self.conversations = author.Conversations(home)
        self.token = secrets.token_urlsafe(32)
        self.last_seen = time.monotonic()
        super().__init__(('127.0.0.1', 0), _Handler)
        self.host = f'127.0.0.1:{self.server_port}'
        self.url = f'http://{self.host}/#{self.token}'

    def server_close(self):
        super().server_close()
        self.conversations.close()

    def get_request(self):
        conn, addr = super().get_request()
        conn.settimeout(10)
        return conn, addr


class _Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def _reply(self, status, data, mime='application/json'):
        if mime == 'application/json':
            data = json.dumps(data).encode()
        self.send_response(status)
        self.send_header('Content-Type', mime + '; charset=utf-8')
        self.send_header('Content-Length', str(len(data)))
        self.send_header('Cache-Control', 'no-store')
        self.send_header('Referrer-Policy', 'no-referrer')
        self.send_header('X-Content-Type-Options', 'nosniff')
        self.send_header('Content-Security-Policy', "default-src 'none'; script-src 'self'; "
                         "style-src 'self' 'unsafe-inline'; connect-src 'self'; img-src 'self' data:; "
                         "frame-ancestors 'none'; base-uri 'none'; form-action 'none'")
        self.end_headers()
        self.wfile.write(data)

    def _handle(self):
        server = self.server
        if self.headers.get('Host') != server.host:
            return self._reply(403, {'error': 'Invalid host'})
        if self.command == 'GET' and self.path in _ASSETS:
            name, mime = _ASSETS[self.path]
            return self._reply(200, (Path(__file__).with_name('web') / name).read_bytes(), mime)
        token = self.headers.get('X-Studio-Token', '')
        if (not token.isascii() or not secrets.compare_digest(token, server.token)
                or self.headers.get('Origin', 'http://' + server.host) != 'http://' + server.host
                or self.headers.get('Sec-Fetch-Site', 'same-origin') != 'same-origin'):
            return self._reply(403, {'error': 'Reopen this filter from the filter menu.'})
        server.last_seen = time.monotonic()
        if self.path == '/api/ping' and self.command == 'GET':
            return self._reply(200, {'ok': True})
        node = self.command == 'POST' and self.path.startswith('/api/node/')
        chat = self.command == 'POST' and self.path.startswith('/api/chat/')
        if not node and not chat and self.path != '/api/chain':
            return self._reply(404, {'error': 'Unknown resource'})
        try:
            if self.command == 'GET':
                doc = chain.load(server.home, server.name)
            else:
                size = int(self.headers.get('Content-Length', '0'))
                if not 0 < size <= 512 * 1024 or self.headers.get_content_type() != 'application/json':
                    raise ValueError('Expected JSON of at most 512 KiB')
                body = json.loads(self.rfile.read(size))
                if chat and isinstance(body, dict):
                    return self._reply(200, server.conversations.request(self.path[10:], body))
                if node and isinstance(body, dict):
                    return self._reply(200, nodes.request(server.home, server.name, self.path[10:], body))
                if not isinstance(body, dict) or set(body) != {'revision', 'stages'}:
                    raise ValueError('Expected a revision and stages')
                proposed = body['stages']
                if (isinstance(proposed, list) and proposed and isinstance(proposed[0], dict)
                        and proposed[0].get('type') == 'luna'
                        and chain.load(server.home, server.name)['stages'][:1] != proposed[:1]):
                    raise ValueError('Enable or change Luna in the native pipeline timeline')
                doc = chain.save(server.home, server.name, body['revision'], body['stages'])
        except (OSError, ValueError, RecursionError, SyntaxError, KeyError, TypeError, subprocess.TimeoutExpired) as exc:
            return self._reply(400, {'error': str(exc)})
        self._reply(200, doc)

    do_GET = do_POST = _handle


def open_editor(home, name, *, python_node=False):
    chain.load(home, name)  # Surface invalid filters in rofi before launching a tab.
    with Studio(home, name) as server:
        url = server.url + ('/python' if python_node else '')
        opener = subprocess.Popen(['xdg-open', url], start_new_session=True)
        server.timeout = 2
        while time.monotonic() - server.last_seen < 3600:
            if opener.poll():
                raise RuntimeError('Could not open Filter Studio in your browser')
            server.handle_request()
