"""Putting a post-processor to use: the command that runs it, and the way into GRUVE dictation.

Both use the file as it is saved. Nothing of the GRUVE that is installed is changed: for dictation
two small files are written into a folder the user names, and deleting them undoes it.
"""
from pathlib import Path
import shlex

from PySide6.QtCore import Qt
from PySide6.QtGui import QTextOption
from PySide6.QtWidgets import (QApplication, QDialog, QFileDialog, QHBoxLayout, QLabel, QLineEdit, QPlainTextEdit,
                               QPushButton, QVBoxLayout)

from ...core.paths import config_home
from ...shape.post.daily import Unusable, bridge_for, bridge_paths, write_bridge
from . import theme

LAUNCHER = Path(__file__).resolve().parent / 'gruve-post'
REMEMBERED = '.gruve-folder'   # In the home: the folder that was written to last.


def command_for(home, path):
    """The command line that runs the post-processor on standard input."""
    words = [str(LAUNCHER), 'run', str(path)]
    if Path(path).parent.resolve() != home.root:
        words += ['--home', str(home.root)]
    return ' '.join(map(shlex.quote, words))


def remembered(home):
    """The folder of GRUVE that was written to last, or ''."""
    try:
        return (home.root / REMEMBERED).read_text(encoding='utf-8').strip()
    except OSError:
        return ''


def left_behind(home, path):
    """What to say once `path` was renamed or deleted, if dictation still has the files that ran it."""
    folder = remembered(home)
    found = bridge_for(path, folder) if folder else None
    if not found:
        return ''
    return (f'GRUVE dictation still has {found[0].name} in {folder}, which ran {Path(path).name}. '
            f'Delete it and {found[1].name} there. Use… writes new ones.')


class Using(QDialog):
    def __init__(self, home, path, unsaved=False, parent=None):
        super().__init__(parent)
        self.home, self.path = home, Path(path)
        name = self.path.stem
        self.setWindowTitle(f'Use {name}')
        self.setMinimumWidth(760)

        def heading(text):
            label = QLabel(text)
            label.setFont(theme.font(14, 600))
            return label

        def words(text):
            label = QLabel(text)
            label.setObjectName('muted')
            label.setFont(theme.font(13))
            label.setWordWrap(True)
            return label

        self.command = QPlainTextEdit(f"printf '%s' 'some text' | {command_for(home, self.path)}")
        self.command.setFont(theme.mono(12))
        self.command.setReadOnly(True)
        self.command.setWordWrapMode(QTextOption.WrapAnywhere)   # A long path is shown whole, not cut off.
        self.command.setFixedHeight(self.command.fontMetrics().lineSpacing() * 3 + 18)
        self.copy = QPushButton('Copy')
        self.copy.setAutoDefault(False)
        self.copy.clicked.connect(self._copy)
        installed = config_home() / 'gruve' / 'presets'
        destination = remembered(home) or (str(installed) if installed.is_dir() else '')
        self.folder = QLineEdit(destination)
        self.folder.setFont(theme.mono(12))
        self.folder.setPlaceholderText('The folder GRUVE keeps its post-processors in, usually ~/.config/gruve/presets')
        browse = QPushButton('Browse…')
        browse.clicked.connect(self._browse)
        self.write = QPushButton(f'Write {bridge_paths(self.path, ".")[0].name} there')
        self.write.setObjectName('primary')
        self.write.clicked.connect(self.write_files)
        self.told = QLabel()
        self.told.setFont(theme.font(13))
        self.told.setWordWrap(True)
        self.told.setTextInteractionFlags(Qt.TextSelectableByMouse)
        close = QPushButton('Close')
        close.clicked.connect(self.accept)
        close.setAutoDefault(False)
        self.write.setAutoDefault(False)
        self.write.setDefault(False)
        browse.setAutoDefault(False)

        first = QHBoxLayout()
        first.addWidget(self.command, 1)
        first.addWidget(self.copy, 0, Qt.AlignTop)
        row = QHBoxLayout()
        row.addWidget(self.folder, 1)
        row.addWidget(browse)
        last = QHBoxLayout()
        last.addWidget(self.write)
        last.addStretch(1)
        last.addWidget(close)
        layout = QVBoxLayout(self)
        layout.setContentsMargins(18, 16, 18, 14)
        layout.setSpacing(8)
        if unsaved:
            warning = QLabel(f'{self.path.name} has changes that are not saved. What runs is the saved file.')
            warning.setObjectName('notice')
            warning.setFont(theme.font(13))
            layout.addWidget(warning)
        layout.addWidget(heading('As a command'))
        layout.addWidget(words('Text goes in on standard input, and what the post-processor pastes comes out. '
                               'Add --test for the stand-in models, or --trace to see what every node gave.'))
        layout.addLayout(first)
        layout.addSpacing(12)
        layout.addWidget(heading('In GRUVE dictation'))
        layout.addWidget(words(f'Write two files to make “{name}” available in GRUVE. Your current selection stays active '
                               f'until you choose it there. Dictation uses the saved {self.path.name} and can send text '
                               'to the providers in your code using GRUVE’s keys. Delete the two files to undo this.'))
        layout.addLayout(row)
        layout.addWidget(self.told)
        layout.addSpacing(6)
        layout.addLayout(last)

    def _copy(self):
        QApplication.clipboard().setText(self.command.toPlainText())
        self.copy.setText('Copied')

    def _browse(self):
        chosen = QFileDialog.getExistingDirectory(self, 'The folder GRUVE keeps its post-processors in',
                                                  self.folder.text() or str(Path.home()))
        if chosen:
            self.folder.setText(chosen)

    def write_files(self):
        folder = self.folder.text().strip()
        if not folder:
            return self._tell('Name the folder first.', theme.GOLD)
        try:
            graph, node = write_bridge(self.path, folder, self.home.root)
        except (Unusable, OSError) as error:
            return self._tell(str(error), theme.RED)
        (self.home.root / REMEMBERED).write_text(folder + '\n', encoding='utf-8')
        self._tell(f'Wrote {graph.name} and {node.name} into {graph.parent}. '
                   f'Choose “{self.path.stem}” as the post-processor in GRUVE.', theme.MINT)

    def _tell(self, text, shade):
        self.told.setStyleSheet(f'color:{shade};')
        self.told.setText(text)
