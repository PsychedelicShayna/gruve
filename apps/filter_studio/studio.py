"""One private loopback session for the validated Studio library."""
import json
import secrets
import subprocess
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

from . import author, handoff, nodes
from .browser import Browser
from ...shape.filters import chain, gallery

_ASSETS = {'/': ('index.html', 'text/html'), '/studio.js': ('studio.js', 'text/javascript'),
           '/studio.css': ('studio.css', 'text/css'), '/nodes.js': ('nodes.js', 'text/javascript'),
           '/nodes.css': ('nodes.css', 'text/css'),
           '/author.js': ('author.js', 'text/javascript')}


class Studio(ThreadingHTTPServer):
    def __init__(self, home, name=None, *, runtime=None):
        self.home = home
        self.name = name
        self.browser = Browser(home, name, runtime)
        self.conversations = author.Conversations(home)
        self.token = secrets.token_urlsafe(32)
        self.last_seen = time.monotonic()
        super().__init__(('127.0.0.1', 0), _Handler)
        self.host = f'127.0.0.1:{self.server_port}'
        self.url = f'http://{self.host}/#{self.token}'

    def server_close(self):
        super().server_close()
        self.browser.close()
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
        try:
            route = urlsplit(self.path)
            path = route.path
            selected = server.name
            if route.scheme or route.netloc or route.fragment or route.query and path != '/api/chain':
                raise ValueError('Invalid Studio address')
            if route.query:
                query = parse_qs(route.query, keep_blank_values=True, strict_parsing=True, max_num_fields=1)
                if set(query) != {'name'}:
                    raise ValueError('Choose a pipeline name')
                selected = query['name'][0]
            if self.command == 'GET':
                doc = chain.load(server.home, selected) if path == '/api/chain' else server.browser.get(path)
            else:
                size = int(self.headers.get('Content-Length', '0'))
                limit = 4 * 1024 * 1024 if path in ('/api/save', '/api/try', '/api/native') else 512 * 1024
                if not 0 < size <= limit or self.headers.get_content_type() != 'application/json':
                    raise ValueError(f'Expected JSON of at most {limit // 1024} KiB')
                body = json.loads(self.rfile.read(size))
                if not isinstance(body, dict):
                    raise ValueError('Expected a JSON object')
                if path.startswith('/api/chat/'):
                    doc = server.conversations.request(path[10:], body)
                elif path.startswith('/api/node/'):
                    if path == '/api/node/save':
                        raise gallery.NativeOnly('Review executable scripts in the native Studio.')
                    doc = nodes.request(server.home, body.get('selected', selected), path[10:], body)
                elif path == '/api/chain':
                    doc = server.browser.chain_save(selected, body)
                else:
                    doc = server.browser.post(path, body)
        except handoff.Declined as exc:
            return self._reply(409, {'kind': 'declined', 'error': str(exc)})
        except (gallery.NativeOnly, gallery.Busy, gallery.Changed) as exc:
            kind = 'native' if isinstance(exc, gallery.NativeOnly) else 'busy' if isinstance(exc, gallery.Busy) else 'changed'
            return self._reply(409, {'kind': kind, 'error': str(exc)})
        except (AttributeError, KeyError, TypeError, SyntaxError, RecursionError, MemoryError):
            return self._reply(400, {'error': 'Invalid Studio document or request'})
        except LookupError:
            return self._reply(404, {'error': 'Unknown resource'})
        except (OSError, ValueError, RuntimeError, subprocess.TimeoutExpired) as exc:
            return self._reply(400, {'error': str(exc)})
        self._reply(200, doc)

    do_GET = do_POST = _handle


def open_editor(home, name=None, *, python_node=False, runtime=None):
    home.ensure()
    if name is not None:
        gallery.document(home, name)  # A missing link can still be repaired in Studio.
    with Studio(home, name, runtime=runtime) as server:
        url = server.url + ('/python' if python_node else '')
        opener = subprocess.Popen(['xdg-open', url], start_new_session=True)
        server.timeout = 2
        while time.monotonic() - server.last_seen < 3600:
            if opener.poll():
                raise RuntimeError('Could not open Filter Studio in your browser')
            server.handle_request()
