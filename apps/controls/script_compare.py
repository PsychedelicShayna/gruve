"""Someone else saved a file that is being edited here. Show both versions and let the person choose."""
from difflib import unified_diff

from PySide6.QtCore import Qt
from PySide6.QtGui import QColor, QFontDatabase, QSyntaxHighlighter

from .script_send import show_text
from .theme import Button, MINT, RED, SKY, label, line, note
from .ui import Page


def compare(theirs, mine):
    """What separates two texts, as in a patch: - is on disk, + is here."""
    rows = list(unified_diff(theirs.splitlines(), mine.splitlines(), lineterm='', n=3))[2:]
    return '\n'.join(rows) or 'Only the line endings differ.'


class Colors(QSyntaxHighlighter):
    def highlightBlock(self, text):
        color = {'+': MINT, '-': RED, '@': SKY}.get(text[:1])
        if color:
            self.setFormat(0, len(text), QColor(color))


class Differences(Page):
    title = 'Changed on disk'
    width_hint = 900
    height_hint = 720
    hint = 'Nothing is written from this page.'

    def __init__(self, shell, path, mine, theirs, keep, take):
        """`theirs` is None if the file is gone. `keep` and `take` hear which version it should be."""
        super().__init__(shell)
        self.body.setAlignment(Qt.Alignment())
        self.keep, self.take = keep, take
        gone = theirs is None
        self.body.addWidget(label(f'{path} {"is gone" if gone else "was changed elsewhere"}', 21, weight=500, wrap=True))
        self.body.addWidget(note(
            'Someone moved or deleted it. If you keep your text, you can save it again.' if gone else
            'Lines with - are on disk now, lines with + are yours. If you keep yours, saving replaces the other version.'))
        self.text = show_text('Differences', mine if gone else compare(theirs, mine), 120)
        self.text.setFont(QFontDatabase.systemFont(QFontDatabase.FixedFont))
        self.colors = None if gone else Colors(self.text.document())
        self.body.addWidget(self.text, 1)
        self.initial = Button('Decide later', shell.back)
        self.take_theirs = Button('Use the version on disk', lambda: self._choose(self.take))
        self.keep_mine = Button('Keep mine', lambda: self._choose(self.keep), 'primary')
        self.take_theirs.setVisible(not gone)
        self.body.addLayout(line(None, self.initial, self.take_theirs, self.keep_mine))

    def _choose(self, action):
        self.shell.back()
        action()
