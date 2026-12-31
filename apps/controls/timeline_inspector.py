"""The details of the selected row, with the actions that belong to it. Never a separate page."""
from PySide6.QtCore import QEvent, Qt
from PySide6.QtWidgets import QCheckBox, QFrame, QGridLayout, QScrollArea, QSizePolicy, QWidget

from .arrange import SERVICES
from .luna import LunaPanel
from .pipelines import delivery_name, listener_busy
from .theme import Button, Choice, GOLD, INK, MUTED, RED, box as layout, caption, label, line
from .timeline_art import EDGE, Mark, VIOLET

EXPLAINED = {
    "effort": "Effort", "tier": "Service tier", "thinking": "Thinking",
}


def model_rows(info):
    """Settings read from the script. An environment variable can still replace two of them."""
    settings = [f"{EXPLAINED[k].lower()} {info[k]}" + (f" unless {info['overrides'][k]} is set"
                if k in info.get("overrides", {}) else "") for k in EXPLAINED if k in info]
    text = ", ".join(settings)
    return [("Model", f"{info['model']} from {SERVICES[info['provider']]}"), ("Settings", text[:1].upper() + text[1:])]


def small(button):
    """A link beside text. The normal padding would clip it at this height."""
    button.setStyleSheet("QPushButton {padding:1px 8px;}")
    button.setFixedHeight(24)
    return button


class Facts(QWidget):
    def __init__(self):
        super().__init__()
        self.grid = QGridLayout(self)
        self.grid.setContentsMargins(0, 0, 0, 0)
        self.grid.setHorizontalSpacing(12)
        self.grid.setVerticalSpacing(6)
        self.grid.setColumnStretch(1, 1)

    def show_rows(self, rows):
        while self.grid.count():
            widget = self.grid.takeAt(0).widget()
            widget.hide()
            widget.deleteLater()
        for index, (name, value, *action) in enumerate(rows):
            left = label(name, 13, MUTED)
            left.setMinimumWidth(78)
            self.grid.addWidget(left, index, 0, Qt.AlignTop)
            text = label(value, 14, wrap=not action)
            text.setTextInteractionFlags(Qt.TextSelectableByMouse)
            if action:
                host = QWidget()
                button = small(Button(action[0], action[1], "link", name=f"{action[0]} {value}"))
                row = layout(host, gap=6)
                row.addWidget(text)
                row.addWidget(button)
                row.addStretch()
                text = host
            self.grid.addWidget(text, index, 1)
        self.grid.setRowStretch(len(rows), 1)


class WordsPanel(QWidget):
    def __init__(self, timeline):
        super().__init__()
        self.timeline = timeline
        body = layout(self, vertical=True, gap=9)
        self.show_words = QCheckBox("Show words on screen while I speak")
        self.show_words.clicked.connect(timeline.set_words)
        body.addWidget(self.show_words)
        self.info = label("", 13, MUTED, wrap=True)
        body.addWidget(self.info)
        body.addStretch()

    def show_state(self, on, live, luna):
        self.show_words.setChecked(on)
        text = ("It takes effect with your next recording. " if live else
                "This speech model has no live words, so nothing appears until you stop. "
                "Choose Segmented or a Streaming model in Speech to text to see them. ")
        if luna:
            text += "Luna keeps editing either way. This only changes what you see."
        self.info.setText(text)


class DeliverPanel(QWidget):
    def __init__(self, timeline):
        super().__init__()
        self.timeline = timeline
        body = layout(self, vertical=True, gap=9)
        self.method = Choice("Delivery method")
        self.use = Button("Use for every pipeline", self.apply)
        body.addLayout(line((self.method, 1), self.use))
        self.info = label("It takes effect with your next recording. A pipeline that ends in a command ignores it.",
                          13, MUTED, wrap=True)
        body.addWidget(self.info)
        body.addStretch()
        self.method.currentIndexChanged.connect(lambda *_: self.check())

    def show_state(self, names, current):
        if self.method.count() != len(names) or self.current != current:
            self.current = current
            self.method.fill([(delivery_name(name), name) for name in names], current)
        self.check()

    current = None

    def check(self):
        busy = listener_busy(self.timeline.session.data)
        self.use.setEnabled(self.method.currentData() not in (None, self.current) and not busy)

    def apply(self):
        self.timeline.set_delivery(self.method.currentData())


class Inspector(QFrame):
    def __init__(self, timeline):
        super().__init__()
        self.timeline = timeline
        self.open = True
        self.setObjectName("panel")
        self.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Expanding)
        body = layout(self, vertical=True, gap=8, margin=(14, 10, 12, 10))
        self.mark = Mark()
        self.kind = caption("Selection")
        self.name_label = label("", 17, weight=500)
        self.kind.setMinimumWidth(1)  # Long words must never make the page wider than the window.
        self.name_label.setMinimumWidth(1)
        self.up = Button("↑", lambda: timeline.move_by(-1), name="Move earlier")
        self.down = Button("↓", lambda: timeline.move_by(1), name="Move later")
        self.remove = Button("Remove", timeline.drop, "danger")
        self.edit = Button("Open", timeline.open_step)
        self.fold = Button("▾", timeline.toggle_details, "link", name="Hide details")
        self.up.setToolTip("Alt ↑")
        self.down.setToolTip("Alt ↓")
        self.fold.setToolTip("F9")
        names = layout(vertical=True, gap=1)
        names.addWidget(self.kind)
        names.addWidget(self.name_label)
        head = line(self.mark, gap=7)
        head.addLayout(names, 1)
        for button in (self.up, self.down, self.remove, self.edit, self.fold):
            button.setFixedHeight(32)
            head.addWidget(button)
        for button in (self.up, self.down, self.fold):
            button.setFixedWidth(34)
        body.addLayout(head)
        self.scroll = QScrollArea()
        self.scroll.setWidgetResizable(True)
        self.scroll.setFrameShape(QFrame.NoFrame)
        self.scroll.setFocusPolicy(Qt.NoFocus)
        self.scroll.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        inside = QWidget()
        self.pages = layout(inside, vertical=True, gap=10, margin=(1, 1, 6, 1))
        self.description = label("", 14, MUTED, wrap=True)
        self.pages.addWidget(self.description)
        self.facts = Facts()
        self.luna = LunaPanel(timeline)
        self.words = WordsPanel(timeline)
        self.deliver = DeliverPanel(timeline)
        for page in (self.facts, self.luna, self.words, self.deliver):
            page.hide()
            self.pages.addWidget(page)
        self.pages.addStretch()
        self.scroll.setWidget(inside)
        inside.installEventFilter(self)
        body.addWidget(self.scroll, 1)
        self.rule = f"QFrame#panel {{background:#1d2532; border:1px solid {EDGE}; border-radius:12px;}}"
        self.setStyleSheet(self.rule)

    low = False

    @property
    def least(self):
        return 164 if self.open else 54

    def fold_to(self, opened):
        self.open = opened
        self.scroll.setVisible(opened)
        self.fold.setText("▾" if opened else "▴")
        self.fold.setAccessibleName("Hide details" if opened else "Show details")
        self.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Expanding if opened else QSizePolicy.Fixed)
        self.settle(self.low)

    def settle(self, low):
        """Below a low chart the details take their full height, and the page around both scrolls."""
        self.low = low
        inside = self.scroll.widget()
        width = max(1, self.scroll.viewport().width())
        need = self.pages.totalHeightForWidth(width) if self.pages.hasHeightForWidth() else inside.sizeHint().height()
        self.scroll.setMinimumHeight(need if low and self.open else 0)
        self.scroll.setVerticalScrollBarPolicy(Qt.ScrollBarAlwaysOff if low else Qt.ScrollBarAsNeeded)
        self.setMinimumHeight(0 if low else self.least)

    def eventFilter(self, watched, event):
        if self.low and event.type() in (QEvent.LayoutRequest, QEvent.Resize):
            self.settle(True)
        return super().eventFilter(watched, event)

    def show_page(self, page, *, kind, name, icon, description="", tone="#9dacc0"):
        self.kind.setText(kind.upper())
        self.name_label.setText(name)
        self.name_label.setToolTip(name)
        self.name_label.setAccessibleName(f"{kind}. {name}")
        self.mark.set(icon, tone)
        self.description.setText(description)
        self.description.setVisible(bool(description))
        for each in (self.facts, self.luna, self.words, self.deliver):
            each.setVisible(each is page)

    def buttons(self, *, step=False, up=False, down=False, opens=""):
        for button, on in ((self.up, up), (self.down, down), (self.remove, step)):
            button.setVisible(step)
            button.setEnabled(on)
        self.edit.setText(opens)
        self.edit.setAccessibleName(opens)
        self.edit.setVisible(bool(opens))
        self.edit.setEnabled(bool(opens))

    def step(self, stage, fact, rows, *, number, total, up, down, opens):
        kinds = {"action": "Final command", "pipeline": "Linked pipeline", "tool": "Text step", "missing": "Needs repair"}
        what = "Rewrite with a model" if fact.model else kinds.get(fact.kind, "Script")
        self.show_page(self.facts, kind=f"Step {number} of {total}   ·   {what}", name=fact.title,
                       icon="missing" if fact.problem else fact.icon, description=fact.problem,
                       tone=RED if fact.problem else GOLD if fact.kind == "action" else VIOLET)
        self.description.setStyleSheet(f"background:transparent; color:{RED if fact.problem else MUTED}")
        self.facts.show_rows(rows)
        self.buttons(step=True, up=up, down=down, opens=opens)

    def setting(self, page, *, kind, name, icon, description="", opens="", tone=INK, rows=()):
        self.show_page(page, kind=kind, name=name, icon=icon, description=description, tone=tone)
        self.description.setStyleSheet(f"background:transparent; color:{MUTED}")
        if page is self.facts:
            self.facts.show_rows(rows)
        self.buttons(opens=opens)

    def focus_page(self):
        """Enter on a setting goes straight to its first control."""
        for page, control in ((self.luna, self.luna.group.checkedButton()), (self.words, self.words.show_words),
                              (self.deliver, self.deliver.method)):
            if page.isVisibleTo(self) and control:
                control.setFocus()
                return True
        return False
