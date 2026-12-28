"""One text in Neovim: keys go there, and what they do comes back to the surface.

Neovim holds the text while Vim keys are on ("it leads"), and the surface shows it. Without Vim
keys it is the other way round, and Neovim only keeps up, for its colors and for undo.
"""
from collections import deque
from hashlib import sha256
import time
from typing import NamedTuple

from PySide6.QtCore import QObject, Qt, QTimer, Signal

from .columns import to_byte, to_column
from .exact_text import clean, find_flaw
from .keys import name_key, spell
from .patience import Patience

NAMES = {
    'n': 'NORMAL', 'i': 'INSERT', 'R': 'REPLACE', 'v': 'VISUAL', 'V': 'V-LINE', '\x16': 'V-BLOCK',
    's': 'SELECT', 'S': 'SELECT', '\x13': 'SELECT', 'c': 'COMMAND', 'r': 'COMMAND',
}
SHAPES = {'insert': 'bar', 'visual_select': 'bar', 'replace': 'underline', 'operator': 'underline'}
ANY, NORMAL, WRITING, SELECTING = None, 'n', 'niR', 'nvV\x16'  # The modes in which a step can be taken.
REFUSALS = {
    'document': 'This editor shows one text at a time.',
    'command': 'That Vim command has no use in here.',
    'folds': 'This editor does not fold text.',
    'name': 'The text can only be saved under its own name.',
}
MARGIN = 20  # Lines above and below the view that are marked along with it.
RESTARTS, WITHIN = 3, 30  # So many in so many seconds, and Vim keys are given up.


class Step(NamedTuple):
    """Something that later keys must not overtake, as they would: Neovim takes keys before calls."""
    code: str
    arguments: tuple
    modes: str | None
    done: object


def join(content):
    """The text of a message that Neovim sends in colored parts."""
    return ''.join(part[1] for part in content)


class Vim(QObject):
    opened = Signal(bool)               # Whether Tree-sitter colors the text.
    mode_changed = Signal(str)          # Its name, or '' without Vim keys.
    command_changed = Signal(object)    # The command line as (before the caret, after it), or None.
    pending_changed = Signal(str)       # A half-typed command, such as 2d.
    recording_changed = Signal(str)     # The register that a macro is recorded in, such as @q, or ''.
    preedit_changed = Signal(str)       # An unfinished word in the command line.
    said = Signal(str, str)             # A message, and what kind Neovim says it is.
    refused = Signal(str)
    save_wanted = Signal()
    close_wanted = Signal(bool)         # Whether unsaved changes may be lost.
    revert_wanted = Signal()
    copied = Signal(str, str)           # For which register, and the text.
    option_changed = Signal(str, bool)
    # Neovim's own completions as (word, kind), which one is chosen, and how much of it is typed already in
    # the command line, or None if it is for the text.
    list_changed = Signal(object, int, object)
    busy_changed = Signal(bool)
    lost = Signal(str)                  # There is no Neovim, and why.

    def __init__(self, surface, take_neovim, read_clipboard):
        super().__init__(surface)
        self.surface, self.text, self.view = surface, surface.text, surface.view
        self.take_neovim, self.read_clipboard = take_neovim, read_clipboard
        self.neovim = self.patience = None
        self.document, self.problems = {}, []
        self.options = {'wrap': False, 'number': True, 'relativenumber': False}
        self.is_open = self.leads = False
        self.mode, self.told_mode, self.pending, self.command = 'n', '', '', None
        self.list, self.list_moved = ([], -1, None), False
        self.serial = self.first_serial = 0  # The last text that was sent there, and the first of this document.
        self.queue, self.step, self.ready_step = deque(), None, None
        self.catching_up = False
        self.matches, self.found = [], None  # As (line, byte, end byte). The found one is at the cursor.
        self.cursor = None  # Its line and byte, as Neovim told them last.
        self.shown = self.last_follow = None
        self.restarts = []
        # Both a little later, because Qt can still be busy with its scroll bars. Laying out more text
        # in the middle of that would leave them with the wrong length.
        self.timer = QTimer(self, singleShot=True, interval=0)
        self.timer.timeout.connect(self._show_rows)
        self.scrolled = QTimer(self, singleShot=True, interval=0)
        self.scrolled.timeout.connect(self._keep_in_sight)
        self.text.changed_here.connect(self._follow)
        surface.view_changed.connect(self.timer.start)
        surface.person_scrolled.connect(self.scrolled.start)

    # Sending -----------------------------------------------------------------------------

    def _advance(self):
        """Send what is waiting, up to the next step."""
        while self.queue and not self.step and self.is_open:
            item = self.queue.popleft()
            if isinstance(item, str):
                self.neovim.type(item)
            else:
                self.step = item
                self.neovim.request('nvim_get_mode', done=lambda mode, step=item: self._prepare(step, mode))
            self.patience.watch()

    def _prepare(self, step, mode):
        """Give up a half-typed command: Neovim would first wait for the rest of it."""
        if step is not self.step:
            return  # Dropped in the meantime.
        if mode and (mode['blocking'] or mode['mode'].startswith('no')):
            self.neovim.type('<Esc><BS>' if self.pending == '^V' else '<Esc>')  # Ctrl+V would insert the Esc.
            self.patience.watch()
        self.ready_step = step

    def _settle(self):
        """Every key before the step has been carried out, so it can be taken."""
        step, self.ready_step = self.ready_step, None
        if not step or step is not self.step:
            return
        if step.modes and self.mode[0] not in step.modes:
            self.neovim.type('<C-Bslash><C-n>')
        self.neovim.run(step.code, *step.arguments, done=lambda value: self._end(step, value))
        self.patience.watch()

    def _end(self, step, value):
        if step is self.step:
            self.step = None
            if step.done:
                step.done(value)
            self._advance()

    def _drop_steps(self):
        """Give up on all that was still to happen, and tell whoever waits for it."""
        steps = [step for step in (self.step, *self.queue) if isinstance(step, Step)]
        self.queue.clear()
        self.step = self.ready_step = None
        for step in steps:
            if step.done:
                step.done(None)

    def order(self, code, *arguments, modes=ANY, done=None):
        """Run something in engine.lua after the keys so far, and before the ones that follow."""
        self.queue.append(Step(code, arguments, modes, done))
        self._advance()

    def type(self, keys):
        if keys == '<C-c>' and self.neovim and self.neovim.is_ready:
            self.neovim.type(keys)  # It stops what is running, so it must not wait for that.
            return
        self.queue.append(keys)
        self._advance()

    @property
    def is_settled(self):
        """Whether everything so far has been carried out, and the text and the caret show it."""
        return self.is_open and not (
            self.queue or self.step or self.patience.asked or self.catching_up or self.scrolled.isActive())

    # Starting and ending -----------------------------------------------------------------

    def _take_neovim(self):
        self.neovim = self.take_neovim()
        self.neovim.program.end_with(self)
        self.neovim.answer = self._answer_and_note
        self.neovim.told.connect(self._hear)
        self.neovim.ended.connect(self._lose_neovim)
        self.neovim.ready.connect(self._send_document)
        self.patience = Patience(self.neovim, self)
        self.patience.settled.connect(self._settle)
        self.patience.busy.connect(self.busy_changed)
        self.patience.stuck.connect(self._replace_stuck)

    def _send_document(self):
        self.serial += 1
        self.first_serial, self.catching_up = self.serial, False
        self.shown = self.view.find_shown()
        row, column = self.surface.find_caret_place()
        self.is_open = True
        self.step = step = Step('Editor.open', (), ANY, lambda colored: self.opened.emit(bool(colored)))
        self.neovim.type('<C-Bslash><C-n>')
        self.neovim.run('return Editor.open(...)', self.document | {
            'lines': self.text.lines, 'serial': self.serial, 'leads': self.leads,
            'row': row, 'column': to_byte(self.text.lines[row], column),
            'first': self.shown[0], 'last': self.shown[1],
        }, done=lambda colored: self._end(step, colored))
        for name, value in self.options.items():
            self.set_option(name, value)
        self.mark_problems(self.problems)
        self.patience.watch()

    def open(self, name, language, read_only):
        """Hand the text on screen to Neovim as a new document. Nothing before this can be undone."""
        self.document = {
            'name': ''.join(char for char in name if char.isalnum() or char in '._- ') or 'text',
            'filetype': language.filetype, 'parser': language.parser, 'indent': language.indent,
            'read_only': read_only,
        }
        self.problems = []
        self._drop_steps()
        self._send()

    def _send(self):
        if not self.neovim:
            self._take_neovim()
        if self.neovim.is_ready:
            self._send_document()

    def _let_go(self):
        self.is_open = False
        if self.neovim:
            neovim, self.neovim = self.neovim, None
            neovim.told.disconnect(self._hear)
            neovim.ended.disconnect(self._lose_neovim)
            neovim.ready.disconnect(self._send_document)
            neovim.stop()
            self.patience.stop()
            self.patience.deleteLater()
        self._drop_steps()

    def _start_again(self, reason):
        """With the text that is on screen, which is all that is left of the old one."""
        self._let_go()
        self._hide_command()
        now = time.monotonic()
        self.restarts = [moment for moment in self.restarts if now - moment < WITHIN] + [now]
        if len(self.restarts) > RESTARTS:
            self.lost.emit(f'{reason} It keeps happening, so Vim keys are off.')
            return
        self.document['parser'] = None  # It needs very much memory for some texts, so that may have been it.
        self._send()
        self.said.emit(f'{reason} It was started again with the text as you see it. Undo starts here.', 'error')

    def _lose_neovim(self, reason):
        if self.is_open:
            self._start_again('Vim stopped.')
        else:
            self._let_go()
            self.lost.emit(reason or 'Vim keys are not available, because Neovim could not start.')

    def _replace_stuck(self):
        self._start_again('Vim did not answer.')

    def stop(self):
        self.timer.stop()
        self.scrolled.stop()
        self._let_go()

    # Hearing -----------------------------------------------------------------------------

    def _answer(self, name, arguments):
        if name == 'clipboard':
            text = clean(self.read_clipboard(arguments[0])).replace('\r\n', '\n')
            return [text.split('\n'), 'V' if text.endswith('\n') else 'v']
        if name == 'look' and self.leads and not self.catching_up:
            return self.view.look(*arguments)
        return None

    def _answer_and_note(self, name, arguments):
        self.patience.note_question()
        return self._answer(name, arguments)

    def _hear(self, name, arguments):
        if name == 'redraw':
            for event, *batches in arguments:
                if handle := getattr(self, f'_on_{event}', None):
                    for batch in batches:
                        handle(*batch)
        elif self.is_open and (handle := getattr(self, f'_on_{name}', None)):
            handle(*arguments)

    def _on_update(self, update):
        if update['serial'] < self.first_serial:
            return  # About the document before this one.
        current = update['serial'] == self.serial
        if change := update.get('change'):
            if self.catching_up or not current:
                self._catch_up()
                return
            first, old_end, lines = change
            if not lines and old_end - first >= len(self.text.lines):
                return  # Not even one empty line is left: this Neovim is ending. The text stays on screen.
            if flaw := find_flaw(lines):
                self._take_back(flaw)
                return
            with self.view.held():
                self.text.write(first, old_end, lines)
        if 'colors' in update:
            self._on_colors(update['serial'], *update['colors'])
        if self.leads and not self.catching_up:
            self._place(update)

    def _on_colors(self, serial, first, last, spans):
        if serial == self.serial and not self.catching_up:
            self.surface.syntax.paint(first, last, spans)

    def _on_save(self):
        self.save_wanted.emit()

    def _on_close(self, discard):
        self.close_wanted.emit(discard)

    def _on_refused(self, what):
        self.refused.emit(REFUSALS[what])

    def _on_copy(self, register, lines, kind):
        text = '\n'.join(lines)
        self.copied.emit(register, text + '\n' if kind == 'V' and not text.endswith('\n') else text)

    def _on_option(self, name, value):
        self.options[name] = value
        self.option_changed.emit(name, value)

    def _on_lost(self, reverting):
        """The buffer is gone. `:e!` asks for the saved text; `:bd!` and the like were a slip."""
        if reverting:
            self.revert_wanted.emit()
        else:
            self._drop_steps()
            self._send()
            self.refused.emit(REFUSALS['document'])

    def _on_mode_change(self, name, _):
        if self.leads:
            self.surface.set_shape('none' if name.startswith('cmdline') else SHAPES.get(name, 'block'))

    def _on_msg_showcmd(self, content):
        self.pending = join(content)
        self.pending_changed.emit(self.pending)

    def _on_msg_showmode(self, content):
        self.recording_changed.emit(join(content).removeprefix('recording').strip())

    def _on_msg_show(self, kind, content, *_):
        text = join(content).strip('\n')
        # In Normal mode Ctrl+C explains how to leave Neovim, which nobody knows they are in.
        if text and not text.startswith('Type  :qa'):
            self.said.emit(text, kind)

    def _on_cmdline_show(self, content, position, first, prompt, *_):
        self.command = first + prompt, join(content).encode()
        self._on_cmdline_pos(position)

    def _on_cmdline_pos(self, position, *_):
        if self.command:
            start, text = self.command
            before, after = (part.decode(errors='ignore') for part in (text[:position], text[position:]))
            self.command_changed.emit((start + before, after))
            self._show_mode()

    def _hide_command(self):
        if self.command:
            self.command = None
            self.command_changed.emit(None)
            self._show_mode()

    def _on_cmdline_hide(self, *_):
        self._hide_command()

    def _on_popupmenu_show(self, items, selected, _, column, grid):
        items = [(word, kind) for word, kind, *_ in items]
        self.list, self.list_moved = (items, selected, column if grid == -1 else None), True

    def _on_popupmenu_select(self, selected):
        self.list, self.list_moved = (self.list[0], selected, self.list[2]), True

    def _on_popupmenu_hide(self):
        self.list, self.list_moved = ([], -1, None), True

    def _on_flush(self):
        """All that belongs to one key has arrived, so the caret is where the list has to be."""
        if self.list_moved:
            self.list_moved = False
            items, selected, start = self.list
            typed = len(self.command[1]) - start if self.command and start is not None else None
            self.list_changed.emit(items, selected, typed)

    # Showing -----------------------------------------------------------------------------

    @property
    def mode_name(self):
        if not self.leads:
            return ''
        return 'COMMAND' if self.command else NAMES.get(self.mode[0], 'NORMAL')

    @property
    def is_typing(self):
        """Whether typed text goes into the text."""
        return self.mode_name in ('', 'INSERT', 'REPLACE')

    def _show_mode(self):
        name = self.mode_name
        # In Normal mode an input method would swallow keys that are commands.
        composes = self.is_typing or name == 'COMMAND'
        if self.leads and self.surface.testAttribute(Qt.WA_InputMethodEnabled) != composes:
            self.surface.setAttribute(Qt.WA_InputMethodEnabled, composes)
        if name != self.told_mode:
            self.told_mode = name
            self.mode_changed.emit(name)

    def _find_position(self, row, byte):
        row = min(row, len(self.text.lines) - 1)
        return self.text.find_position(row, to_column(self.text.lines[row], byte))

    def _find_selection(self, selection, row, caret):
        """What is selected in v or V, for Qt, from where it began. It includes the character under the caret."""
        start, last = self._find_position(selection['row'], selection['column']), len(self.text.lines) - 1
        if selection['kind'] == 'V':
            top, bottom = min(selection['row'], row), min(max(selection['row'], row), last)
            ends = self.text.find_position(top, 0), self.text.find_position(bottom, 1 << 30) + (bottom < last)
            return ends if row >= selection['row'] else ends[::-1]
        end = max(start, caret)
        block = self.surface.document().findBlock(end)
        if end < block.position() + block.length() - 1:
            end = block.position() + block.layout().nextCursorPosition(end - block.position())
        elif block.next().isValid():
            end += 1
        return (start, end) if caret >= start else (end, caret)

    def _mark_block(self, rows):
        first, last = self.view.find_shown()
        self.surface.set_marks('block', [
            (self._find_position(row, start), self._find_position(row, end))
            for row, start, end in rows if first - MARGIN <= row < last + MARGIN])

    def _mark_matches(self, matches):
        lines = self.text.lines
        self.matches = matches
        self.surface.set_matches([(row, to_column(lines[row], start), to_column(lines[row], end))
                                  for row, start, end in matches if row < len(lines)])

    def _mark_found(self, row, byte, searching):
        """The match at the caret stands out. While a pattern is typed, the caret is just after it."""
        found = next((match for match in self.matches
                      if match[0] == row and match[1] <= byte < match[2] + searching), None)
        if found != self.found:
            self.found = found
            self.surface.set_marks('found', [
                (self._find_position(row, found[1]), self._find_position(row, found[2]))] if found else [])

    def _place(self, update):
        row, byte = min(update['row'], len(self.text.lines) - 1), update['column']
        caret, selection = self._find_position(row, byte), update.get('selection')
        self.mode = update['mode']
        self._show_mode()
        if 'matches' in update:
            self._mark_matches(update['matches'])
            self.found = ()  # Text may have moved it, so it has to be marked again.
        self._mark_found(row, byte, update['searching'])
        rows = selection.get('rows', []) if selection else []
        self._mark_block(rows)
        self.surface.put_caret(caret, self._find_selection(selection, row, caret) if selection and not rows else None)
        # Someone may have scrolled away since. Only a cursor that goes somewhere brings the view back.
        moved, self.cursor = (row, byte) != self.cursor, (row, byte)
        if (moved or 'change' in update) and not update.get('kept'):
            self.view.reveal(*self.surface.find_caret_place())

    def _show_rows(self):
        rows = self.view.find_shown()
        if self.is_open and rows != self.shown:
            self.shown = rows
            self.neovim.run('Editor.show(...)', *rows)

    # Keeping both texts equal ------------------------------------------------------------

    def _follow(self, first, old_end, lines):
        """The surface changed its text itself. Neovim does the same."""
        if not self.is_open:
            return
        now, one_line = time.monotonic(), old_end - first == 1 == len(lines)
        # Letters typed one after another are undone together.
        again = bool(one_line and self.last_follow and self.last_follow[0] == first and now - self.last_follow[1] < 1)
        self.last_follow = (first, now) if one_line else None
        self.serial += 1
        self.neovim.run('Editor.follow(...)', self.serial, first, old_end, lines, again)

    def _take_back(self, reason):
        self.said.emit(reason, 'error')
        self._follow(0, -1, self.text.lines)
        self.neovim.run('Editor.refresh()')

    def _catch_up(self):
        """Both sides changed the text at the same moment. Neovim's then has both changes."""
        def write(lines):
            self.catching_up = False
            if flaw := find_flaw(lines or []):
                self._take_back(flaw)
            elif lines:
                self.text.write(0, len(self.text.lines), lines)
                self.neovim.run('Editor.refresh()')

        if not self.catching_up:
            self.catching_up = True
            self.neovim.run('return Editor.lines()', done=write)

    def read(self, done):
        """Give the text to `done` once every key so far has been carried out, or None if it is uncertain."""
        def compare(checksum):
            if checksum == sha256('\n'.join(self.text.lines).encode()).hexdigest():
                done(self.text.read())
                return
            if checksum:
                self._catch_up()
            done(None)

        self.order('return Editor.checksum()', done=compare)

    # What the surface hands over ---------------------------------------------------------

    def wants(self, event):
        return bool(name_key(event))

    def press(self, event):
        self.type(name_key(event))

    def compose(self, text, start, length):
        """Finished words from an input method, which can stand for some that are already there."""
        text = clean(text)
        if '\n' in text or len(text) > 200:
            self.paste(text)
        elif text or length:
            self.type('<BS>' * (length if start == -length else 0) + spell(text))

    def show_preedit(self, text):
        """While a command is typed, an unfinished word belongs there. Whether it does."""
        if self.command:
            self.preedit_changed.emit(text)
        return bool(self.command)

    def paste(self, text, done=lambda worked: None):
        """Put text at the cursor, as one step to undo. `done` hears whether it is there now."""
        self.order('return Editor.paste(...)', clean(text), done=lambda value: done(bool(value)))

    def _point(self, row, column, extend, modes):
        line = self.text.lines[min(row, len(self.text.lines) - 1)]
        self.order('Editor.point(...)', row, to_byte(line, column), extend, modes=modes)

    def click(self, row, column):
        self._point(row, column, False, WRITING)

    def drag(self, row, column):
        """Select from the cursor to here."""
        last = self.queue[-1] if self.queue else None
        if isinstance(last, Step) and last.modes == SELECTING:
            self.queue.pop()  # The pointer moved on before this was sent.
        self._point(row, column, True, SELECTING)

    def select(self, row, column, what):
        self.order('Editor.select(...)', row, to_byte(self.text.lines[row], column), what, modes=NORMAL)

    def _keep_in_sight(self, tried=None):
        """The person scrolled. As in Vim, the cursor comes along."""
        code = 'Editor.drag(...)'
        is_coming = any(isinstance(step, Step) and step.code == code for step in (self.step, *self.queue))
        if self.leads and self.is_open and not self.command and not is_coming:
            place = self.view.find_kept_place(*self.surface.find_caret_place())
            if place and place != tried:  # They may have scrolled on by the time that it is there.
                self.order(code, *place, done=lambda _: self._keep_in_sight(place))

    # What the editor asks for ------------------------------------------------------------

    def lead(self, leads):
        """Turn Vim keys on or off. The text stays, and so does what can be undone in Vim."""
        def give_back(_):
            self.leads, self.matches, self.found = False, [], None
            self._hide_command()
            self.surface.set_matches([])
            self.surface.set_marks('found', [])
            self.surface.set_marks('block', [])
            self.surface.set_hands(None)
            self._show_mode()

        if leads:
            self.leads, self.mode = True, 'n'
            self.surface.set_shape('block')
            self.surface.set_hands(self)
            self._show_mode()
            row, column = self.surface.find_caret_place()
            self.order('Editor.lead(true, ...)', row, to_byte(self.text.lines[row], column))
        elif self.is_open:
            self.order('Editor.lead(false)', modes=NORMAL, done=give_back)
        else:
            self._drop_steps()
            give_back(None)

    def go_to(self, row, column):
        self._point(row, column, False, WRITING)

    def replace_all(self, lines):
        self.order('Editor.replace(0, -1, ...)', lines)

    def select_all(self):
        self.order('Editor.select(0, 0, "VG")', modes=NORMAL)

    def undo(self, forward=False):
        self.order('Editor.undo(...)', 'redo' if forward else 'undo', modes=NORMAL)

    def lock(self, read_only):
        self.document['read_only'] = read_only
        if self.is_open:
            self.order('Editor.lock(...)', read_only)

    def set_option(self, name, value):
        self.options[name] = value
        if self.is_open:
            self.neovim.run('Editor.set_option(...)', name, value)

    def mark_problems(self, found):
        """For ]d and [d. Each is a table as vim.diagnostic.set takes it."""
        self.problems = found
        if self.is_open:
            self.neovim.run('Editor.mark_problems(...)', found)
