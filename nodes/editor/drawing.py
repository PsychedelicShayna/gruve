"""The canvas with what stands around it: where you are, what is in the way, and the last message."""
from PySide6.QtCore import Qt, Signal
from PySide6.QtWidgets import QFrame, QHBoxLayout, QPushButton, QStackedWidget, QVBoxLayout, QWidget

from .canvas import Canvas
from .look import FAINT, GOLD, MUTED, box, fit_height, font, make_button, make_label, name

WELCOME = 480  # The width of its text.


class Welcome(QWidget):
    """Shown while there is no graph: what this is, and one way to go on."""

    def __init__(self):
        super().__init__()
        self.title = make_label("", 20, weight=600, called="Welcome", wraps=True)
        self.text = make_label("", 14, MUTED, called="Welcome note", wraps=True)
        self.work = None
        self.button = make_button("", lambda: self.work(), "primary")
        self.button.setFont(font(14, 600))
        panel = QFrame()
        panel.setFixedWidth(WELCOME)
        column = box(panel, vertical=True, gap=12)
        for widget in (self.title, self.text):
            widget.setAlignment(Qt.AlignCenter)
            column.addWidget(widget)
        column.addWidget(self.button, 0, Qt.AlignHCenter)
        outer = QVBoxLayout(self)
        outer.addStretch(2)
        outer.addWidget(panel, 0, Qt.AlignHCenter)
        outer.addStretch(3)

    def show_text(self, title, text, said="", work=None):
        """`said` is on the button, and `work` is what it does."""
        for label, words in ((self.title, title), (self.text, text)):
            label.setText(words)
            fit_height(label, WELCOME)
        self.work = work
        name(self.button, said).setText(said)
        self.button.setVisible(bool(work))


class Drawing(QWidget):
    went_back = Signal(int)     # Leave so many of the graphs that were entered.
    file_wanted = Signal()      # Show the source of the graph's file.
    problem_chosen = Signal()

    def __init__(self, add):
        super().__init__()
        self.canvas, self.welcome = Canvas(), Welcome()
        self.said = ""  # The last message.
        self.crumbs = QHBoxLayout()
        self.crumbs.setSpacing(0)
        self.head = box(gap=6, margin=(10, 6, 10, 6))
        self.head.addLayout(self.crumbs)
        self.head.addStretch()
        self.add_button = make_button("Add node", add, tip="Add a node behind the selected one (A)")
        self.head.addWidget(self.add_button)
        self.dictate_button = make_button("Use for dictation", lambda: None)
        self.head.addWidget(self.dictate_button)
        self.problem = name(QPushButton(), "Problem")
        self.problem.setProperty("look", "flat")
        self.problem.setFont(font(13))
        self.problem.setStyleSheet(
            f"text-align:left; color:{GOLD}; background:#382f22; border-radius:0; padding:7px 14px")
        self.problem.clicked.connect(self.problem_chosen)
        self.stack = QStackedWidget()
        self.stack.addWidget(self.welcome)
        self.stack.addWidget(self.canvas)
        self.status = make_label("", 12, MUTED, called="Status")
        self.status.setContentsMargins(12, 5, 12, 5)
        column = box(self, vertical=True, gap=0)
        column.addLayout(self.head)
        column.addWidget(self.problem)
        column.addWidget(self.stack, 1)
        column.addWidget(self.status)

    def say(self, text, *, is_bad=False):
        self.said = text
        self.status.setText(text)
        self.status.setToolTip(text)
        self.status.setStyleSheet(f"background:transparent; color:{GOLD if is_bad else MUTED}")

    def show_problem(self, problem, is_old):
        """What is in the way. If the text cannot be drawn, the canvas may still have the graph from before."""
        self.problem.setVisible(bool(problem))
        if problem:
            where = f"Line {problem.line}: " if problem.line else ""
            self.problem.setText(f"{where}{problem.why}" + (" This is the graph from before." if is_old else ""))

    def show_trail(self, trail):
        """The file, and the graphs that were entered one after another."""
        while self.crumbs.count():
            widget = self.crumbs.takeAt(0).widget()
            widget.hide()
            widget.deleteLater()
        if not trail:
            return
        self.crumbs.addWidget(make_button(trail[0].file, self.file_wanted.emit, "flat", called="Graph file",
                                          tip="Show the source from its top"))
        for index, stop in enumerate(trail):
            mark = make_label("›", 14, FAINT)
            mark.setFixedWidth(10)
            self.crumbs.addWidget(mark)
            back = len(trail) - 1 - index
            button = make_button(stop.graph, lambda back=back: self.went_back.emit(back), "flat",
                                 called=f"Graph {stop.graph}", tip=f"In {stop.file}")
            button.setFont(font(14, 400 if back else 600))
            self.crumbs.addWidget(button)
