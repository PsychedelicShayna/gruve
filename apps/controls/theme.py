"""Shared colors and small, keyboard-accessible controls for the Qt menu."""
from functools import lru_cache
import re

from PySide6.QtCore import QPointF, QRectF, QSize, Qt, Signal
from PySide6.QtGui import QColor, QFont, QIcon, QPen, QPainter, QPixmap
from PySide6.QtWidgets import (
    QComboBox, QFrame, QHBoxLayout, QLabel, QPushButton, QSizePolicy, QVBoxLayout,
)

INK = "#edeff6"
MUTED = "#abb9ca"
MINT = "#82e6c1"
SKY = "#b8caff"
GOLD = "#ffda80"
RED = "#ff9e97"
LINE = "#303d4d"
VIOLET = "#c5abff"
FACE = "JetBrainsMono Nerd Font"

# Nerd Font symbols. One face draws the text and the pictures, so they share a baseline.
GLYPHS = {
    "folder": "\uf07b", "open": "\uf07c", "graph": "\uf1e0", "function": "\U000f0295", "python": "\ue73c",
    "prompt": "\uf0f6", "file": "\uf016", "action": "\uf120", "link": "\uf0c1", "lock": "\uf023",
    "input": "\uf130", "paste": "\uf0ea", "right": "\uf0da", "down": "\uf0d7", "add": "\uf067",
    "search": "\uf002", "play": "\uf04b", "close": "\uf00d", "chat": "\uf086", "book": "\uf02d",
    "history": "\uf1da", "dot": "\uf111", "enter": "\U000f0311", "check": "\uf00c", "back": "\uf053",
}

STYLE = """
QDialog#shell { background:#141820; border:1px solid #354153; }
QWidget { color:#edeff6; selection-background-color:#315a57; selection-color:#fbffff;
    font-family:"JetBrainsMono Nerd Font"; }
QScrollArea, QStackedWidget, QWidget#page, QScrollArea > QWidget > QWidget { background:transparent; border:none; }
QFrame#panel { background:#1d2532; border:1px solid #303e52; border-radius:14px; }
QFrame#rule { background:#303948; border:0; }
QLineEdit, QComboBox, QSpinBox, QPlainTextEdit, QTextEdit, QListWidget {
    background:#191f29; border:1px solid #354254; border-radius:8px; padding:7px 10px;
}
QLineEdit:focus, QComboBox:focus, QSpinBox:focus, QPlainTextEdit:focus,
QTextEdit:focus, QListWidget:focus { border:1px solid #6caa9d; }
QPushButton, QToolButton {
    background:#283444; border:1px solid #3a485b; border-radius:8px; padding:5px 12px;
}
QPushButton:hover, QToolButton:hover { background:#324359; }
QPushButton#primary { color:#112a25; background:#82e6c1; border-color:#82e6c1; }
QPushButton#primary:hover { background:#adf4d8; }
QPushButton#danger { color:#ffb1ab; background:#392a34; border-color:#734047; }
QPushButton#link { color:#b8caff; background:transparent; border-color:transparent; }
QPushButton#row { background:transparent; border:1px solid transparent; padding:0; }
QPushButton#row:hover, QPushButton#row:focus, QPushButton#link:hover { background:#1f2a37; }
QPushButton:checked { color:#93eacc; background:#1e3b3b; border:1px solid #4b9682; }
QPushButton:focus, QPushButton#row:focus, QPushButton#link:focus, QPushButton#primary:focus,
QPushButton#danger:focus { border:1px solid #b8caff; }
QPushButton:disabled, QPushButton#primary:disabled, QComboBox:disabled,
QSpinBox:disabled { color:#8994a6; background:#202735; border-color:#2b3442; }
QLabel:disabled, QCheckBox:disabled { color:#788699; }
QComboBox QAbstractItemView, QMenu, QToolTip, QMessageBox {
    background:#1d2633; color:#eaf1ff; border:1px solid #414f61; padding:4px;
}
QComboBox::drop-down { border:0; width:30px; margin:3px 1px; }
QSpinBox::up-button, QSpinBox::down-button { width:22px; border:none; background:#2e3d50; }
QSpinBox::up-button { margin:2px 2px 1px 0; border-top-right-radius:6px; }
QSpinBox::down-button { margin:0 2px 2px 0; border-bottom-right-radius:6px; }
QSpinBox::up-button:hover, QSpinBox::down-button:hover { background:#425571; }
QComboBox QAbstractItemView::item, QListWidget::item, QMenu::item { padding:6px 10px; border-radius:5px; }
QMenu::item { padding:5px 22px 5px 10px; }
QMenu::item:disabled { color:#788699; }
QMenu::separator { height:1px; background:#33415a; margin:4px 6px; }
QMenu::right-arrow { width:8px; height:8px; margin-right:6px; }
QFrame#segments { background:#111822; border:1px solid #2c394b; border-radius:8px; }
QFrame#segments QPushButton { background:transparent; border:1px solid transparent; border-radius:6px;
    padding:4px 6px; color:#93a0b4; }
QFrame#segments QPushButton:hover { color:#edeff6; background:#1c2734; }
QFrame#segments QPushButton:checked { color:#c4f9e5; background:#284342; border-color:#284342; }
QFrame#segments QPushButton:focus { border-color:#b8caff; }
QFrame#segments QPushButton:disabled { color:#566275; background:transparent; }
QComboBox QAbstractItemView::item:selected, QListWidget::item:selected,
QMenu::item:selected { background:#315052; color:#cbfff0; }
QCheckBox { spacing:9px; }
QCheckBox::indicator { width:16px; height:16px; border-radius:5px; border:1px solid #61718a; background:#151d29; }
QCheckBox::indicator:checked { background:#79dcbc; border-color:#79dcbc; }
QCheckBox::indicator:focus { border:2px solid #b8caff; }
QSlider::groove:horizontal { border:none; height:5px; background:#344255; border-radius:2px; }
QSlider::sub-page:horizontal { background:#70cfb2; border-radius:2px; }
QSlider::handle:horizontal { background:#acf1d7; width:15px; margin:-5px 0; border-radius:7px; }
QSlider::handle:horizontal:focus { background:white; }
QSlider::sub-page:horizontal:disabled, QSlider::handle:horizontal:disabled { background:#4c5766; }
QScrollBar:vertical { border:0; background:transparent; width:8px; margin:1px; }
QScrollBar::handle:vertical { background:#455367; min-height:35px; border-radius:3px; }
QScrollBar::add-line:vertical, QScrollBar::sub-line:vertical { height:0; }
QScrollBar::add-page:vertical, QScrollBar::sub-page:vertical { background:none; }
QScrollBar:horizontal { border:0; background:transparent; height:8px; margin:1px; }
QScrollBar::handle:horizontal { background:#455367; min-width:35px; border-radius:3px; }
QScrollBar::add-line:horizontal, QScrollBar::sub-line:horizontal { width:0; }
QScrollBar::add-page:horizontal, QScrollBar::sub-page:horizontal { background:none; }
"""


def pen(color, width=1.5):
    return QPen(QColor(color), width, Qt.SolidLine, Qt.RoundCap, Qt.RoundJoin)


def chevron(painter, x, y, direction=1):
    painter.setRenderHint(QPainter.Antialiasing)
    painter.setPen(pen(MUTED, 1.45))
    painter.drawLine(x-3, y-direction, x, y+2*direction)
    painter.drawLine(x, y+2*direction, x+3, y-direction)


def font(px=15, weight=400, spacing=0, face=FACE):
    value = QFont(face)
    value.setPixelSize(px)
    value.setWeight(QFont.Weight(weight))
    if spacing:
        value.setLetterSpacing(QFont.AbsoluteSpacing, spacing)
    return value


def label(text="", size=15, color=INK, weight=400, *, wrap=False, spacing=0):
    result = QLabel(str(text))
    result.setTextFormat(Qt.PlainText)
    result.setFont(font(size, weight, spacing))
    result.setStyleSheet(f"background:transparent; color:{color}")
    result.setWordWrap(wrap)
    if wrap:
        result.setMinimumWidth(1)
        result.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
    return result


class Elided(QLabel):
    """One line that shortens itself with an ellipsis and never forces its pane wider."""

    def __init__(self, text="", size=13, color=INK, weight=400, mode=Qt.ElideMiddle):
        super().__init__()
        self.full, self.mode, self.tint, self.least = "", mode, color, 28
        self.setFont(font(size, weight))
        self.setSizePolicy(QSizePolicy.Preferred, QSizePolicy.Preferred)
        self.setText(text)

    def setText(self, text):
        self.full = str(text)
        self.setAccessibleName(self.full)
        self.updateGeometry()
        self.update()

    def text(self):
        return self.full

    def paint(self, color):
        self.tint = color
        self.update()

    def sizeHint(self):
        metrics = self.fontMetrics()
        return QSize(metrics.horizontalAdvance(self.full) + 2, metrics.height() + 2)

    def minimumSizeHint(self):
        return QSize(min(self.least, self.sizeHint().width()), self.sizeHint().height())

    def paintEvent(self, event):
        with QPainter(self) as painter:
            painter.setFont(self.font())
            painter.setPen(QColor(self.tint))
            words = self.fontMetrics().elidedText(self.full, self.mode, self.width())
            painter.drawText(self.rect(), int(self.alignment() | Qt.AlignVCenter), words)


def keys(hint):
    """A footer hint for a face in which every space is as wide as a letter.

    Hints separate their groups with runs of spaces. Keep one space inside a group and three between.
    """
    groups = re.split(r" {4,}", hint)
    if len(groups) < 2:
        return hint
    return "   ".join(" ".join(group.split()) for group in groups)


def note(text="", color=MUTED):
    return label(text, 14, color, wrap=True)


def caption(text):
    return label(text.upper(), 11, MUTED, 600, spacing=1.35)


def box(parent=None, *, vertical=False, gap=8, margin=0):
    value = (QVBoxLayout if vertical else QHBoxLayout)(parent)
    value.setContentsMargins(*((margin,) * 4 if isinstance(margin, int) else margin))
    value.setSpacing(gap)
    return value


def line(*items, gap=8):
    layout = box(gap=gap)
    for item in items:
        if item is None:
            layout.addStretch()
        elif isinstance(item, tuple):
            layout.addWidget(*item)
        elif isinstance(item, (QVBoxLayout, QHBoxLayout)):
            layout.addLayout(item)
        else:
            layout.addWidget(item)
    return layout


def panel(layout, margin=16, gap=10):
    frame = QFrame()
    frame.setObjectName("panel")
    layout.addWidget(frame)
    return box(frame, vertical=True, gap=gap, margin=margin)


def rule():
    bar = QFrame()
    bar.setObjectName("rule")
    bar.setFixedHeight(1)
    return bar


def chip(text, color=MINT, fill="#1d3a33"):
    """A state, never a control. It has no border, so it cannot pass for a button."""
    result = label(text, 12, color, 500)
    result.setStyleSheet(f"background:{fill}; color:{color}; border-radius:9px; padding:2px 9px;")
    result.setSizePolicy(QSizePolicy.Fixed, QSizePolicy.Fixed)
    return result


@lru_cache(maxsize=128)
def glyph_icon(name, color=MUTED, size=18):
    """A Nerd Font symbol as an icon for trees, lists and menus."""
    pixmap = QPixmap(size * 2, size * 2)
    pixmap.setDevicePixelRatio(2)
    pixmap.fill(Qt.transparent)
    painter = QPainter(pixmap)
    painter.setRenderHint(QPainter.TextAntialiasing)
    painter.setPen(QColor(color))
    painter.setFont(font(round(size * .86)))
    painter.drawText(QRectF(0, 0, size, size), Qt.AlignCenter, GLYPHS[name])
    painter.end()
    return QIcon(pixmap)


class Button(QPushButton):
    def __init__(self, title, callback=None, style="", *, name=None):
        super().__init__(title)
        self.setObjectName(style)
        self.setAccessibleName(name or title)
        self.setAutoDefault(False)
        self.setCursor(Qt.PointingHandCursor)
        self.setFont(font(14, 500))
        if callback:
            self.clicked.connect(lambda: callback())

    def keyPressEvent(self, event):
        if event.key() in (Qt.Key_Return, Qt.Key_Enter):
            self.click()
        elif event.key() in (Qt.Key_Down, Qt.Key_Up):
            self.focusNextPrevChild(event.key() == Qt.Key_Down)
        else:
            super().keyPressEvent(event)


class PanelButton(Button):
    """Shows or hides the panel on one side. It is drawn as a window with that side ruled off."""

    def __init__(self, side, keys_, callback):
        super().__init__("", callback, "link", name=f"Hide the {side} panel")
        self.side, self.keys = side, keys_
        self.setFixedSize(32, 30)
        self.setStyleSheet("padding:0")

    def show_state(self, shown):
        """`shown` is None where this page has nothing on that side."""
        name = f"{'Hide' if shown else 'Show'} the {self.side} panel"
        self.setAccessibleName(name)
        self.setToolTip(f"{name}   {self.keys}")
        self.setEnabled(shown is not None)

    def paintEvent(self, event):
        super().paintEvent(event)
        with QPainter(self) as painter:
            painter.setRenderHint(QPainter.Antialiasing)
            painter.setPen(QPen(QColor(MUTED if self.isEnabled() else "#4a5a70"), 1.5))
            frame = QRectF((self.width() - 18) / 2, (self.height() - 15) / 2, 18, 15)
            painter.drawRoundedRect(frame, 3.5, 3.5)
            rule_ = frame.left() + 6 if self.side == "left" else frame.right() - 6
            painter.drawLine(QPointF(rule_, frame.top()), QPointF(rule_, frame.bottom()))


class Choice(QComboBox):
    def __init__(self, name):
        super().__init__()
        self.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Fixed)
        self.setAccessibleName(name)
        self.setMinimumContentsLength(1)
        self.setSizeAdjustPolicy(QComboBox.AdjustToMinimumContentsLengthWithIcon)
        self.setCursor(Qt.PointingHandCursor)
        self.setFocusPolicy(Qt.StrongFocus)

    def fill(self, rows, value=None):
        self.blockSignals(True)
        self.clear()
        for title, key in rows:
            self.addItem(title, key)
        self.setCurrentIndex(max(0, self.findData(value)))
        self.blockSignals(False)

    def wheelEvent(self, event):
        # Scrolling a settings page should not change providers.
        event.ignore()

    def paintEvent(self, event):
        super().paintEvent(event)
        painter = QPainter(self)
        chevron(painter, self.width()-15, self.height()//2)
        painter.end()

    def keyPressEvent(self, event):
        if event.key() in (Qt.Key_Enter, Qt.Key_Return):
            self.showPopup()
        else:
            super().keyPressEvent(event)


class Segmented(QFrame):
    """Mutually exclusive views of one thing. Every segment has the same width."""
    chosen = Signal(str)

    def __init__(self, options, name):
        super().__init__()
        self.setObjectName("segments")
        self.setAccessibleName(name)
        self.setSizePolicy(QSizePolicy.Preferred, QSizePolicy.Fixed)
        row = box(self, gap=2, margin=2)
        self.buttons = {}
        for key, title in options:
            button = self.buttons[key] = Button(title, lambda key=key: self.pick(key), name=f"{name} · {title}")
            button.setCheckable(True)
            button.setFont(font(13, 500))
            button.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Fixed)
            row.addWidget(button, 1)
        self.key = options[0][0]
        self.show_choice(self.key)

    def show_choice(self, key):
        """Follow a change made elsewhere, without announcing it."""
        self.key = key
        for name, button in self.buttons.items():
            button.setChecked(name == key)

    def pick(self, key):
        self.show_choice(key)
        self.chosen.emit(key)
