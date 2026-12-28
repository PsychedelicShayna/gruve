"""Colors, fonts and small controls of the editor, on top of those that all GRUVE windows share."""
from PySide6.QtCore import Qt
from PySide6.QtGui import QFont
from PySide6.QtWidgets import QLabel, QPushButton, QSizePolicy

from gruve.apps.controls import theme
from gruve.apps.controls.theme import GOLD, INK, LINE, MINT, MUTED, RED, SKY, box, font, pen  # noqa: F401

VIOLET, GRID, GROUND, CARD, CARD_LIT = "#c5abff", "#222c3a", "#111822", "#1d2532", "#263143"
FAINT = "#728095"

# Object names are for tests and for people who script the window, so the look hangs on a property instead.
STYLE = theme.STYLE + """
QMainWindow, QWidget#root { background:#141820; }
QSplitter::handle { background:#0f141b; }
QLineEdit { padding:5px 9px; }
QLineEdit[look="code"], QPlainTextEdit[look="words"] { background:#151c27; }
QLineEdit[look="bad"] { border:1px solid #a8605f; }
QPushButton { padding:5px 12px; }
QPushButton[look="primary"] { color:#112a25; background:#82e6c1; border-color:#82e6c1; }
QPushButton[look="primary"]:hover { background:#adf4d8; }
QPushButton[look="primary"]:disabled { color:#8994a6; background:#202735; border-color:#2b3442; }
QPushButton[look="used"] { color:#82e6c1; background:#1b302f; border-color:#2f5a52; }
QPushButton[look="used"]:hover { background:#24403f; }
QPushButton[look="flat"] { background:transparent; border-color:transparent; padding:3px 7px; }
QPushButton[look="flat"]:hover { background:#1f2a37; }
QPushButton[look="flat"]:focus { border-color:#4d5f76; }
QTreeWidget, QListWidget, QTableWidget { background:transparent; border:none; padding:0; outline:0; }
QTreeWidget:focus, QListWidget:focus, QTableWidget:focus { border:none; }
QTreeWidget::item { padding:3px 4px; }
QTableWidget::item { padding:3px 4px; }
QTreeWidget::item:hover { background:#1b2430; }
QTreeWidget::item:selected, QTableWidget::item:selected { background:#24403f; color:#dffff5; }
QListWidget::item { padding:4px 8px; }
QFrame[look="popup"] { background:#1b2331; border:1px solid #46566c; border-radius:10px; }
QFrame[look="banner"] { background:#382f22; border:1px solid #6d5a35; border-radius:8px; }
QFrame[look="side"] { background:#171d27; }
QMenu::item { padding:6px 22px 6px 12px; }
QScrollBar:horizontal { border:0; background:transparent; height:8px; margin:1px; }
QScrollBar::handle:horizontal { background:#455367; min-width:35px; border-radius:3px; }
QScrollBar::add-line:horizontal, QScrollBar::sub-line:horizontal { width:0; }
QScrollBar::add-page:horizontal, QScrollBar::sub-page:horizontal { background:none; }
QMenu::item:disabled { color:#6d7a8d; }
QMenu::separator { height:1px; background:#303d4d; margin:4px 8px; }
"""


def mono(px=13, weight=400):
    value = QFont("Fira Code")
    value.setStyleHint(QFont.Monospace)
    value.setFamilies(["Fira Code", "Fira Mono", "DejaVu Sans Mono", "monospace"])
    value.setPixelSize(px)
    value.setWeight(QFont.Weight(weight))
    return value


def name(widget, title):
    """A name for people who cannot see it, and for tests."""
    widget.setObjectName(title)
    widget.setAccessibleName(title)
    return widget


def make_button(title, callback, look="", *, called=None, tip=""):
    button = name(QPushButton(title), called or title)
    button.setProperty("look", look)
    button.setFont(font(13, 500))
    button.setCursor(Qt.PointingHandCursor)
    button.setAutoDefault(False)
    button.setToolTip(tip)
    button.clicked.connect(lambda: callback())
    return button


def make_label(text="", size=13, color=INK, weight=400, *, called=None, wraps=False, is_mono=False):
    label = QLabel(text)
    if called:
        name(label, called)
    label.setTextFormat(Qt.PlainText)
    label.setFont(mono(size, weight) if is_mono else font(size, weight))
    label.setStyleSheet(f"background:transparent; color:{color}")
    label.setWordWrap(wraps)
    if not wraps:  # A long text is cut off instead of making the window wider.
        label.setSizePolicy(QSizePolicy.Ignored, QSizePolicy.Preferred)
    return label


def fit_height(label, width):
    """Give a wrapped text the height that it needs at this width, which a layout around it does not find out."""
    label.setMinimumHeight(label.heightForWidth(width) if label.text() else 0)


def set_look(widget, look):
    """Change the look after the widget has been shown."""
    if widget.property("look") != look:
        widget.setProperty("look", look)
        widget.style().unpolish(widget)
        widget.style().polish(widget)
