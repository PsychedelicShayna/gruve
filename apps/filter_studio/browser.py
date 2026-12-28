"""Browser operations scoped to GRUVE's validated Studio library."""
from contextlib import contextmanager
from threading import Event, Lock

from . import trials
from ...core.control import request
from ...core.engines import RECOGNITION
from ...core.paths import DICTATION, runtime_folder, settings_folder
from ...core.signin import keys
from ...service import choices
from ...shape.filters import chain, gallery, source_files


def fields(body, required, optional=()):
    if not isinstance(body, dict) or not set(required) <= body.keys() <= set(required) | set(optional):
        raise ValueError('Unexpected Studio request. Reopen the editor and try again.')


def _row(row):
    if row is None:
        return None
    return {key: row[key] for key in ('id', 'started', 'state', 'engine', 'preset', 'started_preset',
                                      'steps', 'step_info', 'plan_revision', 'delivery', 'action', 'editing',
                                      'begun', 'delivering', 'luna_timing', 'separate_preview') if key in row}


class Browser:
    def __init__(self, home, selected, runtime=None):
        self.home = home
        self.selected = selected
        self.runtime = runtime or runtime_folder(DICTATION)
        self.lock = Lock()
        self.samples = {}
        self.closed = False

    def close(self):
        with self.lock:
            self.closed = True
            for stop in self.samples.values():
                stop.set()

    def status(self):
        """No dictation, server errors, usage payloads, prompts or key material."""
        try:
            data = request(self.runtime, {'command':'status'}, connect=.5, reply=2)
        except (OSError, RuntimeError, ValueError):
            data = {}
        engine = data.get('engine')
        route = RECOGNITION.get(engine)
        try:
            active = choices.describe(self.home.resolve())
        except (OSError, ValueError):
            active = None
        return dict(online=bool(data), engine=engine, provider=route.provider if route else None,
                    model=route.model if route else None, mode=route.mode if route else None,
                    timing=choices.timing(engine) if engine else None, state=data.get('state'),
                    words=(self.home.root/'show-words').exists(), active=self.home.preset(),
                    selection=active, delivery=self.home.input_method(), methods=self.home.input_names(),
                    recording_plan=_row(data.get('recording_plan')),
                    queue=[_row(row) for row in data.get('queue', [])])

    def get(self, path):
        if path == '/api/gallery':
            return dict(items=gallery.catalog(self.home), selected=self.selected)
        if path == '/api/status':
            return self.status()
        if path == '/api/trash':
            return dict(items=gallery.trashed(self.home))
        if path == '/api/keys':
            if self.home.root.resolve() != settings_folder().resolve():
                raise ValueError('Key status is available only for the GRUVE settings folder')
            return dict(providers=keys.availability())
        raise LookupError('Unknown resource')

    @contextmanager
    def sample(self, ident):
        if not isinstance(ident, str) or not ident or len(ident) > 100:
            raise ValueError('Choose a sample identifier')
        with self.lock:
            if self.closed or self.samples:
                raise gallery.Busy('Stop the previous trial or let it finish')
            self.samples[ident] = stop = Event()
        try:
            yield stop
        finally:
            with self.lock:
                self.samples.pop(ident, None)

    def post(self, path, body):
        if path == '/api/read':
            fields(body, ('name', 'filename'))
            return gallery.read(self.home, body['name'], body['filename'])
        if path == '/api/document':
            fields(body, ('name',))
            return gallery.document(self.home, body['name'])
        if path == '/api/review':
            fields(body, ('name',), ('method',))
            return choices.review(self.home, body['name'], body.get('method'))
        if path == '/api/model':
            fields(body, ('source',), ('changes',))
            source = body['source']
            if not isinstance(source, str) or len(source.encode()) > source_files.MAX_SOURCE:
                raise ValueError('Expected a Python draft up to 256 KiB')
            if 'changes' in body:
                source = source_files.configure(source, body['changes'])
            return dict(model=source_files.model_info(source), source=source)
        if path == '/api/create':
            fields(body, ('name',))
            return gallery.create(self.home, body['name'])
        if path in ('/api/duplicate', '/api/rename'):
            fields(body, ('name', 'stamp', 'new_name'))
            function = gallery.duplicate if path == '/api/duplicate' else gallery.rename
            return function(self.home, body['name'], body['stamp'], body['new_name'])
        if path == '/api/trash':
            fields(body, ('name', 'stamp'))
            return gallery.trash(self.home, body['name'], body['stamp'])
        if path in ('/api/save', '/api/try'):
            testing = path == '/api/try'
            fields(body, ['name','stamp','stages','changes'] + (['sample','id'] if testing else []),
                   ('references',))
            args = (self.home, body['name'], body['stamp'], body['stages'], body['changes'])
            if testing:
                with self.sample(body['id']) as stop:
                    return trials.offline(*args, body['sample'], stop, references=body.get('references'))
            return gallery.save(*args, native=False, references=body.get('references'))
        if path == '/api/stop':
            fields(body, ('id',))
            with self.lock:
                stop = self.samples.get(body['id'])
                if stop:
                    stop.set()
            return dict(stopped=bool(stop))
        raise LookupError('Unknown resource')

    def chain_save(self, name, body):
        """Adapt the old canvas's version field to the same reviewed write path."""
        fields(body, ('revision', 'stages'))
        with chain.lock(self.home, shared=True):
            old = chain.load(self.home, name)
            if old['revision'] != body['revision']:
                raise ValueError('Filters changed since opening. Reload before saving.')
            doc = gallery.Library(self.home).document(name)
            proposed = body['stages']
            chain._validate(proposed)
            if proposed and proposed[0]['type'] == 'luna' and proposed[:1] != old['stages'][:1]:
                raise ValueError('Enable or change Luna in the native Studio')
        gallery.save(self.home, name, doc['stamp'], proposed, [], native=False, references=doc['references'])
        return chain.load(self.home, name)
