"""Native GRUVE menu. The daemon and classic pickers need no Qt installation."""
from importlib.util import find_spec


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
    from ...core.settings import load_config
    from .home import Menu
    from .pipelines import Pipelines
    from .recognize import Recognize
    from .session import Session
    from .theme import font
    from .ui import Shell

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
    dialog.show()
    session.start()
    return app.exec()
