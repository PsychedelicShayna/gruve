"""Open the post-processor editor.

    PYTHONPATH=core/python python3 -m gruve.apps.post
    PYTHONPATH=core/python python3 -m gruve.apps.post --home /some/folder --open examples/fastest

Without --home it keeps its post-processors in a folder of its own, gruve-post-prototype in the
user's data folder. It never reads or writes the folders of the GRUVE that is used for dictation.
"""
import argparse
import os
from pathlib import Path
import sys

from PySide6.QtCore import QTimer
from PySide6.QtWidgets import QApplication

from ...shape.post.folders import Home
from . import theme
from .window import Window


def default_home():
    data = Path(os.environ.get('XDG_DATA_HOME') or Path.home() / '.local' / 'share')
    return data / 'gruve-post-prototype' / 'post'


def find(home, wanted):
    """The file or folder meant by what was written after --open."""
    if wanted is None:
        return home.in_use or next(iter(home.post_processors()), None) or home.examples / 'cleanup'
    for path in (Path(wanted), home.root / wanted, home.examples / wanted, home.examples.parent / wanted):
        if path.exists():
            return path.resolve()
    raise SystemExit(f'There is no {wanted} in {home.root} or among the examples')


def main(argv=None):
    parser = argparse.ArgumentParser(prog='gruve.apps.post', description='The post-processor editor.')
    parser.add_argument('--home', type=Path, default=None, help='the folder of your post-processors')
    parser.add_argument('--open', dest='wanted', default=None, help='a post-processor to show, such as examples/fastest')
    parser.add_argument('--try', dest='said', default=None, help='run it once on this text when the window opens')
    parser.add_argument('--shot', type=Path, default=None, help='save a picture of the window here and leave')
    args = parser.parse_args(argv)
    app = QApplication.instance() or QApplication(sys.argv[:1])
    app.setApplicationName('GRUVE Post-processors')
    app.setStyleSheet(theme.STYLE)
    app.setFont(theme.font(13))
    home = Home(args.home or default_home())
    home.ensure()
    window = Window(home)
    window.show()
    window.open(find(home, args.wanted))
    QTimer.singleShot(150, window.canvas.center_on_graph)

    def shoot(*_):
        QTimer.singleShot(700, lambda: (window.grab().save(str(args.shot)), app.quit()))
    if args.said is not None:
        window.trying.said.setPlainText(args.said)
        if args.shot:
            window.trying.done.connect(shoot)
        QTimer.singleShot(300, window.trying.start)
    elif args.shot:
        QTimer.singleShot(400, shoot)
    return app.exec()


if __name__ == '__main__':
    raise SystemExit(main())
