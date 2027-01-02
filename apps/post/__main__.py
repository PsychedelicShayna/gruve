"""Open the post-processor editor.

    gruve-post                     the editor, on the post-processor that was changed last
    gruve-post FILE                the editor, on that file
    gruve-post --home FOLDER       keep the post-processors in another folder

Without --home the post-processors are kept in a folder of this editor's own, gruve-post in the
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
    return data / 'gruve-post'


def main(argv=None):
    parser = argparse.ArgumentParser(prog='gruve-post', description='The post-processor editor.')
    parser.add_argument('file', type=Path, nargs='?', help='a post-processor to show (default: the one changed last)')
    parser.add_argument('--home', type=Path, default=None, help='the folder of your post-processors')
    parser.add_argument('--try', dest='said', default=None, help='run it once on this text when the window opens')
    args = parser.parse_args(argv)
    file = args.file.resolve() if args.file else None
    if file is not None and not file.is_file():
        raise SystemExit(f'There is no file {args.file}')
    home = Home(args.home or (file.parent if file else default_home()))
    home.ensure()
    app = QApplication.instance() or QApplication(sys.argv[:1])
    app.setApplicationName('GRUVE Post-processors')
    app.setStyleSheet(theme.STYLE)
    app.setFont(theme.font(13))
    window = Window(home)
    window.show()
    first = file or next(iter(home.post_processors()), None)
    if first is not None:
        window.open(first)
        QTimer.singleShot(150, window.canvas.center_on_graph)
    if args.said is not None:
        window.trying.said.setPlainText(args.said)
        QTimer.singleShot(300, window.trying.start)
    return app.exec()


if __name__ == '__main__':
    raise SystemExit(main())
