"""One dialog. Pages keep their own draft and scroll position when opening a detail view."""
from PySide6.QtCore import Qt, QTimer
from PySide6.QtGui import QCursor, QKeySequence, QShortcut
from PySide6.QtWidgets import (
    QApplication, QDialog, QFrame, QLabel, QScrollArea, QSizePolicy, QStackedWidget, QWidget, QMessageBox,
)

from .art import Orb
from .drag import WindowDrag
from .theme import Button, PanelButton, MINT, MUTED, RED, GOLD, SKY, STYLE, box, font, keys, label, note, rule


class Page(QScrollArea):
    title = "Voice controls"
    hint = "Tab   Move      ↵   Choose"
    width_hint = 640
    height_hint = 805
    resizable = False
    panels = False  # It has side panels, with a button for each in the header.

    def __init__(self, shell):
        super().__init__()
        self.shell, self.session = shell, shell.session
        self.departed = False
        self.home = self.session.home
        self.setWidgetResizable(True)
        self.setFrameShape(QFrame.NoFrame)
        self.setFocusPolicy(Qt.NoFocus)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.inner = QWidget()
        self.inner.setObjectName("page")
        self.setWidget(self.inner)
        # There is no sideways scrolling. A line that is too long gets less room itself, instead of making
        # the page wider than the window, which cut off the right side of every line.
        self.inner.setMinimumWidth(1)
        self.body = box(self.inner, vertical=True, gap=13, margin=(1, 1, 8, 4))
        self.body.setAlignment(Qt.AlignTop)
        self.initial = None

    def panel_shown(self, side):
        """Whether the panel on this side is open, or None when there is none."""
        return None

    def show_panel(self, side, shown):
        pass

    def shown(self):
        if self.initial is not None:
            self.initial.setFocus()

    def find(self):
        """Ctrl+K searches the launcher unless a Studio page has its own search."""
        self.shell.global_search()

    def can_leave(self):
        return True

    def dispose(self):
        """Release page services only after navigation is confirmed."""
        self.departed = True

    def confirm(self, title, detail):
        dialog = QMessageBox(self)
        dialog.setWindowTitle("GRUVE")
        dialog.setTextFormat(Qt.PlainText)
        dialog.setText(title)
        dialog.setInformativeText(detail)
        dialog.setStandardButtons(QMessageBox.Ok | QMessageBox.Cancel)
        dialog.setDefaultButton(QMessageBox.Cancel)
        return dialog.exec() == QMessageBox.Ok

    def run(self, task, done=None, **kwargs):
        self.session.run(task, done, owner=self, **kwargs)

    def saved(self, message):
        self.session.saved.emit()
        if self.shell.current is self:
            self.shell.back()
        self.shell.notify(message)

    def copy(self, ident, raw=False):
        history = self.session.history
        self.run(lambda: history.copy(ident, raw=raw),
                 lambda _: self.shell.notify("Copied original words" if raw else "Copied result"))


class Breadcrumb(QLabel):
    """A linked pipeline path must leave room for status and the Back button."""

    def __init__(self):
        super().__init__()
        self.setFont(font(14))
        self.setStyleSheet(f"background:transparent; color:{MUTED}")
        self.setTextFormat(Qt.PlainText)
        self.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
        self.set_path("Voice controls")

    def set_path(self, path):
        self.path = path
        self.setAccessibleName(path)
        self._fit()

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self._fit()

    def _fit(self):
        text = self.fontMetrics().elidedText(self.path, Qt.ElideMiddle, self.contentsRect().width())
        self.setText(text)
        self.setToolTip(self.path if text != self.path else "")


class Shell(QDialog):
    def __init__(self, session, overrides=()):
        super().__init__()
        self.session = session
        self.overrides = set(overrides)
        self.protocols = {name: spec.get("protocol") for name, spec in overrides.items()
                          if isinstance(spec, dict)} if isinstance(overrides, dict) else {}
        self.setWindowTitle("GRUVE · Voice controls")
        self.setWindowFlags(Qt.Dialog | Qt.FramelessWindowHint)
        self.setObjectName("shell")
        self.setFont(font())
        self.setStyleSheet(STYLE)
        self.screen_area = (QApplication.screenAt(QCursor.pos()) or QApplication.primaryScreen()).availableGeometry()
        self.drag = WindowDrag(self)
        body = box(self, vertical=True, gap=13, margin=(23, 16, 16, 14))
        self.orb = Orb()
        self.title = Breadcrumb()
        heading = box(vertical=True, gap=2)
        heading.addWidget(label("GRUVE", 20, weight=600, spacing=2))
        heading.addWidget(self.title)
        self.status = label("Offline", 14, MUTED, 500)
        self.back_button = Button("Esc", self.back)
        header = QWidget()
        header.setCursor(Qt.OpenHandCursor)  # The window can be dragged by it.
        row = box(header, gap=13, margin=(0, 0, 8, 0))
        self.panel_buttons = {side: PanelButton(side, keys_, lambda side=side: self.toggle_panel(side))
                              for side, keys_ in (("left", "Ctrl+B"), ("right", "Ctrl+Alt+B"))}
        row.addWidget(self.panel_buttons["left"])
        row.addWidget(self.orb)
        row.addLayout(heading, 1)
        row.addWidget(self.status)
        row.addWidget(self.back_button)
        row.addWidget(self.panel_buttons["right"])
        body.addWidget(header)
        self.stack = QStackedWidget()
        body.addWidget(self.stack, 1)
        body.addWidget(rule())
        self.footer = note()
        self.footer.setMinimumHeight(21)
        self.footer.setContentsMargins(0, 0, 8, 0)
        body.addWidget(self.footer)
        self.expire = QTimer(self, singleShot=True)
        self.expire.timeout.connect(self._hint)
        self.session.changed.connect(self._state)
        self.session.warning.connect(self.warn)
        self.session.completed.connect(self.notify)
        QShortcut(QKeySequence("Alt+Left"), self, activated=self.back)
        QShortcut(QKeySequence("Ctrl+K"), self, activated=self.search)
        QShortcut(QKeySequence("Ctrl+W"), self, activated=self.close)
        self._state(self.session.data)

    def mousePressEvent(self, event):
        self.drag.press(event)

    def mouseMoveEvent(self, event):
        self.drag.move(event)

    def mouseReleaseEvent(self, event):
        self.drag.release()

    @property
    def current(self):
        return self.stack.currentWidget()

    def _state(self, data):
        phase = data.get("state", "offline")
        self.orb.show_state(phase)
        text = {"idle": "Ready", "recording": "Recording", "connected": "Listening",
                "transcribing": "Recognizing", "delivering": "Processing"}.get(phase, phase.title())
        color = RED if phase == "error" else MUTED if phase == "offline" else MINT
        if data.get("queue_start"):
            text, color = "Ready · processing", SKY
        if data.get("error"):
            color = GOLD
            self.status.setToolTip(str(data["error"])[:400])
        else:
            self.status.setToolTip("")
        self.status.setText("●   " + text)
        self.status.setStyleSheet(f"color:{color}")

    def toggle_panel(self, side):
        shown = self.current.panel_shown(side)
        if shown is not None:
            self.current.show_panel(side, not shown)

    def show_panels(self):
        """The two buttons say what the page that is open has on either side."""
        for side, button in self.panel_buttons.items():
            button.setVisible(self.current.panels)
            button.show_state(self.current.panel_shown(side))

    def _hint(self):
        self.expire.stop()
        self.footer.setStyleSheet(f"color:{MUTED}")
        self.footer.setText(keys(self.current.hint) if self.current else "")

    def warn(self, message):
        self.notify(message, RED, 9500)

    def notify(self, message, color=MINT, delay=3700):
        self.footer.setStyleSheet(f"color:{color}")
        self.footer.setText(str(message)[:340])
        self.expire.start(delay)

    def search(self):
        self.current.find()

    def global_search(self):
        while self.stack.count() > 1:
            if not self.pop():
                return
        self._display()
        search = getattr(self.current, "search", None)
        if search is not None:
            search.setFocus()
            search.selectAll()

    def open(self, page, *args, **kwargs):
        try:
            widget = page(self, *args, **kwargs)
        except (OSError, ValueError, RuntimeError) as exc:
            self.warn(str(exc))
            return
        self.stack.addWidget(widget)
        self.stack.setCurrentWidget(widget)
        self._display()

    def _display(self):
        page = self.current
        self.title.set_path(page.title)
        self.back_button.setText("‹  Back" if self.stack.count() > 1 else "Esc")
        self.back_button.setAccessibleName("Back" if self.stack.count() > 1 else "Close")
        self.fit(page)
        self.show_panels()
        self._hint()
        page.shown()

    def fit(self, page):
        """Size the window for this page, in the middle of the screen or where the user dragged it."""
        place = self.drag.chosen()
        if place is not None:
            screen = QApplication.screenAt(place)
            if screen is not None:
                self.screen_area = screen.availableGeometry()
        rect = self.screen_area
        width, height = min(page.width_hint, rect.width()-20), min(page.height_hint, rect.height()-32)
        if page.resizable:
            self.setMinimumSize(min(width, 900), min(height, 600))
            self.setMaximumSize(16777215, 16777215)  # Qt's "no limit".
            self.resize(width, height)
        else:
            self.setFixedSize(width, height)
        self.setSizeGripEnabled(page.resizable)  # There is no frame to pull, so the corner has a grip.
        corner = (place or rect.center()) - self.rect().center()
        # A larger page may not fit around that place. Keep all of it on the screen.
        self.move(max(rect.left(), min(corner.x(), rect.right() + 1 - self.width())),
                  max(rect.top(), min(corner.y(), rect.bottom() + 1 - self.height())))

    def pop(self):
        if not self.current.can_leave():
            return False
        page = self.current
        page.dispose()
        self.stack.removeWidget(page)
        page.deleteLater()
        return True

    def back(self):
        if self.stack.count() <= 1:
            self.close()
        elif self.pop():
            self._display()

    def reject(self):
        search = getattr(self.current, "search", None)
        if hasattr(search, "text") and hasattr(search, "clear") and search.hasFocus() and search.text():
            search.clear()
            return
        self.back()

    def closeEvent(self, event):
        if self.session.changes and not self.current.confirm(
                "Close before the service replies?", "A requested change may still take effect. "
                "Stay here to see the result, or choose OK to close without waiting."):
            event.ignore()
            return
        if not all(self.stack.widget(i).can_leave() for i in reversed(range(self.stack.count()))):
            event.ignore()
            return
        for i in reversed(range(self.stack.count())):
            self.stack.widget(i).dispose()
        self.session.close()
        event.accept()
