"""The canvas: what is drawn from a tuple, and everything that hands can do with it.

Nothing is kept here but the view. Every change goes to the document as a new text, and the canvas
draws what that text says.
"""
import ast
from contextlib import contextmanager
from dataclasses import replace
import keyword
from math import ceil
import time

from PySide6.QtCore import QEasingCurve, QPointF, QRectF, Qt, QTimer, QVariantAnimation, Signal
from PySide6.QtGui import QPainter
from PySide6.QtWidgets import QFrame, QGraphicsScene, QGraphicsView, QLabel, QMenu

from ...shape.nodes import tuples
from ...shape.nodes.shelf import BLANK, BLANK_CODE, CannotDo
from ...shape.nodes.tuples import CannotDraw, End as Start, Socket
from . import look
from .arrange import STEP_X, arrange, find_gap
from .cards import AddCard, ModelCard, NameCard, PickCard, RuleCard, ValueCard, group_nodes
from .pieces import ENDED, FLAG, NAME, Card, End, Hit, State, WirePiece, show_value

GRID = 8
FRAME = 16  # Milliseconds between two pictures while something moves.
NOT_YOURS = 'This belongs to GRUVE. Copy it to your folder to change it'
TRAVEL = .5  # Seconds that a value takes to be seen moving along a wire.


class Canvas(QGraphicsView):
    entered = Signal(str)          # Open what is inside of this part.
    picked = Signal(object)        # The ids that are selected now.
    said = Signal(str, bool)       # Something to tell the person, and whether it is a problem.
    file_wanted = Signal(str)      # A text file that a setting names.
    left = Signal()
    made = Signal(object)          # A Known that is new. Its code is still to be written.
    copy_wanted = Signal()         # What is open belongs to GRUVE, and someone wants one of their own.

    def __init__(self, parent=None):
        super().__init__(parent)
        self.setScene(QGraphicsScene(self))
        self.scene().setItemIndexMethod(QGraphicsScene.NoIndex)
        self.setFrameShape(QFrame.NoFrame)
        self.setRenderHint(QPainter.Antialiasing)
        self.setViewportUpdateMode(QGraphicsView.FullViewportUpdate)
        self.setTransformationAnchor(QGraphicsView.NoAnchor)
        self.setResizeAnchor(QGraphicsView.NoAnchor)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.setVerticalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.setSceneRect(-20000, -20000, 40000, 40000)
        self.setMouseTracking(True)
        self.setAcceptDrops(True)
        self.setFocusPolicy(Qt.StrongFocus)
        self.setAccessibleName('Canvas')
        self.document, self.name, self.drawing = None, '', None
        self.pieces, self.wires = {}, []
        self.selection, self.picked_wire = set(), None
        self.states, self.carried, self.said_text, self.is_over = {}, set(), '', False
        self.level = ()    # The parts that were entered to get here.
        self.card = self.press = self.pulling = self.area = None
        self.moving = QTimer(self, interval=FRAME)
        self.moving.timeout.connect(self._move_on)
        self.glide = None
        self.is_whole = True  # Everything is in view, and stays so until someone looks closer.
        self.banner = QLabel(self, wordWrap=False)
        self.banner.setStyleSheet(f'background: #3a2a2f; color: {look.RED}; border: 1px solid #7a4a4d;'
                                  'border-radius: 8px; padding: 7px 12px')
        self.banner.hide()
        self.hint = QLabel('Right-click, or press A, to put a step between what you say and your window', self)
        self.hint.setStyleSheet(f'color: {look.MUTED}; font-size: 15px')
        self.hint.setAttribute(Qt.WA_TransparentForMouseEvents)
        self.hint.hide()

    # What is shown ------------------------------------------------------------------------------

    def open(self, document, name, level=()):
        self.close_card()
        if self.document is not document:
            if self.document:
                self.document.changed.disconnect(self.refresh)
            document.changed.connect(self.refresh)
        self.document, self.name, self.level = document, name, level
        self.selection, self.picked_wire = set(), None
        self.drawing = None
        self.refresh()
        self.fit(at_once=True)

    def refresh(self):
        """Draw what the text says now. While it cannot be read, what was drawn last stays."""
        problem = self.document.problem
        drawing = None if problem else self.document.draw(self.name)
        if drawing and drawing.problems:
            problem = f'Line {drawing.problems[0][0]}: {drawing.problems[0][1]}'
        self.banner.setText(problem)
        self.banner.setVisible(bool(problem))
        self._place_banner()
        if drawing:
            self.setAccessibleDescription(problem or f'{self.name}: {len(drawing.parts)} nodes')
            self.hint.setVisible(not drawing.parts and not self.document.is_library)
            self.drawing = drawing
            self._build()

    @property
    def can_change(self):
        return self.drawing is not None and not self.document.problem and self.document.draw(self.name) is not None

    def _find_problem(self, part):
        return next((text for row, text in self.drawing.problems if row == part.row), '')

    def _build(self):
        drawing, document = self.drawing, self.document
        self.scene().clear()
        self.pieces, self.wires, self.area = {}, [], None
        for name in drawing.inputs:
            self.pieces[name] = End(name, is_said=not self.level)
        known = document.shelf.names(document.path)
        for part in drawing.parts:
            owner = known.get(part.calls)
            face = document.shelf.true_face(owner)
            inner = None
            if face and face.is_drawn:
                try:
                    inner = document.shelf.draw(owner.path, face.name)
                except SyntaxError:
                    pass
            self.pieces[part.id] = Card(part, face, inner, self._find_problem(part))
        self.pieces[''] = End('', drawing.results, 'comes out' if self.level else 'your window')
        self._find_places()
        for piece in self.pieces.values():
            self.scene().addItem(piece)
            piece.is_picked = piece.id in self.selection
        for end, to, socket in drawing.wires():
            if end.part in self.pieces and to in self.pieces:
                wire = WirePiece(self.pieces[end.part], end, self.pieces[to], socket)
                self.wires.append(wire)
                self.scene().addItem(wire)
        self._route()
        self._show_states()
        if not self.selection <= set(self.pieces):
            self.pick(self.selection)  # Whoever shows what is selected has to know that it is gone.

    def _route(self):
        """Wires go around the cards that are not theirs, above their names or below what came out of them."""
        frames = {id: (piece.x() - 4, piece.y() - (NAME if getattr(piece, 'part', None) and piece.part.is_named else 4),
                       piece.x() + piece.width + 4, piece.y() + piece.height + FLAG)
                  for id, piece in self.pieces.items() if not isinstance(piece, End)}
        ways = {}
        for wire in self.wires:
            others = [frame for id, frame in frames.items() if id not in (wire.start.id, wire.to.id)]
            wire.follow(others)
            # Two that would go the same way stand a little apart.
            height = round(wire.path.boundingRect().top()), round(wire.path.boundingRect().bottom())
            ways[height] = ways.get(height, 0) + 1
            if ways[height] > 1 and others:
                apart = (ways[height] - 1) * 7
                wire.follow(
                    [(left - apart, top - apart, right + apart, bottom + apart) for left, top, right, bottom in others]
                )

    def _find_places(self):
        """Known places first. What has none is arranged, or put next to what it is wired to."""
        kept = {id: place for id, place in self.document.places(self.name).items() if id in self.pieces}
        wires = [(end.part, to) for end, to, _ in self.drawing.wires()]
        sizes = {id: piece.room() for id, piece in self.pieces.items()}
        if len(kept) < 2:
            places = self._arrange(sizes, wires)
        else:
            places = dict(kept)
            for id, piece in self.pieces.items():
                if id not in places:
                    before = [places[end] for end, to in wires if to == id and end in places]
                    after = [places[to] for end, to in wires if end == id and to in places]
                    x, y = (max(x for x, _ in before) + 300, sum(y for _, y in before) / len(before)) if before else (
                        (min(x for x, _ in after) - 300, after[0][1]) if after else (
                            max((x for x, _ in places.values()), default=0), max(y for _, y in places.values()) + 150))
                    others = [(*places[other], *self.pieces[other].room()) for other in places]
                    places[id] = find_gap((x, y), piece.room(), others)
        for id, (x, y) in places.items():
            self.pieces[id].setPos(x, y)

    def _arrange(self, sizes, wires):
        """A way out that is not used stands below the last column, out of the way."""
        used = {id: size for id, size in sizes.items() if id or self.drawing.results}
        places = {id: (x, y + NAME) for id, (x, y) in arrange(used, wires).items()}
        if '' not in used:
            x = max((x for x, _ in places.values()), default=0)
            places[''] = (
                x,
                max((y + sizes[id][1] for id, (left, y) in places.items() if left + sizes[id][0] > x), default=0) + 24,
            )
        return places

    def find_all_places(self):
        return {id: (piece.x(), piece.y()) for id, piece in self.pieces.items()}

    # Changing -----------------------------------------------------------------------------------

    def check(self):
        """Raise if nothing can be changed here now, with the reason."""
        if self.document.is_library:
            raise CannotDraw(NOT_YOURS)
        if not self.can_change:
            raise CannotDraw('Correct the code first. The canvas cannot read it')

    @contextmanager
    def changing(self):
        """What cannot be done is said, and then nothing has happened."""
        try:
            yield
        except (CannotDraw, CannotDo) as problem:
            self.said.emit(str(problem), True)
        finally:
            self.document.keep_draft()  # What was only tried out does not count any more.

    def apply(self, drawing, source=None, places=None):
        """Write a changed drawing. Returns new names by old ones."""
        return self.document.change(self.name, drawing, source, {**self.find_all_places(), **(places or {})})

    def connect_wire(self, start, to, socket):
        with self.changing():
            self.check()
            part = self.drawing.part(to) if to else None
            face = self.pieces[to].face if part else None
            drawing = self.drawing
            if to == '' and drawing.results and drawing.results[0].name:
                drawing = self._part_results((*(end for socket in drawing.results for end in socket.ends), start))
            else:
                drawing = tuples.connect(drawing, start, to, socket if to else '', face)
            names = self.apply(drawing)
            meeting = next((item for item in self.find_sockets(to) if item.name == socket), None)
            if meeting and len(meeting.ends) > 1 and not (face and face.many == socket):
                self.open_rule(to, socket, start._replace(part=names.get(start.part, start.part)))

    def find_sockets(self, id):
        """The inputs of a part, or what the end of the graph gets."""
        return self.drawing.part(id).sockets if id else self.drawing.results

    def _part_results(self, ends):
        """Let each thing that comes out have a name, so that another graph can tell them apart."""
        results = {}
        for end in dict.fromkeys(ends):
            results[tuples.find_free_name(end.pin or end.part, results)] = end
        return replace(self.drawing, results=tuple(Socket(name, (end,)) for name, end in results.items()))

    def set_sockets(self, to, socket, ends):
        """Let only these lead here."""
        with self.changing():
            self.check()
            self.apply(tuples.put_socket(self.drawing, to, Socket(socket, tuple(ends))))

    def disconnect_wire(self, wire):
        with self.changing():
            self.check()
            self.apply(tuples.disconnect(self.drawing, wire.end, wire.to.id, wire.socket))

    def _lead_on(self, drawing, id, pin, after, before):
        """Wire a new part to what comes after it. With both ends given, it goes into the wire between them."""
        to, socket = before
        if after:
            return tuples.swap_end(drawing, after, Start(id, pin), to, socket)
        return tuples.connect(drawing, Start(id, pin), to, socket, self.pieces[to].face if to else None)

    def _finish_adding(self, id):
        self.pick({id})
        if self.is_whole:
            self.fit()
        else:
            self.show_piece(self.pieces[id])

    def add(self, known, place, after=None, before=None):
        """Put a node on the canvas. `after` is a wire's start, `before` an input as (part, socket)."""
        with self.changing():
            self.check()
            if known.path == self.document.path and known.face.name == self.name:
                raise CannotDraw('A node cannot stand inside of itself')
            source, name = self.document.shelf.need(self.document.text, self.document.path, known)
            face = replace(known.face, name=name)
            true = self.document.shelf.true_face(known)
            if not true.outputs and self._find_wire(after, before):
                place = self._find_side(after.part, Card(tuples.Part('', name), true).room())
            first = after
            drawing, after = tuples.free_name(self.drawing, name, after)
            drawing, id = tuples.add_part(drawing, replace(face, outputs=true.outputs), after)
            if before and true.outputs:
                self._make_room(first, before, drawing.part(id), true)
                drawing = self._lead_on(drawing, id, true.outputs[0], after, before)
            shelf = self.document.shelf
            # The new import has to count while the text is written.
            shelf.drafts[self.document.path] = source
            names = self.apply(drawing, source, {id: place})
            self._finish_adding(names.get(id, id))

    def make_node(self, name, is_code, place, after=None, before=None):
        """A new function above this one, and a call of it on the canvas."""
        with self.changing():
            self.check()
            name = name.lower()
            if not name.isidentifier() or keyword.iskeyword(name):
                raise CannotDraw(f'`{name}` cannot be a name in Python')
            if name in self.document.shelf.names(self.document.path):
                raise CannotDraw(f'There is already a node called {name}')
            text = (BLANK_CODE if is_code else BLANK).format(name=name, doc='What this does with your words.')
            text = text.partition('\n\n\n')[2].rstrip('\n')
            function = tuples.find_functions(ast.parse(self.document.text))[self.name]
            row = min([function.lineno, *(item.lineno for item in function.decorator_list)]) - 1
            rows = self.document.text.split('\n')
            source = '\n'.join([*rows[:row], *text.split('\n'), '', '', *rows[row:]])
            self.document.shelf.drafts[self.document.path] = source
            known = self.document.shelf.names(self.document.path)[name]
            first = after
            drawing, after = tuples.free_name(self.drawing, name, after)
            drawing, id = tuples.add_part(drawing, known.face, after)
            if before:
                self._make_room(first, before, drawing.part(id), known.face)
                drawing = self._lead_on(drawing, id, '', after, before)
            names = self.apply(drawing, source, {id: place})
            self._finish_adding(names.get(id, id))
            self.made.emit(self.document.shelf.names(self.document.path)[name])

    def remove(self):
        with self.changing():
            self.check()
            if self.picked_wire:
                self.disconnect_wire(self.picked_wire)
            elif parts := [id for id in self.selection if self.drawing.part(id)]:
                self.apply(tuples.remove_parts(self.drawing, parts))
                self.pick(set())

    def duplicate(self):
        with self.changing():
            self.check()
            drawing, places, made = self.drawing, {}, set()
            for id in [part.id for part in self.drawing.parts if part.id in self.selection]:
                part, piece = self.drawing.part(id), self.pieces[id]
                name = tuples.find_free_name(part.id, tuples.find_taken(drawing)) if part.is_named else (
                    tuples.find_free_name(part.calls, tuples.find_taken(drawing)))
                copy = replace(part, id=name, text='', inside='', note='')
                drawing = replace(drawing, parts=(*drawing.parts, copy))
                places[name] = piece.x() + 32, piece.y() + piece.height + 72
                made.add(name)
            if made:
                names = self.apply(drawing, places=places)
                self.pick({names.get(id, id) for id in made})

    def group(self, name):
        with self.changing():
            self.check()
            ids = [part.id for part in self.drawing.parts if part.id in self.selection]
            places = self.find_all_places()
            source = tuples.group_parts(self.document.text, self.drawing, ids, name, self.document.find_face)
            middle = [sum(places[id][axis] for id in ids) / len(ids) for axis in (0, 1)]
            inner = {id: places[id] for id in ids}
            self.document.shelf.drafts[self.document.path] = source
            after = self.document.draw(self.name)
            made = next(part.id for part in after.parts if part.calls == name)
            kept = {id: place for id, place in places.items() if id not in ids} | {made: tuple(middle)}
            everywhere = {**self.document.versions[self.document.now].places, self.name: kept, name: inner}
            self.document.replace(source, everywhere)
            self.pick({made})
            self.said.emit(f'{len(ids)} nodes are now one: {name}. Enter opens it', False)

    def rename(self, id, name):
        with self.changing():
            self.check()
            places = {(name if key == id else key): place for key, place in self.find_all_places().items()}
            drawing = tuples.rename_part(self.drawing, id, name)
            self.document.change(self.name, drawing, None, places)
            self.pick({name})

    def set_value(self, id, name, text):
        with self.changing():
            self.check()
            self.apply(tuples.set_value(self.drawing, id, name, text))

    def set_rule(self, to, socket, rule):
        with self.changing():
            self.check()
            self.apply(tuples.set_rule(self.drawing, to, socket, rule))

    def set_apart(self, ends):
        with self.changing():
            self.check()
            self.apply(self._part_results(ends))

    def tidy_up(self):
        """Arrange everything again, as one step that can be undone."""
        wires = [(end.part, to) for end, to, _ in self.drawing.wires()]
        self.document.place(self.name, self._arrange({id: piece.room() for id, piece in self.pieces.items()}, wires))
        self.fit()

    # Cards --------------------------------------------------------------------------------------

    def close_card(self):
        if self.card:
            card, self.card = self.card, None
            card.hide()
            card.deleteLater()

    def _show_card(self, card, point, id=None):
        self.close_card()
        self.card = card

        def forget():
            if self.card is card:
                self.card = None
                if not card.is_left:
                    self.setFocus()

        card.closed.connect(forget)
        piece = self.pieces.get(id)
        card.open_at(
            point, self.mapFromScene(QRectF(piece.pos(), piece.rect().size())).boundingRect() if piece else None
        )

    def open_adding(self, place=None, after=None, before=None):
        """The list of all nodes, at a place on the canvas."""
        if self.document.is_library:
            return self.said.emit(NOT_YOURS, True)
        spot = self.find_spot(place, after, before)
        place, after, before = spot
        goal = 'your window' if before == ('', '') and not self.level else before and (before[0] or 'the end')
        note = f'Between {after} and {goal}' if after and before else f'After {after}' if after else (
            f'Before {goal}' if before else '')
        card = AddCard(self, self.find_nodes(), note)
        card.chosen.connect(lambda known: self.add(known, *spot))
        card.wanted.connect(lambda name, is_code: self.make_node(name, is_code, *spot))
        self._show_card(
            card, self.mapFromScene(QPointF(*place)), after.part if after else before[0] if before else None
        )

    def find_nodes(self):
        """What can stand here: everything but this graph itself."""
        return [known for known in self.document.shelf.all_nodes()
                if not (known.path == self.document.path and known.face.name == self.name)]

    def _find_last_wire(self):
        """The one wire that leads to the end, if there is only one."""
        last = [wire for wire in self.wires if not wire.to.id]
        return last[0] if len(last) == 1 else None

    def find_spot(self, place=None, after=None, before=None):
        """Where a new node goes, as (place, after, before). It always gets into the flow if there is a way:

        into the wire that is given or selected, after the selected node, or else right before the end.
        """
        ids = [id for id in self.selection if id in self.pieces]
        last = self._find_last_wire()
        if not after and not before:
            if self.picked_wire:
                after, before = self.picked_wire.end, (self.picked_wire.to.id, self.picked_wire.socket)
            elif len(ids) == 1:
                piece = self.pieces[ids[0]]
                outputs = getattr(piece, 'outputs', ('',)) if piece.id else ()
                if outputs:
                    used = {wire.end.pin for wire in self.wires if wire.end.part == piece.id}
                    after = Start(piece.id, next((pin for pin in outputs if pin not in used), outputs[0]))
                    place = place or QPointF(piece.x() + piece.width + 92, piece.y())
                # What only branches off, such as a line for a file, does not count as where the words go.
                onward = [wire for wire in self.wires if wire.end == after and (
                    not wire.to.id or getattr(wire.to, 'outputs', ('',)))]
                if last and (not piece.id or onward == [last]):
                    after, before = last.end, ('', last.socket)
            elif last:
                after, before = last.end, ('', last.socket)
        if wire := self._find_wire(after, before):  # There it belongs, wherever the pointer is.
            place = QPointF(wire.start.x() + wire.start.width + STEP_X, (wire.start.y() + wire.to.y()) / 2)
        else:
            place = place or self.mapToScene(self.viewport().rect().center()) - QPointF(110, 40)
            others = [(piece.x(), piece.y(), *piece.room()) for piece in self.pieces.values()]
            place = QPointF(*find_gap((place.x(), place.y()), (220, 150), others))
        return (round(place.x() / GRID) * GRID, round(place.y() / GRID) * GRID), after, before

    def _find_wire(self, after, before):
        return next((wire for wire in self.wires if after and before and wire.key == (after, *before)), None)

    def _find_side(self, id, room):
        """A place next to a node, below what it already leads to. Nothing goes on from there."""
        piece = self.pieces[id]
        others = [(other.x(), other.y(), *other.room()) for other in self.pieces.values()]
        x, y = find_gap((piece.x() + piece.width + STEP_X, piece.y()), room, others)
        return round(x / GRID) * GRID, ceil(y / GRID) * GRID

    def _make_room(self, after, before, part, face):
        """What stands after a wire moves on, if there is too little room in it for this part."""
        if wire := self._find_wire(after, before):
            missing = wire.start.x() + wire.start.width + Card(part, face).width + 2 * STEP_X - wire.to.x()
            edge = wire.to.x()
            for piece in self.pieces.values():
                if missing > 0 and piece.x() >= edge:
                    piece.moveBy(ceil(missing / GRID) * GRID, 0)

    def open_rule(self, id, name, new=None):
        """`new` is a wire that has just come here. The person may have wanted it instead of the others."""
        piece = self.pieces.get(id)
        socket = next((item for item in self.find_sockets(id) if item.name == name), None) if piece else None
        if not socket or self.document.is_library:
            return
        target = piece.part.calls if id else 'the end' if self.level else 'your window'
        card = RuleCard(self, self.document.shelf, socket.rule, socket.ends, target, new, can_part=not id)
        card.chosen.connect(lambda rule: self.set_rule(id, name, rule))
        card.only_wanted.connect(lambda: self.set_sockets(id, name, [new]))
        card.apart_wanted.connect(lambda: self.set_apart(socket.ends))

        def move(place, to):
            ends = list(socket.ends)
            ends.insert(to, ends.pop(place))
            with self.changing():
                self.check()
                self.apply(tuples.reorder_ends(self.drawing, id, name, tuple(ends)))
            self.open_rule(id, name)

        card.moved.connect(move)
        self._show_card(card, self.mapFromScene(piece.pos() + QPointF(piece.width + 14, 0)), id)

    def open_value(self, id, name):
        piece = self.pieces[id]
        socket = piece.part.socket(name)
        setting = next((item for item in piece.face.settings if item.name == name), None) if piece.face else None
        default = setting.value if setting else ''
        text = socket.value if socket else default
        point = self.mapFromScene(piece.pos() + QPointF(piece.width + 14, 0))
        if self.document.is_library:
            return self.said.emit(NOT_YOURS, True)
        if setting and (setting.kind == 'Model' or text.startswith('Model(')):
            card = ModelCard(self, text)
        else:
            files = []
            if setting and 'Text' in setting.kind:
                shelf = self.document.shelf
                files = [str(file.relative_to(shelf.home)) for file in shelf.files() if file.suffix in ('.md', '.txt')]
                files.append('gruve/examples/cleanup.md')
            card = ValueCard(self, name, text, default, setting.kind if setting else 'str', files,
                             '' if setting else 'Instead of a wire')
        card.chosen.connect(lambda text: self.set_value(id, name, text))
        self._show_card(card, point, id)

    def open_renaming(self, id=None):
        id = id or next(iter(self.selection), None)
        part = self.drawing.part(id) if id else None
        if not part or not part.is_named:
            return
        piece = self.pieces[id]
        card = NameCard(self, 'Name this wire', id, 'The name of what comes out here, everywhere it is used.')
        card.chosen.connect(lambda name: self.rename(id, name))
        self._show_card(card, self.mapFromScene(piece.pos() + QPointF(0, -NAME)))

    def open_wiring(self, id, pin=None):
        """Lead a wire from a node to one that is there already, with keys alone."""
        piece = self.pieces[id]
        outputs = getattr(piece, 'outputs', ('',)) if id else ()
        if not outputs or self.document.is_library:
            return
        if pin is None and len(outputs) > 1:
            card = PickCard(self, 'Which of these?', [(name, 'node', '', name) for name in outputs])
            card.chosen.connect(lambda name: self.open_wiring(id, name))
            return self._show_card(card, self.mapFromScene(piece.pos() + QPointF(piece.width + 14, 0)), id)
        start = Start(id, outputs[0] if pin is None else pin)
        items, sources = [], tuples.find_sources(self.drawing, id)
        for part in self.drawing.parts:
            other = self.pieces[part.id]
            names = dict.fromkeys(row.name for row in other.rows if row.kind in ('input', 'more'))
            taken = {socket.name for socket in part.sockets if start in socket.ends}
            if part.id not in sources:
                title = f'{part.calls} ({part.id})' if part.is_named else part.calls
                items += [(title, 'node', name, (part.id, name)) for name in names if name not in taken]
        items.append(('The end' if self.level else 'Your window', 'act', '', ('', '')))
        card = PickCard(self, f'Lead {start} to…', items)
        card.chosen.connect(lambda target: self.connect_wire(start, *target))
        return self._show_card(card, self.mapFromScene(piece.pos() + QPointF(piece.width + 14, 0)), id)

    def open_values(self, id):
        """Choose a value of a node with keys. If there is only one, it opens at once."""
        piece = self.pieces[id]
        rows = [row for row in getattr(piece, 'rows', ()) if row.kind == 'value' or row.kind == 'input' and not row.end]
        if not id or isinstance(piece, End) or not rows:
            return
        if len(rows) == 1:
            return self.open_value(id, rows[0].name)
        card = PickCard(self, f'Change what of {piece.part.calls}?', [
            (row.name, 'text', look.shorten(show_value(row.text), look.sans(12), 170), row.name) for row in rows])
        card.chosen.connect(lambda name: self.open_value(id, name))
        self._show_card(card, self.mapFromScene(piece.pos() + QPointF(piece.width + 14, 0)), id)

    def open_grouping(self):
        ids = [id for id in self.selection if self.drawing.part(id)]
        if not ids:
            return self.said.emit('Select the nodes to put together first. Shift and drag selects an area', True)
        rect = self.pieces[ids[0]].sceneBoundingRect()
        for id in ids:
            rect |= self.pieces[id].sceneBoundingRect()
        card = NameCard(self, f'Make one node of {"this one" if len(ids) == 1 else f"these {len(ids)}"}', '',
                        'They become a function of their own, which you can use anywhere.', 'Make')
        card.chosen.connect(self.group)
        self._show_card(card, self.mapFromScene(rect.topLeft()))

    # Selecting ----------------------------------------------------------------------------------

    def pick(self, ids, wire=None):
        self.selection, self.picked_wire = {id for id in ids if id in self.pieces}, wire
        for piece in self.pieces.values():
            piece.is_picked = piece.id in self.selection
            piece.update()
        for item in self.wires:
            item.is_picked = item is wire
            item.update()
        self.picked.emit(self.selection)

    def step(self, dx, dy):
        """Go to the nearest piece in a direction. To the sides, along a wire if there is one."""
        here = next((self.pieces[id] for id in self.selection if id in self.pieces), None)
        if not here:
            return self.pick({next(iter(self.pieces), '')})
        middle = here.pos() + QPointF(here.width / 2, here.height / 2)

        def far(piece):
            away = piece.pos() + QPointF(piece.width / 2, piece.height / 2) - middle
            ahead, aside = (away.x() * dx, abs(away.y())) if dx else (away.y() * dy, abs(away.x()))
            return ahead + 2.2 * aside if ahead > 8 else None

        wired = {wire.to.id if dx > 0 else wire.start.id for wire in self.wires
                 if dx and (wire.start if dx > 0 else wire.to) is here}
        near = [(piece.id not in wired, distance, piece.id) for piece in self.pieces.values()
                if piece is not here and (distance := far(piece)) is not None]
        if near:
            self.pick({min(near)[2]})
            self.show_piece(self.pieces[min(near)[2]])

    # The view -----------------------------------------------------------------------------------

    @property
    def zoom(self):
        return self.transform().m11()

    def _look_at(self, center, zoom):
        """Put a point of the canvas in the middle, at this size."""
        self.resetTransform()
        self.scale(zoom, zoom)
        self.centerOn(center)

    def _glide_to(self, center, zoom, milliseconds=220, done=None):
        start, before = self.mapToScene(self.viewport().rect().center()), self.zoom
        if self.glide:
            self.glide.stop()
        self.glide = QVariantAnimation(self, startValue=0.0, endValue=1.0, duration=milliseconds)
        self.glide.leads_on = bool(done)
        self.glide.setEasingCurve(QEasingCurve.InOutCubic)
        self.glide.valueChanged.connect(
            lambda part: self._look_at(start + (center - start) * part, before * (zoom / before) ** part))
        if done:
            self.glide.finished.connect(done)
        self.glide.start()

    def fit(self, at_once=False):
        if not self.pieces:
            return
        rect = QRectF()
        for piece in self.pieces.values():
            rect |= QRectF(piece.pos(), piece.rect().size()).adjusted(-20, -NAME - 26, 20, 62)
        room = self.viewport().rect()
        zoom = min(1.15, (room.width() - 50) / rect.width(), (room.height() - 50) / rect.height())
        zoom = max(.25, zoom)
        self.is_whole = True
        if at_once:
            if self.glide:
                self.glide.stop()
            self._look_at(rect.center(), zoom)
        else:
            self._glide_to(rect.center(), zoom)

    def show_piece(self, piece):
        rect = self.mapFromScene(piece.sceneBoundingRect()).boundingRect()
        if not self.viewport().rect().adjusted(20, 20, -20, -20).contains(rect):
            self._glide_to(piece.sceneBoundingRect().center(), max(.6, self.zoom))

    def dive(self, id, done):
        """Fly into a node, and then show what is inside of it."""
        piece = self.pieces[id]
        rect = QRectF(piece.pos(), piece.rect().size())
        room = self.viewport().rect()
        self._glide_to(rect.center(), min(room.width() / rect.width(), room.height() / rect.height()) * .9, 200, done)

    def zoom_by(self, factor, at=None):
        self.is_whole = False
        at = at or self.viewport().rect().center()
        before = self.mapToScene(at)
        zoom = min(2.5, max(.2, self.zoom * factor))
        self.resetTransform()
        self.scale(zoom, zoom)
        away = self.mapFromScene(before) - at
        self.horizontalScrollBar().setValue(self.horizontalScrollBar().value() + away.x())
        self.verticalScrollBar().setValue(self.verticalScrollBar().value() + away.y())

    def _place_banner(self):
        self.banner.adjustSize()
        self.banner.move(max(12, (self.width() - self.banner.width()) // 2), 12)
        self.hint.adjustSize()
        self.hint.move((self.width() - self.hint.width()) // 2, self.height() * 3 // 4)

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self._place_banner()
        if self.is_whole:
            self.fit(at_once=True)

    def drawBackground(self, painter, rect):
        painter.fillRect(rect, look.color(look.BACK))
        step = 32 if self.zoom > .45 else 128
        painter.setPen(look.pen(look.GRID, 2 / self.zoom if self.zoom > 1 else 2))
        left, top = int(rect.left()) // step * step, int(rect.top()) // step * step
        painter.drawPoints([QPointF(x, y) for x in range(left, int(rect.right()) + step, step)
                            for y in range(top, int(rect.bottom()) + step, step)])

    def drawForeground(self, painter, rect):
        if self.pulling:
            start, point, is_forward = self.pulling
            path = look.bend(start, point) if is_forward else look.bend(point, start)
            painter.setBrush(Qt.NoBrush)
            painter.setPen(look.pen(look.MINT, 2.4))
            painter.drawPath(path)
            look.draw_ring(painter, point, look.MINT, filled=True)
        if self.area:
            painter.setPen(look.pen(look.SKY, 1 / self.zoom))
            painter.setBrush(look.color(look.SKY, .08))
            painter.drawRect(self.area)

    # Hands --------------------------------------------------------------------------------------

    def find(self, point):
        """The piece and what of it is at a point of the canvas, or the wire, or nothing."""
        for piece in reversed(list(self.pieces.values())):
            if piece.shape().contains(point - piece.pos()):
                return piece, piece.find(point - piece.pos())
        for wire in self.wires:
            if wire.shape().contains(point):
                return wire, Hit('wire')
        return None, None

    def _find_input(self, point, but=''):
        """Where a wire would go in if it were let go here."""
        for piece in self.pieces.values():
            if piece.id == but or not piece.shape().contains(point - piece.pos()):
                continue
            if isinstance(piece, End):
                return (piece, '') if piece.is_way_out else None
            names = [row for row in piece.rows if row.kind in ('input', 'more', 'value')]
            if not names:
                return None
            y = point.y() - piece.y()
            near = min(names, key=lambda row: abs(row.y + 12 - y))
            loose = next((row for row in names if row.kind == 'input' and row.end is None), None)
            return piece, near.name if y > 40 or not loose else loose.name
        return None

    def _find_output(self, point, but=''):
        for piece in self.pieces.values():
            if piece.id != but and piece.shape().contains(point - piece.pos()):
                if isinstance(piece, End):
                    return None if piece.is_way_out else Start(piece.id)
                if not piece.outputs:
                    return None
                y = point.y() - piece.y()
                return Start(piece.id, min(piece.outputs, key=lambda pin: abs(piece.output_point(pin).y() - y)))
        return None

    def mousePressEvent(self, event):
        self.close_card()
        self.setFocus()
        if self.glide and not self.glide.leads_on:
            self.glide.stop()  # Nothing may move away from under the pointer now.
        point = self.mapToScene(event.position().toPoint())
        item, hit = self.find(point)
        self.press = {'at': event.position(), 'point': point, 'item': item, 'hit': hit, 'is_drag': False, 'kind': 'pan',
                      'button': event.button()}
        if event.button() == Qt.MiddleButton or event.button() == Qt.RightButton:
            return
        if not item:
            if event.modifiers() & Qt.ShiftModifier:
                self.press['kind'] = 'area'
            elif not event.modifiers() & Qt.ControlModifier:
                self.pick(set())
        elif isinstance(item, WirePiece):
            self.press['kind'] = 'wire'
            self.pick(set(), item)
        elif hit.kind == 'output':
            self.press |= {'kind': 'pull', 'start': Start(item.id, hit.name)}
        elif hit.kind == 'input' and hit.end is not None:
            self.press |= {'kind': 'pull', 'start': hit.end, 'from': (hit.end, item.id, hit.name)}
        elif hit.kind == 'input':
            self.press |= {'kind': 'pull back', 'to': (item.id, hit.name)}
        else:
            self.press['kind'] = 'move'
            if event.modifiers() & (Qt.ShiftModifier | Qt.ControlModifier):
                self.pick(self.selection ^ {item.id})
            elif item.id not in self.selection:
                self.pick({item.id})
            self.press['places'] = {id: self.pieces[id].pos() for id in self.selection}

    def mouseMoveEvent(self, event):
        super().mouseMoveEvent(event)
        if not self.press:
            _, hit = self.find(self.mapToScene(event.position().toPoint()))
            kind = hit.kind if hit else ''
            self.viewport().setCursor(Qt.CrossCursor if kind in ('output', 'input') else Qt.PointingHandCursor
                                      if kind in ('rule', 'value', 'name', 'inside', 'wire') else Qt.ArrowCursor)
            return
        press, away = self.press, event.position() - self.press['at']
        if not press['is_drag'] and away.manhattanLength() < 5:
            return
        point = self.mapToScene(event.position().toPoint())
        press['is_drag'] = True
        if press['kind'] in ('pan', 'wire'):
            self.viewport().setCursor(Qt.ClosedHandCursor)
            self.is_whole = False
            self.horizontalScrollBar().setValue(round(self.horizontalScrollBar().value() - away.x()))
            self.verticalScrollBar().setValue(round(self.verticalScrollBar().value() - away.y()))
            press['at'] = event.position()
        elif press['kind'] == 'area':
            self.area = QRectF(press['point'], point).normalized()
            self.pick(
                {
                    piece.id
                    for piece in self.pieces.values()
                    if self.area.intersects(QRectF(piece.pos(), piece.rect().size()))
                }
            )
        elif press['kind'] == 'move':
            for id, place in press['places'].items():
                if id in self.pieces:
                    moved = place + point - press['point']
                    self.pieces[id].setPos(round(moved.x() / GRID) * GRID, round(moved.y() / GRID) * GRID)
            self._route()
        elif press['kind'] == 'pull':
            start = press['start']
            piece = self.pieces.get(start.part)
            target = self._find_input(point, start.part)
            self._mark_near(target[0] if target else None)
            end = target[0].pos() + target[0].input_point(target[1]) if target else point
            if piece:
                self.pulling = piece.pos() + piece.output_point(start.pin), end, True
            if 'from' in press:
                for wire in self.wires:
                    if wire.key == press['from']:
                        wire.setVisible(False)
        elif press['kind'] == 'pull back':
            to, socket = press['to']
            source = self._find_output(point, to)
            self._mark_near(self.pieces[source.part] if source else None)
            piece = self.pieces[to]
            start = (
                self.pieces[source.part].pos() + self.pieces[source.part].output_point(source.pin) if source else point
            )
            self.pulling = piece.pos() + piece.input_point(socket), start, False
        self.viewport().update()

    def _mark_near(self, near):
        for piece in self.pieces.values():
            if piece.is_near != (piece is near):
                piece.is_near = piece is near
                piece.update()

    def mouseReleaseEvent(self, event):
        press, self.press, self.pulling, self.area = self.press, None, None, None
        self.viewport().setCursor(Qt.ArrowCursor)
        self._mark_near(None)
        self.viewport().update()
        if not press:
            return
        point = self.mapToScene(event.position().toPoint())
        if not press['is_drag']:
            return self._click(press, event)
        if press['kind'] == 'move':
            self.document.place(self.name, self.find_all_places()) if not self.document.is_library else None
        elif press['kind'] == 'pull':
            target = self._find_input(point, press['start'].part)
            before = press.get('from')
            if before and target and (target[0].id, target[1]) == before[1:]:
                return self.refresh()
            if before:
                with self.changing():
                    self.check()
                    drawing = tuples.disconnect(self.drawing, *before)
                    if target:
                        drawing = tuples.connect(
                            drawing, before[0], target[0].id, target[1], getattr(target[0], 'face', None)
                        )
                    self.apply(drawing)
                self.refresh()
            elif target:
                self.connect_wire(press['start'], target[0].id, target[1])
            else:
                self.open_adding(point - QPointF(0, 20), press['start'])
        elif press['kind'] == 'pull back':
            source = self._find_output(point, press['to'][0])
            if source:
                self.connect_wire(source, *press['to'])
            else:
                self.open_adding(point - QPointF(210, 20), None, press['to'])

    def _click(self, press, event):
        item, hit = press['item'], press['hit']
        if press['button'] == Qt.RightButton:
            return self.contextMenuRequested(event.position().toPoint(), item, hit)
        if isinstance(item, WirePiece):
            socket = next((socket for socket in self.find_sockets(item.to.id) if socket.name == item.socket), None)
            if socket and len(socket.ends) > 1 and not getattr(item.to, 'is_rule', False):
                self.open_rule(item.to.id, item.socket)
        elif hit and hit.kind == 'rule':
            self.open_rule(item.id, hit.name)
        elif hit and hit.kind == 'value' and isinstance(item, Card):
            self.open_value(item.id, hit.name)
        elif hit and hit.kind == 'input' and hit.end is not None and item.id:
            self.pick(set(), next((wire for wire in self.wires if wire.key == (hit.end, item.id, hit.name)), None))

    def contextMenuRequested(self, point, item, hit):
        """The right button: everything that can be done with what is there, with the keys for it."""
        menu, place = QMenu(self), self.mapToScene(point)
        menu.setToolTipsVisible(True)
        if self.document.is_library:
            menu.addAction('Copy to my folder, to change it', self.copy_wanted.emit)
            if isinstance(item, Card):
                menu.addAction('Open\tEnter', lambda: self.entered.emit(item.id))
        elif isinstance(item, Card):
            if item.id not in self.selection:
                self.pick({item.id})
            self._fill_card_menu(menu, item)
        elif isinstance(item, WirePiece):
            self.pick(set(), item)
            self._fill_adding(menu.addMenu('Put a node into it'), (None, item.end, (item.to.id, item.socket)))
            socket = next(socket for socket in self.find_sockets(item.to.id) if socket.name == item.socket)
            if len(socket.ends) > 1:
                menu.addAction('Only this wire', lambda: self.set_sockets(item.to.id, item.socket, [item.end]))
                menu.addAction('What happens where they meet…\tM', lambda: self.open_rule(item.to.id, item.socket))
            menu.addSeparator()
            menu.addAction('Remove\tDel', self.remove)
        elif isinstance(item, End):
            self.pick({item.id})
            self._fill_adding(menu.addMenu('Add before it' if item.is_way_out else 'Add after it'))
            if not item.is_way_out:
                menu.addAction('Lead a wire to…\tW', lambda: self.open_wiring(item.id))
        else:
            self.pick(set())
            self._fill_adding(menu, (place,))
            menu.addSeparator()
            menu.addAction('Arrange\tT', self.tidy_up)
            menu.addAction('Show all\tF', self.fit)
        menu.popup(self.viewport().mapToGlobal(point))

    def _fill_card_menu(self, menu, card):
        is_graph = card.inner is not None
        menu.addAction('Open\tEnter' if is_graph else 'Go to its code\tEnter', lambda: self.entered.emit(card.id))
        self._fill_adding(menu.addMenu('Add after it'))
        if card.outputs:
            menu.addAction('Lead a wire to…\tW', lambda: self.open_wiring(card.id))
        menu.addSeparator()
        values = [row for row in card.rows if row.kind == 'value']
        for row in values:
            text = look.shorten(show_value(row.text), look.sans(14), 220).replace('&', '&&')
            menu.addAction(f'{row.name}: {text}', lambda name=row.name: self.open_value(card.id, name))
        for *_, socket in card.brackets:
            rules = menu.addMenu(f'Where wires meet: {socket.rule or "queue"}')
            for rule in tuples.RULES:
                rules.addAction(rule, lambda rule=rule, name=socket.name: self.set_rule(card.id, name, rule))
        if values or card.brackets:
            menu.addSeparator()
        if card.outputs and card.part.is_named:
            menu.addAction('Name what comes out…\tF2', lambda: self.open_renaming(card.id))
        menu.addAction('Duplicate\tCtrl+D', self.duplicate)
        menu.addAction('Make one node of these…\tCtrl+G', self.open_grouping)
        menu.addSeparator()
        menu.addAction('Remove\tDel', self.remove)

    def _fill_adding(self, menu, spot=()):
        """All that can be added, by what it is for. `spot` is what `find_spot` takes."""
        def ask(is_code):
            title, note = ('New Python node', 'A function of yours. You write what it does.') if is_code else (
                'New graph as a node', 'It stands here as one node, and opens to draw what is inside.')
            place = self.find_spot(*spot)
            card = NameCard(self, title, '', note, 'Make')
            card.chosen.connect(lambda name: self.make_node(name, is_code, *place))
            self._show_card(card, self.mapFromScene(QPointF(*place[0])))

        menu.addAction('Search all nodes…\tA', lambda: self.open_adding(*spot))
        menu.addAction('New Python node…', lambda: ask(True))
        menu.addAction('New graph as a node…', lambda: ask(False))
        menu.addSeparator()
        for title, nodes in group_nodes(self.find_nodes()):
            group = menu.addMenu(title)
            group.setToolTipsVisible(True)
            for known in nodes:
                action = group.addAction(known.face.name, lambda known=known: self.add(known, *self.find_spot(*spot)))
                action.setToolTip(known.face.headline)

    def mouseDoubleClickEvent(self, event):
        point = self.mapToScene(event.position().toPoint())
        item, hit = self.find(point)
        self.press = None
        if isinstance(item, Card):
            if hit.kind == 'name':
                self.open_renaming(item.id)
            elif hit.kind == 'value' and (path := self._find_text_file(item, hit.name)):
                self.close_card()
                self.file_wanted.emit(path)
            elif hit.kind in ('body', 'inside'):
                self.entered.emit(item.id)
        elif not item:
            self.open_adding(point)

    def _find_text_file(self, piece, name):
        text = next((row.text for row in piece.rows if row.name == name), '')
        try:
            call = ast.parse(text, mode='eval').body
        except SyntaxError:
            return ''
        is_file = isinstance(call, ast.Call) and getattr(call.func, 'id', '') == 'Text' and call.args
        return call.args[0].value if is_file and isinstance(call.args[0], ast.Constant) else ''

    def wheelEvent(self, event):
        if event.modifiers() & Qt.ShiftModifier:
            bar = self.horizontalScrollBar()
            bar.setValue(bar.value() - event.angleDelta().y() - event.angleDelta().x())
        else:
            self.zoom_by(1.0015 ** event.angleDelta().y(), event.position().toPoint())

    def keyPressEvent(self, event):
        key, held = event.key(), event.modifiers() & ~Qt.KeypadModifier
        steps = {Qt.Key_Left: (-1, 0), Qt.Key_Right: (1, 0), Qt.Key_Up: (0, -1), Qt.Key_Down: (0, 1),
                 Qt.Key_H: (-1, 0), Qt.Key_L: (1, 0), Qt.Key_K: (0, -1), Qt.Key_J: (0, 1)}
        one = next(iter(self.selection), None) if len(self.selection) == 1 else None
        if key in (Qt.Key_Z, Qt.Key_Y) and held & Qt.ControlModifier:
            return self.document.undo(1 if key == Qt.Key_Y or held & Qt.ShiftModifier else -1)
        if held == Qt.ControlModifier:
            action = {Qt.Key_G: self.open_grouping, Qt.Key_D: self.duplicate,
                      Qt.Key_A: lambda: self.pick(set(self.pieces))}.get(key)
            return action() if action else super().keyPressEvent(event)
        if held == Qt.AltModifier and key in steps and self.selection:
            if self.document.is_library:
                return None
            for id in self.selection:
                self.pieces[id].moveBy(steps[key][0] * 24, steps[key][1] * 24)
            return self.document.place(self.name, self.find_all_places())
        if held and held != Qt.ShiftModifier:
            return super().keyPressEvent(event)
        if key in steps:
            self.step(*steps[key])
        elif key in (Qt.Key_A, Qt.Key_Tab, Qt.Key_Space):
            self.open_adding()
        elif key in (Qt.Key_Delete, Qt.Key_Backspace, Qt.Key_X) and (self.selection or self.picked_wire):
            self.remove()
        elif key in (Qt.Key_Return, Qt.Key_Enter) and one:
            self.entered.emit(one)
        elif key == Qt.Key_F2 or key == Qt.Key_R:
            self.open_renaming(one)
        elif key == Qt.Key_F:
            self.fit()
        elif key == Qt.Key_T:
            self.tidy_up()
        elif key == Qt.Key_W and one is not None:
            self.open_wiring(one)
        elif key == Qt.Key_V and one is not None:
            self.open_values(one)
        elif key == Qt.Key_M and one and (meeting := self._find_meeting(one)):
            self.open_rule(one, meeting)
        elif key == Qt.Key_Escape:
            self.pick(set()) if self.selection or self.picked_wire else self.left.emit()
        elif key == Qt.Key_Backspace:
            self.left.emit()
        else:
            super().keyPressEvent(event)
        return None

    def focusNextPrevChild(self, forward):
        return False  # Tab adds a node here. Ctrl+Tab and F6 go on to the next part of the window.

    def _find_meeting(self, id):
        part = self.drawing.part(id)
        return next((socket.name for socket in part.sockets if len(socket.ends) > 1), '') if part else ''

    # Dropping -----------------------------------------------------------------------------------

    @staticmethod
    def _take_copy(event):
        """What is dropped stays in the folder too. The rows there would take it away after a move."""
        event.setDropAction(Qt.CopyAction)
        event.accept()

    def dragEnterEvent(self, event):
        if event.mimeData().hasFormat('application/x-gruve-node') or event.mimeData().hasFormat(
            'application/x-gruve-text'
        ):
            self._take_copy(event)

    dragMoveEvent = dragEnterEvent

    def dropEvent(self, event):
        """A node from the folder becomes a part. A text file goes into the setting that it is dropped on."""
        point = self.mapToScene(event.position().toPoint())
        mime = event.mimeData()
        if mime.hasFormat('application/x-gruve-node'):
            module, name = bytes(mime.data('application/x-gruve-node')).decode().split(':')
            known = next(
                (item for item in self.document.shelf.all_nodes() if (item.module, item.face.name) == (module, name)),
                None,
            )
            if known:
                self._take_copy(event)
                self.pick(set())
                self.add(known, *self.find_spot(point - QPointF(40, 16)))
                self.setFocus()
        elif mime.hasFormat('application/x-gruve-text'):
            item, _ = self.find(point)
            path = bytes(mime.data('application/x-gruve-text')).decode()
            takes = [setting.name for setting in item.face.settings if 'Text' in setting.kind] if isinstance(
                item, Card) and item.face else []
            if takes:
                self._take_copy(event)
                self.set_value(item.id, takes[0], f'Text({path!r})')
            else:
                self.said.emit('Drop a text on a node that takes one, such as ask', True)

    # Running ------------------------------------------------------------------------------------

    def forget_run(self, said=''):
        self.states, self.carried, self.said_text, self.is_over = {}, set(), said, False
        self._show_states()

    def follow(self, event):
        """Show one thing that happened. Events of nodes further inside light up the miniature."""
        at, what = event['at'], event['is']
        if what in ('over', 'broken'):
            return
        owner, _, id = at.rpartition('/')
        plain, _, socket = id.partition('.')
        if what in ('took', 'gave'):
            to = f'{owner}/{plain}'.strip('/') if what == 'took' else f'{at}/'
            wire = event['of'], to
            is_new = wire not in self.carried
            self.carried.add(wire)
            if self._is_here(to):
                self._send_pulse(event['of'], to.rpartition('/')[2], is_new)
            return
        if socket:
            return
        state = self.states.setdefault(at, State())
        if what == 'running':
            state.phase, state.began = 'running', time.monotonic()
        elif what == 'made':
            state.text, state.took, state.out = event['text'], event['took'], event['out']
            state.outs.add(event['out'])
            state.count += 1
            state.facts = event.get('facts') or {}
        elif what == 'act':
            state.act, state.text = event['act'], event['text']
        else:
            state.phase = what
            if what in ('failed', 'unwired'):
                state.text = event.get('text', '')
        if self._is_here(at) or owner:
            self._show_states()
        if any(state.phase == 'running' for state in self.states.values()):
            self.moving.start()

    def _is_here(self, at):
        return at.rpartition('/')[0] == '/'.join(self.level)

    def _send_pulse(self, of, to, is_new):
        for wire in self.wires:
            if str(wire.end) == of and wire.to.id == to:
                wire.phase = 'carried'
                wire.pulses.append(0.0)
                self.moving.start()

    def mark_done(self, at):
        """The person had the act of this node carried out."""
        if at in self.states:
            self.states[at].is_done = True
            self._show_states()

    def end_run(self):
        for state in self.states.values():
            if state.phase == 'running':
                state.phase = 'let go'
        self.is_over = True
        self._show_states()

    def _show_states(self):
        """Put what the last run did on the pieces that are here."""
        here = '/'.join(self.level)
        has_run = bool(self.states)
        for piece in self.pieces.values():
            at = f'{here}/{piece.id}'.strip('/') if piece.id else here
            piece.state = self.states.get(at, State()) if piece.id else State()
            if isinstance(piece, Card) and piece.inner:
                piece.inner_states = {key.removeprefix(f'{at}/'): state for key, state in self.states.items()
                                      if key.startswith(f'{at}/') and '/' not in key.removeprefix(f'{at}/')}
            if isinstance(piece, End) and has_run:
                if not piece.id:
                    whole = self.states.get(here, State())
                    piece.state = State(text=whole.text if whole.count else '', outs=set(whole.outs))
                elif not self.level:
                    piece.state = State(text=self.said_text)
            piece.update()
        outs = {}
        for wire in self.wires:
            target = f'{here}/{wire.to.id}'.strip('/') if wire.to.id else f'{here}/'
            is_carried = (str(wire.end), target) in self.carried or (str(wire.end), target.lstrip('/')) in self.carried
            source = self.states.get(f'{here}/{wire.start.id}'.strip('/'))
            # Nothing came along here if what it comes from has ended, or if everything has.
            has_ended = source and (self.is_over or source.phase in (*ENDED, 'failed'))
            wire.phase = 'carried' if is_carried else 'dropped' if has_ended else ''
            if is_carried:
                outs.setdefault(wire.to.id, set()).add(str(wire.end))
                if isinstance(wire.start, End):
                    outs.setdefault(wire.start.id, set()).add('')
            wire.update()
        for id, names in outs.items():
            piece = self.pieces[id]
            piece.state = replace(piece.state, outs=piece.state.outs | names)

    def _move_on(self):
        """The next picture: values that travel, and seconds that pass."""
        is_moving = False
        for wire in self.wires:
            if wire.pulses:
                wire.pulses = [part + FRAME / 1000 / TRAVEL for part in wire.pulses if part < 1]
                wire.update()
                is_moving = True
        now = time.monotonic()
        for state in (*self.states.values(), *(piece.state for piece in self.pieces.values())):
            if state.phase == 'running':
                state.took = now - state.began
                is_moving = True
        self.viewport().update()
        if not is_moving:
            self.moving.stop()
