"""Keep a list of what is on the screen, and where, in a file.

Another program can then drive the window with a real mouse and real keys, and check what is shown.
"""
import json
import os

from PySide6.QtCore import QEvent, QObject, QPoint, QRect, QTimer
from PySide6.QtWidgets import QApplication, QMenu

SOON = 60  # Milliseconds after a change, so that many of them are written once.
CHANGES = {QEvent.Paint, QEvent.Resize, QEvent.Move, QEvent.Show, QEvent.Hide, QEvent.EnabledChange, QEvent.FocusIn}


def to_list(rect):
    return [rect.x(), rect.y(), rect.width(), rect.height()]


class UiMap(QObject):
    def __init__(self, window, path, describe):
        """`describe()` gives the state of the window, and what is in its lists and on its canvas."""
        super().__init__(window)
        self.window, self.path, self.describe, self.last = window, path, describe, None
        self.soon = QTimer(self, singleShot=True, interval=SOON)
        self.soon.timeout.connect(self.write)
        QApplication.instance().installEventFilter(self)

    def eventFilter(self, watched, event):
        if event.type() in CHANGES and not self.soon.isActive():
            self.soon.start()
        return False

    def find_visible(self, widget, rect):
        """The part of a place in a widget that can be clicked, on the screen, or None."""
        rect = QRect(rect).intersected(widget.visibleRegion().boundingRect())
        if rect.isEmpty():
            return None
        middle = rect.center()
        edges = [middle, QPoint(rect.left() + 4, middle.y()), QPoint(rect.right() - 4, middle.y()),
                 QPoint(middle.x(), rect.top() + 3), QPoint(middle.x(), rect.bottom() - 3)]
        for point in edges:
            there = QApplication.widgetAt(widget.mapToGlobal(point))
            if there and (there is widget or widget.isAncestorOf(there)):
                return QRect(widget.mapToGlobal(rect.topLeft()), rect.size())
        return None

    def list_widgets(self):
        for widget in self.window.findChildren(QObject):
            if not widget.isWidgetType() or not widget.accessibleName() or not widget.isVisible():
                continue
            place = self.find_visible(widget, widget.rect())
            if place:
                said = next((getattr(widget, one)() for one in ("text", "toPlainText") if hasattr(widget, one)), None)
                yield {"kind": "widget", "name": widget.accessibleName(), "rect": to_list(place),
                       **({"text": said} if said is not None else {}), "enabled": widget.isEnabled(),
                       **({"focused": True} if widget.hasFocus() else {})}

    @staticmethod
    def list_menus():
        for menu in QApplication.topLevelWidgets():
            if isinstance(menu, QMenu) and menu.isVisible():
                for action in menu.actions():
                    if not action.isSeparator():
                        area = menu.actionGeometry(action)
                        yield {"kind": "menu", "name": action.text().replace("&", ""), "enabled": action.isEnabled(),
                               "rect": to_list(QRect(menu.mapToGlobal(area.topLeft()), area.size())),
                               **({"opens": True} if action.menu() else {})}

    def write(self):
        if not self.window.isVisible():
            return
        state, things = self.describe()
        items = [*self.list_widgets(), *self.list_menus()]
        for widget, thing in things:
            place = self.find_visible(widget, thing["rect"].toAlignedRect() if hasattr(thing["rect"], "toAlignedRect")
                                      else thing["rect"])
            if place:
                items.append({**thing, "rect": to_list(place)})
        frame = QRect(self.window.mapToGlobal(QPoint(0, 0)), self.window.size())
        text = json.dumps({"window": to_list(frame), **state, "items": items}, ensure_ascii=False, indent=1)
        if text != self.last:
            self.last = text
            temporary = f"{self.path}.{os.getpid()}"
            with open(temporary, "w", encoding="utf-8") as file:
                file.write(text)
            os.replace(temporary, self.path)
