"""How quick the editor is on this computer: python -m gruve.apps.editor.measure

It works without a screen, on texts that it makes up. What takes longer than it should is marked,
and then the command fails. Drawing on a real screen adds the wait for its next frame.
"""
import os
import sys
import time
from pathlib import Path

from PySide6.QtCore import QEvent, QEventLoop, QObject, QTimer
from PySide6.QtWidgets import QApplication

from .drive import Driver, Heartbeat, wait
from .editor import CodeEditor
from .processes import running
from .services import EditorServices

WORDS = 'the quick brown fox jumps over a lazy dog, which does not mind at all and sleeps on.'.split()
PROSE = '\n\n'.join(' '.join(WORDS[(start + step) % len(WORDS)] for step in range(90)) for start in range(17)) + '\n'
CODE = '\n\n'.join(
    f'def pick_{number}(basket, *, ripe=True):\n    """Take fruit {number} out of the basket."""\n'
    f'    for name, weight in sorted(basket.items()):\n        if weight > {number} and ripe:\n'
    f'            return f"{{name}} weighs {{weight}} g"  # The first one will do.\n    return None\n'
    for number in range(64)) + '\n'


class Stopwatch(QObject):
    """Measures how long something takes to be seen."""

    def __init__(self, editor):
        super().__init__(editor)
        self.session = editor.session
        self.has_moved = self.is_painted = self.is_colored = False
        editor.surface.viewport().installEventFilter(self)
        editor.surface.caret_moved.connect(self._note_move)
        syntax = editor.surface.syntax
        paint = syntax.paint

        def note_colors(*colors):
            paint(*colors)
            self.is_colored = True
        syntax.paint = note_colors

    def _note_move(self):
        self.has_moved = True

    def eventFilter(self, _, event):
        self.is_painted = self.is_painted or event.type() == QEvent.Paint
        return False

    def time(self, action, is_done=lambda: True):
        """Milliseconds until the first picture with the text and caret as they are then, and until the last one."""
        began, first, last = time.perf_counter(), None, 0
        self.has_moved, self.is_painted, self.is_colored, is_over = False, True, False, False
        action()
        while self.is_painted or not is_over:
            self.is_painted = False
            is_over = self.session.is_settled and is_done()
            QApplication.processEvents()
            if self.is_painted:
                last = (time.perf_counter() - began) * 1000
                if self.has_moved and first is None:
                    first = last
        return last if first is None else first, last

    def time_keys(self, press, keys, colored=False):
        """The same for several keys, one after another, as a list of each."""
        times = [self.time(lambda: press(key), lambda: self.is_colored or not colored) for key in keys]
        return [first for first, _ in times], [last for _, last in times]


def find_family(number):
    """A process and all that it has started."""
    found = [number]
    for path in Path(f'/proc/{number}/task').glob('*/children'):
        for child in path.read_text().split():
            found += find_family(child)
    return found


def count_processor_time(number):
    """Seconds of work that a process and all its children have done."""
    ticks = 0
    for member in find_family(number):
        fields = Path(f'/proc/{member}/stat').read_text().rpartition(')')[2].split()
        ticks += int(fields[11]) + int(fields[12])
    return ticks / os.sysconf('SC_CLK_TCK')


def count_memory(number):
    """Megabytes that a process and its children have for themselves."""
    kilobytes = 0
    for member in find_family(number):
        lines = Path(f'/proc/{member}/smaps_rollup').read_text().splitlines()
        kilobytes += sum(int(line.split()[1]) for line in lines if line.startswith('Pss:'))
    return kilobytes / 1024


def rest(seconds):
    """Let the window do what it does when nobody touches it."""
    loop = QEventLoop()
    QTimer.singleShot(round(seconds * 1000), loop.quit)
    loop.exec()


class Report:
    def __init__(self):
        self.is_good = True
        print(f'{"":46}{"usual":>10}{"worst":>10}{"at most":>10}')

    def add(self, name, values, limit, share=1, unit='ms'):
        """`share` of the values have to be within the limit. The rest may be an accident of the computer."""
        values = sorted(values)
        usual, worst = values[len(values) // 2], values[max(round(len(values) * share) - 1, 0)]
        is_good = worst <= limit
        self.is_good = self.is_good and is_good
        print(f'{name:46}{usual:7.1f} {unit}{worst:7.1f} {unit}{limit:7} {unit}{"" if is_good else "  TOO MUCH"}')


def measure_opening(report, services):
    busy, shown = [], []
    for _ in range(20):
        services.prepare()
        wait(lambda: services.spare and services.spare.is_ready)
        rest(.1)  # It reads what it needs for each language in advance.
        began = time.perf_counter()
        editor = CodeEditor(services)
        watch = Stopwatch(editor)
        editor.resize(860, 520)
        editor.open(CODE, 'python', 'code.py')
        editor.show()
        busy.append((time.perf_counter() - began) * 1000)
        shown.append(busy[-1] + watch.time(lambda: None, lambda: watch.is_colored)[1])
        editor.dispose()
        editor.deleteLater()
    report.add('Open 500 lines of code: the window is busy', busy, 25, .95)
    report.add('Open 500 lines of code: they are there, in color', shown, 50, .95)


def measure_keys(report, services):
    moves = ['j', 'k', 'w', 'b', '<C-d>', '<C-u>', '<C-e>', '<C-y>', '}', '{', 'G', 'gg', '*', 'n', 'N', '$', '0', '%']
    for name, text, language in (('prose', PROSE, 'text'), ('code', CODE, 'python')):
        driver = Driver(text, language, services=services)
        watch = Stopwatch(driver.editor)
        watch.time_keys(driver.press, 'jjj')
        where, is_code = f'in {len(text) / 1000:.0f} KB of {name}', language == 'python'
        report.add(f'Move {where}, a key', watch.time_keys(driver.press, moves * 12)[0], 8, .99)
        driver.type('ggjo')
        letters, colors = watch.time_keys(driver.press, 'result = basket.pop(12)  # it is ripe ' * 8, is_code)
        report.add(f'Type {where}, a letter', letters, 8, .99)
        if is_code:
            report.add(f'Type {where}, its color', colors, 15, .95)
        driver.close()


def measure_completion(report, services):
    server = services.language_server
    if server.state == 'missing':
        print('Completion was not measured, because Pyright is not installed.')
        return
    driver = Driver('words = "a b".split()\n', services=services)
    editor, watch = driver.editor, Stopwatch(driver.editor)
    wait(lambda: editor.checker.state == 'ready', 30, 'an answer of Pyright')
    offered, found = [], []
    for _ in range(20):
        driver.type('owords')
        rest(.4)
        offered.append(watch.time(lambda: driver.press('.'), editor.suggestions.isVisible)[1])
        driver.type('<Esc>')
        found.append(watch.time(
            lambda: driver.press('S1 +<Esc>'), lambda: editor.checker.state == 'ready' and editor.problems)[1])
        driver.type('dd')
        wait(lambda: not editor.problems)
    report.add('Offer names after a dot', offered, 120, .95)
    report.add('Find a mistake, after a pause of 220 ms', found, 600, .95)
    driver.close()


def measure_trouble(report, services):
    """While Neovim is busy with something that nobody wanted."""
    gaps = []
    for keys in ('999999ix<Esc>', ':lua while true do end<CR>'):
        driver = Driver(PROSE, 'text', services=services)
        rest(.2)
        driver.press(keys)
        heartbeat = Heartbeat()
        wait(lambda: driver.session.patience.is_busy)
        rest(1)
        gaps.append(heartbeat.longest * 1000)
        heartbeat.stop()
        driver.close()
    report.add('Longest pause of the window while Neovim hangs', gaps, 16)


def measure_rest(report, services):
    driver = Driver(CODE, services=services)
    rest(2)
    program = driver.session.neovim.program
    before, began = count_processor_time(os.getpid()), time.perf_counter()
    rest(5)
    share = (count_processor_time(os.getpid()) - before) / (time.perf_counter() - began) * 100
    report.add('Work while nobody does anything, of a processor', [share], .5, unit=' %')
    report.add('Memory of one Neovim', [count_memory(program.processId())], 60, unit='MB')
    if server := services.language_server.program:
        report.add('Memory of Pyright, for all editors together', [count_memory(server.processId())], 400, unit='MB')
    began = time.perf_counter()
    driver.close()
    report.add('Close: the window is busy', [(time.perf_counter() - began) * 1000], 16)


def main():
    os.environ['QT_QPA_PLATFORM'] = 'offscreen'
    application = QApplication([])
    application.setQuitOnLastWindowClosed(False)
    services = EditorServices()
    if services.vim_problem:
        sys.exit(services.vim_problem)
    report = Report()
    for measure in (measure_opening, measure_keys, measure_completion, measure_trouble, measure_rest):
        measure(report, services)
    began = time.perf_counter()
    services.dispose()
    wait(lambda: not running, what='the end of all programs')
    report.add('End all programs', [(time.perf_counter() - began) * 1000], 500)
    sys.exit(not report.is_good)


if __name__ == '__main__':
    main()
