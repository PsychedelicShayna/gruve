"""Native GRUVE menu. The daemon and classic pickers need no Qt installation."""
from importlib.util import find_spec
import time


def classic(args, home):
    if args.command == "filters":
        from ..filter_studio.manage import manage
        manage(home)
    elif args.command == "menu" and find_spec("gruve.apps.hub"):
        from ..hub import hub
        hub(home, args.runtime)
    else:
        from ..bar.picker import configure
        configure(home, args.runtime)
    return 0


def launch(args, home):
    if args.classic or find_spec("PySide6") is None:
        return classic(args, home)
    from PySide6.QtWidgets import QApplication
    from ...core.menu_window import RELEASE, register
    from ...core.settings import load_config
    from .home import Menu
    from .pipelines import Pipelines
    from .recognize import Recognize
    from .session import Session
    from .theme import font
    from .ui import Shell
    from .deep_links import navigate, serve_pages

    home.ensure()
    app = QApplication(["gruve-controls"])
    app.setApplicationName("GRUVE")
    app.setDesktopFileName("gruve")
    app.setStyle("Fusion")
    app.setFont(font())
    session = Session(home, args.runtime, args.state, args.config)
    dialog = Shell(session, load_config(args.config)["engines"])
    dialog.open(Menu)
    if args.command == "configure":
        dialog.open(Recognize)
    elif args.command == "filters":
        dialog.open(Pipelines)
    elif getattr(args, "page", None):
        navigate(dialog, args.page, args.profile)
    x11 = app.platformName() == "xcb"
    asked, until = False, 0  # `until` is set while a window from another release closes for this one.
    while True:
        with register(args.runtime, dialog.winId()) as running:
            if running is None:
                pages = serve_pages(dialog, args.runtime)
                try:
                    dialog.show()
                    session.start()
                    return app.exec()
                finally:
                    pages.close()
            if running and not asked:
                from ...service.native import make_way
                asked = True
                if make_way(args.runtime, running, RELEASE):
                    until = time.monotonic() + 3
            if time.monotonic() >= until:
                session.close()
                if running and not until and getattr(args, "page", None):
                    from ...service.native import open_page
                    open_page(args.runtime, running, args.page, args.profile)
                    return 0
                # A window that agreed to close and is still here is asking about unsaved edits.
                if running and x11 and _x11("getwindowpid", running[1]) == running[0]:
                    _x11("windowactivate", running[1])
                return 0
        time.sleep(0.05)


def _x11(*args):
    import subprocess
    try:
        return subprocess.run(["xdotool", *args], check=True, timeout=1,
                              capture_output=True, text=True).stdout.strip()
    except (OSError, subprocess.SubprocessError):
        return ""
