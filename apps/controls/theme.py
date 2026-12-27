"""Shared colors and small, keyboard-accessible controls for the Qt menu."""
from PySide6.QtCore import Qt
from PySide6.QtGui import QColor, QFont, QPen, QPainter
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

STYLE = """
QDialog#shell { background:#141820; border:1px solid #354153; }
QWidget { color:#edeff6; selection-background-color:#315a57; selection-color:#fbffff; }
QScrollArea, QStackedWidget, QWidget#page, QScrollArea > QWidget > QWidget { background:transparent; border:none; }
QFrame#panel { background:#1d2532; border:1px solid #303e52; border-radius:14px; }
QFrame#rule { background:#303948; border:0; }
QLineEdit, QComboBox, QSpinBox, QPlainTextEdit, QTextEdit, QListWidget {
    background:#191f29; border:1px solid #354254; border-radius:8px; padding:8px 10px;
}
QLineEdit:focus, QComboBox:focus, QSpinBox:focus, QPlainTextEdit:focus,
QTextEdit:focus, QListWidget:focus { border:1px solid #6caa9d; }
QPushButton, QToolButton {
    background:#283444; border:1px solid #3a485b; border-radius:8px; padding:6px 12px;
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
"""


def pen(color, width=1.5):
    return QPen(QColor(color), width, Qt.SolidLine, Qt.RoundCap, Qt.RoundJoin)


def chevron(painter, x, y, direction=1):
    painter.setRenderHint(QPainter.Antialiasing)
    painter.setPen(pen(MUTED, 1.45))
    painter.drawLine(x-3, y-direction, x, y+2*direction)
    painter.drawLine(x, y+2*direction, x+3, y-direction)


def font(px=15, weight=400, spacing=0, face="Fira Sans"):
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
