"""Navigate an existing native window from a local GRUVE control request."""

import json
import os

from PySide6.QtCore import QTimer
from PySide6.QtNetwork import QLocalServer
from PySide6.QtWidgets import QApplication

from ...core.menu_window import RELEASE
from ...service.native import PAGES


def navigate(shell, name, profile=None, done=lambda: None):
    """Show a page, then call `done`. On the Studio page a post-processor can be named."""
    from .devices import Assistant, Phone
    from .extras import Privacy, More, Overlay, Keys
    from .graph_studio import Studio
    from .home import Menu
    from .live import Handoffs
    from .pipelines import Pipelines
    from .results import HistoryPage
    from .voices import Voices
    from .recognize import Recognize

    pages = dict(
        home=Menu,
        voice=Assistant,
        debug=Handoffs,
        recognition=Recognize,
        post_processors=Pipelines,
        delivery=Pipelines,
        studio=Studio,
        history=HistoryPage,
        privacy=Privacy,
        overlay=Overlay,
        voices=Voices,
        phone=Phone,
        keys=Keys,
        more=More,
    )
    if name not in PAGES or name not in pages:
        raise ValueError("Unknown controls page.")
    if profile is not None and name != "studio":
        raise ValueError("Only Studio shows a post-processor.")
    if QApplication.activeModalWidget() not in (None, shell):
        raise RuntimeError("Close the active dialog before changing pages.")
    if isinstance(shell.current, pages[name]):
        if profile is not None:
            return show_profile(shell.current, profile, done)
        return done()
    if name == "home":
        while shell.stack.count() > 1:
            if not shell.pop():
                raise RuntimeError("The current page has a pending change.")
        shell._display()
        return done()
    # Preserve an open Studio draft and its undo history below the requested page.
    shell.open(pages[name], *([profile] if profile is not None else []))
    if not isinstance(shell.current, pages[name]):
        raise RuntimeError("Could not open the requested page.")
    done()


def show_profile(page, name, done):
    """Studio keeps unsaved edits of the files it had open. It may not have seen a new file yet.

    The editor first hands over its last keystroke, so this can finish later. If it cannot, Studio
    says so in its window and `done` is not called.
    """
    if page.busy:
        raise RuntimeError("Studio is finishing a file operation. Try again.")

    def show():
        page.refresh()
        page.open_processor(name)
        done()
    page.flush(show)


def make_way(shell, release):
    """The shortcut was pressed by another release. Close like the close button, then it opens.

    The answer leaves first. A window with unsaved edits asks about them and may stay open.
    """
    if release == RELEASE:
        return {"menu": "current"}
    if QApplication.activeModalWidget() not in (None, shell):
        raise RuntimeError("Close the active dialog first.")
    QTimer.singleShot(0, shell.close)
    return {"menu": "closing"}


def serve_pages(shell, runtime):
    server = QLocalServer(shell)
    server.setSocketOptions(QLocalServer.UserAccessOption)
    if not server.listen(str(runtime / f"menu-{os.getpid()}.sock")):
        shell.warn("Voice navigation is unavailable for this window.")
        return server

    waiting = set()

    def connected():
        while server.hasPendingConnections():
            c = server.nextPendingConnection()
            c.setReadBufferSize(4096)
            waiting.add(c)
            c.disconnected.connect(lambda client=c: waiting.discard(client))
            c.disconnected.connect(c.deleteLater)

            def reply(answer, client=c):
                if client in waiting:
                    client.write(json.dumps(answer).encode() + b"\n")
                    client.disconnectFromServer()

            def incoming(client=c, reply=reply):
                if not client.canReadLine():
                    if client.bytesAvailable() >= 4096:
                        client.disconnectFromServer()
                    return
                try:
                    request = json.loads(bytes(client.readLine()))
                    if "replace" in request:
                        return reply(make_way(shell, request["replace"]))
                    name, profile = request["page"], request.get("profile")
                    navigate(shell, name, profile, lambda: reply(dict(menu="opened", page=name, profile=profile)))
                    shell.show()
                    shell.raise_()
                    shell.activateWindow()
                except (OSError, ValueError, TypeError, KeyError, RuntimeError) as exc:
                    reply({"error": str(exc)})

            c.readyRead.connect(incoming)
            if c.bytesAvailable():
                incoming()

    server.newConnection.connect(connected)
    return server
