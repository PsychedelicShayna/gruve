"""The Gallery beside a timeline, and a safe scratch field for the built-in text steps.

Opening an item and adding it are separate buttons. The first section lists only files that this
pipeline's folder owns. Shared scripts and other pipelines are links to something used elsewhere.
"""
from dataclasses import dataclass

from PySide6.QtCore import QEvent, QRectF, QSize, Qt
from PySide6.QtGui import QPainter
from PySide6.QtWidgets import (
    QAbstractItemView, QFrame, QLineEdit, QListWidget, QListWidgetItem, QPlainTextEdit, QStyle,
    QStyledItemDelegate,
)

from .arrange import SERVICES, TOOLS, count, facts, inner_step
from .theme import Button, GOLD, INK, MINT, MUTED, RED, SKY, box as layout, caption, label, line, note, panel
from .timeline_art import EDGE, QUIET, RAISED, VIOLET, box, icon, write
from .ui import Page
from ...shape.filters.stages import Transform

OWN, BUILT_IN, SHARED, PIPELINES = "In this pipeline", "Built in", "Shared scripts", "Pipelines"
_ICONS = {"python": "script", "executable": "program", "action": "command", "prompt": "prompt",
          "folder": "file", "file": "file"}


def plain(editor):
    # Qt's toPlainText replaces non-breaking spaces with ordinary spaces.
    return editor.document().toRawText().replace("\u2029", "\n").replace("\u2028", "\n")


@dataclass(frozen=True)
class Item:
    key: tuple
    group: str
    icon: str
    name: str
    note: str = ""
    detail: str = ""
    stage: dict | None = None
    opens: str = ""     # The words on the Open button, or empty
    blocked: str = ""   # Why it cannot be added here
    here: str = ""      # Its step numbers in this pipeline
    problem: str = ""
    tone: str = "#9dacc0"
    terms: str = ""

    @property
    def spoken(self):
        return ". ".join(s for s in (self.name, self.group, self.here and f"Step {self.here} here",
                                     self.note, self.problem or self.detail) if s)


def _places(draft, stage):
    offset = int(bool(draft.luna))
    return ", ".join(str(i+1-offset) for i, step in enumerate(draft.steps) if step == stage)


def _blocked(draft, action):
    if action and draft.terminal:
        return "This pipeline already ends in a command. Remove that one first."
    if action and draft.luna:
        return "Luna needs pasted text. Turn Luna off to end in a command."
    return ""


def _own(draft, name):
    doc = draft.doc
    entries = doc.get("entries") or [
        dict(name=row["name"], kind="action" if row["action"] else "python" if row.get("script") else "executable")
        for row in doc["files"]]
    readers = {}
    for entry in entries:
        readers.setdefault(entry.get("prompt"), []).append(entry["name"])
    for entry in entries:
        filename, kind = entry["name"], entry["kind"]
        if kind not in ("python", "executable", "action"):
            prompt = kind == "prompt"
            by = " and ".join(readers.get(filename, ()))
            yield Item(("entry", name, filename), OWN, _ICONS[kind], filename, "prompt" if prompt else kind,
                       (f"Instructions read by {by}. " if by else "Instructions for a model. ") + "It never runs."
                       if prompt else "Kept in this folder. It never runs.",
                       opens="Edit prompt" if prompt and entry.get("editable", True) else "",
                       blocked="Only scripts and programs can be steps.")
            continue
        stage = dict(type="file", name=filename)
        fact = facts(stage, doc)
        here = _places(draft, stage)
        info = SERVICES[fact.model["provider"]] if fact.model else entry.get("mentions", "")
        what = {"python": "Python script", "executable": "Program", "action": "Final command"}[kind]
        yield Item(
            ("entry", name, filename), OWN, "missing" if fact.problem else fact.icon, filename,
            info or ("" if here else "not a step"),
            fact.problem or (f"{fact.title}. " if fact.model else f"{what}. ") + "Only this pipeline owns it." +
            ("" if here else " It is not a step yet."),
            stage, "Edit script" if kind == "python" and entry.get("editable", True) else "",
            _blocked(draft, kind == "action") or (fact.problem and "Repair it first."), here, fact.problem,
            VIOLET if here else "#9dacc0", f"{fact.title} step")


def _built_in(draft):
    for kind, (name, description, fields) in TOOLS.items():
        yield Item(("tool", kind), BUILT_IN, "tool", name, "", description, dict(type=kind, **fields),
                   terms="text tool step trim case replace prefix suffix")
    mode = {"preview": "Preview", "apply": "Use edits"}.get((draft.luna or {}).get("mode"), "Off")
    yield Item(("luna",), BUILT_IN, "luna", "Luna", mode, "A setting above the steps, not a step. " +
               ("It is off here. Once on, it changes your words when you ask it to." if mode == "Off" else
                "It is on here and changes your words when you ask it to."),
               opens="Set up" if mode == "Off" else "Change", blocked="Luna is a setting, not a step.",
               terms="openai edit speaking voice settings")


def _linked(draft, name, library, open_names):
    loops = set(library.get(name, {}).get("callers", ()))
    for other, row in library.items():
        if other == name:
            continue
        stage = dict(type="preset", name=other)
        fact = facts(stage, draft.doc, library)
        here = _places(draft, stage)
        shared = row["kind"] != "pipeline"
        used = [n for n in row["used_by"] if n != name]
        problem = row["error"] or next((p for p in row["problems"] if p), "")
        inside = [inner_step(info) for info in row["step_info"]]
        blocked = ("It has a problem. Open it to repair it." if row["error"] else
                   "It already runs this pipeline, so adding it would loop." if other in loops else
                   "It uses Luna. Luna only works on the main pipeline." if row["editing"] != "off" else
                   _blocked(draft, row["action"]))
        note_text = (f"step {here} here" if here else "in use" if row["selected"] else
                     f"used by {len(used)}" if used else "" if shared else count(len(inside), "step"))
        if shared:
            what = {"python": "Python", "executable": "Program", "action": "Final command"}.get(row["kind"], "File")
            editable = row["kind"] == "python" and any(f["name"] == other and f["editable"] for f in row["files"])
            detail = (f"{fact.title}. " if fact.model else f"{what}. ") + (
                f"Used by {', '.join(used[:3])}" + (f" and {len(used)-3} more. " if len(used) > 3 else ". ") if used
                else "") + ("Editing it changes every pipeline that uses it." if editable else
                            "Every pipeline can use it. It is edited outside Studio.")
            opens = "Edit script" if editable else ""
        else:
            detail = "  →  ".join(inside) or "No steps yet."
            opens = "" if other in open_names else "Open"
            if not opens:
                detail = "Already open behind this page. Alt+Left goes back to it."
        yield Item(("preset", other), SHARED if shared else PIPELINES,
                   "missing" if problem else fact.icon if shared else "pipeline", other, note_text,
                   problem or detail, stage, opens, blocked, here, problem, VIOLET if here else "#9dacc0",
                   " ".join([fact.title, *inside, *(SERVICES[m["provider"]] for m in row["models"])]))


def items(draft, name, library, open_names=()):
    return [*_own(draft, name), *_built_in(draft),
            *sorted(_linked(draft, name, library, open_names), key=lambda i: (i.group != SHARED, i.name.casefold()))]


class PaintItem(QStyledItemDelegate):
    def sizeHint(self, option, index):
        return QSize(0, 31 if isinstance(index.data(Qt.UserRole), Item) else 33)

    def paint(self, p, option, index):
        item, rect = index.data(Qt.UserRole), option.rect
        p.save()
        p.setRenderHint(QPainter.Antialiasing)
        p.translate(rect.topLeft())
        w, h = rect.width(), rect.height()
        if not isinstance(item, Item):
            name, aside = item
            used = write(p, QRectF(8, 8, w-16, 22), name.upper(), MUTED, 11, 600, spacing=1.2)
            write(p, QRectF(20+used, 8, w-28-used, 22), aside, QUIET, 12, align=Qt.AlignRight)
            p.restore()
            return
        selected = bool(option.state & QStyle.State_Selected)
        if selected or option.state & QStyle.State_MouseOver:
            box(p, QRectF(1, 1, w-2, h-2), RAISED if selected else "#1f2937",
                (SKY if self.parent().active else "#61728c") if selected else None, 7, 1.5)
        if item.here and item.group == OWN:
            write(p, QRectF(8, 0, 22, h), item.here, INK if selected else MUTED, 12, 600)
        quiet = item.group == OWN and not item.here and item.icon not in ("prompt",)
        icon(p, 30, h/2-8, item.icon, RED if item.problem else item.tone)
        used = write(p, QRectF(54, 0, w-64, h), item.name, MUTED if quiet else INK, 14)
        room = w-72-used
        if item.note and room > 26:
            write(p, QRectF(62+used, 0, room, h), "needs repair" if item.problem else item.note,
                  RED if item.problem else MINT if item.note == "in use" else QUIET, 12, align=Qt.AlignRight)
        p.restore()


class Rows(QListWidget):
    """Letters go to the search field. Enter does the first button on the card below."""
    def __init__(self, gallery):
        super().__init__()
        self.gallery = gallery
        self.setAccessibleName("Gallery")
        self.setFrameShape(QFrame.NoFrame)
        self.setStyleSheet("QListWidget {background:transparent; border:0; padding:0;} QListWidget:focus {border:0;}"
                           "QListWidget::item {padding:0;}")
        self.setItemDelegate(PaintItem(self))
        self.setMouseTracking(True)
        self.setVerticalScrollMode(QAbstractItemView.ScrollPerPixel)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.setMinimumHeight(66)

    @property
    def active(self):
        return self.hasFocus() or self.gallery.search.hasFocus()

    def keyPressEvent(self, event):
        key, plain_key = event.key(), not event.modifiers() & ~(Qt.ShiftModifier | Qt.KeypadModifier)
        if key in (Qt.Key_Return, Qt.Key_Enter) and plain_key:
            self.gallery.enter()
        elif key == Qt.Key_Right and plain_key:
            self.gallery.focus_add()
        elif plain_key and event.text().isprintable() and event.text().strip():
            self.gallery.search.setFocus()
            self.gallery.search.insert(event.text())
        else:
            super().keyPressEvent(event)


class Gallery(QFrame):
    def __init__(self, timeline):
        super().__init__()
        self.timeline = timeline
        self.adding = False
        self.items = []
        self.setObjectName("gallery")
        self.setStyleSheet(f"QFrame#gallery {{background:#171d27; border:1px solid {EDGE}; border-radius:12px;}}")
        body = layout(self, vertical=True, gap=7, margin=(8, 9, 8, 9))
        self.heading = caption("Gallery")
        self.key = label("Ctrl K", 12, QUIET)
        body.addLayout(line(self.heading, None, self.key))
        self.search = QLineEdit()
        self.search.setPlaceholderText("Find a script, prompt or step")
        self.search.setAccessibleName("Search the Gallery")
        self.search.setClearButtonEnabled(True)
        self.search.setFixedHeight(36)
        self.search.installEventFilter(self)
        body.addWidget(self.search)
        self.rows = Rows(self)
        body.addWidget(self.rows, 1)
        card = QFrame()
        card.setObjectName("card")
        card.setStyleSheet(f"QFrame#card {{background:#1d2532; border:1px solid {EDGE}; border-radius:9px;}}")
        inside = layout(card, vertical=True, gap=5, margin=(10, 8, 10, 9))
        self.name = label("", 14, weight=500)
        self.name.setMinimumWidth(1)
        self.info = label("", 13, MUTED, wrap=True)
        self.info.setAlignment(Qt.AlignTop)
        self.info.setMinimumHeight(self.info.fontMetrics().height()*2+2)
        self.info.setMaximumHeight(self.info.fontMetrics().height()*4+2)
        self.open_button = Button("Open", self.open_item)
        self.add_button = Button("+  Add", self.add_item)
        inside.addWidget(self.name)
        inside.addWidget(self.info)
        inside.addLayout(line((self.open_button, 1), (self.add_button, 1), gap=6))
        body.addWidget(card)
        self.new = Button("+   Python script", timeline.python, name="New Python script")
        body.addWidget(self.new)
        self.search.textChanged.connect(self.filter)
        self.rows.currentItemChanged.connect(lambda *_: self.describe())
        self.rows.itemDoubleClicked.connect(lambda _: self.enter())

    def hasHeightForWidth(self):
        """Its list takes the space that is left. Otherwise Qt adds a second scroll bar around the page."""
        return False

    @property
    def choice(self):
        row = self.rows.currentItem()
        item = row.data(Qt.UserRole) if row else None
        return item if isinstance(item, Item) else None

    def settle(self, room):
        """A very low window leaves out the description. It is also the tooltip of the row."""
        self.info.setVisible(room > 330)
        self.new.setVisible(room > 290)

    def show_items(self, found, folder):
        self.items, self.folder = found, folder
        self.filter()

    def filter(self, *_):
        terms = self.search.text().casefold().split()
        keep = self.choice.key if self.choice else None
        scroll = self.rows.verticalScrollBar().value()

        def matches(item):
            text = f"{item.name} {item.group} {item.note} {item.terms}".casefold()
            return all(term in text for term in terms)

        def rank(item):
            name = item.name.casefold()
            return 0 if name == " ".join(terms) else 1 if all(t in name for t in terms) else 2

        self.rows.blockSignals(True)
        self.rows.clear()
        first = best = None
        for group in (OWN, SHARED, PIPELINES, BUILT_IN):
            found = [i for i in self.items if i.group == group and matches(i)
                     and not (self.adding and i.stage is None)]
            if not found and (terms or self.adding or group != OWN):
                continue
            header = QListWidgetItem(group)
            header.setFlags(Qt.NoItemFlags)
            header.setData(Qt.UserRole, (group, self.folder if group == OWN else str(len(found))))
            self.rows.addItem(header)
            for item in found:
                row = QListWidgetItem(item.spoken)
                row.setData(Qt.UserRole, item)
                row.setToolTip(item.problem or item.detail)
                self.rows.addItem(row)
                if not terms and item.key == keep:
                    first = row
                if first is None and best is None or terms and rank(item) < best[0]:
                    best = rank(item) if terms else 0, row
        pick = first or (best and best[1])
        self.rows.blockSignals(False)
        if pick:
            self.rows.setCurrentItem(pick)
        if first and not terms:
            self.rows.verticalScrollBar().setValue(scroll)
        self.describe()

    def describe(self):
        item = self.choice
        self.name.setText(item.name if item else "Nothing matches")
        self.info.setText(self.reason(item) if item else "Try fewer letters, or write a new Python script.")
        self.info.setStyleSheet(f"background:transparent; color:{RED if item and item.problem else MUTED}")
        self.open_button.setVisible(bool(item and item.opens))
        self.open_button.setText(item.opens if item else "Open")
        self.open_button.setAccessibleName(f"{item.opens} {item.name}" if item else "Open")
        self.add_button.setVisible(bool(item and item.stage))
        self.add_button.setEnabled(bool(item and item.stage and not item.blocked and self.timeline.editable))
        where = self.timeline.place()
        ends = bool(item and item.stage and "Final command" in item.detail)
        self.add_button.setText("+  Add")
        self.add_button.setToolTip("Runs last, instead of pasting" if ends else where)
        self.add_button.setAccessibleName(f"Add {item.name} {where}" if item else "Add")
        self.heading.setText((f"Add {where}" if self.adding else "Gallery").upper())
        self.heading.setStyleSheet(f"background:transparent; color:{VIOLET if self.adding else MUTED}")
        self.key.setText("↵ adds" if self.adding else "Ctrl K")
        self.rows.viewport().update()

    def reason(self, item):
        return item.detail if not item.blocked or item.stage is None or item.problem else f"{item.detail} {item.blocked}"

    def find(self, *, adding=False):
        self.adding = adding
        self.search.clear()
        self.filter()
        self.search.setFocus()

    def leave(self):
        self.adding = False
        self.search.clear()
        self.filter()
        self.timeline.close_gallery()

    def enter(self):
        item = self.choice
        if item and (self.adding or not item.opens):
            self.add_item()
        elif item:
            self.open_item()

    def focus_add(self):
        if self.add_button.isEnabled() and self.add_button.isVisible():
            self.add_button.setFocus()

    def open_item(self):
        if item := self.choice:
            self.timeline.open_item(item)

    def add_item(self):
        item = self.choice
        if not item:
            return
        if item.stage is None or item.blocked:
            self.timeline.shell.warn(item.blocked or "Open this instead. It cannot be a step.")
            return
        if self.adding:
            self.adding = False
            self.search.clear()
        self.timeline.add(item.stage)

    def eventFilter(self, watched, event):
        if watched is self.search and event.type() == QEvent.KeyPress:
            key = event.key()
            if key in (Qt.Key_Up, Qt.Key_Down, Qt.Key_PageUp, Qt.Key_PageDown):
                QListWidget.keyPressEvent(self.rows, event)
                return True
            if key in (Qt.Key_Return, Qt.Key_Enter):
                self.enter()
                return True
            if key == Qt.Key_Right and self.search.cursorPosition() == len(self.search.text()):
                self.focus_add()
                return True
            if key == Qt.Key_Escape and (self.adding or self.timeline.compact) and not self.search.text():
                self.leave()
                return True
        elif watched is self.search and event.type() in (QEvent.FocusIn, QEvent.FocusOut):
            self.rows.viewport().update()
        return super().eventFilter(watched, event)


class Fields(Page):
    title = "Filter Studio   /   Text step"
    width_hint = 685
    height_hint = 815
    hint = "Only this built-in text operation runs in the preview."

    def __init__(self, shell, stage, accept):
        super().__init__(shell)
        self.original, self.accept = stage, accept
        self.applied = False
        name, description, fields = TOOLS[stage["type"]]
        self.body.addWidget(label(name, 22, weight=500))
        self.body.addWidget(note(description))
        self.fields = {}
        self.rendered = {}
        controls = panel(self.body) if fields else None
        for field in fields:
            editor = QPlainTextEdit()
            editor.setFixedHeight(74)
            editor.setPlainText(stage[field])
            editor.setAccessibleName(field.capitalize())
            editor.setTabChangesFocus(True)
            controls.addWidget(caption("Replace with" if field == "replace" else field))
            controls.addWidget(editor)
            editor.textChanged.connect(self.preview)
            self.fields[field] = editor
            self.rendered[field] = plain(editor)
            if self.initial is None:
                self.initial = editor
        self.sample = QPlainTextEdit()
        if not fields:
            self.initial = self.sample
            self.height_hint = 575
        self.result = QPlainTextEdit()
        self.sample.setPlainText("Please open the blue folder.")
        self.result.setReadOnly(True)
        for field, text in ((self.sample, "Sample text"), (self.result, "Result")):
            field.setAccessibleName(text)
            field.setTabChangesFocus(True)
            field.setFixedHeight(98)
            self.body.addWidget(caption(text))
            self.body.addWidget(field)
        self.apply = Button("Use in draft" if fields else "Back to timeline", self.finish, "primary")
        self.error = note("", GOLD)
        self.body.addLayout(line((self.error, 1), self.apply))
        self.sample.textChanged.connect(self.preview)
        self.preview()

    def stage(self):
        current = {k: plain(e) for k, e in self.fields.items()}
        return {"type": self.original["type"], **{
            k: value if value != self.rendered[k] else self.original[k] for k, value in current.items()}}

    def preview(self):
        step = self.stage()
        message = ""
        if step.get("find") == "":
            message = "Enter the text to find."
        if any(len(v) > 16384 or "\0" in v for v in step.values()):
            message = "Use up to 16,384 characters per field, without nulls."
        self.apply.setEnabled(not message)
        self.error.setText(message)
        sample = plain(self.sample)
        if message:
            result = ""
        elif len(sample) > 16384 or (step["type"] == "replace" and
                                    sample.count(step["find"]) * len(step["replace"]) > 65536):
            result = "Use a shorter sample for the preview."
        else:
            result = Transform(**step).apply(sample)
        self.result.setPlainText(result)

    def finish(self):
        stage = self.stage()
        self.applied = True
        self.shell.back()
        self.accept(stage)

    def can_leave(self):
        return self.applied or self.stage() == self.original or self.confirm(
            "Discard these changes?", "The settings for this step have not been added to the draft.")
