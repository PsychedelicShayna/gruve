"""Navigate an existing native window from a local GRUVE control request."""

import json
import os

from PySide6.QtNetwork import QLocalServer
from PySide6.QtWidgets import QApplication

from ...service.native import PAGES


def navigate(shell, name):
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
    if QApplication.activeModalWidget() not in (None, shell):
        raise RuntimeError("Close the active dialog before changing pages.")
    if isinstance(shell.current, pages[name]):
        return
    if name == "home":
        while shell.stack.count() > 1:
            if not shell.pop():
                raise RuntimeError("The current page has a pending change.")
        shell._display()
        return
    # Preserve an open Studio draft and its undo history below the requested page.
    shell.open(pages[name])
    if not isinstance(shell.current, pages[name]):
        raise RuntimeError("Could not open the requested page.")


def serve_pages(shell, runtime):
    server = QLocalServer(shell)
    server.setSocketOptions(QLocalServer.UserAccessOption)
    if not server.listen(str(runtime / f"menu-{os.getpid()}.sock")):
        shell.warn("Voice navigation is unavailable for this window.")
        return server

    def connected():
        while server.hasPendingConnections():
            c = server.nextPendingConnection()
            c.setReadBufferSize(4096)
            c.disconnected.connect(c.deleteLater)

            def incoming(client=c):
                if not client.canReadLine():
                    if client.bytesAvailable() >= 4096:
                        client.disconnectFromServer()
                    return
                try:
                    name = json.loads(bytes(client.readLine()))["page"]
                    navigate(shell, name)
                    shell.show()
                    shell.raise_()
                    shell.activateWindow()
                    answer = dict(menu="opened", page=name)
                except (OSError, ValueError, TypeError, KeyError, RuntimeError) as exc:
                    answer = {"error": str(exc)}
                client.write(json.dumps(answer).encode() + b"\n")
                client.disconnectFromServer()

            c.readyRead.connect(incoming)
            if c.bytesAvailable():
                incoming()

    server.newConnection.connect(connected)
    return server
