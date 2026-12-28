"""Colors, fonts and small drawings that everything in the window shares.

Each color means one thing: mint is words on their way, sky is a name, gold is a rule or a choice
that someone made, and red is a problem. None of them says anything that is not also written.
"""
import math

from PySide6.QtCore import QPointF, QRectF, Qt
from PySide6.QtGui import QColor, QFont, QFontDatabase, QFontMetricsF, QPainterPath, QPen

BACK, GRID = '#0f141c', '#202a39'
CARD, CARD_TOP, INSET, LINE = '#19212d', '#212c3b', '#111822', '#3a4a62'
INK, MUTED, FAINT = '#edeff6', '#a9b8cc', '#7889a1'
MINT, SKY, GOLD, RED = '#82e6c1', '#b8caff', '#ffda80', '#ff9e97'
WIRE = '#6d80a5'

CODES = 'Fira Code', 'FiraCode Nerd Font', 'JetBrains Mono', 'Fira Mono', 'Noto Sans Mono'
CODE = ', '.join(f"'{name}'" for name in CODES)

STYLE = f'''
QWidget {{ color: {INK}; selection-background-color: #315a57; }}
QWidget#window, QSplitter {{ background: {BACK}; }}
QWidget#side, QWidget#bench, QWidget#bar {{ background: #141b25; }}
QSplitter::handle {{ background: #26313f; }}
QTreeWidget, QTextBrowser, QPlainTextEdit, QScrollArea, QListWidget {{ background: transparent;
    border: 0; outline: 0; }}
QTreeWidget::item {{ padding: 3px 0; border-radius: 5px; }}
QTreeWidget::item:hover, QListWidget::item:hover {{ background: #1f2a38; }}
QTreeWidget::item:selected, QListWidget::item:selected {{ background: #29394e; color: #ffffff; }}
QTreeWidget {{ selection-background-color: transparent; }}
QTreeWidget::branch {{ background: transparent; }}
QPlainTextEdit#say, QPlainTextEdit#code, QLineEdit {{ background: {INSET}; border: 1px solid #33425a;
    border-radius: 8px; padding: 6px 9px; }}
QPlainTextEdit#say:focus, QPlainTextEdit#code:focus, QLineEdit:focus {{ border-color: {SKY}; }}
QLineEdit:disabled {{ color: #56657b; border-color: #26313f; }}
QPushButton, QToolButton {{ background: #263243; border: 1px solid #3a485b; border-radius: 8px; padding: 6px 12px; }}
QPushButton:hover, QToolButton:hover {{ background: #324359; }}
QPushButton:focus, QToolButton:focus {{ border-color: {SKY}; }}
QPushButton:disabled, QToolButton:disabled {{ color: #6d7c91; background: #1a232f; border-color: #283344; }}
QPushButton#go {{ background: {MINT}; border-color: {MINT}; color: #10291f; font-weight: 600; }}
QPushButton#go:hover {{ background: #a6f2d6; }}
QPushButton#go:focus {{ border: 2px solid #ffffff; }}
QPushButton#quiet, QToolButton#quiet {{ background: transparent; border-color: transparent; color: {SKY};
    padding: 4px 8px; }}
QPushButton#quiet:hover, QToolButton#quiet:hover {{ background: #1f2a38; }}
QPushButton#quiet:focus, QToolButton#quiet:focus {{ border-color: {SKY}; }}
QDoubleSpinBox {{ background: {INSET}; border: 1px solid #33425a; border-radius: 7px; padding: 4px 6px; }}
QDoubleSpinBox:focus {{ border-color: {SKY}; }} QDoubleSpinBox:disabled {{ color: #6d7c91; }}
QDoubleSpinBox::up-button, QDoubleSpinBox::down-button {{ width: 0; }}
QCheckBox {{ spacing: 8px; }}
QCheckBox::indicator {{ width: 14px; height: 14px; border: 1px solid #55678a; border-radius: 4px;
    background: {INSET}; }}
QCheckBox::indicator:checked {{ background: {MINT}; border-color: {MINT}; }}
QCheckBox:focus {{ color: #ffffff; }} QCheckBox::indicator:focus {{ border-color: {SKY}; }}
QPushButton#quiet:disabled, QToolButton#quiet:disabled {{ color: #56657b; }}
QToolButton::menu-indicator {{ image: none; width: 0; }}
QPushButton:checked {{ background: #1e3b3b; border-color: #4b9682; color: #aef5dc; }}
QFrame#card {{ background: #1b2432; border: 1px solid #44566f; border-radius: 12px; }}
QPushButton, QToolButton, QTreeWidget, QTextBrowser, QLineEdit, QCheckBox, QDoubleSpinBox, QPlainTextEdit#say,
QListWidget, QMenu, QToolTip {{ font-family: "Fira Sans"; font-size: 14px; }}
QLabel {{ font-family: "Fira Sans"; font-size: 14px; }}
QLabel#code, QLineEdit#code, QPlainTextEdit#code {{ font-family: {CODE}; font-size: 13px; }}
QMenu {{ background: #1b2432; border: 1px solid #44566f; padding: 5px; }}
QMenu::item {{ padding: 6px 18px; border-radius: 5px; }}
QMenu::item:selected {{ background: #2c3d53; }}
QMenu::item:disabled {{ color: #6d7c91; }}
QMenu::separator {{ height: 1px; background: #33425a; margin: 4px 8px; }}
QToolTip {{ background: #1b2432; color: {INK}; border: 1px solid #44566f; padding: 5px; }}
QScrollBar:vertical {{ width: 8px; background: transparent; }}
QScrollBar:horizontal {{ height: 8px; background: transparent; }}
QScrollBar::handle {{ background: #3a485b; border-radius: 4px; min-height: 28px; min-width: 28px; }}
QScrollBar::add-line, QScrollBar::sub-line {{ width: 0; height: 0; }}
QScrollBar::add-page, QScrollBar::sub-page {{ background: none; }}
'''


def color(name, alpha=1.0):
    made = QColor(name)
    made.setAlphaF(alpha)
    return made


def pen(name, width=1.4, alpha=1.0, style=Qt.SolidLine):
    return QPen(color(name, alpha), width, style, Qt.RoundCap, Qt.RoundJoin)


def sans(size=14, weight=400, italic=False):
    font = QFont('Fira Sans')
    font.setPixelSize(size)
    font.setWeight(QFont.Weight(weight))
    font.setItalic(italic)
    return font


_mono = []


def mono(size=13, weight=400):
    if not _mono:
        have = set(QFontDatabase.families())
        _mono.append(next((name for name in CODES if name in have),
                          QFontDatabase.systemFont(QFontDatabase.FixedFont).family()))
    font = QFont(_mono[0])
    font.setPixelSize(size)
    font.setWeight(QFont.Weight(weight))
    return font


def width_of(text, font):
    return QFontMetricsF(font).horizontalAdvance(text)


def shorten(text, font, width):
    return QFontMetricsF(font).elidedText(' '.join(text.split()), Qt.ElideRight, width)


def break_lines(text, font, width, most):
    """The first lines of a text at this width. The last one says that there is more."""
    metrics, words = QFontMetricsF(font), text.split()
    lines, line = [], ''
    while words:
        longer = f'{line} {words[0]}'.strip()
        if line and metrics.horizontalAdvance(longer) > width:
            if len(lines) == most - 1:
                return [*lines, metrics.elidedText(' '.join([line, *words]), Qt.ElideRight, width)]
            lines.append(line)
            line = ''
        else:
            line = longer
            words.pop(0)
    return [*lines, metrics.elidedText(line, Qt.ElideRight, width)] if line else lines


def bend(start, end):
    """The way of a wire. It always leaves to the right and arrives from the left, also when it goes back."""
    path = QPainterPath(start)
    away = end.x() - start.x()
    pull = max(36, min(150, abs(away) * .5 + abs(end.y() - start.y()) * .12)) if away > 0 else min(220, 90 - away * .4)
    path.cubicTo(start + QPointF(pull, 0), end - QPointF(pull, 0), end)
    return path


def bend_around(start, end, left, right, y):
    """The way of a wire that goes past something: along a lane at this height, between left and right."""
    path = QPainterPath(start)
    for one, other in (start, QPointF(left, y)), (QPointF(right, y), end):
        if path.currentPosition() != one:
            path.lineTo(one)
        pull = max(20, abs(other.x() - one.x()) * .5)
        path.cubicTo(one + QPointF(pull, 0), other - QPointF(pull, 0), other)
    return path


def draw_ring(painter, point, name=WIRE, *, filled=False, size=5.0, back=BACK):
    painter.setPen(pen(name, 1.8))
    painter.setBrush(color(name) if filled else color(back))
    painter.drawEllipse(point, size, size)


def draw_wave(painter, rect, name=MINT, heights=(.25, .5, .9, .6, 1, .45, .7, .3)):
    painter.setPen(pen(name, 2))
    step = rect.width() / len(heights)
    for place, height in enumerate(heights):
        x, half = rect.left() + step * (place + .5), rect.height() / 2 * height
        painter.drawLine(QPointF(x, rect.center().y() - half), QPointF(x, rect.center().y() + half))


def draw_glyph(painter, kind, rect, name=MUTED, width=1.6):
    """Small signs, drawn on a field of 16 by 16. Rules are pictures of what happens to the wires."""
    painter.save()
    painter.translate(rect.topLeft())
    painter.scale(rect.width() / 16, rect.height() / 16)
    painter.setPen(pen(name, width))
    painter.setBrush(Qt.NoBrush)

    def line(*points):
        for (x, y), (to_x, to_y) in zip(points, points[1:]):
            painter.drawLine(QPointF(x, y), QPointF(to_x, to_y))

    def dot(x, y, size=1.7):
        painter.setBrush(color(name))
        painter.drawEllipse(QPointF(x, y), size, size)
        painter.setBrush(Qt.NoBrush)

    if kind == 'first':  # One gets through, the others end.
        line((1, 8), (15, 8)), line((11, 4.5), (15, 8), (11, 11.5))
        line((1, 3), (5, 3)), line((1, 13), (5, 13))
    elif kind == 'prefer':  # From the top, one step at a time.
        line((2, 3), (6, 3), (6, 8), (10, 8), (10, 13), (14, 13))
    elif kind == 'every':  # All of them become one.
        line((1, 3), (6, 3), (9, 8)), line((1, 8), (15, 8)), line((1, 13), (6, 13), (9, 8))
    elif kind == 'queue':  # One behind the other.
        dot(3, 8), dot(8, 8), dot(13, 8)
        line((1, 13), (15, 13))
    elif kind == 'each':  # Side by side.
        for y in 3, 8, 13:
            line((1, y), (9, y)), dot(13, y)
    elif kind == 'within':
        painter.drawEllipse(QRectF(2, 2, 12, 12)), line((8, 4.5), (8, 8), (10.5, 9.5))
    elif kind == 'folder':
        line((1.5, 13), (1.5, 3.5), (6, 3.5), (7.5, 5.5), (14.5, 5.5), (14.5, 13), (1.5, 13))
    elif kind == 'file':
        line((3, 1.5), (9.5, 1.5), (13, 5), (13, 14.5), (3, 14.5), (3, 1.5)), line((9.5, 1.5), (9.5, 5), (13, 5))
    elif kind == 'text':
        line((3, 1.5), (13, 1.5), (13, 14.5), (3, 14.5), (3, 1.5))
        line((5.5, 5), (10.5, 5)), line((5.5, 8), (10.5, 8)), line((5.5, 11), (8.5, 11))
    elif kind == 'node':
        painter.drawRoundedRect(QRectF(3.5, 4, 9, 8), 2, 2), line((.5, 8), (3.5, 8)), line((12.5, 8), (15.5, 8))
    elif kind == 'circuit':  # A chip with its legs: nodes inside of a node.
        painter.drawRoundedRect(QRectF(3, 3, 10, 10), 2, 2), painter.drawRoundedRect(QRectF(6, 6, 4, 4), 1, 1)
        for place in 5.5, 10.5:
            line((.5, place), (3, place)), line((13, place), (15.5, place))
    elif kind == 'class':
        line((8, 1.5), (14, 5), (14, 11), (8, 14.5), (2, 11), (2, 5), (8, 1.5))
    elif kind == 'function':
        line((10.5, 2.5), (8.5, 2.5), (7, 12.5), (5, 13.5)), line((5, 7), (11, 7))
    elif kind == 'act':  # Out into the world.
        line((2, 8), (10, 8)), line((7, 5), (10, 8), (7, 11)), line((13.5, 3), (13.5, 13))
    elif kind == 'library':
        for x in 3, 7, 11:
            painter.drawRect(QRectF(x - 1.2, 2.5, 2.8, 11))
    elif kind == 'done':
        line((3, 8.5), (6.5, 12), (13, 4))
    elif kind == 'stop':
        line((4, 4), (12, 12)), line((12, 4), (4, 12))
    elif kind == 'play':
        painter.setBrush(color(name))
        painter.drawPolygon([QPointF(4, 2.5), QPointF(13, 8), QPointF(4, 13.5)])
    painter.restore()


def draw_orb(painter, center, size, turn=0.0):
    """The planet with its wave, as in the menu."""
    from PySide6.QtGui import QRadialGradient
    painter.save()
    painter.translate(center)
    painter.scale(size / 27, size / 27)
    painter.rotate(-24)
    orbit = QRectF(-26, -9, 52, 18)
    painter.setPen(pen('#62858f', 1.2))
    painter.setBrush(Qt.NoBrush)
    painter.drawEllipse(orbit)
    painter.rotate(24)
    gradient = QRadialGradient(-8, -13, 42)
    for place, name in (0, '#eefef8'), (.18, '#a1f6de'), (.49, '#65d9c8'), (.77, '#7a9afa'), (1, '#6b5396'):
        gradient.setColorAt(place, QColor(name))
    painter.setPen(Qt.NoPen)
    painter.setBrush(gradient)
    painter.drawEllipse(QPointF(0, 0), 21, 21)
    painter.setPen(pen('#142532', 2.4))
    for place, height in enumerate((3, 6, 12, 7, 16, 9, 5, 9, 3)):
        x = (place - 4) * 3.8
        painter.drawLine(QPointF(x, -height * .8), QPointF(x, height * .8))
    painter.rotate(-24)
    painter.setBrush(Qt.NoBrush)
    painter.setPen(pen('#caf8f6', 1.6))
    painter.drawArc(orbit, 179 * 16, 182 * 16)
    angle = math.tau * turn
    painter.setPen(Qt.NoPen)
    painter.setBrush(QColor('#ffffff'))
    painter.drawEllipse(QPointF(math.cos(angle) * 25.5, math.sin(angle) * 9), 2.2, 2.2)
    painter.restore()
