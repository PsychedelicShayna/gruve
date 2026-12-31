"""Rows, search and indicators shared by the menu, the pipeline chooser and Studio's home."""
from dataclasses import dataclass, replace
from functools import lru_cache

from PySide6.QtCore import QPointF, QRectF, QSize, Qt, Signal
from PySide6.QtGui import QAccessible, QAccessibleAnnouncementEvent, QColor, QFontMetricsF, QPainter
from PySide6.QtWidgets import (
    QAbstractItemView, QCheckBox, QFrame, QLineEdit, QListWidget, QListWidgetItem, QStyle, QStyledItemDelegate,
)

from .launcher_status import destination, ending, heading, pipeline_name, progress, route
from .theme import GOLD, INK, MINT, MUTED, RED, SKY, box, caption, font, label, pen

face = lru_cache(maxsize=32)(font)


def announce(widget, text):
    """Speak a result without moving the focus."""
    QAccessible.updateAccessibility(QAccessibleAnnouncementEvent(widget, text))


class Search(QLineEdit):
    """Type to filter. Arrows move through the results. Esc clears before it leaves the page."""
    moved = Signal(int)
    chosen = Signal(bool)

    def __init__(self, prompt):
        super().__init__()
        self.setPlaceholderText(prompt)
        self.setAccessibleName(prompt)
        self.setClearButtonEnabled(True)

    def keyPressEvent(self, event):
        key = event.key()
        if key in (Qt.Key_Down, Qt.Key_Up):
            self.moved.emit(1 if key == Qt.Key_Down else -1)
        elif key in (Qt.Key_PageDown, Qt.Key_PageUp):
            self.moved.emit(5 if key == Qt.Key_PageDown else -5)
        elif key in (Qt.Key_Return, Qt.Key_Enter):
            self.chosen.emit(bool(event.modifiers() & Qt.ShiftModifier))
        elif key == Qt.Key_Escape and self.text():
            self.clear()
        else:
            super().keyPressEvent(event)


class Switch(QCheckBox):
    """An on/off setting that is never mixed with a list of folders."""

    def __init__(self, name):
        super().__init__()
        self.setAccessibleName(name)
        self.setCursor(Qt.PointingHandCursor)
        self.setFixedSize(46, 32)
        self.staged = False

    def hitButton(self, position):
        return self.rect().contains(position)

    def paintEvent(self, event):
        p = QPainter(self)
        p.setRenderHint(QPainter.Antialiasing)
        track = QRectF(3, 5, 40, 22)
        p.setPen(pen(GOLD if self.staged else SKY if self.hasFocus() else "#5b6d85", 1.7))
        p.setBrush(QColor("#79dcbc" if self.isChecked() else "#202a39"))
        p.drawRoundedRect(track, 11, 11)
        p.setPen(Qt.NoPen)
        p.setBrush(QColor("#112a25" if self.isChecked() else "#abb9ca"))
        p.drawEllipse(QPointF(track.right() - 11 if self.isChecked() else track.left() + 11, 16), 7, 7)
        p.end()


@dataclass(frozen=True)
class Entry:
    """One saved pipeline or script. `marks` pairs a word with its color."""
    name: str
    steps: str = ""
    end: str = ""
    where: str = ""
    problem: str = ""
    note: str = ""
    terms: str = ""
    folder: bool = True
    command: bool = False
    marks: tuple = ()
    dot: str = ""
    staged: bool = False

    def spoken(self):
        parts = [self.name, *(text for text, _ in self.marks)]
        if self.problem:
            parts.append("Needs attention. " + self.problem)
        else:
            parts += [self.steps.replace("  →  ", ", then "), self.end and "Delivery · " + self.end,
                      self.where and "Words: " + self.where, self.note]
        return ". ".join(filter(None, parts))


def entry(row, delivery):
    """A catalogue row as the list shows it. Unknown programs keep an unknown destination."""
    steps = row["step_info"]
    kind = {"python": "Shared Python script", "action": "Command", "executable": "Program"}.get(row["kind"], "")
    # A step's own problem is more useful than the error that stopped the whole pipeline.
    problem = next(filter(None, row["problems"]), "") or row["error"]
    files = " ".join(item["name"] for item in row["files"])
    plan = dict(action=row["action"], step_info=steps,
                delivery=steps[-1]["name"] if row["action"] and steps else delivery)
    if steps and steps[0]["kind"] in ("graph", "function"):
        kind = "Python graph" if steps[0]["kind"] == "graph" else "Python function"
    if row["folder"] and not row["stages"]:
        problem = ""
    detail = route(steps, row["editing"])
    terms = " ".join((row["name"], files, kind, detail)).casefold()
    if detail == row["name"].rpartition("/")[2] and kind:
        detail, kind = kind, ""
    return Entry(row["name"], detail, "" if problem else ending(plan),
                 "" if problem else destination(steps), problem, kind, terms,
                 row["folder"], row["action"])


class PaintRow(QStyledItemDelegate):
    def sizeHint(self, option, index):
        return QSize(0, 31 if isinstance(index.data(Qt.UserRole), str) else 60)

    def paint(self, p, option, index):
        item = index.data(Qt.UserRole)
        p.save()
        p.setRenderHint(QPainter.Antialiasing)
        area = QRectF(option.rect).adjusted(1, 2, -1, -2)
        if isinstance(item, str):
            write(p, area.adjusted(5, 7, 0, 0), item.upper(), RED if item == ATTENTION else MUTED, 11, 600)
            p.restore()
            return
        quiet = self.parent().off
        p.setOpacity(.55 if quiet else 1)
        selected = bool(option.state & QStyle.State_Selected) and not quiet
        hover = bool(option.state & QStyle.State_MouseOver)
        edge = (GOLD if item.staged else SKY) if selected else "#2b3748"
        p.setPen(pen(edge, 1.7 if selected else 1))
        p.setBrush(QColor("#253143" if selected else "#202a39" if hover else "#1a222e"))
        p.drawRoundedRect(area, 10, 10)
        middle = QPointF(area.left() + 19, area.center().y())
        tone = item.dot or (GOLD if selected and item.staged else "#64748b")
        p.setPen(pen(RED if item.problem else tone, 1.6))
        p.setBrush(QColor(item.dot) if item.dot else Qt.NoBrush)
        p.drawEllipse(middle, 5, 5)
        left, right = area.left() + 37, area.right() - 14
        top, low = area.top() + 7, area.top() + 30
        if item.where or item.note:
            wide = min(185, (right - left) * .34)
            write(p, QRectF(right - wide, top, wide, 21), item.where, INK if item.where else MUTED, 13, 500, Qt.AlignRight)
            write(p, QRectF(right - wide, low, wide, 20), item.note, MUTED, 12, 400, Qt.AlignRight)
            right -= wide + 12
        badges = sum(badge_width(text) + 7 for text, _ in item.marks)
        used = write(p, QRectF(left, top, max(40, right - left - badges - 6), 21),
                     pipeline_name(item.name), INK, 16, 500)
        x = left + used + 10
        for text, color in item.marks:
            x += badge(p, x, top + 1, text, color) + 7
        if item.problem:
            write(p, QRectF(left, low, right - left, 20), item.problem, RED, 13)
        else:
            space = QFontMetricsF(face(13, 500)).horizontalAdvance(item.end) + 36 if item.end else 0
            used = write(p, QRectF(left, low, max(40, right - left - space), 20), item.steps, MUTED, 13)
            if item.end:
                color = GOLD if item.command else SKY
                branch(p, left + used + 12, low + 10, color)
                write(p, QRectF(left + used + 34, low, max(1, right - left - used - 34), 20), item.end, color, 13, 500)
        p.restore()


ATTENTION = "Needs attention"


def branch(p, x, y, color):
    """The timeline's last bend. Delivery follows the steps and is not one of them."""
    p.setPen(pen(color, 1.5))
    p.drawPolyline([QPointF(x, y - 7), QPointF(x, y + 1), QPointF(x + 14, y + 1)])
    p.drawPolyline([QPointF(x + 10.5, y - 2.5), QPointF(x + 14, y + 1), QPointF(x + 10.5, y + 4.5)])


def write(p, rect, text, color, size, weight=400, align=Qt.AlignLeft):
    p.setFont(face(size, weight))
    p.setPen(QColor(color))
    shown = p.fontMetrics().elidedText(text, Qt.ElideRight, max(1, int(rect.width())))
    p.drawText(rect, align | Qt.AlignVCenter, shown)
    return QFontMetricsF(face(size, weight)).horizontalAdvance(shown)


def badge_width(text):
    return QFontMetricsF(face(12, 500)).horizontalAdvance(text) + 16


def badge(p, x, y, text, color):
    area = QRectF(x, y, badge_width(text), 19)
    tone = QColor(color)
    p.setPen(pen(color, 1))
    tone.setAlpha(34)
    p.setBrush(tone)
    p.drawRoundedRect(area, 9.5, 9.5)
    write(p, area.adjusted(8, 0, -6, 0), text, color, 12, 500)
    return area.width()


class Rows(QListWidget):
    """Enter and Shift+Enter belong to the page. Space only selects."""
    chosen = Signal(bool)
    off = False

    def __init__(self, name):
        super().__init__()
        self.setAccessibleName(name)
        self.setItemDelegate(PaintRow(self))
        self.setMouseTracking(True)
        self.setVerticalScrollMode(QAbstractItemView.ScrollMode.ScrollPerPixel)
        self.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        self.setStyleSheet("QListWidget {background:transparent; border:0; padding:0;} "
                           "QListWidget:focus {border:0;} QListWidget::item {padding:0;}")

    def show_entries(self, rows, selected=None):
        """Replace the content. Keep a selected name, or take the first real row."""
        keep = selected if selected is not None else self.name()
        position = self.verticalScrollBar().value()
        self.blockSignals(True)
        self.clear()
        pick = first = None
        for index, row in enumerate(rows):
            item = QListWidgetItem(row if isinstance(row, str) else row.spoken())
            item.setData(Qt.UserRole, row)
            if isinstance(row, str):
                item.setFlags(Qt.NoItemFlags)
            else:
                item.setToolTip(row.name)
                first = index if first is None else first
                pick = index if row.name == keep else pick
            self.addItem(item)
        if first is not None:
            self.setCurrentRow(first if pick is None else pick)
        self.verticalScrollBar().setValue(position)
        if self.currentItem():
            self.scrollToItem(self.currentItem())
        self.blockSignals(False)
        self.viewport().update()

    def entry(self):
        value = self.currentItem().data(Qt.UserRole) if self.currentItem() else None
        return value if isinstance(value, Entry) else None

    def name(self):
        value = self.entry()
        return value.name if value else None

    def names(self):
        rows = (self.item(i).data(Qt.UserRole) for i in range(self.count()))
        return [row.name for row in rows if isinstance(row, Entry)]

    def remark(self, change):
        """Update marks in place, without moving the selection or the scroll position."""
        self.blockSignals(True)
        for i in range(self.count()):
            item = self.item(i)
            row = item.data(Qt.UserRole)
            if isinstance(row, Entry):
                new = replace(row, **change(row))
                if new != row:
                    item.setData(Qt.UserRole, new)
                    item.setText(new.spoken())
        self.blockSignals(False)
        self.viewport().update()

    def step(self, amount):
        rows = [i for i in range(self.count()) if isinstance(self.item(i).data(Qt.UserRole), Entry)]
        if rows:
            here = rows.index(self.currentRow()) if self.currentRow() in rows else -1
            self.setCurrentRow(rows[max(0, min(len(rows) - 1, here + amount))])

    def sizeHint(self):
        # Take what is left on a tall page, and leave a short one to the actions below.
        return QSize(256, self.minimumHeight())

    def resizeEvent(self, event):
        super().resizeEvent(event)
        if self.currentItem():  # A consent card can shorten the list. Keep the choice in view.
            self.scrollToItem(self.currentItem())

    def keyPressEvent(self, event):
        if event.key() in (Qt.Key_Return, Qt.Key_Enter):
            self.chosen.emit(bool(event.modifiers() & Qt.ShiftModifier))
        elif event.key() == Qt.Key_Space:
            event.accept()
        else:
            super().keyPressEvent(event)


class Picker(Rows):
    """The folders and scripts. Turning processing off is a separate switch, which quiets this list."""

    def currentData(self):
        return None if self.off else self.name()


def badges(name, take, active):
    """One word while both agree. Two once this recording and the next one differ."""
    now = take.get("preset") if take else active
    if now == active:
        return [("In use", MINT)] if name == active else []
    marks = [(heading(take), SKY)] if name == now else []
    return marks + ([("Next recording", MINT)] if name == active else [])


class Indicator(QFrame):
    """A labelled pipeline. Its words describe the plan and never the dictation."""

    def __init__(self):
        super().__init__()
        self.setFocusPolicy(Qt.NoFocus)
        body = box(self, vertical=True, gap=2)
        self.title = caption("")
        self.name = label("", 16, INK, 500)
        self.detail = label("", 13, MUTED)
        for item in (self.title, self.name, self.detail):
            item.setMinimumWidth(1)
            body.addWidget(item)
        self.texts = "", "", ""

    def show_plan(self, title, color, name, detail):
        self.texts = title, name, detail
        self.title.setStyleSheet(f"background:transparent; color:{color}")
        self.setAccessibleName(f"{title}: {name}. {detail}")
        self.setToolTip(f"{name}\n{detail}" if detail else name)
        self.fill()

    def fill(self):
        title, name, detail = self.texts
        for item, text in ((self.title, title.upper()), (self.name, name), (self.detail, detail)):
            item.setText(item.fontMetrics().elidedText(text, Qt.ElideRight, max(1, self.width())))

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.fill()


class NowNext(QFrame):
    """Two separate indicators. A switch can change one without the other."""

    def __init__(self):
        super().__init__()
        self.setObjectName("panel")
        row = box(self, gap=20, margin=(16, 9, 16, 10))
        self.now, self.next = Indicator(), Indicator()
        row.addWidget(self.now, 1)
        row.addWidget(self.next, 1)

    def show_state(self, take, name, plan, *, earlier=0, problem=""):
        self.now.setVisible(bool(take))
        if take:
            parts = [progress(take)]
            if take.get("started_preset", take.get("preset")) != take.get("preset"):
                parts.append(f"was {pipeline_name(take['started_preset'])}")
            phrase = take.get("next_phrase")
            if phrase and phrase.get("preset") != take.get("preset"):
                parts.append(f"Next phrase uses {pipeline_name(phrase.get('preset'))}")
            if earlier:
                parts.append(f"{earlier} earlier {'keeps its' if earlier == 1 else 'keep their'} own")
            self.now.show_plan(heading(take), SKY, pipeline_name(take.get("preset")), "  ·  ".join(parts))
        if plan:
            words = destination(plan["step_info"]) if plan["step_info"] else "As recognized"
            detail = f"{words}  ·  {ending(plan)}"
        else:
            detail = problem or "Reading its steps…"
        self.next.show_plan("Next recording", RED if problem else MINT, pipeline_name(name), detail)
