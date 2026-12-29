"""Browser operations scoped to GRUVE's validated Studio library."""
from contextlib import contextmanager
from threading import Event, Lock

from . import handoff, nodes, trials
from ...core.control import request
from ...core.engines import RECOGNITION
from ...core.paths import DICTATION, runtime_folder, settings_folder
from ...core.signin import keys
from ...service import choices
from ...shape.filters import chain, gallery, inspection, library, source_files
from ...shape.filters.stages import Luna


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
        self.selected = self.canvas = selected
        self.runtime = runtime or runtime_folder(DICTATION)
        self.lock = Lock()
        self.samples = {}
        self.closing = Event()
        self.dialog = Lock()

    def close(self):
        with self.lock:
            self.closing.set()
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
            if self.closing.is_set() or self.samples:
                raise gallery.Busy('Stop the previous trial or let it finish')
            self.samples[ident] = stop = Event()
        try:
            yield stop
        finally:
            with self.lock:
                self.samples.pop(ident, None)

    def post(self, path, body):
        if path == '/api/native':
            fields(body, ('op', 'data'))
            if not isinstance(body['data'], dict):
                raise ValueError('Expected a Studio operation')
            return self.native(body['op'], body['data'])
        if path == '/api/preview':
            return self.apply(body, preview=True)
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

    def canvas_name(self):
        """Pick one usable initial pipeline for the original, single-document canvas."""
        with self.lock:
            if self.canvas is None:
                items = [r['name'] for r in gallery.catalog(self.home) if not r['error']]
                if not items:
                    raise ValueError('Create a pipeline in Studio first')
                active = self.home.preset()
                self.canvas = active if active in items else items[0]
            return self.canvas

    def node(self, name, action, body):
        if action == 'try':
            with self.sample('canvas') as stop:
                return nodes.preview(body['source'], body['sample'], stop)
        if action != 'save':
            return nodes.request(self.home, name, action, body)
        # Older canvases submit a file or shared step relative to the open
        # document. The owner of the edit must be named in the native dialog.
        fields(body, ('revision', 'stage', 'source', 'name', 'original'), ('selected',))
        stage = body['stage']
        with chain.lock(self.home, shared=True):
            old = chain.load(self.home, name)
            changed = old['revision'] != body['revision']
            if stage is not None:
                if changed:
                    raise gallery.Changed('The document changed. Copy your edits before reloading.')
                path = nodes._path(self.home, name, old, stage)
                owner = stage['name'] if stage['type'] == 'preset' else name
                doc = gallery.Library(self.home).document(owner)
                if body['original'] != source_files.read(path):
                    raise gallery.Changed('The saved script changed. Copy your edits before reloading.')
                edit = dict(name=path.name, original=body['original'], source=body['source'])
        if stage is None:
            created = self.native('create-script', dict(name=body['name'], source=body['source']))
            stage = dict(type='preset', name=created['name'])
        else:
            self.save(dict(name=owner, stamp=doc['stamp'], stages=None, changes=[edit]))
        return dict(stage=stage, doc=chain.load(self.home, name), changed=changed)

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
        data = dict(name=name, stamp=doc['stamp'], stages=proposed, changes=[], references=doc['references'])
        try:
            self.post('/api/save', data)
        except gallery.NativeOnly:
            self.save(data)
        return chain.load(self.home, name)

    def confirm(self, proposal):
        if not self.dialog.acquire(blocking=False):
            raise gallery.Busy('Finish the open native review first')
        try:
            if (handoff.decide(self.home, self.runtime, proposal, self.closing) is not True
                    or self.closing.is_set()):
                raise handoff.Declined('Cancelled in GRUVE. Your browser draft is still available.')
        finally:
            self.dialog.release()

    def apply(self, data, *, preview):
        fields(data, ('name', 'method', 'revision'), ('current',))
        current = data.get('current')
        if current is not None:
            fields(current, ('id', 'started'))
            if type(current['id']) is not int or type(current['started']) not in (int, float):
                raise ValueError('Review this recording again')
        choice = choices.review(self.home, data['name'], data['method'])
        if data['revision'] != choice['revision'] or choice['method'] != data['method']:
            raise gallery.Changed('The selected pipeline changed. Please review it again.')
        separate = choice['editing'] == 'preview'
        check = choices.command(self.home, choice, current=current, preview=True, separate_preview=separate)
        try:
            forecast = request(self.runtime, check, connect=.75, reply=5)
        except (FileNotFoundError, ConnectionRefusedError):
            forecast = dict(applied='next', reason='The recorder is offline.', recording_plan=None,
                            next_pipeline=dict(choice, separate_preview=separate))
        forecast['recording_plan'] = _row(forecast.get('recording_plan'))
        if preview:
            return forecast
        self.confirm(dict(op='apply', choice=choice, forecast=forecast))
        # Never broaden an approval for the next recording to a current one.
        target = current if forecast['applied'] == 'current' else None
        change = choices.command(self.home, choice, current=target, separate_preview=separate,
                                 allow_luna=True, allow_action=True)
        try:
            receipt = request(self.runtime, change, connect=.75)
        except (FileNotFoundError, ConnectionRefusedError):
            receipt = choices.offline(self.home, change)
        receipt['recording_plan'] = _row(receipt.get('recording_plan'))
        return receipt

    def native(self, op, data):
        if op == 'apply':
            return self.apply(data, preview=False)
        if op == 'save':
            return self.save(data)
        if op == 'create-script':
            fields(data, ('name', 'source'))
            nodes._name(data['name'])
            library.new_path(self.home, data['name'])
            source_files.check_python(data['name'], data['source'])
            self.confirm(dict(op=op, name=data['name'], source=data['source']))
            return gallery.create_script(self.home, data['name'], data['source'])
        if op == 'restore':
            fields(data, ('id',))
            receipt, stamp = gallery.review_restore(self.home, data['id'])
            self.confirm(dict(op=op, receipt=receipt))
            return gallery.restore(self.home, receipt['id'], expected=stamp)
        if op == 'open':
            fields(data, ('page',), ('name', 'filename'))
            if data['page'] not in ('studio', 'keys', 'speech', 'privacy'):
                raise ValueError('Choose a native Studio page')
            if data['page'] != 'studio' and set(data) != {'page'}:
                raise ValueError('Open files from the Studio page')
            if 'filename' in data:
                if not data.get('name'):
                    raise ValueError('Choose the pipeline that owns the file')
                gallery.read(self.home, data['name'], data['filename'])
            elif 'name' in data:
                gallery.document(self.home, data['name'])
            self.confirm(dict(op=op, **data))
            return dict(opened=True)
        raise ValueError('Choose a supported Studio operation')

    def save(self, data):
        fields(data, ('name', 'stamp', 'stages', 'changes'), ('references',))
        home, name, stamp = self.home, data['name'], data['stamp']
        stages, changes, references = data['stages'], data['changes'], data.get('references')
        with chain.lock(home, shared=True, timeout=1):
            view = gallery.Library(home)
            draft = gallery.draft(view, name, stamp, stages, changes, references)
            old = draft.document
            gallery._check_prompts(old, draft.edits)
            approval = gallery._check_plan(view, old, draft.stages, draft.files, native=True,
                                           allow_luna=True, allow_action=True)
            after, _ = chain._Resolver(home).expand(view.paths[name], draft.stages, files=draft.files)
            luna = after[0] if after and isinstance(after[0], Luna) else None
            action = bool(after and after[-1].suffix == '.action')
            changed = [edit for edit in changes if edit['name'] in draft.edits]
            proposal = dict(op='save', name=name, active=old['active'], selected=old['selected'],
                            callers=old['callers'], before=old['stages'], stages=draft.stages,
                            changes=changed, steps=[inspection.label(s) for s in after], action=action,
                            was_action=old['action'], consent=luna.disclosure() if luna else None,
                            separate_preview=bool(approval and approval.mode == 'preview'))
        self.confirm(proposal)
        return gallery.save(home, name, stamp, stages, changes, references=references, native=True,
                            allow_action=True, allow_luna=True, separate_preview=proposal['separate_preview'])
