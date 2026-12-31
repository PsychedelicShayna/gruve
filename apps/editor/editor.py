"""A text editor as one Qt widget, with the keys of a real Vim, colors, problems and completion.

It never opens or writes a file. The window that it is in gives it a text, and saves when asked to:

    services = EditorServices(parent=window)     # One for all editors of the window.
    editor = CodeEditor(services)
    editor.open(text, 'python', 'filter.py')
    editor.save_requested.connect(lambda: editor.read(save))

Without Neovim it is a plain editor, and says why.
"""
from PySide6.QtCore import Qt, QTimer, Signal
from PySide6.QtGui import QColor, QFont, QTextCharFormat, QTextCursor
from PySide6.QtWidgets import QApplication, QMenu, QToolTip, QVBoxLayout, QWidget

from .checking import Checker
from .completion import Completer, Offer, Suggestions
from .exact_text import ExactText
from .find import FindBar
from .indenting import Indenter
from .keys import spell
from .languages import LANGUAGES
from .services import EditorServices
from .strip import Output, Strip, announce, shorten
from .surface import Surface
from .tokens import TokenColors
from .vim import Vim

FONT_SIZE, SMALLEST, LARGEST = 16, 10, 40  # Pixels
CHECKING = {
    'missing': 'Problems and completion need Pyright, which is not available.',
    'failed': 'Pyright keeps stopping, so problems and completion are off for now.',
    'large': 'This text is too long to check for problems.',
}
QUIET = {'search_cmd', 'completion', 'empty'}  # Kinds of messages that repeat what is already on screen.


def read_clipboard(register='+'):
    clipboard = QApplication.clipboard()
    return clipboard.text(clipboard.Mode.Selection if register == '*' else clipboard.Mode.Clipboard)


def write_clipboard(register, text):
    clipboard = QApplication.clipboard()
    clipboard.setText(text, clipboard.Mode.Selection if register == '*' else clipboard.Mode.Clipboard)


def build_wave(color):
    style = QTextCharFormat()
    style.setUnderlineStyle(QTextCharFormat.WaveUnderline)
    style.setUnderlineColor(QColor(color))
    return style


class CodeEditor(QWidget):
    changed = Signal()               # Someone changed the text.
    modified_changed = Signal(bool)  # Whether it differs from what was saved last.
    save_requested = Signal()        # :w. After :wq, close_requested follows at once.
    close_requested = Signal(bool)   # :q. Whether changes may be lost without asking, as after :q!.
    cursor_moved = Signal(int, int)  # The line and column, both from 0.
    mode_changed = Signal(str)       # NORMAL, INSERT and so on, or '' without Vim keys.
    problems_changed = Signal()
    font_size_changed = Signal(int)

    def __init__(self, services=None, *, vim=True, parent=None):
        super().__init__(parent)
        self.owns_services = not services
        self.services = services or EditorServices(parent=self)
        self.colors = palette = self.services.palette
        self.language, self.name, self.read_only = LANGUAGES['text'], 'text', False
        self.wants_vim = vim
        self.vim_problem = self.services.vim_problem  # Why there are no Vim keys, or ''.
        self.is_disposed = False

        self.surface = Surface(palette)
        self.mirror = self.surface.text
        self.output = Output(palette, self)
        self.strip = Strip(palette, self.output)
        self.find = FindBar(self.surface, palette)
        self.suggestions = Suggestions(self.surface, self)
        self.waves = {True: build_wave(palette.error), False: build_wave(palette.warning)}
        column = QVBoxLayout(self)
        column.setContentsMargins(0, 0, 0, 0)
        column.setSpacing(0)
        column.addWidget(self.surface, 1)
        column.addWidget(self.find)
        column.addWidget(self.strip)
        self.setFocusProxy(self.surface)

        self.session = Vim(self.surface, self.services.take_neovim, read_clipboard)
        self.checker = Checker(self.mirror, self.services.language_server)
        self.completer = Completer(self.surface, self.suggestions, self.checker.complete, self._put_name)
        self.indenter = Indenter(self.surface)
        self.tokens = TokenColors(self.mirror, self.surface.syntax)
        self.surface.takers = [self.completer, self, self.indenter]
        self.window_keys, self.plain_keys = self._list_keys()

        self.was_changed = self.was_modified = False  # Not told to the host yet, and what it was told last.
        self.place, self.length = (0, 0), 0           # Of the caret and its line, when last looked at.
        self.recording, self.is_busy = '', False
        self.native_list = [], -1, None  # What Neovim offers itself. See Vim.list_changed.
        self.refresh = QTimer(self, singleShot=True, interval=0)
        self.refresh.timeout.connect(self._refresh)
        self._connect()
        self.set_font_size(FONT_SIZE)
        self.strip.set_mode('')

    def _connect(self):
        surface, session = self.surface, self.session
        self.mirror.changed.connect(self._note_change)
        surface.caret_moved.connect(self.refresh.start)
        surface.pressed.connect(self.strip.note_key)
        surface.person_scrolled.connect(self.completer.close)
        surface.zoomed.connect(self.zoom)
        surface.hovered.connect(self._explain)
        surface.menu_wanted.connect(self._show_menu)

        session.opened.connect(self._choose_colors)
        session.mode_changed.connect(self._follow_mode)
        session.command_changed.connect(self._follow_command)
        session.pending_changed.connect(self.strip.set_pending)
        session.recording_changed.connect(self._follow_recording)
        session.preedit_changed.connect(self.strip.set_preedit)
        session.said.connect(self._say)
        session.refused.connect(lambda text: self.strip.say(text, 'wmsg'))
        session.save_wanted.connect(self.save_requested)
        session.close_wanted.connect(self.close_requested)
        session.revert_wanted.connect(self._revert)
        session.copied.connect(write_clipboard)
        session.option_changed.connect(self._follow_option)
        session.list_changed.connect(self._show_native_list)
        session.busy_changed.connect(self._follow_busy)
        session.lost.connect(self._lose_vim)

        self.checker.problems_changed.connect(self._show_problems)
        self.checker.state_changed.connect(self.refresh.start)
        self.strip.problems_clicked.connect(self.go_to_problem)
        self.find.chosen.connect(self._select)
        self.find.closed.connect(self.surface.setFocus)

    def _list_keys(self):
        """The keys that are the editor's own: always, and only without Vim keys."""
        control, both = Qt.ControlModifier, Qt.ControlModifier | Qt.ShiftModifier
        return {
            (Qt.Key_Space, control): self.complete,
            (Qt.Key_F8, Qt.NoModifier): self.go_to_problem,
            (Qt.Key_F8, Qt.ShiftModifier): lambda: self.go_to_problem(-1),
            (Qt.Key_C, both): self.copy, (Qt.Key_Insert, control): self.copy,
            (Qt.Key_V, both): self.paste, (Qt.Key_Insert, Qt.ShiftModifier): self.paste,
            (Qt.Key_Equal, control): self.zoom, (Qt.Key_Plus, control): self.zoom, (Qt.Key_Plus, both): self.zoom,
            (Qt.Key_Minus, control): lambda: self.zoom(-1),
            (Qt.Key_0, control): lambda: self.set_font_size(FONT_SIZE),
        }, {
            (Qt.Key_F, control): self.find.open_bar,
            (Qt.Key_F3, Qt.NoModifier): lambda: self.find.go(1),
            (Qt.Key_F3, Qt.ShiftModifier): lambda: self.find.go(-1),
            (Qt.Key_Escape, Qt.NoModifier): self.find.close_bar,  # And never to the window, which might close.
        }

    # Keys of the editor itself -----------------------------------------------------------

    def _find_action(self, event):
        pressed = event.key(), event.modifiers() & ~Qt.KeypadModifier
        return self.window_keys.get(pressed) or (None if self.vim else self.plain_keys.get(pressed))

    def wants(self, event):
        return bool(self._find_action(event))

    def press(self, event):
        self._find_action(event)()

    # Following what happens --------------------------------------------------------------

    def _note_change(self, *_):
        self.was_changed = True
        self.refresh.start()

    def _refresh(self):
        """Everything that follows from the text and the caret, once for all that came in together."""
        place, line = self.surface.find_caret_place(), self.surface.find_caret_block()
        grown = line.length() - self.length
        typed = self.was_changed and place[0] == self.place[0] and 0 < grown == place[1] - self.place[1]
        moved, changed, modified = place != self.place, self.was_changed, self.modified
        self.place, self.length, self.was_changed = place, line.length(), False
        self.strip.set_place(*place)
        if self.checker.problems and changed:
            self._mark_gutter()
        self._show_hint()
        if (moved or changed) and self.native_list[0]:
            self._show_native_list(*self.native_list)
        elif moved or changed:
            self.completer.follow(typed and self.vim_mode in ('', 'INSERT'))

        if modified != self.was_modified:
            self.was_modified = modified
            self.modified_changed.emit(modified)
        if changed:
            self.changed.emit()
        if moved:
            self.cursor_moved.emit(*place)

    def _find_hint(self):
        """What the strip says when there is nothing else to say, and in which color."""
        if self.is_busy:
            return 'Vim is still busy with that. Ctrl+C stops it.', self.colors.warning
        if self.recording:
            return f'Recording {self.recording}', self.colors.accent
        for problem in self.checker.problems:
            if problem.place[0] == self.place[0]:
                return shorten(problem.message), self.colors.error if problem.is_error else self.colors.warning
        if self.wants_vim and self.vim_problem:
            return self.vim_problem, self.colors.muted
        return CHECKING.get(self.checker.state, ''), self.colors.muted

    def _show_hint(self):
        self.strip.set_hint(*self._find_hint())

    def _follow_mode(self, name):
        self.completer.vim = bool(name)
        self.completer.close()
        self.strip.set_mode(name)
        announce(self.surface, name.capitalize())
        self.mode_changed.emit(name)

    def _follow_command(self, command):
        self.strip.set_command(command)
        self.surface.command_caret = self._find_command_caret if command else None

    def _find_command_caret(self):
        area = self.strip.line.find_caret()
        area.moveTopLeft(self.surface.mapFromGlobal(self.strip.line.mapToGlobal(area.topLeft())))
        return area

    def _follow_recording(self, register):
        self.recording = register
        self._show_hint()

    def _follow_busy(self, is_busy):
        self.is_busy = is_busy
        self._show_hint()

    def _follow_option(self, name, value):
        if name == 'wrap':
            self.surface.set_wrap(value)
        else:
            self.surface.gutter.set_option(name, value)

    def _say(self, text, kind):
        if kind not in QUIET:
            self.strip.say(text, kind)

    def _choose_colors(self, is_colored):
        """Tree-sitter's where they are possible, or else Python's own."""
        self.tokens.turn(not is_colored and self.language.name == 'python')

    def _lose_vim(self, reason):
        self.vim_problem = reason
        self.session.lead(False)
        self._choose_colors(False)
        self.strip.say(reason, 'wmsg')

    def _revert(self):
        self.mirror.write(0, len(self.mirror.lines), self.mirror.saved)
        self.session.open(self.name, self.language, self.read_only)
        self.strip.say('This is the saved text again.')

    # Problems ----------------------------------------------------------------------------

    @property
    def problems(self):
        """Each as (line, column, message, whether it is an error)."""
        return [(*problem.place, problem.message, problem.is_error) for problem in self.checker.problems]

    def _mark_gutter(self):
        rows = {}
        for problem in self.checker.problems:
            row = problem.place[0]
            if problem.is_error or row not in rows:
                rows[row] = self.colors.error if problem.is_error else self.colors.warning
        self.surface.gutter.set_problems(rows)

    def _show_problems(self):
        found = self.checker.problems
        self.surface.set_marks('problem', [
            (problem.cursor.selectionStart(), problem.cursor.selectionEnd(), self.waves[problem.is_error])
            for problem in found])
        self._mark_gutter()
        self.strip.set_problems(len(found), any(problem.is_error for problem in found))
        self.session.mark_problems(self.checker.describe())
        self._show_hint()
        self.problems_changed.emit()

    def _explain(self, place, where):
        """Tell what is wrong with the text under the pointer."""
        position = self.mirror.find_position(*place)
        said = [problem.message for problem in self.checker.problems
                if problem.cursor.selectionStart() <= position < problem.cursor.selectionEnd()]
        QToolTip.showText(where, '\n\n'.join(said), self.surface)

    # Completion --------------------------------------------------------------------------

    def _put_name(self, word, name):
        """Write the chosen name in place of the part that was typed."""
        wrong = 0 if name.startswith(word) else len(word)  # Such as another capital.
        rest = name if wrong else name[len(word):]
        if self.vim:
            self.session.type('<BS>' * wrong + spell(rest))
        else:
            cursor = self.surface.textCursor()
            cursor.movePosition(QTextCursor.Left, QTextCursor.KeepAnchor, wrong)
            cursor.insertText(rest)

    def _show_native_list(self, items, chosen, typed):
        """What Neovim offers itself: for Ctrl+N in the text, and for Tab after a colon."""
        self.completer.close()
        self.native_list = items, chosen, typed
        offers = [Offer(word, kind) for word, kind in items]
        if not offers:
            self.suggestions.hide()
        elif typed is None:
            self.suggestions.show_offers(offers, chosen, self.completer.measure_word())
        else:
            area = self.strip.line.find_caret()
            area.moveTopLeft(self.strip.line.mapTo(self, area.topLeft()))
            self.suggestions.show_offers(offers, chosen, typed, area)

    def _ask_for_names(self):
        if self.is_typing:
            self._refresh()  # What was typed before this must not look like something that comes after it.
            self.completer.request()

    # What the menu does ------------------------------------------------------------------

    def _after_the_keys(self, action):
        """Do something once every key so far has been carried out."""
        if self.vim:
            self.session.order('return true', done=lambda _: action())
        else:
            action()

    def _select(self, row, start, end):
        cursor = self.surface.textCursor()
        cursor.setPosition(self.mirror.find_position(row, start))
        cursor.setPosition(self.mirror.find_position(row, end), QTextCursor.KeepAnchor)
        self.surface.setTextCursor(cursor)
        self.surface.view.reveal(*self.surface.find_caret_place())

    def select_all(self):
        if self.vim:
            self.session.select_all()
        else:
            self.surface.selectAll()

    def _copy_selected(self):
        if text := self.surface.find_selected_text():
            write_clipboard('+', text)

    def copy(self):
        self._after_the_keys(self._copy_selected)

    def cut(self):
        if self.vim and self.surface.find_selected_text():
            self.session.type('"+d')
        elif not self.vim:
            self.surface.cut()

    def paste(self):
        self.insert(read_clipboard())

    def undo(self):
        if self.vim:
            self.session.undo()
        else:
            self.surface.undo()

    def redo(self):
        if self.vim:
            self.session.undo(forward=True)
        else:
            self.surface.redo()

    def _show_menu(self, where):
        chosen, writable = bool(self.surface.find_selected_text()), not self.read_only
        menu = QMenu(self)
        menu.setAttribute(Qt.WA_DeleteOnClose)
        for name, key, action, is_possible in (
            ('Cut', '', self.cut, chosen and writable), ('Copy', 'Ctrl+Shift+C', self.copy, chosen),
            ('Paste', 'Ctrl+Shift+V', self.paste, writable), (None,) * 4,
            ('Undo', '', self.undo, writable), ('Redo', '', self.redo, writable), (None,) * 4,
            ('Select all', '', self.select_all, True),
        ):
            if name:
                menu.addAction(f'{name}\t{key}' if key else name, action).setEnabled(is_possible)
            else:
                menu.addSeparator()
        menu.popup(where)

    # For the window ----------------------------------------------------------------------

    @property
    def vim(self):
        """Whether Vim keys are on."""
        return self.session.leads

    @property
    def vim_mode(self):
        return self.session.mode_name

    @property
    def is_typing(self):
        """Whether text typed or spoken now would go into the text."""
        return not self.read_only and self.session.is_typing

    @property
    def modified(self):
        return self.mirror.modified

    def open(self, text, language='text', name='text', *, read_only=False, wrap=None):
        """Show a text. Undo does not go back to the one before.

        `language` is a Language, or a name from LANGUAGES. A text that could not be saved again
        exactly as it is, because it is not really text, raises ValueError and changes nothing.
        """
        language = LANGUAGES[language] if isinstance(language, str) else language
        self.surface.load(text)
        self.language, self.name, self.read_only = language, name, read_only
        self.indenter.language = language
        self.completer.close()
        self.find.close_bar()
        self.surface.set_read_only(read_only)
        self.surface.set_wrap(language.wrap if wrap is None else wrap)
        self.session.options['wrap'] = self.surface.view.wraps
        self.was_changed = False

        self._choose_colors(False)
        if not self.vim_problem:
            if self.wants_vim and not self.vim:
                self.session.lead(True)
            self.session.open(name, language, read_only)
        if language.checked:
            self.checker.open(name)
        else:
            self.checker.close()
        self.refresh.start()

    def text(self):
        """The text as it is on screen."""
        return self.mirror.read()

    def read(self, done):
        """Give the text to `done` once every key so far has been carried out.

        It gets None instead if Neovim's text turns out to be another one than that on screen. Then
        nothing should be saved yet. The two are made equal, so that it works the next time.
        """
        if self.vim:
            self.session.read(done)
        else:
            done(self.text())

    def mark_saved(self, text=None):
        """The text on screen has been saved, or this one, if someone may have typed on since."""
        self.mirror.saved = list(self.mirror.lines if text is None else ExactText(text).lines)
        self.refresh.start()

    def set_vim(self, on):
        """Turn Vim keys on or off. The text stays. Whether that is possible, or else see vim_problem."""
        self.wants_vim = on
        if on and self.vim_problem and not self.services.vim_problem:
            self.vim_problem = ''  # It was given up after an accident. Try again.
            self.session.open(self.name, self.language, self.read_only)
        possible = not on or not self.vim_problem
        if possible and on != self.vim:
            self.find.close_bar()
            self.session.lead(on)
        self._show_hint()
        return possible

    def set_read_only(self, read_only):
        self.read_only = read_only
        self.surface.set_read_only(read_only)
        self.session.lock(read_only)

    def insert(self, text, done=None):
        """Put text at the cursor, as one step to undo. `done` hears whether that worked.

        In Vim's Normal mode it goes after the letter that the cursor is on, as with p.
        """
        done = done or (lambda worked: None)
        if self.read_only:
            done(False)
        elif self.vim:
            self.session.paste(text, done)
        else:
            self.surface.insert_text(text)
            done(True)

    def replace_all(self, text):
        """Show another version of the text, as one step to undo. Its line endings stay as they were."""
        lines = ExactText(text).lines
        if self.vim:
            self.session.replace_all(lines)
        else:
            self.mirror.write(0, len(self.mirror.lines), lines)

    def go_to(self, row, column=0):
        if self.vim:
            self.session.go_to(row, column)
        else:
            self._select(row, column, column)

    def go_to_problem(self, step=1):
        """To the next problem, or with -1 to the one before. It goes round at the ends."""
        places = [problem.place for problem in self.checker.problems]
        if not places:
            self.strip.say('No problems found.' if self.checker.state == 'ready' else 'Nothing was checked yet.')
            return
        here = self.surface.find_caret_place()
        beyond = [place for place in places if (place > here if step > 0 else place < here)] or places
        self.go_to(*beyond[0 if step > 0 else -1])

    def complete(self):
        """Offer the names that fit at the cursor."""
        if self.language.checked:
            self._after_the_keys(self._ask_for_names)

    def set_font_size(self, pixels):
        pixels = min(max(pixels, SMALLEST), LARGEST)
        font = QFont(self.surface.font())
        font.setPixelSize(pixels)
        self.surface.set_font(font)
        self.strip.set_font_size(max(round(pixels * .8), SMALLEST))
        self.completer.close()
        self.font_size_changed.emit(pixels)

    def zoom(self, step=1):
        self.set_font_size(self.surface.font().pixelSize() + step)

    def resizeEvent(self, event):
        super().resizeEvent(event)
        self.output.hide()
        self.completer.close()

    def dispose(self):
        """End everything that runs for this editor, without waiting for it. It cannot be used after that."""
        if not self.is_disposed:
            self.is_disposed = True
            self.refresh.stop()
            self.tokens.turn(False)
            self.checker.close()
            self.session.stop()
            if self.owns_services:
                self.services.dispose()
