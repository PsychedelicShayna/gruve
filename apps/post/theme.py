"""Colors, fonts and the style sheet of the post-processor editor. The same night blue, mint and
periwinkle as the GRUVE menu, so the two look like one program."""
from PySide6.QtCore import QPoint
from PySide6.QtGui import QColor, QFont, QFontDatabase, QGuiApplication

GROUND = '#11151c'   # Behind everything, and the canvas.
PANEL = '#171c25'
RAISED = '#1d2532'   # A node, a card.
EDGE = '#303e52'     # Borders.
WIRE = '#56677f'     # An edge that has carried nothing yet.
INK = '#edeff6'
MUTED = '#9fadbf'
FAINT = '#66748a'
MINT = '#82e6c1'
SKY = '#b8caff'
GOLD = '#ffda80'
RED = '#ff9e97'
VIOLET = '#c9a8ff'
AQUA = '#8fd8f2'

# The stripe on a node says what kind of thing it does.
KINDS = {
    'python': ('#e4e8f2', 'your Python'),
    'text': (SKY, 'changes the text'),
    'model': (VIOLET, 'asks a model'),
    'decide': (GOLD, 'chooses the way'),
    'effect': (MINT, 'does something'),
    'graph': (AQUA, 'a graph inside'),
}
# How a node or an edge looks after a run.
STATES = {
    'waiting': FAINT, 'running': SKY, 'done': MINT, 'nothing': MUTED, 'skipped': FAINT,
    'cancelled': GOLD, 'failed': RED,
}


def color(value, alpha=255):
    made = QColor(value)
    made.setAlpha(alpha)
    return made


_families = {}


def _family(wanted, fallback):
    key = tuple(wanted)
    if key not in _families:
        known = set(QFontDatabase.families())
        _families[key] = next((name for name in wanted if name in known), fallback)
    return _families[key]


def font(px=14, weight=400):
    made = QFont(_family(('Fira Sans', 'Inter', 'Noto Sans'), 'sans-serif'))
    made.setPixelSize(px)
    made.setWeight(QFont.Weight(weight))
    return made


def mono(px=13, weight=400):
    made = QFont(_family(('FiraCode Nerd Font Mono', 'Fira Code', 'JetBrains Mono', 'DejaVu Sans Mono'), 'monospace'))
    made.setPixelSize(px)
    made.setWeight(QFont.Weight(weight))
    made.setStyleHint(QFont.StyleHint.Monospace)
    return made


def submenu(menu, title):
    """A menu inside a menu. It is given its parent here: one made by addMenu(title) alone is deleted
    as soon as Python lets go of it, and its entry goes with it."""
    from PySide6.QtWidgets import QMenu
    inner = QMenu(title, menu)
    menu.addMenu(inner)
    return inner


def place_on_screen(widget, x, y):
    """Move a popup to a point, as near as the edges of its screen allow."""
    widget.adjustSize()
    screen = QGuiApplication.screenAt(QPoint(int(x), int(y))) or QGuiApplication.primaryScreen()
    area = screen.availableGeometry()
    widget.move(max(area.left() + 6, min(int(x), area.right() - widget.width() - 6)),
                max(area.top() + 6, min(int(y), area.bottom() - widget.height() - 6)))


STYLE = f"""
QWidget {{ color:{INK}; background:{GROUND}; selection-background-color:#2f5a57; selection-color:#fbffff; }}
QWidget#bar {{ background:{PANEL}; border-bottom:1px solid {EDGE}; }}
QWidget#side, QWidget#right, QWidget#trying {{ background:{PANEL}; }}
QLabel {{ background:transparent; }}
QPushButton, QComboBox, QMenu, QToolTip, QCheckBox, QInputDialog QLabel, QInputDialog QLineEdit {{ font-size:13px; }}
QPushButton#primary {{ font-size:14px; }}
QLabel#caption {{ color:{FAINT}; letter-spacing:1.3px; }}
QLabel#muted {{ color:{MUTED}; }}
QLabel#crumb {{ color:{MUTED}; }}
QLabel#problem {{ color:{RED}; background:#2a1d24; border:1px solid #5d343b; border-radius:8px; padding:6px 10px; }}
QLabel#notice {{ color:{GOLD}; background:#2a2618; border:1px solid #5a4d25; border-radius:8px; padding:6px 10px; }}
QLabel#card {{ color:{INK}; background:{RAISED}; border:1px solid {EDGE}; border-radius:10px; padding:10px 12px; }}
QSplitter::handle {{ background:{EDGE}; }}
QSplitter::handle:horizontal {{ width:1px; }}
QSplitter::handle:vertical {{ height:1px; }}
QTreeWidget, QListWidget, QPlainTextEdit, QLineEdit {{
    background:{GROUND}; border:1px solid {EDGE}; border-radius:8px; padding:4px;
}}
QTreeWidget, QListWidget {{ outline:0; }}
QTreeWidget:focus, QListWidget:focus, QPlainTextEdit:focus, QLineEdit:focus {{ border:1px solid #5d9c8f; }}
QTreeWidget::item, QListWidget::item {{ padding:4px 6px; border-radius:6px; }}
QTreeWidget::item:hover, QListWidget::item:hover {{ background:#1c2430; }}
QTreeWidget::item:selected, QListWidget::item:selected {{ background:#25404a; color:#d6fff2; }}
QTreeWidget::branch {{ background:transparent; }}
QLineEdit {{ padding:6px 9px; }}
QPushButton {{
    background:#263142; border:1px solid #394759; border-radius:8px; padding:6px 13px; color:{INK};
}}
QPushButton:hover {{ background:#30405a; }}
QPushButton:focus {{ border:1px solid {SKY}; }}
QPushButton:disabled {{ color:{FAINT}; background:#1b212c; border-color:#283140; }}
QPushButton#primary {{ color:#10281f; background:{MINT}; border-color:{MINT}; font-weight:600; }}
QPushButton#primary:hover {{ background:#a9f3d7; }}
QPushButton#primary:disabled {{ color:#4d6a60; background:#24403a; border-color:#24403a; }}
QPushButton#quiet {{ background:transparent; border-color:transparent; color:{SKY}; padding:4px 8px; }}
QPushButton#quiet:hover {{ background:#1f2a37; }}
QPushButton#gate {{ padding:4px 10px; border-radius:7px; }}
QPushButton#gate:checked {{ color:#10281f; background:{GOLD}; border-color:{GOLD}; font-weight:600; }}
QPushButton#inuse:checked {{ color:{MINT}; background:#1d3a36; border:1px solid #4b9682; }}
QMenu {{ background:{RAISED}; border:1px solid #414f61; border-radius:8px; padding:5px; }}
QMenu::item {{ padding:6px 22px 6px 12px; border-radius:5px; }}
QMenu::item:selected {{ background:#2c4a4e; color:#d6fff2; }}
QMenu::item:disabled {{ color:{FAINT}; }}
QMenu::separator {{ height:1px; background:{EDGE}; margin:5px 8px; }}
QToolTip {{ background:{RAISED}; color:{INK}; border:1px solid #414f61; padding:5px 8px; }}
QScrollBar:vertical {{ border:0; background:transparent; width:9px; margin:2px; }}
QScrollBar::handle:vertical {{ background:#3b4a5f; min-height:30px; border-radius:3px; }}
QScrollBar:horizontal {{ border:0; background:transparent; height:9px; margin:2px; }}
QScrollBar::handle:horizontal {{ background:#3b4a5f; min-width:30px; border-radius:3px; }}
QScrollBar::add-line, QScrollBar::sub-line {{ width:0; height:0; }}
QScrollBar::add-page, QScrollBar::sub-page {{ background:none; }}
QComboBox {{ background:{GROUND}; border:1px solid {EDGE}; border-radius:8px; padding:5px 9px; combobox-popup:0; }}
QComboBox QAbstractItemView {{ background:{RAISED}; border:1px solid #414f61; selection-background-color:#2c4a4e;
    outline:0; padding:3px; }}
QComboBox::drop-down {{ border:0; width:24px; }}
QComboBox::down-arrow {{ image:none; width:0; height:0; margin-right:10px; border-left:4px solid transparent;
    border-right:4px solid transparent; border-top:5px solid {MUTED}; }}
QCheckBox {{ spacing:8px; background:transparent; }}
QCheckBox::indicator {{ width:15px; height:15px; border-radius:4px; border:1px solid #61718a; background:{GROUND}; }}
QCheckBox::indicator:checked {{ background:{MINT}; border-color:{MINT}; }}
"""
