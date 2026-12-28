"""Opens the window, or runs a post-processor without one: `gruve-post-processors run everyday.py`."""
import argparse
import os
from pathlib import Path
import sys


def find_home():
    """A folder of its own, apart from the settings of GRUVE that is installed."""
    given = os.environ.get('GRUVE_POST_PROCESSORS')
    data = Path(os.environ.get('XDG_DATA_HOME') or Path.home() / '.local/share')
    return Path(given) if given else data / 'gruve-post-processors-trial/post_processors'


def main(arguments=None):
    arguments = sys.argv[1:] if arguments is None else arguments
    if arguments[:1] == ['run']:
        from ...shape.nodes import run
        return run.main(arguments[1:], home=find_home())
    parser = argparse.ArgumentParser(prog='gruve-post-processors', description=__doc__)
    parser.add_argument('file', nargs='?', type=Path, help='What to open: a file in your folder')
    parser.add_argument(
        '--home', type=Path, default=find_home(), help='Your folder of post-processors (default: %(default)s)'
    )
    options = parser.parse_args(arguments)
    from PySide6.QtWidgets import QApplication
    from ...shape.nodes.shelf import Shelf
    from .window import Window
    options.home.mkdir(parents=True, exist_ok=True)
    application = QApplication(sys.argv[:1])
    application.setApplicationName('gruve-post-processors')
    application.setApplicationDisplayName('')
    window = Window(Shelf(options.home))
    window.show()
    path = options.file and (options.file if options.file.is_absolute() else window.shelf.home / options.file)
    window.open(path) if path and path.is_file() else window.open_something()
    return application.exec()


if __name__ == '__main__':
    raise SystemExit(main())
