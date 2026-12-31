"""An explicit claim moves one pending result into one specific editing surface."""
from PySide6.QtCore import Qt
from PySide6.QtWidgets import QApplication
from shiboken6 import isValid


def bind_insert(page, editor, identity):
    """Return the button action and give the same keystroke to plain text and Vim."""
    session = page.session
    shell = page.shell
    pending = False
    key = Qt.Key_I, Qt.ControlModifier | Qt.ShiftModifier

    def active():
        return (isValid(page) and not page.departed and isValid(editor) and shell.current is page
                and shell.isActiveWindow() and not editor.read_only)

    def request():
        nonlocal pending
        if pending or not active():
            return
        editor.surface.setFocus()
        if QApplication.focusWidget() is not editor.surface:
            shell.warn("Focus an editable script or prompt before inserting a dictation.")
            return
        document = identity()
        queue = session.data.get("queue", ())
        waiting = next((row for row in queue if row.get("can_insert")), None)
        if queue and not waiting:
            shell.notify("This recording is still in progress. Insert when it reaches delivery.")
            return
        pending = True

        def failed(message):
            nonlocal pending
            pending = False
            if active():
                shell.warn(message)

        def received(reply):
            receipt = reply.get("receipt")
            if (not active() or identity() != document or QApplication.focusWidget() is not editor.surface):
                failed("The document or focus changed. Recover the result in History or Unsent results.")
                return

            def inserted(worked):
                nonlocal pending
                pending = False
                if not worked:
                    failed("Could not insert. Check History or Unsent results.")
                    return
                # Even a late editor callback may confirm a successful paste. No
                # second insertion is needed, including when the receipt expired.
                if receipt:
                    session.command(dict(command="discard-unsent", id=receipt),
                                    failed=lambda _: None)
                if active() and identity() == document:
                    if reply.get("raw_fallback"):
                        shell.notify("A step failed. Inserted the original words.")
                    else:
                        shell.notify("Inserted waiting dictation" if waiting else "Inserted last saved result")

            editor.insert(reply["text"], inserted)

        if waiting:
            session.command(dict(command="insert-here", id=waiting["id"], started=waiting["started"]),
                            received, failed=failed, owner=page)
        else:
            def latest():
                if session.history.enabled():
                    for row in session.history.recent():
                        if row["status"] not in ("Processing", "Waiting") and row["text"]:
                            return dict(text=row["text"], raw_fallback=row.get("raw_fallback"))
                raise ValueError("No waiting dictation or saved result. Open History to choose an earlier result.")

            page.run(latest, received, failed=failed)

    editor.window_keys[key] = request
    return request
